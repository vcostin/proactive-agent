//! When the agent may speak without being asked. Pure functions, no clock or storage.

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use serde::{Deserialize, Serialize};

use crate::config::ProactivityConfig;
use crate::memory::Role;

/// Quiet time before an idle check-in: somewhere between these, different every time.
const IDLE_MIN: Duration = Duration::minutes(45);
const IDLE_MAX: Duration = Duration::minutes(150);
/// How much longer to wait after the model found nothing worth saying.
const AFTER_SILENCE: i32 = 3;
/// Fewer messages from the user than this is not a conversation yet.
const MIN_USER_TURNS: usize = 2;
const BUSY_RECHECK: Duration = Duration::minutes(1);

/// The daily hello comes this many minutes after its hour at most, different every day.
const HELLO_SPREAD: u64 = 9;
/// A conversation is over after this long without a word.
const PAUSE: Duration = Duration::minutes(30);
/// How late the hello may be when the app was closed or the computer asleep. After a
/// conversation, counted from its last message.
const HELLO_LATEST: Duration = Duration::minutes(90);
/// How soon to try again when the model wrote nothing usable.
const HELLO_RETRY: Duration = Duration::minutes(5);
/// The hello and a check-in are at least this far apart.
pub const APART: Duration = Duration::hours(3);
/// Days until the next hello after none, one, two... in a row without an answer.
const HELLO_GAPS: [i64; 5] = [1, 1, 2, 4, 7];

/// Whether a check-in may go out now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gate {
    Open,
    /// Held back until this local time, then look again.
    Until(NaiveDateTime),
    Off,
}

/// Quiet hours and daily limit. They never apply to reminders.
pub fn check_in_gate(local: NaiveDateTime, sent_today: u32, cfg: &ProactivityConfig) -> Gate {
    if !cfg.check_ins || cfg.max_check_ins_per_day == 0 {
        return Gate::Off;
    }
    if let Some(end) = quiet_until(local, cfg) {
        return Gate::Until(end);
    }
    if sent_today >= cfg.max_check_ins_per_day {
        return Gate::Until((local.date() + Duration::days(1)).and_time(NaiveTime::MIN));
    }
    Gate::Open
}

fn parse_hm(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M").ok()
}

impl ProactivityConfig {
    /// Checked when the user changes the settings; the message is shown to them.
    pub fn validate(&self) -> Result<(), String> {
        for t in [&self.quiet_start, &self.quiet_end, &self.hello_time] {
            if parse_hm(t).is_none() {
                return Err(format!("\"{t}\" is not a time. Use HH:MM, for example 22:00."));
            }
        }
        let hour = parse_hm(&self.hello_time).map(|t| NaiveDate::default().and_time(t));
        if self.daily_hello && hour.is_some_and(|t| quiet_until(t, self).is_some()) {
            return Err(format!(
                "{} is the hour to write to you first, but it lies within the quiet hours, {} to {}. \
                 Change one of the two.",
                self.hello_time, self.quiet_start, self.quiet_end
            ));
        }
        Ok(())
    }

    /// The hour of the daily hello, if it is on. Check-ins are the master switch.
    pub fn hello_hour(&self) -> Option<NaiveTime> {
        parse_hm(&self.hello_time).filter(|_| self.check_ins && self.daily_hello)
    }
}

/// End of the quiet period `local` falls in. Equal start and end mean no quiet hours;
/// unreadable times fall back to the defaults rather than to a noisy night.
fn quiet_until(local: NaiveDateTime, cfg: &ProactivityConfig) -> Option<NaiveDateTime> {
    let (start, end) = match (parse_hm(&cfg.quiet_start), parse_hm(&cfg.quiet_end)) {
        (Some(s), Some(e)) => (s, e),
        _ => {
            let d = ProactivityConfig::default();
            (parse_hm(&d.quiet_start)?, parse_hm(&d.quiet_end)?)
        }
    };
    let t = local.time();
    let today = local.date();
    let tomorrow = today + Duration::days(1);
    if start < end {
        (start <= t && t < end).then(|| today.and_time(end))
    } else if start > end {
        if t >= start {
            Some(tomorrow.and_time(end))
        } else {
            (t < end).then(|| today.and_time(end))
        }
    } else {
        None
    }
}

