//! Writing notes about discussions, once they are over and while the user is away.
//!
//! The model fills in a form; whether there is anything to note, and which open topics are
//! done with, follows from it in code. Each discussion is handled once, oldest first. The
//! position only moves in the same transaction that stores the note, so a failed or
//! interrupted pass is simply repeated.

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use anyhow::Result;
use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use regex::{Captures, Regex};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::distill::{anchor_relative_time, ask, calendar, day, local_date, ChatBusy};
use super::notes::{insert_note, notes};
use super::store::{forgotten_since, noted_to, revision, row_to_turn, set_noted_to};
use super::{text, MemoryStore, Note, Role, StoredTurn};
use crate::orchestrator::adapter::ModelAdapter;

/// Silence that ends a discussion. Short enough that the afternoon and the evening are two
/// discussions, long enough to answer the door. The prompt also tells the model about pauses
/// of this length (`NOTABLE_PAUSE`). A discussion cut in two by a longer one does little harm:
/// the second note takes over what the first left open.
const GAP: TimeDelta = TimeDelta::minutes(30);
/// How far back to go the first time, for someone who has a long history already.
const FIRST_TIME: TimeDelta = TimeDelta::days(3);
/// Discussions older than this are not noted, for example imported ones.
const TOO_OLD: TimeDelta = TimeDelta::days(30);
/// What stayed open is no longer worth asking about after this time.
const OPEN_FOR: TimeDelta = TimeDelta::weeks(3);

/// Conversation per model call, in bytes. With the instructions and the answer this stays
/// below 4096 tokens in English, Romanian and Russian.
const PART_BYTES: usize = 5000;
/// Of a longer discussion, the beginning and the end are read. The longest reads take a call
/// per part and one more.
const MAX_PARTS: usize = 6;
/// Longest text of one message, beginning and end together. The user's words matter more.
const USER_BYTES: usize = 3000;
const AGENT_BYTES: usize = 800;
/// Less than this is a question or a request, whatever it is about. No model is asked.
const SHORT: usize = 200;
/// Open topics shown to the model, newest first.
const MAX_OPEN: usize = 8;

const MAX_TOPIC_CHARS: usize = 80;
const MAX_SIDE_CHARS: usize = 400;
const MAX_POINT_CHARS: usize = 240;

/// Kinds of conversation. Asking for the label works better than asking whether a note is
/// worth it.
const NOTED: [&str; 3] = ["the user's life or feelings", "a decision or plan of the user", "an exchange of opinions"];
const NOT_NOTED: [&str; 4] =
    ["looking something up or homework", "help with a text or task", "reminders and commands", "small talk"];

const NOTE: &str = "You keep the notebook of an assistant, called \"the agent\". You are given a conversation \
between the user and the agent that is over. Write down what the agent should still know about it in a few weeks. \
Fill in the form in English:
- about: the topic in two to six words, like a heading.
- kind: what the user did in it.
  \"the user's life or feelings\": told how they are, or something in their life that weighs on them or \
makes them glad.
  \"a decision or plan of the user\": thought about what to do, or made a plan.
  \"an exchange of opinions\": argued for a view of their own.
  \"looking something up or homework\": only asked for facts or explanations, and said nothing of themselves.
  \"help with a text or task\": had something written, corrected or worked out.
  \"reminders and commands\": told the agent to do things.
  \"small talk\": greetings, the weather, lunch, little things of the day.
- said_by_agent: the opinion or advice the agent gave, in one or two sentences starting with \"The agent\". Only \
from lines marked Agent. Leave out its questions. \"none\" if it only \
asked, listened or agreed.
- said_by_user: what the user told and thinks, with their reasons, in one to three sentences starting with \"The \
user\". Only from lines marked User. What they decided belongs under settled, not here.
- settled: what the user decided or accepted by the end, as a sentence starting with \"The user\". \"none\" if \
nothing. A suggestion the user did not take up is not settled.
- still_open: one matter of the user's own that is undecided, or whose outcome is not known yet, and that a friend \
would ask about days later. Write it as a clause starting with \"whether\", \"how\", \"what\", \"when\" or \"which\". \
\"none\" if there is none. An offer or a question of the agent that got no answer is not an open matter.

