use chrono::{DateTime, Utc};
use regex::Regex;

use crate::orchestrator::server::ServerState;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock, Mutex};
use tauri::Emitter;

// ── Sidecar health ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SidecarHealth {
    pub alive: bool,
    pub port: u16,
    pub pid: Option<u32>,
    pub uptime_secs: u64,
    pub last_latency_ms: u64,
    pub last_status_code: u16,
}

// ── Model info ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    pub filename: String,
    /// Absolute path, as `swap_model` expects it.
    pub path: String,
    /// Parsed from filename: Q4_K_M, IQ3_XXS, etc. Empty if unknown.
    pub quant_type: String,
    /// Parsed from filename: 8B, E4B, 300M, etc. Empty if unknown.
    pub param_count: String,
    pub file_size_bytes: u64,
    pub last_modified: DateTime<Utc>,
}

impl ModelInfo {
    /// Describe the model file at `path`. Size and date are zero if it cannot be read.
    pub fn from_path(path: &std::path::Path) -> Self {
        let filename = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (quant_type, param_count) = Self::parse_filename(&filename);
        let meta = std::fs::metadata(path).ok();
        Self {
            filename,
            path: path.to_string_lossy().into_owned(),
            quant_type,
            param_count,
            file_size_bytes: meta.as_ref().map_or(0, |m| m.len()),
            last_modified: meta.and_then(|m| m.modified().ok()).map(Into::into).unwrap_or_default(),
        }
    }

    /// Quantization and size as far as the file name tells them, otherwise empty.
    pub fn parse_filename(filename: &str) -> (String, String) {
        static QUANT: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?:^|[-_.])(I?Q\d(?:_(?:K|\d|XXS|XS|S|M|L|XL|NL))*|BF16|F16|F32)(?:[-_.]|$)").expect("static regex")
        });
        // "8B", "0.6B", "300M", and "E4B" for models that need as much memory as a 4B one.
        static PARAMS: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?:^|[-_.])(E?\d+(?:\.\d+)?[BM])(?:[-_.]|$)").expect("static regex"));
        let upper = filename.to_uppercase();
        let first = |re: &Regex| re.captures(&upper).map(|c| c[1].to_string()).unwrap_or_default();
        (first(&QUANT), first(&PARAMS))
    }
}

// ── Memory stats ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryStats {
    pub episodic_count: u64,
    pub semantic_count: u64,
    pub last_write: Option<DateTime<Utc>>,
    pub last_distillation: Option<DateTime<Utc>>,
    pub last_embed_latency_ms: u64,
}

// ── Audio state ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum VadState {
    Silent,
    Active,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioState {
    pub device_name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub vad_state: VadState,
    pub energy_level: f32,
    pub last_stt_result: Option<String>,
    pub last_stt_latency_ms: u64,
    pub last_tts_latency_ms: u64,
    pub tts_buffer_fill_pct: f32,
}

impl Default for AudioState {
    fn default() -> Self {
        Self {
            device_name: "none".to_string(),
            sample_rate: 0,
            channels: 0,
            vad_state: VadState::Silent,
            energy_level: 0.0,
            last_stt_result: None,
            last_stt_latency_ms: 0,
            last_tts_latency_ms: 0,
            tts_buffer_fill_pct: 0.0,
        }
    }
}

// ── Top-level status ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemStatus {
    pub sidecars: HashMap<String, SidecarHealth>,
    pub active_model: Option<ModelInfo>,
    pub memory: MemoryStats,
    pub audio: AudioState,
}

impl Default for SystemStatus {
    fn default() -> Self {
        Self {
            sidecars: HashMap::new(),
            active_model: None,
            memory: MemoryStats {
                episodic_count: 0,
                semantic_count: 0,
                last_write: None,
                last_distillation: None,
                last_embed_latency_ms: 0,
            },
            audio: AudioState::default(),
        }
    }
}

// ── Debug event log ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebugEvent {
    pub timestamp: DateTime<Utc>,
    /// Component tag: [MEMORY], [AUDIO], [SCHEDULER], [ADAPTER], [ORCHESTRATOR]
    pub component: String,
    pub message: String,
}

/// Shared ring buffer for live debug events. Max 500 entries.
/// Uses std::sync::Mutex so it's safe to write from both sync callbacks and async tasks.
pub type SharedEventLog = Arc<Mutex<VecDeque<DebugEvent>>>;

pub const MAX_EVENT_LOG: usize = 500;

pub fn new_event_log() -> SharedEventLog {
    Arc::new(Mutex::new(VecDeque::with_capacity(MAX_EVENT_LOG)))
}

/// Append a debug event. Non-blocking — drops the write if the lock is poisoned.
pub fn push_event(log: &SharedEventLog, component: &str, message: impl Into<String>) {
    if let Ok(mut guard) = log.lock() {
        if guard.len() >= MAX_EVENT_LOG {
            guard.pop_front();
        }
        guard.push_back(DebugEvent {
            timestamp: Utc::now(),
            component: component.to_string(),
            message: message.into(),
        });
    }
}

/// Append and also emit a live `debug_event` Tauri event so the frontend
/// event log updates without waiting for the next poll.
pub async fn emit_debug_event(
    app_handle: &tauri::AppHandle,
    log: &SharedEventLog,
    component: &str,
    message: impl Into<String>,
) {
    let event = DebugEvent {
        timestamp: Utc::now(),
        component: component.to_string(),
        message: message.into(),
    };
    if let Ok(mut guard) = log.lock() {
        if guard.len() >= MAX_EVENT_LOG {
            guard.pop_front();
        }
        guard.push_back(event.clone());
    }
    let _ = app_handle.emit("debug_event", &event);
}

