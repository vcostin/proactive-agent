//! The durable follow-up queue: one JSON file next to `config.json`.
//!
//! The file keeps its old name and the old item format still reads, so follow-ups
//! scheduled by earlier versions carry over.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::clock::{now_line, resolve, Clock};
use super::policy::HelloLog;
use super::{Followup, FollowupKind, NewFollowup, When};
use crate::memory::StoredTurn;

const FILE_NAME: &str = "deferred_queue.json";
const MAX_PENDING: usize = 100;
const MAX_MESSAGE_CHARS: usize = 1000;
const MAX_REASON_CHARS: usize = 500;
/// Two reminders with the same words closer than this are one reminder said twice.
const SAME_REMINDER: Duration = Duration::minutes(2);

/// A message on its way to the user. Kept in the file so that a crash can be picked up.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Delivery {
    pub ids: Vec<String>,
    pub since: DateTime<Utc>,
    /// Set once the message is written and in the chat history.
    #[serde(default)]
    pub turn: Option<StoredTurn>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct DayCount {
    day: NaiveDate,
    count: u32,
}

#[derive(Debug, Clone, Default, Serialize)]
struct Data {
    pending: Vec<Followup>,
    delivery: Option<Delivery>,
    check_ins: DayCount,
    last_check_in: Option<DateTime<Utc>>,
    hello: HelloLog,
    background_notice_shown: bool,
}

struct State {
    data: Data,
    /// Why the file must not be written, when it could not be read or moved aside.
    locked: Option<String>,
}

pub struct Book {
    path: PathBuf,
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
}

