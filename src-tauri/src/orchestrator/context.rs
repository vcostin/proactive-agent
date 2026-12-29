//! Decides what goes into one model call: which memories and how much of the
//! conversation fit the model's real context window.

use anyhow::{bail, Result};
use chrono::{DateTime, Duration, Utc};
use futures::future::join_all;
use serde::{Deserialize, Serialize};

use super::adapter::{Message, ToolSpec};
use super::clock::{Clock, LocalTime};
use super::prompt;
use super::server::ModelServer;
use crate::memory::{Fact, Note, Recall, Role, StoredTurn};
use crate::proactivity::Followup;

/// A labelled part of the prompt with its size, for the debug view.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextBlock {
    pub label: String,
    pub content: String,
    pub token_count: usize,
}

/// A conversation turn as the debug view shows it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Turn {
    pub role: String,
    pub content: String,
}

/// What the model was given for its latest reply. Only for inspection.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssembledContext {
    pub persona: ContextBlock,
    pub semantic: ContextBlock,
    pub episodic: ContextBlock,
    pub recent_turns: Vec<Turn>,
    pub user_input: String,
    pub assembled_at: DateTime<Utc>,
}

/// Everything that could go into the prompt, before checking that it fits.
#[derive(Clone)]
pub struct Parts {
    pub system: String,
    pub tools: Vec<ToolSpec>,
    pub history: Vec<StoredTurn>,
    pub recall: Recall,
    /// Facts that did not match the message. They go in as far as there is room.
    pub other_facts: Vec<Fact>,
    pub followups: Vec<Followup>,
    /// Addresses of pages read for earlier replies.
    pub pages: Vec<String>,
    /// The user's message, or the app's request when the agent speaks first.
    pub input: String,
}

#[derive(Clone, Copy)]
pub struct Limits {
    /// The model's context size.
    pub window: usize,
    /// Kept free for the reply.
    pub reserve: usize,
    /// Turns worth keeping even if memories must go. Older ones go before memories.
    pub keep_turns: usize,
}

pub struct Prompt {
    pub messages: Vec<Message>,
    /// Tokens left for the reply and tool rounds.
    pub room: usize,
    /// Id of the oldest turn included.
    pub oldest_turn: Option<String>,
    pub inspect: AssembledContext,
}

/// Chat template markup and timestamps around one message.
pub(super) const PER_MESSAGE: usize = 20;
/// Pending follow-ups listed in the prompt; `list_followups` shows the rest.
const MAX_FOLLOWUPS: usize = 8;

