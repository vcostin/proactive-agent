//! Distillation: turning what the user said into short lasting facts, while the user is away.
//!
//! Turns are handled once, oldest first. The position only moves in the same transaction
//! that stores the resulting facts, so a failed or interrupted pass is simply repeated.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use chrono::{DateTime, Local, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::store::{
    cosine, facts, from_blob, insert_fact, revision, row_to_turn, update_fact, write_vector, Position,
};
use super::{text, EmbedKind, Fact, MemoryStore, Role};
use crate::orchestrator::adapter::{ChatRequest, GenParams, Message, ModelAdapter};

/// Tells whether a chat reply is being generated, which always goes first.
pub type ChatBusy = Arc<dyn Fn() -> bool + Send + Sync>;

/// User text per model call, in bytes. With the instructions and the answer this stays
/// below 4096 tokens in English, Romanian and Russian.
const BATCH_BYTES: usize = 5000;
const MAX_FACTS_PER_BATCH: usize = 12;
const MAX_FACT_CHARS: usize = 200;
/// Known facts shown to the model next to a new one.
const MAX_RELATED: usize = 5;
const CATEGORIES: [&str; 6] = ["identity", "relationship", "preference", "work", "plan", "other"];

const EXTRACT: &str = "You maintain the long-term memory of a personal assistant. You are given numbered \
messages the user sent. List the lasting facts about the user's life that would still be useful weeks later: \
who they are, people and pets in their life, home, work, health, preferences, habits, possessions, goals, and \
plans or appointments with a date.

Rules:
- Only what the user states about themselves or people close to them. A question or a request is not a fact.
- Skip greetings, thanks, small talk, passing moods, tasks for the assistant and general knowledge.
- One fact per item: a short English sentence starting with \"The user\", understandable on its own. Keep \
names as the user wrote them.
- Replace words like \"tomorrow\" with the real date, counted from the date of that message.
- Never guess. If the messages contain no lasting facts, return an empty list. That is common.
- \"message\" is the number of the message the fact comes from.";

const RECONCILE: &str = "You maintain the long-term memory of a personal assistant. Compare a new fact about \
the user with the facts already known and choose one action:
- \"ignore\": a known fact already says this, or says it in more detail.
- \"update\": the new fact changes, corrects, ends or extends one known fact, so both should not be kept side \
by side. \"fact\" is the number of that known fact. \"text\" is the single sentence that replaces it: what is \
true now, keeping details that are still valid.
- \"add\": it is about something else, even if the topic is similar. Two different people, pets, things or \
appointments are separate facts.
For \"ignore\" and \"add\", set \"fact\" to 0 and \"text\" to an empty string.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Distilled {
    /// Every turn has been handled already.
    UpToDate,
    /// One batch was handled. There may be more.
    Batch { added: usize, updated: usize },
    /// Chat needed the model, or memory was edited meanwhile. Nothing was saved.
    Interrupted,
}

/// A piece of what the user said.
struct Said {
    seq: i64,
    text: String,
    at: DateTime<Utc>,
    /// The assistant's question this replies to, without which "yes, two" means nothing.
    question: Option<String>,
}

struct Batch {
    from: Position,
    to: Position,
    revision: i64,
    said: Vec<Said>,
    /// Facts the user deleted before these turns were handled, with the last turn affected.
    forgotten: Vec<(String, i64)>,
}

/// A fact as it will be after this batch.
struct Known {
    fact: Fact,
    vector: Vec<f32>,
    stored: bool,
    changed: bool,
}

#[derive(Deserialize)]
struct Extracted {
    facts: Vec<ExtractedFact>,
}

#[derive(Deserialize)]
struct ExtractedFact {
    text: String,
    category: String,
    message: usize,
}

#[derive(Deserialize)]
struct Decision {
    action: Action,
    fact: usize,
    text: String,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Action {
    Add,
    Update,
    Ignore,
}

impl MemoryStore {
    /// Distill the next batch of turns. On an error nothing is saved and the same turns are
    /// tried again next time.
    pub async fn distill_next(&self, model: &dyn ModelAdapter, busy: &ChatBusy) -> Result<Distilled> {
        let Some(batch) = self.next_batch()? else { return Ok(Distilled::UpToDate) };
        let mut known = Vec::new();
        if !batch.said.is_empty() {
            let Some(found) = extract(model, busy, &batch).await? else { return Ok(Distilled::Interrupted) };
            if !found.is_empty() {
                known = self.known_facts().await?;
            }
            for (fact, seq) in found {
                if !self.reconcile(model, busy, &batch, &mut known, fact, seq).await? {
                    return Ok(Distilled::Interrupted);
                }
            }
        }
        self.commit(&batch, &known)
    }

