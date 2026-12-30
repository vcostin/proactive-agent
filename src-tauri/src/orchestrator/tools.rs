//! The actions the model may take. Its arguments are never trusted to be well-formed:
//! what can be understood is accepted, everything else comes back to the model as an
//! error it can act on.

use std::sync::{Arc, LazyLock};

use chrono::{Datelike, Timelike, Duration, NaiveDate, NaiveDateTime, NaiveTime};
use regex::Regex;
use serde_json::{json, Map, Value};

use super::adapter::{FunctionCall, ToolSpec};
use super::clock::{Clock, LocalTime};
use super::prompt::{followup_line, long_time, short_id, span};
use crate::config::InternetConfig;
use crate::memory::MemoryStore;
use crate::proactivity::{Followup, FollowupBook, FollowupKind, NewFollowup, When};

const NO_TIME: &str = "the time is missing: give after_minutes, or at as YYYY-MM-DDTHH:MM.";
const LOCAL_FORMAT: &str = "%Y-%m-%dT%H:%M";

pub fn specs(internet: &InternetConfig) -> Vec<ToolSpec> {
    let mut specs = own_specs();
    if internet.read_links || internet.search {
        specs.push(ToolSpec {
            name: READ_PAGE,
            description: "Open a web page and read its text.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "url": {
                        "type": "string",
                        "description": match (internet.read_links, internet.search) {
                            (true, true) => "The address, copied exactly from the user's message or from the results of web_search.",
                            (true, false) => "The address, copied exactly from the user's message.",
                            (false, _) => "The address, copied exactly from the results of web_search.",
                        }
                    },
                    "about": {
                        "type": "string",
                        "description": "What to look for: a few words in the language of the page, with synonyms, such as \"railway, rail, train\". Leave out if the user wants the whole page."
                    },
                    "part": {
                        "type": "integer",
                        "description": "Only to read a long page in order. The first is 1."
                    }
                },
                "required": ["url"]
            }),
        });
    }
    if internet.search {
        specs.push(ToolSpec {
            name: WEB_SEARCH,
            description: "Search the web.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "A few search words. Nothing personal about the user."
                    }
                },
                "required": ["query"]
            }),
        });
    }
    specs
}

pub const SCHEDULE: &str = "schedule_followup";
pub const CHANGE: &str = "change_followup";
pub const CANCEL: &str = "cancel_followup";
pub const READ_PAGE: &str = "read_page";
pub const WEB_SEARCH: &str = "web_search";

fn own_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: SCHEDULE,
            description: "Send the user a message at a later time they asked for. Give either \
                          after_minutes or at, not both."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "after_minutes": {
                        "type": "number",
                        "description": "Minutes from now. For requests such as \"in 20 minutes\"."
                    },
                    "at": {
                        "type": "string",
                        "description": "Local date and time as YYYY-MM-DDTHH:MM. For clock times and dates."
                    },
                    "kind": { "type": "string", "enum": ["reminder", "check_in"] },
                    "message": {
                        "type": "string",
                        "description": "What to tell the user at that time, addressed to them, in their language."
                    },
                    "reason": {
                        "type": "string",
                        "description": "Why this was scheduled, with details that will help to word it later."
                    }
                },
                "required": ["kind", "message", "reason"]
            }),
        },
        ToolSpec {
            name: "list_followups",
            description: "List everything that is currently scheduled.".into(),
            parameters: json!({ "type": "object", "properties": {} }),
        },
        ToolSpec {
            name: CHANGE,
            description: "Move a scheduled follow-up to another time.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "after_minutes": { "type": "number" },
                    "at": { "type": "string", "description": "YYYY-MM-DDTHH:MM, on its old day unless the user names another." }
                },
                "required": ["id"]
            }),
        },
        ToolSpec {
            name: CANCEL,
            description: "Cancel a scheduled follow-up.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "The id shown in the list of follow-ups." }
                },
                "required": ["id"]
            }),
        },
        ToolSpec {
            name: "remember_fact",
            description: "Keep a lasting fact about the user for future conversations.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "category": {
                        "type": "string",
                        "enum": ["preference", "person", "work", "plan", "other"]
                    },
                    "fact": {
                        "type": "string",
                        "description": "One self-contained sentence, for example \"The user is allergic to peanuts.\""
                    }
                },
                "required": ["fact"]
            }),
        },
    ]
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolResult {
    /// What the model reads.
    pub text: String,
    /// What the user is told if the model itself stays silent. `None` when it failed.
    pub confirmation: Option<String>,
}

