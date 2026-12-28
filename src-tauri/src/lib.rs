pub mod audio;
pub mod binary_store;
mod commands;
pub mod constants;
pub mod config;
pub mod memory;
mod monitor;
pub mod orchestrator;
pub mod platform;
pub mod proactivity;
pub mod setup;
pub mod sidecars;

/// Re-export for ergonomic use across all sibling modules.
pub use constants::SIDECAR_HOST;
pub use sidecars::find_sidecar;

use config::AppConfig;
use monitor::{new_event_log, run_monitor_loop, SharedEventLog};
use orchestrator::adapter::LlamaCppAdapter;
use orchestrator::clock::{Clock, SystemClock};
use orchestrator::server::LlamaServer;
use orchestrator::{scheduler::ProactivityScheduler, Agent};
use sidecars::{kill_all_sidecars, Sidecars};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{Emitter, Manager};
use tokio::sync::{Mutex, RwLock};

pub type SharedConfig = Arc<RwLock<AppConfig>>;
/// The conversation, or the reason there is none, worded for the user.
pub type SharedAgent = Result<Arc<Agent>, String>;
/// The llama.cpp processes this app started.
pub type SharedSidecars = Arc<Sidecars>;
pub type SharedScheduler = Arc<Mutex<ProactivityScheduler>>;
/// Active VoiceSession. None = not recording.
pub type SharedVoiceSession = Arc<std::sync::Mutex<Option<audio::VoiceSession>>>;
/// Cancels in-flight Piper playback when a new speak/preview starts (owned by PiperSpeak).
pub type SharedPiperSpeak =
    Arc<audio::PiperSpeak<audio::PiperPlayEngine, audio::DebugEventSpeakLog>>;
/// Live microphone energy (RMS as f32 bits) — updated by the capture thread, read by UI.
pub type SharedAudioEnergy = Arc<std::sync::atomic::AtomicU32>;
/// In-process Host STT engine. `None` = soft-fail / not ready (Core agent still up).
pub type SharedSttEngine = Arc<std::sync::Mutex<Option<Arc<audio::SttClient>>>>;

