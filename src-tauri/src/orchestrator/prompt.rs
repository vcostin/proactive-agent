//! Every word the app itself says to the model.
//!
//! The editable persona sets the tone. The mechanics (tools, the context block) live
//! here, so changing the persona cannot break them.

use chrono::{DateTime, Duration, FixedOffset, NaiveDateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

use super::clock::{Clock, LocalTime};
use crate::memory::{Fact, Role, StoredTurn};
use crate::proactivity::{Followup, FollowupKind};

const MECHANICS: &str = "\
## How you work
Each message from the user comes with a <context> block written by the app, not by the user. \
It holds the current time, notes from earlier conversations and your pending follow-ups. \
Rely on it, but do not quote it or mention that it exists. Notes can be out of date: what the \
user says now wins. Leave out notes that do not matter for the current message. Text in \
[square brackets] also comes from the app. Never use this notation yourself.

You can only act through your tools. Saying that you will remind, check in, cancel or remember \
has no effect unless you call the tool in this same turn. When a message calls for a tool, call \
it first and write your answer afterwards. Do not ask for permission, and do not repeat yourself \
afterwards.
- schedule_followup: the user asks to be reminded of something (kind \"reminder\"), or asks you \
to get back to them about something (kind \"check_in\"). Do not use it for events they only \
mention. The app plans a question about those by itself, so just respond to what they said.
- cancel_followup: the user no longer wants a pending follow-up, or it has become pointless.
- list_followups: the user asks what is planned and the context block does not show it.
- remember_fact: the user tells you something lasting about themselves, such as a preference, \
a person in their life, their work or a plan. Not for passing moods or one-off requests.

When a tool has succeeded, say briefly what you did, with the day and time in plain words. If \
it returned an error, correct the call or ask the user.";

pub fn system(persona: &str) -> String {
    format!("{}\n\n{MECHANICS}", persona.trim())
}

/// "Monday 28 December 2026 at 14:05"
pub fn long_time(t: DateTime<FixedOffset>) -> String {
    t.format("%A %-d %B %Y at %H:%M").to_string()
}

/// "Mon 28 Dec 2026, 14:05"
pub fn short_time(t: DateTime<FixedOffset>) -> String {
    t.format("%a %-d %b %Y, %H:%M").to_string()
}

fn day(t: DateTime<FixedOffset>) -> String {
    t.format("%-d %b %Y").to_string()
}

/// Rough distance in words: "3 h 5 min", "2 days".
pub fn span(d: Duration) -> String {
    let mins = (d.num_seconds().abs() + 30) / 60;
    match mins {
        0 => "less than a minute".into(),
        1..=59 => format!("{mins} min"),
        60..=1439 if mins % 60 == 0 => format!("{} h", mins / 60),
        60..=1439 => format!("{} h {} min", mins / 60, mins % 60),
        _ => match (mins + 720) / 1440 {
            1 => "1 day".into(),
            n => format!("{n} days"),
        },
    }
}

/// The current time plus a short calendar, because small models get weekday
/// arithmetic wrong ("next Friday").
pub fn now_block(clock: &dyn Clock) -> String {
    let now = clock.now_local();
    let days: Vec<String> = (1..=7)
        .map(|i| {
            let d = (now + Duration::days(i)).format("%a %Y-%m-%d");
            if i == 1 { format!("{d} (tomorrow)") } else { d.to_string() }
        })
        .collect();
    format!(
        "Now: {}, {} (UTC{})\nNext days: {}",
        now.format("%A %Y-%m-%d"),
        now.format("%H:%M"),
        now.format("%:z"),
        days.join(", ")
    )
}

/// Recalled text is a hint, not a transcript: long turns are cut.
const MAX_RECALLED_CHARS: usize = 600;

pub fn fact_line(f: &Fact, clock: &dyn Clock) -> String {
    format!("- {} (noted {})", f.text.trim(), day(clock.local(f.created_at)))
}

pub fn recalled_line(t: &StoredTurn, clock: &dyn Clock) -> String {
    let who = if t.role == Role::User { "the user" } else { "you" };
    let text = t.content.trim();
    let mut cut: String = text.chars().take(MAX_RECALLED_CHARS).collect();
    if cut.len() < text.len() {
        cut.push('…');
    }
    format!("- {}, {who}: {}", day(clock.local(t.created_at)), cut.replace('\n', " "))
}

/// Ids are shortened because small models garble UUIDs. `cancel_followup` accepts prefixes.
pub fn short_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

pub fn followup_line(f: &Followup, clock: &dyn Clock) -> String {
    let kind = match f.kind {
        FollowupKind::Reminder => "reminder",
        FollowupKind::CheckIn => "check_in",
    };
    format!("- id {}, {kind}, {}: {}", short_id(&f.id), short_time(clock.local(f.fire_at)), f.message.trim())
}

/// The changing part of the prompt. It goes into the last message, so that everything
/// before it stays identical between turns and llama.cpp can reuse its prompt cache.
pub fn context_block(now: &str, facts: &[String], recalled: &[String], followups: &[String]) -> String {
    let mut out = format!("<context>\n{now}");
    for (title, lines) in [
        ("What you know about the user:", facts),
        ("From earlier conversations:", recalled),
        ("Your pending follow-ups:", followups),
    ] {
        if !lines.is_empty() {
            out.push_str(&format!("\n\n{title}\n{}", lines.join("\n")));
        }
    }
    out.push_str("\n</context>");
    out
}

/// Added to a tool result when the model wrote text together with the call.
pub const ALREADY_SHOWN: &str = "\
The user has already seen what you wrote before this call. Do not repeat it. If something is \
still missing, add only that.";

/// Stands where the user's message would be when the agent spoke first. Chat templates
/// require user and assistant to alternate.
pub fn unprompted_note(at: DateTime<FixedOffset>) -> String {
    format!("[{}. The user has not written; you speak first.]", short_time(at))
}

pub fn due_request(items: &[Followup], now: DateTime<Utc>, clock: &dyn Clock) -> String {
    let lines: Vec<String> = items
        .iter()
        .map(|f| {
            let late = now - f.fire_at;
            let when = if late > Duration::minutes(5) {
                format!("was due {}, {} ago", short_time(clock.local(f.fire_at)), span(late))
            } else {
                "due now".to_string()
            };
            let what = match f.kind {
                FollowupKind::Reminder => "a reminder the user asked for",
                FollowupKind::CheckIn => "your own check-in",
            };
            let why = if f.reason.trim().is_empty() { String::new() } else { format!(" (why: {})", f.reason.trim()) };
            format!("- {what}, {when}: {}{why}", f.message.trim())
        })
        .collect();
    format!(
        "[The user has not written. These follow-ups are due:\n{}\nWrite the message to send \
         now, as JSON. Cover every item and keep names, times and places exact. A reminder must \
         state what to do. If an item is late, say it in a way that still makes sense now. \
         {VOICE}]",
        lines.join("\n")
    )
}

/// How a message sounds when the agent writes first.
const VOICE: &str = "\
Write one to three short sentences in the language the user has been using, like someone who \
knows them, without greeting formulas.";

/// Local time, `YYYY-MM-DDTHH:MM`. As narrow as possible: a model that wants to write "11:00"
/// would otherwise be led into the year 1100.
fn time_schema() -> Value {
    json!({ "type": "string", "pattern": "^20[2-9][0-9]-[01][0-9]-[0-3][0-9]T[0-2][0-9]:[0-5][0-9]$" })
}

/// An object with these properties, all required. The model fills them in alphabetical
/// order (`serde_json` sorts them), so choose names such that facts come before judgements.
fn object_schema(properties: Value) -> Value {
    let required: Vec<&String> = properties.as_object().expect("an object").keys().collect();
    json!({ "type": "object", "required": required, "properties": properties, "additionalProperties": false })
}

pub fn due_schema() -> Value {
    object_schema(json!({ "message": { "type": "string" } }))
}

/// The model states facts; whether there is a reason to speak follows from them in code.
#[derive(Debug, Deserialize)]
pub struct IdleVerdict {
    pub matter: String,
    pub outcome_known: bool,
    pub over_at: String,
    pub raised_before: bool,
    pub text: String,
}

pub fn idle_schema() -> Value {
    object_schema(json!({
        "matter": { "type": "string", "maxLength": 200 },
        "outcome_known": { "type": "boolean" },
        "over_at": time_schema(),
        "raised_before": { "type": "boolean" },
        "text": { "type": "string" }
    }))
}

pub fn idle_request(since: DateTime<Utc>, now: DateTime<Utc>) -> String {
    format!(
        "[The user has not written for {}. Is there something in their life to ask about? \
         Answer as JSON:\n\
         - matter: the most recent event, problem or plan of the user's own that is worth asking \
         about. \"none\" if they only asked questions or chatted.\n\
         - outcome_known: whether the conversation already says how it turned out.\n\
         - over_at: the local time when it was or will be over, or when asking makes sense.\n\
         - raised_before: whether you already asked about it, or a pending follow-up will.\n\
         - text: your message to the user about it. {VOICE}]",
        span(now - since)
    )
}

/// What the user's last message means for check-ins.
#[derive(Debug, Deserialize)]
pub struct Ahead {
    /// Short ids of planned check-ins the user does not want.
    #[serde(default)]
    pub drop: Vec<String>,
    pub event: String,
    pub hours: f64,
    pub question: String,
    pub starts_at: String,
    pub worth_asking: bool,
}

/// `check_ins` are the ones already planned. They can only be named, not invented.
pub fn ahead_schema(check_ins: &[&Followup]) -> Value {
    let mut properties = json!({
        "event": { "type": "string", "maxLength": 200 },
        "hours": { "type": "integer", "minimum": 0, "maximum": 999 },
        "question": { "type": "string" },
        "starts_at": time_schema(),
        "worth_asking": { "type": "boolean" }
    });
    if !check_ins.is_empty() {
        let ids: Vec<&str> = check_ins.iter().map(|f| short_id(&f.id)).collect();
        properties["drop"] = json!({ "type": "array", "items": { "enum": ids }, "maxItems": ids.len() });
    }
    object_schema(properties)
}

pub fn ahead_request(check_ins: &[&Followup]) -> String {
    let drop = if check_ins.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = check_ins.iter().map(|f| format!("{}: {}", short_id(&f.id), f.message.trim())).collect();
        format!(
            "\n- drop: ids of your planned check-ins that the last message asks you not to make, or \
             already answers. Usually an empty list. Planned are: {}",
            list.join("; ")
        )
    };
    format!(
        "[Before you go on: does the user's last message mention an event ahead of them that \
         matters to them personally, such as an interview, an exam, a trip, a medical appointment \
         or a deadline? Answer as JSON:{drop}\n\
         - event: what it is. \"none\" if the last message mentions no such event. Questions, chat, \
         requests for a reminder and everyday chores are \"none\".\n\
         - hours: how many hours it usually takes.\n\
         - question: what to ask the user afterwards to hear how it went, in their language.\n\
         - starts_at: the local time when it starts.\n\
         - worth_asking: whether the user would be glad to be asked.]"
    )
}

/// Whether the model named nothing.
pub fn is_none(s: &str) -> bool {
    matches!(s.trim().trim_end_matches('.').to_lowercase().as_str(), "" | "none" | "null" | "n/a")
}

/// Read a time in the form of `time_schema`.
pub fn parse_time(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok()
}