    fn next_batch(&self) -> Result<Option<Batch>> {
        self.with_db(|db| {
            let from = Position::load(db)?;
            let mut to = from;
            let mut said = Vec::new();
            let mut room = BATCH_BYTES;
            let mut question = None;

            let mut stmt = db.prepare_cached(
                "SELECT id, role, content, created_at, seq FROM turns
                 WHERE seq >= (SELECT COALESCE(MAX(seq), 0) FROM turns WHERE seq < ?1) ORDER BY seq",
            )?;
            let mut rows = stmt.query([from.seq])?;
            while let Some(row) = rows.next()? {
                let (turn, seq) = (row_to_turn(row)?, row.get::<_, i64>(4)?);
                let next_turn = Position { seq: seq + 1, offset: 0 };
                if turn.role != Role::User {
                    question = closing_question(&turn.content);
                    to = if seq < from.seq { to } else { next_turn };
                    continue;
                }
                let question = question.take();
                if seq < from.seq {
                    continue;
                }
                let start = if seq == from.seq { from.offset } else { 0 };
                let rest = turn.content.get(start..).unwrap_or_default();
                // The number, date and question around each message count too.
                let cost = rest.len() + 60 + question.as_ref().map_or(0, String::len);
                let (taken, end) = if cost <= room {
                    (rest, next_turn)
                } else if said.is_empty() {
                    // Longer than a whole batch: take the first part, continue there next time.
                    let cut = text::cut_point(rest, BATCH_BYTES - 500);
                    (&rest[..cut], Position { seq, offset: start + cut })
                } else {
                    break;
                };
                room = room.saturating_sub(cost);
                to = end;
                if !taken.trim().is_empty() {
                    said.push(Said { seq, text: taken.trim().into(), at: turn.created_at, question });
                }
                if end.offset > 0 {
                    break;
                }
            }
            if to == from {
                return Ok(None);
            }
            let forgotten = db
                .prepare("SELECT text, through_seq FROM forgotten")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(Some(Batch { from, to, revision: revision(db)?, said, forgotten }))
        })
    }

    async fn known_facts(&self) -> Result<Vec<Known>> {
        let stored = self.with_db(|db| {
            let mut stmt = db.prepare("SELECT embedding FROM passages WHERE fact_seq = ?1 AND embedder = ?2 LIMIT 1")?;
            let mut out = Vec::new();
            for (seq, fact) in facts(db)? {
                let mut rows = stmt.query(rusqlite::params![seq, self.embedding.profile().id])?;
                let vector = rows.next()?.map(|r| r.get::<_, Vec<u8>>(0)).transpose()?;
                out.push((fact, vector));
            }
            Ok(out)
        })?;
        let mut known = Vec::new();
        for (fact, vector) in stored {
            let vector = match vector {
                Some(v) => from_blob(&v),
                None => self.fact_vector(&fact.text).await?,
            };
            known.push(Known { fact, vector, stored: true, changed: false });
        }
        Ok(known)
    }

    async fn fact_vector(&self, text: &str) -> Result<Vec<f32>> {
        let first = text::passages(text).first().copied().unwrap_or_default();
        Ok(self.embedding.embed(first, EmbedKind::Document).await?)
    }