impl ToolResult {
    /// Something went wrong or was refused. The model reads why.
    pub fn error(e: impl std::fmt::Display) -> Self {
        Self { text: format!("Error: {e}"), confirmation: None }
    }

    fn done(text: impl Into<String>, confirmation: impl Into<String>) -> Self {
        Self { text: text.into(), confirmation: Some(confirmation.into()) }
    }
}

#[derive(Clone)]
pub struct Tools {
    pub followups: Arc<dyn FollowupBook>,
    pub memory: MemoryStore,
    pub clock: Arc<dyn Clock>,
}

impl Tools {
    pub async fn run(&self, call: &FunctionCall) -> ToolResult {
        let result = match parse_args(&call.arguments) {
            Err(e) => Err(e),
            Ok(args) => match call.name.trim() {
                SCHEDULE => self.schedule(&args).await,
                "list_followups" => Ok(self.list().await),
                CHANGE => self.change(&args).await,
                CANCEL => self.cancel(&args).await,
                "remember_fact" => self.remember(&args).await,
                other => Err(format!(
                    "there is no tool named {other:?}. Available: {}.",
                    own_specs().iter().map(|s| s.name).collect::<Vec<_>>().join(", ")
                )),
            },
        };
        result.unwrap_or_else(ToolResult::error)
    }

    async fn schedule(&self, args: &Map<String, Value>) -> Result<ToolResult, String> {
        let reason = text(args, &["reason", "why"]).unwrap_or_default();
        let message = text(args, &["message", "text", "content"])
            .or_else(|| Some(reason.clone()).filter(|r| !r.is_empty()))
            .ok_or("message is missing: say what to tell the user at that time.")?;
        let new = NewFollowup { kind: kind(args), message, reason, when: self.when(args)? };
        let earlier = self.followups.pending().await;
        let f = self.followups.schedule(new).await.map_err(|e| format!("{e:#}"))?;
        // Asked to move one, models sometimes leave the old one, and the user is reminded twice.
        let old = earlier.iter().find(|old| old.id != f.id && old.same_matter(&f)).map(|old| {
            format!(
                "\nThe earlier one is still set too: {}. If the user wanted it moved, cancel the earlier one now. If they want both, leave it.",
                followup_line(old, &*self.clock)
            )
        });
        let at = long_time(self.clock.local(f.fire_at));
        let label = match f.kind {
            FollowupKind::Reminder => "Reminder set for",
            FollowupKind::CheckIn => "I'll check in on",
        };
        Ok(ToolResult::done(
            format!(
                "Scheduled for {at} ({} from now), id {}. Message: {}{}",
                span(f.fire_at - self.clock.now()),
                short_id(&f.id),
                f.message,
                old.unwrap_or_default()
            ),
            format!("{label} {at}: {}", f.message),
        ))
    }

    fn when(&self, args: &Map<String, Value>) -> Result<When, String> {
        let now = self.clock.now_local().naive_local();
        let minutes = field(args, &["after_minutes", "minutes", "in_minutes"]).map(parse_minutes).transpose();
        let at = text(args, &["at", "at_local", "local_time", "time", "datetime", "date_time", "when"])
            .map(|s| parse_local(&s, now))
            .transpose();
        match (minutes, at) {
            // Some models fill in every field, with 0 for the one that does not apply.
            (Ok(Some(m)), Ok(Some(at))) if m > 0.0 => {
                let gap = (at - now).num_seconds() as f64 / 60.0 - m;
                if gap.abs() > 5.0 {
                    return Err(format!(
                        "after_minutes ({m}) and at ({}) mean different times. Call again with only one of them.",
                        at.format(LOCAL_FORMAT)
                    ));
                }
                Ok(When::AfterMinutes(m))
            }
            (_, Ok(Some(at))) => Ok(When::AtLocal(at.format(LOCAL_FORMAT).to_string())),
            (Ok(Some(m)), _) => Ok(When::AfterMinutes(m)),
            (Err(e), _) | (_, Err(e)) => Err(e),
            (Ok(None), Ok(None)) => {
                Err(NO_TIME.into())
            }
        }
    }

    async fn list(&self) -> ToolResult {
        let list = self.pending_lines().await;
        if list.is_empty() {
            return ToolResult::done("Nothing is scheduled.", "Nothing is scheduled.");
        }
        ToolResult::done(list.clone(), list)
    }

    async fn pending_lines(&self) -> String {
        let mut pending = self.followups.pending().await;
        pending.sort_by_key(|f| f.fire_at);
        pending.iter().map(|f| followup_line(f, &*self.clock)).collect::<Vec<_>>().join("\n")
    }

