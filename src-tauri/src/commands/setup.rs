use super::*;

/// Compare the SHA256 of `data` against a lowercase hex string.
/// Returns false if the hash doesn't match OR if `expected` is not valid 64-char hex.
#[cfg(target_os = "windows")]
fn verify_sha256(data: &[u8], expected_hex: &str) -> bool {
    use sha2::{Digest, Sha256};
    if expected_hex.len() != 64 { return false; }
    let digest = Sha256::digest(data);
    let actual = digest.iter().fold(String::with_capacity(64), |mut s, b| {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
        s
    });
    actual == expected_hex
}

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
    Ok(crate::setup::build_setup_status(
        &cfg.chat_model,
        &cfg.models_dir,
        &crate::binaries_dir(),
        data_dir,
    ))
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

/// JSON projection of the current Platform-module catalog (Developer setup consumer).
#[tauri::command]
pub async fn get_artifact_catalog() -> CmdResult<crate::platform::artifact::CatalogProjection> {
    let module = crate::platform::current_module();
    Ok(crate::platform::artifact::project_catalog(
        module.id().as_str(),
        module.artifacts(),
    ))
}

/// Check which sidecar binaries are present without triggering a download.
#[tauri::command]
pub async fn check_binaries_ready() -> CmdResult<crate::binary_store::BinariesStatus> {
    Ok(crate::binary_store::check_binaries())
}

