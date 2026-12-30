//! Making an answer true that claims something about a reminder which was not done.
//!
//! In a long conversation the model sees many of its own confirmations without the tool calls
//! behind them, and begins to write them without calling the tool.

use std::sync::atomic::Ordering;

use anyhow::{Context as _, Result};
use tokio::time::{timeout, Duration};

use super::adapter::{ChatRequest, FunctionCall, GenParams, Message};
use super::lookup::Lookup;
use super::prompt::{self, Claim, Missing};
use super::tools::{self, ToolResult, CHANGE, SCHEDULE};
use super::{Agent, Unproven, MAX_TOOL_ROUNDS};
use crate::memory::{Role, StoredTurn};
use crate::proactivity::Followup;

/// For looking whether an answer claimed something that was not done, and for doing it. Both
/// usually take half a second. The next message waits for them.
const CLAIM_LIMIT: Duration = Duration::from_secs(6);
const KEEP_LIMIT: Duration = Duration::from_secs(12);
/// A reminder that is due waits this long for them, and then goes out as it was written.
const CHECK_LIMIT: Duration = Duration::from_secs(2);
/// Two reminders with the same text closer together than this are one, set twice.
const SAME_REMINDER: chrono::Duration = chrono::Duration::minutes(10);

/// What came of making an answer true.
#[derive(Debug, PartialEq)]
enum Outcome {
    Done,
    /// The user's message, read by itself, does not ask for it.
    NotAsked,
    /// The model saw nothing to do.
    NothingToDo,
    Failed,
}

impl Agent {
    /// After a reply that set no follow-up: if it says that a reminder was set, moved or
    /// cancelled, make it true.
    ///
    /// Runs before the next message is answered, which would otherwise find the reminder missing,
    /// or be a "never mind" that comes too early. That is a wait of about half a second, and never
    /// longer than the limits here. Returns what to tell the user when it could not be made true.
    pub(super) async fn keep_word(&self, answer: Unproven, epoch: u64) -> Result<Option<StoredTurn>> {
        let Unproven { mut messages, own, mut lookup, cancelled } = answer;
        let pending = self.tools.followups.pending().await;
        messages.push(Message::new("user", prompt::claim_request(&pending, &*self.tools.clock)));
        let form = self.fill_in::<Claim>(messages, prompt::claim_schema(&pending));
        let claim = timeout(CLAIM_LIMIT, form).await.context("the model took too long")??;
        let Some(missing) = claim.missing(&pending, cancelled) else { return Ok(None) };

        let work = timeout(KEEP_LIMIT, self.make_true(&missing, own, &mut lookup, &pending, epoch)).await;
        let outcome = work.context("the model took too long").and_then(|r| r).unwrap_or_else(|e| {
            eprintln!("[ORCHESTRATOR] could not do what the answer claimed: {e:#}");
            Outcome::Failed
        });
        eprintln!("[ORCHESTRATOR] the answer claimed something that was not done: {outcome:?}");
        // If the model saw nothing to do, it may be right, unless half of it was done.
        if matches!(outcome, Outcome::Done | Outcome::NotAsked) || (outcome == Outcome::NothingToDo && !cancelled) {
            return Ok(None);
        }
        self.check_epoch(epoch)?;
        let text = prompt::not_done(&missing, cancelled, self.latest_language());
        Ok(Some(self.save(Role::Proactive, text.into(), self.tools.clock.now()).await))
    }

