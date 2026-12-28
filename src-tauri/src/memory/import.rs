//! One-off import of memory exported from the LanceDB store used before December 2026.

use std::io::BufRead;
use std::path::Path;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize;

use super::store::{facts, insert_fact, insert_turn};
use super::{text, Fact, MemoryStore, Role, StoredTurn};

/// One line of the export. Other fields (session, importance) have no use here.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Record {
    Turn { id: String, role: Role, content: String, timestamp: DateTime<Utc> },
    Fact { id: String, fact: String, category: String, timestamp: DateTime<Utc> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImportReport {
    pub turns: usize,
    pub facts: usize,
    /// Already present, for example from an earlier import.
    pub skipped: usize,
}

impl MemoryStore {
    /// Import a JSON Lines export, keeping ids, roles and timestamps. Running it again adds
    /// nothing. All or nothing: a bad line fails the import and names the line.
    /// Vectors are left to `embed_pending`.
    pub fn import_jsonl(&self, path: &Path) -> Result<ImportReport> {
        let file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
        let mut turns = Vec::new();
        let mut new_facts = Vec::new();
        for (i, line) in std::io::BufReader::new(file).lines().enumerate() {
            let line = line.with_context(|| format!("line {}", i + 1))?;
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str(&line).with_context(|| format!("line {}", i + 1))? {
                Record::Turn { id, role, content, timestamp } => {
                    turns.push(StoredTurn { id, role, content, created_at: timestamp })
                }
                Record::Fact { id, fact, category, timestamp } => {
                    new_facts.push(Fact { id, text: fact, category, created_at: timestamp })
                }
            }
        }
        if turns.is_empty() && new_facts.is_empty() {
            bail!("{} contains no memories", path.display());
        }
        // Distillation goes by insertion order and must see the oldest first.
        turns.sort_by_key(|t| t.created_at);

        self.with_tx(|db| {
            let mut report = ImportReport::default();
            let exists = |table: &str, id: &str| {
                db.prepare_cached(&format!("SELECT 1 FROM {table} WHERE id = ?1"))?.exists([id])
            };
            for turn in &turns {
                if exists("turns", &turn.id)? {
                    report.skipped += 1;
                } else {
                    insert_turn(db, turn)?;
                    report.turns += 1;
                }
            }
            for fact in &new_facts {
                let known = facts(db)?.iter().any(|(_, f)| text::same_words(&f.text, &fact.text));
                if known || exists("facts", &fact.id)? {
                    report.skipped += 1;
                } else {
                    insert_fact(db, fact)?;
                    report.facts += 1;
                }
            }
            Ok(report)
        })
    }
}
