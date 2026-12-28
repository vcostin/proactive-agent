use super::*;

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
        .collect())
}
