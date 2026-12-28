use super::*;

#[tauri::command]
pub async fn get_system_status(
    orchestrator: State<'_, SharedOrchestrator>,
    scheduler: State<'_, SharedScheduler>,
) -> CmdResult<SystemStatus> {
    let orch_lock = orchestrator.lock().await;
    let sched_lock = scheduler.lock().await;

    let active_model = orch_lock.as_ref().map(|o| {
        let id = "llama-chat";
        let (quant_type, param_count) = ModelInfo::parse_filename(id);
        ModelInfo {
            filename: id.to_string(),
            quant_type,
            param_count,
            file_size_bytes: 0,
            last_modified: Utc::now(),
        }
    });

    let embed_latency = orch_lock
        .as_ref()
        .map(|o| o.memory.embedding.last_latency_ms())
        .unwrap_or(0);

    let (episodic_count, semantic_count) = match orch_lock.as_ref() {
        Some(o) => (o.memory.turn_count().unwrap_or(0), o.memory.fact_count().unwrap_or(0)),
        None => (0, 0),
    };

    Ok(SystemStatus {
        sidecars: HashMap::new(), // populated live via sidecar_health Tauri events
        active_model,
        memory: MemoryStats {
            episodic_count,
            semantic_count,
            last_write: None,       // EXTEND: track in EpisodicStore
            last_distillation: None,
            last_embed_latency_ms: embed_latency,
        },
        audio: AudioState::default(), // EXTEND: read from SharedAudioState once audio started
        scheduler: sched_lock.state(),
    })
}

/// Diagnose what is actually running on the chat server port.
/// Dev-only — stripped from release builds.
#[cfg(debug_assertions)]
#[tauri::command]
pub async fn diagnose_chat_server(
    config: State<'_, SharedConfig>,
    chat_child: State<'_, SharedChatChild>,
) -> CmdResult<String> {
    let our_pid = {
        let guard = chat_child.lock().await;
        guard.as_ref().and_then(|c| c.id())
    };

    // Who owns the chat port right now, and what process is it?
    let chat_port = {
        let cfg = config.read().await;
        cfg.llama_port
    };
    let port_info = tokio::process::Command::new("powershell")
        .args(["-Command", &format!(
            "Get-NetTCPConnection -LocalPort {chat_port} -State Listen -ErrorAction SilentlyContinue | \
             Select-Object LocalPort,OwningProcess,@{{N='ProcessName';E={{(Get-Process -Id $_.OwningProcess -ErrorAction SilentlyContinue).ProcessName}}}} | \
             Format-Table -AutoSize | Out-String"
        )])
        .output()
        .await
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|_| "netstat failed".to_string());

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .unwrap_or_default();

    let mut results = format!(
        "our chat child PID: {:?}\nchat port: {chat_port}\n\nPort {chat_port} owner (with process name):\n{}\n",
        our_pid, port_info
    );

    // GET endpoints
    for path in &["/health", "/props", "/v1/models", "/slots"] {
        let url = format!("http://{}:{chat_port}{path}", crate::SIDECAR_HOST);
        let resp = client.get(&url).send().await;
        match resp {
            Ok(r) => {
                let status = r.status();
                let body = r.text().await.unwrap_or_default();
                results.push_str(&format!("\nGET {} → {}\n{}\n", path, status, &body[..body.len().min(200)]));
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
                results.push_str(&format!("\nPOST {} → {}\n{}\n", path, status, &body[..body.len().min(200)]));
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
                results.push_str(&format!("\n{method} {} → {}\n{}\n", path, status, &body_txt[..body_txt.len().min(150)]));
            }
            Err(e) => results.push_str(&format!("\n{method} {} → ERROR: {}\n", path, e)),
        }
    }

    Ok(results)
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