/// Everything the idle decision depends on.
#[derive(Debug, Clone)]
pub struct Situation {
    pub now: DateTime<Utc>,
    pub local: NaiveDateTime,
    /// The agent only counts silence it witnessed, so opening the app is not "idle".
    pub running_since: DateTime<Utc>,
    /// Messages from the user in recent history.
    pub user_turns: usize,
    /// When anything was last said by either side.
    pub last_turn: Option<DateTime<Utc>>,
    /// The agent spoke on its own and the user has not answered.
    pub unanswered: bool,
    /// A reply is being written or the microphone is on.
    pub busy: bool,
    /// Last time the model chose to stay silent.
    pub last_silence: Option<DateTime<Utc>>,
    pub check_ins_today: u32,
    /// Not before this, because of the daily hello. See `apart_from_hello`.
    pub hold_until: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    Speak,
    At(DateTime<Utc>),
    AtLocal(NaiveDateTime),
    /// Nothing to do until the user says something.
    WhenUserReturns,
    Off,
}

/// Should the agent start a conversation now, and if not, when to ask again?
pub fn idle_check_in(s: &Situation, cfg: &ProactivityConfig) -> Verdict {
    let gate = check_in_gate(s.local, s.check_ins_today, cfg);
    if gate == Gate::Off {
        return Verdict::Off;
    }
    let Some(last_turn) = s.last_turn else { return Verdict::WhenUserReturns };
    if s.unanswered || s.user_turns < MIN_USER_TURNS {
        return Verdict::WhenUserReturns;
    }
    if s.busy {
        return Verdict::At(s.now + BUSY_RECHECK);
    }
    let quiet_since = last_turn.max(s.running_since);
    let pause = varied_pause(last_turn);
    let due = match s.last_silence {
        Some(t) if t > quiet_since => t + pause * AFTER_SILENCE,
        _ => quiet_since + pause,
    };
    let due = s.hold_until.map_or(due, |t| t.max(due));
    if s.now < due {
        return Verdict::At(due);
    }
    match gate {
        Gate::Open => Verdict::Speak,
        Gate::Until(t) => Verdict::AtLocal(t),
        Gate::Off => Verdict::Off,
    }
}

/// Looks random but depends only on the last turn, so waking up early or restarting
/// does not roll the dice again.
fn varied_pause(last_turn: DateTime<Utc>) -> Duration {
    let span = (IDLE_MAX - IDLE_MIN).num_seconds() as u64;
    IDLE_MIN + Duration::seconds((varied(last_turn) % (span + 1)) as i64)
}

fn varied(t: DateTime<Utc>) -> u64 {
    (t.timestamp() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32
}

// ── The daily hello ──────────────────────────────────────────────────────────

/// What has to outlive a restart. The defaults mean: never written, not in force.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HelloLog {
    pub in_force: Option<InForce>,
    pub last: Option<LastHello>,
    /// The model was asked to write one at this moment, and nothing came of it yet.
    pub begun: Option<DateTime<Utc>>,
}

/// The hour the user chose, and since when. An hour that had already passed when it was
/// chosen counts from the next day on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InForce {
    pub hour: NaiveTime,
    pub since: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LastHello {
    /// The user's own date at that time, so that a change of time zone brings no second one.
    pub day: NaiveDate,
    pub at: DateTime<Utc>,
    /// How many in a row the user had not answered when this one was sent, with this one.
    pub unanswered: u32,
}

