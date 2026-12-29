//! Notes about discussions: what one was about, what was said and what stayed open.

use anyhow::Result;
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use super::store::{bump_revision, insert_passages, parse_ts};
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
        self.with_tx(|db| insert_note(db, note).map(drop))
    }

    /// All notes, newest first.
    pub fn list_notes(&self) -> Result<Vec<Note>> {
        self.with_db(notes)
    }

    /// Delete a note for good: its discussion is not noted again. Returns false when there is
    /// no such note.
    pub fn forget_note(&self, id: &str) -> Result<bool> {
        self.with_tx(|db| {
            let found = db.execute("DELETE FROM notes WHERE id = ?1", [id])? > 0;
            if found {
                bump_revision(db)?;
            }
            Ok(found)
        })
    }

    /// `found`, followed by the newest `limit` notes that are not among them.
    pub fn with_newest_notes(&self, mut found: Vec<Note>, limit: usize) -> Result<Vec<Note>> {
        for note in self.list_notes()?.into_iter().take(limit) {
            if !found.iter().any(|n| n.id == note.id) {
                found.push(note);
            }
        }
        Ok(found)
    }

    /// The agent has come back to this one on its own.
    pub fn mark_raised(&self, id: &str, at: DateTime<Utc>) -> Result<()> {
        self.with_db(|db| {
            db.execute("UPDATE notes SET raised = raised + 1, raised_at = ?2 WHERE id = ?1", params![id, at.to_rfc3339()])?;
            Ok(())
        })
    }
}

const COLUMNS: &str = "id, started_at, ended_at, topic, summary, open, raised, raised_at";

/// Returns the new passages, which still need vectors. What is open is not part of them,
/// because it changes.
pub(super) fn insert_note(db: &Connection, note: &Note) -> Result<Vec<(i64, String)>> {
    db.execute(
        &format!("INSERT INTO notes ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"),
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
    insert_passages(db, "note_seq", db.last_insert_rowid(), &format!("{}. {}", note.topic, note.summary))
}

/// Newest first.
pub(super) fn notes(db: &Connection) -> Result<Vec<Note>> {
    Ok(db
        .prepare_cached(&format!("SELECT {COLUMNS} FROM notes ORDER BY ended_at DESC, seq DESC"))?
        .query_map([], row_to_note)?
        .collect::<rusqlite::Result<_>>()?)
}

pub(super) fn load_note(db: &Connection, seq: i64) -> Result<Note> {
    Ok(db.prepare_cached(&format!("SELECT {COLUMNS} FROM notes WHERE seq = ?1"))?.query_row([seq], row_to_note)?)
}

fn row_to_note(r: &rusqlite::Row<'_>) -> rusqlite::Result<Note> {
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
}
