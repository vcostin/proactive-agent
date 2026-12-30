//! Decides when to speak and gets the message to the user.
//!
//! One task sleeps until the next moment something could be due. Each delivery is
//! written down in steps: (1) these follow-ups are going out, (2) this chat turn was
//! written for them, (3) it reached the user, so forget them. After a crash the engine
//! continues from the last step: it finds the chat turn if there is one and shows that
//! same turn again (same id), and only writes a new message if there is none. So a
//! message is never lost, at worst it is announced twice.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use anyhow::{bail, Result};
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use tokio::sync::{watch, Notify};
use tokio::time::{timeout, timeout_at, Instant};
use uuid::Uuid;

use super::book::{Book, Delivery};
use super::clock::{local_or_later, Clock};
use super::policy::{
    apart_from_hello, check_in_gate, daily_hello, idle_check_in, Gate, HelloLog, HelloSituation, LastHello, Situation,
    Verdict, APART,
};
use super::{Followup, FollowupBook, FollowupKind, NewFollowup, Occasion, SpeakUp, When};
use crate::config::ProactivityConfig;
use crate::memory::{MemoryStore, NewTurn, Role, StoredTurn};
use crate::SharedConfig;

/// How long the model may take before a reminder goes out in its own words.
const MODEL_PATIENCE: StdDuration = StdDuration::from_secs(20);
/// The daily hello has a longer form to fill in, and nobody is waiting for it.
const HELLO_PATIENCE: StdDuration = StdDuration::from_secs(60);
/// A reminder due this soon goes before the daily hello.
const REMINDER_FIRST: Duration = Duration::minutes(2);
/// How far back to look for a conversation that is still going on, and for the user's last word.
const EVENING_TURNS: usize = 200;
/// How long to wait for the UI before using a desktop notification alone.
const UI_PATIENCE: StdDuration = StdDuration::from_secs(20);
const NOTIFY_PATIENCE: StdDuration = StdDuration::from_secs(5);
/// Try again when a message could not be shown at all, or a check-in must wait for a reply.
const RETRY: Duration = Duration::seconds(30);
/// A check-in held back longer than this has lost its point.
const CHECK_IN_EXPIRES: Duration = Duration::days(7);
/// Say when it was due if a reminder is later than this.
const LATE: Duration = Duration::minutes(10);

/// The chat history, as far as proactivity needs it.
#[async_trait]
pub trait History: Send + Sync {
    /// Latest turns, oldest first.
    fn recent(&self, limit: usize) -> Vec<StoredTurn>;
    async fn record(&self, turn: NewTurn) -> Result<StoredTurn>;
}

#[async_trait]
impl History for MemoryStore {
    fn recent(&self, limit: usize) -> Vec<StoredTurn> {
        self.recent_turns(limit).unwrap_or_default()
    }
    async fn record(&self, turn: NewTurn) -> Result<StoredTurn> {
        self.record_turn(turn).await
    }
}

pub struct Notice {
    pub title: String,
    pub body: String,
    /// Stay on screen until dismissed.
    pub keep: bool,
    pub offer_quit: bool,
}

/// The app around the engine: chat window, desktop, voice.
#[async_trait]
pub trait Surroundings: Send + Sync {
    /// Append the turn to the chat. False when it could not be handed to the UI.
    fn show_in_chat(&self, turn: &StoredTurn) -> bool;
    fn user_is_looking(&self) -> bool;
    /// A reply is being written or the microphone is on.
    fn busy(&self) -> bool;
    /// False when the desktop did not accept it.
    async fn notify(&self, notice: Notice) -> bool;
    fn followups_changed(&self);
    /// Must not contain message text.
    fn log(&self, line: &str);
}

#[derive(Clone)]
struct Voice {
    speaker: Arc<dyn SpeakUp>,
    history: Arc<dyn History>,
}

pub struct Proactivity {
    book: Book,
    clock: Arc<dyn Clock>,
    config: SharedConfig,
    around: Arc<dyn Surroundings>,
    voice: watch::Sender<Option<Voice>>,
    ui_ready: AtomicBool,
    fire_now: Mutex<HashSet<String>>,
    wake: Notify,
}

