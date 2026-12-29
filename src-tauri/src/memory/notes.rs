//! Notes about discussions: what one was about, what was said and what stayed open.

use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::store::parse_ts;
use super::MemoryStore;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    /// What it was about, in a few words.
    pub topic: String,
    /// What the user thinks, what the agent said and what was agreed, in a few sentences.
    pub summary: String,
    /// What stayed open and is worth coming back to. `None` if nothing did, or once settled.
    pub open: Option<String>,
    /// How often the agent came back to it without being asked, and when it last did.
    pub raised: u32,
    pub raised_at: Option<DateTime<Utc>>,
}

impl MemoryStore {
    pub fn add_note(&self, note: &Note) -> Result<()> {
        self.with_db(|db| {
            db.execute(
                "INSERT INTO notes (id, started_at, ended_at, topic, summary, open, raised, raised_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    note.id,
                    note.started_at.to_rfc3339(),
                    note.ended_at.to_rfc3339(),
                    note.topic,
                    note.summary,
                    note.open,
                    note.raised,
                    note.raised_at.map(|t| t.to_rfc3339()),
                ],
            )?;
            Ok(())
        })
    }

    /// All notes, newest first.
    pub fn list_notes(&self) -> Result<Vec<Note>> {
        self.with_db(|db| {
            let mut stmt = db.prepare_cached(
                "SELECT id, started_at, ended_at, topic, summary, open, raised, raised_at FROM notes
                 ORDER BY ended_at DESC, seq DESC",
            )?;
            let notes = stmt.query_map([], |r| {
                Ok(Note {
                    id: r.get(0)?,
                    started_at: parse_ts(&r.get::<_, String>(1)?),
                    ended_at: parse_ts(&r.get::<_, String>(2)?),
                    topic: r.get(3)?,
                    summary: r.get(4)?,
                    open: r.get(5)?,
                    raised: r.get(6)?,
                    raised_at: r.get::<_, Option<String>>(7)?.map(|t| parse_ts(&t)),
                })
            })?;
            Ok(notes.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// The agent has come back to this one on its own.
    pub fn mark_raised(&self, id: &str, at: DateTime<Utc>) -> Result<()> {
        self.with_db(|db| {
            db.execute("UPDATE notes SET raised = raised + 1, raised_at = ?2 WHERE id = ?1", params![id, at.to_rfc3339()])?;
            Ok(())
        })
    }
}
