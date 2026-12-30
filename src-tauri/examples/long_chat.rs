//! How long does the first word take in a long conversation? Runs the real `Agent` against a
//! running llama-server, with a conversation that fills the context.
//!
//!   cargo run --example long_chat -- PORT CONTEXT [MESSAGES=6]
//!
//! CONTEXT may be smaller than what the server has. "start" is the first message after the app
//! was opened, which reads the same amount as a message right after the older half was given up.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::Utc;
use proactive_agent_lib::config::AppConfig;
use proactive_agent_lib::memory::{MemoryStore, NewTurn, Role};
use proactive_agent_lib::orchestrator::adapter::{ChatRequest, Completion, Delta, LlamaCppAdapter, ModelAdapter};
use proactive_agent_lib::orchestrator::clock::Clock;
use proactive_agent_lib::orchestrator::server::{LlamaServer, ModelServer};
use proactive_agent_lib::orchestrator::testing::{serve_embeddings, FakeWeb, FixedClock, InMemoryFollowups};
use proactive_agent_lib::orchestrator::{Agent, EventSink};
use tokio::sync::RwLock;

/// The server, as if it had a context of this size.
struct Smaller(LlamaServer, usize);

#[async_trait]
impl ModelServer for Smaller {
    async fn wait_ready(&self, on_wait: &(dyn Fn() + Send + Sync)) -> Result<()> {
        self.0.wait_ready(on_wait).await
    }
    async fn context_window(&self) -> Option<usize> {
        Some(self.1)
    }
    async fn count_tokens(&self, text: &str) -> Option<usize> {
        self.0.count_tokens(text).await
    }
}

/// One model call: what it was for, when it began, when the first word came, and its size.
struct Call {
    kind: &'static str,
    began: Instant,
    first: Option<Duration>,
    took: Duration,
    turns: usize,
    tokens: u32,
}

struct Timed(LlamaCppAdapter, Arc<Mutex<Vec<Call>>>);

#[async_trait]
impl ModelAdapter for Timed {
    async fn chat(&self, req: ChatRequest, on_delta: &mut (dyn FnMut(Delta) + Send)) -> Result<Completion> {
        let kind = match (&req.json_schema, req.max_tokens) {
            (Some(_), _) => "check-in",
            (_, Some(1)) => "ahead",
            _ => "reply",
        };
        let (began, turns, mut first) = (Instant::now(), req.messages.len(), None);
        let mut watch = |d| {
            first.get_or_insert(began.elapsed());
            on_delta(d);
        };
        let out = self.0.chat(req, &mut watch).await?;
        self.1.lock().unwrap().push(Call { kind, began, first, took: began.elapsed(), turns, tokens: out.prompt_tokens });
        Ok(out)
    }
}

const THINGS: [&str; 12] = [
    "the garden fence", "my cousin's wedding", "the old piano", "a train to the coast", "the leaking tap", "our book club",
    "the neighbour's cat", "a recipe with quinces", "the night bus", "my mother's letters", "the chess evening", "a broken lamp",
];

#[tokio::main]
async fn main() -> Result<()> {
    let numbers: Vec<usize> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let (port, window) = (*numbers.first().context("usage: long_chat PORT CONTEXT")? as u16, *numbers.get(1).context("CONTEXT?")?);
    let messages = numbers.get(2).copied().unwrap_or(6);
    let dir = std::env::temp_dir().join(format!("long-chat-{}", uuid::Uuid::new_v4()));
    let clock: Arc<dyn Clock> = Arc::new(FixedClock(Utc::now().fixed_offset()));
    let memory = MemoryStore::open(&dir, serve_embeddings().await?.port)?;
    // Different on every run, so that the server cannot know it.
    let mark = uuid::Uuid::new_v4().to_string();
    let seed = |i: usize| {
        let (a, b) = (THINGS[i % 12], THINGS[(i * 7 + 3) % 12]);
        (
            format!("{} So today I was thinking about {a} again, and then {b} came up, number {i}.", if i.is_multiple_of(9) { &mark } else { "Hm." }),
            format!("Funny how {a} keeps coming back to you. I would not have put {b} next to it, but it makes sense when you \
                     say it. If it were up to me, I would leave {b} for the weekend and enjoy {a} first, since that is \
                     what you talk about with the most warmth, and the rest can wait for {i} days."),
        )
    };
    let mut at = Utc::now() - chrono::Duration::days(1);
    let mut said = 0;
    let mut record = |n: usize| {
        let new: Vec<NewTurn> = (said..said + n)
            .flat_map(|i| {
                let (user, agent) = seed(i);
                at += chrono::Duration::seconds(20);
                [(Role::User, user), (Role::Assistant, agent)].map(|(role, content)| NewTurn { role, content, created_at: at })
            })
            .collect();
        said += n;
        new
    };
    for turn in record(window / 60) {
        memory.record_turn(turn).await?;
    }

    let calls: Arc<Mutex<Vec<Call>>> = Arc::default();
    let url = format!("http://127.0.0.1:{port}");
    let agent = Arc::new(Agent::new(
        Arc::new(Timed(LlamaCppAdapter::with_base_url(&url), calls.clone())),
        Arc::new(Smaller(LlamaServer::external(&url), window)),
        memory.clone(),
        Arc::new(InMemoryFollowups::new(clock.clone())),
        Arc::new(FakeWeb::default()),
        Arc::new(RwLock::new(AppConfig::with_data_dir(dir.clone()))),
        clock,
    ));
    println!("{:<8} {:>8} {:>8} {:>9} {:>11} {:>8}", "call", "messages", "tokens", "before it", "first word", "whole");
    for i in 0..messages {
        let sent = Instant::now();
        let silent: EventSink = Arc::new(|_| {});
        agent.send_message(format!("And what about {}? One sentence.", THINGS[i % 12]), silent).await?;
        while agent.is_busy() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        for c in calls.lock().unwrap().drain(..) {
            let before = if c.kind == "reply" { format!("{:.0} ms", (c.began - sent).as_secs_f64() * 1000.0) } else { "-".into() };
            let first = c.first.map_or("-".into(), |f| format!("{:.2} s", f.as_secs_f64()));
            println!("{:<8} {:>8} {:>8} {before:>9} {first:>11} {:>6.2} s", c.kind, c.turns, c.tokens, c.took.as_secs_f64());
        }
        // Up to where it is nearly full, without waiting for the model to write all of it.
        if i == 2 {
            for turn in record(window / 500) {
                memory.record_turn(turn).await?;
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
