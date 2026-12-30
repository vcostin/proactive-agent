//! Storing, finding, importing and migrating memories, through the public API.

mod support;

use proactive_agent_lib::memory::{ImportReport, MemoryStore, Role};
use std::sync::atomic::Ordering;
use support::*;

fn texts<T>(items: &[T], f: impl Fn(&T) -> &str) -> Vec<String> {
    items.iter().map(|i| f(i).to_string()).collect()
}

async fn found(m: &MemoryStore, query: &str) -> Vec<String> {
    let r = m.recall(query, 5, 5, &[]).await.unwrap();
    [texts(&r.facts, |f| &f.text), texts(&r.turns, |t| &t.content)].concat()
}

#[tokio::test]
async fn unrelated_memories_stay_out() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    let m = dir.store(&e);
    say(&m, Role::User, "The boiler shows error E119 again", 0).await;
    m.remember("The user has a grey cat named Pixel.", "relationship").await.unwrap();
    assert_eq!(found(&m, "boiler error").await, ["The boiler shows error E119 again"]);
    assert!(found(&m, "Explain photosynthesis").await.is_empty());
    assert!(found(&m, "  ").await.is_empty());
}

#[tokio::test]
async fn names_are_found_by_keyword_in_any_inflection() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    e.set_up(false);
    let m = dir.store(&e);
    say(&m, Role::User, "Завтра я встречаюсь с Андреем", 0).await;
    say(&m, Role::User, "Îi cumpăr Ancăi niște căști", 1).await;
    say(&m, Role::User, "The rent went up", 2).await;
    assert_eq!(found(&m, "Где Андрей?").await, ["Завтра я встречаюсь с Андреем"]);
    // Without diacritics, as many people type.
    assert_eq!(found(&m, "ce casti?").await, ["Îi cumpăr Ancăi niște căști"]);
}

#[tokio::test]
async fn search_syntax_in_a_message_is_just_text() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    let m = dir.store(&e);
    say(&m, Role::User, "my \"special\" key", 0).await;
    for q in ["\"", "special\" OR *", "text:special NEAR(", "a AND NOT", "'; DROP TABLE turns; --", "🍕 ^ - +", "NOT"] {
        m.recall(q, 5, 5, &[]).await.unwrap();
    }
    assert_eq!(m.turn_count().unwrap(), 1);
}

#[tokio::test]
async fn repeated_memories_appear_once_but_different_numbers_are_kept() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    let m = dir.store(&e);
    say(&m, Role::User, "The dentist appointment is on the 22nd", 0).await;
    say(&m, Role::User, "the dentist appointment is on the 22nd!", 1).await;
    say(&m, Role::User, "The dentist appointment is on the 29th", 2).await;
    let mut got = found(&m, "dentist appointment").await;
    got.sort();
    assert_eq!(got, ["The dentist appointment is on the 29th", "the dentist appointment is on the 22nd!"]);
}

#[tokio::test]
async fn turns_already_in_the_prompt_are_excluded() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    let m = dir.store(&e);
    let id = say(&m, Role::User, "The boiler is broken", 0).await;
    say(&m, Role::User, "Is the boiler broken?", 1).await;
    let r = m.recall("Is the boiler broken?", 5, 5, &[id]).await.unwrap();
    assert!(r.turns.is_empty(), "neither the excluded turn nor the same question: {:?}", r.turns);
}

#[tokio::test]
async fn a_long_turn_is_found_by_any_part_and_returned_as_an_excerpt() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    let m = dir.store(&e);
    let filler: String = (0..700).map(|i| format!("filler{i} ")).collect();
    say(&m, Role::User, &format!("{filler}The spare key hangs behind the birdhouse. {filler}"), 0).await;
    let got = found(&m, "spare key behind the birdhouse").await;
    assert_eq!(got.len(), 1);
    assert!(got[0].contains("birdhouse") && got[0].len() < 1300 && got[0].starts_with('…'));
    assert!(m.recent_turns(1).unwrap()[0].content.len() > 8000, "history keeps the whole turn");
}