pub async fn fit(parts: Parts, limits: Limits, server: &dyn ModelServer, clock: &dyn Clock) -> Result<Prompt> {
    let Parts { system, tools, mut history, recall, other_facts, mut followups, pages, input } = parts;
    followups.sort_by_key(|f| f.fire_at);
    let mut now = prompt::now_block(clock);
    if let Some(hint) = prompt::day_hint(&input, clock) {
        now = format!("{now}\n{hint}");
    }
    let mut facts: Vec<String> = recall.facts.iter().chain(&other_facts).map(|f| prompt::fact_line(f, clock)).collect();
    let mut recalled: Vec<String> = recall.turns.iter().map(|t| prompt::recalled_line(t, clock)).collect();
    let mut notes: Vec<String> = recall.notes.iter().map(|n| prompt::note_line(n, clock)).collect();
    let pending: Vec<String> =
        followups.iter().take(MAX_FOLLOWUPS).map(|f| prompt::followup_line(f, clock)).collect();

    let turn_texts: Vec<String> = history.iter().map(|t| t.content.clone()).collect();
    let (fixed, input_size, mut fact_sizes, mut recalled_sizes, mut note_sizes, mut turn_sizes) = tokio::join!(
        count(server, vec![system.clone(), tools_text(&tools), now.clone(), pending.join("\n"), pages.join("\n")]),
        count(server, vec![input.clone()]),
        count(server, facts.clone()),
        count(server, recalled.clone()),
        count(server, notes.clone()),
        count(server, turn_texts),
    );
    for n in &mut turn_sizes {
        *n += PER_MESSAGE;
    }
    let (system_size, input_size) = (fixed[0], input_size[0]);
    // Slack for section titles and for tokenization differences where the pieces join.
    let fixed_size = fixed.iter().sum::<usize>() + 3 * PER_MESSAGE + limits.window / 50;
    let budget = limits.window.saturating_sub(limits.reserve + fixed_size);
    if input_size > budget {
        bail!(
            "This message is too long for the model's context: it needs about {input_size} tokens \
             and {budget} are available. Shorten it, or raise the context size in Settings."
        );
    }
    let budget = budget - input_size;

    let sum = |v: &[usize]| v.iter().sum::<usize>();
    if sum(&fact_sizes) + sum(&recalled_sizes) + sum(&note_sizes) + sum(&turn_sizes) > budget {
        // Older turns go first, and a good part of them at once: giving up a little on every
        // message would change the start of the prompt each time and defeat the prompt cache.
        let room = budget.saturating_sub(sum(&fact_sizes) + sum(&recalled_sizes) + sum(&note_sizes));
        let extra = excess(&turn_sizes, room / 2).min(history.len().saturating_sub(limits.keep_turns));
        history.drain(..extra);
        turn_sizes.drain(..extra);
        // Then memories: facts that did not match the message, then past messages, then notes,
        // which say more in less room, then the facts that did match.
        while sum(&fact_sizes) + sum(&recalled_sizes) + sum(&note_sizes) + sum(&turn_sizes) > budget {
            if fact_sizes.len() > recall.facts.len() {
                fact_sizes.pop();
                facts.pop();
            } else if recalled_sizes.pop().is_some() {
                recalled.pop();
            } else if note_sizes.pop().is_some() {
                notes.pop();
            } else if fact_sizes.pop().is_some() {
                facts.pop();
            } else {
                break;
            }
        }
        // And only then the latest turns, with a margin for the same reason as above.
        if sum(&turn_sizes) > budget {
            let drop = excess(&turn_sizes, budget * 3 / 4);
            history.drain(..drop);
            turn_sizes.drain(..drop);
        }
    }

    // Only now is it known which turns stay. A note that lost no turn says nothing new.
    for i in (0..notes.len()).rev().filter(|i| still_there(&recall.notes[*i], &history)) {
        notes.remove(i);
        note_sizes.remove(i);
    }

    let used = sum(&note_sizes) + sum(&fact_sizes) + sum(&recalled_sizes) + sum(&turn_sizes);
    let block = prompt::context_block(&now, &facts, &notes, &recalled, &pending, &pages);
    let last = format!("{block}\n\n{input}");
    let mut messages = vec![Message::new("system", system.clone())];
    messages.extend(history_messages(&history, clock));
    push(&mut messages, "user", last.clone());

    let inspect_block = |label: &str, content: String, token_count| ContextBlock { label: label.into(), content, token_count };
    Ok(Prompt {
        messages,
        room: limits.reserve + budget - used,
        oldest_turn: history.first().map(|t| t.id.clone()),
        inspect: AssembledContext {
            persona: inspect_block("persona", system, system_size),
            semantic: inspect_block("semantic", facts.join("\n"), sum(&fact_sizes)),
            episodic: inspect_block("episodic", [notes, recalled].concat().join("\n"), sum(&note_sizes) + sum(&recalled_sizes)),
            recent_turns: history
                .iter()
                .map(|t| Turn { role: t.role.as_str().into(), content: t.content.clone() })
                .collect(),
            user_input: last,
            assembled_at: clock.now(),
        },
    })
}

/// Whether every turn of the discussion is in the prompt, which holds the latest turns.
fn still_there(note: &Note, history: &[StoredTurn]) -> bool {
    history.first().is_some_and(|t| t.created_at <= note.started_at)
}

/// How many of the oldest `sizes` have to go for the rest to take at most `room`.
fn excess(sizes: &[usize], room: usize) -> usize {
    let mut left: usize = sizes.iter().sum();
    let too_much = |size: &&usize| {
        let go = left > room;
        left -= if go { **size } else { 0 };
        go
    };
    sizes.iter().take_while(too_much).count()
}

pub(super) fn tools_text(tools: &[ToolSpec]) -> String {
    tools.iter().map(|t| format!("{} {} {}", t.name, t.description, t.parameters)).collect()
}

/// A pause after which the model is told when the conversation went on, so that
/// "tomorrow" in an old message is not read as tomorrow from now.
const NOTABLE_PAUSE: Duration = Duration::minutes(30);

/// Past turns as chat messages. The result depends only on the turns themselves, never on
/// the current time, because a changing prefix would defeat the prompt cache.
fn history_messages(turns: &[StoredTurn], clock: &dyn Clock) -> Vec<Message> {
    let mut out: Vec<Message> = Vec::new();
    let mut last_at: Option<DateTime<Utc>> = None;
    for t in turns.iter().filter(|t| !t.content.trim().is_empty()) {
        let at = clock.local(t.created_at);
        if t.role == Role::User {
            let pause = last_at.is_none_or(|prev| t.created_at - prev > NOTABLE_PAUSE);
            let stamp = if pause { format!("[{}]\n", prompt::short_time(at)) } else { String::new() };
            push(&mut out, "user", format!("{stamp}{}", t.content));
        } else {
            if out.last().is_none_or(|m| m.role != "user") {
                push(&mut out, "user", prompt::unprompted_note(at));
            }
            push(&mut out, "assistant", t.content.clone());
        }
        last_at = Some(t.created_at);
    }
    out
}

