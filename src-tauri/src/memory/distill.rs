//! Distillation: turning what the user said into short lasting facts, while the user is away.
//!
//! Turns are handled once, oldest first. The position only moves in the same transaction
//! that stores the resulting facts, so a failed or interrupted pass is simply repeated.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use chrono::{DateTime, Local, NaiveDate, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::store::{
    cosine, facts, forgotten_since, from_blob, insert_fact, revision, row_to_turn, update_fact, write_vector, Position,
};
use super::{text, EmbedKind, Fact, MemoryStore, Noted, Role};
use crate::orchestrator::adapter::{ChatRequest, GenParams, Message, ModelAdapter};

/// Tells whether a chat reply is being generated, which always goes first.
pub type ChatBusy = Arc<dyn Fn() -> bool + Send + Sync>;

/// User text per model call, in bytes. With the instructions and the answer this stays
/// below 4096 tokens in English, Romanian and Russian.
const BATCH_BYTES: usize = 4000;
const MAX_FACTS_PER_BATCH: usize = 12;
const MAX_FACT_CHARS: usize = 200;
/// Known facts shown to the model next to a new one.
const MAX_RELATED: usize = 5;
/// Label for statements that are not about the user's life, such as a sentence to translate.
/// Asking for the label works better than only forbidding them.
const NOBODY: &str = "nobody";
const PEOPLE: &str = "people and pets";
const CATEGORIES: [&str; 8] =
    ["identity", "home", PEOPLE, "work", "health", "preference", "plan", "other"];

const EXTRACT: &str = "You maintain the long-term memory of a personal assistant. You are given numbered \
messages the user sent. List the lasting facts about the user's life that would still be useful weeks later: \
who they are, people and pets in their life, home, work, health, preferences, habits, possessions, goals, and \
plans or appointments with a date.

Rules:
- Only what the user states about themselves or people close to them. A question or a request is not a fact, \
and neither is text they want translated, corrected or written.
- Skip greetings, thanks, small talk, passing moods, tasks for the assistant and general knowledge.
- One fact per item, and a separate item for each person, pet or thing. Write a short English sentence that is \
understandable on its own, usually starting with \"The user\". Keep names, written in Latin letters. If the \
message does not say who a person is, use only the name.
- Say exactly what the message says. When it tells news about a person or pet, the news is the fact, not \
that the person or pet exists.
- Never write \"tomorrow\", \"yesterday\", \"last week\" or \"next month\". Look up the real date in the calendar \
or leave the time out.
- Never guess. If the messages contain no lasting facts, return an empty list. That is common.
- \"about\" says whose life it is: \"user\", \"someone close\", or \"nobody\" for sample text, fiction and \
questions.
- \"message\" is the number of the message the fact comes from.

Examples, for messages from Monday 4 May 2026:
\"I moved to Oslo last week\" gives \"The user lives in Oslo.\"
\"my brother Paul is having a baby in March\" gives \"The user's brother Paul is expecting a baby in March 2027.\"
\"I left the bank, I don't work there anymore, now I'm at a bakery\" gives only \"The user works at a bakery.\"
\"our rabbit Luna died yesterday\" gives \"The user's rabbit Luna died on 3 May 2026.\"
\"I have a horse, Bruno, and I hate mushrooms\" gives two facts: \"The user has a horse named Bruno.\" and \
\"The user hates mushrooms.\"
\"can you play some music? I'm bored\" gives nothing.
\"how do you say 'I am a doctor' in French?\" gives nothing.";

/// The model only judges; it never rewrites. Small models asked to merge two facts drop
/// or invent details, while two short facts side by side do no harm.
const RECONCILE: &str = "You maintain the long-term memory of a personal assistant. A new fact about the user \
has arrived. Compare it with the numbered facts already known. First write a short comparison, then decide:
- \"ignore\": one known fact already says everything the new fact says.
- \"update\": one known fact is no longer true because of the new fact, or the new fact repeats all of it with \
more detail. The new fact will replace it, and everything else that known fact says will be lost. \"fact\" is \
its number.
- \"add\": both can be true at the same time. The new fact is kept next to the known ones.
For \"ignore\" and \"add\", set \"fact\" to 0. The dates in brackets say when a fact was noted.