#[tokio::test]
async fn the_latest_turns_are_read_up_to_a_size() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    e.set_up(false);
    let m = dir.store(&e);
    assert!(m.latest_turns(100).unwrap().is_empty());
    for (i, text) in ["one 45678", "two 45678", "three 678"].into_iter().enumerate() {
        say(&m, Role::User, text, i as u32).await;
    }
    let latest = |bytes| m.latest_turns(bytes).unwrap().into_iter().map(|t| t.content).collect::<Vec<_>>();
    assert_eq!(latest(100), ["one 45678", "two 45678", "three 678"]);
    assert_eq!(latest(20), ["two 45678", "three 678"]);
    assert_eq!(latest(1), ["three 678"], "the latest one is always there");
}

#[tokio::test]
async fn turns_saved_while_the_server_was_down_are_embedded_later() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    let m = dir.store(&e);
    e.set_up(false);
    say(&m, Role::User, "The boiler is making a strange clicking noise", 0).await;
    let query = "strange noise somewhere in here, no idea why, maybe boiler";
    assert!(m.embed_pending(|| true).await.is_err());
    e.set_up(true);
    assert!(found(&m, query).await.is_empty(), "too few keywords to be sure");
    assert_eq!(m.embed_pending(|| false).await.unwrap(), 0, "gives way when asked");
    assert_eq!(m.embed_pending(|| true).await.unwrap(), 1);
    assert_eq!(m.embed_pending(|| true).await.unwrap(), 0);
    assert_eq!(found(&m, query).await.len(), 1);
}

#[tokio::test]
async fn changing_the_embedder_recomputes_every_vector() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    let m = dir.store(&e);
    say(&m, Role::User, "The boiler is broken", 0).await;
    m.remember("The user has a cat.", "other").await.unwrap();
    drop(m);
    let m = MemoryStore::open_with(&dir.0, e.port, profile("other-model")).unwrap();
    let before = e.requests.load(Ordering::SeqCst);
    assert_eq!(m.embed_pending(|| true).await.unwrap(), 2);
    assert_eq!(e.requests.load(Ordering::SeqCst), before + 2);
    assert_eq!(found(&m, "the boiler is broken today").await.len(), 1);
}

#[tokio::test]
async fn a_fact_is_remembered_once_and_can_be_listed_and_forgotten() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    e.set_up(false);
    let m = dir.store(&e);
    let fact = m.remember(" The user has a cat. ", "other").await.unwrap().unwrap();
    assert!(m.remember("the user has a cat", "other").await.unwrap().is_none());
    assert!(m.remember("  ", "other").await.unwrap().is_none());
    assert_eq!(texts(&m.list_facts().unwrap(), |f| &f.text), ["The user has a cat."]);
    assert!(m.forget_fact(&fact.id).unwrap());
    assert!(!m.forget_fact(&fact.id).unwrap());
    assert!(m.list_facts().unwrap().is_empty() && found(&m, "cat").await.is_empty());
}

#[tokio::test]
async fn clearing_leaves_no_trace_in_the_file() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    let m = dir.store(&e);
    say(&m, Role::User, "my secret is xylophone", 0).await;
    m.remember("The user owns a xylophone.", "other").await.unwrap();
    m.clear_all().unwrap();
    assert_eq!((m.turn_count().unwrap(), m.fact_count().unwrap()), (0, 0));
    for f in std::fs::read_dir(&dir.0).unwrap() {
        let bytes = std::fs::read(f.unwrap().path()).unwrap();
        assert!(!bytes.windows(9).any(|w| w == b"xylophone"));
    }
}

