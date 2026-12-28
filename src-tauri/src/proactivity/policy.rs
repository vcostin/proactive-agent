//! When the agent may speak without being asked. Pure functions, no clock or storage.

use chrono::{DateTime, Duration, NaiveDateTime, NaiveTime, Utc};

use crate::config::ProactivityConfig;

/// Quiet time before an idle check-in: somewhere between these, different every time.
const IDLE_MIN: Duration = Duration::minutes(45);
const IDLE_MAX: Duration = Duration::minutes(150);
/// How much longer to wait after the model found nothing worth saying.
const AFTER_SILENCE: i32 = 3;
/// Fewer messages from the user than this is not a conversation yet.
const MIN_USER_TURNS: usize = 2;
const BUSY_RECHECK: Duration = Duration::minutes(1);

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
        for t in [&self.quiet_start, &self.quiet_end] {
            if parse_hm(t).is_none() {
                return Err(format!("\"{t}\" is not a time. Use HH:MM, for example 22:00."));
            }
        }
        Ok(())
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
    let mixed = (last_turn.timestamp() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
    let span = (IDLE_MAX - IDLE_MIN).num_seconds() as u64;
    IDLE_MIN + Duration::seconds((mixed % (span + 1)) as i64)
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
    fn starting_the_app_is_not_idleness_and_silence_backs_off() {
        let ok = quiet_afternoon();
        let just_opened = Situation { running_since: ok.now, ..ok.clone() };
        assert!(matches!(idle_check_in(&just_opened, &cfg()), Verdict::At(t) if t >= ok.now + IDLE_MIN));
        let declined = Situation { last_silence: Some(ok.now), ..ok.clone() };
        assert!(matches!(idle_check_in(&declined, &cfg()), Verdict::At(t) if t >= ok.now + IDLE_MIN * AFTER_SILENCE));
    }
}
