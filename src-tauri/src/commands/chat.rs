use super::*;

#[tauri::command]
pub async fn send_message(
    orchestrator: State<'_, SharedOrchestrator>,
    scheduler: State<'_, SharedScheduler>,
    app_handle: tauri::AppHandle,
    message: String,
) -> CmdResult<String> {
    // Guard against runaway input — 32 KB is generous for any real message
    const MAX_MSG_BYTES: usize = 32 * 1024;
    if message.len() > MAX_MSG_BYTES {
        return Err(format!("message too long ({} bytes, max {MAX_MSG_BYTES})", message.len()));
    }

    let mut lock = orchestrator.lock().await;
    let orch = lock.as_mut().ok_or("Orchestrator not yet initialised")?;

    let (response, deferred) =
        orch.send_message(message, &app_handle).await.map_err(to_cmd_err)?;

    if let Some(msg) = deferred {
        scheduler.lock().await.add(msg.clone());
        // Emit immediately so the debug scheduler panel updates without waiting
        let _ = app_handle.emit("scheduler_updated", ());
    }

    Ok(response)
}

/// Full reset: wipes episodic memory, semantic facts, and recent turns window.
/// The model starts completely fresh with no knowledge of past conversations.
#[tauri::command]
pub async fn reset_chat(orchestrator: State<'_, SharedOrchestrator>) -> CmdResult<()> {
    let mut lock = orchestrator.lock().await;
    if let Some(ref mut orch) = *lock {
        orch.reset_memory().map_err(to_cmd_err)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn get_last_context(
    orchestrator: State<'_, SharedOrchestrator>,
) -> CmdResult<Option<AssembledContext>> {
    Ok(orchestrator.lock().await.as_ref().and_then(|o| o.last_context.clone()))
}
