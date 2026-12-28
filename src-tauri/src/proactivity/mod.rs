//! Shared contract between the conversation loop (which schedules follow-ups and
//! writes proactive messages) and the engine that decides when they are delivered.

//!
//! Delivery guarantee: a follow-up leaves the durable queue only once its message has
//! been shown in the chat or as a desktop notification, so a crash can repeat a message
//! but never lose one. See `engine` for how repeats are kept to the same chat turn.

mod book;
mod clock;
pub(crate) mod desktop;
mod engine;
mod policy;

pub use clock::{Clock, SystemClock};
pub use engine::{verbatim, History, Proactivity};

use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::memory::StoredTurn;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FollowupKind {
    /// The user asked for it. Fires on time, whatever the quiet hours.
    Reminder,
    /// The agent's own idea. Subject to quiet hours and the daily limit.
    CheckIn,
}

/// Something the agent intends to say later.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Followup {
    pub id: String,
    pub kind: FollowupKind,
    /// What to say, in the agent's words. Used verbatim if the model is unavailable.
    pub message: String,
    /// Why it was scheduled, so the message can be written in context when it fires.
    pub reason: String,
    pub fire_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

/// When a follow-up should fire, as the model expresses it. Code does the date arithmetic.
#[derive(Debug, Clone, PartialEq)]
pub enum When {
    AfterMinutes(f64),
    /// Local wall-clock time, `YYYY-MM-DDTHH:MM`.
    AtLocal(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewFollowup {
    pub kind: FollowupKind,
    pub message: String,
    pub reason: String,
    pub when: When,
}

/// Durable list of pending follow-ups. The conversation loop's tools call this.
#[async_trait]
pub trait FollowupBook: Send + Sync {
    /// Errors are shown to the model so it can correct itself (e.g. "that time has passed").
    async fn schedule(&self, new: NewFollowup) -> Result<Followup>;
    async fn pending(&self) -> Vec<Followup>;
    async fn cancel(&self, id: &str) -> Result<bool>;
}

/// Why the agent is about to speak without being spoken to.
#[derive(Debug, Clone, PartialEq)]
pub enum Occasion {
    /// These follow-ups are due, possibly late because the app was closed.
    Due(Vec<Followup>),
    /// The user has been away for a while. The agent may decide to stay silent.
    Idle { since: DateTime<Utc> },
}

/// Writes a proactive message and records it as a `Role::Proactive` turn, so that a
/// reply to it makes sense to the model.
#[async_trait]
pub trait SpeakUp: Send + Sync {
    /// `None` means nothing worth saying. Never `None` for `Occasion::Due`:
    /// fall back to the follow-up's own text when the model cannot be reached.
    async fn speak_up(&self, occasion: Occasion) -> Result<Option<StoredTurn>>;
}

/// Stand-in for the model: repeats follow-ups word for word and never starts a chat.
pub struct PlainSpeaker(pub crate::memory::MemoryStore);

#[async_trait]
impl SpeakUp for PlainSpeaker {
    async fn speak_up(&self, occasion: Occasion) -> Result<Option<StoredTurn>> {
        let Occasion::Due(batch) = occasion else { return Ok(None) };
        let turn = crate::memory::NewTurn {
            role: crate::memory::Role::Proactive,
            content: verbatim(&batch, &SystemClock),
            created_at: Utc::now(),
        };
        self.0.record_turn(turn).await.map(Some)
    }
}
