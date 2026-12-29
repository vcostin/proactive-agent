//! Which stretch of the conversation the model sees: as many of the latest turns as fit.
//!
//! Reading the prompt is what the user waits for, and llama.cpp skips the part it has read
//! before. So the stretch begins at the same turn from one reply to the next and only grows at
//! its end. When it is full, half of it is given up at once. That costs one long read (measured
//! on a Radeon with 16 GB, Gemma 4 12B: about 1,100 tokens per second), and then none for
//! dozens of messages. Giving up less would make that read longer and more frequent.

use std::sync::atomic::Ordering;

use anyhow::Result;

use super::adapter::{ChatRequest, ToolSpec};
use super::context::{self, Limits, PER_MESSAGE};
use super::server::ModelServer;
use super::{lock, prompt, tools, Agent, MAX_REPLY_TOKENS};
use crate::memory::{Role, StoredTurn};

/// One part in this many of the context is left to facts, past messages, follow-ups and notes,
/// so that a long conversation does not push them out.
const MEMORIES: usize = 6;
/// And one in this many to the answer, if that is more than the usual reserve. Otherwise a full
/// context would cut long answers short.
const ANSWER: usize = 8;
/// More bytes per token than any language has. Limits what is read from the database.
const MAX_BYTES_PER_TOKEN: usize = 8;
/// Turns counted at the same time.
const BATCH: usize = 16;
/// Tokens of a usual next message, for making room before it comes.
const NEXT_MESSAGE: usize = 200;

/// The turns for one prompt.
pub(super) struct Stretch {
    pub turns: Vec<StoredTurn>,
    /// It begins somewhere else than the last one, so the model has to read all of it.
    pub moved: bool,
}

/// Tokens there are for the conversation, next to everything else.
pub(super) async fn room(system: &str, tools: &[ToolSpec], input: usize, limits: Limits, server: &dyn ModelServer) -> usize {
    let tools = context::tools_text(tools);
    let (system, tools) = tokio::join!(context::tokens(server, system), context::tokens(server, &tools));
    let answer = limits.reserve.max((limits.window / ANSWER).min(MAX_REPLY_TOKENS));
    let left = limits.window.saturating_sub(system + tools + input + limits.window / 50 + 3 * PER_MESSAGE);
    let beside_memories = left.saturating_sub(answer + limits.window / MEMORIES);
    // In a small context the conversation comes first. `context::fit` then leaves out memories
    // that do not match the message.
    beside_memories.max(left.saturating_sub(limits.reserve).min(limits.window / 3))
}

impl Agent {
    /// The turns to show in `room` tokens. Begins where the last prompt began, until that no
    /// longer fits.
    pub(super) async fn stretch(&self, room: usize, limits: Limits) -> Result<Stretch> {
        let mut turns = self.memory().latest_turns(limits.window * MAX_BYTES_PER_TOKEN)?;
        let start = lock(&self.window_start).clone();
        if let Some(from) = start.and_then(|id| turns.iter().position(|t| t.id == id)) {
            if self.fitting(&turns[from..], room).await == turns.len() - from {
                turns.drain(..from);
                return Ok(Stretch { turns, moved: false });
            }
        }
        let least = self.fitting(&turns, room * 3 / 4).await.min(limits.keep_turns);
        let mut from = turns.len() - self.fitting(&turns, room / 2).await.max(least);
        // Begin with a message rather than with the answer to one that is gone.
        if from > 0 && turns.len() - from > least && turns[from].role == Role::Assistant {
            from += 1;
        }
        turns.drain(..from);
        Ok(Stretch { turns, moved: true })
    }

    /// How many of the latest `turns` fit in `room`. Counts no more of them than it has to.
    async fn fitting(&self, turns: &[StoredTurn], room: usize) -> usize {
        let (mut used, mut fitting) = (0, 0);
        for batch in turns.rchunks(BATCH) {
            let texts = batch.iter().map(|t| context::tokens(&*self.server, &t.content));
            for size in futures::future::join_all(texts).await.into_iter().rev() {
                used += size + PER_MESSAGE;
                if used > room {
                    return fitting;
                }
                fitting += 1;
            }
        }
        fitting
    }

    /// If the next message would not fit any more, give up the older half now and let the model
    /// read the rest, while the user reads the answer. Otherwise they would wait for it later.
    /// The same when something else took the place of the conversation in the model server.
    pub(super) async fn make_room_ahead(&self, epoch: u64) -> Result<()> {
        if lock(&self.window_start).is_none() {
            return Ok(()); // The conversation has only just begun.
        }
        let work = async {
            let (cfg, limits) = self.settings().await;
            let (system, tools) = (prompt::system(cfg.persona(), &cfg.agent_name, &cfg.internet), tools::specs(&cfg.internet));
            let room = room(&system, &tools, NEXT_MESSAGE, limits, &*self.server).await;
            let stretch = self.stretch(room, limits).await?;
            if stretch.turns.is_empty() || !(stretch.moved || self.displaced.load(Ordering::SeqCst)) {
                return Ok(());
            }
            *lock(&self.window_start) = stretch.turns.first().map(|t| t.id.clone());
            let parts = self.parts_for("…", None, true, &cfg, limits).await?;
            let prompt = context::fit(parts, limits, &*self.server, &*self.tools.clock).await?;
            *lock(&self.window_start) = prompt.oldest_turn;
            self.check_epoch(epoch)?;
            let request = ChatRequest {
                messages: prompt.messages,
                tools,
                thinking: cfg.thinking,
                max_tokens: Some(1),
                ..Default::default()
            };
            self.model.chat(request, &mut |_| {}).await?;
            self.displaced.store(false, Ordering::SeqCst);
            Ok(())
        };
        self.unless_needed(work).await.map(|_| ())
    }
}
