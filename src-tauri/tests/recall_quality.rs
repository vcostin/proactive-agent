//! Measures recall on `fixtures/recall/set.json` with a real embedding model, and shows which
//! cutoff suits the model. Start an embedding server first, then:
//!
//!     EMBED_PORT=18141 EMBED_MODEL=nomic-embed-text-v1.5.Q8_0.gguf \
//!         cargo test --test recall_quality -- --ignored --nocapture

mod support;

use std::collections::{HashMap, HashSet};

use proactive_agent_lib::memory::{EmbedderProfile, MemoryStore, NewTurn, Role};
use serde::Deserialize;
use support::{at, TempDir};

#[derive(Deserialize)]
struct Set {
    facts: Vec<Item>,
    turns: Vec<Item>,
    queries: Vec<Query>,
}

#[derive(Deserialize)]
struct Item {
    id: String,
    role: Option<Role>,
    text: String,
}

#[derive(Deserialize)]
struct Query {
    #[serde(default)]
    holdout: bool,
    lang: String,
    text: String,
    relevant: HashSet<String>,
    #[serde(default)]
    ok: HashSet<String>,
}

#[derive(Default, Clone, Copy)]
struct Score {
    wanted: usize,
    found: usize,
    wrong: usize,
    /// Queries that should get nothing, and those that did.
    silent_wanted: usize,
    silent: usize,
}

impl Score {
    /// Weighs a wrong memory twice as heavily as a missing one.
    fn f_half(self) -> f32 {
        let missing = (self.wanted - self.found) as f32;
        1.25 * self.found as f32 / (1.25 * self.found as f32 + 0.25 * missing + self.wrong as f32).max(1.0)
    }
}

async fn measure(m: &MemoryStore, names: &HashMap<String, String>, queries: &[&Query], verbose: bool) -> Score {
    let mut s = Score::default();
    for q in queries {
        let r = m.recall(&q.text, 5, 5, &[]).await.unwrap();
        let got: HashSet<String> =
            r.facts.iter().map(|f| &f.text).chain(r.turns.iter().map(|t| &t.content)).map(|t| names[t].clone()).collect();
        let found = got.intersection(&q.relevant).count();
        let wrong: Vec<_> = got.iter().filter(|g| !q.relevant.contains(*g) && !q.ok.contains(*g)).collect();
        s.wanted += q.relevant.len();
        s.found += found;
        s.wrong += wrong.len();
        s.silent_wanted += usize::from(q.relevant.is_empty());
        s.silent += usize::from(q.relevant.is_empty() && wrong.is_empty());
        if verbose && (found < q.relevant.len() || !wrong.is_empty()) {
            let missing: Vec<_> = q.relevant.difference(&got).collect();
            println!("  {:?}: missing {missing:?}, wrong {wrong:?}", q.text);
        }
    }
    s
}

#[tokio::test]
#[ignore = "needs a real embedding server"]
async fn recall_quality() {
    let port = std::env::var("EMBED_PORT").expect("EMBED_PORT").parse().unwrap();
    let profile = EmbedderProfile::for_model_file(&std::env::var("EMBED_MODEL").expect("EMBED_MODEL"));
    let set: Set = serde_json::from_str(include_str!("fixtures/recall/set.json")).unwrap();
    let names: HashMap<_, _> =
        set.facts.iter().chain(&set.turns).map(|i| (i.text.clone(), i.id.clone())).collect();

    let dir = TempDir::new();
    let open = |cutoff| MemoryStore::open_with(&dir.0, port, EmbedderProfile { cutoff, ..profile.clone() }).unwrap();
    let m = open(profile.cutoff);
    for (n, t) in set.turns.iter().enumerate() {
        let turn = NewTurn { role: t.role.unwrap(), content: t.text.clone(), created_at: at(n as u32) };
        m.record_turn(turn).await.unwrap();
    }
    for f in &set.facts {
        m.remember(&f.text, "other").await.unwrap();
    }
    assert_eq!(m.embed_pending(|| true).await.unwrap(), 0, "the embedding server refused something");

    let pick = |keep: &dyn Fn(&Query) -> bool| set.queries.iter().filter(|q| keep(q)).collect::<Vec<_>>();
    let line = |label: &str, s: Score| {
        println!(
            "{label:<14} found {:>2}/{:<2}  wrong {:>3}  silent {:>2}/{:<2}  F0.5 {:.2}",
            s.found, s.wanted, s.wrong, s.silent, s.silent_wanted, s.f_half()
        )
    };

    println!("\n{} - choosing a cutoff (holdout queries not used)", profile.id);
    let tune = pick(&|q| !q.holdout);
    for step in -5..=5 {
        let cutoff = profile.cutoff + step as f32 * 0.02;
        line(&format!("{cutoff:.2}"), measure(&open(cutoff), &names, &tune, false).await);
    }

    println!("\nas shipped, cutoff {:.2}", profile.cutoff);
    for lang in ["en", "ro", "ru"] {
        line(lang, measure(&m, &names, &pick(&|q| q.lang == lang), false).await);
    }
    let held_out = measure(&m, &names, &pick(&|q| q.holdout), false).await;
    line("holdout", held_out);
    let all = measure(&m, &names, &pick(&|_| true), true).await;
    line("all", all);

    assert!(all.wrong * 10 <= all.found, "too many unrelated memories");
    assert!(held_out.f_half() >= 0.7, "recall is much worse than when it was last measured");
}