/// What the engine remembers between steps but not across restarts.
struct Session {
    started: Instant,
    running_since: DateTime<Utc>,
    last_silence: Option<DateTime<Utc>>,
    last_idle: Option<DateTime<Utc>>,
    /// Last time nothing came of the daily hello.
    last_hello_try: Option<DateTime<Utc>>,
    /// Announced on the desktop before the UI was there.
    not_in_chat: Vec<StoredTurn>,
}

impl Proactivity {
    pub fn new(
        book: Book,
        clock: Arc<dyn Clock>,
        config: SharedConfig,
        around: Arc<dyn Surroundings>,
    ) -> Arc<Self> {
        Arc::new(Self {
            book,
            clock,
            config,
            around,
            voice: watch::Sender::new(None),
            ui_ready: AtomicBool::new(false),
            fire_now: Mutex::default(),
            wake: Notify::new(),
        })
    }

    /// Supply the model side. Until then due messages go out in their own words.
    pub fn connect(&self, speaker: Arc<dyn SpeakUp>, history: Arc<dyn History>) {
        self.voice.send_replace(Some(Voice { speaker, history }));
        self.wake.notify_one();
    }

    /// The UI is listening for `proactive_message`.
    pub fn ui_ready(&self) {
        self.ui_ready.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    /// Something the timing depends on changed: settings, or the user said something.
    pub fn reconsider(&self) {
        self.wake.notify_one();
    }

    /// Deliver a pending follow-up right away, whatever its time and the quiet hours.
    pub fn fire_now(&self, id: &str) -> Result<()> {
        if !self.book.pending().iter().any(|f| f.id == id) {
            bail!("That follow-up is no longer pending.");
        }
        self.fire_now.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string());
        self.wake.notify_one();
        Ok(())
    }

    pub fn book(&self) -> &Book {
        &self.book
    }

    /// Runs for as long as the app does.
    pub async fn run(self: Arc<Self>) {
        let mut session = Session {
            started: Instant::now(),
            running_since: self.clock.now(),
            last_silence: None,
            last_idle: None,
            last_hello_try: None,
            not_in_chat: Vec::new(),
        };
        loop {
            match self.step(&mut session).await {
                Some(at) => tokio::select! {
                    _ = self.clock.sleep_until(at) => {}
                    _ = self.wake.notified() => {}
                },
                None => self.wake.notified().await,
            }
        }
    }

    /// Do everything that is due. Returns when to look again, `None` for "when woken".
    async fn step(&self, session: &mut Session) -> Option<DateTime<Utc>> {
        loop {
            let now = self.clock.now();
            let settings = self.config.read().await.proactivity.clone();
            let ui = self.ui_ready.load(Ordering::SeqCst);
            if ui {
                session.not_in_chat.drain(..).for_each(|t| {
                    self.around.show_in_chat(&t);
                });
            }
            let dropped = self.book.drop_check_ins_before(now - CHECK_IN_EXPIRES);
            if dropped > 0 {
                self.around.log(&format!("dropped {dropped} check-ins that waited over a week"));
                self.around.followups_changed();
            }

            self.settle_hello(now, ui, &settings, session).await;

            let gate = check_in_gate(self.clock.to_local(now), self.book.check_ins_today(), &settings);
            let busy = self.around.busy();
            let pending = self.book.pending();
            let batch = self.due(&pending, now, gate == Gate::Open && !busy);
            let unfinished = self.book.delivery();

            if unfinished.is_some() || !batch.is_empty() {
                if !ui {
                    let left = UI_PATIENCE.saturating_sub(session.started.elapsed());
                    if !left.is_zero() {
                        return Some(now + Duration::from_std(left).unwrap_or(RETRY));
                    }
                    if !settings.desktop_notifications {
                        return None;
                    }
                }
                if self.deliver(unfinished, batch, &settings, ui, session).await {
                    continue;
                }
                return Some(self.clock.now() + RETRY);
            }

            let next_reminder =
                pending.iter().filter(|f| f.kind == FollowupKind::Reminder).map(|f| f.fire_at).min();
            let next_check_in = pending
                .iter()
                .filter(|f| f.kind == FollowupKind::CheckIn)
                .filter_map(|f| match gate {
                    _ if f.fire_at > now => Some(f.fire_at),
                    Gate::Until(t) => Some(local_or_later(&*self.clock, t)),
                    Gate::Open => Some(now + RETRY),
                    Gate::Off => None,
                })
                .min();
            let hello = self.hello_verdict(now, busy, ui, &pending, session, &settings);
            if hello == Verdict::Speak {
                self.say_hello(now, &settings, session).await;
                continue;
            }
            let hello_at = match hello {
                Verdict::AtLocal(t) => Some(local_or_later(&*self.clock, t)),
                _ => None,
            };
            let idle = match self.idle_verdict(now, busy, ui, hello, session, &settings) {
                Verdict::Speak => {
                    self.start_conversation(now, &settings, session).await;
                    continue;
                }
                Verdict::At(t) => Some(t),
                Verdict::AtLocal(t) => Some(local_or_later(&*self.clock, t)),
                Verdict::WhenUserReturns | Verdict::Off => None,
            };
            return [next_reminder, next_check_in, hello_at, idle].into_iter().flatten().min();
        }
    }