impl HelloLog {
    /// Brought in line with the settings, and with a clock that has been set back.
    pub fn settled(&self, now: DateTime<Utc>, today: NaiveDate, hour: Option<NaiveTime>) -> Self {
        let mut log = self.clone();
        log.in_force = hour.map(|hour| match &self.in_force {
            Some(f) if f.hour == hour => InForce { hour, since: f.since.min(now) },
            _ => InForce { hour, since: now },
        });
        if let Some(last) = &mut log.last {
            last.at = last.at.min(now);
            // One day ahead can be another time zone. More was a wrong clock, and must not
            // silence the agent until that day comes.
            if last.day > today + Duration::days(1) {
                last.day = today;
            }
        }
        log
    }

    /// Hellos in a row without an answer, given when the user last wrote anything.
    pub fn unanswered(&self, last_user: Option<DateTime<Utc>>) -> u32 {
        self.last.as_ref().filter(|last| last_user.is_none_or(|t| t <= last.at)).map_or(0, |last| last.unanswered)
    }
}

/// Everything the daily hello depends on, in the user's local time.
#[derive(Debug, Clone)]
pub struct HelloSituation {
    pub now: NaiveDateTime,
    /// Recent turns, oldest first.
    pub turns: Vec<(NaiveDateTime, Role)>,
    pub in_force_since: NaiveDateTime,
    pub last_day: Option<NaiveDate>,
    pub unanswered: u32,
    pub last_check_in: Option<NaiveDateTime>,
    /// When something else goes first: a reminder in a moment, or a planned check-in.
    pub coming: Option<NaiveDateTime>,
    /// Last time the model wrote nothing usable.
    pub last_try: Option<NaiveDateTime>,
    pub busy: bool,
}

/// Should the agent write first now, and if not, when to look again?
pub fn daily_hello(s: &HelloSituation, cfg: &ProactivityConfig) -> Verdict {
    let Some(hour) = cfg.hello_hour() else { return Verdict::Off };
    if s.turns.iter().filter(|(_, role)| *role == Role::User).count() < MIN_USER_TURNS {
        return Verdict::WhenUserReturns;
    }
    let today = s.now.date();
    let gap = HELLO_GAPS[(s.unanswered as usize).min(HELLO_GAPS.len() - 1)];
    let first = s.last_day.map_or(today, |day| day + Duration::days(gap));
    if first <= today && today.and_time(hour) >= s.in_force_since {
        match hello_today(s, hour, cfg) {
            Some(at) if at <= s.now => return Verdict::Speak,
            Some(at) => return Verdict::AtLocal(at),
            None => {}
        }
    }
    Verdict::AtLocal(hello_time(first.max(today + Duration::days(1)), hour, cfg))
}

/// The moment for today's hello, which may be in the past. `None` when it is too late for one.
fn hello_today(s: &HelloSituation, hour: NaiveTime, cfg: &ProactivityConfig) -> Option<NaiveDateTime> {
    let planned = hello_time(s.now.date(), hour, cfg);
    // After the clock was set back there can be turns from the future.
    let past = |t: &NaiveDateTime| *t <= s.now;
    let turns = || s.turns.iter().filter(|(t, _)| past(t));
    // A conversation moves the end along with it, if it began in time.
    let end = turns()
        .filter(|(_, role)| *role != Role::Proactive)
        .fold(planned + HELLO_LATEST, |end, (t, _)| if *t <= end { end.max(*t + HELLO_LATEST) } else { end });
    let at = [
        turns().next_back().map(|(t, _)| *t + PAUSE),
        s.last_check_in.filter(past).map(|t| t + APART),
        s.last_try.filter(past).map(|t| t + HELLO_RETRY),
        s.coming,
        s.busy.then(|| s.now + BUSY_RECHECK),
    ];
    let at = at.into_iter().flatten().fold(planned, NaiveDateTime::max);
    let at = quiet_until(at.max(s.now), cfg).unwrap_or(at);
    let sent = at.max(s.now);
    (sent <= end && sent.date() == s.now.date()).then_some(at)
}

