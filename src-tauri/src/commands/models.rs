use super::*;
use std::path::{Path, PathBuf};

use crate::constants::RETIRED_EMBED_MODEL_FILES;
use crate::sidecars::{ChatLaunch, MIN_CONTEXT};

fn save_config(config: &crate::config::AppConfig, app_handle: &tauri::AppHandle) -> CmdResult<()> {
    let dir = app_handle.path().app_config_dir().map_err(to_cmd_err)?;
    config.save(&dir.join("config.json")).map_err(|e| format!("The settings could not be saved: {e:#}"))
}

/// Unload the current chat model: stops the server, clears config, returns to setup wizard.
#[tauri::command]
pub async fn clear_model(
    agent: State<'_, SharedAgent>,
    config: State<'_, SharedConfig>,
    sidecars: State<'_, SharedSidecars>,
    app_handle: tauri::AppHandle,
) -> CmdResult<()> {
    if let Ok(agent) = agent.inner() {
        agent.stop_generation();
    }
    sidecars.start_chat(None).await;
    let mut cfg = config.write().await;
    cfg.chat_model = String::new();
    save_config(&cfg, &app_handle)
}

/// Load another chat model, or restart the current one. A reply in progress ends with the
/// text it has. Returns once the server is launched; it then takes a while to load.
#[tauri::command]
pub async fn swap_model(
    agent: State<'_, SharedAgent>,
    config: State<'_, SharedConfig>,
    sidecars: State<'_, SharedSidecars>,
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

    let cfg = {
        let mut cfg = config.write().await;
        cfg.chat_model = model_path;
        save_config(&cfg, &app_handle)?;
        cfg.clone()
    };
    if let Ok(agent) = agent.inner() {
        agent.stop_generation();
    }
    // In the background: stopping the old server can take a few seconds. The embedding
    // server is included because after a first setup its model has only just arrived.
    let sidecars = sidecars.inner().clone();
    tauri::async_runtime::spawn(async move { sidecars.start_all(&cfg).await });
    Ok(())
}

/// Chat models the user can switch to, by filename.
#[tauri::command]
pub async fn list_models(config: State<'_, SharedConfig>) -> CmdResult<Vec<ModelInfo>> {
    let cfg = config.read().await;
    chat_models(&cfg.models_dir, &cfg.embed_model_file, &cfg.chat_model)
}

/// The `.gguf` files in `models_dir` except embedding models, plus the active model
/// wherever it is.
fn chat_models(models_dir: &Path, embed_file: &str, active: &str) -> CmdResult<Vec<ModelInfo>> {
    let mut paths = Vec::new();
    if models_dir.is_dir() {
        let dir = std::path::absolute(models_dir).map_err(to_cmd_err)?;
        for entry in std::fs::read_dir(&dir).map_err(|e| format!("cannot read models dir: {e}"))?.flatten() {
            let path = entry.path();
            let is_model = path.extension().is_some_and(|e| e == "gguf") && path.is_file();
            let embeds = |n: &str| n == embed_file || RETIRED_EMBED_MODEL_FILES.contains(&n);
            if is_model && !path.file_name().and_then(|n| n.to_str()).is_some_and(embeds) {
                paths.push(path);
            }
        }
    }
    let active = Path::new(active);
    let same = |p: &PathBuf| p == active || matches!((p.canonicalize(), active.canonicalize()), (Ok(a), Ok(b)) if a == b);
    if active.is_file() && !paths.iter().any(same) {
        paths.push(active.to_path_buf());
    }
    let mut models: Vec<ModelInfo> = paths.iter().map(|p| ModelInfo::from_path(p)).collect();
    models.sort_by(|a, b| a.filename.cmp(&b.filename));
    Ok(models)
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct GenSettings {
    pub temperature: f32,
    pub top_p: f32,
    pub context_window_tokens: usize,
    #[serde(default)]
    pub thinking: bool,
    /// `null` lets llama.cpp decide.
    #[serde(default)]
    pub gpu_layers: Option<u32>,
}

#[tauri::command]
pub async fn get_gen_settings(config: State<'_, SharedConfig>) -> CmdResult<GenSettings> {
    let cfg = config.read().await;
    Ok(GenSettings {
        temperature: cfg.temperature,
        top_p: cfg.top_p,
        context_window_tokens: cfg.context_window_tokens,
        thinking: cfg.thinking,
        gpu_layers: cfg.gpu_layers,
    })
}

/// Apply settings. A new context size or GPU split restarts the model server, after any
/// reply in progress.
#[tauri::command]
pub async fn set_gen_settings(
    agent: State<'_, SharedAgent>,
    config: State<'_, SharedConfig>,
    sidecars: State<'_, SharedSidecars>,
    app_handle: tauri::AppHandle,
    settings: GenSettings,
) -> CmdResult<()> {
    let (before, after) = {
        let mut cfg = config.write().await;
        let before = ChatLaunch::from_config(&cfg);
        cfg.temperature = settings.temperature.clamp(0.0, 2.0);
        cfg.top_p = settings.top_p.clamp(0.0, 1.0);
        cfg.context_window_tokens = settings.context_window_tokens.clamp(MIN_CONTEXT, 131_072);
        cfg.thinking = settings.thinking;
        cfg.gpu_layers = settings.gpu_layers;
        save_config(&cfg, &app_handle)?;
        (before, ChatLaunch::from_config(&cfg))
    };
    if before != after {
        let (agent, config) = (agent.inner().clone(), config.inner().clone());
        let sidecars = sidecars.inner().clone();
        tauri::async_runtime::spawn(async move {
            // Read the settings again when it is time: they may have changed meanwhile.
            let restart = async { sidecars.start_chat(ChatLaunch::from_config(&*config.read().await)).await };
            match agent {
                Ok(agent) => agent.between_replies(restart).await,
                Err(_) => restart.await,
            }
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_are_listed_with_usable_paths_and_the_active_one_once() {
        let root = std::env::temp_dir().join(format!("pa-models-{}", uuid::Uuid::new_v4()));
        let (inside, outside) = (root.join("models"), root.join("elsewhere"));
        for (dir, name) in [(&inside, "b-8B-Q4_K_M.gguf"), (&inside, "embed.gguf"), (&inside, "notes.txt"), (&outside, "a.gguf")] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(name), "x").unwrap();
        }
        let list = |dir: &Path, active: &Path| -> Vec<String> {
            let models = chat_models(dir, "embed.gguf", &active.to_string_lossy()).unwrap();
            // Whatever is listed must be accepted by `swap_model`.
            assert!(models.iter().all(|m| Path::new(&m.path).is_absolute() && Path::new(&m.path).is_file()));
            models.into_iter().map(|m| m.filename).collect()
        };
        assert_eq!(list(&inside, &inside.join("b-8B-Q4_K_M.gguf")), ["b-8B-Q4_K_M.gguf"]);
        assert_eq!(list(&inside, &outside.join("a.gguf")), ["a.gguf", "b-8B-Q4_K_M.gguf"]);
        assert_eq!(list(&root.join("missing"), &outside.join("a.gguf")), ["a.gguf"]);
        assert_eq!(list(&inside, Path::new("")), ["b-8B-Q4_K_M.gguf"]);
        std::fs::remove_dir_all(root).unwrap();
    }
}