    /// What should go out now. Everything due goes out together, as one message.
    fn due(&self, pending: &[Followup], now: DateTime<Utc>, check_ins_allowed: bool) -> Vec<Followup> {
        let mut asked = self.fire_now.lock().unwrap_or_else(|e| e.into_inner());
        asked.retain(|id| pending.iter().any(|f| &f.id == id));
        if !asked.is_empty() {
            return pending.iter().filter(|f| asked.contains(&f.id)).cloned().collect();
        }
        pending
            .iter()
            .filter(|f| f.fire_at <= now && (f.kind == FollowupKind::Reminder || check_ins_allowed))
            .cloned()
            .collect()
    }

    /// Returns false when the message could not be shown anywhere; it is then retried.
    async fn deliver(
        &self,
        unfinished: Option<Delivery>,
        batch: Vec<Followup>,
        settings: &ProactivityConfig,
        ui: bool,
        session: &mut Session,
    ) -> bool {
        let (batch, written) = match unfinished {
            Some(d) => {
                let written = match d.turn {
                    Some(turn) => Some(turn),
                    None => {
                        self.voice_within(MODEL_PATIENCE).await;
                        self.spoken_since(d.since)
                    }
                };
                (self.book.being_delivered(), written)
            }
            None => {
                self.save(self.book.begin(batch.iter().map(|f| f.id.clone()).collect()));
                self.around.followups_changed();
                (batch, None)
            }
        };
        if batch.is_empty() {
            self.save(self.book.finish(false));
            return true;
        }
        let forced = {
            let mut asked = self.fire_now.lock().unwrap_or_else(|e| e.into_inner());
            batch.iter().filter(|f| asked.remove(&f.id)).count() > 0
        };
        let turn = match written {
            Some(turn) => turn,
            None => self.write_due(&batch).await,
        };
        self.save(self.book.written(turn.clone()));

        let reminder = batch.iter().any(|f| f.kind == FollowupKind::Reminder);
        if !self.hand_over(&turn, reminder, settings, ui, session).await {
            self.around.log("a message could not be shown anywhere yet, will retry");
            return false;
        }
        let check_in = batch.iter().any(|f| f.kind == FollowupKind::CheckIn);
        self.save(self.book.finish(check_in && !forced));
        self.around.log(&format!("delivered {} follow-up(s)", batch.len()));
        self.around.followups_changed();
        true
    }