    /// Work a new fact into `known`. Returns false when chat needed the model.
    async fn reconcile(
        &self,
        model: &dyn ModelAdapter,
        busy: &ChatBusy,
        batch: &Batch,
        known: &mut Vec<Known>,
        new: Fact,
        seq: i64,
    ) -> Result<bool> {
        let related_from = self.embedding.profile().related;
        let vector = self.fact_vector(&new.text).await?;
        for (forgotten, through) in &batch.forgotten {
            // Stricter than "related": other facts on the same topic may still be learned.
            let same = (1.0 + related_from) / 2.0;
            if seq <= *through && cosine(&self.fact_vector(forgotten).await?, &vector) >= same {
                return Ok(true);
            }
        }
        let mut related: Vec<(f32, usize)> = known
            .iter()
            .enumerate()
            .map(|(i, k)| (cosine(&k.vector, &vector), i))
            .filter(|(score, _)| *score >= related_from)
            .collect();
        related.sort_by(|a, b| b.0.total_cmp(&a.0));
        related.truncate(MAX_RELATED);
        if related.iter().any(|(_, i)| text::same_words(&known[*i].fact.text, &new.text)) {
            return Ok(true);
        }
        let mut decision = Decision { action: Action::Add, fact: 0, text: String::new() };
        if !related.is_empty() {
            let mut prompt = String::from("Known facts:\n");
            for (n, (_, i)) in related.iter().enumerate() {
                let fact = &known[*i].fact;
                prompt += &format!("{}. {} (noted {})\n", n + 1, fact.text, day(fact.created_at));
            }
            prompt += &format!("\nNew fact:\n{} (noted {})", new.text, day(new.created_at));
            let Some(reply) =
                ask(model, busy, RECONCILE, prompt, reconcile_schema(related.len()), 300).await?
            else {
                return Ok(false);
            };
            decision = reply;
        }
        match decision.action {
            Action::Ignore => {}
            Action::Add => known.push(Known { fact: new, vector, stored: false, changed: false }),
            Action::Update => {
                // Without a usable number the closest fact is the one meant.
                let (_, i) = related[decision.fact.clamp(1, related.len()) - 1];
                let old = &mut known[i];
                // Imported or late turns can be older than what is already known.
                if old.fact.created_at > new.created_at {
                    return Ok(true);
                }
                let text = decision.text.trim();
                if text.is_empty() || text == new.text {
                    old.fact.text = new.text;
                    old.vector = vector;
                } else {
                    old.vector = self.fact_vector(text).await?;
                    old.fact.text = text.to_string();
                }
                old.fact.category = new.category;
                old.fact.created_at = new.created_at;
                old.changed = true;
            }
        }
        Ok(true)
    }

    fn commit(&self, batch: &Batch, known: &[Known]) -> Result<Distilled> {
        self.with_tx(|db| {
            // Something was deleted since the batch was read (`forget_fact`, `clear_all`):
            // these results may contain it.
            if revision(db)? != batch.revision || Position::load(db)? != batch.from {
                return Ok(Distilled::Interrupted);
            }
            let (mut added, mut updated) = (0, 0);
            for k in known {
                let passages = if !k.stored {
                    // `remember` may have stored it while the model was thinking.
                    if facts(db)?.iter().any(|(_, f)| text::same_words(&f.text, &k.fact.text)) {
                        continue;
                    }
                    added += 1;
                    insert_fact(db, &k.fact)?
                } else if k.changed {
                    updated += 1;
                    update_fact(db, &k.fact)?
                } else {
                    continue;
                };
                if let Some((id, _)) = passages.first() {
                    write_vector(db, *id, &k.vector, &self.embedding.profile().id)?;
                }
            }
            batch.to.save(db)?;
            Ok(Distilled::Batch { added, updated })
        })
    }

    /// The user has said nothing for a while.
    fn is_quiet(&self, pause: Duration) -> bool {
        let Ok(turns) = self.recent_turns(1) else { return false };
        turns.last().is_none_or(|t| {
            // A negative age means the clock was set back: do not wait for it to catch up.
            Utc::now().signed_duration_since(t.created_at).to_std().map_or(true, |age| age >= pause)
        })
    }
}

/// The facts found in a batch, each with the turn it came from. `None` when interrupted.
async fn extract(model: &dyn ModelAdapter, busy: &ChatBusy, batch: &Batch) -> Result<Option<Vec<(Fact, i64)>>> {
    let mut prompt = String::new();
    if !batch.forgotten.is_empty() {
        prompt += "The user asked you to forget the following. Do not report it again in any form:\n";
        for (text, _) in &batch.forgotten {
            prompt += &format!("- {text}\n");
        }
        prompt.push('\n');
    }
    prompt += "Messages from the user:";
    for (n, said) in batch.said.iter().enumerate() {
        prompt += &format!("\n\n[{}] {}", n + 1, day(said.at));
        if let Some(q) = &said.question {
            prompt += &format!(" (in reply to the question \"{q}\")");
        }
        prompt += &format!("\n{}", said.text);
    }
    let Some(found) =
        ask::<Extracted>(model, busy, EXTRACT, prompt, extract_schema(batch.said.len()), 2000).await?
    else {
        return Ok(None);
    };
    Ok(Some(
        found
            .facts
            .into_iter()
            .filter(|f| !f.text.trim().is_empty())
            .filter_map(|f| {
                // A fact that names no message has no basis in what the user said.
                let said = batch.said.get(f.message.checked_sub(1)?)?;
                let fact = Fact {
                    id: Uuid::new_v4().to_string(),
                    text: f.text.trim().to_string(),
                    category: f.category,
                    created_at: said.at,
                };
                Some((fact, said.seq))
            })
            .collect(),
    ))
}

fn extract_schema(messages: usize) -> Value {
    json!({
        "type": "object",
        "properties": { "facts": {
            "type": "array",
            "maxItems": MAX_FACTS_PER_BATCH,
            "items": {
                "type": "object",
                "properties": {
                    "message": { "type": "integer", "enum": (1..=messages).collect::<Vec<_>>() },
                    "category": { "type": "string", "enum": CATEGORIES },
                    "text": { "type": "string", "maxLength": MAX_FACT_CHARS }
                },
                "required": ["message", "category", "text"],
                "additionalProperties": false
            }
        } },
        "required": ["facts"],
        "additionalProperties": false
    })
}

fn reconcile_schema(known: usize) -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": { "type": "string", "enum": ["add", "update", "ignore"] },
            "fact": { "type": "integer", "enum": (0..=known).collect::<Vec<_>>() },
            "text": { "type": "string", "maxLength": MAX_FACT_CHARS }
        },
        "required": ["action", "fact", "text"],
        "additionalProperties": false
    })
}

