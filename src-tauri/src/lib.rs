pub mod audio;
pub mod binary_store;
mod commands;
pub mod constants;
pub mod config;
pub mod memory;
mod monitor;
pub mod orchestrator;
pub mod personality;
pub mod platform;
pub mod proactivity;
pub mod setup;
pub mod sidecars;
pub mod web;

/// Re-export for ergonomic use across all sibling modules.
pub use constants::SIDECAR_HOST;
pub use sidecars::find_sidecar;

use config::AppConfig;
use monitor::{new_event_log, run_monitor_loop, SharedEventLog};
use orchestrator::adapter::LlamaCppAdapter;
use orchestrator::server::LlamaServer;
use orchestrator::Agent;
use proactivity::{desktop, Proactivity, SystemClock};
use sidecars::{kill_all_sidecars, Sidecars};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{Emitter, Manager};
use tokio::sync::RwLock;

pub type SharedConfig = Arc<RwLock<AppConfig>>;
/// The conversation, or the reason there is none, worded for the user.
pub type SharedAgent = Result<Arc<Agent>, String>;
/// The llama.cpp processes this app started.
pub type SharedSidecars = Arc<Sidecars>;
pub type SharedProactivity = Arc<Proactivity>;
/// Active VoiceSession. None = not recording.
pub type SharedVoiceSession = Arc<std::sync::Mutex<Option<audio::VoiceSession>>>;
/// Live microphone energy (RMS as f32 bits) — updated by the capture thread, read by UI.
pub type SharedAudioEnergy = Arc<std::sync::atomic::AtomicU32>;
/// In-process Host STT engine. `None` = soft-fail / not ready (Core agent still up).
pub type SharedSttEngine = Arc<std::sync::Mutex<Option<Arc<audio::SttClient>>>>;

pub fn run() {
    // Before any cpal/ALSA device probe (sidecars, TTS, mic).
    audio::quiet_backend_probe_noise();

    tauri::Builder::default()
        // First, so that a second launch hands over before it starts anything.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| desktop::on_second_launch(app, &args)))
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            desktop::exit_if_only_asked_to_quit();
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
            let event_log: SharedEventLog = new_event_log();
            let sidecars: SharedSidecars = Sidecars::new(event_log.clone());
            let voice_session: SharedVoiceSession = Arc::new(std::sync::Mutex::new(None));
            let speaker = audio::Speaker::new(
                audio::Voices::new(
                    vec![
                        Arc::new(audio::PiperEngine::new(models_dir.join("tts"))),
                        Arc::new(audio::SupertonicEngine::new(&models_dir.join("tts"), AppConfig::ort_lib_dir())),
                    ],
                    constants::TTS_DEFAULT_VOICE_ID,
                ),
                audio::DefaultOutput,
                audio::EventSpeechLog::new(app_handle.clone()),
            );
            let audio_energy: SharedAudioEnergy = Arc::new(std::sync::atomic::AtomicU32::new(0));
            let stt_engine: SharedSttEngine = Arc::new(std::sync::Mutex::new(None));

            app.manage(config.clone());
            app.manage(event_log.clone());
            app.manage(sidecars.clone());
            app.manage(voice_session.clone());
            app.manage(speaker);
            app.manage(audio_energy.clone());
            app.manage(stt_engine.clone());

            let proactivity = desktop::start(&app_handle, config_path.parent().unwrap_or(&config_path));
            let agent = build_agent(&config, &sidecars, proactivity.clone());
            match &agent {
                Ok(agent) => {
                    let memory = agent.memory().clone();
                    proactivity.connect(agent.clone(), Arc::new(memory.clone()));
                    let replying = agent.clone();
                    tauri::async_runtime::spawn(memory::run_memory_loop(
                        memory,
                        agent.model(),
                        Arc::new(move || replying.is_busy()),
                        Default::default(),
                    ));
                }
                Err(why) => monitor::push_event(&event_log, "[ORCHESTRATOR]", why.clone()),
            }
            app.manage(agent);

            // The app works without speech recognition, and the failure is in the event log.
            let _ = load_stt_engine(&app_handle);

            let chat_server = sidecars.chat_state();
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

            let cfg_monitor = config.clone();
            let log_monitor = event_log.clone();
            let handle_monitor = app_handle.clone();
            tauri::async_runtime::spawn(async move {
                run_monitor_loop(cfg_monitor, log_monitor, handle_monitor, chat_server).await;
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::setup::get_setup_status,
            commands::setup::check_binaries_ready,
            commands::setup::get_setup_overview,
            commands::setup::install_component,
            commands::setup::download_chat_model,
            commands::setup::cancel_download,
            commands::setup::discard_model_download,
            commands::setup::verify_platform_artifacts,
            commands::setup::check_system_deps,
            commands::setup::pick_model_file,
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
            commands::memory::list_facts,
            commands::memory::forget_fact,
            commands::memory::list_notes,
            commands::memory::forget_note,
            commands::debug::get_system_status,
            commands::chat::get_last_context,
            commands::proactivity::list_followups,
            commands::proactivity::cancel_followup,
            commands::proactivity::fire_followup_now,
            commands::proactivity::get_proactivity_settings,
            commands::proactivity::set_proactivity_settings,
            commands::proactivity::proactivity_ready,
            commands::proactivity::quit_app,
            commands::personality::get_personality_settings,
            commands::personality::set_personality_settings,
            commands::internet::get_internet_settings,
            commands::internet::set_internet_settings,
            commands::internet::test_search,
            commands::models::list_models,
            commands::debug::get_debug_events,
            commands::models::get_gen_settings,
            commands::models::set_gen_settings,
            #[cfg(debug_assertions)] commands::debug::diagnose_chat_server,
            commands::voice::get_voice_license,
            commands::voice::prepare_speech,
            commands::voice::begin_reply_speech,
            commands::voice::add_reply_speech,
            commands::voice::speak_next,
            commands::voice::stop_speaking,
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
                tauri::RunEvent::WindowEvent {
                    event: tauri::WindowEvent::CloseRequested { api, .. }, ..
                } => desktop::on_close_requested(app_handle, &api),
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Reopen { .. } => desktop::show_window(app_handle),
                _ => {}
            }
        });
}