    /// Always produces a message, in the follow-up's own words if need be.
    async fn write_due(&self, batch: &[Followup]) -> StoredTurn {
        let since = self.clock.now();
        if let Some(turn) = self.speak(Occasion::Due(batch.to_vec()), MODEL_PATIENCE).await {
            return turn;
        }
        // The model may have been cut off just after its message was recorded.
        if let Some(turn) = self.spoken_since(since) {
            return turn;
        }
        self.around.log("the model gave no message in time, using the follow-up's own words");
        let new = NewTurn { role: Role::Proactive, content: verbatim(batch, &*self.clock), created_at: since };
        let voice = self.voice.borrow().clone();
        if let Some(voice) = voice {
            match timeout(StdDuration::from_secs(2), voice.history.record(new.clone())).await {
                Ok(Ok(turn)) => return turn,
                // Recording also computes an embedding, which is what may hang.
                _ => {
                    if let Some(turn) = self.spoken_since(since) {
                        return turn;
                    }
                }
            }
        }
        self.around.log("the message could not be added to the chat history");
        StoredTurn {
            id: Uuid::new_v4().to_string(),
            role: new.role,
            content: new.content,
            created_at: new.created_at,
        }
    }

    /// Ask the model side, in its own task so that a panic or hang there stays there. What is
    /// not due itself ends as soon as a reminder is.
    async fn speak(&self, occasion: Occasion, patience: StdDuration) -> Option<StoredTurn> {
        let deadline = Instant::now() + patience;
        let speaker = self.voice_within(patience).await?.speaker;
        let yields = !matches!(occasion, Occasion::Due(_));
        let mut task = tokio::spawn(async move { speaker.speak_up(occasion).await });
        let written = tokio::select! {
            biased;
            written = timeout_at(deadline, &mut task) => written.ok(),
            _ = self.reminder_due(), if yields => None,
        };
        match written {
            Some(Ok(Ok(turn))) => turn.filter(|t| !t.content.trim().is_empty()),
            Some(_) => {
                self.around.log("writing a proactive message failed");
                None
            }
            None => {
                task.abort();
                let _ = timeout(StdDuration::from_secs(1), task).await;
                None
            }
        }
    }