Examples:
Known \"The user works at a bank.\", new \"The user works at a bakery.\": update.
Known \"The user plays tennis.\", new \"The user took up chess and no longer plays tennis.\": update.
Known \"The user has a rabbit named Luna.\", new \"The user's rabbit Luna died on 3 May 2026.\": update.
Known \"The user has a horse named Bruno.\", new \"The user has a brown horse named Bruno.\": update.
Known \"The user has a brown horse named Bruno.\", new \"The user has a horse named Bruno.\": ignore.
Known \"The user's brother Paul lives in Rome.\", new \"The user's brother Paul is expecting a baby in March \
2027.\": add.
Known \"The user has a horse named Bruno.\", new \"The user has a rabbit named Luna.\": add.";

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
    /// Facts about people and pets, so that "Sofia" is recognised as the user's daughter.
    people: Vec<String>,
    /// Facts the user deleted before these turns were handled, with the last turn affected.
    forgotten: Vec<(String, i64)>,
}

/// A fact as it will be after this batch.
struct Known {
    fact: Fact,
    vector: Vec<f32>,
    /// The turn it comes from, if that is one of this batch.
    said: Option<i64>,
    state: State,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Stored,
    /// Saved by `remember_fact` during one of these turns, and not yet compared with the others.
    Unchecked,
    New,
    Changed,
    Removed,
}

#[derive(Deserialize)]
struct Extracted {
    facts: Vec<ExtractedFact>,
}

#[derive(Deserialize)]
struct ExtractedFact {
    about: String,
    fact: String,
    kind: String,
    message: usize,
}

#[derive(Deserialize)]
struct Decision {
    decision: Action,
    fact: usize,
}

