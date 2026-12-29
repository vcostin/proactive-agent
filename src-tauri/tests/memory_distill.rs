//! Distillation, with a scripted model.

mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use proactive_agent_lib::memory::{run_memory_loop, Distilled, MemoryPacing, MemoryStore, Role};
use support::*;

fn fact_texts(m: &MemoryStore) -> Vec<String> {
    let mut t: Vec<_> = m.list_facts().unwrap().into_iter().map(|f| f.text).collect();
    t.sort();
    t
}

async fn distill(m: &MemoryStore, model: &Arc<FakeModel>) -> Distilled {
    m.distill_next(model.as_ref(), &never_busy()).await.unwrap()
}

#[tokio::test]
async fn each_turn_is_handled_once_even_across_restarts() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    say(&m, Role::User, "I have a cat", 0).await;
    say(&m, Role::User, "I play the cello", 1).await;
    model.finds(&[(1, "The user has a cat."), (2, "The user plays the cello.")]);
    model.decides("add", 0);
    assert_eq!(distill(&m, &model).await, Distilled::Batch { added: 2, updated: 0 });
    let prompt = model.prompt(0);
    assert!(prompt.find("I have a cat") < prompt.find("I play the cello"), "oldest first");
    let dates: Vec<_> = m.list_facts().unwrap().iter().map(|f| f.created_at).collect();
    assert_eq!(dates, [at(1), at(0)], "a fact is dated by when it was said");

    drop(m);
    let m = dir.store(&e);
    assert_eq!(distill(&m, &model).await, Distilled::UpToDate);
    say(&m, Role::User, "Good evening", 2).await;
    model.finds(&[]);
    distill(&m, &model).await;
    assert!(!model.prompt(model.calls() - 1).contains("I have a cat"));
}

#[tokio::test]
async fn only_the_users_words_are_learned_from() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    say(&m, Role::Assistant, "You surely love sailing!", 0).await;
    say(&m, Role::User, "ok", 1).await;
    say(&m, Role::Proactive, "I looked at your notes. Do you have children?", 2).await;
    say(&m, Role::User, "yes, two", 3).await;
    // A fact citing a message that does not exist is dropped.
    model.finds(&[(2, "The user has two children."), (7, "The user loves sailing.")]);
    distill(&m, &model).await;
    let prompt = model.prompt(0);
    assert!(!prompt.contains("sailing") && !prompt.contains("your notes"));
    assert!(prompt.contains("Do you have children?"), "needed to understand \"yes, two\"");
    assert_eq!(fact_texts(&m), ["The user has two children."]);
    assert!(model.asked.lock().unwrap()[0].json_schema.is_some());
}

#[tokio::test]
async fn dates_are_looked_up_and_never_left_dangling() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    say(&m, Role::User, "I moved to Cluj last week", 0).await;
    say(&m, Role::User, "The exam is tomorrow", 3 * 1440).await;
    model.finds(&[(1, "The user moved to Cluj last week.")]).finds(&[(1, "The user has an exam on 5 December 2026.")]);
    model.decides("add", 0);
    while distill(&m, &model).await != Distilled::UpToDate {}
    
    // Each day is read on its own.
    assert!(!model.prompt(1).contains("moved to Cluj"));
    assert!(model.prompt(1).contains("sent on Friday 4 December 2026"));
    assert!(model.prompt(1).contains("Tomorrow is Saturday 5 December 2026"));
    assert_eq!(
        fact_texts(&m),
        ["The user has an exam on 5 December 2026.", "The user moved to Cluj last week (said on 1 December 2026)."]
    );
}

#[tokio::test]
async fn turns_without_user_text_need_no_model() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    say(&m, Role::Proactive, "How did it go?", 0).await;
    distill(&m, &model).await;
    assert_eq!(distill(&m, &model).await, Distilled::UpToDate);
    assert_eq!(model.calls(), 0);
}

#[tokio::test]
async fn a_changed_fact_replaces_the_old_one() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    say(&m, Role::User, "I live in Bucharest", 0).await;
    model.finds(&[(1, "The user lives in Bucharest.")]);
    distill(&m, &model).await;
    let id = m.list_facts().unwrap()[0].id.clone();

    say(&m, Role::User, "I live in Cluj now", 60).await;
    model.finds(&[(1, "The user lives in Cluj.")]).decides("update", 1);
    assert_eq!(distill(&m, &model).await, Distilled::Batch { added: 0, updated: 1 });
    let facts = m.list_facts().unwrap();
    assert_eq!((facts.len(), facts[0].text.as_str(), &facts[0].id), (1, "The user lives in Cluj.", &id));
    assert_eq!(facts[0].created_at, at(60));
    let r = m.recall("lives in Bucharest", 5, 0, &[]).await.unwrap();
    assert!(r.facts.iter().all(|f| !f.text.contains("Bucharest")), "the old text is no longer searchable");

    // Repeating it, in the same or other words, changes nothing.
    say(&m, Role::User, "I live in Cluj", 61).await;
    model.finds(&[(1, "The user lives in Cluj!"), (1, "The user currently lives in Cluj.")]).decides("ignore", 0);
    assert_eq!(distill(&m, &model).await, Distilled::Batch { added: 0, updated: 0 });
    assert_eq!(fact_texts(&m), ["The user lives in Cluj."]);
}

