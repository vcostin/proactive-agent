//! The conversation: one `Agent` that answers messages, acts through tools, and writes
//! to the user first when a follow-up is due.
//!
//! Replies run one at a time through a queue. Nothing else waits for them: memory,
//! follow-ups and settings are reachable while a reply is being written.

pub mod adapter;
pub mod clock;
pub mod context;
pub(crate) mod prompt;
pub mod server;
mod initiative;
mod lookup;
mod passages;
mod promise;
mod reply;
#[doc(hidden)]
pub mod testing;
mod tools;
mod window;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Result};
use serde::Serialize;
use tokio::sync::{Notify, OwnedMutexGuard, RwLock};
use uuid::Uuid;

use crate::config::AppConfig;
use crate::memory::{MemoryStore, NewTurn, Recall, Role, StoredTurn};
use crate::proactivity::FollowupBook;
use crate::web::{address, Web, WebStep};

use adapter::{ChatRequest, Delta, GenParams, Message, ModelAdapter};
use clock::Clock;
use context::{AssembledContext, Exchange, Limits, Parts};
use lookup::Lookup;
use reply::Reply;
use server::ModelServer;
use tools::Tools;

/// Model calls that may use tools within one reply. In one more it has to answer.
const MAX_TOOL_ROUNDS: usize = 4;
/// The same when it can look things up: search, read, search again, and still act on it.
const MAX_ROUNDS_ONLINE: usize = 6;
/// Memory helps a reply but must not hold it up when the embed server hangs.
const RECALL_LIMIT: Duration = Duration::from_secs(3);
const SAVE_LIMIT: Duration = Duration::from_secs(3);
/// Facts given to the model although they do not match the message. Whether an allergy matters
/// for "suggest a dessert" is for the model to see, not for a search.
const MAX_OTHER_FACTS: usize = 40;
/// Notes about discussions given to the model although they do not match the message.
const MAX_NEWEST_NOTES: usize = 3;
/// With a smaller context, explaining the internet tools leaves no room for the conversation.
const MIN_ONLINE_WINDOW: usize = 4096;
/// A runaway reply ends here even if the context would allow more.
const MAX_REPLY_TOKENS: usize = 8192;

/// A turn as the UI sees it.
#[derive(Debug, Clone, Serialize)]
pub struct ChatTurn {
    #[serde(flatten)]
    pub turn: StoredTurn,
    /// The user ended this reply early.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
    /// What was looked up on the internet for this reply.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub web: Vec<WebStep>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatState {
    WaitingForModel,
    Thinking,
    Writing,
    Idle,
}

/// Progress of a reply.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatEvent {
    Delta(Delta),
    State(ChatState),
    /// Everything looked up for this reply so far.
    Web(Vec<WebStep>),
    /// A message of its own after the reply, to put it right.
    Correction(StoredTurn),
}

pub type EventSink = Arc<dyn Fn(ChatEvent) + Send + Sync>;

pub struct Agent {
    model: Arc<dyn ModelAdapter>,
    server: Arc<dyn ModelServer>,
    tools: Tools,
    web: Arc<dyn Web>,
    /// Pages read recently, so that talking about one does not fetch it again each time.
    pages: lookup::RecentPages,
    config: Arc<RwLock<AppConfig>>,

    /// Held for a whole reply, and by nothing that a view waits for. Waiters are served in order.
    queue: Arc<tokio::sync::Mutex<()>>,
    /// User messages being answered or queued.
    users: AtomicUsize,
    /// Replies being looked over for something to follow up on, and for room after them.
    noticing: AtomicUsize,
    /// The queue is only held to look whether the last answer is true, see `keep_word`.
    checking: AtomicUsize,
    /// Tells background work on the model to give way, because something is waiting for it.
    give_way: Notify,
    /// Ends the reply in progress.
    stop: Mutex<Option<Arc<Notify>>>,
    /// Goes up when the chat is cleared, so that replies begun before it are not saved.
    epoch: AtomicU64,
    /// First turn of the prompt. Kept between replies, so that the prompt only grows at the
    /// end and llama.cpp can reuse its cache.
    window_start: Mutex<Option<String>>,
    last_context: Mutex<Option<AssembledContext>>,
    /// Text from the internet was in the latest prompt, so what came of it can repeat it.
    exposed: AtomicBool,
    /// The model server last read something else than the conversation, so it would have to read
    /// all of that again for the next message.
    displaced: AtomicBool,
}

