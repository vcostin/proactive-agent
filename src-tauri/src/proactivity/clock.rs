//! Wall-clock time, local time and waiting, behind one trait so tests need no real waiting.

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use chrono::{DateTime, Duration, Local, MappedLocalTime, NaiveDateTime, TimeZone, Utc};

use super::When;

/// A time this far in the past still counts as "now": the model may take a while to
/// answer, and local times have no seconds.
const GRACE: Duration = Duration::minutes(2);
const MAX_DAYS_AHEAD: i64 = 366;

#[async_trait]
pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
    fn to_local(&self, t: DateTime<Utc>) -> NaiveDateTime;
    fn from_local(&self, t: NaiveDateTime) -> MappedLocalTime<DateTime<Utc>>;
    /// Returns when the wall clock reaches `t`, also across suspend. May return early
    /// (for example when the clock is set), so callers must look at the time again.
    async fn sleep_until(&self, t: DateTime<Utc>);
}

pub struct SystemClock;

#[async_trait]
impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }

    fn to_local(&self, t: DateTime<Utc>) -> NaiveDateTime {
        t.with_timezone(&Local).naive_local()
    }

    fn from_local(&self, t: NaiveDateTime) -> MappedLocalTime<DateTime<Utc>> {
        Local.from_local_datetime(&t).map(|t| t.with_timezone(&Utc))
    }

    async fn sleep_until(&self, t: DateTime<Utc>) {
        #[cfg(target_os = "linux")]
        if wall_clock_timer(t).await.is_ok() {
            return;
        }
        // Ordinary timers stand still during suspend, so never sleep for long at once.
        while let Ok(left) = (t - Utc::now()).to_std() {
            if left.is_zero() {
                return;
            }
            tokio::time::sleep(left.min(std::time::Duration::from_secs(30))).await;
        }
    }
}

/// A kernel timer on the wall clock: it fires right after resume when `t` passed during
/// suspend, and is cancelled (which also wakes us) when the clock is set.
#[cfg(target_os = "linux")]
async fn wall_clock_timer(t: DateTime<Utc>) -> std::io::Result<()> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use tokio::io::{unix::AsyncFd, Interest};

    let raw = unsafe {
        libc::timerfd_create(libc::CLOCK_REALTIME, libc::TFD_NONBLOCK | libc::TFD_CLOEXEC)
    };
    if raw < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    let zero = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    let spec = libc::itimerspec {
        it_interval: zero,
        // All zeroes would disarm the timer.
        it_value: libc::timespec {
            tv_sec: t.timestamp().max(1) as libc::time_t,
            tv_nsec: t.timestamp_subsec_nanos().min(999_999_999) as libc::c_long,
        },
    };
    let flags = libc::TFD_TIMER_ABSTIME | libc::TFD_TIMER_CANCEL_ON_SET;
    if unsafe { libc::timerfd_settime(fd.as_raw_fd(), flags, &spec, std::ptr::null_mut()) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let _ = AsyncFd::with_interest(fd, Interest::READABLE)?.readable().await?;
    Ok(())
}

/// Turn what the model asked for into an instant. The error text is read by the model.
pub fn resolve(clock: &dyn Clock, when: &When) -> Result<DateTime<Utc>> {
    let now = clock.now();
    let at = match when {
        When::AfterMinutes(m) => {
            if !m.is_finite() || *m <= 0.0 {
                bail!(
                    "The number of minutes must be greater than 0. To say something right now, \
                     say it in your reply instead. {}",
                    now_line(clock)
                );
            }
            if *m > (MAX_DAYS_AHEAD * 24 * 60) as f64 {
                bail!(too_far(clock));
            }
            now + Duration::milliseconds((m * 60_000.0).round() as i64)
        }
        When::AtLocal(text) => local_instant(clock, parse_local(clock, text)?, now)?,
    };
    if at < now - GRACE {
        bail!(
            "{} has already passed. {} Choose a later time, or ask the user which day they mean.",
            clock.to_local(at).format("%Y-%m-%dT%H:%M (%A)"),
            now_line(clock)
        );
    }
    if at > now + Duration::days(MAX_DAYS_AHEAD) {
        bail!(too_far(clock));
    }
    Ok(at.max(now))
}

pub fn now_line(clock: &dyn Clock) -> String {
    format!("The current local time is {}.", clock.to_local(clock.now()).format("%Y-%m-%dT%H:%M (%A)"))
}

fn too_far(clock: &dyn Clock) -> String {
    format!(
        "That is more than {MAX_DAYS_AHEAD} days away. Choose a nearer date, or tell the user it \
         is too far ahead. {}",
        now_line(clock)
    )
}

