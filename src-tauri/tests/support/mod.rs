//! Fakes shared by the memory tests.
#![allow(dead_code)]

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use proactive_agent_lib::memory::{ChatBusy, EmbedderProfile, MemoryStore, NewTurn, Role};
use proactive_agent_lib::orchestrator::adapter::{ChatRequest, Completion, Delta, ModelAdapter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// An embedding server whose vectors count words, so texts sharing words are similar.
/// Refuses inputs of more than `MAX_WORDS`, as a real one does beyond its window.
pub struct FakeEmbedder {
    pub port: u16,
    pub up: Arc<AtomicBool>,
    pub requests: Arc<AtomicUsize>,
}

pub const MAX_WORDS: usize = 300;

impl FakeEmbedder {
    pub async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let up = Arc::new(AtomicBool::new(true));
        let requests = Arc::new(AtomicUsize::new(0));
        let (up_, requests_) = (up.clone(), requests.clone());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let body = read_body(&mut socket).await;
                let (status, reply) = if !up_.load(Ordering::SeqCst) {
                    ("503 Service Unavailable", "{}".to_string())
                } else {
                    requests_.fetch_add(1, Ordering::SeqCst);
                    let input = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["input"]
                        .as_str()
                        .unwrap()
                        .to_string();
                    match vector(&input) {
                        Some(v) => ("200 OK", serde_json::json!({ "data": [{ "embedding": v }] }).to_string()),
                        None => ("500 Internal Server Error", "input is too large to process".to_string()),
                    }
                };
                let head = format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", reply.len());
                let _ = socket.write_all((head + &reply).as_bytes()).await;
            }
        });
        Self { port, up, requests }
    }

    pub fn set_up(&self, up: bool) {
        self.up.store(up, Ordering::SeqCst);
    }
}

async fn read_body(socket: &mut tokio::net::TcpStream) -> Vec<u8> {
    let mut data = Vec::new();
    let mut buf = [0; 8192];
    loop {
        let n = socket.read(&mut buf).await.unwrap_or(0);
        data.extend_from_slice(&buf[..n]);
        let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
            assert!(n > 0, "connection closed before the headers ended");
            continue;
        };
        let head = String::from_utf8_lossy(&data[..end]).to_lowercase();
        let length: usize =
            head.lines().find_map(|l| l.strip_prefix("content-length: ")).unwrap().trim().parse().unwrap();
        if n == 0 || data.len() >= end + 4 + length {
            return data.split_off(end + 4);
        }
    }
}

fn vector(text: &str) -> Option<Vec<f32>> {
    let words: Vec<String> =
        text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    if words.len() > MAX_WORDS {
        return None;
    }
    let mut v = vec![0.0; 2048];
    for w in words {
        let mut h = DefaultHasher::new();
        w.hash(&mut h);
        v[h.finish() as usize % 2048] += 1.0;
    }
    Some(v)
}

/// Thresholds that suit word-count vectors.
pub fn profile(id: &str) -> EmbedderProfile {
    EmbedderProfile { id: id.into(), query_prefix: "", document_prefix: "", cutoff: 0.4, note_cutoff: 0.4, related: 0.4 }
}

pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("pa-memory-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub fn store(&self, embedder: &FakeEmbedder) -> MemoryStore {
        MemoryStore::open_with(&self.0, embedder.port, profile("fake")).unwrap()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Minute `n` of an invented afternoon.
pub fn at(n: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 1, 12, 0, 0).unwrap() + chrono::Duration::minutes(n.into())
}

pub async fn say(store: &MemoryStore, role: Role, content: &str, minute: u32) -> String {
    store.record_turn(NewTurn { role, content: content.into(), created_at: at(minute) }).await.unwrap().id
}

type Step = Box<dyn FnOnce() -> Result<String> + Send>;

/// A chat model that answers from a script and records what it was asked.
#[derive(Default)]
pub struct FakeModel {
    script: Mutex<Vec<Step>>,
    pub asked: Mutex<Vec<ChatRequest>>,
    /// Never answer, like a model in the middle of a long generation.
    pub hang: AtomicBool,
}

impl FakeModel {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn then(self: &Arc<Self>, step: impl FnOnce() -> Result<String> + Send + 'static) -> &Arc<Self> {
        self.script.lock().unwrap().push(Box::new(step));
        self
    }

    /// Answer the next extraction with these facts, as (message number, text).
    pub fn finds(self: &Arc<Self>, facts: &[(usize, &str)]) -> &Arc<Self> {
        let facts: Vec<_> = facts
            .iter()
            .map(|(n, t)| serde_json::json!({ "about": "user", "fact": t, "kind": "other", "message": n }))
            .collect();
        self.then(move || Ok(serde_json::json!({ "facts": facts }).to_string()))
    }

    /// Answer the next comparison with known facts.
    pub fn decides(self: &Arc<Self>, decision: &str, fact: usize) -> &Arc<Self> {
        let reply = serde_json::json!({ "comparison": "", "decision": decision, "fact": fact }).to_string();
        self.then(move || Ok(reply))
    }

    pub fn prompt(&self, call: usize) -> String {
        self.asked.lock().unwrap()[call].messages.iter().map(|m| m.content.as_str()).collect::<Vec<_>>().join("\n")
    }

    pub fn calls(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

#[async_trait]
impl ModelAdapter for FakeModel {
    async fn chat(&self, req: ChatRequest, _: &mut (dyn FnMut(Delta) + Send)) -> Result<Completion> {
        self.asked.lock().unwrap().push(req);
        if self.hang.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        let step = {
            let mut script = self.script.lock().unwrap();
            assert!(!script.is_empty(), "the model was asked more often than expected");
            script.remove(0)
        };
        Ok(Completion { content: step()?, finish_reason: Some("stop".into()), ..Default::default() })
    }
}

pub fn never_busy() -> ChatBusy {
    Arc::new(|| false)
}