    async fn cancel(&self, args: &Map<String, Value>) -> Result<ToolResult, String> {
        let f = self.target(args, &["id", "followup_id", "message", "text"]).await?;
        if !self.followups.cancel(&f.id).await.map_err(|e| format!("{e:#}"))? {
            return Err("it is no longer scheduled.".into());
        }
        Ok(ToolResult::done(format!("Cancelled: {}", f.message), format!("Cancelled: {}", f.message)))
    }

    async fn change(&self, args: &Map<String, Value>) -> Result<ToolResult, String> {
        let old = self.target(args, &["id", "followup_id"]).await?;
        let message = text(args, &["message", "text"]);
        let when = match self.when(args) {
            Err(e) if e == NO_TIME && message.is_some() => None,
            when => Some(when?),
        };
        let moved = self.followups.reschedule(&old.id, when, message).await.map_err(|e| format!("{e:#}"))?;
        let f = moved.ok_or("it is no longer scheduled, because it is being said right now.")?;
        let at = long_time(self.clock.local(f.fire_at));
        Ok(ToolResult::done(
            format!(
                "Moved to {at} ({} from now), id {}. Message: {}",
                span(f.fire_at - self.clock.now()),
                short_id(&f.id),
                f.message
            ),
            format!("Moved to {at}: {}", f.message),
        ))
    }

    async fn target(&self, args: &Map<String, Value>, names: &[&str]) -> Result<Followup, String> {
        let wanted = text(args, names).ok_or("id is missing: use an id from the list of follow-ups.")?;
        let pending = self.followups.pending().await;
        if let Some(f) = find_followup(&pending, &wanted) {
            return Ok(f.clone());
        }
        let list = self.pending_lines().await;
        Err(if list.is_empty() {
            "nothing is scheduled, so there is nothing to change or cancel.".into()
        } else {
            format!("no single follow-up matches {wanted:?}. Use one of these ids:\n{list}")
        })
    }

    /// What is wrong with the day of `call`, if the user named another one. Models sometimes
    /// write "Friday" and call the tool for Thursday. Says so once: the day can also stand for
    /// something else. Whoever asks must carry out the call after all if no other one follows.
    pub fn other_day(&self, call: &FunctionCall, input: &str, named: &mut Option<(String, NaiveDate)>) -> Option<String> {
        if !matches!(call.name.trim(), SCHEDULE | CHANGE) {
            return None;
        }
        // "In two hours" has nothing to do with a day.
        let When::AtLocal(at) = self.when(&parse_args(&call.arguments).ok()?).ok()? else { return None };
        let at = NaiveDateTime::parse_from_str(&at, LOCAL_FORMAT).ok()?;
        let date = at.date();
        // "Guests come on Saturday, remind me on the 31st": the date is there too. The 8 of "at 8"
        // is not one.
        let numbers = input.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse::<u32>().ok());
        let of_time = [at.hour(), at.hour() % 12, at.minute()].contains(&date.day());
        if numbers.filter(|n| *n == date.day()).count() > usize::from(of_time) {
            return None;
        }
        let (word, meant) = named.take().filter(|(_, meant)| *meant != date)?;
        let day = |d: NaiveDate| d.format("%A %Y-%m-%d");
        Some(format!(
            "this is for {}, but the user wrote \"{word}\", which is {}. The reminder does NOT exist yet, and you must call \
             the tool again now: with the right day, or, if \"{word}\" was about something else, with exactly the same \
             arguments. Do not answer the user before that.",
            day(date),
            day(meant)
        ))
    }

    async fn remember(&self, args: &Map<String, Value>) -> Result<ToolResult, String> {
        let fact = text(args, &["fact", "text", "content"]).ok_or("fact is missing.")?;
        let category = text(args, &["category"]).unwrap_or_else(|| "other".into());
        match self.memory.remember_at(&fact, &category, self.clock.now()).await {
            Ok(Some(f)) => Ok(ToolResult::done(format!("Saved: {}", f.text), format!("Noted: {}", f.text))),
            Ok(None) => Ok(ToolResult::done("This was already saved.", format!("Noted: {fact}"))),
            Err(e) => {
                eprintln!("[MEMORY] could not save fact: {e:#}");
                Err("the fact could not be saved because memory is unavailable right now.".into())
            }
        }
    }
}

/// Templates parse the arguments of earlier calls, so invalid JSON would fail the next one.
pub fn repair_args(call: &mut FunctionCall) {
    if !matches!(serde_json::from_str(&call.arguments), Ok(Value::Object(_))) {
        call.arguments = "{}".into();
    }
}