impl Book {
    /// Open the queue in `config_dir`. Always succeeds; the second value describes what
    /// was wrong with the file, if anything.
    pub fn open(config_dir: &Path, clock: Arc<dyn Clock>) -> (Self, Option<String>) {
        let path = config_dir.join(FILE_NAME);
        let (data, trouble) = match std::fs::read(&path) {
            Ok(bytes) => read_data(&bytes, clock.now()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Data::default(), None),
            Err(e) => (Data::default(), Some(format!("it could not be read ({})", e.kind()))),
        };
        let mut state = State { data, locked: None };
        let trouble = trouble.map(|what| {
            let aside = path.with_extension(format!("json.damaged-{}", clock.now().format("%Y%m%dT%H%M%S%3f")));
            match std::fs::rename(&path, &aside) {
                Ok(()) => {
                    // Put back what could be saved.
                    if let Err(e) = save(&path, &state.data) {
                        eprintln!("[PROACTIVITY] could not rewrite the follow-up file: {e:#}");
                    }
                    format!("The follow-up file was damaged: {what}. The original was kept as {}.", aside.display())
                }
                Err(e) => {
                    let msg = format!(
                        "The follow-up file {} is damaged ({what}) and could not be moved aside ({}).",
                        path.display(),
                        e.kind()
                    );
                    state.locked = Some(msg.clone());
                    msg
                }
            }
        });
        (Self { path, clock, state: Mutex::new(state) }, trouble)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Change the queue on disk first; nothing changes when it cannot be saved.
    fn change<T>(&self, f: impl FnOnce(&mut Data) -> Result<T>) -> Result<T> {
        let mut state = self.state();
        if let Some(why) = &state.locked {
            bail!("Follow-ups cannot be saved right now, so tell the user this was not scheduled. {why}");
        }
        let mut next = state.data.clone();
        let out = f(&mut next)?;
        save(&self.path, &next)
            .context("The follow-up list could not be saved, so tell the user that nothing was changed")?;
        state.data = next;
        Ok(out)
    }

    /// For delivery: a full disk must not stop a reminder, so the change always counts
    /// for this run. An error means a restart may repeat it.
    fn change_anyway(&self, f: impl FnOnce(&mut Data)) -> Result<()> {
        let mut state = self.state();
        f(&mut state.data);
        if let Some(why) = &state.locked {
            bail!("{why}");
        }
        save(&self.path, &state.data)
    }

    fn checked(&self, message: &str) -> Result<String> {
        let message = message.trim();
        if message.is_empty() {
            bail!("The message is empty. Write what to say to the user when the time comes. {}", now_line(&*self.clock));
        }
        if message.chars().count() > MAX_MESSAGE_CHARS {
            bail!(
                "The message is too long. Keep it under {MAX_MESSAGE_CHARS} characters, one or two \
                 sentences are best. {}",
                now_line(&*self.clock)
            );
        }
        Ok(message.to_string())
    }

    pub fn schedule(&self, new: NewFollowup) -> Result<Followup> {
        let message = self.checked(&new.message)?;
        let fire_at = resolve(&*self.clock, &new.when)?;
        let new = Followup {
            id: Uuid::new_v4().to_string(),
            kind: new.kind,
            message,
            reason: new.reason.trim().chars().take(MAX_REASON_CHARS).collect(),
            fire_at,
            created_at: self.clock.now(),
        };
        self.change(|data| {
            let busy = data.in_delivery();
            if let Some(old) = data.pending.iter_mut().find(|f| !busy.contains(&f.id) && same_thing(f, &new)) {
                let merged = merge(old, new);
                *old = merged.clone();
                return Ok(merged);
            }
            if data.pending.len() >= MAX_PENDING {
                bail!(
                    "There are already {MAX_PENDING} follow-ups waiting. Cancel one that is no longer \
                     needed first. {}",
                    now_line(&*self.clock)
                );
            }
            data.pending.push(new.clone());
            Ok(new)
        })
    }

    /// Follow-ups that have not started to go out, soonest first.
    pub fn pending(&self) -> Vec<Followup> {
        let state = self.state();
        let busy = state.data.in_delivery();
        let mut list: Vec<_> = state.data.pending.iter().filter(|f| !busy.contains(&f.id)).cloned().collect();
        list.sort_by_key(|f| f.fire_at);
        list
    }

    /// False when there is no such follow-up, or it is already being said.
    pub fn cancel(&self, id: &str) -> Result<bool> {
        if !self.pending().iter().any(|f| f.id == id) {
            return Ok(false);
        }
        self.change(|data| {
            let before = data.pending.len();
            if !data.in_delivery().contains(&id.to_string()) {
                data.pending.retain(|f| f.id != id);
            }
            Ok(data.pending.len() < before)
        })
    }

    /// Another time or text for the same follow-up. Not cancelling and scheduling: what is
    /// scheduled is merged with one like it, which would be the one that is cancelled.
    pub fn reschedule(&self, id: &str, when: Option<When>, message: Option<String>) -> Result<Option<Followup>> {
        let fire_at = when.map(|when| resolve(&*self.clock, &when)).transpose()?;
        let message = message.map(|m| self.checked(&m)).transpose()?;
        if !self.pending().iter().any(|f| f.id == id) {
            return Ok(None);
        }
        self.change(|data| {
            let busy = data.in_delivery();
            let Some(f) = data.pending.iter_mut().find(|f| f.id == id && !busy.contains(&f.id)) else { return Ok(None) };
            f.fire_at = fire_at.unwrap_or(f.fire_at);
            f.message = message.unwrap_or_else(|| f.message.clone());
            Ok(Some(f.clone()))
        })
    }

    // ── Delivery ─────────────────────────────────────────────────────────────

    pub fn delivery(&self) -> Option<Delivery> {
        self.state().data.delivery.clone()
    }

    /// The follow-ups a delivery is about, also while `pending` hides them.
    pub fn being_delivered(&self) -> Vec<Followup> {
        let state = self.state();
        let ids = state.data.in_delivery();
        state.data.pending.iter().filter(|f| ids.contains(&f.id)).cloned().collect()
    }

    pub fn begin(&self, ids: Vec<String>) -> Result<()> {
        let since = self.clock.now();
        self.change_anyway(|d| d.delivery = Some(Delivery { ids, since, turn: None }))
    }

    pub fn written(&self, turn: StoredTurn) -> Result<()> {
        self.change_anyway(|d| {
            if let Some(delivery) = &mut d.delivery {
                delivery.turn = Some(turn);
            }
        })
    }

    /// The message reached the user: forget its follow-ups.
    pub fn finish(&self, counts_as_check_in: bool) -> Result<()> {
        let (now, today) = (self.clock.now(), self.today());
        self.change_anyway(|d| {
            let done = d.in_delivery();
            d.pending.retain(|f| !done.contains(&f.id));
            d.delivery = None;
            if counts_as_check_in {
                d.check_ins.add(today);
                d.last_check_in = Some(now);
            }
        })
    }

    pub fn count_check_in(&self) -> Result<()> {
        let (now, today) = (self.clock.now(), self.today());
        self.change_anyway(|d| {
            d.check_ins.add(today);
            d.last_check_in = Some(now);
        })
    }

    pub fn last_check_in(&self) -> Option<DateTime<Utc>> {
        self.state().data.last_check_in
    }

    pub fn hello(&self) -> HelloLog {
        self.state().data.hello.clone()
    }

    pub fn set_hello(&self, log: HelloLog) -> Result<()> {
        self.change_anyway(|d| d.hello = log)
    }

    pub fn check_ins_today(&self) -> u32 {
        let today = self.today();
        let state = self.state();
        if state.data.check_ins.day == today { state.data.check_ins.count } else { 0 }
    }

    /// Drop check-ins that were held back past `cutoff`. Reminders are never dropped.
    pub fn drop_check_ins_before(&self, cutoff: DateTime<Utc>) -> usize {
        let stale = |f: &Followup| f.kind == FollowupKind::CheckIn && f.fire_at < cutoff;
        let n = self.pending().iter().filter(|f| stale(f)).count();
        if n > 0 {
            let _ = self.change_anyway(|d| {
                let busy = d.in_delivery();
                d.pending.retain(|f| busy.contains(&f.id) || !stale(f));
            });
        }
        n
    }

    pub fn background_notice_shown(&self) -> bool {
        self.state().data.background_notice_shown
    }

    pub fn set_background_notice_shown(&self) -> Result<()> {
        self.change_anyway(|d| d.background_notice_shown = true)
    }

    fn today(&self) -> NaiveDate {
        self.clock.to_local(self.clock.now()).date()
    }
}

impl Data {
    fn in_delivery(&self) -> Vec<String> {
        self.delivery.as_ref().map(|d| d.ids.clone()).unwrap_or_default()
    }
}

impl DayCount {
    fn add(&mut self, today: NaiveDate) {
        if self.day != today {
            *self = DayCount { day: today, count: 0 };
        }
        self.count += 1;
    }
}

// ── Merging ──────────────────────────────────────────────────────────────────

/// Losing a reminder is worse than hearing it twice, so reminders merge only when they
/// say the same words at the same time. The agent's own check-ins merge generously.
fn same_thing(a: &Followup, b: &Followup) -> bool {
    let (wa, wb) = (words(&a.message), words(&b.message));
    if a.kind == FollowupKind::CheckIn && b.kind == FollowupKind::CheckIn {
        let shared = wa.iter().filter(|w| wb.contains(w)).count();
        let total = wa.len() + wb.iter().filter(|w| !wa.contains(w)).count();
        return shared * 4 >= total * 3;
    }
    wa == wb && (a.fire_at - b.fire_at).abs() < SAME_REMINDER
}

fn merge(old: &Followup, new: Followup) -> Followup {
    if old.kind == FollowupKind::Reminder && new.kind == FollowupKind::CheckIn {
        return old.clone();
    }
    Followup { id: old.id.clone(), created_at: old.created_at, ..new }
}

/// Lowercase words without the ones that carry no meaning in a reminder.
fn words(text: &str) -> Vec<String> {
    const FILLER: [&str; 13] =
        ["a", "an", "the", "to", "your", "my", "please", "remember", "reminder", "remind", "you", "me", "time"];
    let all: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let kept: Vec<String> = all.iter().filter(|w| !FILLER.contains(&w.as_str())).cloned().collect();
    match (kept.is_empty(), all.is_empty()) {
        (false, _) => kept,
        (true, false) => all,
        (true, true) => vec![text.trim().to_string()], // only symbols, such as an emoji
    }
}

// ── File ─────────────────────────────────────────────────────────────────────

/// One item, in today's format or the old `{id, message, trigger, fire_at}`.
#[derive(Deserialize)]
struct Item {
    #[serde(default)]
    id: String,
    #[serde(default = "reminder")]
    kind: FollowupKind,
    message: String,
    #[serde(default, alias = "trigger")]
    reason: String,
    fire_at: DateTime<Utc>,
    created_at: Option<DateTime<Utc>>,
}

/// Old items did not say who wanted them, so make sure they are delivered.
fn reminder() -> FollowupKind {
    FollowupKind::Reminder
}

/// Read as much as possible. The second value says what was lost.
fn read_data(bytes: &[u8], now: DateTime<Utc>) -> (Data, Option<String>) {
    let mut data = Data::default();
    let Ok(Value::Object(mut file)) = serde_json::from_slice::<Value>(bytes) else {
        return (data, Some("it is not valid JSON".into()));
    };
    let mut trouble = None;
    match file.remove("pending") {
        Some(Value::Array(items)) => {
            let total = items.len();
            for item in items {
                let Ok(item) = serde_json::from_value::<Item>(item) else { continue };
                let taken = item.id.is_empty() || data.pending.iter().any(|f| f.id == item.id);
                data.pending.push(Followup {
                    id: if taken { Uuid::new_v4().to_string() } else { item.id },
                    kind: item.kind,
                    message: item.message,
                    reason: item.reason,
                    fire_at: item.fire_at,
                    created_at: item.created_at.unwrap_or(now),
                });
            }
            let lost = total - data.pending.len();
            if lost > 0 {
                trouble = Some(format!("{lost} of {total} follow-ups could not be read"));
            }
        }
        _ => trouble = Some("it has no list of follow-ups".into()),
    }
    let mut field = |name: &str| file.remove(name).unwrap_or_default();
    data.delivery = serde_json::from_value(field("delivery")).unwrap_or_default();
    data.check_ins = serde_json::from_value(field("check_ins")).unwrap_or_default();
    // Not there in files from before the daily hello.
    data.last_check_in = serde_json::from_value(field("last_check_in")).unwrap_or_default();
    data.hello = serde_json::from_value(field("hello")).unwrap_or_default();
    data.background_notice_shown = field("background_notice_shown").as_bool().unwrap_or(false);
    (data, trouble)
}

/// Write to a temporary file and rename, so a crash leaves either the old or new list.
fn save(path: &Path, data: &Data) -> Result<()> {
    let dir = path.parent().context("the follow-up file has no directory")?;
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension("json.tmp");
    let write = || -> Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(data)?)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    // Make the rename itself survive a power cut.
    #[cfg(unix)]
    let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::super::clock::fake::FakeClock;
    use super::*;
    use chrono_tz::Europe::Bucharest;

    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("pa-proactivity-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        pub fn queue(&self) -> PathBuf {
            self.0.join("deferred_queue.json") // the name earlier versions used
        }
        pub fn set_aside(&self) -> Vec<PathBuf> {
            let all = std::fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().path());
            all.filter(|p| p.to_string_lossy().contains("damaged")).collect()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub fn new(kind: FollowupKind, message: &str, minutes: f64) -> NewFollowup {
        NewFollowup { kind, message: message.into(), reason: "why".into(), when: When::AfterMinutes(minutes) }
    }