    /// Returns when a reminder is due or the user wants a follow-up right away, also when that
    /// was planned only after the call began.
    async fn reminder_due(&self) {
        while self.fire_now.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
            let pending = self.book.pending();
            let next = pending.iter().filter(|f| f.kind == FollowupKind::Reminder).map(|f| f.fire_at).min();
            match next {
                Some(at) if at <= self.clock.now() => return,
                Some(at) => tokio::select! {
                    _ = self.clock.sleep_until(at) => {}
                    _ = self.wake.notified() => {}
                },
                None => self.wake.notified().await,
            }
        }
    }

    /// The model side, waiting for it while the app starts.
    async fn voice_within(&self, patience: StdDuration) -> Option<Voice> {
        let mut voice = self.voice.subscribe();
        let connected = timeout(patience, voice.wait_for(Option::is_some)).await.ok()?.ok()?;
        connected.clone()
    }

    fn spoken_since(&self, since: DateTime<Utc>) -> Option<StoredTurn> {
        let voice = self.voice.borrow().clone()?;
        let recent = voice.history.recent(10);
        recent.into_iter().rev().find(|t| t.role == Role::Proactive && t.created_at >= since)
    }

    /// Chat first, and the desktop when the user is not looking at it.
    async fn hand_over(
        &self,
        turn: &StoredTurn,
        keep: bool,
        settings: &ProactivityConfig,
        ui: bool,
        session: &mut Session,
    ) -> bool {
        let shown = ui && self.around.show_in_chat(turn);
        if (shown && self.around.user_is_looking()) || !settings.desktop_notifications {
            return shown;
        }
        let notice = Notice {
            title: if keep { "Reminder" } else { "Proactive Agent" }.into(),
            body: turn.content.clone(),
            keep,
            offer_quit: false,
        };
        let notified = timeout(NOTIFY_PATIENCE, self.around.notify(notice)).await.unwrap_or(false);
        if !notified {
            self.around.log("the desktop did not accept a notification");
        } else if !shown {
            session.not_in_chat.push(turn.clone());
        }
        shown || notified
    }

    // ── Starting a conversation ──────────────────────────────────────────────

    fn idle_verdict(
        &self,
        now: DateTime<Utc>,
        busy: bool,
        ui: bool,
        hello: Verdict,
        session: &Session,
        settings: &ProactivityConfig,
    ) -> Verdict {
        let voice = self.voice.borrow().clone();
        let (Some(voice), true) = (voice, ui) else { return Verdict::WhenUserReturns };
        let turns = voice.history.recent(60);
        let last_user = turns.iter().filter(|t| t.role == Role::User).map(|t| t.created_at).max();
        let answered_by_user = turns.iter().rev().find(|t| t.role != Role::Assistant).map(|t| t.role);
        let local = self.clock.to_local(now);
        let last_hello = self.book.hello().last.map(|last| self.clock.to_local(last.at));
        let situation = Situation {
            now,
            local,
            running_since: session.running_since,
            user_turns: turns.iter().filter(|t| t.role == Role::User).count(),
            last_turn: turns.last().map(|t| t.created_at),
            unanswered: answered_by_user == Some(Role::Proactive) || session.last_idle > last_user,
            busy,
            last_silence: session.last_silence,
            check_ins_today: self.book.check_ins_today(),
            hold_until: apart_from_hello(hello, last_hello, local).map(|t| local_or_later(&*self.clock, t)),
        };
        idle_check_in(&situation, settings)
    }

    async fn start_conversation(
        &self,
        now: DateTime<Utc>,
        settings: &ProactivityConfig,
        session: &mut Session,
    ) {
        let voice = self.voice.borrow().clone();
        let Some(voice) = voice else { return };
        let since = voice
            .history
            .recent(60)
            .iter()
            .filter(|t| t.role == Role::User)
            .map(|t| t.created_at)
            .max()
            .unwrap_or(now);
        let turn = match self.speak(Occasion::Idle { since }, MODEL_PATIENCE).await {
            Some(turn) => Some(turn),
            None => self.spoken_since(now),
        };
        let Some(turn) = turn else {
            session.last_silence = Some(self.clock.now());
            return;
        };
        session.last_idle = Some(self.clock.now());
        self.save(self.book.count_check_in());
        self.hand_over(&turn, false, settings, true, session).await;
        self.around.log("started a conversation");
    }

    // ── The daily hello ──────────────────────────────────────────────────────

    /// Keep the record in line with the settings and the clock, and pick up a hello that was
    /// being written when the app ended: either it is in the history, or it is forgotten.
    async fn settle_hello(&self, now: DateTime<Utc>, ui: bool, settings: &ProactivityConfig, session: &mut Session) {
        let log = self.book.hello();
        let today = self.clock.to_local(now).date();
        let settled = log.settled(now, today, settings.hello_hour());
        if settled != log {
            self.save(self.book.set_hello(settled));
        }
        let Some(begun) = log.begun.filter(|_| ui && self.voice.borrow().is_some()) else { return };
        match self.spoken_since(begun) {
            Some(turn) => self.hello_written(turn, settings, session).await,
            None => self.save(self.book.set_hello(HelloLog { begun: None, ..self.book.hello() })),
        }
    }

    fn hello_verdict(
        &self,
        now: DateTime<Utc>,
        busy: bool,
        ui: bool,
        pending: &[Followup],
        session: &Session,
        settings: &ProactivityConfig,
    ) -> Verdict {
        let voice = self.voice.borrow().clone();
        let log = self.book.hello();
        let (Some(voice), Some(in_force), true) = (voice, &log.in_force, ui) else { return Verdict::WhenUserReturns };
        let turns = voice.history.recent(EVENING_TURNS);
        let local = |t: DateTime<Utc>| self.clock.to_local(t);
        let goes_first = |f: &&Followup| match f.kind {
            FollowupKind::Reminder => f.fire_at - now < REMINDER_FIRST,
            FollowupKind::CheckIn => {
                f.fire_at - now < APART
                    && check_in_gate(local(f.fire_at.max(now)), self.book.check_ins_today(), settings) == Gate::Open
            }
        };
        let situation = HelloSituation {
            now: local(now),
            in_force_since: local(in_force.since),
            last_day: log.last.as_ref().map(|last| last.day),
            unanswered: log.unanswered(last_word(&turns)),
            turns: turns.iter().map(|t| (local(t.created_at), t.role)).collect(),
            last_check_in: self.book.last_check_in().map(local),
            coming: pending.iter().filter(goes_first).map(|f| local(f.fire_at)).max(),
            last_try: session.last_hello_try.map(local),
            busy,
        };
        daily_hello(&situation, settings)
    }

    /// When nothing usable comes from the model, stay silent and try again a little later. A
    /// fixed sentence would be the same every time, perhaps in the wrong language, and with the
    /// model away there would be nobody to answer the user either.
    async fn say_hello(
        &self,
        now: DateTime<Utc>,
        settings: &ProactivityConfig,
        session: &mut Session,
    ) {
        self.save(self.book.set_hello(HelloLog { begun: Some(now), ..self.book.hello() }));
        let written = match self.speak(Occasion::Hello, HELLO_PATIENCE).await {
            Some(turn) => Some(turn),
            None => self.spoken_since(now),
        };
        match written {
            Some(turn) => self.hello_written(turn, settings, session).await,
            None => {
                session.last_hello_try = Some(self.clock.now());
                self.save(self.book.set_hello(HelloLog { begun: None, ..self.book.hello() }));
                self.around.log("nothing came of the daily message, will try again a little later");
            }
        }
    }

    async fn hello_written(&self, turn: StoredTurn, settings: &ProactivityConfig, session: &mut Session) {
        let log = self.book.hello();
        let voice = self.voice.borrow().clone();
        let said = voice.map(|v| last_word(&v.history.recent(EVENING_TURNS))).unwrap_or_default();
        let last = LastHello {
            day: self.clock.to_local(turn.created_at).date(),
            at: turn.created_at,
            unanswered: log.unanswered(said) + 1,
        };
        self.save(self.book.set_hello(HelloLog { last: Some(last), begun: None, ..log }));
        // One found after a restart may be old. Then it is in the chat, and that is enough.
        if self.clock.now() - turn.created_at < APART {
            self.hand_over(&turn, false, settings, true, session).await;
        }
        self.around.log("wrote the daily message");
    }

    fn save(&self, result: Result<()>) {
        if let Err(e) = result {
            self.around.log(&format!("could not save the follow-up list, a restart may repeat a message: {e:#}"));
        }
    }
}

