use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{EmbedKind, EmbeddingService};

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

    fn parse(s: &str) -> Self {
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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

/// What memory contributes to one model call, best match first.
#[derive(Debug, Clone, Default)]
pub struct Recall {
    pub facts: Vec<Fact>,
    pub turns: Vec<StoredTurn>,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS turns (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    id         TEXT NOT NULL UNIQUE,
    role       TEXT NOT NULL,
    content    TEXT NOT NULL,
    created_at TEXT NOT NULL,
    embedding  BLOB
);
CREATE TABLE IF NOT EXISTS facts (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    id         TEXT NOT NULL UNIQUE,
    text       TEXT NOT NULL,
    category   TEXT NOT NULL,
    created_at TEXT NOT NULL,
    embedding  BLOB
);
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
";

#[derive(Clone)]
pub struct MemoryStore {
    db: Arc<Mutex<Connection>>,
    pub embedding: Arc<EmbeddingService>,
}

impl MemoryStore {
    /// Open (or create) `<dir>/memory.sqlite3`.
    pub fn open(dir: &Path, embed_port: u16) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join("memory.sqlite3");
        let conn = Connection::open(&path)
            .with_context(|| format!("open memory database {}", path.display()))?;
        Self::from_connection(conn, embed_port)
    }

    fn from_connection(conn: Connection, embed_port: u16) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // Returns a row, so it cannot go through execute_batch.
        conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
        conn.execute_batch(SCHEMA)?;
        conn.pragma_update(None, "user_version", 1)?;
        Ok(Self {
            db: Arc::new(Mutex::new(conn)),
            embedding: Arc::new(EmbeddingService::new(embed_port)),
        })
    }

    fn with_db<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let guard = self.db.lock().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }

    /// Save a turn. The text is always kept; the embedding is best-effort.
    pub async fn record_turn(&self, turn: NewTurn) -> Result<StoredTurn> {
        let stored = StoredTurn {
            id: Uuid::new_v4().to_string(),
            role: turn.role,
            content: turn.content,
            created_at: turn.created_at,
        };
        self.with_db(|db| {
            db.execute(
                "INSERT INTO turns (id, role, content, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![stored.id, stored.role.as_str(), stored.content, stored.created_at.to_rfc3339()],
            )?;
            Ok(())
        })?;
        if let Ok(v) = self.embedding.embed(&stored.content, EmbedKind::Document).await {
            self.with_db(|db| {
                db.execute("UPDATE turns SET embedding = ?1 WHERE id = ?2", params![to_blob(&v), stored.id])?;
                Ok(())
            })?;
        }
        Ok(stored)
    }

    /// The latest `limit` turns in chronological order.
    pub fn recent_turns(&self, limit: usize) -> Result<Vec<StoredTurn>> {
        self.with_db(|db| {
            let mut stmt = db.prepare(
                "SELECT id, role, content, created_at FROM turns ORDER BY seq DESC LIMIT ?1",
            )?;
            let mut turns = stmt
                .query_map([limit as i64], row_to_turn)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            turns.reverse();
            Ok(turns)
        })
    }

    /// Memories relevant to `query`. `exclude` holds turn ids already in the prompt.
    pub async fn recall(
        &self,
        query: &str,
        max_facts: usize,
        max_turns: usize,
        exclude: &[String],
    ) -> Result<Recall> {
        let q = self.embedding.embed(query, EmbedKind::Query).await?;
        self.with_db(|db| {
            let mut stmt = db.prepare(
                "SELECT id, role, content, created_at, embedding FROM turns WHERE embedding IS NOT NULL",
            )?;
            let turns = stmt
                .query_map([], |r| Ok((row_to_turn(r)?, r.get::<_, Vec<u8>>(4)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let turns = turns.into_iter().filter(|(t, _)| !exclude.contains(&t.id)).collect();

            let mut stmt = db.prepare(
                "SELECT id, text, category, created_at, embedding FROM facts WHERE embedding IS NOT NULL",
            )?;
            let facts = stmt
                .query_map([], |r| Ok((row_to_fact(r)?, r.get::<_, Vec<u8>>(4)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;

            Ok(Recall { facts: top_k(facts, &q, max_facts), turns: top_k(turns, &q, max_turns) })
        })
    }

    /// Store a long-term fact. Returns `None` when the same text is already known.
    pub async fn remember(&self, text: &str, category: &str) -> Result<Option<Fact>> {
        let text = text.trim();
        let known = self.with_db(|db| {
            Ok(db
                .query_row("SELECT 1 FROM facts WHERE lower(text) = lower(?1)", [text], |_| Ok(()))
                .optional()?
                .is_some())
        })?;
        if known || text.is_empty() {
            return Ok(None);
        }
        let v = self.embedding.embed(text, EmbedKind::Document).await?;
        let fact = Fact {
            id: Uuid::new_v4().to_string(),
            text: text.to_string(),
            category: category.to_string(),
            created_at: Utc::now(),
        };
        self.with_db(|db| {
            db.execute(
                "INSERT INTO facts (id, text, category, created_at, embedding) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![fact.id, fact.text, fact.category, fact.created_at.to_rfc3339(), to_blob(&v)],
            )?;
            Ok(())
        })?;
        Ok(Some(fact))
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

    /// Wipe everything the agent remembers.
    pub fn clear_all(&self) -> Result<()> {
        self.with_db(|db| Ok(db.execute_batch("DELETE FROM turns; DELETE FROM facts; DELETE FROM meta;")?))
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

fn row_to_turn(r: &rusqlite::Row<'_>) -> rusqlite::Result<StoredTurn> {
    Ok(StoredTurn {
        id: r.get(0)?,
        role: Role::parse(&r.get::<_, String>(1)?),
        content: r.get(2)?,
        created_at: parse_ts(&r.get::<_, String>(3)?),
    })
}

fn row_to_fact(r: &rusqlite::Row<'_>) -> rusqlite::Result<Fact> {
    Ok(Fact {
        id: r.get(0)?,
        text: r.get(1)?,
        category: r.get(2)?,
        created_at: parse_ts(&r.get::<_, String>(3)?),
    })
}

fn parse_ts(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).map(|t| t.with_timezone(&Utc)).unwrap_or_default()
}

fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn cosine(blob: &[u8], q: &[f32]) -> f32 {
    if blob.len() != q.len() * 4 {
        return f32::MIN;
    }
    let (mut dot, mut a, mut b) = (0.0f32, 0.0f32, 0.0f32);
    for (c, y) in blob.chunks_exact(4).zip(q) {
        let x = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        dot += x * y;
        a += x * x;
        b += y * y;
    }
    dot / (a.sqrt() * b.sqrt()).max(f32::EPSILON)
}

fn top_k<T>(rows: Vec<(T, Vec<u8>)>, q: &[f32], k: usize) -> Vec<T> {
    let mut scored: Vec<(f32, T)> = rows.into_iter().map(|(t, v)| (cosine(&v, q), t)).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().take(k).map(|(_, t)| t).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Port 9 (discard) refuses connections, which stands in for a down embed server.
    fn store() -> MemoryStore {
        MemoryStore::from_connection(Connection::open_in_memory().unwrap(), 9).unwrap()
    }

    #[tokio::test]
    async fn turns_are_kept_in_order_even_without_the_embed_server() {
        let m = store();
        for i in 0..5 {
            m.record_turn(NewTurn { role: Role::User, content: format!("t{i}"), created_at: Utc::now() })
                .await
                .unwrap();
        }
        let got: Vec<_> = m.recent_turns(3).unwrap().into_iter().map(|t| t.content).collect();
        assert_eq!(got, ["t2", "t3", "t4"]);
        m.clear_all().unwrap();
        assert_eq!(m.turn_count().unwrap(), 0);
    }

    #[test]
    fn top_k_ranks_by_similarity() {
        let rows = vec![("far", to_blob(&[0.0, 1.0])), ("near", to_blob(&[1.0, 0.1]))];
        assert_eq!(top_k(rows, &[1.0, 0.0], 1), ["near"]);
    }
}
