//! Import memory exported from the old LanceDB store. Quit the app first.
//!
//!     cargo run --example import_memory -- <export.jsonl> <memory directory>
//!
//! The memory directory is the one holding `memory.sqlite3`; it is created when missing.
//! Running this again adds nothing. The app computes the embeddings in the background.

use std::path::Path;

use anyhow::{bail, Result};
use proactive_agent_lib::memory::MemoryStore;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [export, dir] = args.as_slice() else {
        bail!("usage: import_memory <export.jsonl> <memory directory>");
    };
    // Importing does not embed anything, so no server has to run on this port.
    let store = MemoryStore::open(Path::new(dir), 0)?;
    let report = store.import_jsonl(Path::new(export))?;
    println!("{} turns and {} facts imported, {} already present", report.turns, report.facts, report.skipped);
    Ok(())
}
