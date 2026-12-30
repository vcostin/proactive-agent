//! What the agent does without being asked: noticing things to follow up on, and writing
//! to the user first.
//!
//! In each case the model only fills in a form (a JSON schema). Whether anything happens
//! follows from its answers in code, because small models are bad at restraint and at
//! comparing times, and good at extracting facts.

use std::future::Future;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::MutexGuard;
use tokio::time::Instant;

use super::adapter::{ChatRequest, GenParams, Message, ToolSpec};
use super::clock::LocalTime;
use super::lookup::Lookup;
use super::prompt::{self, Ahead, Claim, HelloDraft, IdleVerdict};
use super::{context, lookup, tools, Agent, LookAhead, Unproven, MAX_TOOL_ROUNDS};
use crate::memory::{ChatBusy, Note, Noted, Role, StoredTurn};
use crate::proactivity::{verbatim, Followup, FollowupKind, NewFollowup, Occasion, SpeakUp, When};

/// A reminder may wait this long for a reply in progress and for the model to word it.
/// With `SAVE_LIMIT` this stays below the delivery engine's own limit of 20 s, so that
/// nothing is cut off halfway.
const DUE_LIMIT: Duration = Duration::from_secs(15);
/// For work that nobody is waiting for.
const BACKGROUND_LIMIT: Duration = Duration::from_secs(60);
/// For looking whether an answer claimed something that was not done, and for doing it. Both
/// usually take half a second. The next message waits for them.
const CLAIM_LIMIT: Duration = Duration::from_secs(6);
const KEEP_LIMIT: Duration = Duration::from_secs(12);
/// A reminder that is due waits this long for them, and then goes out as it was written.
const CHECK_LIMIT: Duration = Duration::from_secs(2);
pub(super) const SCHEDULE: &str = "schedule_followup";
pub(super) const CANCEL: &str = "cancel_followup";
/// How long after an event to ask about it.
const AFTER_EVENT: chrono::Duration = chrono::Duration::hours(1);
/// Two check-ins closer together than this are most likely about the same thing.
const SAME_CHECK_IN: chrono::Duration = chrono::Duration::hours(3);
/// Two reminders with the same text closer together than this are one, set twice.
const SAME_REMINDER: chrono::Duration = chrono::Duration::minutes(10);

/// The agent comes back to an open topic this often on its own, and not again within some days.
const MAX_RAISED: u32 = 2;
const LET_REST: chrono::Duration = chrono::Duration::days(4);
/// What was said more recently than this is not over yet: its topics are not brought up again,
/// and the daily message asks nothing that was just answered.
const JUST_TALKED: chrono::Duration = chrono::Duration::hours(3);
/// Discussions to note down before the daily message, at most. There is rarely more than one.
const MAX_CATCH_UP: usize = 4;
const MAX_TOPICS: usize = 5;
const HELLO_ATTEMPTS: usize = 3;
/// Earlier hellos shown to the model, so that it writes something else.
const EARLIER_HELLOS: usize = 7;

/// What was done to make an answer true.
#[derive(Default)]
struct Done {
    set: bool,
    cancelled: bool,
    /// The model called a tool for it.
    tried: bool,
}

#[async_trait]
impl SpeakUp for Agent {
    async fn speak_up(&self, occasion: Occasion) -> Result<Option<StoredTurn>> {
        match occasion {
            Occasion::Due(items) if items.is_empty() => Ok(None),
            Occasion::Due(items) => Ok(Some(self.deliver(&items).await)),
            Occasion::Idle { since } => self.consider_speaking(since).await,
            Occasion::Hello => self.say_hello().await,
        }
    }
}

impl Agent {
    async fn deliver(&self, items: &[Followup]) -> StoredTurn {
        let deadline = Instant::now() + DUE_LIMIT;
        self.give_way.notify_waiters();
        // Keep the queue until the message is saved, so that no reply starts without it.
        let turn = tokio::select! {
            turn = tokio::time::timeout_at(deadline, self.queue.lock()) => turn.ok(),
            _ = self.checked_for_too_long() => None,
        };
        let composed = match &turn {
            Some(_) => tokio::time::timeout_at(deadline, self.compose_due(items)).await.unwrap_or_else(|e| Err(e.into())),
            None => Err(anyhow::anyhow!("a reply is still in progress")),
        };
        let text = composed.unwrap_or_else(|e| {
            eprintln!("[SCHEDULER] sending the follow-up as it was written: {e:#}");
            verbatim(items, &*self.tools.clock)
        });
        self.save(Role::Proactive, text, self.tools.clock.now()).await
    }

