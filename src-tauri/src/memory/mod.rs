//! Persistent memory: conversation turns and long-term facts in one SQLite file.
//!
//! `MemoryStore` is cheap to clone and internally synchronised, so callers never
//! need to hold the orchestrator lock to read or write memory.

mod distill;
pub mod embedding;
mod import;
mod hellos;
mod notes;
mod recall;
mod schema;
mod store;
mod text;

pub use distill::{run_memory_loop, ChatBusy, Distilled, MemoryPacing};
pub use embedding::{EmbedError, EmbedKind, EmbedderProfile, EmbeddingService};
pub use import::ImportReport;
pub use notes::Note;
pub use store::{Fact, MemoryStore, NewTurn, Recall, Role, StoredTurn};

pub(crate) use distill::closing_question;
pub(crate) use text::cut_point;