#[tokio::test]
async fn two_changes_in_one_batch_leave_only_the_last() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    say(&m, Role::User, "I live in Bucharest", 0).await;
    say(&m, Role::User, "I live in Cluj now", 1).await;
    model
        .finds(&[(1, "The user lives in Bucharest."), (2, "The user lives in Cluj.")])
        .decides("update", 1);
    assert_eq!(distill(&m, &model).await, Distilled::Batch { added: 1, updated: 0 });
    assert_eq!(fact_texts(&m), ["The user lives in Cluj."]);
}

#[tokio::test]
async fn older_statements_do_not_overwrite_newer_facts() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    say(&m, Role::User, "I live in Cluj", 100).await;
    model.finds(&[(1, "The user lives in Cluj.")]);
    distill(&m, &model).await;
    say(&m, Role::User, "I live in Bucharest", 1).await; // as an import would add it
    model.finds(&[(1, "The user lives in Bucharest.")]).decides("update", 1);
    distill(&m, &model).await;
    assert_eq!(fact_texts(&m), ["The user lives in Cluj."]);
}

#[tokio::test]
async fn failures_lose_nothing() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    say(&m, Role::User, "I have a cat and a cat flap", 0).await;
    model.then(|| anyhow::bail!("server gone"));
    model.then(|| Ok(r#"{"facts":[{"fa"#.into()));
    model.finds(&[(1, "The user has a cat."), (1, "The user has a cat flap.")]);
    model.then(|| anyhow::bail!("server gone between two calls"));
    for _ in 0..3 {
        assert!(m.distill_next(model.as_ref(), &never_busy()).await.is_err());
        assert_eq!(m.fact_count().unwrap(), 0);
    }
    e.set_up(false);
    model.finds(&[(1, "The user has a cat.")]);
    assert!(m.distill_next(model.as_ref(), &never_busy()).await.is_err());
    e.set_up(true);
    model.finds(&[(1, "The user has a cat.")]);
    assert_eq!(distill(&m, &model).await, Distilled::Batch { added: 1, updated: 0 });
}

#[tokio::test]
async fn a_forgotten_fact_does_not_come_back() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    say(&m, Role::User, "I have a cat", 0).await;
    model.finds(&[(1, "The user has a cat.")]);
    distill(&m, &model).await;
    // Said again, and not yet distilled when the user deletes the fact.
    say(&m, Role::User, "My cat is asleep. I also play the cello", 1).await;
    assert!(m.forget_fact(&m.list_facts().unwrap()[0].id).unwrap());
    model.finds(&[(1, "The user has a cat."), (1, "The user plays the cello.")]);
    distill(&m, &model).await;
    assert_eq!(fact_texts(&m), ["The user plays the cello."]);

    // Saying it again later is a new statement.
    say(&m, Role::User, "I have a cat", 2).await;
    model.finds(&[(1, "The user has a cat.")]).decides("add", 0);
    distill(&m, &model).await;
    assert_eq!(m.fact_count().unwrap(), 2);
}

