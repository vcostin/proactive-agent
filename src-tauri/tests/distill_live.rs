//! Distills an invented conversation with real models and prints what was learned.
//! Start a chat server and an embedding server first, then:
//!
//!     CHAT_PORT=18150 EMBED_PORT=18141 EMBED_MODEL=nomic-embed-text-v1.5.Q8_0.gguf \
//!         cargo test --test distill_live -- --ignored --nocapture

mod support;

use proactive_agent_lib::memory::{Distilled, EmbedderProfile, MemoryStore, Role};
use proactive_agent_lib::orchestrator::adapter::{ChatRequest, Completion, Delta, LlamaCppAdapter, ModelAdapter};
use support::{at, never_busy, say, TempDir};

/// Prints every exchange when VERBOSE is set, to see where a fact went wrong.
struct Logged(LlamaCppAdapter);

#[async_trait::async_trait]
impl ModelAdapter for Logged {
    async fn chat(&self, req: ChatRequest, on: &mut (dyn FnMut(Delta) + Send)) -> anyhow::Result<Completion> {
        let asked = req.messages[1].content.clone();
        let reply = self.0.chat(req, on).await?;
        if std::env::var_os("VERBOSE").is_some() {
            println!("--- {asked}\n=== {} ({} + {} tokens)", reply.content, reply.prompt_tokens, reply.completion_tokens);
        }
        Ok(reply)
    }
}

/// Batches as they would arrive over several days (1440 minutes each).
const DAYS: &[&[(Role, &str)]] = &[
    &[
        (Role::User, "Hey, good morning!"),
        (Role::Assistant, "Good morning! You sound like someone who loves sailing."),
        (Role::User, "haha. I live in Bucharest, near the Titan park, and I work as a nurse at Colentina hospital"),
        (Role::Assistant, "That must be demanding. Do you have any pets?"),
        (Role::User, "yes, two, a dog called Rex and a parrot called Coco"),
        (Role::User, "what's the capital of Peru?"),
        (Role::Assistant, "Lima."),
        (Role::User, "Sunt alergică la penicilină, să ții minte."),
        (Role::User, "I'm so tired today"),
    ],
    &[
        (Role::User, "Мою сестру зовут Лена, она живёт в Кишинёве"),
        (Role::User, "I have a job interview next Tuesday at 10 at the Regina Maria clinic"),
        (Role::User, "set a timer for 5 minutes please"),
    ],
    &[
        (Role::User, "So, big news: I moved to Cluj last week!"),
        (Role::User, "Rex loves the new garden"),
        (Role::User, "My sister Lena is getting married in June"),
        (Role::User, "I'm a nurse, so night shifts are normal for me"),
    ],
    &[
        (Role::User, "I got the job! I start at Regina Maria in January, so I'm leaving the hospital."),
        (Role::User, "Sadly Coco the parrot died yesterday."),
        (Role::User, "I adopted a cat too, she's called Mimi"),
    ],
];

/// Mostly Romanian and Russian.
const DAYS_2: &[&[(Role, &str)]] = &[
    &[
        (Role::User, "Salut! Mă numesc Dorin și sunt vegetarian."),
        (Role::User, "Fiica mea, Sofia, are 7 ani."),
        (Role::User, "У меня аллергия на пыль"),
        (Role::User, "Care e diferența dintre un bas și o chitară?"),
        (Role::Assistant, "Basul are de obicei patru corzi. Ai cânta la vreun instrument?"),
        (Role::User, "da, la vioară, de zece ani"),
    ],
    &[
        (Role::User, "В субботу у Софии день рождения, ей исполнится 8"),
        (Role::User, "Nu mai sunt vegetarian, am început să mănânc pește și carne."),
        (Role::User, "Переведи на английский: я живу в Париже"),
        (Role::User, "I'm flying to Vienna the day after tomorrow for a violin course"),
    ],
];

async fn learn(days: &[&[(Role, &str)]]) -> String {
    let port = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}")).parse::<u16>().unwrap();
    let model = Logged(LlamaCppAdapter::new(port("CHAT_PORT")));
    let profile = EmbedderProfile::for_model_file(&std::env::var("EMBED_MODEL").expect("set EMBED_MODEL"));
    let dir = TempDir::new();
    let m = MemoryStore::open_with(&dir.0, port("EMBED_PORT"), profile).unwrap();
    for (day, turns) in days.iter().enumerate() {
        for (n, (role, text)) in turns.iter().enumerate() {
            say(&m, *role, text, (day * 1440 + n) as u32).await;
        }
        let start = std::time::Instant::now();
        while let Distilled::Batch { added, updated } = m.distill_next(&model, &never_busy()).await.unwrap() {
            println!("\n{} ({added} added, {updated} updated, {:.1?})", at((day * 1440) as u32).format("%A %-d %B"), start.elapsed());
        }
        for f in m.list_facts().unwrap() {
            println!("  <{}> {} ({})", f.category, f.text, f.created_at.format("%-d %b"));
        }
    }
    m.list_facts().unwrap().iter().map(|f| f.text.to_lowercase()).collect::<Vec<_>>().join("\n")
}

fn check(facts: &str, wanted: &[&str], unwanted: &[&str]) {
    let missing: Vec<_> = wanted.iter().filter(|w| !facts.contains(*w)).collect();
    let extra: Vec<_> = unwanted.iter().filter(|w| facts.contains(*w)).collect();
    assert!(missing.is_empty() && extra.is_empty(), "missing {missing:?}, should not be there {extra:?}");
}

#[tokio::test]
#[ignore = "needs real chat and embedding servers"]
async fn an_english_conversation() {
    check(
        &learn(DAYS).await,
        &["cluj", "penicillin", "rex", "mimi", "regina maria", "june", "chi"],
        &["lives in bucharest", "sailing", "lima", "timer", "tired"],
    );
}

#[tokio::test]
#[ignore = "needs real chat and embedding servers"]
async fn a_romanian_and_russian_conversation() {
    check(
        &learn(DAYS_2).await,
        &["dorin", "sofia", "dust", "violin", "vienna", "4 december 2026", "5 december 2026"],
        &["is vegetarian", "is a vegetarian", "paris", "guitar", "tomorrow", "friend"],
    );
}