/// Make a call that needs an id mean `f`.
pub fn aim_at(call: &mut FunctionCall, f: &Followup) {
    if let Ok(mut args) = parse_args(&call.arguments) {
        args.insert("id".into(), json!(f.id));
        call.arguments = Value::Object(args).to_string();
    }
}

/// Whether `call` is for the same as `sent_back`, a call that `other_day` objected to.
pub fn corrects(call: &FunctionCall, sent_back: &FunctionCall) -> bool {
    let (Ok(new), Ok(old)) = (parse_args(&call.arguments), parse_args(&sent_back.arguments)) else { return false };
    ["id", "message"].iter().any(|key| {
        let of = |args| text(args, &[key]).map(|t| t.trim_end_matches(['.', '!']).to_lowercase());
        of(&new).is_some_and(|value| of(&old) == Some(value))
    })
}

pub fn parse_args(raw: &str) -> Result<Map<String, Value>, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str(raw) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(Value::Null) => Ok(Map::new()),
        // Arguments encoded twice.
        Ok(Value::String(inner)) if inner.trim_start().starts_with('{') => parse_args(&inner),
        _ => Err("the arguments are not a valid JSON object. Call the tool again.".into()),
    }
}

/// First field present under one of `names`, ignoring null and blank values.
pub fn field<'a>(args: &'a Map<String, Value>, names: &[&str]) -> Option<&'a Value> {
    names.iter().filter_map(|n| args.get(*n)).find(|v| match v {
        Value::Null => false,
        Value::String(s) => !matches!(s.trim().to_lowercase().as_str(), "" | "null" | "none"),
        _ => true,
    })
}

