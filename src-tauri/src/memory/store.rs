use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{schema, text, EmbedError, EmbedKind, EmbedderProfile, EmbeddingService, Note};
use crate::web::WebStep;

/// Who said a turn. Never drop this: unlabeled memories made the model swap roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    /// A message the agent sent on its own initiative.
    Proactive,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Proactive => "proactive",
        }
    }

    pub(super) fn parse(s: &str) -> Self {
        match s {
            "user" => Role::User,
            "proactive" => Role::Proactive,
            _ => Role::Assistant,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NewTurn {
    pub role: Role,
    pub content: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredTurn {
    pub id: String,
    pub role: Role,
    pub content: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fact {
    pub id: String,
    pub text: String,
    pub category: String,
    pub created_at: DateTime<Utc>,
}

/// What memory contributes to one model call, best match first. For a turn longer than one
/// passage, `content` holds only the passage that matched, marked with `…`.
#[derive(Debug, Clone, Default)]
pub struct Recall {
    pub facts: Vec<Fact>,
    pub turns: Vec<StoredTurn>,
    pub notes: Vec<Note>,
}

#[derive(Clone)]
pub struct MemoryStore {
    db: Arc<Mutex<Connection>>,
    pub embedding: Arc<EmbeddingService>,
}

impl MemoryStore {
    /// Open (or create) `<dir>/memory.sqlite3` for the default embedding model.
    pub fn open(dir: &Path, embed_port: u16) -> Result<Self> {
        Self::open_with(dir, embed_port, EmbedderProfile::for_model_file(crate::constants::EMBED_MODEL_FILE))
    }

    /// Open the store for the embedding model the server at `embed_port` is running.
    /// After a change of model, `embed_pending` replaces the old vectors.
    pub fn open_with(dir: &Path, embed_port: u16, profile: EmbedderProfile) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join("memory.sqlite3");
        let conn = open_database(&path).with_context(|| {
            format!(
                "The memory database {} cannot be used. It was left as it is; \
                 move it away or restore a copy, then restart",
                path.display()
            )
        })?;
        Ok(Self {
            db: Arc::new(Mutex::new(conn)),
            embedding: Arc::new(EmbeddingService::new(embed_port, profile)),
        })
    }

    pub(super) fn with_db<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let guard = self.db.lock().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }

    /// Run `f` in one transaction; an error undoes everything it did.
    pub(super) fn with_tx<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        self.with_db(|db| {
            let tx = db.unchecked_transaction()?;
            let out = f(&tx)?;
            tx.commit()?;
            Ok(out)
        })
    }

    /// Save a turn. The text is always kept; `embed_pending` makes up for a missing embedding.
    pub async fn record_turn(&self, turn: NewTurn) -> Result<StoredTurn> {
        let stored = StoredTurn {
            id: Uuid::new_v4().to_string(),
            role: turn.role,
            content: turn.content,
            created_at: turn.created_at,
        };
        let passages = self.with_tx(|db| insert_turn(db, &stored))?;
        self.embed_best_effort(passages).await;
        Ok(stored)
    }

    /// The latest `limit` turns in chronological order.
    pub fn recent_turns(&self, limit: usize) -> Result<Vec<StoredTurn>> {
        self.with_db(|db| {
            // By time, not by insertion: imported turns are older than existing ones.
            let mut stmt = db.prepare(
                "SELECT id, role, content, created_at FROM turns ORDER BY created_at DESC, seq DESC LIMIT ?1",
            )?;
            let mut turns = stmt
                .query_map([limit as i64], row_to_turn)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            turns.reverse();
            Ok(turns)
        })
    }

    /// The latest turns that together have at most `bytes` of text, in chronological order.
    pub fn latest_turns(&self, bytes: usize) -> Result<Vec<StoredTurn>> {
        self.with_db(|db| {
            // Rows are read one by one along the index, so a long history costs nothing.
            let mut stmt = db.prepare_cached(
                "SELECT id, role, content, created_at FROM turns ORDER BY created_at DESC, seq DESC",
            )?;
            let (mut turns, mut size) = (Vec::new(), 0);
            for turn in stmt.query_map([], row_to_turn)? {
                let turn = turn?;
                size += turn.content.len();
                if size > bytes && !turns.is_empty() {
                    break;
                }
                turns.push(turn);
            }
            turns.reverse();
            Ok(turns)
        })
    }

    /// Store a long-term fact. Returns `None` when the same text is already known.
    pub async fn remember(&self, text: &str, category: &str) -> Result<Option<Fact>> {
        self.remember_at(text, category, Utc::now()).await
    }

    pub async fn remember_at(&self, text: &str, category: &str, now: DateTime<Utc>) -> Result<Option<Fact>> {
        let fact = Fact {
            id: Uuid::new_v4().to_string(),
            text: text.trim().to_string(),
            category: category.to_string(),
            created_at: now,
        };
        if fact.text.is_empty() {
            return Ok(None);
        }
        let added = self.with_tx(|db| {
            if facts(db)?.iter().any(|(_, f)| text::same_words(&f.text, &fact.text)) {
                return Ok(None);
            }
            insert_fact(db, &fact).map(Some)
        })?;
        let Some(passages) = added else { return Ok(None) };
        self.embed_best_effort(passages).await;
        Ok(Some(fact))
    }

    /// Everything known about the user, newest first.
    pub fn list_facts(&self) -> Result<Vec<Fact>> {
        self.with_db(|db| Ok(facts(db)?.into_iter().map(|(_, f)| f).collect()))
    }

    /// Delete a fact for good: turns already spoken will not teach it again. Returns false
    /// when there is no such fact.
    pub fn forget_fact(&self, id: &str) -> Result<bool> {
        self.with_tx(|db| {
            let text: Option<String> =
                db.query_row("DELETE FROM facts WHERE id = ?1 RETURNING text", [id], |r| r.get(0)).optional()?;
            let Some(text) = text else { return Ok(false) };
            db.execute(
                "INSERT INTO forgotten (text, through_seq) SELECT ?1, COALESCE(MAX(seq), 0) FROM turns",
                [text],
            )?;
            drop_settled_forgotten(db)?;
            bump_revision(db)?;
            Ok(true)
        })
    }

    /// Compute missing vectors, and those made by another embedding model. Stops early when
    /// `keep_going` returns false. Returns how many passages were embedded.
    pub async fn embed_pending(&self, keep_going: impl Fn() -> bool) -> Result<usize> {
        let mut before = i64::MAX;
        let mut done = 0;
        loop {
            // Newest first: recent memories matter most while a backlog is worked off.
            let batch = self.with_db(|db| {
                Ok(db
                    .prepare(
                        "SELECT id, text FROM passages
                         WHERE id < ?1 AND (embedding IS NULL OR embedder IS NOT ?2)
                         ORDER BY id DESC LIMIT 64",
                    )?
                    .query_map(params![before, self.embedding.profile().id], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<Vec<(i64, String)>>>()?)
            })?;
            let Some((last, _)) = batch.last() else { return Ok(done) };
            before = *last;
            for (id, text) in batch {
                if !keep_going() {
                    return Ok(done);
                }
                match self.embedding.embed(&text, EmbedKind::Document).await {
                    Ok(v) => {
                        self.set_vector(id, &v)?;
                        done += 1;
                    }
                    // One odd text must not keep the others from being embedded.
                    Err(EmbedError::Rejected(e)) => eprintln!("[MEMORY] passage {id} cannot be embedded: {e}"),
                    Err(e) => return Err(e.into()),
                }
            }
        }
    }

    pub(super) async fn embed_best_effort(&self, passages: Vec<(i64, String)>) {
        for (id, text) in passages {
            let Ok(v) = self.embedding.embed(&text, EmbedKind::Document).await else { return };
            if let Err(e) = self.set_vector(id, &v) {
                eprintln!("[MEMORY] could not save an embedding: {e:#}");
            }
        }
    }

    fn set_vector(&self, passage: i64, v: &[f32]) -> Result<()> {
        self.with_db(|db| write_vector(db, passage, v, &self.embedding.profile().id))
    }

    pub fn turn_count(&self) -> Result<u64> {
        self.count("SELECT COUNT(*) FROM turns")
    }

    pub fn fact_count(&self) -> Result<u64> {
        self.count("SELECT COUNT(*) FROM facts")
    }

    fn count(&self, sql: &str) -> Result<u64> {
        self.with_db(|db| Ok(db.query_row(sql, [], |r| r.get::<_, i64>(0))? as u64))
    }

    /// Wipe everything the agent remembers. A distillation in progress discards its result.
    pub fn clear_all(&self) -> Result<()> {
        self.with_tx(|db| {
            db.execute_batch(
                "DELETE FROM turns; DELETE FROM facts; DELETE FROM notes; DELETE FROM forgotten;
                 DELETE FROM meta WHERE key <> 'revision';
                 INSERT INTO passages_fts(passages_fts) VALUES ('rebuild');",
            )?;
            bump_revision(db)
        })?;
        // The wipe is already done; this only removes the old text from the file itself.
        self.with_db(|db| {
            if let Err(e) = db.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);") {
                eprintln!("[MEMORY] could not compact the database after a wipe: {e}");
            }
            Ok(())
        })
    }
}