/// Append a message, joining it with the previous one if both have the same role:
/// many chat templates reject two in a row.
fn push(out: &mut Vec<Message>, role: &str, content: String) {
    match out.last_mut() {
        Some(m) if m.role == role => {
            m.content.push_str("\n\n");
            m.content.push_str(&content);
        }
        _ => out.push(Message::new(role, content)),
    }
}

/// The model calls of one reply: the prompt, followed by tool calls and their results.
pub struct Exchange {
    parts: Parts,
    limits: Limits,
    prompt: Vec<Message>,
    rounds: Vec<Message>,
    /// Tokens the prompt leaves free, and how many of those `rounds` take up.
    room: usize,
    used: usize,
}

impl Exchange {
    pub async fn new(parts: Parts, limits: Limits, server: &dyn ModelServer, clock: &dyn Clock) -> Result<(Self, Prompt)> {
        let mut prompt = fit(parts.clone(), limits, server, clock).await?;
        let messages = std::mem::take(&mut prompt.messages);
        Ok((Self { parts, limits, prompt: messages, rounds: Vec::new(), room: prompt.room, used: 0 }, prompt))
    }

    pub fn messages(&self) -> Vec<Message> {
        self.prompt.iter().chain(&self.rounds).cloned().collect()
    }

    pub fn into_parts(self) -> Parts {
        self.parts
    }

    /// Tokens left for what the model writes next.
    pub fn room(&self) -> usize {
        self.room.saturating_sub(self.used)
    }

    pub fn window(&self) -> usize {
        self.limits.window
    }

    pub async fn push(&mut self, message: Message, server: &dyn ModelServer) {
        let calls: String = message.tool_calls.iter().map(|c| format!("{} {}", c.function.name, c.function.arguments)).collect();
        self.used += tokens(server, &format!("{}{calls}", message.content)).await + PER_MESSAGE;
        self.rounds.push(message);
    }

    /// Make room for a tool result of `wanted` tokens, giving up older messages and memories if
    /// need be. Returns how many tokens there are, which can be fewer.
    pub async fn make_room(&mut self, wanted: usize, server: &dyn ModelServer, clock: &dyn Clock) -> usize {
        if self.space(wanted, server, clock).await < wanted {
            self.drop_old_results(server).await;
        }
        self.space(wanted, server, clock).await
    }

    /// Take out long tool results. The model has seen them, and asked for something else since.
    async fn drop_old_results(&mut self, server: &dyn ModelServer) {
        for message in self.rounds.iter_mut().filter(|m| m.role == "tool") {
            let gone = prompt::RESULT_GONE;
            let (before, after) = (tokens(server, &message.content).await, tokens(server, gone).await);
            if before > 300 {
                message.content = gone.into();
                self.used = self.used.saturating_sub(before - after);
            }
        }
    }

    async fn space(&mut self, wanted: usize, server: &dyn ModelServer, clock: &dyn Clock) -> usize {
        let kept = self.used + self.limits.reserve + PER_MESSAGE;
        for wanted in [wanted, wanted / 2, wanted / 4] {
            if self.room >= kept + wanted {
                break;
            }
            let limits = Limits { reserve: kept + wanted, ..self.limits };
            if let Ok(smaller) = fit(self.parts.clone(), limits, server, clock).await {
                self.prompt = smaller.messages;
                self.room = smaller.room;
                break;
            }
        }
        self.room.saturating_sub(kept).min(wanted)
    }
}

pub async fn tokens(server: &dyn ModelServer, text: &str) -> usize {
    match text.is_empty() {
        true => 0,
        false => server.count_tokens(text).await.unwrap_or_else(|| estimate_tokens(text)),
    }
}

async fn count(server: &dyn ModelServer, texts: Vec<String>) -> Vec<usize> {
    join_all(texts.iter().map(|t| tokens(server, t))).await
}

/// Token estimate for when the server cannot be asked. Errs on the high side: counting
/// words is badly wrong for code, and for languages the tokenizer knows less well.
pub fn estimate_tokens(text: &str) -> usize {
    let mut quarters = 0; // in quarter tokens
    let mut word = 0; // length of the current run of ASCII letters
    for c in text.chars() {
        if c.is_ascii_alphabetic() {
            // A word costs a token to start and another for every four letters after that.
            quarters += if word == 0 { 4 } else { 1 };
            word += 1;
            continue;
        }
        word = 0;
        quarters += match c {
            ' ' => 0,
            c if c.is_ascii() => 4,
            // Cyrillic, Greek and similar alphabets: two to three letters per token.
            '\u{0370}'..='\u{06FF}' => 2,
            // Accented Latin letters usually split the word around them.
            '\u{0080}'..='\u{036F}' => 4,
            _ => 6,
        };
    }
    usize::div_ceil(quarters, 4)
}