#[async_trait]
impl FollowupBook for Proactivity {
    async fn schedule(&self, new: NewFollowup) -> Result<Followup> {
        if new.kind == FollowupKind::CheckIn && !self.config.read().await.proactivity.check_ins {
            bail!(
                "The user has switched check-ins off, so nothing was scheduled. Only schedule a \
                 reminder, and only when the user asks for one."
            );
        }
        let made = self.book.schedule(new)?;
        self.around.followups_changed();
        self.wake.notify_one();
        Ok(made)
    }

    async fn pending(&self) -> Vec<Followup> {
        self.book.pending()
    }

    async fn reschedule(&self, id: &str, when: Option<When>, message: Option<String>) -> Result<Option<Followup>> {
        let moved = self.book.reschedule(id, when, message)?;
        if moved.is_some() {
            self.around.followups_changed();
            self.wake.notify_one();
        }
        Ok(moved)
    }

    async fn cancel(&self, id: &str) -> Result<bool> {
        let gone = self.book.cancel(id)?;
        if gone {
            self.around.followups_changed();
            self.wake.notify_one();
        }
        Ok(gone)
    }
}

/// When the user last wrote anything.
fn last_word(turns: &[StoredTurn]) -> Option<DateTime<Utc>> {
    turns.iter().filter(|t| t.role == Role::User).map(|t| t.created_at).max()
}

/// The message without a model: the follow-ups' own words, and when they were due if late.
pub fn verbatim(batch: &[Followup], clock: &dyn Clock) -> String {
    let now = clock.now();
    let line = |f: &Followup| {
        if now - f.fire_at > LATE {
            format!("{} (due {})", f.message, clock.to_local(f.fire_at).format("%a %-d %b, %H:%M"))
        } else {
            f.message.clone()
        }
    };
    match batch {
        [one] => line(one),
        many => {
            let lines: Vec<String> = many.iter().map(|f| format!("- {}", line(f))).collect();
            format!("A few things came up:\n{}", lines.join("\n"))
        }
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