Rules:
- Say plainly what was said, without praise and without judging. Do not describe the user's character, mood or \
health in words they did not use. Not \"The user is a perfectionist\", but \"The user finds it hard to stop \
improving the plan\".
- Do not mix up who said what. What the agent suggested is not what the user thinks.
- Never write \"today\", \"tomorrow\", \"yesterday\", \"tonight\", \"next week\" or \"on Friday\". Look up the day in \
the calendar and write weekday and date, such as \"on Friday 8 May 2026\", or leave the time out.
- Write names in Latin letters. Call the user \"they\", never \"he\" or \"she\".
- Never guess. A left-out answer is unknown to you.

Example, for a conversation on Monday 4 May 2026:
User: Paul wants me to come in as a partner in his bakery. I'd love it, but it would eat all our savings.
Agent: I would not put in everything. Half the sum buys you a seat at the table too.
User: Hm, half could work. I'm seeing him on Friday, I'll ask.
gives about \"Becoming a partner in Paul's bakery\", kind \"a decision or plan of the user\", said_by_agent \"The agent advised against putting in all the \
savings and suggested half the sum.\", said_by_user \"The user would love to join Paul's bakery as a partner, but it \
would take all their savings.\", settled \"The user will ask Paul on Friday 8 May 2026 about putting in half.\", still_open \
\"whether Paul agrees to half the sum\".";

/// Judged topic by topic, and with the answer and the user's own words for it: asked for a list
/// of settled topics, small models name one that merely sounds similar.
const TOPICS: &str = "You keep the notebook of an assistant, called \"the agent\". You are given numbered topics that \
stayed open in earlier conversations with the user, and a newer conversation. For every topic say:
- answer: what the new conversation answers to exactly this open question, in a few words. \"unknown\" if it does not \
answer it. Something similar, or about the same person, is not an answer.
- citation: the user's words in the new conversation about exactly this matter, copied. Empty if there are none.
- state: \"not mentioned\"; \"still open\" if it came up but the question is not answered yet; \"settled\" if the \
user says how it turned out, has decided, or does not want to talk about it any more.

Examples, for the open topic \"whether Paul agrees to half the sum\":
\"Paul said yes!\": answer \"Paul agrees\", settled. \"Paul is still thinking\": answer \"unknown\", still open. \
\"I had lunch with Paul\" or \"I bought bread at the bakery\": answer \"unknown\", not mentioned.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Noted {
    /// Every discussion that is over has been handled already.
    UpToDate,
    /// One discussion was handled. There may be more.
    Handled { written: bool },
    /// Chat needed the model, or memory was edited meanwhile. Nothing was saved.
    Interrupted,
}

/// One turn as the notebook may see it.
struct Line {
    role: Role,
    /// `None` for an answer that can repeat text from the internet.
    text: Option<String>,
    at: DateTime<Utc>,
}

struct Discussion {
    /// The saved position when this was read, and where it moves to.
    from: Option<i64>,
    to: i64,
    revision: i64,
    lines: Vec<Line>,
    /// Facts the user deleted that these turns can mention.
    forgotten: Vec<String>,
    /// Notes with something open, newest first.
    open: Vec<Note>,
}

/// The model fills in properties in alphabetical order (`serde_json` sorts them), so the names
/// are chosen such that what was said comes before what follows from it.
#[derive(Deserialize)]
struct Form {
    about: String,
    kind: String,
    said_by_agent: String,
    said_by_user: String,
    settled: String,
    still_open: String,
}

#[derive(Deserialize)]
struct Mention {
    answer: String,
    citation: String,
    state: State,
}

#[derive(Deserialize, PartialEq, Eq, Clone, Copy)]
enum State {
    #[serde(rename = "not mentioned")]
    NotMentioned,
    #[serde(rename = "still open")]
    StillOpen,
    #[serde(rename = "settled")]
    Settled,
}

