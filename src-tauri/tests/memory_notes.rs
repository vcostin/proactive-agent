//! Notes about discussions: writing them, with a scripted model, and storing and finding them.

mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use proactive_agent_lib::memory::{run_memory_loop, MemoryPacing, MemoryStore, NewTurn, Note, Noted, Role};
use serde_json::json;
use support::*;

const NOTHING: Noted = Noted::Handled { written: false };
const WRITTEN: Noted = Noted::Handled { written: true };

fn form(topic: &str, said: &str, open: &str) -> String {
    json!({
        "about": topic, "kind": "a decision or plan of the user", "said_by_agent": "The agent advised waiting.",
        "said_by_user": said, "settled": "none", "still_open": open
    })
    .to_string()
}

fn state(citation: &str, state: &str) -> serde_json::Value {
    json!({ "answer": "it is said", "citation": citation, "state": state })
}

fn note(id: &str, topic: &str, open: Option<&str>, at: DateTime<Utc>) -> Note {
    Note {
        id: id.into(),
        started_at: at,
        ended_at: at,
        topic: topic.into(),
        summary: format!("The user talked about {topic}."),
        open: open.map(Into::into),
        raised: 0,
        raised_at: None,
    }
}

/// A discussion of four turns, one a minute.
async fn talk(m: &MemoryStore, about: &str, minute: u32) {
    say(m, Role::User, &format!("I am thinking about {about}"), minute).await;
    say(m, Role::Assistant, &format!("What about {about}?"), minute + 1).await;
    say(m, Role::User, "I am not sure it is right for me", minute + 2).await;
    say(m, Role::Assistant, "Give it time.", minute + 3).await;
}

async fn write(m: &MemoryStore, model: &Arc<FakeModel>, minute: u32) -> Noted {
    m.note_next(model.as_ref(), &never_busy(), at(minute)).await.unwrap()
}

fn open(m: &MemoryStore) -> Vec<String> {
    m.list_notes().unwrap().into_iter().filter_map(|n| n.open).collect()
}

#[tokio::test]
async fn a_discussion_is_noted_once_when_it_is_over() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    talk(&m, "a dog", 0).await;
    assert_eq!(write(&m, &model, 20).await, Noted::UpToDate, "it may go on");
    talk(&m, "a dog again", 25).await;
    assert_eq!(write(&m, &model, 50).await, Noted::UpToDate);
    // Another one began in the meantime, and is still going on.
    talk(&m, "a boat", 120).await;
    let said = form("Getting a dog", "The user is not sure.", "whether to get a dog");
    model.then(move || Ok(said));
    assert_eq!(write(&m, &model, 125).await, WRITTEN);
    let prompt = model.prompt(0);
    assert!(prompt.contains("User: I am thinking about a dog\nAgent: What about a dog?"), "{prompt}");
    assert!(prompt.contains("a dog again") && !prompt.contains("a boat"));
    assert!(prompt.contains("Tomorrow is Wednesday 2 December 2026"));

    drop(m);
    let m = dir.store(&e);
    assert_eq!(write(&m, &model, 125).await, Noted::UpToDate);
    let notes = m.list_notes().unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!((notes[0].started_at, notes[0].ended_at), (at(0), at(28)));
    assert_eq!(notes[0].summary, "The user is not sure. The agent advised waiting.");
    assert_eq!(notes[0].open.as_deref(), Some("whether to get a dog"));
}

#[tokio::test]
async fn questions_and_small_talk_get_no_note() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    say(&m, Role::User, "What is the capital of Peru?", 0).await;
    say(&m, Role::Assistant, "Lima.", 1).await;
    say(&m, Role::Proactive, "Time to call Ana.", 60).await;
    assert_eq!(write(&m, &model, 200).await, NOTHING);
    assert_eq!(model.calls(), 0, "one short question needs no model");
    assert_eq!(write(&m, &model, 200).await, Noted::UpToDate, "nobody answered");

    talk(&m, "the weather", 210).await;
    model.then(|| Ok(form("Weather", "The user is cold.", "none").replace("a decision or plan of the user", "small talk")));
    assert_eq!(write(&m, &model, 300).await, NOTHING);
    assert!(m.list_notes().unwrap().is_empty());
}