// ── Health-check polling loop ─────────────────────────────────────────────────

/// Tri-state for a sidecar: online, loading model, or offline.
/// "loading" is distinct from "offline" — it means the process is up
/// but not yet ready (llama-server returns 503 while loading the GGUF).
#[derive(Debug, Clone, PartialEq)]
enum SidecarState {
    Online,
    Loading,  // 503 + body contains "loading model"
    Offline,
}

impl SidecarState {
    fn is_alive(&self) -> bool { matches!(self, SidecarState::Online) }
    fn as_str(&self) -> &'static str {
        match self {
            SidecarState::Online  => "online",
            SidecarState::Loading => "loading",
            SidecarState::Offline => "offline",
        }
    }
}

/// Poll a single sidecar and return its state + http status code.
async fn poll_sidecar(client: &Client, port: u16) -> (SidecarState, u16, u64) {
    // Prefer /health (llama); Parakeet upstream uses /healthz
    let paths = ["/health", "/healthz"];
    let start = std::time::Instant::now();
    for path in paths {
        let url = format!("http://{}:{port}{path}", crate::SIDECAR_HOST);
        match client.get(&url).send().await {
            Ok(r) => {
                let status = r.status();
                let latency = start.elapsed().as_millis() as u64;
                let state = if status.is_success() {
                    SidecarState::Online
                } else if status.as_u16() == 503 {
                    // llama.cpp returns 503 + {"status":"loading model"} while the GGUF loads
                    let body = r.text().await.unwrap_or_default();
                    if body.to_lowercase().contains("loading") {
                        SidecarState::Loading
                    } else {
                        SidecarState::Offline
                    }
                } else if status.as_u16() == 404 {
                    // Wrong health path for this sidecar — try the next candidate
                    continue;
                } else {
                    SidecarState::Offline
                };
                return (state, status.as_u16(), latency);
            }
            Err(_) => continue,
        }
    }
    (SidecarState::Offline, 0, start.elapsed().as_millis() as u64)
}

/// Long-running task — polls each sidecar's /health endpoint every 5 seconds
/// and emits `sidecar_health` events to the frontend.
///
/// State transitions are debounced: a state change is only committed (and logged)
/// after 2 consecutive polls agree. This eliminates the online/offline flicker
/// that occurs while llama-server is loading its model file.
pub async fn run_monitor_loop(
    config: Arc<tokio::sync::RwLock<crate::config::AppConfig>>,
    event_log: SharedEventLog,
    app_handle: tauri::AppHandle,
    mut chat_server: tokio::sync::watch::Receiver<ServerState>,
) {
    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .unwrap_or_default();

    // committed: last stable state per sidecar
    // pending:   (candidate state, consecutive count) — must reach 2 to commit
    let mut committed: std::collections::HashMap<String, SidecarState> = std::collections::HashMap::new();
    let mut pending:   std::collections::HashMap<String, (SidecarState, u8)> = std::collections::HashMap::new();

    let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
    loop {
        // A start, stop or crash of the chat server is reported at once.
        tokio::select! {
            _ = interval.tick() => {}
            Ok(()) = chat_server.changed() => {}
        }
        let (llama_port, embed_port) = {
            let cfg = config.read().await;
            (cfg.llama_port, cfg.embed_port)
        };

        let sidecars = [
            ("llama", llama_port),
            ("embed", embed_port),
        ];

        for (name, port) in sidecars {
            let (mut state, status_code, latency_ms) = poll_sidecar(&client, port).await;
            // Our process is on its way up, even if it does not listen or answer yet.
            let starting = matches!(*chat_server.borrow(), ServerState::Starting | ServerState::Running { .. });
            if name == "llama" && state == SidecarState::Offline && starting {
                state = SidecarState::Loading;
            }

            // Debounce: accumulate consecutive polls, commit after 2 agree
            let confirmed = {
                let entry = pending.entry(name.to_string()).or_insert((state.clone(), 0));
                if entry.0 == state {
                    entry.1 = entry.1.saturating_add(1);
                } else {
                    *entry = (state.clone(), 1);
                }
                entry.1 >= 2
            };

            let prev = committed.get(name);
            if confirmed && prev != Some(&state) {
                let msg = match &state {
                    SidecarState::Online  => format!("sidecar {name} :{port} → online ({latency_ms}ms)"),
                    SidecarState::Loading => format!("sidecar {name} :{port} → loading model…"),
                    SidecarState::Offline => format!("sidecar {name} :{port} → offline"),
                };
                emit_debug_event(&app_handle, &event_log, "[MONITOR]", msg).await;
                committed.insert(name.to_string(), state.clone());
            }

            let _ = app_handle.emit(
                "sidecar_health",
                serde_json::json!({
                    "name":        name,
                    "alive":       state.is_alive(),
                    "state":       state.as_str(),   // "online" | "loading" | "offline"
                    "port":        port,
                    "latency_ms":  latency_ms,
                    "status_code": status_code,
                }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_file_names_tell_size_and_quantization() {
        for (name, quant, params) in [
            ("Qwen3.8-27B-UD-IQ3_XXS.gguf", "IQ3_XXS", "27B"),
            ("Qwen3-8B-Q5_K_M.gguf", "Q5_K_M", "8B"),
            ("gemma-4-12b-it-qat-q4_0.gguf", "Q4_0", "12B"),
            ("gemma-4-E4B_q4_0-it.gguf", "Q4_0", "E4B"),
            ("embeddinggemma-300M-Q8_0.gguf", "Q8_0", "300M"),
            ("my-model.gguf", "", ""),
        ] {
            assert_eq!(ModelInfo::parse_filename(name), (quant.into(), params.into()), "{name}");
        }
    }
}