    /// Returns when the queue was held for `CHECK_LIMIT` only to look over the last answer.
    async fn checked_for_too_long(&self) {
        const STEP: Duration = Duration::from_millis(100);
        let mut waited = Duration::ZERO;
        while waited < CHECK_LIMIT {
            tokio::time::sleep(STEP).await;
            waited = if self.checking.load(Ordering::SeqCst) { waited + STEP } else { Duration::ZERO };
        }
    }

    async fn compose_due(&self, items: &[Followup]) -> Result<String> {
        #[derive(Deserialize)]
        struct Draft {
            message: String,
        }
        self.server.wait_ready(&|| {}).await?;
        let request = prompt::due_request(items, self.tools.clock.now(), &*self.tools.clock, self.user_language(items));
        let about: Vec<&str> = items.iter().map(|f| f.message.as_str()).collect();
        let messages = self.own_prompt(&request, Some(&about.join("\n")), false).await?;
        let draft: Draft = self.fill_in(messages, prompt::due_schema()).await?;
        Some(draft.message.trim().to_string()).filter(|m| !m.is_empty()).context("the model wrote nothing")
    }

    /// The language to write in when there is no message to answer.
    fn user_language(&self, about: &[Followup]) -> Option<&'static str> {
        let recent = self.memory().recent_turns(8).unwrap_or_default();
        let said = recent.iter().filter(|t| t.role == Role::User).map(|t| t.content.as_str());
        prompt::language_of(&said.chain(about.iter().map(|f| f.message.as_str())).collect::<Vec<_>>().join("\n"))
    }

    async fn consider_speaking(&self, since: DateTime<Utc>) -> Result<Option<StoredTurn>> {
        let epoch = self.epoch.load(Ordering::SeqCst);
        if self.memory().turn_count()? == 0 {
            return Ok(None);
        }
        let verdict = self.unless_needed(async {
            self.server.wait_ready(&|| {}).await?;
            let now = self.tools.clock.now();
            let request = prompt::idle_request(since, now, self.user_language(&[]));
            self.fill_in::<IdleVerdict>(self.own_prompt(&request, None, true).await?, prompt::idle_schema()).await
        });
        let Some((_turn, verdict)) = verdict.await? else { return Ok(None) };

        let text = verdict.text.trim();
        let over = prompt::parse_time(&verdict.over_at).is_some_and(|t| t <= self.tools.clock.now_local().naive_local());
        let silent = prompt::is_none(&verdict.matter) || verdict.outcome_known || verdict.raised_before || !over;
        if silent || prompt::is_none(text) || self.check_epoch(epoch).is_err() {
            return Ok(None);
        }
        Ok(Some(self.save(Role::Proactive, text.to_string(), self.tools.clock.now()).await))
    }

    /// The daily message. `None` if nothing usable came of it; the engine then asks again.
    async fn say_hello(&self) -> Result<Option<StoredTurn>> {
        let epoch = self.epoch.load(Ordering::SeqCst);
        if self.memory().turn_count()? == 0 {
            return Ok(None);
        }
        let Some((_turn, (text, topic))) = self.unless_needed(self.compose_hello()).await? else { return Ok(None) };
        let wanted = self.config.read().await.proactivity.hello_hour().is_some();
        if !wanted || self.check_epoch(epoch).is_err() {
            return Ok(None);
        }
        let turn = self.save(Role::Proactive, text, self.tools.clock.now()).await;
        let marked = self.memory().mark_hello(&turn.id);
        let raised = topic.map_or(Ok(()), |note| self.memory().mark_raised(&note.id, turn.created_at));
        if let Err(e) = marked.and(raised) {
            eprintln!("[MEMORY] could not note what the daily message was about: {e:#}");
        }
        Ok(Some(turn))
    }

    /// The text, and the topic it comes back to.
    async fn compose_hello(&self) -> Result<(String, Option<Note>)> {
        self.server.wait_ready(&|| {}).await?;
        self.catch_up_on_notes().await;
        let clock = &*self.tools.clock;
        let now = clock.now();
        let open: Vec<Note> = self.memory().list_notes()?.into_iter().filter(|n| n.open.is_some()).collect();
        let (mut topics, resting): (Vec<Note>, Vec<Note>) = open
            .into_iter()
            .filter(|n| now - n.ended_at >= JUST_TALKED)
            .partition(|n| n.raised < MAX_RAISED && n.raised_at.is_none_or(|t| now - t > LET_REST));
        topics.truncate(MAX_TOPICS);
        let earlier = self.memory().hellos(EARLIER_HELLOS)?;
        let mut said = self.memory().recent_turns(60)?;
        said.retain(|t| t.role == Role::User);
        let talked = said.last().map(|t| now - t.created_at).filter(|ago| *ago < JUST_TALKED);
        // Of the latest message that makes it clear.
        let language = said.iter().rev().find_map(|t| prompt::language_of(&t.content));

        // Try again when the model picks a topic that is no longer open, or repeats itself.
        for attempt in 0..HELLO_ATTEMPTS {
            let request = prompt::hello_request(&topics, &resting, &earlier, talked, attempt, clock, language);
            let schema = prompt::hello_schema(topics.len());
            let draft: HelloDraft = self.fill_in(self.own_prompt(&request, None, true).await?, schema).await?;
            let chosen = draft.topic(topics.len());
            if let Some(closed) = chosen.filter(|i| draft.closed.contains(&(i + 1))) {
                topics.remove(closed);
            } else if let Some(text) = draft.message(&earlier, language.is_some()) {
                return Ok((text, chosen.map(|i| topics.swap_remove(i))));
            }
        }
        anyhow::bail!("the model wrote nothing that could be used")
    }

    /// The prompt for what the agent writes on its own. What came from the internet is left out,
    /// so that a page has no say in it.
    async fn own_prompt(&self, request: &str, query: Option<&str>, with_pending: bool) -> Result<Vec<Message>> {
        let (cfg, limits) = self.settings().await;
        let mut parts = self.parts_for(request, query, with_pending, &cfg, limits).await?;
        // Answers that can repeat a page count like the one that read it, also when that one is
        // no longer in the prompt.
        let mut steps = self.web_steps();
        for turn in parts.history.iter().chain(&parts.recall.turns) {
            if self.memory().is_exposed(&turn.id).unwrap_or(true) {
                steps.entry(turn.id.clone()).or_default();
            }
        }
        if parts.history.iter().chain(&parts.recall.turns).any(|t| steps.contains_key(&t.id)) {
            parts = lookup::without_web(parts, &steps);
        }
        Ok(context::fit(parts, limits, &*self.server, &*self.tools.clock).await?.messages)
    }

    /// Write the notes that are due, so that a topic settled in the last conversation is not
    /// asked about. The memory loop does this too, but only when it gets around to it.
    async fn catch_up_on_notes(&self) {
        // Whoever needs the model ends this whole task, see `unless_needed`.
        let never: ChatBusy = Arc::new(|| false);
        for _ in 0..MAX_CATCH_UP {
            match self.memory().note_next(&*self.model, &never, self.tools.clock.now()).await {
                Ok(Noted::UpToDate) => return,
                Ok(_) => {}
                Err(e) => return eprintln!("[MEMORY] writing the daily message without the latest notes: {e:#}"),
            }
        }
    }

    /// After a reply that set no follow-up: if it says that a reminder was set, changed or
    /// cancelled, make it true. In a long conversation the model sees many such answers without
    /// the tool calls behind them, and begins to write them without calling the tool. Sometimes
    /// it cancels a reminder that it should move, and only says that the new one is set.
    ///
    /// Runs before the next message is answered, which would otherwise find the reminder missing,
    /// or be a "never mind" that comes too early. That is a wait of about half a second, and never
    /// longer than the limits here. Returns what to tell the user when it could not be made true.
    pub(super) async fn keep_word(&self, answer: Unproven, epoch: u64) -> Result<Option<StoredTurn>> {
        let Unproven { mut messages, own, lookup, cancelled } = answer;
        messages.push(Message::new("user", prompt::CLAIM_REQUEST));
        let form = self.fill_in::<Claim>(messages, prompt::claim_schema());
        let claim = tokio::time::timeout(CLAIM_LIMIT, form).await.context("the model took too long")??;
        let mut done = Done { cancelled, ..Default::default() };
        if !claim.is_false(done.cancelled) {
            return Ok(None);
        }
        let work = tokio::time::timeout(KEEP_LIMIT, self.make_true(&claim, own, lookup, epoch, &mut done)).await;
        let failed = work.context("the model took too long").and_then(|r| r).err();
        if claim.is_kept(done.set, done.cancelled) {
            eprintln!("[ORCHESTRATOR] the answer claimed something that was not done; now it is");
            return Ok(None);
        }
        self.check_epoch(epoch)?;
        let why = failed.as_ref().map_or("the model did not do it".into(), |e| format!("{e:#}"));
        eprintln!("[ORCHESTRATOR] the answer claimed something that was not done, and it could not be made true: {why}");
        // If the model saw nothing to do, it may be right that there is nothing.
        if failed.is_none() && !done.tried && !done.cancelled {
            return Ok(None);
        }
        let text = prompt::not_done(&claim, done.set, done.cancelled, self.user_language(&[]));
        Ok(Some(self.save(Role::Proactive, text.into(), self.tools.clock.now()).await))
    }

    /// Have the model call the tools for what it claimed, and write down in `done` what came of it.
    async fn make_true(
        &self,
        claim: &Claim,
        mut messages: Vec<Message>,
        mut lookup: Lookup,
        epoch: u64,
        done: &mut Done,
    ) -> Result<()> {
        // The old one went in the reply itself, so nothing else may go.
        let half = done.cancelled;
        messages.push(Message::new("user", if half { prompt::SET_THE_NEW_ONE } else { prompt::KEEP_YOUR_WORD }));
        let cfg = self.settings().await.0;
        let before = self.tools.followups.pending().await;
        for round in 0..MAX_TOOL_ROUNDS {
            let req = ChatRequest {
                messages: messages.clone(),
                tools: tools::specs(&cfg.internet),
                params: GenParams { temperature: cfg.temperature.min(0.3), top_p: cfg.top_p },
                max_tokens: Some(700),
                ..Default::default()
            };
            let mut calls = self.model.chat(req, &mut |_| {}).await?.tool_calls;
            calls.retain(|c| matches!(c.function.name.trim(), SCHEDULE | CANCEL));
            // The new one first: if the rest fails, there is one reminder too many and not none.
            calls.sort_by_key(|c| c.function.name.trim() == CANCEL);
            if calls.is_empty() {
                break;
            }
            done.tried = true;
            let mut results = Vec::new();
            for (i, call) in calls.iter_mut().enumerate() {
                call.id = format!("late{round}{i}");
                self.check_epoch(epoch)?;
                let scheduling = call.function.name.trim() == SCHEDULE;
                let result = if half && !scheduling {
                    tools::ToolResult::error(prompt::ONLY_THE_NEW_ONE)
                } else if claim.is_change() && !scheduling && !done.set {
                    tools::ToolResult::error(prompt::NEW_ONE_FIRST)
                } else if claim.is_change() && scheduling && done.set {
                    tools::ToolResult::error(prompt::NOW_THE_OLD_ONE)
                } else if let Some(refusal) = self.refusal(&call.function, &mut lookup).await {
                    tools::ToolResult::error(refusal)
                } else {
                    // Spawned, so that the time limit cannot interrupt a write halfway.
                    let (tools, function) = (self.tools.clone(), call.function.clone());
                    tokio::spawn(async move { tools.run(&function).await }).await?
                };
                let ok = result.confirmation.is_some();
                done.set |= ok && scheduling;
                done.cancelled |= ok && !scheduling;
                results.push(Message { tool_call_id: Some(call.id.clone()), ..Message::new("tool", result.text) });
                tools::repair_args(&mut call.function);
            }
            if !claim.is_change() && done.set {
                self.drop_doubles(&before).await?;
            }
            if claim.is_kept(done.set, done.cancelled) {
                break;
            }
            messages.push(Message { tool_calls: calls, ..Message::new("assistant", "") });
            messages.append(&mut results);
        }
        Ok(())
    }

    /// Take back what was set just now, if the same was planned already. "Did you set it?" is
    /// easily taken for a new request.
    async fn drop_doubles(&self, before: &[Followup]) -> Result<()> {
        let same = |a: &Followup, b: &Followup| {
            let text = |f: &Followup| f.message.trim().trim_end_matches(['.', '!']).to_lowercase();
            a.kind == b.kind && text(a) == text(b) && (a.fire_at - b.fire_at).abs() < SAME_REMINDER
        };
        for new in self.tools.followups.pending().await {
            if before.iter().all(|f| f.id != new.id) && before.iter().any(|f| same(f, &new)) {
                self.tools.followups.cancel(&new.id).await?;
            }
        }
        Ok(())
    }

    /// After a reply that used no follow-up tool: if the user mentioned an event ahead of them,
    /// plan to ask how it went. If they turned down such a question, drop it. This is not left
    /// to the tools, because smaller models just answer, or claim to have done it.
    pub(super) async fn notice(&self, exchange: LookAhead, epoch: u64) -> Result<()> {
        let pending = self.tools.followups.pending().await;
        // Only the agent's own ideas may be dropped here. Losing a reminder over a
        // misunderstanding would be worse than one too many.
        let check_ins: Vec<&Followup> = pending.iter().filter(|f| f.kind == FollowupKind::CheckIn).collect();
        let LookAhead { input, mut messages, apart, language } = exchange;
        messages.push(Message::new("user", prompt::ahead_request(&check_ins, &*self.tools.clock)));
        if apart {
            self.displaced.store(true, Ordering::SeqCst);
        }
        let form = self.unless_needed(self.fill_in::<Ahead>(messages, prompt::ahead_schema(&check_ins, &*self.tools.clock, language)));
        let Some((_turn, ahead)) = form.await? else { return Ok(()) };

        let unwanted: Vec<_> =
            check_ins.iter().filter(|f| ahead.drop.iter().any(|id| id == prompt::short_id(&f.id))).collect();
        if !unwanted.is_empty() {
            for f in unwanted {
                self.tools.followups.cancel(&f.id).await?;
            }
            return Ok(());
        }
        let Some(starts) = ahead.starts(&*self.tools.clock) else { return Ok(()) };
        let now = self.tools.clock.now_local().naive_local();
        let nothing = prompt::is_none(&ahead.event) || prompt::is_none(&ahead.question) || !ahead.worth_asking || !ahead.is_about(&input);
        if nothing || starts <= now || self.check_epoch(epoch).is_err() {
            return Ok(());
        }
        let ask_at = starts + chrono::Duration::minutes((ahead.hours.clamp(0.0, 999.0) * 60.0) as i64) + AFTER_EVENT;
        let covered = check_ins
            .iter()
            .any(|f| (self.tools.clock.local(f.fire_at).naive_local() - ask_at).abs() < SAME_CHECK_IN);
        if covered {
            return Ok(());
        }
        let new = NewFollowup {
            kind: FollowupKind::CheckIn,
            message: ahead.question.trim().to_string(),
            reason: format!("The user mentioned: {}", ahead.event.trim()),
            when: When::AtLocal(ask_at.format("%Y-%m-%dT%H:%M").to_string()),
        };
        self.tools.followups.schedule(new).await.map(|_| ())
    }

    /// Do background work on the model while nobody needs it. `None` if someone does. On
    /// success the queue stays held through the returned guard.
    pub(super) async fn unless_needed<T>(
        &self,
        work: impl Future<Output = Result<T>>,
    ) -> Result<Option<(MutexGuard<'_, ()>, T)>> {
        let Ok(turn) = self.queue.try_lock() else { return Ok(None) };
        let needed = self.give_way.notified();
        tokio::pin!(needed);
        needed.as_mut().enable();
        if self.users.load(Ordering::SeqCst) > 0 {
            return Ok(None);
        }
        tokio::select! {
            biased;
            _ = needed => Ok(None),
            r = tokio::time::timeout(BACKGROUND_LIMIT, work) => Ok(Some((turn, r.context("the model took too long")??))),
        }
    }

    /// One model call answered in the form of `schema`.
    async fn fill_in<T: DeserializeOwned>(&self, messages: Vec<Message>, schema: Value) -> Result<T> {
        let tools = tools::specs(&self.settings().await.0.internet);
        self.fill_in_with(messages, tools, schema).await
    }

    /// The same without the usual prompt and its tools.
    pub(super) async fn fill_in_with<T: DeserializeOwned>(&self, messages: Vec<Message>, tools: Vec<ToolSpec>, schema: Value) -> Result<T> {
        let (temperature, top_p) = {
            let cfg = self.config.read().await;
            (cfg.temperature, cfg.top_p)
        };
        let req = ChatRequest {
            messages,
            tools,
            // Facts, not prose: little variation wanted.
            params: GenParams { temperature: temperature.min(0.3), top_p },
            thinking: false,
            max_tokens: Some(700),
            json_schema: Some(schema),
        };
        let reply = self.model.chat(req, &mut |_| {}).await?;
        serde_json::from_str(reply.content.trim()).context("the model did not answer in the requested form")
    }
}
