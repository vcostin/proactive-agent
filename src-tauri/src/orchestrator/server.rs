//! What the conversation needs to know about the model server besides chatting:
//! whether it can answer, how much context it really has, and how text tokenizes.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use async_trait::async_trait;
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use tokio::sync::watch;

use super::lock;

/// Life of the chat server process, as reported by `sidecars`.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerState {
    /// No model chosen yet.
    NotConfigured,
    /// Being launched or restarted.
    Starting,
    Running { pid: u32 },
    /// Not running and not about to be. The text is shown to the user.
    Down(String),
}

#[async_trait]
pub trait ModelServer: Send + Sync {
    /// Wait until the model can answer, calling `on_wait` once if that is not
    /// immediate. An error means waiting longer is pointless; its text is for the user.
    async fn wait_ready(&self, on_wait: &(dyn Fn() + Send + Sync)) -> Result<()>;
    /// Context size the server is really running with.
    async fn context_window(&self) -> Option<usize>;
    async fn count_tokens(&self, text: &str) -> Option<usize>;
}

/// Loading a large model from a slow disk takes minutes, not longer.
const LOAD_LIMIT: Duration = Duration::from_secs(600);
/// How long a server we did not start may refuse connections before we give up.
const UNMANAGED_GRACE: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(200);

/// Counted texts to remember, which is several full contexts of short messages.
const MAX_COUNTED: usize = 50_000;

pub struct LlamaServer {
    client: Client,
    base_url: String,
    process: Option<watch::Receiver<ServerState>>,
    counted: Mutex<Counted>,
}

/// How many tokens a text has. Every prompt holds the same messages as the one before, and
/// counting takes a request for each.
#[derive(Default)]
struct Counted {
    /// The server that counted. Another one can have another model.
    by: Option<ServerState>,
    /// By hash and length of the text.
    sizes: HashMap<(u64, usize), usize>,
}

impl Counted {
    fn of(&mut self, server: Option<ServerState>) -> &mut HashMap<(u64, usize), usize> {
        if self.by != server || self.sizes.len() >= MAX_COUNTED {
            *self = Self { by: server, sizes: HashMap::new() };
        }
        &mut self.sizes
    }
}

impl LlamaServer {
    /// A server this app launches; `process` tells whether it is still alive.
    pub fn managed(port: u16, process: watch::Receiver<ServerState>) -> Self {
        Self::new(format!("http://{}:{port}", crate::SIDECAR_HOST), Some(process))
    }

    /// A server somebody else runs.
    pub fn external(base_url: impl Into<String>) -> Self {
        Self::new(base_url.into(), None)
    }

    fn new(base_url: String, process: Option<watch::Receiver<ServerState>>) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .expect("static HTTP client config is valid");
        Self { client, base_url, process, counted: Mutex::default() }
    }

    fn process_state(&self) -> Option<ServerState> {
        self.process.as_ref().map(|p| p.borrow().clone())
    }
}

#[async_trait]
impl ModelServer for LlamaServer {
    async fn wait_ready(&self, on_wait: &(dyn Fn() + Send + Sync)) -> Result<()> {
        let started = Instant::now();
        let mut announced = false;
        loop {
            // While a restart is under way the port may still belong to the old process.
            let probe = match self.process_state() {
                Some(ServerState::NotConfigured) => {
                    bail!("No chat model is selected. Choose one in the Models tab.")
                }
                Some(ServerState::Down(why)) => bail!("{why}"),
                Some(ServerState::Starting) => false,
                Some(ServerState::Running { .. }) | None => true,
            };
            if probe {
                match self.client.get(format!("{}/health", self.base_url)).send().await {
                    Ok(r) if r.status().is_success() => return Ok(()),
                    // llama-server answers 503 while the model loads.
                    Ok(r) if r.status() == StatusCode::SERVICE_UNAVAILABLE => {}
                    Ok(r) => bail!("The chat model server is not healthy (HTTP {}).", r.status()),
                    Err(_) if self.process.is_none() && started.elapsed() > UNMANAGED_GRACE => {
                        bail!("No chat model server is running at {}.", self.base_url)
                    }
                    Err(_) => {}
                }
            }
            if started.elapsed() > LOAD_LIMIT {
                bail!("The chat model is still not ready after {} minutes.", LOAD_LIMIT.as_secs() / 60);
            }
            if !announced {
                on_wait();
                announced = true;
            }
            tokio::time::sleep(POLL).await;
        }
    }

    async fn context_window(&self) -> Option<usize> {
        let resp = self.client.get(format!("{}/props", self.base_url)).send().await.ok()?;
        let props: Value = resp.error_for_status().ok()?.json().await.ok()?;
        props["default_generation_settings"]["n_ctx"].as_u64().filter(|n| *n > 0).map(|n| n as usize)
    }

    async fn count_tokens(&self, text: &str) -> Option<usize> {
        let mut hash = DefaultHasher::new();
        text.hash(&mut hash);
        let (key, by) = ((hash.finish(), text.len()), self.process_state());
        if let Some(size) = lock(&self.counted).of(by.clone()).get(&key) {
            return Some(*size);
        }
        let resp = self
            .client
            .post(format!("{}/tokenize", self.base_url))
            .json(&json!({ "content": text }))
            .send()
            .await
            .ok()?;
        let body: Value = resp.error_for_status().ok()?.json().await.ok()?;
        let size = body["tokens"].as_array()?.len();
        if self.process_state() == by {
            lock(&self.counted).of(by).insert(key, size);
        }
        Some(size)
    }
}