pub fn text(args: &Map<String, Value>, names: &[&str]) -> Option<String> {
    field(args, names).and_then(|v| match v {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

fn kind(args: &Map<String, Value>) -> FollowupKind {
    // When unclear, treat it as requested: a missed reminder is worse than a late check-in.
    match text(args, &["kind", "type"]) {
        Some(k) if k.to_lowercase().starts_with("check") => FollowupKind::CheckIn,
        _ => FollowupKind::Reminder,
    }
}

fn parse_minutes(v: &Value) -> Result<f64, String> {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(-?\d+(?:\.\d+)?)\s*([a-z]*)\.?$").expect("static regex"));
    let bad = || format!("after_minutes must be a number of minutes, not {v}.");
    let minutes = match v {
        Value::Number(n) => n.as_f64().ok_or_else(bad)?,
        Value::String(s) => {
            let s = s.trim().to_lowercase();
            let caps = RE.captures(&s).ok_or_else(bad)?;
            let n: f64 = caps[1].parse().map_err(|_| bad())?;
            match &caps[2] {
                "" | "m" | "min" | "mins" | "minute" | "minutes" => n,
                "h" | "hr" | "hrs" | "hour" | "hours" => n * 60.0,
                "d" | "day" | "days" => n * 1440.0,
                _ => return Err(bad()),
            }
        }
        _ => return Err(bad()),
    };
    if minutes.is_finite() { Ok(minutes) } else { Err(bad()) }
}

/// Understands `YYYY-MM-DDTHH:MM` and the variants models produce instead: a space, seconds,
/// a zone suffix, a bare time, "tomorrow 10:00", "5:30 pm".
fn parse_local(raw: &str, now: NaiveDateTime) -> Result<NaiveDateTime, String> {
    static ZONE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(\d:\d\d(?::\d\d(?:\.\d+)?)?)\s*(?:z|utc|[+-]\d\d:?\d\d)$").expect("static regex"));
    static DATE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(\d{4})-(\d{1,2})-(\d{1,2})").expect("static regex"));
    static TIME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(\d{1,2}):(\d{2})(?::\d{2}(?:\.\d+)?)?\s*(am|pm)?|(\d{1,2})\s*(am|pm)").expect("static regex")
    });
    let bad = |why: &str| format!("at is {raw:?}: {why}. Use local time as YYYY-MM-DDTHH:MM.");

    // The user only ever means their own clock, so a zone suffix is noise.
    let s = raw.trim().to_lowercase();
    let mut s = ZONE.replace(&s, "$1").into_owned();

    let mut date = None;
    if let Some(c) = DATE.captures(&s.clone()) {
        let part = |i: usize| c[i].parse::<u32>().unwrap_or(0);
        date = Some(
            NaiveDate::from_ymd_opt(part(1) as i32, part(2), part(3)).ok_or_else(|| bad("that date does not exist"))?,
        );
        s = s.replacen(&c[0], " ", 1);
    }
    for (word, days) in [("tomorrow", 1), ("today", 0), ("tonight", 0)] {
        if date.is_none() && s.contains(word) {
            date = Some(now.date() + Duration::days(days));
            s = s.replacen(word, " ", 1);
        }
    }

    let c = TIME.captures(&s).ok_or_else(|| bad("the time of day is missing"))?;
    let num = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
    let half = c.get(3).or(c.get(5)).map(|m| m.as_str());
    let hour = match (num(1).or(num(4)).unwrap_or(99), half) {
        (12, Some("am")) => 0,
        (h, Some("pm")) if h < 12 => h + 12,
        (h, _) => h,
    };
    let time = NaiveTime::from_hms_opt(hour, num(2).unwrap_or(0), 0).ok_or_else(|| bad("that time does not exist"))?;

    // Anything left over, such as "friday", would silently be ignored otherwise.
    let rest = s.replacen(&c[0], " ", 1);
    if rest.split(|ch: char| !ch.is_alphanumeric()).any(|w| !matches!(w, "" | "t" | "at" | "on" | "local" | "time")) {
        return Err(bad("it is not in the expected format"));
    }
    Ok(match date {
        Some(d) => d.and_time(time),
        None if now.date().and_time(time) > now => now.date().and_time(time),
        None => (now.date() + Duration::days(1)).and_time(time),
    })
}

/// By id, by unique id prefix, by an id with one or two wrong characters (small models garble
/// them), then by unique text match.
fn find_followup<'a>(pending: &'a [Followup], wanted: &str) -> Option<&'a Followup> {
    let wanted = wanted.trim().trim_start_matches("id ").trim_matches(|c| "[]\"'`".contains(c)).to_lowercase();
    fn only<'a>(mut it: impl Iterator<Item = &'a Followup>) -> Option<&'a Followup> {
        it.next().filter(|_| it.next().is_none())
    }
    pending
        .iter()
        .find(|f| f.id.to_lowercase() == wanted)
        .or_else(|| (wanted.len() >= 4).then(|| only(pending.iter().filter(|f| f.id.to_lowercase().starts_with(&wanted))))?)
        .or_else(|| {
            only(pending.iter().filter(|f| {
                let id = short_id(&f.id).to_lowercase();
                let wrong = id.chars().zip(wanted.chars()).filter(|(a, b)| a != b).count();
                id.chars().count() == wanted.chars().count() && wrong <= 2
            }))
        })
        .or_else(|| {
            (wanted.chars().count() >= 4).then(|| {
                only(pending.iter().filter(|f| {
                    let m = f.message.to_lowercase();
                    m.contains(&wanted) || wanted.contains(&m)
                }))
            })?
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Result<String, String> {
        let now = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap().and_hms_opt(14, 5, 0).unwrap();
        parse_local(s, now).map(|t| t.format(LOCAL_FORMAT).to_string())
    }

    #[test]
    fn local_times_are_understood_in_the_forms_models_use() {
        for (input, want) in [
            ("2026-12-29T10:00", "2026-12-29T10:00"),
            ("2026-12-29 10:00:00", "2026-12-29T10:00"),
            ("2026-12-29T10:00:00Z", "2026-12-29T10:00"),
            ("2026-12-29T10:00:00.000+02:00", "2026-12-29T10:00"),
            ("17:30", "2026-12-28T17:30"),
            ("09:15", "2026-12-29T09:15"),
            ("tomorrow at 10:00", "2026-12-29T10:00"),
            ("today 5:30 PM", "2026-12-28T17:30"),
            ("2026-12-29 12:10 am", "2026-12-29T00:10"),
            ("8pm", "2026-12-28T20:00"),
        ] {
            assert_eq!(at(input).as_deref(), Ok(want), "{input}");
        }
        for input in ["2026-12-29", "friday 10:00", "2026-02-30T10:00", "25:00", "soon", "29.12.2026 10:00"] {
            let err = at(input).unwrap_err();
            assert!(err.contains("YYYY-MM-DDTHH:MM"), "{input}: {err}");
        }
    }

    #[test]
    fn minutes_may_be_text() {
        for (v, want) in [(json!(20), 20.0), (json!("20"), 20.0), (json!("20 minutes"), 20.0), (json!("1.5h"), 90.0)] {
            assert_eq!(parse_minutes(&v), Ok(want));
        }
        for v in [json!("soon"), json!([1]), json!("5 fortnights")] {
            assert!(parse_minutes(&v).is_err(), "{v}");
        }
    }
}