fn parse_local(clock: &dyn Clock, text: &str) -> Result<NaiveDateTime> {
    let text = text.trim();
    ["%Y-%m-%dT%H:%M", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M:%S"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(text, f).ok())
        .ok_or_else(|| {
            anyhow!(
                "The time could not be read. Write the user's local date and time as \
                 YYYY-MM-DDTHH:MM, for example {}, with no time zone at the end. {}",
                clock.to_local(clock.now() + Duration::days(1)).format("%Y-%m-%dT%H:%M"),
                now_line(clock)
            )
        })
}

/// Local time to instant. A time skipped when the clocks go forward moves on by the size
/// of the jump (02:30 becomes 03:30). A time that happens twice means the first one that
/// is still ahead.
fn local_instant(clock: &dyn Clock, t: NaiveDateTime, now: DateTime<Utc>) -> Result<DateTime<Utc>> {
    match clock.from_local(t) {
        MappedLocalTime::Single(at) => return Ok(at),
        MappedLocalTime::Ambiguous(first, second) => {
            return Ok(if first >= now - GRACE { first } else { second });
        }
        MappedLocalTime::None => {}
    }
    (1..=26)
        .map(Duration::hours)
        .find_map(|d| Some(clock.from_local(t.checked_sub_signed(d)?).latest()? + d))
        .ok_or_else(|| anyhow!("That local time does not exist. {}", now_line(clock)))
}

/// For our own wake-up times, where "about then" is good enough.
pub fn local_or_later(clock: &dyn Clock, t: NaiveDateTime) -> DateTime<Utc> {
    let now = clock.now();
    local_instant(clock, t, now).unwrap_or(now + Duration::hours(1))
}

#[cfg(test)]
pub mod fake {
    use super::*;
    use chrono_tz::Tz;
    use std::sync::Mutex;
    use tokio::time::Instant;

    /// Follows tokio's paused test clock, so waiting is instant, plus jumps that the
    /// running timers do not notice, like suspend.
    pub struct FakeClock {
        zone: Tz,
        base: Mutex<(DateTime<Utc>, Instant)>,
    }

    impl FakeClock {
        pub fn at(zone: Tz, local: &str) -> Self {
            let t = NaiveDateTime::parse_from_str(local, "%Y-%m-%dT%H:%M").unwrap();
            let t = zone.from_local_datetime(&t).earliest().unwrap().with_timezone(&Utc);
            Self { zone, base: Mutex::new((t, Instant::now())) }
        }

        pub fn jump(&self, by: Duration) {
            self.base.lock().unwrap().0 += by;
        }
    }

    #[async_trait]
    impl Clock for FakeClock {
        fn now(&self) -> DateTime<Utc> {
            let (t, since) = *self.base.lock().unwrap();
            t + Duration::from_std(since.elapsed()).unwrap()
        }
        fn to_local(&self, t: DateTime<Utc>) -> NaiveDateTime {
            t.with_timezone(&self.zone).naive_local()
        }
        fn from_local(&self, t: NaiveDateTime) -> MappedLocalTime<DateTime<Utc>> {
            self.zone.from_local_datetime(&t).map(|t| t.with_timezone(&Utc))
        }
        async fn sleep_until(&self, t: DateTime<Utc>) {
            while let Ok(left) = (t - self.now()).to_std() {
                if left.is_zero() {
                    return;
                }
                // Short naps, so that a jump is noticed like the real timer notices it.
                tokio::time::sleep(left.min(std::time::Duration::from_secs(5))).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakeClock;
    use super::*;
    use chrono_tz::Europe::{Bucharest, London};

    fn at(clock: &FakeClock, local: &str) -> Result<String> {
        resolve(clock, &When::AtLocal(local.into())).map(|t| t.format("%Y-%m-%dT%H:%MZ").to_string())
    }

    #[tokio::test]
    async fn local_times_use_the_offset_of_that_day() {
        let c = FakeClock::at(Bucharest, "2026-03-28T12:00");
        assert_eq!(at(&c, "2026-03-28T17:30").unwrap(), "2026-03-28T15:30Z");
        assert_eq!(at(&c, "2026-03-29 17:30:00").unwrap(), "2026-03-29T14:30Z");
    }

    #[tokio::test]
    async fn a_time_skipped_by_daylight_saving_moves_past_the_jump() {
        let c = FakeClock::at(Bucharest, "2026-03-28T12:00");
        // 03:00 to 04:00 does not exist: 03:30 becomes 04:30 summer time.
        assert_eq!(at(&c, "2026-03-29T03:30").unwrap(), "2026-03-29T01:30Z");
    }

    #[tokio::test]
    async fn a_repeated_time_means_the_next_one_still_ahead() {
        let c = FakeClock::at(London, "2026-10-24T12:00");
        assert_eq!(at(&c, "2026-10-25T01:30").unwrap(), "2026-10-25T00:30Z");
        c.jump(Duration::minutes(13 * 60 + 45)); // the first 01:30 was 15 minutes ago
        assert_eq!(at(&c, "2026-10-25T01:30").unwrap(), "2026-10-25T01:30Z");
    }

    #[tokio::test]
    async fn errors_tell_the_model_what_to_do_and_what_time_it_is() {
        let c = FakeClock::at(Bucharest, "2026-12-28T18:02");
        let bad = [
            When::AtLocal("2026-12-28T17:30".into()),
            When::AtLocal("2031-01-01T10:00".into()),
            When::AtLocal("tomorrow at 10".into()),
            When::AtLocal("2026-12-29T10:00:00Z".into()),
            When::AtLocal(String::new()),
            When::AfterMinutes(0.0),
            When::AfterMinutes(-5.0),
            When::AfterMinutes(f64::NAN),
            When::AfterMinutes(f64::INFINITY),
            When::AfterMinutes(1e300),
        ];
        for when in bad {
            let e = resolve(&c, &when).unwrap_err().to_string();
            assert!(e.contains("2026-12-28T18:02 (Monday)"), "{when:?}: {e}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_current_minute_is_not_in_the_past() {
        let c = FakeClock::at(Bucharest, "2026-12-28T17:30");
        c.jump(Duration::seconds(40));
        assert_eq!(resolve(&c, &When::AtLocal("2026-12-28T17:30".into())).unwrap(), c.now());
        assert_eq!(resolve(&c, &When::AfterMinutes(0.5)).unwrap(), c.now() + Duration::seconds(30));
    }

    #[tokio::test]
    async fn the_real_timer_fires_on_the_wall_clock() {
        let t = Utc::now() + Duration::milliseconds(60);
        SystemClock.sleep_until(t).await;
        assert!(Utc::now() >= t);
        SystemClock.sleep_until(Utc::now() - Duration::hours(1)).await;
    }
}