#[tokio::test]
async fn an_answer_to_the_agent_belongs_to_what_it_asked() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    say(&m, Role::Proactive, "Drink some water.", 0).await;
    say(&m, Role::Proactive, "How did the exam go?", 60).await;
    talk(&m, "repeating the year", 180).await;
    model.then(|| Ok(form("The exam", "The user failed.", "none")));
    assert_eq!(write(&m, &model, 300).await, WRITTEN);
    let prompt = model.prompt(0);
    assert!(prompt.contains("How did the exam go?") && !prompt.contains("water"), "{prompt}");
    assert_eq!(m.list_notes().unwrap()[0].started_at, at(180));
}

#[tokio::test]
async fn nothing_from_the_internet_reaches_a_note() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    say(&m, Role::User, "Is there money for a heat pump? I cannot pay for it alone", 0).await;
    let first = say(&m, Role::Assistant, "SECRET says 40 percent.", 1).await;
    m.set_web_steps(&first, &[]).unwrap();
    say(&m, Role::User, "Then I will do it", 2).await;
    say(&m, Role::Assistant, "Mind the SECRET. Shall I search for the SECRET?", 3).await;
    // The model makes something up for the agent although it saw nothing.
    model.then(|| Ok(form("Heat pump", "The user wants a heat pump.", "none")));
    write(&m, &model, 100).await;
    assert!(!model.prompt(0).contains("SECRET"), "{}", model.prompt(0));
    assert_eq!(m.list_notes().unwrap()[0].summary, "The user wants a heat pump.");

    // An answer of another day, with the page still in the prompt, is marked when it is saved.
    say(&m, Role::User, "Good evening, the pump again, I am worried about the money", 600).await;
    let later = say(&m, Role::Assistant, "Remember the SECRET.", 601).await;
    m.mark_exposed(&later).unwrap();
    say(&m, Role::User, "I will think about it", 602).await;
    model.then(|| Ok(form("Heat pump", "The user is worried.", "none")));
    write(&m, &model, 700).await;
    assert!(!model.prompt(1).contains("SECRET"), "{}", model.prompt(1));
}

#[tokio::test]
async fn open_topics_are_settled_taken_over_or_left() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    let before = at(0) - TimeDelta::days(1);
    for (n, topic) in ["dog", "boat", "job"].iter().enumerate() {
        m.add_note(&note(topic, topic, Some(&format!("whether to take the {topic}")), before + TimeDelta::minutes(n as i64))).unwrap();
    }
    m.mark_raised("boat", at(0)).unwrap();
    say(&m, Role::User, "I got the job, and the boat is still a dream", 0).await;
    say(&m, Role::User, "The dog of my neighbour barks", 1).await;
    model.then(|| Ok(form("The boat", "The user dreams of a boat.", "when to buy the boat")));
    // Newest first. The last one is not backed by anything the user said.
    model.then(|| Ok(json!({
        "1": state("I got the job", "settled"),
        "2": state("the boat is still a dream", "still open"),
        "3": state("we decided against the puppy", "settled")
    }).to_string()));
    assert_eq!(write(&m, &model, 100).await, WRITTEN);
    assert_eq!(open(&m), ["when to buy the boat", "whether to take the dog"]);
    assert_eq!(m.list_notes().unwrap()[0].raised, 1, "it is the same topic, so it was raised once already");

    // One line can settle a topic without a note of its own.
    say(&m, Role::User, "I bought the boat!", 200).await;
    model.then(|| Ok(json!({ "1": state("I bought the boat", "settled"), "2": state("", "not mentioned") }).to_string()));
    assert_eq!(write(&m, &model, 300).await, NOTHING);
    assert_eq!(open(&m), ["whether to take the dog"]);

    // It does not stay open for ever.
    let later = at(0) + TimeDelta::weeks(4);
    assert_eq!(m.note_next(model.as_ref(), &never_busy(), later).await.unwrap(), Noted::UpToDate);
    assert!(open(&m).is_empty());
    assert_eq!(m.list_notes().unwrap().len(), 4, "the notes themselves stay");
}

#[tokio::test]
async fn a_topic_that_goes_on_without_a_new_question_stays_open() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    m.add_note(&note("dog", "dog", Some("whether to get a dog"), at(0))).unwrap();
    talk(&m, "the dog", 100).await;
    model.then(|| Ok(form("The dog", "The user is not sure.", "none")));
    model.then(|| Ok(json!({ "1": state("thinking about the dog", "still open") }).to_string()));
    write(&m, &model, 200).await;
    assert_eq!(open(&m), ["whether to get a dog"]);
}