/// Replies the user ended early. Kept in `meta`, so that turns need no extra column.
impl MemoryStore {
    pub fn mark_stopped(&self, turn_id: &str) -> Result<()> {
        self.with_db(|db| {
            db.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('stopped:' || ?1, '1')", [turn_id])?;
            Ok(())
        })
    }

    /// Ids of all turns marked with `mark_stopped`.
    pub fn stopped_turns(&self) -> Result<std::collections::HashSet<String>> {
        self.with_db(|db| {
            let mut stmt = db.prepare("SELECT substr(key, 9) FROM meta WHERE key LIKE 'stopped:%'")?;
            let ids = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            Ok(ids)
        })
    }
}

/// What was looked up on the internet for a reply. Kept in `meta` as well.
impl MemoryStore {
    /// The agent wrote this turn with text from the internet in its prompt, so it can repeat it.
    pub fn mark_exposed(&self, turn_id: &str) -> Result<()> {
        self.with_db(|db| {
            db.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('exposed:' || ?1, '1')", [turn_id])?;
            Ok(())
        })
    }

    pub fn is_exposed(&self, turn_id: &str) -> Result<bool> {
        self.with_db(|db| {
            let mut stmt = db.prepare_cached("SELECT 1 FROM meta WHERE key IN ('web:' || ?1, 'exposed:' || ?1)")?;
            Ok(stmt.exists([turn_id])?)
        })
    }