/// One schema-constrained model call. `None` when a chat reply needed the model: dropping
/// the call stops generation on the server.
async fn ask<T: serde::de::DeserializeOwned>(
    model: &dyn ModelAdapter,
    busy: &ChatBusy,
    system: &str,
    user: String,
    schema: Value,
    max_tokens: u32,
) -> Result<Option<T>> {
    let request = ChatRequest {
        messages: vec![Message::new("system", system), Message::new("user", user)],
        params: GenParams { temperature: 0.1, top_p: 0.9 },
        max_tokens: Some(max_tokens),
        json_schema: Some(schema),
        ..Default::default()
    };
    let chat_starts = async {
        while !busy() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let mut ignore = |_| {};
    let reply = tokio::select! {
        biased;
        () = chat_starts => return Ok(None),
        reply = model.chat(request, &mut ignore) => reply?,
    };
    serde_json::from_str(&reply.content).map(Some).context("the model returned invalid JSON")
}

/// The question at the end of an assistant message, if it ends with one.
fn closing_question(message: &str) -> Option<String> {
    let body = message.trim().strip_suffix('?')?;
    let start = body
        .char_indices()
        .rev()
        .find(|(i, c)| *c == '\n' || (c.is_whitespace() && body[..*i].ends_with(['.', '!', '?', ':'])))
        .map_or(0, |(i, _)| i);
    let question = body[start..].trim();
    (!question.is_empty() && question.len() <= 300).then(|| format!("{question}?"))
}

fn day(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%A %-d %B %Y").to_string()
}

/// Pacing of the background loop.
#[derive(Debug, Clone, Copy)]
pub struct MemoryPacing {
    /// How often to look for work.
    pub tick: Duration,
    /// Silence after the last turn that counts as a pause.
    pub pause: Duration,
    /// Wait after a failure, and between searches for missing vectors.
    pub retry: Duration,
}

impl Default for MemoryPacing {
    fn default() -> Self {
        Self { tick: Duration::from_secs(5), pause: Duration::from_secs(90), retry: Duration::from_secs(60) }
    }
}

/// Keep memory in order while the app runs: compute missing vectors, and distill turns once
/// the user has paused. Never returns; everything is retried and nothing is fatal.
pub async fn run_memory_loop(store: MemoryStore, model: Arc<dyn ModelAdapter>, busy: ChatBusy, pacing: MemoryPacing) {
    let mut embed_at = Instant::now();
    let mut distill_at = Instant::now();
    let mut last_error = String::new();
    loop {
        tokio::time::sleep(pacing.tick).await;
        if !busy() && Instant::now() >= embed_at {
            // An error only means the server is not up yet, which the app reports elsewhere.
            let _ = store.embed_pending(|| !busy()).await;
            embed_at = Instant::now() + pacing.retry;
        }
        while !busy() && Instant::now() >= distill_at && store.is_quiet(pacing.pause) {
            match store.distill_next(model.as_ref(), &busy).await {
                Ok(Distilled::Batch { .. }) => last_error.clear(),
                Ok(_) => break,
                Err(e) => {
                    distill_at = Instant::now() + pacing.retry;
                    let e = format!("{e:#}");
                    if e != last_error {
                        eprintln!("[MEMORY] distillation will be retried: {e}");
                        last_error = e;
                    }
                }
            }
        }
    }
}