/// Download llama-server and piper for the current OS/arch.
/// Emits `download_progress` events. Parakeet is excluded — no public release URL.
#[tauri::command]
pub async fn download_required_binaries(app_handle: tauri::AppHandle) -> CmdResult<()> {
    crate::binary_store::download_all(&app_handle)
        .await
        .map_err(to_cmd_err)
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

/// Download app-managed models from the current Platform-module catalog
/// (embed + Host STT assets with Url sources). Idempotent when files exist.
/// Emits `download_progress` events.
#[tauri::command]
pub async fn download_required_models(
    config: State<'_, SharedConfig>,
    app_handle: tauri::AppHandle,
) -> CmdResult<()> {
    let models_dir = {
        let cfg = config.read().await;
        cfg.models_dir.clone()
    };

    std::fs::create_dir_all(&models_dir).map_err(to_cmd_err)?;
    let roots = crate::platform::LayoutRoots {
        binaries: crate::binaries_dir(),
        models: models_dir,
    };

    let module = crate::platform::current_module();
    let client = reqwest::Client::new();

    for def in module.artifacts() {
        let url = match &def.source {
            crate::platform::ArtifactSource::Url { url } => *url,
            _ => continue,
        };
        // Wizard model step: embed + STT files (not TTS voice — out of Host bar)
        if !matches!(
            def.id,
            "embed-model" | "stt-encoder" | "stt-decoder" | "stt-vocab"
        ) {
            continue;
        }

        let dest = roots.resolve(def);
        crate::platform::artifact::ensure_dest_dir(&dest).map_err(to_cmd_err)?;

        if dest.exists() {
            let len = dest.metadata().map(|m| m.len()).unwrap_or(0);
            let _ = app_handle.emit(
                "download_progress",
                DownloadProgress {
                    filename: def.filename.to_string(),
                    downloaded: len,
                    total: len,
                    done: true,
                    voice_id: None,
                },
            );
            continue;
        }

        // Download to a temp file first so a partial failure does not destroy
        // a previously-good artifact (none here) and leaves incomplete files aside.
        let tmp = dest.with_extension("download-partial");
        let resp = client.get(url).send().await.map_err(to_cmd_err)?;
        let total = resp.content_length().unwrap_or(0);
        let mut downloaded = 0u64;
        let mut stream = resp.bytes_stream();
        let mut file = tokio::fs::File::create(&tmp).await.map_err(to_cmd_err)?;

        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(to_cmd_err)?;
            tokio::io::AsyncWriteExt::write_all(&mut file, &chunk)
                .await
                .map_err(to_cmd_err)?;
            downloaded += chunk.len() as u64;
            let _ = app_handle.emit(
                "download_progress",
                DownloadProgress {
                    filename: def.filename.to_string(),
                    downloaded,
                    total,
                    done: false,
                    voice_id: None,
                },
            );
        }
        drop(file);
        tokio::fs::rename(&tmp, &dest).await.map_err(to_cmd_err)?;

        let _ = app_handle.emit(
            "download_progress",
            DownloadProgress {
                filename: def.filename.to_string(),
                downloaded,
                total,
                done: true,
                voice_id: None,
            },
        );
    }

    Ok(())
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
        return false;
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
        None => return (false, "binary not found — open Setup repair to restore app-managed artifacts".to_string()),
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
                        0xC0000135 => "DLL not found — open Setup repair or install Visual C++ Redistributable".to_string(),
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

/// Download and silently install the Visual C++ Redistributable 2022 x64.
/// Emits `download_progress` events during download. Windows only.
#[tauri::command]
pub async fn install_vcredist(app_handle: tauri::AppHandle) -> CmdResult<()> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app_handle;
        return Err("Visual C++ Redistributable is Windows-only — not needed on this OS".into());
    }

    #[cfg(target_os = "windows")]
    {
    let url = crate::constants::VCREDIST_URL;
    let dest = std::env::temp_dir().join("vc_redist.x64.exe");

    // Download
    let client = reqwest::Client::new();
    let resp = client.get(url).send().await.map_err(to_cmd_err)?;
    let total = resp.content_length().unwrap_or(0);
    let mut downloaded = 0u64;
    let mut file = tokio::fs::File::create(&dest).await.map_err(to_cmd_err)?;
    let mut stream = resp.bytes_stream();

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(to_cmd_err)?;
        tokio::io::AsyncWriteExt::write_all(&mut file, &chunk).await.map_err(to_cmd_err)?;
        downloaded += chunk.len() as u64;
        let _ = app_handle.emit("download_progress", DownloadProgress {
            filename: "vc_redist.x64.exe".to_string(),
            downloaded,
            total,
            done: false,
            voice_id: None,
        });
    }
    drop(file);

    // Security: verify SHA256 before executing the downloaded binary.
    // Pin to a specific VCRedist version + hash rather than blindly running whatever aka.ms serves.
    // Hash + URL are in constants.rs — update both together when pinning a new version.
    let file_bytes = tokio::fs::read(&dest).await.map_err(to_cmd_err)?;
    if !verify_sha256(&file_bytes, crate::constants::VCREDIST_SHA256) {
        let _ = tokio::fs::remove_file(&dest).await;
        return Err(format!("VCRedist integrity check failed — file removed for safety. \
                    Retry or install manually from {}", crate::constants::VCREDIST_URL));
    }

    // Silent install
    let status = tokio::process::Command::new(&dest)
        .args(["/install", "/quiet", "/norestart"])
        .status()
        .await
        .map_err(to_cmd_err)?;

    let _ = app_handle.emit("download_progress", DownloadProgress {
        filename: "vc_redist.x64.exe".to_string(),
        downloaded,
        total,
        done: true,
        voice_id: None,
    });

    // Exit code 0 = success, 3010 = success + reboot suggested (not required)
    match status.code() {
        Some(0) | Some(3010) => {
            // VCRedist updated the DLLs in System32 — copy them into binaries/ too.
            // This ensures our sidecars find the correct version in their own directory
            // (exe directory has highest DLL search priority) regardless of what else
            // is on the system PATH.
            copy_vcredist_dlls_to_binaries();
            Ok(())
        }
        code => Err(format!("installer exited with code {code:?}")),
    }
    } // cfg windows
}

/// Copy the Visual C++ runtime DLLs from System32 into our binaries/ directory.
/// Called automatically after VCRedist install and can be triggered manually.
#[cfg(target_os = "windows")]
fn copy_vcredist_dlls_to_binaries() {
    let root = crate::binaries_dir();
    let system32 = std::path::Path::new("C:\\Windows\\System32");
    let dlls = [
        "VCRUNTIME140.dll", "VCRUNTIME140_1.dll",
        "MSVCP140.dll", "MSVCP140_2.dll", "CONCRT140.dll",
    ];
    // Copy into every sidecar subdirectory so each exe finds the correct version
    let targets: Vec<std::path::PathBuf> = [
        root.join("llama"),
        root.clone(),   // legacy flat layout fallback
    ]
    .into_iter()
    .filter(|p| p.exists())
    .collect();

    for dll in &dlls {
        let src = system32.join(dll);
        if src.exists() {
            for dir in &targets {
                let _ = std::fs::copy(&src, dir.join(dll));
            }
        }
    }
}