/// Opening the memory database is quick, so this runs before the window needs anything.
fn build_agent(config: &SharedConfig, sidecars: &Sidecars, followups: SharedProactivity) -> SharedAgent {
    let cfg = config.blocking_read();
    let profile = memory::EmbedderProfile::for_model_file(&cfg.embed_model_file);
    let memory = memory::MemoryStore::open_with(&cfg.db_path, cfg.embed_port, profile)
        .map_err(|e| format!("The memory database could not be opened, so chat is unavailable. {e:#}"))?;
    Ok(Arc::new(Agent::new(
        Arc::new(LlamaCppAdapter::new(cfg.llama_port)),
        Arc::new(LlamaServer::managed(cfg.llama_port, sidecars.chat_state())),
        memory,
        followups,
        Arc::new(web::Internet::new()),
        config.clone(),
        Arc::new(SystemClock),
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
#[cfg(not(debug_assertions))]
fn release_binaries_dir() -> PathBuf {
    platform::paths::release_binaries_dir()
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

/// Load speech recognition, at startup and again once its files have been installed. Takes a
/// moment and blocks. On failure an engine loaded earlier stays in use.
fn load_stt_engine(app: &tauri::AppHandle) -> Result<(), String> {
    let loaded = audio::SttClient::new(&AppConfig::stt_model_dir(), &AppConfig::ort_lib_dir());
    let (message, result) = match loaded {
        Ok(client) => {
            let slot = app.state::<SharedSttEngine>();
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(client));
            ("Host STT path ready (in-process ort, CPU)".to_string(), Ok(()))
        }
        Err(e) => (
            format!(
                "Host STT soft-fail — Core agent continues; transcription off. \
                 Open Setup Wizard / Setup repair.\n{e:#}"
            ),
            Err(format!("{e:#}")),
        ),
    };
    monitor::push_event(&app.state::<SharedEventLog>(), "[STT]", message.clone());
    let _ = app.emit(
        "debug_event",
        monitor::DebugEvent { timestamp: chrono::Utc::now(), component: "[STT]".into(), message },
    );
    result
}
