//! The time as the user sees it. Injected, so tests and evaluations can fix it.

use chrono::{DateTime, FixedOffset, Local, Utc};

pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
    /// `t` on the user's wall clock, using the offset in force at that moment.
    fn local(&self, t: DateTime<Utc>) -> DateTime<FixedOffset>;

    fn now_local(&self) -> DateTime<FixedOffset> {
        self.local(self.now())
    }
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
    fn local(&self, t: DateTime<Utc>) -> DateTime<FixedOffset> {
        t.with_timezone(&Local).fixed_offset()
    }
}