impl MemoryStore {
    /// Write the note of the next discussion that is over, if it deserves one. On an error
    /// nothing is saved and the same discussion is tried again next time.
    pub async fn note_next(&self, model: &dyn ModelAdapter, busy: &ChatBusy, now: DateTime<Utc>) -> Result<Noted> {
        let Some(discussion) = self.next_discussion(now)? else { return Ok(Noted::UpToDate) };
        let mut note = None;
        let mut done_with = Vec::new();
        let said: usize = discussion.user_lines().map(str::len).sum();
        let worth_reading = discussion.user_lines().count() > 1 || said >= SHORT;
        let too_old = discussion.ended_at() < now - TOO_OLD;
        // A single "I got the job!" deserves no note, but it settles an open topic.
        if said > 0 && !too_old && (worth_reading || !discussion.open.is_empty()) {
            let Some(shown) = Shown::read(model, busy, &discussion).await? else { return Ok(Noted::Interrupted) };
            if worth_reading {
                let Some(form) = shown.fill_in(model, busy, &discussion).await? else { return Ok(Noted::Interrupted) };
                note = discussion.note(form);
            }
            let Some(mentions) = shown.mentions(model, busy, &discussion).await? else { return Ok(Noted::Interrupted) };
            for (old, state) in discussion.open.iter().zip(mentions) {
                // The new note takes over what is still open, or there would soon be five
                // notes asking the same.
                let taken_over = note.as_mut().filter(|n| state == State::StillOpen && n.open.is_some());
                if state == State::Settled || taken_over.is_some() {
                    done_with.push(old.id.as_str());
                }
                if let Some(new) = taken_over {
                    new.raised = new.raised.max(old.raised);
                    new.raised_at = new.raised_at.max(old.raised_at);
                }
            }
        }

        let saved = self.with_tx(|db| {
            // Something was deleted since the discussion was read: the note may contain it.
            if revision(db)? != discussion.revision || noted_to(db)? != discussion.from {
                return Ok(None);
            }
            for id in done_with {
                db.execute("UPDATE notes SET open = NULL WHERE id = ?1", [id])?;
            }
            let passages = note.as_ref().map(|n| insert_note(db, n)).transpose()?;
            set_noted_to(db, discussion.to)?;
            Ok(Some(passages.unwrap_or_default()))
        })?;
        let Some(passages) = saved else { return Ok(Noted::Interrupted) };
        self.embed_best_effort(passages).await;
        Ok(Noted::Handled { written: note.is_some() })
    }

    fn next_discussion(&self, now: DateTime<Utc>) -> Result<Option<Discussion>> {
        self.with_tx(|db| {
            db.execute(
                "UPDATE notes SET open = NULL WHERE open IS NOT NULL AND ended_at < ?1",
                [(now - OPEN_FOR).to_rfc3339()],
            )?;
            let from = noted_to(db)?;
            let start = match from {
                Some(seq) => seq,
                None => match first_since(db, now - FIRST_TIME)? {
                    Some(seq) => seq,
                    None => return Ok(None),
                },
            };
            let Some((to, lines)) = read_discussion(db, start, now)? else { return Ok(None) };
            Ok(Some(Discussion {
                from,
                to,
                revision: revision(db)?,
                lines,
                forgotten: forgotten_since(db, start)?.into_iter().map(|(text, _)| text).collect(),
                open: notes(db)?.into_iter().filter(|n| n.open.is_some()).take(MAX_OPEN).collect(),
            }))
        })
    }
}

fn first_since(db: &Connection, since: DateTime<Utc>) -> Result<Option<i64>> {
    Ok(db
        .query_row("SELECT MIN(seq) FROM turns WHERE created_at >= ?1", [since.to_rfc3339()], |r| r.get(0))
        .optional()?
        .flatten())
}