    fn clock() -> Arc<FakeClock> {
        Arc::new(FakeClock::at(Bucharest, "2026-12-28T12:00"))
    }

    fn open(dir: &TempDir) -> Book {
        let (book, trouble) = Book::open(&dir.0, clock());
        assert_eq!(trouble, None);
        book
    }

    use FollowupKind::{CheckIn, Reminder};

    #[tokio::test]
    async fn follow_ups_survive_a_restart() {
        let dir = TempDir::new();
        assert!(open(&dir).pending().is_empty(), "a missing file is an empty list");
        let book = open(&dir);
        let late = book.schedule(new(Reminder, "Second", 60.0)).unwrap();
        let soon = book.schedule(new(CheckIn, "First", 5.0)).unwrap();
        assert_eq!(open(&dir).pending(), [soon, late]);
    }

    #[tokio::test]
    async fn cancelling_is_durable() {
        let dir = TempDir::new();
        let book = open(&dir);
        let keep = book.schedule(new(Reminder, "Keep", 5.0)).unwrap();
        let gone = book.schedule(new(Reminder, "Drop", 5.0)).unwrap();
        assert!(book.cancel(&gone.id).unwrap());
        assert!(!book.cancel(&gone.id).unwrap());
        assert_eq!(open(&dir).pending(), [keep]);
    }