#[tokio::test]
async fn relative_dates_are_anchored_and_nothing_is_cut_in_the_middle_of_a_word() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    talk(&m, "a dog", 0).await;
    let long = format!("whether {}", "something ".repeat(40));
    let first = form("Getting a dog.", "The user sees one tomorrow, and another on Friday 5 December 2026.", &long[..240]);
    model.then(move || Ok(first));
    write(&m, &model, 100).await;
    let n = &m.list_notes().unwrap()[0];
    assert_eq!(n.topic, "Getting a dog");
    assert_eq!(n.summary, "The user sees one tomorrow, and another on Friday 4 December 2026. The agent advised waiting (said on 1 December 2026).");
    assert!(n.open.as_ref().unwrap().ends_with("something…"), "{:?}", n.open);

    talk(&m, "a boat", 200).await;
    model.then(|| Ok(form("A boat", "The user has a plan.", "whether the boat floats on Monday")));
    model.then(|| Ok(json!({ "1": state("", "not mentioned") }).to_string()));
    write(&m, &model, 300).await;
    let n = &m.list_notes().unwrap()[0];
    assert_eq!(n.open.as_deref(), Some("whether the boat floats on Monday (said on Tuesday 1 December 2026)"));
}

#[tokio::test]
async fn failures_and_interruptions_lose_and_repeat_nothing() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    m.add_note(&note("cat", "cat", Some("whether to get a cat"), at(0))).unwrap();
    talk(&m, "a dog", 0).await;
    let good = || Ok(form("The dog", "The user is not sure.", "none"));
    model.then(|| anyhow::bail!("server gone"));
    model.then(good).then(|| anyhow::bail!("server gone between two calls"));
    for _ in 0..2 {
        assert!(m.note_next(model.as_ref(), &never_busy(), at(100)).await.is_err());
        assert_eq!(m.list_notes().unwrap().len(), 1);
    }
    model.hang.store(true, Ordering::SeqCst);
    let calls = model.calls();
    let asked = model.clone();
    let busy = Arc::new(move || asked.calls() > calls);
    assert_eq!(m.note_next(model.as_ref(), &(busy as _), at(100)).await.unwrap(), Noted::Interrupted);
    model.hang.store(false, Ordering::SeqCst);

    // The embedding server is not needed to write a note, only to find it by meaning.
    e.set_up(false);
    model.then(good).then(|| Ok(json!({ "1": state("a cat", "settled") }).to_string()));
    assert_eq!(write(&m, &model, 100).await, WRITTEN);
    assert_eq!(write(&m, &model, 100).await, Noted::UpToDate);
    assert_eq!(m.list_notes().unwrap().len(), 2);
    assert_eq!(open(&m), ["whether to get a cat"]);
}

#[tokio::test]
async fn deleting_while_a_note_is_written_wins() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    m.remember("The user has debts.", "other").await.unwrap();
    m.add_note(&note("old", "old", None, at(0))).unwrap();
    talk(&m, "my debts", 0).await;
    let (first, second, third) = (m.clone(), m.clone(), m.clone());
    let answer = || Ok(form("Money", "The user has debts.", "none"));
    model.then(move || {
        first.forget_note("old")?;
        answer()
    });
    model.then(move || {
        second.forget_fact(&second.list_facts()?[0].id)?;
        answer()
    });
    assert_eq!(write(&m, &model, 100).await, Noted::Interrupted);
    assert!(m.list_notes().unwrap().is_empty());
    assert_eq!(write(&m, &model, 100).await, Noted::Interrupted);
    // The model hears of it when it writes the note again, also after the fact was distilled.
    model.finds(&[]);
    m.distill_next(model.as_ref(), &never_busy()).await.unwrap();
    model.then(move || {
        third.clear_all()?;
        answer()
    });
    assert_eq!(write(&m, &model, 100).await, Noted::Interrupted);
    let prompt = model.prompt(model.calls() - 1);
    assert!(prompt.contains("asked you to forget the following") && prompt.contains("- The user has debts."), "{prompt}");
    assert!(m.list_notes().unwrap().is_empty());
    assert_eq!(write(&m, &model, 100).await, Noted::UpToDate);
}

