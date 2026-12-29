//! Whole-engine behaviour on virtual time: a fake clock, model, history and desktop.

use super::super::book::tests::{new, TempDir};
use super::super::clock::fake::FakeClock;
use super::*;
use crate::config::AppConfig;
use chrono_tz::Europe::Bucharest;
use tokio::task::JoinHandle;
use FollowupKind::{CheckIn, Reminder};

#[derive(Clone, Copy, PartialEq)]
enum Model {
    Works,
    Hangs,
    /// The turn is saved, then the call never returns.
    SavesThenHangs,
    Fails,
    Panics,
    Silent,
}

/// Everything outside the engine. Outlives restarts, like the real desktop and database.
struct World {
    clock: Arc<FakeClock>,
    model: Mutex<Model>,
    asked: Mutex<Vec<Occasion>>,
    history: Mutex<Vec<StoredTurn>>,
    chat: Mutex<Vec<(DateTime<Utc>, StoredTurn)>>,
    notices: Mutex<Vec<String>>,
    looking: AtomicBool,
    busy: AtomicBool,
    desktop_hangs: AtomicBool,
    desktop_refuses: AtomicBool,
}

impl World {
    fn say(&self, role: Role, content: &str) -> StoredTurn {
        let turn = StoredTurn {
            id: Uuid::new_v4().to_string(),
            role,
            content: content.into(),
            created_at: self.clock.now(),
        };
        self.history.lock().unwrap().push(turn.clone());
        turn
    }
    fn chat(&self) -> Vec<String> {
        self.chat.lock().unwrap().iter().map(|(_, t)| t.content.clone()).collect()
    }
    fn chat_ids(&self) -> Vec<String> {
        self.chat.lock().unwrap().iter().map(|(_, t)| t.id.clone()).collect()
    }
    fn proactive_turns(&self) -> usize {
        self.history.lock().unwrap().iter().filter(|t| t.role == Role::Proactive).count()
    }
    fn idle_asks(&self) -> usize {
        self.asked.lock().unwrap().iter().filter(|o| matches!(o, Occasion::Idle { .. })).count()
    }
}

const HELLO: &str = "model: how was your day?";

impl World {
    /// When the daily message was shown, in local time.
    fn hellos(&self) -> Vec<String> {
        let chat = self.chat.lock().unwrap();
        let hellos = chat.iter().filter(|(_, t)| t.content == HELLO);
        hellos.map(|(at, _)| self.clock.to_local(*at).format("%d %H:%M").to_string()).collect()
    }
    fn hello_asks(&self) -> usize {
        self.asked.lock().unwrap().iter().filter(|o| **o == Occasion::Hello).count()
    }
}

struct Outside(Arc<World>);

#[async_trait]
impl SpeakUp for Outside {
    async fn speak_up(&self, occasion: Occasion) -> Result<Option<StoredTurn>> {
        let text = match &occasion {
            Occasion::Due(f) => {
                let all: Vec<_> = f.iter().map(|f| f.message.as_str()).collect();
                format!("model: {}", all.join(" + "))
            }
            Occasion::Idle { .. } => "model: how is it going?".into(),
            Occasion::Hello => HELLO.into(),
        };
        self.0.asked.lock().unwrap().push(occasion);
        let model = *self.0.model.lock().unwrap();
        match model {
            Model::Works => Ok(Some(self.0.say(Role::Proactive, &text))),
            Model::Hangs => std::future::pending().await,
            Model::SavesThenHangs => {
                self.0.say(Role::Proactive, &text);
                std::future::pending().await
            }
            Model::Fails => bail!("no server"),
            Model::Panics => panic!("bug in the model side"),
            Model::Silent => Ok(None),
        }
    }
}

#[async_trait]
impl History for Outside {
    fn recent(&self, limit: usize) -> Vec<StoredTurn> {
        let all = self.0.history.lock().unwrap();
        all[all.len().saturating_sub(limit)..].to_vec()
    }
    async fn record(&self, turn: NewTurn) -> Result<StoredTurn> {
        Ok(self.0.say(turn.role, &turn.content))
    }
}

#[async_trait]
impl Surroundings for Outside {
    fn show_in_chat(&self, turn: &StoredTurn) -> bool {
        self.0.chat.lock().unwrap().push((self.0.clock.now(), turn.clone()));
        true
    }
    fn user_is_looking(&self) -> bool {
        self.0.looking.load(Ordering::SeqCst)
    }
    fn busy(&self) -> bool {
        self.0.busy.load(Ordering::SeqCst)
    }
    async fn notify(&self, notice: Notice) -> bool {
        if self.0.desktop_refuses.load(Ordering::SeqCst) {
            return false;
        }
        self.0.notices.lock().unwrap().push(notice.body);
        if self.0.desktop_hangs.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        true
    }
    fn followups_changed(&self) {}
    fn log(&self, line: &str) {
        for secret in ["pill", "oven", "interview"] {
            assert!(!line.contains(secret), "message text in the log: {line}");
        }
    }
}

