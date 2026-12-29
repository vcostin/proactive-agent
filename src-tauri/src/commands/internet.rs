use super::*;
use crate::config::InternetConfig;
use crate::web::{Internet, Web};

#[tauri::command]
pub async fn get_internet_settings(config: State<'_, SharedConfig>) -> CmdResult<InternetConfig> {
    Ok(config.read().await.internet.clone())
}

/// Takes effect with the next message.
#[tauri::command]
pub async fn set_internet_settings(
    config: State<'_, SharedConfig>,
    app_handle: tauri::AppHandle,
    settings: InternetConfig,
) -> CmdResult<()> {
    settings.validate()?;
    let path = app_handle.path().app_config_dir().map_err(to_cmd_err)?.join("config.json");
    let mut cfg = config.write().await;
    let mut next = cfg.clone();
    next.internet = settings;
    next.save(&path).map_err(|e| format!("the settings could not be saved: {e}"))?;
    *cfg = next;
    Ok(())
}

/// Try the search with these settings, saved or not. Returns the titles found.
#[tauri::command]
pub async fn test_search(settings: InternetConfig) -> CmdResult<Vec<String>> {
    let settings = InternetConfig { search: true, ..settings };
    let hits = Internet::new().search("Moon", None, &settings).await?;
    if hits.is_empty() {
        return Err("The search service answered, but found nothing at all. Its own settings may be the reason.".into());
    }
    Ok(hits.into_iter().map(|h| h.title).collect())
}
