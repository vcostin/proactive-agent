use super::*;
use crate::memory::{Fact, Note};

/// Search long-term memory. An empty list means nothing matched.
#[tauri::command]
pub async fn get_memories(
    agent: State<'_, SharedAgent>,
    query: String,
) -> CmdResult<Vec<String>> {
    let memory = get_agent(&agent)?.memory();
    let recall = memory.recall(&query, 5, 5, &[]).await.map_err(to_cmd_err)?;
    Ok(recall
        .turns
        .into_iter()
        .map(|t| t.content)
        .chain(recall.facts.into_iter().map(|f| f.text))
        .chain(recall.notes.into_iter().map(|n| format!("{}: {}", n.topic, n.summary)))
        .collect())
}

/// Everything the agent has learned about the user, newest first.
#[tauri::command]
pub async fn list_facts(agent: State<'_, SharedAgent>) -> CmdResult<Vec<Fact>> {
    get_agent(&agent)?.memory().list_facts().map_err(to_cmd_err)
}

/// Succeeds as well when the fact is already gone.
#[tauri::command]
pub async fn forget_fact(agent: State<'_, SharedAgent>, id: String) -> CmdResult<()> {
    get_agent(&agent)?.memory().forget_fact(&id).map(drop).map_err(to_cmd_err)
}

/// Notes about past discussions, newest first.
#[tauri::command]
pub async fn list_notes(agent: State<'_, SharedAgent>) -> CmdResult<Vec<Note>> {
    get_agent(&agent)?.memory().list_notes().map_err(to_cmd_err)
}

/// Succeeds as well when the note is already gone.
#[tauri::command]
pub async fn forget_note(agent: State<'_, SharedAgent>, id: String) -> CmdResult<()> {
    get_agent(&agent)?.memory().forget_note(&id).map(drop).map_err(to_cmd_err)
}
