use anyhow::Result;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// nomic-embed-text is trained with task prefixes; leaving them out hurts retrieval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbedKind {
    /// Text being stored.
    Document,
    /// Text being searched with.
    Query,
}

impl EmbedKind {
    fn prefix(self) -> &'static str {
        match self {
            EmbedKind::Document => "search_document: ",
            EmbedKind::Query => "search_query: ",
        }
    }
}

pub struct EmbeddingService {
    client: Client,
    base_url: String,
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
    pub fn new(port: u16) -> Self {
        Self {
            client: Client::new(),
            base_url: format!("http://{}:{port}", crate::SIDECAR_HOST),
            last_latency_ms: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Embed `text` using the locked nomic-embed-text model.
    pub async fn embed(&self, text: &str, kind: EmbedKind) -> Result<Vec<f32>> {
        let start = std::time::Instant::now();
        let input = format!("{}{text}", kind.prefix());

        let req = EmbedRequest { input: &input, model: crate::constants::EMBED_MODEL_ALIAS };
        let resp: EmbedResponse = self
            .client
            .post(format!("{}/v1/embeddings", self.base_url))
            .json(&req)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        self.last_latency_ms
            .store(start.elapsed().as_millis() as u64, Ordering::Relaxed);

        resp.data
            .into_iter()
            .next()
            .map(|d| d.embedding)
            .ok_or_else(|| anyhow::anyhow!("empty embedding response from llama.cpp"))
    }

    pub fn last_latency_ms(&self) -> u64 {
        self.last_latency_ms.load(Ordering::Relaxed)
    }
}