impl Agent {
    pub fn new(
        model: Arc<dyn ModelAdapter>,
        server: Arc<dyn ModelServer>,
        memory: MemoryStore,
        followups: Arc<dyn FollowupBook>,
        web: Arc<dyn Web>,
        config: Arc<RwLock<AppConfig>>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            model,
            server,
            tools: Tools { followups, memory, clock },
            web,
            pages: Default::default(),
            config,
            queue: Default::default(),
            users: Default::default(),
            noticing: Default::default(),
            checking: Default::default(),
            give_way: Notify::new(),
            stop: Default::default(),
            epoch: Default::default(),
            window_start: Default::default(),
            last_context: Default::default(),
            exposed: Default::default(),
            displaced: Default::default(),
        }
    }

    pub fn memory(&self) -> &MemoryStore {
        &self.tools.memory
    }

    pub fn model(&self) -> Arc<dyn ModelAdapter> {
        self.model.clone()
    }

    /// Whether a reply is being written or waiting. Background model work should hold off.
    pub fn is_busy(&self) -> bool {
        self.users.load(Ordering::SeqCst) > 0
            || self.noticing.load(Ordering::SeqCst) > 0
            || self.queue.try_lock().is_err()
    }

    /// The latest turns, oldest first.
    pub fn history(&self, limit: usize) -> Result<Vec<ChatTurn>> {
        let stopped = self.memory().stopped_turns()?;
        let mut web = self.memory().web_steps()?;
        let turns = self.memory().recent_turns(limit)?;
        let chat_turn =
            |turn: StoredTurn| ChatTurn { stopped: stopped.contains(&turn.id), web: web.remove(&turn.id).unwrap_or_default(), turn };
        Ok(turns.into_iter().map(chat_turn).collect())
    }

    pub fn last_context(&self) -> Option<AssembledContext> {
        lock(&self.last_context).clone()
    }

    /// End the reply in progress, if any. Its text so far is kept.
    pub fn stop_generation(&self) {
        if let Some(stop) = &*lock(&self.stop) {
            stop.notify_one();
        }
    }

    /// Run `f` between two replies. Used to restart the model server.
    pub async fn between_replies<T>(&self, f: impl std::future::Future<Output = T>) -> T {
        self.give_way.notify_waiters();
        let _turn = self.queue.lock().await;
        // A new server has read nothing yet, so there is nothing to continue.
        *lock(&self.window_start) = None;
        f.await
    }

    /// Forget every turn and fact, and drop replies in progress or waiting.
    pub async fn reset(&self) -> Result<()> {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        self.stop_generation();
        self.give_way.notify_waiters();
        let _turn = self.queue.lock().await;
        self.memory().clear_all()?;
        self.pages.clear();
        *lock(&self.window_start) = None;
        *lock(&self.last_context) = None;
        Ok(())
    }

    /// Answer the user. Waits for a loading model and for replies already in progress.
    pub async fn send_message(self: &Arc<Self>, input: String, on_event: EventSink) -> Result<ChatTurn> {
        let epoch = self.epoch.load(Ordering::SeqCst);
        let (turn, exchange, queue) = self.answer(input, on_event.clone(), epoch).await?;
        self.noticing.fetch_add(1, Ordering::SeqCst);
        let agent = self.clone();
        tokio::spawn(async move {
            let mut look_ahead = None;
            if let Some(Answered { unproven, ahead }) = exchange {
                look_ahead = ahead;
                let _checking = Counted::new(&agent.checking);
                match agent.keep_word(unproven, epoch).await {
                    Ok(Some(correction)) => on_event(ChatEvent::Correction(correction)),
                    Ok(None) => {}
                    Err(e) => eprintln!("[ORCHESTRATOR] could not check that the answer is true: {e:#}"),
                }
            }
            // Only now, because the next message may be "never mind".
            drop(queue);
            if let Some(ahead) = look_ahead {
                if let Err(e) = agent.notice(ahead, epoch).await {
                    eprintln!("[ORCHESTRATOR] could not look for something to follow up on: {e:#}");
                }
            }
            if let Err(e) = agent.make_room_ahead(epoch).await {
                eprintln!("[ORCHESTRATOR] could not make room for the next message: {e:#}");
            }
            agent.noticing.fetch_sub(1, Ordering::SeqCst);
        });
        Ok(turn)
    }

    /// Returns the saved reply and, unless it dealt with follow-ups, what to look over after it.
    /// No other reply starts before the guard is dropped.
    async fn answer(
        &self,
        input: String,
        on_event: EventSink,
        epoch: u64,
    ) -> Result<(ChatTurn, Option<Answered>, OwnedMutexGuard<()>)> {
        let input = input.trim().to_string();
        if input.is_empty() {
            bail!("The message is empty.");
        }
        let sent_at = self.tools.clock.now();
        let _user = Counted::new(&self.users);
        self.give_way.notify_waiters();
        let queue = self.queue.clone().lock_owned().await;
        self.check_epoch(epoch)?;

        let stop = Arc::new(Notify::new());
        *lock(&self.stop) = Some(stop.clone());
        // A reset between the check above and this point found nothing to stop.
        let reply = Reply::new(on_event);
        let _idle = reply.idle_when_done();
        self.check_epoch(epoch)?;
        // Dropping the losing future closes the connection, which ends generation.
        let outcome = tokio::select! {
            biased;
            _ = stop.notified() => None,
            r = self.reply(&input, &reply) => Some(r),
        };
        *lock(&self.stop) = None;
        self.check_epoch(epoch)?;
        let stopped = outcome.is_none();
        let exchange = outcome.transpose()?.flatten();

        self.save(Role::User, input, sent_at).await;
        let text = reply.text();
        let web = reply.web();
        let now = self.tools.clock.now();
        if text.is_empty() {
            // Stopped before the first word: nothing worth keeping.
            return Ok((ChatTurn { turn: unsaved(Role::Assistant, text, now), stopped, web }, None, queue));
        }
        if !web.is_empty() {
            self.exposed.store(true, Ordering::SeqCst);
        }
        let turn = self.save(Role::Assistant, text, now).await;
        if !web.is_empty() {
            if let Err(e) = self.memory().set_web_steps(&turn.id, &web) {
                eprintln!("[MEMORY] could not save what was looked up: {e:#}");
            }
        }
        if stopped {
            if let Err(e) = self.memory().mark_stopped(&turn.id) {
                eprintln!("[MEMORY] could not mark turn as stopped: {e:#}");
            }
        }
        Ok((ChatTurn { turn, stopped, web }, exchange, queue))
    }

    fn check_epoch(&self, epoch: u64) -> Result<()> {
        if self.epoch.load(Ordering::SeqCst) != epoch {
            bail!("The chat was cleared before this message was answered.");
        }
        Ok(())
    }

    /// Generate the reply to `input` into `reply`: model calls until one asks for no tools.
    /// Returns what `keep_word` and `notice` should look over.
    async fn reply(&self, input: &str, reply: &Reply) -> Result<Option<Answered>> {
        self.server.wait_ready(&|| reply.state(ChatState::WaitingForModel)).await?;
        reply.state(ChatState::Thinking);

        let (cfg, limits) = self.settings().await;
        let mut request = format!("{input}\n\n{}", prompt::answer_language(input));
        if !address::links(input).is_empty() {
            let wanted = self.config.read().await.internet.read_links;
            request = format!("{request}\n{}", prompt::link_note(cfg.internet.read_links, wanted));
        }
        let mut parts = self.parts_for(&request, Some(input), true, &cfg, limits).await?;
        let steps = self.web_steps();
        if let Some(url) = lookup::just_read(&parts.history, &steps).filter(|_| !parts.pages.is_empty()) {
            parts.input = format!("{}\n{}", parts.input, prompt::read_again_note(&url));
        }
        let mut lookup = Lookup::new(&cfg.internet, input, &parts, &steps, self.exposed.load(Ordering::SeqCst));
        let (mut exchange, prompt) = Exchange::new(parts, limits, &*self.server, &*self.tools.clock).await?;
        *lock(&self.window_start) = prompt.oldest_turn;
        *lock(&self.last_context) = Some(prompt.inspect);
        self.displaced.store(false, Ordering::SeqCst);

        let mut done: Vec<ToolRun> = Vec::new();
        let mut day = prompt::named_day(input, &*self.tools.clock);
        // A call for another day than the user named, sent back to the model, and the round of it.
        let mut held: Option<(usize, adapter::FunctionCall)> = None;
        let mut asked_again = false;
        let online = cfg.internet.read_links || cfg.internet.search;
        let last = if online { MAX_ROUNDS_ONLINE } else { MAX_TOOL_ROUNDS };
        for round in 0..=last {
            let req = ChatRequest {
                messages: exchange.messages(),
                // Offered to the end, also when they are no longer carried out. Without them the
                // server passes a call on as text, and the user would see it.
                tools: tools::specs(&cfg.internet),
                params: GenParams { temperature: cfg.temperature, top_p: cfg.top_p },
                thinking: cfg.thinking,
                max_tokens: Some(exchange.room().clamp(256, MAX_REPLY_TOKENS) as u32),
                json_schema: None,
            };
            reply.begin_round();
            let result = self.model.chat(req, &mut |d| reply.delta(d)).await;
            let completion = match result {
                Ok(c) => {
                    reply.end_round();
                    c
                }
                // The action already happened, so report it instead of an error that
                // would make the user ask again.
                Err(e) if done.iter().any(|d| d.result.confirmation.is_some()) => {
                    eprintln!("[ADAPTER] reply failed after a tool ran: {e:#}");
                    break;
                }
                Err(e) if held.is_some() => {
                    eprintln!("[ADAPTER] reply failed before a call was repeated: {e:#}");
                    break;
                }
                Err(e) => {
                    // If the server died, its own explanation is more useful.
                    self.explain_failure().await?;
                    return Err(e);
                }
            };
            // Now and then nothing comes, or only a tool call written as text, which is not shown.
            // Asked again, the model answers. Not after it has used up all its tokens.
            let cut_off = completion.finish_reason.as_deref() == Some("length");
            let acted = done.iter().any(|d| d.result.confirmation.is_some());
            let blank = completion.tool_calls.is_empty() && reply.is_blank();
            if blank && !acted && !asked_again && !cut_off && round < last {
                eprintln!("[ORCHESTRATOR] no answer came ({} tokens), asking again", completion.completion_tokens);
                asked_again = true;
                // The same prompt could end the same way.
                exchange.push(Message::new("user", prompt::NO_ANSWER_CAME), &*self.server).await;
                continue;
            }
            if completion.tool_calls.is_empty() || round == last {
                break;
            }

            reply.state(ChatState::Thinking);
            let mut calls = completion.tool_calls;
            for (i, call) in calls.iter_mut().enumerate() {
                if call.id.is_empty() {
                    call.id = format!("call{round}{i}");
                }
            }
            let mut results = Vec::new();
            for call in &calls {
                let key = (call.function.name.clone(), call.function.arguments.clone());
                let repeated = done.iter().any(|d| d.key == key && d.result.confirmation.is_some());
                let text = if let Some(text) = self.look_up(&call.function, &mut lookup, &mut exchange, reply).await {
                    text
                } else if repeated {
                    "Already done in this turn. Now answer the user.".to_string()
                } else if let Some(refusal) = self.refusal(&call.function, &mut lookup).await {
                    tools::ToolResult::error(refusal).text
                } else if let Some(wrong) = self.tools.other_day(&call.function, input, &mut day) {
                    held = Some((round, call.function.clone()));
                    tools::ToolResult::error(wrong).text
                } else {
                    // Spawned, so that stopping the reply cannot interrupt a write halfway.
                    let (tools, function) = (self.tools.clone(), call.function.clone());
                    let result = tokio::spawn(async move { tools.run(&function).await }).await?;
                    let text = result.text.clone();
                    // Called again. In the same round it can also be for something else.
                    if matches!(key.0.trim(), tools::SCHEDULE | tools::CHANGE) && result.confirmation.is_some() {
                        held.take_if(|(then, old)| *then < round || tools::corrects(&call.function, old));
                    }
                    done.push(ToolRun { key, result });
                    text
                };
                let text = if completion.content.trim().is_empty() {
                    text
                } else {
                    format!("{text}\n{}", prompt::ALREADY_SHOWN)
                };
                results.push(Message { tool_call_id: Some(call.id.clone()), ..Message::new("tool", text) });
            }
            calls.iter_mut().for_each(|call| tools::repair_args(&mut call.function));
            exchange.push(Message { tool_calls: calls, ..Message::new("assistant", completion.content) }, &*self.server).await;
            if let Some(result) = results.last_mut().filter(|_| round + 1 == last) {
                result.content = format!("{}\n{}", result.content, prompt::LAST_ROUND);
            }
            for result in results {
                exchange.push(result, &*self.server).await;
            }
        }

        // The model mostly answers as if it had called again. Better on that day than not at all.
        if let Some((_, function)) = held {
            let key = (function.name.clone(), function.arguments.clone());
            let tools = self.tools.clone();
            let result = tokio::spawn(async move { tools.run(&function).await }).await?;
            done.push(ToolRun { key, result });
        }

        // Follow-ups were already dealt with, unless one was only cancelled: that can be the first
        // half of a change.
        let did = |tool: &str| done.iter().any(|d| d.key.0.trim() == tool && d.result.confirmation.is_some());
        let scheduled = did(tools::SCHEDULE) || did(tools::CHANGE);
        let cancelled = did(tools::CANCEL);
        if reply.is_blank() {
            let confirmations: Vec<String> = done.into_iter().filter_map(|d| d.result.confirmation).collect();
            reply.begin_round();
            reply.delta(Delta::Content(if confirmations.is_empty() && lookup.used() {
                "I looked, but did not get to a clear answer. You can see above what I tried.".into()
            } else if confirmations.is_empty() {
                "Sorry, I could not come up with an answer to that. Could you say it differently?".into()
            } else {
                confirmations.join("\n")
            }));
            reply.end_round();
        }
        if scheduled {
            return Ok(None);
        }
        let answered = [Message::new("assistant", reply.text())];
        let apart = lookup.exposed();
        let whole = [exchange.messages(), answered.to_vec()].concat();
        // What the user has planned is for the user to say, not for a page.
        let own = if apart {
            let mut parts = lookup::without_web(exchange.parts().clone(), &steps);
            // This prompt has little in common with the one in the cache, so it is kept short.
            // What the user plans is in the last messages.
            parts.history.drain(..parts.history.len().saturating_sub(limits.keep_turns));
            match context::fit(parts, limits, &*self.server, &*self.tools.clock).await {
                Ok(prompt) => Some([prompt.messages, vec![Message::new("assistant", prompt::ANSWERED)]].concat()),
                Err(e) => {
                    eprintln!("[ORCHESTRATOR] not looking for something to follow up on: {e:#}");
                    None
                }
            }
        } else {
            Some(whole.clone())
        };
        let Some(own) = own else { return Ok(None) };
        let ahead = (cfg.proactivity.check_ins && !cancelled).then(|| LookAhead {
            input: input.into(),
            messages: own.clone(),
            apart,
            language: prompt::language_of(input),
        });
        Ok(Some(Answered { unproven: Unproven { messages: whole, own, lookup, cancelled }, ahead }))
    }

    /// After a failed call: if the server is gone, fail with the reason it gave.
    async fn explain_failure(&self) -> Result<()> {
        // Give the process a moment to be reported as exited.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let check = self.server.wait_ready(&|| {});
        tokio::time::timeout(Duration::from_secs(1), check).await.unwrap_or(Ok(()))
    }

    /// What goes into the prompt for `input`. `query` finds memories; `with_pending` lists the
    /// follow-ups, which a due message must not mention; that is also the one with a deadline.
    /// Every kind of call starts with the same system prompt, tools and turns, so that none of
    /// them costs another its prompt cache.
    async fn parts_for(&self, input: &str, query: Option<&str>, with_pending: bool, cfg: &AppConfig, limits: Limits) -> Result<Parts> {
        let internet = &cfg.internet;
        let (system, tools) = (prompt::system(cfg.persona(), &cfg.agent_name, internet), tools::specs(internet));
        let size = context::tokens(&*self.server, input).await;
        let room = window::room(&system, &tools, size, limits, &*self.server).await;
        let window::Stretch { turns: mut history, moved } = self.stretch(room, limits).await?;
        let steps = self.web_steps();
        let looked_up = lookup::settle(&mut history, &steps, |id| self.memory().is_exposed(id).unwrap_or(true));
        if moved && !with_pending {
            // A due message has a deadline, which reading a long conversation anew could miss.
            // The next reply does that.
            history.drain(..history.len().saturating_sub(limits.keep_turns));
        }
        let mut recall = match query {
            Some(q) => self.recall(q, cfg.top_k_semantic, cfg.top_k_episodic, &history).await,
            None => Recall::default(),
        };
        let other_facts = match query {
            Some(_) => self.memory().other_facts(&recall.facts, MAX_OTHER_FACTS).unwrap_or_else(|e| {
                eprintln!("[MEMORY] could not read facts: {e:#}");
                Vec::new()
            }),
            None => Vec::new(),
        };
        // Only for replies: a reminder says what it has to say, and nothing else.
        recall.notes = match query {
            Some(_) if with_pending => {
                let found = std::mem::take(&mut recall.notes);
                self.memory().with_newest_notes(found, MAX_NEWEST_NOTES).unwrap_or_else(|e| {
                    eprintln!("[MEMORY] could not read notes: {e:#}");
                    Vec::new()
                })
            }
            _ => Vec::new(),
        };
        // An answer after a look-up is recalled without it, and may be all that is left of the page.
        let exposed = looked_up || recall.turns.iter().any(|t| self.memory().is_exposed(&t.id).unwrap_or(true));
        self.exposed.store(exposed, Ordering::SeqCst);
        let followups = if with_pending { self.tools.followups.pending().await } else { Vec::new() };
        let pages = if internet.read_links || internet.search { lookup::pages_read(&history, &steps) } else { vec![] };
        Ok(Parts {
            system,
            tools,
            history,
            recall,
            other_facts,
            followups,
            pages,
            input: input.to_string(),
        })
    }

    fn web_steps(&self) -> HashMap<String, Vec<WebStep>> {
        self.memory().web_steps().unwrap_or_else(|e| {
            eprintln!("[MEMORY] could not read what was looked up: {e:#}");
            HashMap::new()
        })
    }

    /// The settings as they apply now, and the room there is for a prompt.
    async fn settings(&self) -> (AppConfig, Limits) {
        let mut cfg = self.config.read().await.clone();
        let limits = self.limits(&cfg).await;
        if limits.window < MIN_ONLINE_WINDOW {
            cfg.internet = Default::default();
        }
        (cfg, limits)
    }

    async fn limits(&self, cfg: &AppConfig) -> Limits {
        let window = self.server.context_window().await.unwrap_or(cfg.context_window_tokens);
        // Thinking uses up reply space too.
        let reserve = if cfg.thinking { (window / 3).min(4096) } else { (window / 4).min(1024) };
        Limits { window, reserve, keep_turns: cfg.recent_turns_window }
    }

    async fn recall(&self, query: &str, facts: usize, turns: usize, in_prompt: &[StoredTurn]) -> Recall {
        let exclude: Vec<String> = in_prompt.iter().map(|t| t.id.clone()).collect();
        let recall = self.memory().recall(query, facts, turns, &exclude);
        match tokio::time::timeout(RECALL_LIMIT, recall).await {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                eprintln!("[MEMORY] answering without recall: {e:#}");
                Recall::default()
            }
            Err(_) => {
                eprintln!("[MEMORY] answering without recall: timed out");
                Recall::default()
            }
        }
    }

    /// Save a turn. The user gets the text even when saving fails or embedding is slow: the
    /// text is stored first, and an embedding cut off here is made up for by the memory loop.
    async fn save(&self, role: Role, content: String, created_at: chrono::DateTime<chrono::Utc>) -> StoredTurn {
        let new = NewTurn { role, content: content.clone(), created_at };
        match tokio::time::timeout(SAVE_LIMIT, self.memory().record_turn(new)).await {
            Ok(Ok(turn)) => return self.saved(turn),
            Ok(Err(e)) => eprintln!("[MEMORY] could not save turn: {e:#}"),
            Err(_) => {
                let recent = self.memory().recent_turns(4).unwrap_or_default();
                let same = |t: &StoredTurn| t.role == role && t.created_at == created_at && t.content == content;
                if let Some(turn) = recent.into_iter().rev().find(same) {
                    return self.saved(turn);
                }
                eprintln!("[MEMORY] saving a turn is taking too long");
            }
        }
        unsaved(role, content, created_at)
    }

    /// Note down whether a turn can repeat text from the internet. It must not reach the notes
    /// about discussions, which stay in the prompt for much longer than the turn does.
    fn saved(&self, turn: StoredTurn) -> StoredTurn {
        if turn.role != Role::User && self.exposed.load(Ordering::SeqCst) {
            if let Err(e) = self.memory().mark_exposed(&turn.id) {
                eprintln!("[MEMORY] could not mark a turn: {e:#}");
            }
        }
        turn
    }
}

/// What to look over after an answer that set no follow-up.
struct Answered {
    unproven: Unproven,
    ahead: Option<LookAhead>,
}

/// An answer that may say something was done which was not.
struct Unproven {
    messages: Vec<Message>,
    /// The same without text from the internet.
    own: Vec<Message>,
    lookup: Lookup,
    /// Something was cancelled, but nothing was set.
    cancelled: bool,
}

/// A message with its answer, as the model may see it to think about what the user has planned.
struct LookAhead {
    input: String,
    messages: Vec<Message>,
    /// They are not a continuation of the conversation.
    apart: bool,
    language: Option<&'static str>,
}

struct ToolRun {
    /// Name and arguments, to notice a model that repeats itself.
    key: (String, String),
    result: tools::ToolResult,
}

fn unsaved(role: Role, content: String, created_at: chrono::DateTime<chrono::Utc>) -> StoredTurn {
    StoredTurn { id: Uuid::new_v4().to_string(), role, content, created_at }
}

struct Counted<'a>(&'a AtomicUsize);

impl<'a> Counted<'a> {
    fn new(n: &'a AtomicUsize) -> Self {
        n.fetch_add(1, Ordering::SeqCst);
        Self(n)
    }
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
