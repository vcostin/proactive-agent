//! Which turns were the daily hello, so that the next one is not the same again. Kept in
//! `meta`, like other marks on turns.

use anyhow::Result;

use super::store::row_to_turn;
use super::{MemoryStore, StoredTurn};

impl MemoryStore {
    pub fn mark_hello(&self, turn_id: &str) -> Result<()> {
        self.with_db(|db| {
            db.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('hello:' || ?1, '1')", [turn_id])?;
            Ok(())
        })
    }

    /// The latest turns marked with `mark_hello`, oldest first.
    pub fn hellos(&self, limit: usize) -> Result<Vec<StoredTurn>> {
        self.with_db(|db| {
            let mut stmt = db.prepare_cached(
                "SELECT t.id, t.role, t.content, t.created_at FROM turns t JOIN meta m ON m.key = 'hello:' || t.id
                 ORDER BY t.created_at DESC, t.seq DESC LIMIT ?1",
            )?;
            let mut turns: Vec<_> = stmt.query_map([limit as i64], row_to_turn)?.collect::<rusqlite::Result<_>>()?;
            turns.reverse();
            Ok(turns)
        })
    }
}
