use super::*;
use crate::memory::{Fact, MemoryStore};

/// Clone the store out so a running reply never blocks memory browsing.
async fn memory_store(orchestrator: &SharedOrchestrator) -> CmdResult<MemoryStore> {
    orchestrator
        .lock()
        .await
        .as_ref()
        .map(|o| o.memory.clone())
        .ok_or_else(|| "Orchestrator not yet initialised".to_string())
}

/// Search long-term memory. An empty list means nothing matched.
#[tauri::command]
pub async fn get_memories(
    orchestrator: State<'_, SharedOrchestrator>,
    query: String,
) -> CmdResult<Vec<String>> {
    let recall =
        memory_store(&orchestrator).await?.recall(&query, 5, 5, &[]).await.map_err(to_cmd_err)?;
    Ok(recall
        .turns
        .into_iter()
        .map(|t| t.content)
        .chain(recall.facts.into_iter().map(|f| f.text))
        .collect())
}

/// Everything the agent has learned about the user, newest first.
#[tauri::command]
pub async fn list_facts(orchestrator: State<'_, SharedOrchestrator>) -> CmdResult<Vec<Fact>> {
    memory_store(&orchestrator).await?.list_facts().map_err(to_cmd_err)
}

/// Succeeds as well when the fact is already gone.
#[tauri::command]
pub async fn forget_fact(orchestrator: State<'_, SharedOrchestrator>, id: String) -> CmdResult<()> {
    memory_store(&orchestrator).await?.forget_fact(&id).map(drop).map_err(to_cmd_err)
}
