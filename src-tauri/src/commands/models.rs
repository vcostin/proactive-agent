use super::*;

/// Unload the current chat model: kills the server, clears config, returns to setup wizard.
#[tauri::command]
pub async fn clear_model(
    config: State<'_, SharedConfig>,
    chat_child: State<'_, SharedChatChild>,
    app_handle: tauri::AppHandle,
) -> CmdResult<()> {
    // Kill the running chat server
    {
        let mut guard = chat_child.lock().await;
        if let Some(mut child) = guard.take() {
            let _ = child.kill().await;
        }
    }
    // Clear from persisted config
    {
        let mut cfg = config.write().await;
        cfg.chat_model = String::new();
        if let Ok(config_path) = app_handle.path().app_config_dir() {
            let _ = cfg.save(&config_path.join("config.json"));
        }
    }
    Ok(())
}

/// Hot-swap the loaded chat model without restarting.
/// `model_path` is the absolute path to the .gguf file.
/// Kills any running chat llama-server and starts a new one.
#[tauri::command]
pub async fn swap_model(
    config: State<'_, SharedConfig>,
    event_log: State<'_, SharedEventLog>,
    chat_child: State<'_, SharedChatChild>,
    process_pids: State<'_, SharedProcessPids>,
    app_handle: tauri::AppHandle,
    model_path: String,
) -> CmdResult<()> {
    // Security: validate path before accepting it
    let path = std::path::Path::new(&model_path);
    if !path.is_absolute() {
        return Err("model_path must be an absolute path".to_string());
    }
    if path.extension().and_then(|e| e.to_str()) != Some("gguf") {
        return Err("model_path must point to a .gguf file".to_string());
    }
    if !path.is_file() {
        return Err("model file does not exist".to_string());
    }

    let port = {
        let mut cfg = config.write().await;
        cfg.chat_model = model_path.clone();
        if let Ok(config_path) = app_handle.path().app_config_dir() {
            let _ = cfg.save(&config_path.join("config.json"));
        }
        cfg.llama_port
    };

    // Start (or restart) the llama-server process with the new model
    crate::start_chat_server(
        model_path,
        port,
        event_log.inner().clone(),
        chat_child.inner().clone(),
        process_pids.inner().clone(),
    );

    Ok(())
}

#[tauri::command]
pub async fn list_models(config: State<'_, SharedConfig>) -> CmdResult<Vec<ModelInfo>> {
    let (models_dir, active_model) = {
        let cfg = config.read().await;
        (cfg.models_dir.clone(), cfg.chat_model.clone())
    };

    // Always include the currently active model even if it's outside models_dir
    let mut extra: Vec<ModelInfo> = vec![];
    if !active_model.is_empty() {
        let p = std::path::Path::new(&active_model);
        if p.exists() && p.parent() != Some(&models_dir) {
            let meta = std::fs::metadata(p).ok();
            let (quant, param) = ModelInfo::parse_filename(
                p.file_name().and_then(|n| n.to_str()).unwrap_or(""),
            );
            extra.push(ModelInfo {
                filename: active_model.clone(),
                quant_type: quant,
                param_count: param,
                file_size_bytes: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                last_modified: meta
                    .and_then(|m| m.modified().ok())
                    .map(|t| {
                        let secs = t.duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default().as_secs();
                        chrono::DateTime::from_timestamp(secs as i64, 0).unwrap_or_default()
                    })
                    .unwrap_or_default(),
            });
        }
    }

    let models_dir = models_dir;

    if !models_dir.exists() {
        return Ok(vec![]);
    }

    let mut models = Vec::new();
    let entries =
        std::fs::read_dir(&models_dir).map_err(|e| format!("cannot read models dir: {e}"))?;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("gguf") {
            continue;
        }
        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();

        let meta = entry.metadata().map_err(to_cmd_err)?;
        let file_size_bytes = meta.len();
        let last_modified = meta
            .modified()
            .map(|t| {
                let secs = t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
                chrono::DateTime::from_timestamp(secs as i64, 0).unwrap_or_default()
            })
            .unwrap_or_default();

        let (quant_type, param_count) = ModelInfo::parse_filename(&filename);
        models.push(ModelInfo { filename, quant_type, param_count, file_size_bytes, last_modified });
    }

    models.sort_by(|a, b| a.filename.cmp(&b.filename));
    models.extend(extra);
    Ok(models)
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct GenSettings {
    pub temperature: f32,
    pub top_p: f32,
    pub context_window_tokens: usize,
}

#[tauri::command]
pub async fn get_gen_settings(config: State<'_, SharedConfig>) -> CmdResult<GenSettings> {
    let cfg = config.read().await;
    Ok(GenSettings {
        temperature: cfg.temperature,
        top_p: cfg.top_p,
        context_window_tokens: cfg.context_window_tokens,
    })
}

#[tauri::command]
pub async fn set_gen_settings(
    config: State<'_, SharedConfig>,
    app_handle: tauri::AppHandle,
    settings: GenSettings,
) -> CmdResult<()> {
    let mut cfg = config.write().await;
    cfg.temperature = settings.temperature.clamp(0.0, 2.0);
    cfg.top_p = settings.top_p.clamp(0.0, 1.0);
    cfg.context_window_tokens = settings.context_window_tokens.clamp(512, 131_072);
    if let Ok(config_path) = app_handle.path().app_config_dir() {
        let _ = cfg.save(&config_path.join("config.json"));
    }
    Ok(())
}
