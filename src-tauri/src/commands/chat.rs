use super::*;
use crate::orchestrator::adapter::Delta;
use crate::orchestrator::{ChatEvent, ChatTurn, EventSink};

/// 32 KB is generous for any real message.
const MAX_MESSAGE_BYTES: usize = 32 * 1024;

/// Answer a message. Progress arrives as `chat_state`, `chat_delta` and `chat_web` events; the returned
/// turn is the final text. Waits for a loading model and for a reply already in progress.
#[tauri::command]
pub async fn send_message(
    agent: State<'_, SharedAgent>,
    app_handle: tauri::AppHandle,
    message: String,
) -> CmdResult<ChatTurn> {
    if message.len() > MAX_MESSAGE_BYTES {
        return Err(format!("The message is too long ({} KB, at most 32 KB).", message.len() / 1024));
    }
    let on_event: EventSink = Arc::new(move |event| {
        let _ = match event {
            ChatEvent::State(state) => app_handle.emit("chat_state", serde_json::json!({ "state": state })),
            ChatEvent::Web(steps) => app_handle.emit("chat_web", steps),
            ChatEvent::Correction(turn) => app_handle.emit("proactive_message", turn),
            ChatEvent::Delta(delta) => {
                let (kind, text) = match delta {
                    Delta::Reasoning(text) => ("reasoning", text),
                    Delta::Content(text) => ("content", text),
                };
                app_handle.emit("chat_delta", serde_json::json!({ "kind": kind, "text": text }))
            }
        };
    });
    get_agent(&agent)?.send_message(message, on_event).await.map_err(describe)
}

/// End the reply in progress. `send_message` then returns the text so far, marked stopped.
#[tauri::command]
pub async fn stop_generation(agent: State<'_, SharedAgent>) -> CmdResult<()> {
    get_agent(&agent)?.stop_generation();
    Ok(())
}

/// The latest turns, oldest first. Fails if memory could not be opened.
#[tauri::command]
pub async fn get_history(agent: State<'_, SharedAgent>, limit: usize) -> CmdResult<Vec<ChatTurn>> {
    get_agent(&agent)?.history(limit.min(20_000)).map_err(describe)
}

/// Forget every turn and fact. A reply in progress is dropped.
#[tauri::command]
pub async fn reset_chat(agent: State<'_, SharedAgent>) -> CmdResult<()> {
    get_agent(&agent)?.reset().await.map_err(describe)
}

#[tauri::command]
pub async fn get_last_context(agent: State<'_, SharedAgent>) -> CmdResult<Option<AssembledContext>> {
    Ok(get_agent(&agent)?.last_context())
}

/// An error with its causes: "chat model is not reachable: connection refused".
fn describe(e: anyhow::Error) -> String {
    format!("{e:#}")
}