#[derive(Deserialize)]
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
            known = self.known_facts(&batch, !found.is_empty()).await?;
            if !self.check_remembered(model, busy, &mut known).await? {
                return Ok(Distilled::Interrupted);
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
            // One day per batch, so that "tomorrow" means the same in every message.
            let mut date = None;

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
                let said_on = local_date(turn.created_at);
                if *date.get_or_insert(said_on) != said_on {
                    break;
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
            let forgotten = forgotten_since(db, from.seq)?;
            let people = facts(db)?
                .into_iter()
                .filter(|(_, f)| f.category == PEOPLE)
                .take(10)
                .map(|(_, f)| f.text)
                .collect();
            Ok(Some(Batch { from, to, revision: revision(db)?, said, people, forgotten }))
        })
    }

    /// The stored facts, oldest first. None if `needed` is false and none of them is unchecked.
    async fn known_facts(&self, batch: &Batch, needed: bool) -> Result<Vec<Known>> {
        let stored = self.with_db(|db| {
            // Nothing else is dated this way: distilled facts of earlier turns are older.
            let said_in = |fact: &Fact| {
                let turn = batch.said.iter().rfind(|s| s.at <= fact.created_at)?;
                (fact.created_at - turn.at < TimeDelta::minutes(10)).then_some(turn.seq)
            };
            let mut stmt = db.prepare("SELECT embedding FROM passages WHERE fact_seq = ?1 AND embedder = ?2 LIMIT 1")?;
            let mut out = Vec::new();
            let facts: Vec<_> = facts(db)?.into_iter().rev().map(|(seq, f)| (seq, said_in(&f), f)).collect();
            if !needed && facts.iter().all(|(_, said, _)| said.is_none()) {
                return Ok(out);
            }
            for (seq, said, fact) in facts {
                let mut rows = stmt.query(rusqlite::params![seq, self.embedding.profile().id])?;
                let vector = rows.next()?.map(|r| r.get::<_, Vec<u8>>(0)).transpose()?;
                out.push((fact, said, vector));
            }
            Ok(out)
        })?;
        let mut known = Vec::new();
        for (fact, said, vector) in stored {
            let vector = match vector {
                Some(v) => from_blob(&v),
                None => self.fact_vector(&fact.text).await?,
            };
            let state = if said.is_some() { State::Unchecked } else { State::Stored };
            known.push(Known { fact, vector, said, state });
        }
        Ok(known)
    }

    async fn fact_vector(&self, text: &str) -> Result<Vec<f32>> {
        let first = text::passages(text).first().copied().unwrap_or_default();
        Ok(self.embedding.embed(first, EmbedKind::Document).await?)
    }

    /// `remember_fact` stores a fact as it is, because the user is waiting. Compare it with the
    /// older ones now, or both the old and the new home stay. Returns false when chat needed
    /// the model.
    async fn check_remembered(&self, model: &dyn ModelAdapter, busy: &ChatBusy, known: &mut [Known]) -> Result<bool> {
        for n in 0..known.len() {
            if known[n].state != State::Unchecked {
                continue;
            }
            let related = self.related(known, &known[n].vector);
            let Some((decision, other)) = judge(model, busy, known, &related, &known[n].fact).await? else {
                return Ok(false);
            };
            known[n].state = State::Stored;
            match (decision, other) {
                (Action::Update, Some(i)) if known[i].said != known[n].said => known[i].state = State::Removed,
                (Action::Ignore, _) => known[n].state = State::Removed,
                _ => {}
            }
        }
        Ok(true)
    }

    /// The closest known facts, without unchecked and removed ones.
    fn related(&self, known: &[Known], vector: &[f32]) -> Vec<usize> {
        let mut related: Vec<(f32, usize)> = known
            .iter()
            .enumerate()
            .filter(|(_, k)| !matches!(k.state, State::Unchecked | State::Removed))
            .map(|(i, k)| (cosine(&k.vector, vector), i))
            .filter(|(score, _)| *score >= self.embedding.profile().related)
            .collect();
        related.sort_by(|a, b| b.0.total_cmp(&a.0));
        related.truncate(MAX_RELATED);
        related.into_iter().map(|(_, i)| i).collect()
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
        let related = self.related(known, &vector);
        if related.iter().any(|i| text::same_words(&known[*i].fact.text, &new.text)) {
            return Ok(true);
        }
        let Some((decision, other)) = judge(model, busy, known, &related, &new).await? else { return Ok(false) };
        match (decision, other) {
            (Action::Ignore, _) => {}
            // Two facts from one message hold at the same time.
            (Action::Update, Some(i)) if known[i].said != Some(seq) => {
                let old = &mut known[i];
                // Imported or late turns can be older than what is already known.
                if old.fact.created_at > new.created_at {
                    return Ok(true);
                }
                old.fact = Fact { id: std::mem::take(&mut old.fact.id), ..new };
                old.vector = vector;
                old.said = Some(seq);
                if old.state != State::New {
                    old.state = State::Changed;
                }
            }
            _ => known.push(Known { fact: new, vector, said: Some(seq), state: State::New }),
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
                let passages = match k.state {
                    State::Stored | State::Unchecked => continue,
                    State::Removed => {
                        updated += db.execute("DELETE FROM facts WHERE id = ?1", [&k.fact.id])?;
                        continue;
                    }
                    State::New => {
                        // `remember` may have stored it while the model was thinking.
                        if facts(db)?.iter().any(|(_, f)| text::same_words(&f.text, &k.fact.text)) {
                            continue;
                        }
                        added += 1;
                        insert_fact(db, &k.fact)?
                    }
                    State::Changed => {
                        updated += 1;
                        update_fact(db, &k.fact)?
                    }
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

/// How `new` relates to the `related` facts, and which of them is meant. `None` when interrupted.
async fn judge(
    model: &dyn ModelAdapter,
    busy: &ChatBusy,
    known: &[Known],
    related: &[usize],
    new: &Fact,
) -> Result<Option<(Action, Option<usize>)>> {
    if related.is_empty() {
        return Ok(Some((Action::Add, None)));
    }
    let mut prompt = String::from("Known facts:\n");
    for (n, i) in related.iter().enumerate() {
        let fact = &known[*i].fact;
        prompt += &format!("{}. [{}] {}\n", n + 1, day(fact.created_at), fact.text);
    }
    prompt += &format!("\nNew fact:\n[{}] {}", day(new.created_at), new.text);
    let reply: Option<Decision> = ask(model, busy, RECONCILE, prompt, reconcile_schema(related.len()), 300).await?;
    // Without a usable number the closest fact is the one meant.
    Ok(reply.map(|r| (r.decision, Some(related[r.fact.clamp(1, related.len()) - 1]))))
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
    if !batch.people.is_empty() {
        prompt += &format!(
            "Already known, only to help you recognise names. Do not list these again:\n- {}\n\n",
            batch.people.join("\n- ")
        );
    }
    if let Some(first) = batch.said.first() {
        prompt += &calendar(local_date(first.at));
    }
    prompt += "\n\nMessages from the user:";
    for (n, said) in batch.said.iter().enumerate() {
        prompt += &format!("\n\n[{}]", n + 1);
        if let Some(q) = &said.question {
            prompt += &format!(" (in reply to the question \"{q}\")");
        }
        prompt += &format!(" {}", said.text);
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
            .filter(|f| f.about != NOBODY && !f.fact.trim().is_empty())
            .filter_map(|f| {
                // A fact that names no message has no basis in what the user said.
                let said = batch.said.get(f.message.checked_sub(1)?)?;
                let fact = Fact {
                    id: Uuid::new_v4().to_string(),
                    text: anchor_relative_time(f.fact.trim(), said.at),
                    category: f.kind,
                    created_at: said.at,
                };
                Some((fact, said.seq))
            })
            .collect(),
    ))
}

/// The model fills in properties in this order, which is also alphabetical because
/// `serde_json` sorts keys. The fact comes before its kind so that its kind is chosen knowing it.
fn extract_schema(messages: usize) -> Value {
    json!({
        "type": "object",
        "properties": { "facts": {
            "type": "array",
            "maxItems": MAX_FACTS_PER_BATCH,
            "items": {
                "type": "object",
                "properties": {
                    "about": { "type": "string", "enum": ["user", "someone close", NOBODY] },
                    "fact": { "type": "string", "maxLength": MAX_FACT_CHARS },
                    "kind": { "type": "string", "enum": CATEGORIES },
                    "message": { "type": "integer", "enum": (1..=messages).collect::<Vec<_>>() }
                },
                "required": ["about", "fact", "kind", "message"],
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
            // Comparing in words before deciding makes a small model decide better.
            "comparison": { "type": "string", "maxLength": 200 },
            "decision": { "type": "string", "enum": ["add", "update", "ignore"] },
            "fact": { "type": "integer", "enum": (0..=known).collect::<Vec<_>>() }
        },
        "required": ["comparison", "decision", "fact"],
        "additionalProperties": false
    })
}

/// One schema-constrained model call. `None` when a chat reply needed the model: dropping
/// the call stops generation on the server.
pub(super) async fn ask<T: serde::de::DeserializeOwned>(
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
pub(crate) fn closing_question(message: &str) -> Option<String> {
    let body = message.trim().strip_suffix('?')?;
    let start = body
        .char_indices()
        .rev()
        .find(|(i, c)| *c == '\n' || (c.is_whitespace() && body[..*i].ends_with(['.', '!', '?', ':'])))
        .map_or(0, |(i, _)| i);
    let question = body[start..].trim();
    (!question.is_empty() && question.len() <= 300).then(|| format!("{question}?"))
}

/// The days around `today`, so that "next Tuesday" is looked up and not calculated: small
/// models get date arithmetic wrong.
pub(super) fn calendar(today: NaiveDate) -> String {
    let date = |n: i64| (today + TimeDelta::days(n)).format("%A %-d %B %Y").to_string();
    let later: Vec<_> = (3..=14).map(date).collect();
    format!(
        "Calendar: the messages were sent on {}. Yesterday was {}. Tomorrow is {}. The day after tomorrow is {}. \
         Then follow {}.",
        date(0),
        date(-1),
        date(1),
        date(2),
        later.join(", ")
    )
}

/// Models sometimes keep "last week" in spite of the instructions. Saying when it was said
/// keeps such a fact true for as long as it is remembered.
pub(super) fn anchor_relative_time(fact: &str, said: DateTime<Utc>) -> String {
    const RELATIVE: [&str; 12] = [
        "today", "tonight", "tomorrow", "yesterday", "recently", "last week", "next week", "this week", "last month",
        "next month", "last year", "next year",
    ];
    let words = format!(" {} ", text::words(fact).join(" "));
    if !RELATIVE.iter().any(|r| words.contains(&format!(" {r} "))) {
        return fact.to_string();
    }
    format!("{} (said on {}).", fact.trim_end_matches('.'), local_date(said).format("%-d %B %Y"))
}

pub(super) fn local_date(at: DateTime<Utc>) -> NaiveDate {
    at.with_timezone(&Local).date_naive()
}

pub(super) fn day(at: DateTime<Utc>) -> String {
    local_date(at).format("%-d %B %Y").to_string()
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

/// Keep memory in order while the app runs: compute missing vectors, distill turns once the
/// user has paused, and write notes about discussions that are over. Never returns; everything
/// is retried and nothing is fatal.
pub async fn run_memory_loop(store: MemoryStore, model: Arc<dyn ModelAdapter>, busy: ChatBusy, pacing: MemoryPacing) {
    let mut embed_at = Instant::now();
    let mut distill_at = Instant::now();
    let mut note_at = Instant::now();
    let mut last_error = String::new();
    let mut last_note_error = String::new();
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
        while !busy() && Instant::now() >= note_at && store.is_quiet(pacing.pause) {
            match store.note_next(model.as_ref(), &busy, Utc::now()).await {
                Ok(Noted::Handled { .. }) => last_note_error.clear(),
                Ok(_) => break,
                Err(e) => {
                    note_at = Instant::now() + pacing.retry;
                    let e = format!("{e:#}");
                    if e != last_note_error {
                        eprintln!("[MEMORY] writing a note will be retried: {e}");
                        last_note_error = e;
                    }
                }
            }
        }
    }
}
