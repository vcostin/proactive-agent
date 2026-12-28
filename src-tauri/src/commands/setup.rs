use super::*;

use crate::platform::{current_module, LayoutRoots};
use crate::setup::chat_models::{self, ChatModelInfo};
use crate::setup::components::{self, ComponentInfo};
use crate::setup::download::{self, Job};
use crate::setup::gpu;
use crate::setup::install::InstallState;
use crate::sidecars::ChatLaunch;

pub use crate::setup::status::SetupStatus;
pub use crate::setup::prerequisites::SystemDeps;

#[derive(Clone, Serialize)]
pub struct DownloadProgress {
    pub filename: String,
    pub downloaded: u64,
    pub total: u64,
    pub done: bool,
    /// Set for curated Piper voice downloads; absent for wizard/binary fetches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice_id: Option<String>,
}

/// Returns current setup state — drives first-run Setup Wizard and Setup repair.
#[tauri::command]
pub async fn get_setup_status(config: State<'_, SharedConfig>) -> CmdResult<SetupStatus> {
    let cfg = config.read().await;
    let data_dir = cfg
        .models_dir
        .parent()
        .unwrap_or(&cfg.models_dir)
        .to_string_lossy()
        .into_owned();
    let mut status = crate::setup::build_setup_status(
        &cfg.chat_model,
        &cfg.models_dir,
        &crate::binaries_dir(),
        data_dir,
    );
    if cfg.settings_unreadable {
        status.notice = Some("Your settings file could not be read, so the default settings are used. The old file is kept as config.json.invalid.".into());
    }
    Ok(status)
}

/// Catalog verify status for the current Platform module (fixture-friendly seam).
#[tauri::command]
pub async fn verify_platform_artifacts(config: State<'_, SharedConfig>) -> CmdResult<Vec<crate::platform::VerifyStatus>> {
    let cfg = config.read().await;
    let roots = crate::platform::LayoutRoots {
        binaries: crate::binaries_dir(),
        models: cfg.models_dir.clone(),
    };
    let module = crate::platform::current_module();
    Ok(crate::platform::verify_catalog(module.artifacts(), &roots))
}

/// Check which sidecar binaries are present without triggering a download.
#[tauri::command]
pub async fn check_binaries_ready() -> CmdResult<crate::binary_store::BinariesStatus> {
    Ok(crate::binary_store::check_binaries())
}

/// Everything the Setup Wizard shows: what can be downloaded, what is
/// installed, how big it is, and whether it fits this computer.
#[derive(Serialize)]
pub struct SetupOverview {
    pub components: Vec<ComponentInfo>,
    pub chat_models: Vec<ChatModelInfo>,
    /// Id of the model to select, or `None` when graphics memory is unknown.
    pub preselected_model: Option<&'static str>,
    pub gpu_memory_bytes: Option<u64>,
    /// Free space on the disk where chat models are saved.
    pub free_bytes: Option<u64>,
    pub models_dir: String,
}

async fn layout_roots(config: &SharedConfig) -> LayoutRoots {
    LayoutRoots {
        binaries: crate::binaries_dir(),
        models: config.read().await.models_dir.clone(),
    }
}

#[tauri::command]
pub async fn get_setup_overview(config: State<'_, SharedConfig>) -> CmdResult<SetupOverview> {
    let roots = layout_roots(config.inner()).await;
    // sysfs, nvidia-smi and statvfs all block.
    tokio::task::spawn_blocking(move || {
        let catalog = current_module().artifacts();
        let gpu_memory_bytes = gpu::gpu_memory_bytes();
        SetupOverview {
            components: components::COMPONENTS
                .iter()
                .map(|c| c.info(catalog, &roots))
                .collect(),
            chat_models: chat_models::list(&roots.models, gpu_memory_bytes),
            preselected_model: chat_models::preselect(chat_models::CHAT_MODELS, gpu_memory_bytes),
            gpu_memory_bytes,
            free_bytes: download::free_space(&roots.models),
            models_dir: roots.models.to_string_lossy().into_owned(),
        }
    })
    .await
    .map_err(to_cmd_err)
}

/// Forward download progress to the UI as `download_progress` events whose
/// `filename` is the component or model id.
fn emit_progress(app: tauri::AppHandle, id: String) -> impl FnMut(u64, u64) + Send {
    move |downloaded, total| {
        let _ = app.emit(
            "download_progress",
            DownloadProgress {
                filename: id.clone(),
                downloaded,
                total,
                done: downloaded >= total,
                voice_id: None,
            },
        );
    }
}