/// The first discussion from turn `start` on, with the turn after it. `None` while it is not over.
fn read_discussion(db: &Connection, start: i64, now: DateTime<Utc>) -> Result<Option<(i64, Vec<Line>)>> {
    let mut stmt = db.prepare_cached(
        "SELECT id, role, content, created_at, seq,
                EXISTS (SELECT 1 FROM meta WHERE key IN ('web:' || turns.id, 'exposed:' || turns.id))
         FROM turns WHERE seq >= ?1 ORDER BY seq",
    )?;
    let mut rows = stmt.query(params![start])?;
    let (mut to, mut lines, mut answered, mut web) = (start, Vec::<Line>::new(), false, false);
    // The absolute value, because imported turns are older than the ones before them, and
    // because a clock that was set back must not hold up a note for days.
    let pause = |from: DateTime<Utc>, to: DateTime<Utc>| (to - from).abs() >= GAP;
    let mut over = false;
    while let Some(row) = rows.next()? {
        let (turn, seq, exposed): (StoredTurn, i64, bool) = (row_to_turn(row)?, row.get(4)?, row.get(5)?);
        if lines.last().is_some_and(|l| pause(l.at, turn.created_at)) {
            if answered {
                over = true;
                break;
            }
            // Only the agent wrote so far. The user may be answering the last message now.
            lines.drain(..lines.len() - 1);
        }
        answered |= turn.role == Role::User;
        // From the first such answer on, later ones can repeat it, as in `lookup::without_web`.
        web |= exposed;
        let text = (turn.role == Role::User || !web).then_some(turn.content);
        lines.push(Line { role: turn.role, text, at: turn.created_at });
        to = seq + 1;
    }
    over |= answered && lines.last().is_some_and(|l| pause(l.at, now));
    Ok(over.then_some((to, lines)))
}

impl Discussion {
    fn user_lines(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().filter(|l| l.role == Role::User).filter_map(|l| l.text.as_deref()).map(str::trim)
    }

    /// When the user first wrote. A message of the agent before that may be hours older.
    fn started_at(&self) -> DateTime<Utc> {
        self.lines.iter().find(|l| l.role == Role::User).map_or(self.ended_at(), |l| l.at)
    }

    fn ended_at(&self) -> DateTime<Utc> {
        self.lines.last().map(|l| l.at).unwrap_or_default()
    }

    /// The conversation in pieces that fit one model call each.
    fn parts(&self) -> Vec<Part> {
        let mut parts = vec![Part::default()];
        let mut date = local_date(self.started_at());
        for line in &self.lines {
            let user = line.role == Role::User;
            let text = match &line.text {
                Some(text) => clip(text, if user { USER_BYTES } else { AGENT_BYTES }),
                None => "[an answer with text from the internet, left out]".into(),
            };
            let who = match line.role {
                Role::User => "User",
                Role::Assistant => "Agent",
                Role::Proactive => "Agent, writing first",
            };
            let mut entry = format!("{who}: {text}\n");
            if local_date(line.at) != date {
                date = local_date(line.at);
                entry = format!("[{}]\n{entry}", day(line.at));
            }
            if parts.last().is_some_and(|p| p.text.len() + entry.len() > PART_BYTES) {
                parts.push(Part::default());
            }
            let part = parts.last_mut().expect("never empty");
            part.text += &entry;
            if user {
                part.by_user += &format!("{text}\n");
            }
        }
        if parts.len() > MAX_PARTS {
            parts.drain(1..=parts.len() - MAX_PARTS);
        }
        parts
    }

    /// The form as a note, or nothing if there is nothing worth noting.
    fn note(&self, form: Form) -> Option<Note> {
        let agent_heard = self.lines.iter().any(|l| l.role != Role::User && l.text.is_some());
        let said = |who: &str, text: &str| {
            let text = sentence(text, MAX_SIDE_CHARS)?;
            Some(if text.starts_with(who) { text } else { format!("{who}: {text}") })
        };
        let user = said("The user", &form.said_by_user)?;
        let topic = tidy(&form.about, MAX_TOPIC_CHARS)?;
        if !NOTED.contains(&form.kind.as_str()) {
            return None;
        }
        let agent = said("The agent", &form.said_by_agent).filter(|_| agent_heard);
        let settled = sentence(&form.settled, MAX_POINT_CHARS);
        let summary = [Some(user), agent, settled].into_iter().flatten().collect::<Vec<_>>().join(" ");
        let at = self.started_at();
        Some(Note {
            id: Uuid::new_v4().to_string(),
            started_at: at,
            ended_at: self.ended_at(),
            topic: topic.trim_end_matches('.').to_string(),
            summary: dated(&summary, at),
            open: tidy(&form.still_open, MAX_POINT_CHARS)
                .map(|o| dated(o.trim_end_matches(['.', '?']), at).trim_end_matches('.').to_string()),
            raised: 0,
            raised_at: None,
        })
    }