    /// Scheduling merges what is alike, so moving something must not go through it.
    #[tokio::test]
    async fn a_follow_up_is_moved_in_place() {
        let dir = TempDir::new();
        let book = open(&dir);
        let bank = book.schedule(new(Reminder, "Call the bank", 60.0)).unwrap();
        let exam = book.schedule(new(CheckIn, "How was the exam?", 120.0)).unwrap();
        let now = book.clock.now();
        for (old, minutes) in [(&bank, 61), (&bank, 300), (&exam, 240)] {
            let moved = book.reschedule(&old.id, Some(When::AfterMinutes(minutes as f64)), None).unwrap().unwrap();
            assert_eq!((moved.fire_at - now).num_minutes(), minutes);
            assert_eq!((&moved.id, &moved.message), (&old.id, &old.message));
            assert_eq!(book.pending().len(), 2);
        }
        let named = book.reschedule(&bank.id, None, Some(" Call Ana ".into())).unwrap().unwrap();
        assert_eq!((named.message.as_str(), (named.fire_at - now).num_minutes()), ("Call Ana", 300));
        // Nothing changes when it cannot be done.
        let before = book.pending();
        assert!(book.reschedule(&bank.id, Some(When::AtLocal("2026-12-28T10:00".into())), None).is_err());
        assert!(book.reschedule(&bank.id, None, Some("  ".into())).is_err());
        assert!(book.reschedule("nonsense", Some(When::AfterMinutes(5.0)), None).unwrap().is_none());
        assert_eq!(open(&dir).pending(), before);
        book.begin(vec![exam.id.clone()]).unwrap();
        assert!(book.reschedule(&exam.id, Some(When::AfterMinutes(5.0)), None).unwrap().is_none(), "it is being said");
    }

