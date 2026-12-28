use super::*;

#[tauri::command]
pub async fn get_system_status(
    agent: State<'_, SharedAgent>,
    config: State<'_, SharedConfig>,
    scheduler: State<'_, SharedScheduler>,
) -> CmdResult<SystemStatus> {
    let chat_model = config.read().await.chat_model.clone();
    let active_model = (!chat_model.is_empty()).then(|| ModelInfo::from_path(chat_model.as_ref()));
    // Without an agent the rest of the status is still worth showing.
    let memory = agent.as_ref().ok().map(|a| a.memory());

    Ok(SystemStatus {
        sidecars: HashMap::new(), // populated live via sidecar_health Tauri events
        active_model,
        memory: MemoryStats {
            episodic_count: memory.and_then(|m| m.turn_count().ok()).unwrap_or(0),
            semantic_count: memory.and_then(|m| m.fact_count().ok()).unwrap_or(0),
            last_write: None,
            last_distillation: None,
            last_embed_latency_ms: memory.map_or(0, |m| m.embedding.last_latency_ms()),
        },
        audio: AudioState::default(), // EXTEND: read from SharedAudioState once audio started
        scheduler: scheduler.lock().await.state(),
    })
}

/// Diagnose what is actually running on the chat server port.
/// Dev-only — stripped from release builds.
#[cfg(debug_assertions)]
#[tauri::command]
pub async fn diagnose_chat_server(
    config: State<'_, SharedConfig>,
    sidecars: State<'_, SharedSidecars>,
) -> CmdResult<String> {
    let our_pid = sidecars.chat_pid();
    let chat_state = sidecars.chat_state().borrow().clone();

    // Who owns the chat port right now, and what process is it?
    let chat_port = {
        let cfg = config.read().await;
        cfg.llama_port
    };
    let mut lookup = if cfg!(target_os = "windows") {
        let mut cmd = tokio::process::Command::new("powershell");
        cmd.args(["-Command", &format!(
            "Get-NetTCPConnection -LocalPort {chat_port} -State Listen -ErrorAction SilentlyContinue | \
             Select-Object LocalPort,OwningProcess,@{{N='ProcessName';E={{(Get-Process -Id $_.OwningProcess -ErrorAction SilentlyContinue).ProcessName}}}} | \
             Format-Table -AutoSize | Out-String"
        )]);
        cmd
    } else {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", &format!("ss -ltnp 'sport = :{chat_port}' || lsof -nP -iTCP:{chat_port} -sTCP:LISTEN")]);
        cmd
    };
    let port_info = lookup
        .output()
        .await
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|_| "lookup failed".to_string());

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .unwrap_or_default();

    let mut results = format!(
        "our chat child PID: {:?}\nstate: {:?}\nchat port: {chat_port}\n\nPort {chat_port} owner (with process name):\n{}\n",
        our_pid, chat_state, port_info
    );

    // GET endpoints
    for path in &["/health", "/props", "/v1/models", "/slots"] {
        let url = format!("http://{}:{chat_port}{path}", crate::SIDECAR_HOST);
        let resp = client.get(&url).send().await;
        match resp {
            Ok(r) => {
                let status = r.status();
                let body = r.text().await.unwrap_or_default();
                results.push_str(&format!("\nGET {} → {}\n{}\n", path, status, head(&body, 200)));
            }
            Err(e) => results.push_str(&format!("\nGET {} → ERROR: {}\n", path, e)),
        }
    }
    // POST endpoints
    for (path, body) in &[
        ("/tokenize",           r#"{"content":"hello"}"#),
        ("/completion",         r#"{"prompt":"hello","n_predict":1}"#),
        ("/v1/chat/completions", r#"{"model":"llama-chat","messages":[{"role":"user","content":"hi"}]}"#),
    ] {
        let url = format!("http://{}:{chat_port}{path}", crate::SIDECAR_HOST);
        let resp = client.post(&url)
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .send()
            .await;
        match resp {
            Ok(r) => {
                let status = r.status();
                let body = r.text().await.unwrap_or_default();
                results.push_str(&format!("\nPOST {} → {}\n{}\n", path, status, head(&body, 200)));
            }
            Err(e) => results.push_str(&format!("\nPOST {} → ERROR: {}\n", path, e)),
        }
    }
    // Also probe the embed server to compare route availability
    let embed_port = {
        let cfg = config.read().await;
        cfg.embed_port
    };
    results.push_str(&format!("\n\n── PORT {embed_port} (embed server) ──"));
    for (path, body, method) in &[
        ("/health",  "",                           "GET"),
        ("/props",   "",                           "GET"),
        ("/v1/models","",                          "GET"),
        ("/tokenize", r#"{"content":"hello"}"#,   "POST"),
        ("/v1/embeddings", r#"{"input":"hello","model":"nomic-embed-text"}"#, "POST"),
        ("/completion",    r#"{"prompt":"hello","n_predict":1}"#, "POST"),
    ] {
        let url = format!("http://{}:{embed_port}{path}", crate::SIDECAR_HOST);
        let resp = if *method == "GET" {
            client.get(&url).send().await
        } else {
            client.post(&url).header("Content-Type","application/json").body(body.to_string()).send().await
        };
        match resp {
            Ok(r) => {
                let status = r.status();
                let body_txt = r.text().await.unwrap_or_default();
                results.push_str(&format!("\n{method} {} → {}\n{}\n", path, status, head(&body_txt, 150)));
            }
            Err(e) => results.push_str(&format!("\n{method} {} → ERROR: {}\n", path, e)),
        }
    }

    Ok(results)
}

#[cfg(debug_assertions)]
fn head(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

#[tauri::command]
pub async fn get_debug_events(
    event_log: State<'_, SharedEventLog>,
    limit: Option<usize>,
) -> CmdResult<Vec<serde_json::Value>> {
    let n = limit.unwrap_or(100).min(500);
    let guard = event_log.lock().map_err(to_cmd_err)?;
    let events = guard
        .iter()
        .rev()
        .take(n)
        .map(|e| {
            serde_json::json!({
                "timestamp": e.timestamp.to_rfc3339(),
                "component": e.component,
                "message": e.message,
            })
        })
        .collect();
    Ok(events)
}