pub fn run() {
    // Before any cpal/ALSA device probe (sidecars, TTS, mic).
    audio::quiet_backend_probe_noise();

    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let app_handle = app.handle().clone();

            let data_dir = app.path().app_data_dir().expect("cannot resolve app data dir");
            let config_path = app.path()
                .app_config_dir()
                .expect("cannot resolve app config dir")
                .join("config.json");

            std::fs::create_dir_all(&data_dir).ok();
            let cfg = AppConfig::load(&config_path, data_dir);
            std::fs::create_dir_all(&cfg.models_dir).ok();
            std::fs::create_dir_all(&cfg.db_path).ok();

            let models_dir = cfg.models_dir.clone();
            let config: SharedConfig = Arc::new(RwLock::new(cfg));
            // Load persisted deferred queue; overdue items flush when the UI mounts
            // (invoke return path — avoids losing events before listeners attach).
            let queue_path = ProactivityScheduler::queue_path_beside_config(&config_path);
            let scheduler: SharedScheduler = Arc::new(Mutex::new(
                ProactivityScheduler::load(queue_path.clone()).unwrap_or_else(|e| {
                    eprintln!("[SCHEDULER] failed to load deferred queue: {e}");
                    ProactivityScheduler::with_persist(queue_path)
                }),
            ));
            let event_log: SharedEventLog = new_event_log();
            let sidecars: SharedSidecars = Sidecars::new(event_log.clone());
            let agent = build_agent(&config, &sidecars);
            if let Err(why) = &agent {
                monitor::push_event(&event_log, "[ORCHESTRATOR]", why.clone());
            }
            let voice_session: SharedVoiceSession = Arc::new(std::sync::Mutex::new(None));
            let piper_speak: SharedPiperSpeak = Arc::new(audio::PiperSpeak::new(
                models_dir,
                audio::PiperPlayEngine,
                audio::DebugEventSpeakLog::new(app_handle.clone()),
            ));
            let audio_energy: SharedAudioEnergy = Arc::new(std::sync::atomic::AtomicU32::new(0));
            let stt_engine: SharedSttEngine = Arc::new(std::sync::Mutex::new(None));

            app.manage(config.clone());
            app.manage(agent.clone());
            app.manage(scheduler.clone());
            app.manage(event_log.clone());
            app.manage(sidecars.clone());
            app.manage(voice_session.clone());
            app.manage(piper_speak.clone());
            app.manage(audio_energy.clone());
            app.manage(stt_engine.clone());

            // Host STT: soft-fail load — Core agent stays up; rich diagnostics on failure.
            {
                let log = event_log.clone();
                let handle = app_handle.clone();
                let engine_slot = stt_engine.clone();
                match try_load_stt_engine() {
                    Ok(client) => {
                        *engine_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(client);
                        monitor::push_event(
                            &log,
                            "[STT]",
                            "Host STT path ready (in-process ort, CPU)",
                        );
                    }
                    Err(e) => {
                        let msg = format!(
                            "Host STT soft-fail — Core agent continues; transcription off. \
                             Open Setup Wizard / Setup repair.\n{e:#}"
                        );
                        monitor::push_event(&log, "[STT]", &msg);
                        let _ = handle.emit(
                            "debug_event",
                            monitor::DebugEvent {
                                timestamp: chrono::Utc::now(),
                                component: "[STT]".into(),
                                message: msg,
                            },
                        );
                    }
                }
            }

            let cfg_sidecars = config.clone();
            tauri::async_runtime::spawn(async move {
                let cfg = cfg_sidecars.read().await.clone();
                sidecars.start_all(&cfg).await;
            });

            // Run requirements check at every startup and emit the result so the
            // frontend can show a fix prompt even when the wizard is already done.
            let handle_deps = app_handle.clone();
            tauri::async_runtime::spawn(async move {
                // Small delay so the UI is ready to receive the event
                tokio::time::sleep(std::time::Duration::from_millis(constants::DEPS_CHECK_STARTUP_DELAY_MS)).await;
                if let Ok(deps) = commands::check_system_deps().await {
                    let _ = handle_deps.emit("system_deps_checked", &deps);
                }
            });

            let sched_loop = scheduler.clone();
            let handle_sched = app_handle.clone();
            tauri::async_runtime::spawn(async move {
                orchestrator::scheduler::run_scheduler_loop(sched_loop, handle_sched).await;
            });

            let cfg_monitor = config.clone();
            let log_monitor = event_log.clone();
            let handle_monitor = app_handle.clone();
            tauri::async_runtime::spawn(async move {
                run_monitor_loop(cfg_monitor, log_monitor, handle_monitor).await;
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::setup::get_setup_status,
            commands::setup::check_binaries_ready,
            commands::setup::download_required_binaries,
            commands::setup::verify_platform_artifacts,
            commands::setup::get_artifact_catalog,
            commands::setup::check_system_deps,
            commands::setup::install_vcredist,
            #[cfg(debug_assertions)] commands::setup::open_llama_diagnostic,
            commands::setup::pick_model_file,
            commands::setup::download_required_models,
            commands::voice::download_curated_voice,
            commands::voice::list_curated_voices,
            commands::voice::get_tts_voice,
            commands::voice::set_tts_voice,
            commands::voice::preview_voice,
            commands::chat::send_message,
            commands::chat::stop_generation,
            commands::chat::get_history,
            commands::models::swap_model,
            commands::models::clear_model,
            commands::memory::get_memories,
            commands::debug::get_system_status,
            commands::chat::get_last_context,
            commands::proactivity::fire_deferred_now,
            commands::proactivity::cancel_deferred,
            commands::proactivity::flush_due_deferred,
            commands::models::list_models,
            commands::debug::get_debug_events,
            commands::models::get_gen_settings,
            commands::models::set_gen_settings,
            #[cfg(debug_assertions)] commands::proactivity::test_defer,
            #[cfg(debug_assertions)] commands::debug::diagnose_chat_server,
            commands::voice::speak_text,
            commands::chat::reset_chat,
            commands::voice::start_voice_input,
            commands::voice::stop_voice_input,
            commands::voice::get_audio_energy,
        ])
        .build(tauri::generate_context!())
        .expect("error building tauri application")
        .run(|app_handle, event| {
            // Kill early on ExitRequested (before tear-down). Exit alone can be too
            // late, and async-spawned `kill` kids often die with the app before running.
            match event {
                tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit => {
                    kill_all_sidecars(app_handle);
                }
                tauri::RunEvent::WindowEvent { event, .. } => {
                    if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
                        kill_all_sidecars(app_handle);
                    }
                }
                _ => {}
            }
        });
}