    pub fn set_web_steps(&self, turn_id: &str, steps: &[WebStep]) -> Result<()> {
        let json = serde_json::to_string(steps)?;
        self.with_db(|db| {
            db.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('web:' || ?1, ?2)", [turn_id, &json])?;
            Ok(())
        })
    }

    /// By turn id.
    pub fn web_steps(&self) -> Result<std::collections::HashMap<String, Vec<WebStep>>> {
        self.with_db(|db| {
            let mut stmt = db.prepare("SELECT substr(key, 5), value FROM meta WHERE key LIKE 'web:%'")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            // An entry that cannot be read must not take the history with it, but the turn
            // still counts as one that saw the internet.
            Ok(rows.map(|r| r.map(|(id, json)| (id, serde_json::from_str(&json).unwrap_or_default()))).collect::<rusqlite::Result<_>>()?)
        })
    }
}

fn open_database(path: &Path) -> Result<Connection> {
    let mut conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    // Before the first write, so that a damaged file is not altered further.
    let check: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    if check != "ok" {
        anyhow::bail!("it is damaged: {check}");
    }
    // Returns a row, so it cannot go through execute_batch.
    conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
    schema::migrate(&mut conn)?;
    conn.pragma_update(None, "foreign_keys", true)?;
    Ok(conn)
}

/// First text not yet distilled: a byte offset into the content of turn `seq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Position {
    pub seq: i64,
    pub offset: usize,
}

impl Position {
    pub fn load(db: &Connection) -> Result<Self> {
        let saved: Option<String> = db
            .query_row("SELECT value FROM meta WHERE key = 'distilled_to'", [], |r| r.get(0))
            .optional()?;
        let Some(saved) = saved else { return Ok(Self::default()) };
        let (seq, offset) = saved.split_once(':').context("malformed distillation position")?;
        Ok(Self { seq: seq.parse()?, offset: offset.parse()? })
    }

    pub fn save(self, db: &Connection) -> Result<()> {
        db.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('distilled_to', ?1)",
            [format!("{}:{}", self.seq, self.offset)],
        )?;
        drop_settled_forgotten(db)
    }
}

/// First turn that notes about discussions have not dealt with. `None` before the first pass.
pub(super) fn noted_to(db: &Connection) -> Result<Option<i64>> {
    Ok(db
        .query_row("SELECT CAST(value AS INTEGER) FROM meta WHERE key = 'noted_to'", [], |r| r.get(0))
        .optional()?)
}

pub(super) fn set_noted_to(db: &Connection, seq: i64) -> Result<()> {
    db.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('noted_to', ?1)", [seq.to_string()])?;
    drop_settled_forgotten(db)
}

/// A forgotten fact matters until its turns are both distilled and noted.
fn drop_settled_forgotten(db: &Connection) -> Result<()> {
    let handled = Position::load(db)?.seq.min(noted_to(db)?.unwrap_or(0));
    db.execute(
        "DELETE FROM forgotten WHERE through_seq < ?1
         OR NOT EXISTS (SELECT 1 FROM turns WHERE seq >= ?1 AND seq <= through_seq)",
        [handled],
    )?;
    Ok(())
}