    #[tokio::test]
    async fn the_same_reminder_said_twice_is_kept_once() {
        let dir = TempDir::new();
        let book = open(&dir);
        let first = book.schedule(new(Reminder, "Time to call your mom!", 60.0)).unwrap();
        let again = book.schedule(new(Reminder, "Call mom", 61.0)).unwrap();
        assert_eq!(first.id, again.id);
        assert_eq!(book.pending(), [again]);
    }

    #[tokio::test]
    async fn different_reminders_are_never_merged() {
        let dir = TempDir::new();
        let book = open(&dir);
        book.schedule(new(Reminder, "Take the pill", 60.0)).unwrap();
        book.schedule(new(Reminder, "Take the pill", 600.0)).unwrap();
        book.schedule(new(Reminder, "Call Anna about the budget", 60.0)).unwrap();
        book.schedule(new(Reminder, "Call Maria about the budget", 60.0)).unwrap();
        assert_eq!(book.pending().len(), 4);
    }

    #[tokio::test]
    async fn check_ins_on_one_topic_replace_each_other() {
        let dir = TempDir::new();
        let book = open(&dir);
        book.schedule(new(CheckIn, "How did the interview go?", 60.0)).unwrap();
        let newer = book.schedule(new(CheckIn, "So how did the interview go?", 1440.0)).unwrap();
        book.schedule(new(CheckIn, "Is the report finished?", 60.0)).unwrap();
        assert_eq!(book.pending().len(), 2);
        assert!(book.pending().contains(&newer));
    }

    #[tokio::test]
    async fn bad_requests_are_refused_and_change_nothing() {
        let dir = TempDir::new();
        let book = open(&dir);
        for text in ["", "  \n ", &"x".repeat(1001)] {
            let e = book.schedule(new(Reminder, text, 5.0)).unwrap_err().to_string();
            assert!(e.contains("2026-12-28T12:00"), "{e}");
        }
        for i in 0..MAX_PENDING {
            book.schedule(new(Reminder, &format!("Item {i}"), 5.0)).unwrap();
        }
        assert!(book.schedule(new(Reminder, "One more", 5.0)).is_err());
        assert_eq!(open(&dir).pending().len(), MAX_PENDING);
    }