    /// What the model has to know besides the conversation itself.
    fn preface(&self) -> String {
        let mut out = calendar(local_date(self.started_at()));
        if !self.forgotten.is_empty() {
            out += "\n\nThe user asked you to forget the following. Do not write it down in any form:";
            for fact in &self.forgotten {
                out += &format!("\n- {fact}");
            }
        }
        out
    }
}

#[derive(Default)]
struct Part {
    text: String,
    by_user: String,
}

/// A discussion as the model sees it: word for word, or notes of its parts if it is long.
struct Shown {
    title: String,
    text: String,
    by_user: String,
}

impl Shown {
    /// `None` when interrupted.
    async fn read(model: &dyn ModelAdapter, busy: &ChatBusy, discussion: &Discussion) -> Result<Option<Self>> {
        let mut parts = discussion.parts();
        if parts.len() == 1 {
            let Part { text, by_user } = parts.remove(0);
            return Ok(Some(Self { title: "The conversation:".into(), text, by_user }));
        }
        let mut whole = Self {
            title: "The conversation was long. These are notes of its parts, in order:".into(),
            text: String::new(),
            by_user: String::new(),
        };
        let mut before = String::new();
        for (n, Part { text, by_user }) in parts.into_iter().enumerate() {
            let part = Self { title: format!("One part of the conversation:{before}"), text, by_user };
            let Some(form) = part.fill_in(model, busy, discussion).await? else { return Ok(None) };
            whole.text += &format!("\nPart {}, {}, {}\n", n + 1, form.about, form.kind);
            for (label, text) in [
                ("", &form.said_by_user),
                ("", &form.said_by_agent),
                ("Settled: ", &form.settled),
                ("Open at that time: ", &form.still_open),
            ] {
                whole.text += &tidy(text, MAX_SIDE_CHARS).map(|t| format!("{label}{t}\n")).unwrap_or_default();
            }
            before = format!("\n[Before this, they talked about: {}]", form.about);
            whole.by_user += &format!("{}\n{}\n", form.said_by_user, form.settled);
        }
        Ok(Some(whole))
    }

    async fn fill_in(&self, model: &dyn ModelAdapter, busy: &ChatBusy, discussion: &Discussion) -> Result<Option<Form>> {
        let prompt = format!("{}\n\n{}\n{}", discussion.preface(), self.title, self.text);
        ask(model, busy, NOTE, prompt, note_schema(), 1000).await
    }

    /// What became of each open topic. `None` when interrupted.
    async fn mentions(&self, model: &dyn ModelAdapter, busy: &ChatBusy, discussion: &Discussion) -> Result<Option<Vec<State>>> {
        let open = &discussion.open;
        if open.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let mut prompt = String::from("Open topics:\n");
        for (n, note) in open.iter().enumerate() {
            let matter = note.open.as_deref().unwrap_or_default();
            prompt += &format!("{}. [{}] {}: {matter}\n", n + 1, day(note.ended_at), note.topic);
        }
        prompt += &format!("\nA newer conversation, on {}. {}\n{}", day(discussion.started_at()), self.title, self.text);
        let max_tokens = 100 + 150 * open.len() as u32;
        let Some(form) = ask::<BTreeMap<String, Mention>>(model, busy, TOPICS, prompt, topics_schema(open.len()), max_tokens).await? else {
            return Ok(None);
        };
        let state = |n: usize| {
            let mention = form.get(&(n + 1).to_string());
            // Without words of the user for it, the model only thinks it was mentioned.
            let mention = mention.filter(|m| cites(&m.citation, &self.by_user));
            mention.map_or(State::NotMentioned, |m| match m.state {
                State::Settled if text::same_words(&m.answer, "unknown") => State::StillOpen,
                state => state,
            })
        };
        Ok(Some((0..open.len()).map(state).collect()))
    }
}

/// Whether most words of `citation` are in `said`.
fn cites(citation: &str, said: &str) -> bool {
    let said: HashSet<String> = text::words(said).into_iter().collect();
    let cited = text::words(citation);
    !cited.is_empty() && cited.iter().filter(|w| said.contains(*w)).count() * 4 >= cited.len() * 3
}