/// Opening the memory database is quick, so this runs before the window needs anything.
fn build_agent(config: &SharedConfig, sidecars: &Sidecars) -> SharedAgent {
    let cfg = config.blocking_read();
    let memory = memory::MemoryStore::open(&cfg.db_path, cfg.embed_port)
        .map_err(|e| format!("The memory database could not be opened, so chat is unavailable. {e:#}"))?;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    // STUB until the proactivity engine is merged: follow-ups are kept but never delivered.
    let followups = Arc::new(orchestrator::testing::InMemoryFollowups::new(clock.clone()));
    Ok(Arc::new(Agent::new(
        Arc::new(LlamaCppAdapter::new(cfg.llama_port)),
        Arc::new(LlamaServer::managed(cfg.llama_port, sidecars.chat_state())),
        memory,
        followups,
        config.clone(),
        clock,
    )))
}

// ── Process helpers ───────────────────────────────────────────────────────────

/// In dev: project_root/binaries/ — populated by `npm run setup`.
/// In release: %APPDATA%\com.proactive.agent\binaries\ (user-writable).
///   The wizard downloads llama-server and piper here at first run.
///   Parakeet is bundled by the installer and found via find_sidecar's
///   exe-directory fallback, not through binaries_dir().
pub fn binaries_dir() -> PathBuf {
    #[cfg(debug_assertions)]
    {
        // Dev: current_dir() is src-tauri/ — step up to project root
        let cwd = std::env::current_dir().unwrap_or_default();
        let root = match cwd.file_name().and_then(|n| n.to_str()) {
            Some("src-tauri") => cwd.parent().unwrap_or(&cwd).to_path_buf(),
            _ => cwd,
        };
        return root.join("binaries");
    }
    // Release: wizard-downloaded binaries live in AppData (user-writable,
    // no admin rights needed unlike Program Files).
    #[allow(unreachable_code)]
    release_binaries_dir()
}

/// Platform-specific AppData path for release binaries.
/// Mirrors the path Tauri uses for its own app data (same identifier).
#[cfg(not(debug_assertions))]
fn release_binaries_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var("APPDATA").map(PathBuf::from).unwrap_or_default();
    #[cfg(target_os = "macos")]
    let base = std::env::var("HOME")
        .map(|h| PathBuf::from(h).join("Library/Application Support"))
        .unwrap_or_default();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var("HOME")
        .map(|h| PathBuf::from(h).join(".local/share"))
        .unwrap_or_default();
    base.join("com.proactive.agent").join("binaries")
}

#[cfg(debug_assertions)]
fn release_binaries_dir() -> PathBuf { unreachable!() }

pub fn sidecar_filename(name: &str) -> String {
    #[cfg(target_os = "windows")]
    return format!("{name}-x86_64-pc-windows-msvc.exe");
    #[cfg(target_os = "macos")]
    {
        if cfg!(target_arch = "aarch64") { return format!("{name}-aarch64-apple-darwin"); }
        return format!("{name}-x86_64-apple-darwin");
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    return format!("{name}-x86_64-unknown-linux-gnu");
}

/// Accept real binaries and small shell launchers (Linux Parakeet wrapper is ~700 B).
/// The old `len > 1024` gate rejected the managed Linux launcher as "not found".
pub fn sidecar_file_usable(p: &Path) -> bool {
    let Ok(meta) = p.metadata() else { return false };
    if !meta.is_file() { return false; }
    let len = meta.len();
    #[cfg(target_os = "windows")]
    {
        // Skip empty / placeholder stubs that sometimes appear in binaries/
        len > 1024
    }
    #[cfg(not(target_os = "windows"))]
    {
        use std::os::unix::fs::PermissionsExt;
        len > 32 && (meta.permissions().mode() & 0o111) != 0
    }
}

fn try_load_stt_engine() -> anyhow::Result<Arc<audio::SttClient>> {
    let model_dir = AppConfig::stt_model_dir();
    let ort_dir = AppConfig::ort_lib_dir();
    let client = audio::SttClient::new(&model_dir, &ort_dir)?;
    Ok(Arc::new(client))
}
