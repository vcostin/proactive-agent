//! Persistent memory: conversation turns and long-term facts in one SQLite file.
//!
//! `MemoryStore` is cheap to clone and internally synchronised, so callers never
//! need to hold the orchestrator lock to read or write memory.

pub mod embedding;
mod store;

pub use embedding::{EmbedKind, EmbeddingService};
pub use store::{Fact, MemoryStore, NewTurn, Recall, Role, StoredTurn};