    async fn make_true(
        &self,
        missing: &Missing,
        mut messages: Vec<Message>,
        lookup: &mut Lookup,
        before: &[Followup],
        epoch: u64,
    ) -> Result<Outcome> {
        let (tool, target) = match missing {
            Missing::Set => (SCHEDULE, None),
            Missing::Change(f) => (CHANGE, Some(f)),
            Missing::Cancel(list) => {
                if !self.wishes(lookup).await.cancel {
                    return Ok(Outcome::NotAsked);
                }
                self.check_epoch(epoch)?;
                for f in list {
                    self.tools.followups.cancel(&f.id).await?;
                }
                return Ok(Outcome::Done);
            }
        };
        messages.push(Message::new("user", prompt::keep_your_word(missing, &*self.tools.clock)));
        let cfg = self.settings().await.0;
        let mut day = prompt::named_day(lookup.input(), &*self.tools.clock);
        // A call for another day than the user named, sent back to the model.
        let mut held: Option<(usize, FunctionCall)> = None;
        let (mut tried, mut done) = (false, false);
        for round in 0..MAX_TOOL_ROUNDS {
            let req = ChatRequest {
                messages: messages.clone(),
                tools: tools::specs(&cfg.internet),
                params: GenParams { temperature: cfg.temperature.min(0.3), top_p: cfg.top_p },
                max_tokens: Some(700),
                ..Default::default()
            };
            let mut calls = self.model.chat(req, &mut |_| {}).await?.tool_calls;
            if calls.is_empty() {
                break;
            }
            tried = true;
            // Only now, because this question takes the place of the conversation in the model
            // server, which then has to read all of that again.
            let wishes = self.wishes(lookup).await;
            if !(if target.is_some() { wishes.cancel } else { wishes.remind }) {
                return Ok(Outcome::NotAsked);
            }
            let mut results = Vec::new();
            for (i, call) in calls.iter_mut().enumerate() {
                call.id = format!("late{round}{i}");
                self.check_epoch(epoch)?;
                tools::repair_args(&mut call.function);
                if let Some(f) = target {
                    tools::aim_at(&mut call.function, f);
                }
                let result = if call.function.name.trim() != tool || (done && target.is_some()) {
                    ToolResult::error(prompt::only_this_tool(tool))
                } else if let Some(wrong) = self.tools.other_day(&call.function, lookup.input(), &mut day) {
                    held = Some((round, call.function.clone()));
                    ToolResult::error(wrong)
                } else {
                    // Spawned, so that the time limit cannot interrupt a write halfway.
                    let (tools, function) = (self.tools.clone(), call.function.clone());
                    tokio::spawn(async move { tools.run(&function).await }).await?
                };
                if result.confirmation.is_some() {
                    done = true;
                    held.take_if(|(then, old)| *then < round || tools::corrects(&call.function, old));
                }
                results.push(Message { tool_call_id: Some(call.id.clone()), ..Message::new("tool", result.text) });
            }
            if done {
                break;
            }
            messages.push(Message { tool_calls: calls, ..Message::new("assistant", "") });
            messages.append(&mut results);
        }
        if let Some((_, function)) = held {
            self.check_epoch(epoch)?;
            let tools = self.tools.clone();
            done |= tokio::spawn(async move { tools.run(&function).await }).await?.confirmation.is_some();
        }
        if done {
            if target.is_none() {
                self.drop_doubles(before).await?;
            }
            return Ok(Outcome::Done);
        }
        Ok(if tried { Outcome::Failed } else { Outcome::NothingToDo })
    }

    /// Take back what was set just now, if the same was planned already. "Did you set it?" is
    /// easily taken for a new request.
    async fn drop_doubles(&self, before: &[Followup]) -> Result<()> {
        let same = |a: &Followup, b: &Followup| a.same_matter(b) && (a.fire_at - b.fire_at).abs() < SAME_REMINDER;
        for new in self.tools.followups.pending().await {
            if before.iter().all(|f| f.id != new.id) && before.iter().any(|f| same(f, &new)) {
                self.tools.followups.cancel(&new.id).await?;
            }
        }
        Ok(())
    }

    /// Of the latest message that makes it clear.
    fn latest_language(&self) -> Option<&'static str> {
        let recent = self.memory().recent_turns(8).unwrap_or_default();
        recent.iter().rev().filter(|t| t.role == Role::User).find_map(|t| prompt::language_of(&t.content))
    }

    /// Returns when the queue was held for `CHECK_LIMIT` only to look over the last answer.
    pub(super) async fn checked_for_too_long(&self) {
        const STEP: Duration = Duration::from_millis(100);
        let mut waited = Duration::ZERO;
        while waited < CHECK_LIMIT {
            tokio::time::sleep(STEP).await;
            waited = if self.checking.load(Ordering::SeqCst) > 0 { waited + STEP } else { Duration::ZERO };
        }
    }
}