#[tokio::test]
async fn a_forgotten_fact_does_not_hinder_later_learning() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    say(&m, Role::User, "I have a cat", 0).await;
    m.remember("The user has a cat.", "other").await.unwrap();
    m.forget_fact(&m.list_facts().unwrap()[0].id).unwrap();
    model.finds(&[]).finds(&[]);
    m.distill_next(model.as_ref(), &never_busy()).await.unwrap();
    // The note about it is not written yet, but this is a new statement.
    say(&m, Role::User, "I have a cat", 1).await;
    m.distill_next(model.as_ref(), &never_busy()).await.unwrap();
    assert!(model.prompt(0).contains("asked you to forget") && !model.prompt(1).contains("asked you to forget"));
}

#[tokio::test]
async fn after_an_update_only_the_last_days_are_noted() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    for day in 0..10 {
        talk(&m, &format!("plan {day}"), day * 1440).await;
    }
    let now = 9 * 1440 + 100;
    for _ in 0..3 {
        model.then(|| Ok(form("A plan", "The user has a plan.", "none")));
    }
    while write(&m, &model, now).await != Noted::UpToDate {}
    assert_eq!(model.calls(), 3);
    assert!(model.prompt(0).contains("plan 7"));

    // An import adds old turns at the end. They need no model.
    say(&m, Role::User, "I am thinking about an old plan", 0).await;
    say(&m, Role::User, "and about another", 1).await;
    let much_later = at(now) + TimeDelta::days(60);
    assert_eq!(m.note_next(model.as_ref(), &never_busy(), much_later).await.unwrap(), NOTHING);
    assert_eq!(model.calls(), 3);
}

#[tokio::test]
async fn a_very_long_discussion_is_read_in_parts() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    for i in 0..60 {
        say(&m, Role::User, &format!("сообщение{i} {}", "слово ".repeat(60)), i * 2).await;
        say(&m, Role::Assistant, &format!("reply{i} {}", "word ".repeat(1000)), i * 2 + 1).await;
    }
    for i in 0..6 {
        model.then(move || Ok(form(&format!("Part{i}"), &format!("The user said thing{i}."), "none")));
    }
    model.then(|| Ok(form("All of it", "The user said a lot.", "none")));
    assert_eq!(write(&m, &model, 500).await, WRITTEN);
    assert_eq!(model.calls(), 7);
    assert!((0..7).all(|i| model.asked.lock().unwrap()[i].messages[1].content.len() < 6500));
    assert!(model.prompt(0).contains("сообщение0 ") && model.prompt(5).contains("сообщение59 "));
    assert!((0..6).all(|i| model.prompt(6).contains(&format!("The user said thing{i}."))));
    let n = m.list_notes().unwrap();
    assert_eq!((n.len(), n[0].topic.as_str()), (1, "All of it"));
}

#[tokio::test]
async fn notes_are_found_by_meaning_and_by_keyword_until_they_are_deleted() {
    let (dir, e) = (TempDir::new(), FakeEmbedder::start().await);
    let m = dir.store(&e);
    e.set_up(false);
    m.add_note(&note("a", "the walnut tree in Bistrița", None, at(0))).unwrap();
    m.add_note(&note("b", "a job in Oslo", None, at(1))).unwrap();
    let ids = |r: &proactive_agent_lib::memory::Recall| r.notes.iter().map(|n| n.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&m.recall("walnut tree Bistrita", 5, 5, &[]).await.unwrap()), ["a"]);
    e.set_up(true);
    assert_eq!(m.embed_pending(|| true).await.unwrap(), 2);
    assert_eq!(ids(&m.recall("the user talked about a job in Oslo", 5, 5, &[]).await.unwrap())[0], "b");

    assert!(m.forget_note("a").unwrap());
    assert!(!m.forget_note("a").unwrap());
    assert!(m.recall("walnut tree Bistrita", 5, 5, &[]).await.unwrap().notes.is_empty());
    let left = m.with_newest_notes(Vec::new(), 3).unwrap();
    assert_eq!(left.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["b"]);
}

