//! The time as the user sees it, with the UTC offset in force at that moment.

use chrono::{DateTime, FixedOffset, Offset, Utc};

pub use crate::proactivity::{Clock, SystemClock};

pub trait LocalTime: Clock {
    fn local(&self, t: DateTime<Utc>) -> DateTime<FixedOffset> {
        let seconds = (self.to_local(t) - t.naive_utc()).num_seconds();
        let offset = FixedOffset::east_opt(seconds as i32).unwrap_or(Utc.fix());
        t.with_timezone(&offset)
    }

    fn now_local(&self) -> DateTime<FixedOffset> {
        self.local(self.now())
    }
}

impl<C: Clock + ?Sized> LocalTime for C {}