#[tokio::test]
async fn import_keeps_times_and_roles_and_can_be_repeated() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    let m = dir.store(&e);
    say(&m, Role::User, "newer than the import", 0).await;
    let file = dir.0.join("export.jsonl");
    std::fs::write(&file, concat!(
        r#"{"kind":"turn","id":"b","session_id":"s","role":"assistant","content":"Hi, Bogdan!","timestamp":"2026-07-15T10:00:01.5+00:00","importance_score":0.3}"#, "\n",
        r#"{"kind":"turn","id":"a","session_id":"s","role":"user","content":"I am Bogdan","timestamp":"2026-07-15T10:00:00+00:00","importance_score":0.3}"#, "\n\n",
        r#"{"kind":"fact","id":"c","fact":"The user is called Bogdan.","category":"identity","timestamp":"2026-07-15T11:00:00+00:00"}"#, "\n",
    )).unwrap();
    assert_eq!(m.import_jsonl(&file).unwrap(), ImportReport { turns: 2, facts: 1, skipped: 0 });
    assert_eq!(m.import_jsonl(&file).unwrap(), ImportReport { turns: 0, facts: 0, skipped: 3 });
    let turns = m.recent_turns(10).unwrap();
    assert_eq!(texts(&turns, |t| &t.content), ["I am Bogdan", "Hi, Bogdan!", "newer than the import"]);
    assert_eq!((turns[0].role, turns[1].role), (Role::User, Role::Assistant));
    assert_eq!(turns[0].created_at.to_rfc3339(), "2026-07-15T10:00:00+00:00");
    assert_eq!(m.embed_pending(|| true).await.unwrap(), 3);
}

#[tokio::test]
async fn a_bad_line_imports_nothing_and_is_named() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    let m = dir.store(&e);
    let file = dir.0.join("export.jsonl");
    let good = r#"{"kind":"turn","id":"a","role":"user","content":"x","timestamp":"2026-07-15T10:00:00+00:00"}"#;
    std::fs::write(&file, format!("{good}\n{}\n", good.replace("user", "wizard"))).unwrap();
    let err = format!("{:#}", m.import_jsonl(&file).unwrap_err());
    assert!(err.contains("line 2") && err.contains("wizard"), "{err}");
    assert_eq!(m.turn_count().unwrap(), 0);
}

#[tokio::test]
async fn a_version_1_database_is_upgraded_in_place() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    let db = rusqlite::Connection::open(dir.0.join("memory.sqlite3")).unwrap();
    db.execute_batch(
        "CREATE TABLE turns (seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, role TEXT NOT NULL,
            content TEXT NOT NULL, created_at TEXT NOT NULL, embedding BLOB);
         CREATE TABLE facts (seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, text TEXT NOT NULL,
            category TEXT NOT NULL, created_at TEXT NOT NULL, embedding BLOB);
         CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO turns VALUES (1, 'a', 'user', 'The boiler is broken', '2026-12-01T10:00:00+00:00', x'0000803f');
         INSERT INTO facts VALUES (1, 'f', 'The user has a cat.', 'other', '2026-12-01T10:00:00+00:00', NULL);
         PRAGMA user_version = 1;",
    )
    .unwrap();
    drop(db);
    for _ in 0..2 {
        let m = dir.store(&e);
        m.embed_pending(|| true).await.unwrap();
        assert_eq!(found(&m, "boiler broken").await, ["The boiler is broken"]);
        assert_eq!(found(&m, "has cat").await, ["The user has a cat."]);
    }
}

#[test]
fn an_unusable_database_is_reported_and_left_alone() {
    let garbage = b"this is not a database, but it may be something the user wants back".repeat(100);
    let dir = TempDir::new();
    let path = dir.0.join("memory.sqlite3");
    std::fs::write(&path, &garbage).unwrap();
    let err = format!("{:#}", MemoryStore::open(&dir.0, 9).err().unwrap());
    assert!(err.contains("memory.sqlite3") && err.contains("left as it is"), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), garbage);
}

#[tokio::test]
async fn a_damaged_or_newer_database_is_reported_and_left_alone() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    let path = dir.0.join("memory.sqlite3");
    let m = dir.store(&e);
    for i in 0..200 {
        say(&m, Role::User, &format!("turn {i} {}", "word ".repeat(50)), i).await;
    }
    drop(m);

    let db = rusqlite::Connection::open(&path).unwrap();
    db.pragma_update(None, "user_version", 99).unwrap();
    drop(db);
    let err = format!("{:#}", MemoryStore::open(&dir.0, 9).err().unwrap());
    assert!(err.contains("newer version"), "{err}");

    let mut bytes = std::fs::read(&path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle..middle + 20_000].fill(0xAA);
    std::fs::write(&path, &bytes).unwrap();
    assert!(MemoryStore::open(&dir.0, 9).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}