#[tokio::test]
async fn the_loop_writes_notes_and_gives_way_to_chat() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    for minutes in [50, 45] {
        let created_at = Utc::now() - TimeDelta::minutes(minutes);
        m.record_turn(NewTurn { role: Role::User, content: "I am thinking about a dog".into(), created_at }).await.unwrap();
    }
    model.finds(&[]);
    m.distill_next(model.as_ref(), &never_busy()).await.unwrap();
    model.hang.store(true, Ordering::SeqCst);
    let chatting = Arc::new(AtomicBool::new(false));
    let busy = chatting.clone();
    let ms = Duration::from_millis;
    let pacing = MemoryPacing { tick: ms(5), pause: ms(0), retry: ms(20) };
    tokio::spawn(run_memory_loop(m.clone(), model.clone(), Arc::new(move || busy.load(Ordering::SeqCst)), pacing));
    let eventually = |ok: Box<dyn Fn() -> bool>| async move {
        for _ in 0..300 {
            if ok() {
                return;
            }
            tokio::time::sleep(ms(10)).await;
        }
        panic!("it did not happen in time");
    };
    let asked = model.clone();
    eventually(Box::new(move || asked.calls() == 2)).await;
    chatting.store(true, Ordering::SeqCst);
    tokio::time::sleep(ms(300)).await;
    assert_eq!(model.calls(), 2, "nothing starts during a reply");
    model.hang.store(false, Ordering::SeqCst);
    model.then(|| anyhow::bail!("not ready")).then(|| Ok(form("A dog", "The user wants a dog.", "none")));
    chatting.store(false, Ordering::SeqCst);
    eventually(Box::new(move || m.list_notes().unwrap().len() == 1)).await;
}

#[tokio::test]
async fn a_version_2_database_keeps_its_vectors_and_old_web_answers_are_marked() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    {
        // Version 3 differs only in what is undone here.
        let m = dir.store(&e);
        say(&m, Role::Assistant, "Boilers like yours last long", 0).await;
        say(&m, Role::User, "The boiler is broken, I wonder what to do about it", 1).await;
        let web = say(&m, Role::Assistant, "SECRET page", 2).await;
        m.set_web_steps(&web, &[]).unwrap();
        say(&m, Role::User, "And what would a new one cost me", 3).await;
        say(&m, Role::Assistant, "SECRET again", 4).await;
        m.remember("The user has a cat.", "other").await.unwrap();
    }
    let db = rusqlite::Connection::open(dir.0.join("memory.sqlite3")).unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys = OFF;
         CREATE TABLE old (id INTEGER PRIMARY KEY AUTOINCREMENT, turn_seq INTEGER REFERENCES turns(seq) ON DELETE CASCADE,
            fact_seq INTEGER REFERENCES facts(seq) ON DELETE CASCADE, text TEXT NOT NULL, embedder TEXT, embedding BLOB,
            CHECK ((turn_seq IS NULL) <> (fact_seq IS NULL)));
         INSERT INTO old SELECT id, turn_seq, fact_seq, text, embedder, embedding FROM passages;
         DROP TABLE passages; DROP TABLE notes; ALTER TABLE old RENAME TO passages;
         CREATE INDEX passages_by_turn ON passages(turn_seq);
         CREATE INDEX passages_by_fact ON passages(fact_seq);
         CREATE TRIGGER passages_added AFTER INSERT ON passages BEGIN
            INSERT INTO passages_fts(rowid, text) VALUES (new.id, new.text); END;
         CREATE TRIGGER passages_removed AFTER DELETE ON passages BEGIN
            INSERT INTO passages_fts(passages_fts, rowid, text) VALUES ('delete', old.id, old.text); END;
         PRAGMA user_version = 2;",
    )
    .unwrap();
    drop(db);

    let m = dir.store(&e);
    assert_eq!(m.embed_pending(|| true).await.unwrap(), 0, "no vector was lost");
    let r = m.recall("the boiler is broken", 5, 5, &[]).await.unwrap();
    assert!(r.turns.iter().any(|t| t.content.contains("boiler is broken")));
    m.add_note(&note("n", "the boiler", None, at(0))).unwrap();
    assert_eq!(m.recall("talked about the boiler", 5, 5, &[]).await.unwrap().notes.len(), 1);
    assert!(m.forget_fact(&m.list_facts().unwrap()[0].id).unwrap());
    assert!(m.recall("has a cat", 5, 5, &[]).await.unwrap().facts.is_empty(), "the keyword index still follows");
    model.then(|| Ok(form("The boiler", "The user has a broken boiler.", "none")));
    write(&m, &model, 100).await;
    assert!(model.prompt(0).contains("Boilers like yours") && !model.prompt(0).contains("SECRET"));
}
