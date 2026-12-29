use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbedKind {
    /// Text being stored.
    Document,
    /// Text being searched with.
    Query,
}

/// What the memory needs to know about an embedding model. Similarity scales differ
/// between models, so the thresholds belong to the model, not to the search.
/// `tests/recall_quality.rs` measures them; rerun it before adding a model.
#[derive(Debug, Clone, PartialEq)]
pub struct EmbedderProfile {
    /// Stored next to every vector. Vectors made under another id are never compared
    /// with these and are recomputed in the background.
    pub id: String,
    /// Embedding models are trained with task prefixes; leaving them out hurts retrieval.
    pub query_prefix: &'static str,
    pub document_prefix: &'static str,
    /// Lowest score (similarity plus keyword bonus) that counts as relevant.
    pub cutoff: f32,
    /// The same for notes about discussions. They speak of several things in English, so a
    /// message about one of them, in any language, is less similar to the whole.
    pub note_cutoff: f32,
    /// Facts at least this similar may be about the same thing.
    pub related: f32,
}

impl EmbedderProfile {
    /// Profile for a GGUF file name, as found in `AppConfig::embed_model_file`.
    pub fn for_model_file(file: &str) -> Self {
        let id = file.trim_end_matches(".gguf").to_lowercase();
        let (query_prefix, document_prefix, cutoff, note_cutoff, related) = if id.contains("nomic-embed-text-v1.5") {
            ("search_query: ", "search_document: ", 0.74, 0.74, 0.66)
        } else if id.contains("embeddinggemma") {
            ("task: search result | query: ", "title: none | text: ", 0.42, 0.38, 0.50)
        } else if id.contains("qwen3-embedding") {
            (
                "Instruct: Given a message from the user, retrieve earlier statements and facts that help answer it\nQuery:",
                "",
                0.50,
                0.50,
                0.50,
            )
        } else {
            // Unmeasured model: prefer silence over unrelated memories.
            ("", "", 0.70, 0.70, 0.60)
        };
        Self { id, query_prefix, document_prefix, cutoff, note_cutoff, related }
    }
}

#[derive(Debug)]
pub enum EmbedError {
    /// The server is down, loading or too slow. Worth trying again later.
    Unavailable(String),
    /// The server is up but refused this particular text.
    Rejected(String),
}

impl std::fmt::Display for EmbedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EmbedError::Unavailable(e) => write!(f, "embedding server is not available: {e}"),
            EmbedError::Rejected(e) => write!(f, "embedding server refused the text: {e}"),
        }
    }
}

impl std::error::Error for EmbedError {}

pub struct EmbeddingService {
    client: Client,
    base_url: String,
    profile: EmbedderProfile,
    last_latency_ms: Arc<AtomicU64>,
}

#[derive(Serialize)]
struct EmbedRequest<'a> {
    input: &'a str,
    model: &'a str,
}

#[derive(Deserialize)]
struct EmbedResponse {
    data: Vec<EmbedData>,
}

#[derive(Deserialize)]
struct EmbedData {
    embedding: Vec<f32>,
}

impl EmbeddingService {
    pub fn new(port: u16, profile: EmbedderProfile) -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(2))
            // A reply waits for recall, so a hung server must not hang the chat.
            .timeout(Duration::from_secs(10))
            .build()
            .expect("static HTTP client config is valid");
        Self {
            client,
            base_url: format!("http://{}:{port}", crate::SIDECAR_HOST),
            profile,
            last_latency_ms: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn profile(&self) -> &EmbedderProfile {
        &self.profile
    }

    pub async fn embed(&self, text: &str, kind: EmbedKind) -> Result<Vec<f32>, EmbedError> {
        let start = std::time::Instant::now();
        let prefix = match kind {
            EmbedKind::Document => self.profile.document_prefix,
            EmbedKind::Query => self.profile.query_prefix,
        };
        let input = format!("{prefix}{text}");
        let unavailable = |e: reqwest::Error| EmbedError::Unavailable(e.to_string());
        let resp = self
            .client
            .post(format!("{}/v1/embeddings", self.base_url))
            .json(&EmbedRequest { input: &input, model: crate::constants::EMBED_MODEL_ALIAS })
            .send()
            .await
            .map_err(unavailable)?;
        let status = resp.status();
        if status == StatusCode::SERVICE_UNAVAILABLE {
            return Err(EmbedError::Unavailable("still loading".into()));
        }
        if !status.is_success() {
            let body: String = resp.text().await.unwrap_or_default().chars().take(200).collect();
            return Err(EmbedError::Rejected(format!("{status} {body}")));
        }
        let resp: EmbedResponse = resp.json().await.map_err(unavailable)?;
        self.last_latency_ms.store(start.elapsed().as_millis() as u64, Ordering::Relaxed);
        resp.data
            .into_iter()
            .next()
            .map(|d| d.embedding)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| EmbedError::Rejected("empty embedding".into()))
    }

    pub fn last_latency_ms(&self) -> u64 {
        self.last_latency_ms.load(Ordering::Relaxed)
    }
}