struct Rig {
    dir: TempDir,
    world: Arc<World>,
    config: SharedConfig,
}

struct App {
    engine: Arc<Proactivity>,
    task: JoinHandle<()>,
}

impl App {
    async fn plan(&self, kind: FollowupKind, message: &str, minutes: f64) -> Followup {
        self.engine.schedule(new(kind, message, minutes)).await.unwrap()
    }
    async fn left(&self) -> usize {
        self.engine.pending().await.len()
    }
    /// The process is gone; only files and the world remain.
    fn crash(self) {
        self.task.abort();
    }
}

impl Rig {
    /// Bucharest, with the user looking at the window.
    fn at(local: &str) -> Self {
        let world = World {
            clock: Arc::new(FakeClock::at(Bucharest, local)),
            model: Mutex::new(Model::Works),
            asked: Mutex::default(),
            history: Mutex::default(),
            chat: Mutex::default(),
            notices: Mutex::default(),
            looking: true.into(),
            busy: false.into(),
            desktop_hangs: false.into(),
            desktop_refuses: false.into(),
        };
        let dir = TempDir::new();
        let config = Arc::new(tokio::sync::RwLock::new(AppConfig::with_data_dir(dir.0.clone())));
        Self { dir, world: Arc::new(world), config }
    }

    fn launch_without_ui(&self) -> App {
        let (book, trouble) = Book::open(&self.dir.0, self.world.clock.clone());
        assert_eq!(trouble, None);
        let outside = Arc::new(Outside(self.world.clone()));
        let engine =
            Proactivity::new(book, self.world.clock.clone(), self.config.clone(), outside.clone());
        engine.connect(outside.clone(), outside);
        App { task: tokio::spawn(engine.clone().run()), engine }
    }

    fn launch(&self) -> App {
        let app = self.launch_without_ui();
        app.engine.ui_ready();
        app
    }

    fn model(&self, model: Model) {
        *self.world.model.lock().unwrap() = model;
    }

    /// Two exchanges, the last one just now.
    fn talk(&self) {
        for _ in 0..2 {
            self.world.say(Role::User, "hi");
            self.world.say(Role::Assistant, "hello");
        }
    }
}

async fn minutes(m: f64) {
    tokio::time::sleep(StdDuration::from_secs_f64(m * 60.0)).await;
}

// ── On time ──────────────────────────────────────────────────────────────────

#[tokio::test(start_paused = true)]
async fn a_reminder_arrives_on_time_and_leaves_the_queue() {
    let rig = Rig::at("2026-12-28T12:00");
    let app = rig.launch();
    let f = app.plan(Reminder, "Take the pill", 30.0).await;
    minutes(29.9).await;
    assert!(rig.world.chat().is_empty());
    minutes(0.2).await;
    assert_eq!(rig.world.chat(), ["model: Take the pill"]);
    let (at, _) = rig.world.chat.lock().unwrap()[0];
    assert!(at - f.fire_at < Duration::seconds(1), "{}", at - f.fire_at);
    assert_eq!(app.left().await, 0);
    assert!(rig.world.notices.lock().unwrap().is_empty(), "the user was looking");
}

#[tokio::test(start_paused = true)]
async fn an_earlier_follow_up_shortens_the_wait() {
    let rig = Rig::at("2026-12-28T12:00");
    let app = rig.launch();
    app.plan(Reminder, "Later", 600.0).await;
    minutes(1.0).await;
    app.plan(Reminder, "Sooner", 1.0).await;
    minutes(1.1).await;
    assert_eq!(rig.world.chat(), ["model: Sooner"]);
}

#[tokio::test(start_paused = true)]
async fn what_became_due_during_suspend_arrives_together_on_resume() {
    let rig = Rig::at("2026-12-28T12:00");
    let app = rig.launch();
    app.plan(Reminder, "One", 10.0).await;
    app.plan(Reminder, "Two", 20.0).await;
    minutes(1.0).await;
    rig.world.clock.jump(Duration::hours(3));
    minutes(0.1).await;
    assert_eq!(rig.world.chat(), ["model: One + Two"]);
    assert_eq!(app.left().await, 0);
}