/// Open a new console window that runs llama-server --version directly.
/// Windows shows a GUI popup naming the exact DLL and function that is
/// missing before the process even starts — this is the definitive diagnostic.
/// Dev-only — stripped from release builds.
#[cfg(debug_assertions)]
#[tauri::command]
pub async fn open_llama_diagnostic() -> CmdResult<()> {
    let binary = crate::find_sidecar("llama-server")
        .ok_or_else(|| "llama-server not found — run: npm run setup".to_string())?;
    let dll_dir = binary.parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(crate::binaries_dir);
    let binary_name = binary.file_name()
        .and_then(|n| n.to_str()).unwrap_or("llama-server.exe").to_string();

    // Write a batch file — avoids every cmd.exe inline quoting issue
    let bat = std::env::temp_dir().join("proactive_agent_diag.bat");
    let content = format!(
        "@echo off\r\ncd /d \"{dir}\"\r\necho.\r\necho Dir:  {dir}\r\necho Exe:  {name}\r\necho.\r\n{name} --version\r\necho.\r\nif %ERRORLEVEL% neq 0 (\r\n    echo FAILED  exit code: %ERRORLEVEL%\r\n    echo If a popup appeared, note the DLL name it mentions.\r\n) else (\r\n    echo OK  binary works!\r\n)\r\necho.\r\npause\r\n",
        dir  = dll_dir.display(),
        name = binary_name,
    );
    std::fs::write(&bat, content).map_err(to_cmd_err)?;

    // Spawn cmd.exe /K <bat> with CREATE_NEW_CONSOLE so it opens in its own window.
    // Using std::process::Command (not tokio) so we can set Windows creation flags.
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        std::process::Command::new("cmd")
            .arg("/K")
            .arg(&bat)
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
            .map_err(to_cmd_err)?;
    }
    #[cfg(target_os = "macos")]
    {
        let sh = std::env::temp_dir().join("proactive_agent_diag.sh");
        let sh_content = format!(
            "#!/bin/sh\ncd '{}'\nexport DYLD_LIBRARY_PATH=\"{}:${{DYLD_LIBRARY_PATH:-}}\"\necho 'Testing: {}'\n'{}' --version\necho 'Exit: '$?\nread -p 'Press Enter to close'\n",
            dll_dir.display(), dll_dir.display(), binary_name, binary.display()
        );
        std::fs::write(&sh, &sh_content).map_err(to_cmd_err)?;
        let _ = std::process::Command::new("chmod").args(["+x", sh.to_str().unwrap_or("")]).status();
        std::process::Command::new("open")
            .args(["-a", "Terminal", sh.to_str().unwrap_or("")])
            .spawn()
            .map_err(to_cmd_err)?;
    }
    #[cfg(target_os = "linux")]
    {
        let sh = std::env::temp_dir().join("proactive_agent_diag.sh");
        let sh_content = format!(
            "#!/bin/sh\ncd '{}'\nexport LD_LIBRARY_PATH=\"{}:${{LD_LIBRARY_PATH:-}}\"\necho 'Testing: {}'\n'{}' --version\necho 'Exit: '$?\nread -p 'Press Enter to close'\n",
            dll_dir.display(), dll_dir.display(), binary_name, binary.display()
        );
        std::fs::write(&sh, &sh_content).map_err(to_cmd_err)?;
        let _ = std::process::Command::new("chmod").args(["+x", sh.to_str().unwrap_or("")]).status();
        let terminals: &[(&str, &[&str])] = &[
            ("xdg-terminal-exec", &[sh.to_str().unwrap_or("")]),
            ("gnome-terminal", &["--", sh.to_str().unwrap_or("")]),
            ("konsole", &["-e", sh.to_str().unwrap_or("")]),
            ("xterm", &["-e", sh.to_str().unwrap_or("")]),
        ];
        let mut launched = false;
        for (bin, args) in terminals {
            if std::process::Command::new(bin).args(*args).spawn().is_ok() {
                launched = true;
                break;
            }
        }
        if !launched {
            let out = std::process::Command::new(&binary)
                .arg("--version")
                .current_dir(&dll_dir)
                .env("LD_LIBRARY_PATH", dll_dir.display().to_string())
                .output()
                .map_err(to_cmd_err)?;
            return Err(format!(
                "no terminal found; probe exit {}: {}",
                out.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&out.stdout)
            ));
        }
    }

    Ok(())
}