#[tokio::test]
async fn deleting_during_a_distillation_wins() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    say(&m, Role::User, "I have a cat", 0).await;
    let wiped = m.clone();
    model.then(move || {
        wiped.clear_all()?;
        Ok(r#"{"facts":[{"about":"user","fact":"The user has a cat.","kind":"other","message":1}]}"#.into())
    });
    assert_eq!(distill(&m, &model).await, Distilled::Interrupted);
    assert_eq!((m.fact_count().unwrap(), m.turn_count().unwrap()), (0, 0));
    assert_eq!(distill(&m, &model).await, Distilled::UpToDate);

    m.remember("The user has a cat.", "other").await.unwrap();
    say(&m, Role::User, "The cat is called Pixel", 1).await;
    let forgetting = m.clone();
    model.finds(&[(1, "The user has a cat called Pixel.")]).then(move || {
        forgetting.forget_fact(&forgetting.list_facts()?[0].id)?;
        Ok(r#"{"comparison":"","decision":"update","fact":1}"#.into())
    });
    // The remembered fact is dated now, the turn long ago; only the deletion matters here.
    assert_eq!(distill(&m, &model).await, Distilled::Interrupted);
    assert_eq!(m.fact_count().unwrap(), 0);
}

#[tokio::test]
async fn a_very_long_message_is_read_in_parts() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    let long: String = (0..1500).map(|i| format!("слово{i} ")).collect();
    say(&m, Role::User, &long, 0).await;
    say(&m, Role::User, "the end", 1).await;
    let mut calls = 0;
    loop {
        model.finds(&[]);
        if distill(&m, &model).await == Distilled::UpToDate {
            break;
        }
        calls += 1;
    }
    assert!((4..10).contains(&calls), "{calls}");
    let all: String = (0..calls).map(|i| model.prompt(i)).collect();
    for i in 0..1500 {
        assert_eq!(all.matches(&format!("слово{i} ")).count() + all.matches(&format!("слово{i}\n")).count()
            + usize::from(all.contains(&format!("слово{i}You"))), 1, "word {i}");
    }
}

fn fast(pause_ms: u64) -> MemoryPacing {
    let ms = Duration::from_millis;
    MemoryPacing { tick: ms(5), pause: ms(pause_ms), retry: ms(20) }
}

async fn eventually(what: &str, ok: impl Fn() -> bool) {
    for _ in 0..300 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never happened: {what}");
}

#[tokio::test]
async fn the_loop_yields_to_chat_and_recovers_from_errors() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    e.set_up(false);
    say(&m, Role::User, "I have a cat", 0).await;
    e.set_up(true);
    let chatting = Arc::new(AtomicBool::new(false));
    let busy = chatting.clone();
    model.hang.store(true, Ordering::SeqCst);
    tokio::spawn(run_memory_loop(m.clone(), model.clone(), Arc::new(move || busy.load(Ordering::SeqCst)), fast(0)));

    eventually("distillation starts", || model.calls() == 1).await;
    chatting.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(model.calls(), 1, "nothing starts during a reply");
    model.hang.store(false, Ordering::SeqCst);
    model.then(|| anyhow::bail!("not ready")).finds(&[(1, "The user has a cat.")]);
    chatting.store(false, Ordering::SeqCst);
    eventually("the fact is learned", || m.fact_count().unwrap() == 1).await;
    assert_eq!(m.embed_pending(|| true).await.unwrap(), 0, "the loop has embedded the turn");
}

#[tokio::test]
async fn the_loop_waits_for_a_pause() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    m.record_turn(proactive_agent_lib::memory::NewTurn {
        role: Role::User,
        content: "I have a cat".into(),
        created_at: chrono::Utc::now(),
    })
    .await
    .unwrap();
    model.finds(&[]);
    tokio::spawn(run_memory_loop(m, model.clone(), never_busy(), fast(400)));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(model.calls(), 0);
    eventually("distillation after the pause", || model.calls() == 1).await;
}

#[tokio::test]
async fn a_fact_saved_during_the_chat_replaces_the_old_one_later() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    m.remember_at("The user lives in Bucharest.", "other", at(0)).await.unwrap();
    m.remember_at("The user has a cat.", "other", at(0)).await.unwrap();
    say(&m, Role::User, "I live in Cluj now", 60).await;
    m.remember_at("The user lives in Cluj.", "other", at(60)).await.unwrap();
    // The extraction finds the same again, which needs no second comparison.
    model.finds(&[(1, "The user lives in Cluj.")]).decides("update", 1);
    assert_eq!(distill(&m, &model).await, Distilled::Batch { added: 0, updated: 1 });
    assert_eq!(fact_texts(&m), ["The user has a cat.", "The user lives in Cluj."]);
    assert_eq!(model.calls(), 2);

    // Once compared, it is an ordinary fact.
    say(&m, Role::User, "ok", 120).await;
    model.finds(&[]);
    distill(&m, &model).await;
    assert_eq!(model.calls(), 3);
}

#[tokio::test]
async fn facts_from_one_message_do_not_replace_each_other() {
    let (dir, e, model) = (TempDir::new(), FakeEmbedder::start().await, FakeModel::new());
    let m = dir.store(&e);
    m.remember_at("The user lives in Bucharest.", "other", at(0)).await.unwrap();
    say(&m, Role::User, "I live in Cluj, not in Bucharest", 60).await;
    model.finds(&[(1, "The user lives in Cluj."), (1, "The user no longer lives in Bucharest.")]);
    model.decides("update", 1).decides("update", 1);
    distill(&m, &model).await;
    assert_eq!(fact_texts(&m), ["The user lives in Cluj.", "The user no longer lives in Bucharest."]);
}