#[tokio::test(start_paused = true)]
async fn setting_the_clock_back_does_not_fire_early() {
    let rig = Rig::at("2026-12-28T12:00");
    let app = rig.launch();
    app.plan(Reminder, "Pill", 10.0).await;
    minutes(1.0).await;
    rig.world.clock.jump(Duration::hours(-1));
    minutes(15.0).await;
    assert!(rig.world.chat().is_empty());
    minutes(55.0).await;
    assert_eq!(rig.world.chat().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_hidden_window_also_gets_a_notification() {
    let rig = Rig::at("2026-12-28T12:00");
    rig.world.looking.store(false, Ordering::SeqCst);
    let app = rig.launch();
    app.plan(Reminder, "Pill", 1.0).await;
    minutes(1.1).await;
    assert_eq!(rig.world.chat(), ["model: Pill"]);
    assert_eq!(*rig.world.notices.lock().unwrap(), ["model: Pill"]);

    rig.config.write().await.proactivity.desktop_notifications = false;
    app.plan(Reminder, "Oven", 1.0).await;
    minutes(1.1).await;
    assert_eq!(rig.world.chat().len(), 2);
    assert_eq!(rig.world.notices.lock().unwrap().len(), 1);
}

// ── A model in trouble ───────────────────────────────────────────────────────

#[tokio::test(start_paused = true)]
async fn a_hanging_model_delays_a_reminder_by_twenty_seconds_at_most() {
    let rig = Rig::at("2026-12-28T12:00");
    rig.model(Model::Hangs);
    let app = rig.launch();
    let f = app.plan(Reminder, "Turn off the oven", 5.0).await;
    minutes(6.0).await;
    assert_eq!(rig.world.chat(), ["Turn off the oven"]);
    let (at, _) = rig.world.chat.lock().unwrap()[0];
    assert!(at - f.fire_at <= Duration::seconds(22), "{}", at - f.fire_at);
    assert_eq!(rig.world.proactive_turns(), 1, "the plain text is in the history too");
}

#[tokio::test(start_paused = true)]
async fn failing_panicking_and_silent_models_still_deliver() {
    for model in [Model::Fails, Model::Panics, Model::Silent] {
        let rig = Rig::at("2026-12-28T12:00");
        rig.model(model);
        let app = rig.launch();
        app.plan(Reminder, "Pill", 1.0).await;
        minutes(1.1).await;
        assert_eq!(rig.world.chat(), ["Pill"]);
        app.plan(Reminder, "Again", 1.0).await;
        minutes(1.1).await;
        assert_eq!(rig.world.chat().len(), 2, "the engine is still running");
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_saved_just_before_the_timeout_is_not_written_twice() {
    let rig = Rig::at("2026-12-28T12:00");
    rig.model(Model::SavesThenHangs);
    let app = rig.launch();
    app.plan(Reminder, "Pill", 1.0).await;
    minutes(2.0).await;
    assert_eq!(rig.world.chat(), ["model: Pill"]);
    assert_eq!(rig.world.proactive_turns(), 1);
}

#[tokio::test(start_paused = true)]
async fn reminders_work_when_the_model_side_never_starts() {
    let rig = Rig::at("2026-12-28T12:00");
    let (book, _) = Book::open(&rig.dir.0, rig.world.clock.clone());
    let outside = Arc::new(Outside(rig.world.clone()));
    let engine = Proactivity::new(book, rig.world.clock.clone(), rig.config.clone(), outside);
    tokio::spawn(engine.clone().run());
    engine.ui_ready();
    engine.schedule(new(Reminder, "Pill", 1.0)).await.unwrap();
    minutes(1.5).await;
    assert_eq!(rig.world.chat(), ["Pill"]);
}

// ── Restarts and crashes ─────────────────────────────────────────────────────

#[tokio::test(start_paused = true)]
async fn overdue_items_arrive_as_one_message_after_a_restart() {
    let rig = Rig::at("2026-12-28T12:00");
    rig.model(Model::Fails);
    let app = rig.launch();
    app.plan(Reminder, "One", 10.0).await;
    app.plan(Reminder, "Two", 20.0).await;
    app.plan(Reminder, "Tomorrow", 1440.0).await;
    app.crash();
    minutes(120.0).await;
    let app = rig.launch();
    minutes(0.1).await;
    let chat = rig.world.chat();
    assert_eq!(chat.len(), 1);
    assert!(chat[0].contains("One (due Mon 28 Dec, 12:10)") && chat[0].contains("Two (due"), "{}", chat[0]);
    assert_eq!(app.left().await, 1);
}

#[tokio::test(start_paused = true)]
async fn a_crash_while_the_model_writes_loses_nothing() {
    let rig = Rig::at("2026-12-28T12:00");
    rig.model(Model::Hangs);
    let app = rig.launch();
    app.plan(Reminder, "Pill", 1.0).await;
    minutes(1.1).await;
    app.crash();
    rig.model(Model::Works);
    let app = rig.launch();
    minutes(0.1).await;
    assert_eq!(rig.world.chat(), ["model: Pill"]);
    assert_eq!(app.left().await, 0);
}

#[tokio::test(start_paused = true)]
async fn a_crash_after_writing_shows_the_same_turn_and_does_not_write_another() {
    let rig = Rig::at("2026-12-28T12:00");
    rig.model(Model::SavesThenHangs);
    let app = rig.launch();
    app.plan(Reminder, "Pill", 1.0).await;
    minutes(1.1).await;
    assert!(rig.world.chat().is_empty());
    app.crash();
    rig.model(Model::Works);
    let app = rig.launch();
    minutes(0.1).await;
    assert_eq!(rig.world.chat(), ["model: Pill"]);
    assert_eq!(rig.world.proactive_turns(), 1);
    assert_eq!(app.left().await, 0);
}

#[tokio::test(start_paused = true)]
async fn a_crash_between_showing_and_removing_repeats_the_same_turn_once() {
    let rig = Rig::at("2026-12-28T12:00");
    rig.world.looking.store(false, Ordering::SeqCst);
    rig.world.desktop_hangs.store(true, Ordering::SeqCst);
    let app = rig.launch();
    app.plan(Reminder, "Pill", 1.0).await;
    minutes(1.02).await;
    assert_eq!(rig.world.chat().len(), 1);
    app.crash();
    rig.world.desktop_hangs.store(false, Ordering::SeqCst);

    let app = rig.launch();
    minutes(0.1).await;
    let ids = rig.world.chat_ids();
    assert_eq!(ids.len(), 2);
    assert_eq!(ids[0], ids[1], "the UI can recognise the repeat");
    assert_eq!(rig.world.proactive_turns(), 1);
    app.crash();

    rig.launch();
    minutes(5.0).await;
    assert_eq!(rig.world.chat().len(), 2, "and it is over");
}

// ── Waiting for the UI ───────────────────────────────────────────────────────

#[tokio::test(start_paused = true)]
async fn nothing_is_delivered_before_the_ui_is_ready() {
    let rig = Rig::at("2026-12-28T12:00");
    let app = rig.launch();
    app.plan(Reminder, "Pill", 1.0).await;
    app.crash();
    minutes(5.0).await;
    let app = rig.launch_without_ui();
    minutes(0.2).await;
    assert!(rig.world.asked.lock().unwrap().is_empty());
    app.engine.ui_ready();
    minutes(0.01).await;
    assert_eq!(rig.world.chat(), ["model: Pill"]);
}

#[tokio::test(start_paused = true)]
async fn a_ui_that_never_starts_still_gets_the_user_a_notification() {
    let rig = Rig::at("2026-12-28T12:00");
    let app = rig.launch_without_ui();
    app.plan(Reminder, "Pill", 1.0).await;
    minutes(1.1).await;
    assert_eq!(*rig.world.notices.lock().unwrap(), ["model: Pill"]);
    assert_eq!(app.left().await, 0);
    assert!(rig.world.chat().is_empty());
    app.engine.ui_ready();
    minutes(0.1).await;
    assert_eq!(rig.world.chat(), ["model: Pill"], "shown once the UI is there");
}

#[tokio::test(start_paused = true)]
async fn without_ui_or_notifications_the_reminder_waits() {
    let rig = Rig::at("2026-12-28T12:00");
    rig.world.desktop_refuses.store(true, Ordering::SeqCst);
    let app = rig.launch_without_ui();
    app.plan(Reminder, "Pill", 1.0).await;
    minutes(60.0).await;
    assert_eq!(rig.world.asked.lock().unwrap().len(), 1, "written once, not at every retry");
    app.engine.ui_ready();
    minutes(0.1).await;
    assert_eq!(rig.world.chat(), ["model: Pill"]);
    assert_eq!(app.left().await, 0);
}

// ── Quiet hours and the daily limit ──────────────────────────────────────────

#[tokio::test(start_paused = true)]
async fn quiet_hours_hold_check_ins_but_not_reminders() {
    let rig = Rig::at("2026-12-28T23:00");
    let app = rig.launch();
    app.plan(CheckIn, "How was the interview?", 30.0).await;
    app.plan(Reminder, "Pill", 60.0).await;
    minutes(8.0 * 60.0).await; // 07:00
    assert_eq!(rig.world.chat(), ["model: Pill"]);
    minutes(61.0).await; // 08:01
    assert_eq!(rig.world.chat().len(), 2);
    let (at, _) = rig.world.chat.lock().unwrap()[1];
    assert_eq!(rig.world.clock.to_local(at).format("%H:%M").to_string(), "08:00");
}

#[tokio::test(start_paused = true)]
async fn the_daily_limit_survives_a_restart_and_resets_the_next_day() {
    let rig = Rig::at("2026-12-28T10:00");
    let mut app = rig.launch();
    for (i, topic) in ["Alpha", "Bravo", "Charlie", "Delta"].iter().enumerate() {
        app.plan(CheckIn, topic, 10.0 * (i + 1) as f64).await;
    }
    minutes(25.0).await;
    assert_eq!(rig.world.chat().len(), 2);
    app.crash();
    app = rig.launch();
    minutes(60.0).await;
    assert_eq!(rig.world.chat().len(), 3, "the fourth is over the limit");
    app.plan(Reminder, "Pill", 1.0).await;
    minutes(2.0).await;
    assert_eq!(rig.world.chat().len(), 4, "reminders do not count");
    minutes(24.0 * 60.0).await;
    assert_eq!(rig.world.chat().last().unwrap(), "model: Delta");
    assert_eq!(app.left().await, 0);
}

#[tokio::test(start_paused = true)]
async fn check_ins_wait_for_a_running_reply() {
    let rig = Rig::at("2026-12-28T10:00");
    rig.world.busy.store(true, Ordering::SeqCst);
    let app = rig.launch();
    app.plan(CheckIn, "Report?", 1.0).await;
    minutes(5.0).await;
    assert!(rig.world.chat().is_empty());
    rig.world.busy.store(false, Ordering::SeqCst);
    app.engine.reconsider();
    minutes(0.1).await;
    assert_eq!(rig.world.chat().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn switched_off_check_ins_are_refused_with_a_reason() {
    let rig = Rig::at("2026-12-28T10:00");
    rig.config.write().await.proactivity.check_ins = false;
    let app = rig.launch();
    assert!(app.engine.schedule(new(CheckIn, "Report?", 1.0)).await.is_err());
    app.plan(Reminder, "Pill", 1.0).await;
}

#[tokio::test(start_paused = true)]
async fn fire_now_ignores_time_and_quiet_hours() {
    let rig = Rig::at("2026-12-28T23:30");
    let app = rig.launch();
    let f = app.plan(CheckIn, "Report?", 600.0).await;
    app.plan(Reminder, "Pill", 600.0).await;
    app.engine.fire_now(&f.id).unwrap();
    minutes(0.1).await;
    assert_eq!(rig.world.chat(), ["model: Report?"]);
    assert_eq!(app.left().await, 1);
    assert!(app.engine.fire_now(&f.id).is_err());
    assert_eq!(app.engine.book().check_ins_today(), 0);
}

// ── Starting a conversation ──────────────────────────────────────────────────

#[tokio::test(start_paused = true)]
async fn the_agent_speaks_once_and_waits_for_an_answer() {
    let rig = Rig::at("2026-12-28T09:00");
    let app = rig.launch();
    rig.talk();
    app.engine.reconsider();
    minutes(44.0).await;
    assert_eq!(rig.world.idle_asks(), 0);
    minutes(107.0).await;
    assert_eq!(rig.world.chat(), ["model: how is it going?"]);
    minutes(5.0 * 60.0).await;
    assert_eq!(rig.world.idle_asks(), 1, "no second message without an answer");

    rig.world.say(Role::User, "fine");
    rig.world.say(Role::Assistant, "good");
    app.engine.reconsider();
    minutes(151.0).await;
    assert_eq!(rig.world.idle_asks(), 2);
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_check_in_is_remembered_across_restarts() {
    let rig = Rig::at("2026-12-28T09:00");
    rig.talk();
    let app = rig.launch();
    minutes(151.0).await;
    assert_eq!(rig.world.idle_asks(), 1);
    app.crash();
    rig.launch();
    minutes(6.0 * 60.0).await;
    assert_eq!(rig.world.idle_asks(), 1);
}

#[tokio::test(start_paused = true)]
async fn no_conversation_no_check_in() {
    let rig = Rig::at("2026-12-28T09:00");
    rig.launch();
    minutes(10.0 * 60.0).await;
    assert_eq!(rig.world.idle_asks(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_silent_model_is_not_asked_all_day() {
    let rig = Rig::at("2026-12-28T09:00");
    rig.talk();
    rig.model(Model::Silent);
    let app = rig.launch();
    minutes(12.0 * 60.0).await;
    assert!((1..=5).contains(&rig.world.idle_asks()), "{}", rig.world.idle_asks());
    assert!(rig.world.chat().is_empty());
    assert_eq!(app.engine.book().check_ins_today(), 0, "silence is free");
}

#[tokio::test(start_paused = true)]
async fn small_talk_does_not_hold_up_a_reminder() {
    let rig = Rig::at("2026-12-28T09:00");
    rig.talk();
    rig.model(Model::Hangs);
    let app = rig.launch();
    // Find out when the idle check-in starts, then replay with a reminder right after it.
    while rig.world.idle_asks() == 0 {
        minutes(0.05).await;
    }
    let started = rig.world.clock.now();
    app.crash();

    let rig = Rig::at("2026-12-28T09:00");
    rig.talk();
    rig.model(Model::Hangs);
    let app = rig.launch();
    let start = rig.world.clock.now();
    let wait = (started - start).num_seconds() as f64 / 60.0 + 0.1;
    let f = app.plan(Reminder, "Pill", wait).await;
    minutes(wait + 1.0).await;
    assert_eq!(rig.world.idle_asks(), 1);
    let (at, _) = rig.world.chat.lock().unwrap()[0];
    assert!(at - f.fire_at <= Duration::seconds(22), "{}", at - f.fire_at);
}

// ── The daily hello ──────────────────────────────────────────────────────────

/// At noon on 28 December, with the hello on at 19:30, no idle check-ins in the way, and a
/// conversation behind it.
async fn with_hello() -> Rig {
    let rig = Rig::at("2026-12-28T12:00");
    rig.set(|p| p.daily_hello = true).await;
    rig.world.say(Role::User, "hi");
    rig.world.say(Role::User, "hello again");
    // As if the agent had spoken since, so that it waits with idle check-ins.
    rig.world.say(Role::Proactive, "how are you?");
    rig
}

impl Rig {
    async fn set(&self, change: impl FnOnce(&mut ProactivityConfig)) {
        change(&mut self.config.write().await.proactivity);
    }
    /// Let time pass until this local time, "28 19:30".
    async fn until(&self, day_time: &str) {
        let t = chrono::NaiveDateTime::parse_from_str(&format!("2026-12-{day_time}"), "%Y-%m-%d %H:%M").unwrap();
        let left = self.world.clock.from_local(t).unwrap() - self.world.clock.now();
        minutes(left.num_seconds() as f64 / 60.0).await;
    }
}

fn between(at: &str, from: &str, to: &str) {
    assert!((from..=to).contains(&at), "at {at}");
}

#[tokio::test(start_paused = true)]
async fn the_hello_comes_once_a_day_also_after_a_restart() {
    let rig = with_hello().await;
    rig.world.looking.store(false, Ordering::SeqCst);
    let app = rig.launch();
    rig.until("28 19:29").await;
    assert_eq!(rig.world.hello_asks(), 0);
    rig.until("28 19:41").await;
    between(&rig.world.hellos()[0], "28 19:30", "28 19:40");
    assert_eq!(*rig.world.notices.lock().unwrap(), [HELLO]);
    assert_eq!(app.engine.book().check_ins_today(), 0, "it does not use up a check-in");
    app.crash();
    rig.launch();
    rig.until("29 19:29").await;
    assert_eq!(rig.world.hellos().len(), 1);
    rig.until("29 19:41").await;
    between(&rig.world.hellos()[1], "29 19:30", "29 19:40");
}

#[tokio::test(start_paused = true)]
async fn no_hello_before_there_was_a_conversation_or_while_switched_off() {
    let rig = Rig::at("2026-12-28T12:00");
    rig.set(|p| p.daily_hello = true).await;
    rig.launch();
    rig.until("29 21:00").await;
    assert_eq!(rig.world.hello_asks(), 0);

    let rig = with_hello().await;
    rig.set(|p| p.check_ins = false).await;
    rig.launch();
    rig.until("29 21:00").await;
    assert_eq!(rig.world.hello_asks(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_missed_hour_is_made_up_for_soon_after_but_not_late() {
    for (back, wanted) in [("28 20:15", 1), ("28 21:30", 0)] {
        // Closed at that hour.
        let rig = with_hello().await;
        let app = rig.launch();
        minutes(1.0).await;
        app.crash();
        rig.until(back).await;
        rig.launch();
        minutes(1.0).await;
        assert_eq!(rig.world.hellos().len(), wanted, "opened at {back}");
        // Asleep at that hour.
        let rig = with_hello().await;
        rig.launch();
        minutes(1.0).await;
        rig.world.clock.jump(Duration::minutes(if wanted == 1 { 8 * 60 + 14 } else { 9 * 60 + 29 }));
        minutes(1.0).await;
        assert_eq!(rig.world.hellos().len(), wanted, "awake at {back}");
        rig.until("29 19:41").await;
        assert_eq!(rig.world.hellos().len(), wanted + 1);
    }
}

#[tokio::test(start_paused = true)]
async fn turning_it_on_after_its_hour_waits_for_tomorrow() {
    let rig = with_hello().await;
    rig.set(|p| p.daily_hello = false).await;
    let app = rig.launch();
    rig.until("28 19:45").await;
    rig.set(|p| p.daily_hello = true).await;
    app.engine.reconsider();
    minutes(1.0).await;
    app.crash();
    let app = rig.launch();
    minutes(10.0).await;
    assert_eq!(rig.world.hello_asks(), 0, "also after a restart");
    // An hour that is still ahead counts today.
    rig.set(|p| p.hello_time = "20:30".into()).await;
    app.engine.reconsider();
    rig.until("28 20:41").await;
    between(&rig.world.hellos()[0], "28 20:30", "28 20:40");
    // But there is only one a day.
    rig.set(|p| p.hello_time = "21:00".into()).await;
    app.engine.reconsider();
    rig.until("28 23:00").await;
    assert_eq!(rig.world.hellos().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn setting_the_clock_back_brings_no_second_hello() {
    let rig = with_hello().await;
    rig.launch();
    rig.until("28 19:45").await;
    assert_eq!(rig.world.hellos().len(), 1);
    rig.world.clock.jump(Duration::hours(-2));
    rig.until("28 23:00").await;
    assert_eq!(rig.world.hellos().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_hello_waits_for_the_end_of_a_conversation() {
    let rig = with_hello().await;
    let app = rig.launch();
    rig.until("28 19:20").await;
    for _ in 0..11 {
        rig.world.say(Role::User, "and then");
        rig.world.say(Role::Assistant, "go on");
        app.engine.reconsider();
        minutes(10.0).await;
    }
    // The last word was at 21:00.
    assert_eq!(rig.world.hello_asks(), 0);
    rig.until("28 21:29").await;
    assert_eq!(rig.world.hello_asks(), 0);
    rig.until("28 21:32").await;
    assert_eq!(rig.world.hellos().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_hello_waits_while_a_reply_is_written_or_the_microphone_is_on() {
    let rig = with_hello().await;
    rig.world.busy.store(true, Ordering::SeqCst);
    rig.launch();
    rig.until("28 20:00").await;
    assert_eq!(rig.world.hello_asks(), 0);
    rig.world.busy.store(false, Ordering::SeqCst);
    minutes(2.0).await;
    assert_eq!(rig.world.hellos().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_written_after_midnight_or_in_quiet_hours() {
    for (hour, quiet) in [("23:50", "00:30"), ("21:55", "22:00")] {
        let rig = with_hello().await;
        rig.set(|p| (p.hello_time, p.quiet_start) = (hour.into(), quiet.into())).await;
        rig.world.busy.store(true, Ordering::SeqCst);
        rig.launch();
        rig.until("29 00:01").await;
        rig.world.busy.store(false, Ordering::SeqCst);
        rig.until("29 21:50").await;
        assert_eq!(rig.world.hello_asks(), 0);
        rig.until("30 00:00").await;
        assert_eq!(rig.world.hellos().len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn without_an_answer_the_hello_comes_less_often() {
    let rig = Rig::at("2026-12-01T12:00");
    rig.set(|p| p.daily_hello = true).await;
    for _ in 0..2 {
        rig.world.say(Role::User, "hi");
    }
    rig.world.say(Role::Proactive, "how are you?");
    let mut app = rig.launch();
    let days = || rig.world.hellos().iter().map(|t| t[..2].parse::<u32>().unwrap()).collect::<Vec<_>>();
    rig.until("16 12:00").await;
    app.crash(); // The count survives a restart.
    app = rig.launch();
    rig.until("23 12:00").await;
    assert_eq!(days(), [1, 2, 4, 8, 15, 22]);
    rig.world.say(Role::User, "sorry, I was away");
    rig.world.say(Role::Proactive, "a reminder"); // Keeps idle check-ins out of this.
    app.engine.reconsider();
    rig.until("26 12:00").await;
    assert_eq!(days()[6..], [23, 24], "daily again, and then the gap grows as before");
}

#[tokio::test(start_paused = true)]
async fn a_reminder_at_the_same_minute_goes_first_and_on_time() {
    let rig = with_hello().await;
    let app = rig.launch();
    // Whatever the varied minutes, one of these is close to them.
    let mut reminders = Vec::new();
    for m in 0..10 {
        reminders.push(app.plan(Reminder, &format!("Pill {m}"), 450.0 + m as f64).await);
    }
    rig.until("28 19:41").await;
    let shown = rig.world.chat.lock().unwrap().clone();
    assert_eq!(shown.len(), 10, "no hello right next to a reminder");
    for (f, (at, _)) in reminders.iter().zip(&shown) {
        assert!(*at - f.fire_at < Duration::seconds(1));
    }
    rig.until("28 20:11").await;
    assert_eq!(rig.world.hellos().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_reminder_set_while_the_hello_is_written_is_not_held_up() {
    let rig = with_hello().await;
    rig.model(Model::Hangs);
    let app = rig.launch();
    while rig.world.hello_asks() == 0 {
        minutes(0.1).await;
    }
    rig.model(Model::Works);
    let pill = app.plan(Reminder, "take the pill", 0.05).await;
    minutes(0.2).await;
    let chat = rig.world.chat.lock().unwrap().clone();
    let (at, _) = chat.iter().find(|(_, t)| t.content.contains("pill")).expect("the reminder arrived");
    assert!(*at - pill.fire_at < Duration::seconds(3), "{} late", *at - pill.fire_at);
}

#[tokio::test(start_paused = true)]
async fn a_planned_check_in_takes_the_place_of_the_hello() {
    let rig = with_hello().await;
    let app = rig.launch();
    app.plan(CheckIn, "How was the interview?", 9.0 * 60.0).await; // 21:00
    rig.until("28 23:00").await;
    assert_eq!(rig.world.chat(), ["model: How was the interview?"]);
    rig.until("29 19:41").await;
    assert_eq!(rig.world.hellos().len(), 1, "an unanswered check-in does not silence the next one");
}

#[tokio::test(start_paused = true)]
async fn no_idle_check_in_shortly_before_or_after_the_hello() {
    for start in ["2026-12-28T15:30", "2026-12-28T16:30", "2026-12-28T17:30"] {
        let rig = Rig::at(start);
        rig.set(|p| p.daily_hello = true).await;
        rig.talk();
        let app = rig.launch();
        rig.until("28 20:00").await;
        // An answer, so that only the distance holds the next idle check-in back.
        rig.world.say(Role::User, "fine");
        app.engine.reconsider();
        rig.until("28 23:00").await;
        let chat = rig.world.chat.lock().unwrap().clone();
        assert!(!chat.is_empty());
        for pair in chat.windows(2) {
            assert!(pair[1].0 - pair[0].0 >= APART, "{chat:?}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn when_nothing_usable_comes_the_hello_is_tried_again_the_same_evening() {
    for model in [Model::Fails, Model::Silent, Model::Hangs, Model::Panics] {
        let rig = with_hello().await;
        rig.model(model);
        let app = rig.launch();
        rig.until("28 19:50").await;
        assert!((2..=5).contains(&rig.world.hello_asks()), "{}", rig.world.hello_asks());
        assert!(rig.world.chat().is_empty());
        rig.model(Model::Works);
        rig.until("28 20:00").await;
        assert_eq!(rig.world.hellos().len(), 1);
        app.crash();

        let rig = with_hello().await;
        rig.model(model);
        rig.launch();
        rig.until("28 23:00").await;
        assert!(rig.world.hello_asks() <= 20, "not all evening");
    }
}

#[tokio::test(start_paused = true)]
async fn a_crash_after_writing_the_hello_does_not_bring_a_second_one() {
    let rig = with_hello().await;
    rig.model(Model::SavesThenHangs);
    let app = rig.launch();
    while rig.world.hello_asks() == 0 {
        minutes(0.1).await;
    }
    app.crash();
    rig.model(Model::Works);
    rig.launch();
    rig.until("28 23:00").await;
    assert_eq!(rig.world.hellos().len(), 1, "the one that was written is shown");
    assert_eq!(rig.world.hello_asks(), 1);

    // Cut off before anything was written, it is simply asked for again.
    let rig = with_hello().await;
    rig.model(Model::Hangs);
    let app = rig.launch();
    while rig.world.hello_asks() == 0 {
        minutes(0.1).await;
    }
    app.crash();
    rig.model(Model::Works);
    rig.launch();
    minutes(1.0).await;
    assert_eq!(rig.world.hellos().len(), 1);
}