    #[tokio::test]
    async fn the_old_file_format_still_reads() {
        let dir = TempDir::new();
        let old = r#"{"pending":[{"id":"a1","message":"Did you finish that report?",
            "trigger":"follow_up","fire_at":"2026-12-28T15:00:00.123456789Z"}]}"#;
        std::fs::write(dir.queue(), old).unwrap();
        let got = open(&dir).pending();
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].id.as_str(), got[0].reason.as_str()), ("a1", "follow_up"));
        assert_eq!(got[0].kind, Reminder);
        assert!(dir.set_aside().is_empty());
    }

    #[tokio::test]
    async fn files_of_the_version_before_the_daily_hello_go_both_ways() {
        use super::super::policy::{InForce, LastHello};
        let dir = TempDir::new();
        let before = r#"{"pending":[],"delivery":null,"check_ins":{"day":"2026-12-28","count":2},"background_notice_shown":true}"#;
        std::fs::write(dir.queue(), before).unwrap();
        let book = open(&dir);
        assert_eq!((book.check_ins_today(), book.hello(), book.last_check_in()), (2, HelloLog::default(), None));

        let now = clock().now();
        let log = HelloLog {
            in_force: Some(InForce { hour: "19:30:00".parse().unwrap(), since: now }),
            last: Some(LastHello { day: now.date_naive(), at: now, unanswered: 3 }),
            begun: Some(now),
        };
        book.set_hello(log.clone()).unwrap();
        book.count_check_in().unwrap();
        assert_eq!((open(&dir).hello(), open(&dir).last_check_in()), (log, book.last_check_in()));
        // That version reads these four by name and leaves the others alone.
        let written: Value = serde_json::from_slice(&std::fs::read(dir.queue()).unwrap()).unwrap();
        assert_eq!(written["check_ins"], serde_json::json!({"day": "2026-12-28", "count": 3}));
        assert!(written["pending"].is_array() && written["delivery"].is_null() && written["background_notice_shown"] == true);

        // Unreadable, it costs nothing else.
        std::fs::write(dir.queue(), r#"{"pending":[],"hello":{"last":5},"check_ins":{"day":"2026-12-28","count":1}}"#).unwrap();
        assert_eq!((open(&dir).hello(), open(&dir).check_ins_today()), (HelloLog::default(), 1));
    }

    #[tokio::test]
    async fn a_corrupt_file_is_kept_and_reported() {
        let dir = TempDir::new();
        std::fs::write(dir.queue(), "{\"pending\": [{\"id\"").unwrap();
        let (book, trouble) = Book::open(&dir.0, clock());
        assert!(trouble.unwrap().contains("damaged"));
        assert_eq!(std::fs::read_to_string(&dir.set_aside()[0]).unwrap(), "{\"pending\": [{\"id\"");
        book.schedule(new(Reminder, "Still works", 5.0)).unwrap();
        assert_eq!(open(&dir).pending().len(), 1);
    }

    #[tokio::test]
    async fn one_bad_item_does_not_take_the_others_with_it() {
        let dir = TempDir::new();
        let mixed = r#"{"pending":[{"id":"ok","message":"Good","trigger":"t","fire_at":"2026-12-28T15:00:00Z"},
            {"id":"bad","message":"No time"}]}"#;
        std::fs::write(dir.queue(), mixed).unwrap();
        let (book, trouble) = Book::open(&dir.0, clock());
        assert!(trouble.unwrap().contains("1 of 2"));
        assert_eq!(book.pending()[0].id, "ok");
        assert_eq!(std::fs::read_to_string(&dir.set_aside()[0]).unwrap(), mixed);
        assert_eq!(open(&dir).pending().len(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_file_that_cannot_be_moved_aside_is_never_overwritten() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new();
        std::fs::write(dir.queue(), "garbage").unwrap();
        std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o555)).unwrap();
        let (book, trouble) = Book::open(&dir.0, clock());
        std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(trouble.is_some());
        assert!(book.schedule(new(Reminder, "Lost?", 5.0)).is_err(), "must not promise a reminder");
        assert_eq!(std::fs::read_to_string(dir.queue()).unwrap(), "garbage");
    }
}
