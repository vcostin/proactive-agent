pub mod adapter;
pub mod context;
pub mod scheduler;

use anyhow::Result;
use chrono::Utc;
use regex::Regex;
use serde::Deserialize;
use std::sync::{Arc, OnceLock};
use tauri::Emitter;
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::config::AppConfig;
use crate::memory::{MemoryStore, NewTurn, Role};
use crate::monitor::DeferredMessage;

use adapter::{ChatRequest, Delta, GenParams, LlamaCppAdapter, ModelAdapter};
use context::{AssembledContext, Turn};

static DEFER_RE: OnceLock<Regex> = OnceLock::new();

#[derive(Deserialize)]
struct DeferJson {
    message: String,
    after_minutes: i64,
    trigger: String,
}

pub struct Orchestrator {
    pub adapter: Box<dyn ModelAdapter + Send + Sync>,
    pub memory: MemoryStore,
    pub last_context: Option<AssembledContext>,
    recent_turns: Vec<Turn>,
    config: Arc<RwLock<AppConfig>>,
}

impl Orchestrator {
    pub async fn new(config: Arc<RwLock<AppConfig>>) -> Result<Self> {
        let (db_path, embed_port, llama_port) = {
            let cfg = config.read().await;
            (
                cfg.db_path.clone(),
                cfg.embed_port,
                cfg.llama_port,
            )
        };

        let memory = MemoryStore::open(&db_path, embed_port)?;
        let adapter = Box::new(LlamaCppAdapter::new(llama_port));

        Ok(Self {
            adapter,
            memory,
            last_context: None,
            recent_turns: Vec::new(),
            config,
        })
    }

    /// Full conversation turn: embed → retrieve → assemble → infer → parse → store.
    /// Streams tokens to the frontend via `chat_token` events on `app_handle`.
    pub async fn send_message(
        &mut self,
        user_input: String,
        app_handle: &tauri::AppHandle,
    ) -> Result<(String, Option<DeferredMessage>)> {
        // Snapshot config — release lock before async LLM call
        let (persona, top_k_ep, top_k_sem, window, temperature, top_p) = {
            let cfg = self.config.read().await;
            (
                cfg.persona_prompt.clone(),
                cfg.top_k_episodic,
                cfg.top_k_semantic,
                cfg.recent_turns_window,
                cfg.temperature,
                cfg.top_p,
            )
        };

        // Best-effort: with the embed server down, chat continues without recall.
        let recall = self.memory.recall(&user_input, top_k_sem, top_k_ep, &[]).await.unwrap_or_default();
        let semantic_facts: Vec<String> = recall.facts.iter().map(|f| f.text.clone()).collect();
        // Prefix each episodic entry with its role so the LLM always knows
        // whether a retrieved memory snippet was said by the user or itself.
        // Prevents role-blurring when past assistant turns are retrieved.
        let episodic_texts: Vec<String> = recall.turns.iter().map(|t| {
            let label = if t.role == Role::User { "User" } else { "Assistant" };
            format!("{label}: {}", t.content)
        }).collect();

        let recent: Vec<Turn> = self
            .recent_turns
            .iter()
            .rev()
            .take(window)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();

        // 3b. Trim to fit context window — drop oldest episodic entries first
        let mut episodic_texts = episodic_texts;
        let mut recent = recent;
        let limit = {
            let cfg = self.config.read().await;
            cfg.context_window_tokens
        };
        // Gradually remove episodic entries until we fit
        while !episodic_texts.is_empty() {
            let probe = AssembledContext::assemble(&persona, &semantic_facts, &episodic_texts, recent.clone(), user_input.clone());
            if probe.total_tokens() <= limit { break; }
            episodic_texts.remove(0);
        }
        // If still over, trim recent turns from the front
        while recent.len() > 1 {
            let probe = AssembledContext::assemble(&persona, &semantic_facts, &episodic_texts, recent.clone(), user_input.clone());
            if probe.total_tokens() <= limit { break; }
            recent.remove(0);
        }

        let ctx = AssembledContext::assemble(
            &persona,
            &semantic_facts,
            &episodic_texts,
            recent,
            user_input.clone(),
        );

        let req = ChatRequest {
            messages: ctx.to_messages(),
            params: GenParams { temperature, top_p },
            ..Default::default()
        };
        let mut on_delta = |d: Delta| {
            if let Delta::Content(text) = d {
                let _ = app_handle.emit("chat_token", text);
            }
        };
        let response = self.adapter.chat(req, &mut on_delta).await?;

        // 5. Parse <defer> tags
        let (clean, deferred) = parse_defer(&response.content);

        for (role, content) in [(Role::User, &user_input), (Role::Assistant, &clean)] {
            let turn = NewTurn { role, content: content.clone(), created_at: Utc::now() };
            if let Err(e) = self.memory.record_turn(turn).await {
                eprintln!("[MEMORY] could not save turn: {e:#}");
            }
        }

        // 7. Update recent-turns window
        self.recent_turns.push(Turn { role: "user".to_string(), content: user_input });
        self.recent_turns.push(Turn { role: "assistant".to_string(), content: clean.clone() });

        // 8. Persist context for debug inspector
        self.last_context = Some(ctx);

        Ok((clean, deferred))
    }

    /// Forget everything: stored turns, facts and the recent window.
    pub fn reset_memory(&mut self) -> anyhow::Result<()> {
        self.memory.clear_all()?;
        self.recent_turns.clear();
        self.last_context = None;
        Ok(())
    }
}

/// Strip `<defer>` tag and parse its JSON payload.
/// Handles both `<defer>{...}</defer>` (proper) and `<defer>{...}` (no closing tag —
/// models often omit the closing tag). JSON must start with `{`.
fn parse_defer(response: &str) -> (String, Option<DeferredMessage>) {
    let re = DEFER_RE.get_or_init(|| {
        // Match <defer> followed by JSON up to </defer> or end-of-string
        Regex::new(r"(?s)<defer>\s*(\{.*?\})(?:\s*</defer>|$|\n)").expect("static regex is valid")
    });

    if let Some(caps) = re.captures(response) {
        let full_match = caps.get(0).unwrap();
        let json_str = caps.get(1).map(|m| m.as_str()).unwrap_or("");

        // Remove the tag from the response text
        let cleaned = format!(
            "{}{}",
            response[..full_match.start()].trim_end(),
            response[full_match.end()..].trim_start()
        );

        match serde_json::from_str::<DeferJson>(json_str.trim()) {
            Ok(d) => {
                let msg = DeferredMessage {
                    id: Uuid::new_v4().to_string(),
                    message: d.message,
                    trigger: d.trigger,
                    fire_at: Utc::now()
                        + chrono::Duration::minutes(d.after_minutes),
                };
                return (cleaned, Some(msg));
            }
            Err(e) => {
                // Discard malformed defer tag per architecture risk note
                eprintln!("[ORCHESTRATOR] malformed <defer> JSON, discarding: {e}");
                return (cleaned, None);
            }
        }
    }

    (response.to_string(), None)
}
