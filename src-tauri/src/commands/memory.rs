use super::*;

/// Search long-term memory. An empty list means nothing matched.
#[tauri::command]
pub async fn get_memories(
    orchestrator: State<'_, SharedOrchestrator>,
    query: String,
) -> CmdResult<Vec<String>> {
    // Clone the store out so a running reply never blocks memory browsing.
    let memory = orchestrator
        .lock()
        .await
        .as_ref()
        .map(|o| o.memory.clone())
        .ok_or("Orchestrator not yet initialised")?;
    let recall = memory.recall(&query, 5, 5, &[]).await.map_err(to_cmd_err)?;
    Ok(recall
        .turns
        .into_iter()
        .map(|t| t.content)
        .chain(recall.facts.into_iter().map(|f| f.text))
        .collect())
}
