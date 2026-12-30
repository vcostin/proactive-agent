//! Stand-ins for tests and for `examples/chat_eval.rs`: a fixed clock, follow-ups kept in
//! memory, and a minimal HTTP server.

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Context};
use async_trait::async_trait;
use chrono::{DateTime, FixedOffset, MappedLocalTime, NaiveDateTime, TimeZone, Utc};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use url::Url;
use uuid::Uuid;

use super::clock::{Clock, LocalTime};
use crate::config::InternetConfig;
use crate::web::{Hit, Page, Web};
use crate::proactivity::{Followup, FollowupBook, NewFollowup, When};

/// Always the same moment, in a fixed time zone.
pub struct FixedClock(pub DateTime<FixedOffset>);

#[async_trait]
impl Clock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        self.0.to_utc()
    }
    fn to_local(&self, t: DateTime<Utc>) -> NaiveDateTime {
        t.with_timezone(self.0.offset()).naive_local()
    }
    fn from_local(&self, t: NaiveDateTime) -> MappedLocalTime<DateTime<Utc>> {
        self.0.offset().from_local_datetime(&t).map(|t| t.to_utc())
    }
    async fn sleep_until(&self, _: DateTime<Utc>) {
        std::future::pending().await
    }
}

pub struct InMemoryFollowups {
    clock: Arc<dyn Clock>,
    items: Mutex<Vec<Followup>>,
}

impl InMemoryFollowups {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self { clock, items: Mutex::default() }
    }
}

impl InMemoryFollowups {
    fn resolve(&self, when: &When) -> anyhow::Result<DateTime<Utc>> {
        let now = self.clock.now_local();
        let fire_at = match when {
            When::AfterMinutes(m) => now.to_utc() + chrono::Duration::seconds((m * 60.0) as i64),
            When::AtLocal(s) => {
                let naive = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M")?;
                now.offset().from_local_datetime(&naive).single().context("ambiguous time")?.to_utc()
            }
        };
        if fire_at <= now.to_utc() {
            bail!("that time has already passed. It is now {}.", now.format("%Y-%m-%dT%H:%M"));
        }
        Ok(fire_at)
    }
}

#[async_trait]
impl FollowupBook for InMemoryFollowups {
    async fn schedule(&self, new: NewFollowup) -> anyhow::Result<Followup> {
        let now = self.clock.now_local();
        let fire_at = self.resolve(&new.when)?;
        let f = Followup {
            id: Uuid::new_v4().to_string(),
            kind: new.kind,
            message: new.message,
            reason: new.reason,
            fire_at,
            created_at: now.to_utc(),
        };
        self.items.lock().unwrap().push(f.clone());
        Ok(f)
    }

    async fn pending(&self) -> Vec<Followup> {
        self.items.lock().unwrap().clone()
    }

    async fn reschedule(&self, id: &str, when: Option<When>, message: Option<String>) -> anyhow::Result<Option<Followup>> {
        let fire_at = when.map(|w| self.resolve(&w)).transpose()?;
        let mut items = self.items.lock().unwrap();
        Ok(items.iter_mut().find(|f| f.id == id).map(|f| {
            f.fire_at = fire_at.unwrap_or(f.fire_at);
            f.message = message.unwrap_or_else(|| f.message.clone());
            f.clone()
        }))
    }

    async fn cancel(&self, id: &str) -> anyhow::Result<bool> {
        let mut items = self.items.lock().unwrap();
        let before = items.len();
        items.retain(|f| f.id != id);
        Ok(items.len() < before)
    }
}

/// An internet of a few pages. Everything else does not exist.
#[derive(Default)]
pub struct FakeWeb {
    /// Address, title and text.
    pub pages: Vec<(&'static str, &'static str, String)>,
    pub hits: Vec<Hit>,
    /// Why no page and no search works, if so.
    pub broken: Option<String>,
    /// What was asked for, in order.
    pub visits: Mutex<Vec<String>>,
}