/// The hour plus a few minutes, but never so many that it becomes quiet time or the next day.
fn hello_time(day: NaiveDate, hour: NaiveTime, cfg: &ProactivityConfig) -> NaiveDateTime {
    let hour = day.and_time(hour);
    let minutes = (varied(hour.and_utc()) % (HELLO_SPREAD + 1)) as i64;
    let fits = |t: &NaiveDateTime| t.date() == day && quiet_until(*t, cfg).is_none();
    (0..=minutes).rev().map(|m| hour + Duration::minutes(m)).find(fits).unwrap_or(hour)
}

/// Until when an idle check-in waits, so that the user does not get it and the hello within
/// a short time. `hello` is the verdict of `daily_hello`.
pub fn apart_from_hello(hello: Verdict, last: Option<NaiveDateTime>, now: NaiveDateTime) -> Option<NaiveDateTime> {
    match hello {
        Verdict::AtLocal(t) if t - now < APART => Some(t + APART),
        _ => last.map(|t| t + APART).filter(|t| *t > now),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap()
    }

    fn cfg() -> ProactivityConfig {
        ProactivityConfig::default() // 3 a day, quiet 22:00 to 08:00
    }

    /// Midday, a conversation that ended five hours ago.
    fn quiet_afternoon() -> Situation {
        let now = local("2026-12-28T15:00").and_utc();
        Situation {
            now,
            local: now.naive_utc(),
            running_since: now - Duration::hours(8),
            user_turns: 4,
            last_turn: Some(now - Duration::hours(5)),
            unanswered: false,
            busy: false,
            last_silence: None,
            check_ins_today: 0,
            hold_until: None,
        }
    }

    #[test]
    fn quiet_hours_over_midnight() {
        let gate = |t: &str| check_in_gate(local(t), 0, &cfg());
        assert_eq!(gate("2026-12-28T21:59"), Gate::Open);
        assert_eq!(gate("2026-12-28T22:00"), Gate::Until(local("2026-12-29T08:00")));
        assert_eq!(gate("2026-12-29T00:30"), Gate::Until(local("2026-12-29T08:00")));
        assert_eq!(gate("2026-12-29T07:59"), Gate::Until(local("2026-12-29T08:00")));
        assert_eq!(gate("2026-12-29T08:00"), Gate::Open);
    }

    #[test]
    fn quiet_hours_within_a_day_none_and_unreadable() {
        let with = |s: &str, e: &str, t: &str| {
            let c = ProactivityConfig { quiet_start: s.into(), quiet_end: e.into(), ..cfg() };
            check_in_gate(local(t), 0, &c)
        };
        assert_eq!(with("13:00", "14:00", "2026-12-28T13:30"), Gate::Until(local("2026-12-28T14:00")));
        assert_eq!(with("13:00", "14:00", "2026-12-28T23:30"), Gate::Open);
        assert_eq!(with("00:00", "00:00", "2026-12-28T03:00"), Gate::Open);
        assert_eq!(with("late", "08:00", "2026-12-28T03:00"), Gate::Until(local("2026-12-28T08:00")));
    }

    #[test]
    fn the_daily_limit_lasts_until_midnight() {
        let noon = local("2026-12-28T12:00");
        assert_eq!(check_in_gate(noon, 2, &cfg()), Gate::Open);
        assert_eq!(check_in_gate(noon, 3, &cfg()), Gate::Until(local("2026-12-29T00:00")));
        let none = ProactivityConfig { max_check_ins_per_day: 0, ..cfg() };
        let off = ProactivityConfig { check_ins: false, ..cfg() };
        assert_eq!(check_in_gate(noon, 0, &none), Gate::Off);
        assert_eq!(check_in_gate(noon, 0, &off), Gate::Off);
    }

    #[test]
    fn idle_speaks_only_when_everything_allows_it() {
        let ok = quiet_afternoon();
        let now = ok.now;
        let ask = |s: Situation| idle_check_in(&s, &cfg());
        assert_eq!(ask(ok.clone()), Verdict::Speak);
        assert_eq!(ask(Situation { unanswered: true, ..ok.clone() }), Verdict::WhenUserReturns);
        assert_eq!(ask(Situation { user_turns: 1, ..ok.clone() }), Verdict::WhenUserReturns);
        assert_eq!(ask(Situation { last_turn: None, ..ok.clone() }), Verdict::WhenUserReturns);
        assert_eq!(ask(Situation { busy: true, ..ok.clone() }), Verdict::At(now + BUSY_RECHECK));
        assert_eq!(
            ask(Situation { check_ins_today: 3, ..ok.clone() }),
            Verdict::AtLocal(local("2026-12-29T00:00"))
        );
        assert_eq!(
            ask(Situation { local: local("2026-12-28T23:00"), ..ok.clone() }),
            Verdict::AtLocal(local("2026-12-29T08:00"))
        );
        let off = ProactivityConfig { check_ins: false, ..cfg() };
        assert_eq!(idle_check_in(&ok, &off), Verdict::Off);
    }

    #[test]
    fn idle_waits_a_varied_while() {
        let ok = quiet_afternoon();
        let mut seen = std::collections::HashSet::new();
        for minute in 0..50 {
            let last = ok.now - Duration::minutes(minute % 40);
            let s = Situation { last_turn: Some(last), ..ok.clone() };
            let Verdict::At(due) = idle_check_in(&s, &cfg()) else { panic!("too early to speak") };
            assert!(due - last >= IDLE_MIN && due - last <= IDLE_MAX, "{}", due - last);
            assert_eq!(idle_check_in(&Situation { now: due, ..s }, &cfg()), Verdict::Speak);
            seen.insert(due - last);
        }
        assert!(seen.len() > 20, "the pace should vary");
    }

    #[test]
    fn an_idle_check_in_keeps_away_from_the_hello() {
        let ok = quiet_afternoon();
        let held = Situation { hold_until: Some(ok.now + Duration::hours(1)), ..ok.clone() };
        assert_eq!(idle_check_in(&held, &cfg()), Verdict::At(ok.now + Duration::hours(1)));

        let noon = local("2026-12-28T12:00");
        let until = |hello, last| apart_from_hello(hello, last, noon);
        assert_eq!(until(Verdict::AtLocal(local("2026-12-28T14:00")), None), Some(local("2026-12-28T17:00")));
        assert_eq!(until(Verdict::AtLocal(local("2026-12-28T19:30")), None), None);
        assert_eq!(until(Verdict::WhenUserReturns, Some(local("2026-12-28T10:00"))), Some(local("2026-12-28T13:00")));
        assert_eq!(until(Verdict::Off, Some(local("2026-12-28T08:00"))), None);
    }

    // ── The daily hello ──

    fn hello_cfg() -> ProactivityConfig {
        ProactivityConfig { daily_hello: true, ..cfg() } // at 19:30
    }

    /// A conversation yesterday, and the hello has been on for long.
    fn evening(now: &str) -> HelloSituation {
        let yesterday = local("2026-12-27T20:00");
        HelloSituation {
            now: local(now),
            turns: [Role::User, Role::Assistant, Role::User, Role::Assistant].map(|r| (yesterday, r)).into(),
            in_force_since: local("2026-12-01T12:00"),
            last_day: None,
            unanswered: 0,
            last_check_in: None,
            coming: None,
            last_try: None,
            busy: false,
        }
    }

    fn at(verdict: Verdict) -> NaiveDateTime {
        match verdict {
            Verdict::AtLocal(t) => t,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_hello_comes_at_its_hour_and_a_few_varied_minutes() {
        let mut minutes = std::collections::HashSet::new();
        for day in 0..30 {
            let morning = local("2026-12-28T09:00") + Duration::days(day);
            let s = HelloSituation { now: morning, ..evening("2026-12-28T09:00") };
            let t = at(daily_hello(&s, &hello_cfg()));
            let late = t - morning.date().and_hms_opt(19, 30, 0).unwrap();
            assert!((0..10).contains(&late.num_minutes()), "{late}");
            assert_eq!(daily_hello(&HelloSituation { now: t, ..s }, &hello_cfg()), Verdict::Speak);
            minutes.insert(late);
        }
        assert!(minutes.len() > 4, "the minutes should vary");
    }

    #[test]
    fn the_varied_minutes_never_reach_quiet_hours_or_the_next_day() {
        for day in 0..30 {
            let now = local("2026-12-28T09:00") + Duration::days(day);
            let ask = |hour: &str, quiet: &str| {
                let c = ProactivityConfig { hello_time: hour.into(), quiet_start: quiet.into(), ..hello_cfg() };
                at(daily_hello(&HelloSituation { now, ..evening("2026-12-28T09:00") }, &c))
            };
            assert!(ask("21:57", "22:00") < now.date().and_hms_opt(22, 0, 0).unwrap());
            assert_eq!(ask("23:57", "00:30").date(), now.date());
        }
    }

    #[test]
    fn what_holds_the_hello_back() {
        let ask = |s: HelloSituation| daily_hello(&s, &hello_cfg());
        let ok = evening("2026-12-28T20:00");
        let tomorrow = local("2026-12-29T00:00").date();
        assert_eq!(ask(ok.clone()), Verdict::Speak);
        assert_eq!(ask(HelloSituation { turns: vec![], ..ok.clone() }), Verdict::WhenUserReturns);
        assert_eq!(at(ask(HelloSituation { busy: true, ..ok.clone() })), ok.now + BUSY_RECHECK);
        assert_eq!(at(ask(HelloSituation { last_try: Some(ok.now), ..ok.clone() })), ok.now + HELLO_RETRY);
        assert_eq!(at(ask(HelloSituation { coming: Some(local("2026-12-28T20:15")), ..ok.clone() })), local("2026-12-28T20:15"));
        // Already written today, chosen after today's hour, or a check-in just before.
        for not_today in [
            HelloSituation { last_day: Some(ok.now.date()), ..ok.clone() },
            HelloSituation { in_force_since: local("2026-12-28T19:31"), ..ok.clone() },
            HelloSituation { last_check_in: Some(local("2026-12-28T19:00")), ..ok.clone() },
        ] {
            assert_eq!(at(ask(not_today)).date(), tomorrow);
        }
        assert_eq!(ask(HelloSituation { last_check_in: Some(local("2026-12-28T14:00")), ..ok.clone() }), Verdict::Speak);
        for off in [ProactivityConfig { check_ins: false, ..hello_cfg() }, cfg()] {
            assert_eq!(daily_hello(&ok, &off), Verdict::Off);
        }
        let no_limit = ProactivityConfig { max_check_ins_per_day: 0, ..hello_cfg() };
        assert_eq!(daily_hello(&ok, &no_limit), Verdict::Speak, "it has a switch of its own");
    }

    #[test]
    fn a_late_hello_is_still_welcome_but_not_hours_late() {
        assert_eq!(daily_hello(&evening("2026-12-28T20:50"), &hello_cfg()), Verdict::Speak);
        assert_eq!(at(daily_hello(&evening("2026-12-28T21:20"), &hello_cfg())).date(), local("2026-12-29T00:00").date());
    }

    #[test]
    fn a_conversation_puts_the_hello_off_until_a_real_pause() {
        let late = ProactivityConfig { quiet_start: "23:59".into(), ..hello_cfg() };
        let talk = |now: &str, from: &str, minutes: i64| {
            let mut s = evening(now);
            s.turns.extend((0..=minutes / 10).map(|i| (local(from) + Duration::minutes(i * 10), Role::User)));
            daily_hello(&s, &late)
        };
        // Talking from 19:20 to 21:40.
        assert_eq!(at(talk("2026-12-28T21:41", "2026-12-28T19:20", 140)), local("2026-12-28T22:10"));
        assert_eq!(talk("2026-12-28T22:10", "2026-12-28T19:20", 140), Verdict::Speak);
        // One that began when it was already too late changes nothing.
        assert_eq!(at(talk("2026-12-28T22:40", "2026-12-28T21:30", 30)).date(), local("2026-12-29T00:00").date());
        // Quiet hours and midnight end the evening.
        let mut s = evening("2026-12-28T21:50");
        s.turns.push((local("2026-12-28T21:45"), Role::User));
        assert_eq!(at(daily_hello(&s, &hello_cfg())).date(), local("2026-12-29T00:00").date());
    }

    #[test]
    fn unanswered_hellos_come_less_often() {
        let after = |n: u32| {
            let s = HelloSituation { last_day: Some(local("2026-12-28T00:00").date()), unanswered: n, ..evening("2026-12-28T20:00") };
            (at(daily_hello(&s, &hello_cfg())).date() - s.last_day.unwrap()).num_days()
        };
        assert_eq!([0, 1, 2, 3, 4, 5, 50].map(after), [1, 1, 2, 4, 7, 7, 7]);
    }

    #[test]
    fn the_record_follows_the_settings_and_survives_a_wrong_clock() {
        let now = local("2026-12-28T20:00").and_utc();
        let today = now.date_naive();
        let hour = |h| NaiveTime::from_hms_opt(h, 0, 0);
        let on = HelloLog::default().settled(now, today, hour(19));
        assert_eq!(on.in_force, Some(InForce { hour: hour(19).unwrap(), since: now }));
        let later = now + Duration::hours(5);
        assert_eq!(on.settled(later, today, hour(19)), on, "nothing changed");
        assert_eq!(on.settled(later, today, hour(20)).in_force.unwrap().since, later);
        assert_eq!(on.settled(later, today, None).in_force, None);
        assert_eq!(on.settled(now - Duration::hours(3), today, hour(19)).in_force.unwrap().since, now - Duration::hours(3));

        let last = |days| HelloLog {
            last: Some(LastHello { day: today + Duration::days(days), at: now + Duration::days(days), unanswered: 1 }),
            ..on.clone()
        };
        assert_eq!(last(300).settled(now, today, hour(19)).last.unwrap().day, today);
        assert_eq!(last(1).settled(now, today, hour(19)).last.unwrap().day, today + Duration::days(1), "another time zone");
        assert_eq!(last(-1).unanswered(Some(now)), 0);
        assert_eq!(last(-1).unanswered(Some(now - Duration::days(2))), 1);
    }

    #[test]
    fn an_hour_within_the_quiet_hours_is_refused() {
        let with = |hour: &str, start: &str, on: bool| {
            ProactivityConfig { daily_hello: on, hello_time: hour.into(), quiet_start: start.into(), ..cfg() }.validate()
        };
        assert!(with("19:30", "22:00", true).is_ok());
        for (hour, start) in [("22:30", "22:00"), ("07:59", "22:00"), ("19:30", "19:00")] {
            let e = with(hour, start, true).unwrap_err();
            assert!(e.contains(hour) && e.contains(start) && e.contains("quiet hours"), "{e}");
            assert!(with(hour, start, false).is_ok(), "no matter while it is off");
        }
        assert!(with("7 pm", "22:00", false).is_err());
    }

    #[test]
    fn starting_the_app_is_not_idleness_and_silence_backs_off() {
        let ok = quiet_afternoon();
        let just_opened = Situation { running_since: ok.now, ..ok.clone() };
        assert!(matches!(idle_check_in(&just_opened, &cfg()), Verdict::At(t) if t >= ok.now + IDLE_MIN));
        let declined = Situation { last_silence: Some(ok.now), ..ok.clone() };
        assert!(matches!(idle_check_in(&declined, &cfg()), Verdict::At(t) if t >= ok.now + IDLE_MIN * AFTER_SILENCE));
    }
}