/// Download whatever one component is missing and start using it. Safe to repeat.
#[tauri::command]
pub async fn install_component(
    config: State<'_, SharedConfig>,
    app_handle: tauri::AppHandle,
    component: String,
) -> CmdResult<()> {
    let found = components::find(&component).ok_or("unknown component")?;
    let roots = layout_roots(config.inner()).await;
    let job = Job::start(&component).map_err(to_cmd_err)?;
    let catalog = current_module().artifacts();
    let was_ready = found.info(catalog, &roots).state == InstallState::Ready;
    let mut progress = emit_progress(app_handle.clone(), component);
    found.install(catalog, &roots, &job, &mut progress).await.map_err(to_cmd_err)?;
    if was_ready {
        return Ok(());
    }
    start_component(&app_handle, found.id).await
}

/// Put newly installed files to use, so that the app need not be restarted.
async fn start_component(app: &tauri::AppHandle, id: &str) -> CmdResult<()> {
    let sidecars = app.state::<SharedSidecars>().inner().clone();
    let config = app.state::<SharedConfig>().inner().clone();
    match id {
        "engine" => {
            let agent = app.state::<SharedAgent>().inner().clone();
            // In the background, because it waits for a reply in progress.
            tauri::async_runtime::spawn(async move {
                let restart = async {
                    let cfg = config.read().await.clone();
                    sidecars.start_chat(ChatLaunch::from_config(&cfg)).await;
                    sidecars.restart_embed(&cfg).await;
                };
                match agent {
                    Ok(agent) => agent.between_replies(restart).await,
                    Err(_) => restart.await,
                }
            });
            Ok(())
        }
        "memory" => {
            let cfg = config.read().await.clone();
            sidecars.restart_embed(&cfg).await;
            Ok(())
        }
        "voice-input" => {
            let app = app.clone();
            tokio::task::spawn_blocking(move || crate::load_stt_engine(&app))
                .await
                .map_err(to_cmd_err)?
                .map_err(|e| format!("Voice typing is installed but could not be started. {e}"))
        }
        // Spoken replies start a new process each time.
        _ => Ok(()),
    }
}

/// Download a curated chat model, resuming if part of it is already there.
/// Returns the file's path; the caller loads it with `swap_model`.
#[tauri::command]
pub async fn download_chat_model(
    config: State<'_, SharedConfig>,
    app_handle: tauri::AppHandle,
    model_id: String,
) -> CmdResult<String> {
    let model = chat_models::find(&model_id).ok_or("unknown chat model")?;
    let models_dir = config.read().await.models_dir.clone();
    let job = Job::start(&model_id).map_err(to_cmd_err)?;
    let mut progress = emit_progress(app_handle, model_id);
    let path = chat_models::download_model(model, &models_dir, &job, &mut progress)
        .await
        .map_err(to_cmd_err)?;
    Ok(path.to_string_lossy().into_owned())
}

/// Stop a running `install_component` or `download_chat_model`.
#[tauri::command]
pub async fn cancel_download(id: String) -> CmdResult<()> {
    Job::cancel(&id);
    Ok(())
}

/// Delete the partly downloaded file of a chat model to free the space.
#[tauri::command]
pub async fn discard_model_download(
    config: State<'_, SharedConfig>,
    model_id: String,
) -> CmdResult<()> {
    let model = chat_models::find(&model_id).ok_or("unknown chat model")?;
    let _job = Job::start(&model_id).map_err(to_cmd_err)?;
    let dest = config.read().await.models_dir.join(model.file_name);
    match std::fs::remove_file(download::partial_path(&dest, &model.pin)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(to_cmd_err(e)),
        _ => Ok(()),
    }
}

/// Open a native file-picker filtered to .gguf files.
/// Returns the absolute path the user chose, or null if they cancelled.
#[tauri::command]
pub async fn pick_model_file(app_handle: tauri::AppHandle) -> CmdResult<Option<String>> {
    // The blocking dialog call must run outside the async executor
    let path = tokio::task::spawn_blocking(move || {
        app_handle
            .dialog()
            .file()
            .add_filter("GGUF Model", &["gguf"])
            .blocking_pick_file()
    })
    .await
    .map_err(to_cmd_err)?;

    Ok(path.map(|p| p.to_string()))
}