/// The text with every date right, and with the day it was said if it names a day without one.
///
/// Small models look up the right weekday but copy the digits of its neighbour, so of the two
/// the weekday counts.
fn dated(text: &str, said: DateTime<Utc>) -> String {
    static WEEKDAY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b(?:Mon|Tues|Wednes|Thurs|Fri|Satur|Sun)day\b").expect("static regex"));
    static DATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b((?:Mon|Tues|Wednes|Thurs|Fri|Satur|Sun)day),? ([0-9]{1,2} [A-Z][a-z]+ 20[0-9]{2})\b").expect("static regex")
    });
    let right = |c: &Captures| {
        let written = NaiveDate::parse_from_str(&c[2], "%d %B %Y").ok()?;
        let near = [0, 1, -1, 2, -2, 3, -3].map(|n| written + TimeDelta::days(n));
        let meant = near.into_iter().find(|d| d.format("%A").to_string() == c[1])?;
        Some(meant.format("%A %-d %B %Y").to_string())
    };
    let text = DATE.replace_all(text, |c: &Captures| right(c).unwrap_or_else(|| c[0].to_string()));
    let anchored = anchor_relative_time(&text, said);
    // Whether "on Monday" is past or to come is not known here.
    if anchored == text && WEEKDAY.is_match(&DATE.replace_all(&text, "")) {
        return format!("{} (said on {}).", text.trim_end_matches('.'), local_date(said).format("%A %-d %B %Y"));
    }
    anchored
}

fn note_schema() -> Value {
    let kinds: Vec<_> = NOTED.iter().chain(&NOT_NOTED).collect();
    let text = |max: usize| json!({ "type": "string", "maxLength": max });
    object(json!({
        "about": text(MAX_TOPIC_CHARS),
        "kind": { "type": "string", "enum": kinds },
        "said_by_agent": text(MAX_SIDE_CHARS),
        "said_by_user": text(MAX_SIDE_CHARS),
        "settled": text(MAX_POINT_CHARS),
        "still_open": text(MAX_POINT_CHARS)
    }))
}

fn topics_schema(topics: usize) -> Value {
    let mention = object(json!({
        "answer": { "type": "string", "maxLength": 100 },
        "citation": { "type": "string", "maxLength": 150 },
        "state": { "type": "string", "enum": ["not mentioned", "still open", "settled"] }
    }));
    object((1..=topics).map(|n| (n.to_string(), mention.clone())).collect::<serde_json::Map<_, _>>().into())
}

fn object(properties: Value) -> Value {
    let required: Vec<&String> = properties.as_object().expect("an object").keys().collect();
    json!({ "type": "object", "required": required, "properties": properties, "additionalProperties": false })
}

/// The beginning and the end of a message that is too long. What a long message comes to is
/// usually in one of them.
fn clip(message: &str, max: usize) -> String {
    let message = message.split_whitespace().collect::<Vec<_>>().join(" ");
    if message.len() <= max {
        return message;
    }
    let head = &message[..text::cut_point(&message, max * 2 / 3)];
    let mut tail = message.len() - max / 3;
    while !message.is_char_boundary(tail) {
        tail += 1;
    }
    format!("{} … {}", head.trim_end(), message[tail..].trim_start())
}

/// What the model wrote, or nothing if it wrote that there is nothing. A text that ran into
/// the limit is cut after its last whole word.
fn tidy(text: &str, max: usize) -> Option<String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let bare = text.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    if bare.is_empty() || matches!(bare.as_str(), "none" | "nothing" | "null" | "n/a") {
        return None;
    }
    if text.chars().count() < max || text.ends_with(['.', '!', '?']) {
        return Some(text);
    }
    let whole = text.rfind(' ').map_or(text.as_str(), |i| &text[..i]);
    Some(format!("{}…", whole.trim_end_matches([',', ';', ':'])))
}

fn sentence(text: &str, max: usize) -> Option<String> {
    let text = tidy(text, max)?;
    Some(if text.ends_with(['.', '!', '?', '…']) { text } else { format!("{text}.") })
}
