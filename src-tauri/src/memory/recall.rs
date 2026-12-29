//! Finding memories: embedding similarity plus a bonus for matching keywords.

use std::collections::HashMap;

use anyhow::Result;
use rusqlite::{params, Connection};

use super::notes::load_note;
use super::store::{cosine, from_blob, row_to_turn};
use super::{text, EmbedKind, Fact, MemoryStore, Recall, StoredTurn};

/// Added to the similarity of a passage containing every keyword of the query.
const KEYWORD_BONUS: f32 = 0.3;
/// Share of the query's keywords a passage must contain to be found without a vector.
const KEYWORDS_ALONE: f32 = 0.6;
/// A note is a few sentences long, so a handful says a lot already.
const MAX_NOTES: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Owner {
    Turn(i64),
    Fact(i64),
    Note(i64),
}

struct Hit {
    owner: Owner,
    passage: i64,
    score: f32,
}

impl MemoryStore {
    /// Memories relevant to `query`, best first; empty when nothing is. `exclude` holds turn
    /// ids already in the prompt. Without the embed server only keyword matches are found.
    pub async fn recall(
        &self,
        query: &str,
        max_facts: usize,
        max_turns: usize,
        exclude: &[String],
    ) -> Result<Recall> {
        let query = text::clip_query(query);
        if query.is_empty() {
            return Ok(Recall::default());
        }
        let vector = match self.embedding.embed(&query, EmbedKind::Query).await {
            Ok(v) => Some(v),
            Err(e) => {
                eprintln!("[MEMORY] searching by keywords only: {e}");
                None
            }
        };
        self.with_db(|db| {
            let hits = self.search(db, &query, vector.as_deref())?;
            let mut out = Recall::default();
            for hit in hits {
                match hit.owner {
                    Owner::Fact(seq) if out.facts.len() < max_facts => {
                        let fact = load_fact(db, seq)?;
                        // Of two versions, the newer one is more likely to be true.
                        match out.facts.iter_mut().find(|f| text::nearly_same(&f.text, &fact.text)) {
                            Some(kept) if kept.created_at < fact.created_at => *kept = fact,
                            Some(_) => {}
                            None => out.facts.push(fact),
                        }
                    }
                    Owner::Turn(seq) if out.turns.len() < max_turns => {
                        let turn = load_turn(db, seq, hit.passage)?;
                        // The same question asked before says nothing new.
                        if exclude.contains(&turn.id) || text::same_words(&turn.content, &query) {
                            continue;
                        }
                        match out.turns.iter_mut().find(|t| {
                            t.role == turn.role && text::nearly_same(&t.content, &turn.content)
                        }) {
                            Some(kept) if kept.created_at < turn.created_at => *kept = turn,
                            Some(_) => {}
                            None => out.turns.push(turn),
                        }
                    }
                    Owner::Note(seq) if out.notes.len() < MAX_NOTES => out.notes.push(load_note(db, seq)?),
                    _ => {}
                }
            }
            Ok(out)
        })
    }

    /// The newest facts that `found` does not hold yet.
    pub fn other_facts(&self, found: &[Fact], limit: usize) -> Result<Vec<Fact>> {
        let mut out: Vec<Fact> = Vec::new();
        for fact in self.list_facts()? {
            if out.len() == limit {
                break;
            }
            if !found.iter().chain(&out).any(|f| f.id == fact.id || text::nearly_same(&f.text, &fact.text)) {
                out.push(fact);
            }
        }
        Ok(out)
    }

    /// Everything above the relevance cutoff, best first, one passage per turn, fact or note.
    fn search(&self, db: &Connection, query: &str, vector: Option<&[f32]>) -> Result<Vec<Hit>> {
        let profile = self.embedding.profile();
        let keywords = keyword_scores(db, query)?;
        let mut best: HashMap<Owner, Hit> = HashMap::new();
        let mut stmt = db.prepare_cached(
            "SELECT id, turn_seq, fact_seq, note_seq, CASE WHEN embedder = ?1 THEN embedding END FROM passages",
        )?;
        let mut rows = stmt.query(params![profile.id])?;
        while let Some(row) = rows.next()? {
            let passage: i64 = row.get(0)?;
            let keyword = keywords.get(&passage).copied().unwrap_or(0.0);
            let owner = match (row.get(1)?, row.get(2)?) {
                (Some(seq), _) => Owner::Turn(seq),
                (_, Some(seq)) => Owner::Fact(seq),
                _ => Owner::Note(row.get(3)?),
            };
            let cutoff = if matches!(owner, Owner::Note(_)) { profile.note_cutoff } else { profile.cutoff };
            let score = match (vector, row.get_ref(4)?.as_blob_or_null()?) {
                (Some(q), Some(blob)) => cosine(&from_blob(blob), q) + KEYWORD_BONUS * keyword,
                _ => cutoff + KEYWORD_BONUS * (keyword - KEYWORDS_ALONE),
            };
            if score < cutoff {
                continue;
            }
            if best.get(&owner).is_none_or(|b| b.score < score) {
                best.insert(owner, Hit { owner, passage, score });
            }
        }
        let mut hits: Vec<Hit> = best.into_values().collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(b.passage.cmp(&a.passage)));
        Ok(hits)
    }
}

/// For each passage, the share (0 to 1) of the query's keywords it contains. Rare words
/// count for more, so one unusual name outweighs several everyday words.
fn keyword_scores(db: &Connection, query: &str) -> Result<HashMap<i64, f32>> {
    let total: i64 = db.query_row("SELECT COUNT(*) FROM passages", [], |r| r.get(0))?;
    let mut stmt = db.prepare_cached("SELECT rowid FROM passages_fts WHERE passages_fts MATCH ?1")?;
    let mut scores: HashMap<i64, f32> = HashMap::new();
    let mut possible = 0.0;
    for term in text::search_terms(query) {
        let found = stmt.query_map([&term.fts], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
        let weight = term.weight * (1.0 + total as f32 / (1.0 + found.len() as f32)).ln();
        possible += weight;
        for id in found {
            *scores.entry(id).or_default() += weight;
        }
    }
    scores.values_mut().for_each(|s| *s /= possible);
    Ok(scores)
}

fn load_fact(db: &Connection, seq: i64) -> Result<Fact> {
    Ok(db
        .prepare_cached("SELECT id, text, category, created_at FROM facts WHERE seq = ?1")?
        .query_row([seq], super::store::row_to_fact)?)
}

/// A turn reduced to the passage that matched.
fn load_turn(db: &Connection, seq: i64, passage: i64) -> Result<StoredTurn> {
    let mut turn = db
        .prepare_cached("SELECT id, role, content, created_at FROM turns WHERE seq = ?1")?
        .query_row([seq], row_to_turn)?;
    let excerpt: String =
        db.prepare_cached("SELECT text FROM passages WHERE id = ?1")?.query_row([passage], |r| r.get(0))?;
    let full = turn.content.trim();
    if excerpt.len() < full.len() {
        let before = if full.starts_with(&excerpt) { "" } else { "… " };
        let after = if full.ends_with(&excerpt) { "" } else { " …" };
        turn.content = format!("{before}{excerpt}{after}");
    }
    Ok(turn)
}