/// Check system-level prerequisites (detect + suggest). Returns structured rows
/// plus the legacy flat fields for existing UI.
#[tauri::command]
pub async fn check_system_deps() -> CmdResult<SystemDeps> {
    let platform = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
    .to_string();

    let vcredist_present = {
        #[cfg(target_os = "windows")]
        {
            std::path::Path::new("C:\\Windows\\System32\\VCRUNTIME140_1.dll").exists()
        }
        #[cfg(not(target_os = "windows"))]
        {
            true
        }
    };

    let vulkan_ok = detect_vulkan();
    let (llama_server_ok, llama_server_msg) = test_llama_binary().await;
    let report = crate::setup::report_from_live(
        &platform,
        vcredist_present,
        vulkan_ok,
        llama_server_ok,
        llama_server_msg.clone(),
    );
    Ok(SystemDeps::from_report(report, llama_server_msg))
}

fn detect_vulkan() -> bool {
    #[cfg(target_os = "windows")]
    {
        return std::path::Path::new("C:\\Windows\\System32\\vulkan-1.dll").exists();
    }
    #[cfg(target_os = "linux")]
    {
        // Loader SONAME — present with mesa-vulkan / amdvlk / nvidia proprietary
        for candidate in [
            "/usr/lib/libvulkan.so.1",
            "/usr/lib64/libvulkan.so.1",
            "/usr/lib/x86_64-linux-gnu/libvulkan.so.1",
        ] {
            if std::path::Path::new(candidate).exists() {
                return true;
            }
        }
        // Fallback: any ICD json under the standard paths
        for dir in [
            "/usr/share/vulkan/icd.d",
            "/etc/vulkan/icd.d",
            "/usr/lib/x86_64-linux-gnu/GL/vulkan/icd.d",
        ] {
            if let Ok(rd) = std::fs::read_dir(dir) {
                if rd.filter_map(Result::ok).any(|e| {
                    e.path().extension().and_then(|x| x.to_str()) == Some("json")
                }) {
                    return true;
                }
            }
        }
        false
    }
    #[cfg(target_os = "macos")]
    {
        // MoltenVK / system Metal path — llama.cpp uses Metal, treat as ok
        true
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        false
    }
}

/// Run `llama-server --version` to verify libs resolve and the binary starts.
async fn test_llama_binary() -> (bool, String) {
    let binary = match crate::find_sidecar("llama-server") {
        Some(b) => b,
        None => return (false, "The chat engine is not installed".to_string()),
    };
    let lib_dir = binary.parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(crate::binaries_dir);

    let mut cmd = tokio::process::Command::new(&binary);
    cmd.arg("--version").current_dir(&lib_dir);

    #[cfg(target_os = "windows")]
    {
        let current_path = std::env::var("PATH").unwrap_or_default();
        cmd.env("PATH", format!("{};{}", lib_dir.display(), current_path));
    }
    #[cfg(target_os = "linux")]
    {
        let current = std::env::var("LD_LIBRARY_PATH").unwrap_or_default();
        let path = if current.is_empty() {
            lib_dir.display().to_string()
        } else {
            format!("{}:{}", lib_dir.display(), current)
        };
        cmd.env("LD_LIBRARY_PATH", path);
    }
    #[cfg(target_os = "macos")]
    {
        let current = std::env::var("DYLD_LIBRARY_PATH").unwrap_or_default();
        let path = if current.is_empty() {
            lib_dir.display().to_string()
        } else {
            format!("{}:{}", lib_dir.display(), current)
        };
        cmd.env("DYLD_LIBRARY_PATH", path);
    }

    let result = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        cmd.output(),
    )
    .await;

    match result {
        Ok(Ok(out)) => {
            let code = out.status.code().unwrap_or(-1);
            if out.status.success() || code == 0 {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let text = if text.is_empty() {
                    String::from_utf8_lossy(&out.stderr).trim().to_string()
                } else {
                    text
                };
                (true, format!("OK — {}", text.lines().next().unwrap_or("ready")))
            } else {
                #[cfg(target_os = "windows")]
                {
                    let desc = match code as u32 {
                        0xC0000135 => "a DLL is missing; install the Visual C++ Redistributable".to_string(),
                        0xC0000139 => "DLL version mismatch — install Visual C++ Redistributable".to_string(),
                        0xC0000005 => "crash (access violation)".to_string(),
                        _ => format!("exited with code {code:#X}"),
                    };
                    (false, desc)
                }
                #[cfg(not(target_os = "windows"))]
                {
                    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    let msg = if err.is_empty() {
                        format!("exited with code {code}")
                    } else {
                        err.lines().next().unwrap_or("failed").to_string()
                    };
                    (false, msg)
                }
            }
        }
        Ok(Err(e)) => (false, format!("failed to launch: {e}")),
        Err(_) => (true, "OK — timed out waiting for --version (normal for some builds)".to_string()),
    }
}