/// Facts the user deleted that turns from `seq` on can still mention, with the last such turn.
pub(super) fn forgotten_since(db: &Connection, seq: i64) -> Result<Vec<(String, i64)>> {
    Ok(db
        .prepare("SELECT text, through_seq FROM forgotten WHERE through_seq >= ?1")?
        .query_map([seq], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Changes whenever something is deleted, so work based on older data can notice.
pub(super) fn revision(db: &Connection) -> Result<i64> {
    Ok(db
        .query_row("SELECT CAST(value AS INTEGER) FROM meta WHERE key = 'revision'", [], |r| r.get(0))
        .optional()?
        .unwrap_or(0))
}

pub(super) fn bump_revision(db: &Connection) -> Result<()> {
    let next = revision(db)? + 1;
    db.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('revision', ?1)", [next.to_string()])?;
    Ok(())
}

/// Returns the new passages, which still need vectors.
pub(super) fn insert_turn(db: &Connection, turn: &StoredTurn) -> Result<Vec<(i64, String)>> {
    db.execute(
        "INSERT INTO turns (id, role, content, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![turn.id, turn.role.as_str(), turn.content, turn.created_at.to_rfc3339()],
    )?;
    insert_passages(db, "turn_seq", db.last_insert_rowid(), &turn.content)
}

/// Returns the new passages, which still need vectors.
pub(super) fn insert_fact(db: &Connection, fact: &Fact) -> Result<Vec<(i64, String)>> {
    db.execute(
        "INSERT INTO facts (id, text, category, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![fact.id, fact.text, fact.category, fact.created_at.to_rfc3339()],
    )?;
    insert_passages(db, "fact_seq", db.last_insert_rowid(), &fact.text)
}

pub(super) fn update_fact(db: &Connection, fact: &Fact) -> Result<Vec<(i64, String)>> {
    let seq: i64 = db.query_row(
        "UPDATE facts SET text = ?2, category = ?3, created_at = ?4 WHERE id = ?1 RETURNING seq",
        params![fact.id, fact.text, fact.category, fact.created_at.to_rfc3339()],
        |r| r.get(0),
    )?;
    db.execute("DELETE FROM passages WHERE fact_seq = ?1", [seq])?;
    insert_passages(db, "fact_seq", seq, &fact.text)
}

pub(super) fn write_vector(db: &Connection, passage: i64, v: &[f32], embedder: &str) -> Result<()> {
    db.execute(
        "UPDATE passages SET embedding = ?1, embedder = ?2 WHERE id = ?3",
        params![to_blob(v), embedder, passage],
    )?;
    Ok(())
}

pub(super) fn insert_passages(db: &Connection, owner: &str, seq: i64, body: &str) -> Result<Vec<(i64, String)>> {
    let mut stmt = db.prepare_cached(&format!("INSERT INTO passages ({owner}, text) VALUES (?1, ?2)"))?;
    text::passages(body)
        .into_iter()
        .map(|p| Ok((stmt.insert(params![seq, p])?, p.to_string())))
        .collect()
}

/// All facts with their row numbers, newest first.
pub(super) fn facts(db: &Connection) -> Result<Vec<(i64, Fact)>> {
    Ok(db
        .prepare_cached("SELECT id, text, category, created_at, seq FROM facts ORDER BY created_at DESC, seq DESC")?
        .query_map([], |r| Ok((r.get(4)?, row_to_fact(r)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}

pub(super) fn row_to_turn(r: &rusqlite::Row<'_>) -> rusqlite::Result<StoredTurn> {
    Ok(StoredTurn {
        id: r.get(0)?,
        role: Role::parse(&r.get::<_, String>(1)?),
        content: r.get(2)?,
        created_at: parse_ts(&r.get::<_, String>(3)?),
    })
}

pub(super) fn row_to_fact(r: &rusqlite::Row<'_>) -> rusqlite::Result<Fact> {
    Ok(Fact {
        id: r.get(0)?,
        text: r.get(1)?,
        category: r.get(2)?,
        created_at: parse_ts(&r.get::<_, String>(3)?),
    })
}

pub(super) fn parse_ts(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).map(|t| t.with_timezone(&Utc)).unwrap_or_default()
}

fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub(super) fn from_blob(blob: &[u8]) -> Vec<f32> {
    blob.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

pub(super) fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    let (mut dot, mut aa, mut bb) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        aa += x * x;
        bb += y * y;
    }
    dot / (aa.sqrt() * bb.sqrt()).max(f32::EPSILON)
}