#[async_trait]
impl Web for FakeWeb {
    async fn read(&self, url: &Url) -> Result<Page, String> {
        self.visits.lock().unwrap().push(url.to_string());
        if let Some(reason) = &self.broken {
            return Err(reason.clone());
        }
        let page = self.pages.iter().find(|(address, ..)| *address == url.as_str());
        let (_, title, text) = page.ok_or("There is no page at this address (error 404).")?;
        Ok(Page { url: url.clone(), title: title.to_string(), text: text.clone(), partial: false })
    }

    async fn search(&self, words: &str, _: Option<&str>, _: &InternetConfig) -> Result<Vec<Hit>, String> {
        self.visits.lock().unwrap().push(words.to_string());
        match &self.broken {
            Some(reason) => Err(reason.clone()),
            None => Ok(self.hits.clone()),
        }
    }
}

/// An HTTP response sent piece by piece. The connection closes after the last piece.
pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    /// Text, and how long to wait before sending it.
    pub chunks: Vec<(Duration, String)>,
}

impl Response {
    pub fn json(status: u16, body: serde_json::Value) -> Self {
        Self { status, content_type: "application/json", chunks: vec![(Duration::ZERO, body.to_string())] }
    }
}

pub struct HttpStub {
    pub port: u16,
    /// Paths of responses cut short because the client went away.
    pub aborted: Arc<Mutex<Vec<String>>>,
}

/// Serve on a free local port until the runtime ends. `handler` gets path and body.
pub async fn serve<F, Fut>(handler: F) -> anyhow::Result<HttpStub>
where
    F: Fn(String, String) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send,
{
    let listener = tokio::net::TcpListener::bind((crate::SIDECAR_HOST, 0)).await?;
    let port = listener.local_addr()?.port();
    let aborted = Arc::new(Mutex::new(Vec::new()));
    let (handler, log) = (Arc::new(handler), aborted.clone());
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (handler, log) = (handler.clone(), log.clone());
            tokio::spawn(async move {
                let (read, mut write) = socket.split();
                let mut read = BufReader::new(read);
                let mut path = String::new();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if read.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    if path.is_empty() {
                        path = line.split(' ').nth(1).unwrap_or("/").to_string();
                    } else if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap_or(0);
                    } else if line.trim().is_empty() {
                        break;
                    }
                }
                let mut body = vec![0; length];
                if read.read_exact(&mut body).await.is_err() {
                    return;
                }
                let r = handler(path.clone(), String::from_utf8_lossy(&body).into_owned()).await;
                let head = format!(
                    "HTTP/1.1 {} Stub\r\nContent-Type: {}\r\nConnection: close\r\n\r\n",
                    r.status, r.content_type
                );
                if write.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                for (delay, chunk) in r.chunks {
                    let mut byte = [0];
                    let gone = tokio::select! {
                        _ = tokio::time::sleep(delay) => write.write_all(chunk.as_bytes()).await.is_err(),
                        // The client sends nothing more, so a finished read means it hung up.
                        _ = read.read(&mut byte) => true,
                    };
                    if gone {
                        log.lock().unwrap().push(path);
                        return;
                    }
                }
                let _ = write.shutdown().await;
            });
        }
    });
    Ok(HttpStub { port, aborted })
}

/// An embedding server for texts that share words. Not a language model, but enough for
/// memory to store and find things.
pub async fn serve_embeddings() -> anyhow::Result<HttpStub> {
    serve(|_, body| async move {
        let input = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v["input"].as_str().map(str::to_lowercase))
            .unwrap_or_default();
        // Only the text itself, not the prefix that tells a query from a document.
        let input = input.rsplit(['|', '\n']).next().unwrap_or_default().trim();
        let input = input.trim_start_matches("query: ").trim_start_matches("text: ");
        let mut v = vec![0.0f32; 768];
        for word in input.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 3) {
            let hash = word.bytes().fold(5381usize, |h, b| h.wrapping_mul(33) ^ b as usize);
            v[hash % 768] += 1.0;
        }
        v[0] += 0.01;
        Response::json(200, serde_json::json!({ "data": [{ "embedding": v }] }))
    })
    .await
}
