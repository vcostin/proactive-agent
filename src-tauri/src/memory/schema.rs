//! Versioned schema. Each migration runs in one transaction with its version bump.

use anyhow::{bail, Result};
use rusqlite::{params, Connection, Transaction};

use super::text;

type Migration = fn(&Transaction<'_>) -> Result<()>;

/// Entry `n` upgrades version `n` to `n + 1`. Released entries must never change.
const MIGRATIONS: &[Migration] = &[initial, searchable_passages, discussion_notes];

pub(super) fn migrate(conn: &mut Connection) -> Result<()> {
    let version: usize = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?.try_into()?;
    if version > MIGRATIONS.len() {
        bail!(
            "it was written by a newer version of the app (schema {version}, this app knows {})",
            MIGRATIONS.len()
        );
    }
    for (i, migration) in MIGRATIONS.iter().enumerate().skip(version) {
        let tx = conn.transaction()?;
        migration(&tx)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(())
}

fn initial(tx: &Transaction<'_>) -> Result<()> {
    Ok(tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS turns (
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
        CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
    )?)
}

/// Turns and facts are searched through passages: pieces short enough for the embedder,
/// each with its vector and a keyword index.
fn searchable_passages(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "ALTER TABLE turns DROP COLUMN embedding;
        ALTER TABLE facts DROP COLUMN embedding;
        CREATE INDEX turns_by_time ON turns(created_at, seq);

        -- AUTOINCREMENT so that a vector computed before a wipe can never land on new text.
        CREATE TABLE passages (
            id        INTEGER PRIMARY KEY AUTOINCREMENT,
            turn_seq  INTEGER REFERENCES turns(seq) ON DELETE CASCADE,
            fact_seq  INTEGER REFERENCES facts(seq) ON DELETE CASCADE,
            text      TEXT NOT NULL,
            embedder  TEXT,
            embedding BLOB,
            CHECK ((turn_seq IS NULL) <> (fact_seq IS NULL))
        );
        CREATE INDEX passages_by_turn ON passages(turn_seq);
        CREATE INDEX passages_by_fact ON passages(fact_seq);

        CREATE VIRTUAL TABLE passages_fts USING fts5(
            text, content='passages', content_rowid='id', tokenize='unicode61 remove_diacritics 2'
        );
        CREATE TRIGGER passages_added AFTER INSERT ON passages BEGIN
            INSERT INTO passages_fts(rowid, text) VALUES (new.id, new.text);
        END;
        CREATE TRIGGER passages_removed AFTER DELETE ON passages BEGIN
            INSERT INTO passages_fts(passages_fts, rowid, text) VALUES ('delete', old.id, old.text);
        END;

        -- Facts the user deleted while turns up to `through_seq` were still waiting to be
        -- distilled. Rows go away once those turns are handled.
        CREATE TABLE forgotten (text TEXT NOT NULL, through_seq INTEGER NOT NULL);",
    )?;
    for (table, column, body) in [("turns", "turn_seq", "content"), ("facts", "fact_seq", "text")] {
        let rows = tx
            .prepare(&format!("SELECT seq, {body} FROM {table}"))?
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut insert = tx.prepare(&format!("INSERT INTO passages ({column}, text) VALUES (?1, ?2)"))?;
        for (seq, body) in rows {
            for passage in text::passages(&body) {
                insert.execute(params![seq, passage])?;
            }
        }
    }
    Ok(())
}

/// Notes about discussions, found through passages like turns and facts are.
fn discussion_notes(tx: &Transaction<'_>) -> Result<()> {
    Ok(tx.execute_batch(
        "CREATE TABLE notes (
            seq        INTEGER PRIMARY KEY AUTOINCREMENT,
            id         TEXT NOT NULL UNIQUE,
            started_at TEXT NOT NULL,
            ended_at   TEXT NOT NULL,
            topic      TEXT NOT NULL,
            summary    TEXT NOT NULL,
            open       TEXT,
            raised     INTEGER NOT NULL DEFAULT 0,
            raised_at  TEXT
        );

        -- SQLite cannot change a CHECK, so the table is built anew. The ids stay, and with
        -- them the keyword index, which refers to the table by name.
        CREATE TABLE passages_new (
            id        INTEGER PRIMARY KEY AUTOINCREMENT,
            turn_seq  INTEGER REFERENCES turns(seq) ON DELETE CASCADE,
            fact_seq  INTEGER REFERENCES facts(seq) ON DELETE CASCADE,
            note_seq  INTEGER REFERENCES notes(seq) ON DELETE CASCADE,
            text      TEXT NOT NULL,
            embedder  TEXT,
            embedding BLOB,
            CHECK ((turn_seq IS NOT NULL) + (fact_seq IS NOT NULL) + (note_seq IS NOT NULL) = 1)
        );
        INSERT INTO passages_new (id, turn_seq, fact_seq, text, embedder, embedding)
            SELECT id, turn_seq, fact_seq, text, embedder, embedding FROM passages;
        DROP TABLE passages;
        ALTER TABLE passages_new RENAME TO passages;
        CREATE INDEX passages_by_turn ON passages(turn_seq);
        CREATE INDEX passages_by_fact ON passages(fact_seq);
        CREATE INDEX passages_by_note ON passages(note_seq);
        CREATE TRIGGER passages_added AFTER INSERT ON passages BEGIN
            INSERT INTO passages_fts(rowid, text) VALUES (new.id, new.text);
        END;
        CREATE TRIGGER passages_removed AFTER DELETE ON passages BEGIN
            INSERT INTO passages_fts(passages_fts, rowid, text) VALUES ('delete', old.id, old.text);
        END;

        -- From now on every answer that can repeat text from the internet is marked. For older
        -- ones that is not known, so all since the first look-up count.
        INSERT OR IGNORE INTO meta (key, value)
            SELECT 'exposed:' || id, '1' FROM turns WHERE role <> 'user' AND seq >=
                (SELECT MIN(t.seq) FROM turns t JOIN meta m ON m.key = 'web:' || t.id);",
    )?)
}
