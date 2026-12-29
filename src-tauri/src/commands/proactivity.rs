use super::*;
use crate::config::ProactivityConfig;
use crate::proactivity::{Followup, FollowupBook};

/// Pending follow-ups, soonest first.
#[tauri::command]
pub async fn list_followups(proactivity: State<'_, SharedProactivity>) -> CmdResult<Vec<Followup>> {
    Ok(proactivity.pending().await)
}

#[tauri::command]
pub async fn cancel_followup(proactivity: State<'_, SharedProactivity>, id: String) -> CmdResult<()> {
    match proactivity.cancel(&id).await {
        Ok(true) => Ok(()),
        Ok(false) => Err("That follow-up is no longer pending.".into()),
        Err(e) => Err(to_cmd_err(e)),
    }
}

/// Deliver a follow-up now. It arrives as a `proactive_message` event.
#[tauri::command]
pub async fn fire_followup_now(proactivity: State<'_, SharedProactivity>, id: String) -> CmdResult<()> {
    proactivity.fire_now(&id).map_err(to_cmd_err)
}

#[tauri::command]
pub async fn get_proactivity_settings(config: State<'_, SharedConfig>) -> CmdResult<ProactivityConfig> {
    Ok(config.read().await.proactivity.clone())
}

#[tauri::command]
pub async fn set_proactivity_settings(
    config: State<'_, SharedConfig>,
    proactivity: State<'_, SharedProactivity>,
    app_handle: tauri::AppHandle,
    settings: ProactivityConfig,
) -> CmdResult<()> {
    settings.validate()?;
    let path = app_handle.path().app_config_dir().map_err(to_cmd_err)?.join("config.json");
    {
        let mut cfg = config.write().await;
        let mut next = cfg.clone();
        next.proactivity = settings;
        next.save(&path).map_err(|e| format!("the settings could not be saved: {e}"))?;
        *cfg = next;
    }
    proactivity.reconsider();
    Ok(())
}

/// The UI calls this once it listens for `proactive_message`.
#[tauri::command]
pub async fn proactivity_ready(proactivity: State<'_, SharedProactivity>) -> CmdResult<()> {
    proactivity.ui_ready();
    Ok(())
}

/// Really stop, including the model servers, even when closing the window would not.
#[tauri::command]
pub async fn quit_app(app_handle: tauri::AppHandle) -> CmdResult<()> {
    app_handle.exit(0);
    Ok(())
}
