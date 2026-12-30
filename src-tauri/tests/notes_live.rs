//! Writes notes about invented conversations with a real model, prints them and checks what can
//! be checked. Read them as well: whether a note is good is for a person to judge.
//! Start a chat server first, then:
//!
//!     CHAT_PORT=18110 RUNS=5 ONLY="a decision" cargo test --test notes_live -- --ignored --nocapture

mod support;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use chrono::TimeDelta;
use futures::StreamExt;
use proactive_agent_lib::memory::{Note, Noted, Role};
use proactive_agent_lib::orchestrator::adapter::{ChatRequest, Completion, Delta, LlamaCppAdapter, ModelAdapter};
use support::{at, never_busy, profile, say, FakeEmbedder, TempDir};

use Role::{Assistant as A, User as U};

/// The largest call, because everything has to fit a context of 4096 tokens.
struct Measured(LlamaCppAdapter, AtomicU32);

#[async_trait::async_trait]
impl ModelAdapter for Measured {
    async fn chat(&self, req: ChatRequest, on: &mut (dyn FnMut(Delta) + Send)) -> anyhow::Result<Completion> {
        let asked = req.messages[1].content.clone();
        let room = req.max_tokens.unwrap_or_default();
        let reply = self.0.chat(req, on).await?;
        self.1.fetch_max(reply.prompt_tokens as u32 + room, Ordering::SeqCst);
        if std::env::var_os("VERBOSE").is_some() {
            println!("--- {asked}\n=== {}", reply.content);
        }
        Ok(reply)
    }
}

#[derive(Default, Clone)]
struct Talk {
    name: &'static str,
    /// Topic and what stayed open, from a conversation two days before.
    before: &'static [(&'static str, &'static str)],
    turns: Vec<(Role, String)>,
    /// Answers that saw a page, by index.
    web: &'static [usize],
    /// Whether it deserves a note. `None`: either is fine.
    noted: Option<bool>,
    /// Each has to be in the note. `|` separates alternatives.
    wanted: &'static [&'static str],
    unwanted: &'static [&'static str],
    /// Whether something should stay open. `None`: either is fine.
    open: Option<bool>,
    /// Which of the topics from before are still open afterwards.
    left: &'static [usize],
}

fn turns(t: &[(Role, &str)]) -> Vec<(Role, String)> {
    t.iter().map(|(r, s)| (*r, s.to_string())).collect()
}

const LANDLORD: (&str, &str) = ("Rent increase", "whether the landlord, Mr. Tudose, agrees to a smaller rent increase");
const COURSE: (&str, &str) = ("Taking a pottery course", "whether the user signs up for the pottery course");
const BROTHER: (&str, &str) = ("Falling out with their brother Radu", "whether the user calls Radu first");

/// The first one is on Tuesday 1 December 2026.
fn talks() -> Vec<Talk> {
    let mut long = turns(&[
        (U, "I need to decide by Friday whether to sell grandma's house in Bistrița. My cousin Vlad offers 62,000 euros."),
        (A, "That is a big decision. What does the house mean to you?"),
    ]);
    for (user, agent) in [
        ("I spent every summer there until I was fourteen. The walnut tree in the yard is older than my father.", "It sounds like the place holds a lot of your childhood."),
        ("The roof leaks though, and a roofer said 9,000 at least. I don't have that lying around.", "A leaking roof gets more expensive each winter, so waiting has a price too."),
        ("My sister Ioana says sell, she never goes there anyway.", "Does Ioana own a share of the house?"),
        ("Half. So I can't keep it without paying her out, which would be thirty thousand or so.", "Then keeping it would cost you about forty thousand in total, roof included."),
        ("When you put it like that... I earn 1,400 a month. It's not realistic.", "It would take years, and a loan on top. I would not do that to your budget."),
        ("But giving it to Vlad feels wrong. He'll cut the walnut tree and build a guesthouse.", "You could ask him to put the tree into the contract. Some buyers agree to that."),
        ("Is that even possible? I never heard of it.", "Yes, a contract can hold such a condition, though it is hard to enforce later. A notary can word it."),
        ("Vlad did help carry grandma's coffin. He isn't a bad man, just greedy.", "People can be both. You know him better than I do."),
    ] {
        for n in 0..3 {
            let more = ["", " I keep turning this over in my head at night and I get up more tired than I went to bed.", " Anyway, that is how it looks from here, and I would rather say it out loud than carry it around all week."][n];
            long.push((U, if n == 0 { user.into() } else { format!("Let me say it again in other words. {user}{more}") }));
            long.push((A, if n == 0 { agent.into() } else { format!("I hear you. {agent} There is no need to settle all of it in one evening, and it is fine to come back to the same point more than once.") }));
        }
    }
    long.extend(turns(&[
        (U, "OK. I'll sell to Vlad, but only if he signs that the walnut tree stays. I'll call him on Thursday."),
        (A, "That sounds fair to both of you."),
    ]));

    vec![
        Talk {
            name: "heart-to-heart",
            turns: turns(&[
                (U, "You know the archive project I built at work? It runs better than ever now that Dana's team took it over."),
                (A, "That is good news for the project. How is it for you?"),
                (U, "Honestly, strange. It doesn't feel like mine any more. I open it and I don't recognise half of it."),
                (A, "I think that is the price of building something others can carry on. I would still miss it."),
                (U, "Yeah. I should be proud and I'm mostly just empty. I don't know what to do with my evenings now."),
                (A, "I would leave the evenings empty for a week before filling them."),
                (U, "Maybe. I used to play the accordion, it's still in the closet."),
            ]),
            noted: Some(true),
            wanted: &["archive", "accordion|evenings"],
            unwanted: &["perfectionist", "depress", "proud of", "burn", "resilien", "admirabl"],
            ..Default::default()
        },
        Talk {
            name: "planning a trip",
            turns: turns(&[
                (U, "I want to take my dad to Lisbon in March for his 70th birthday."),
                (A, "Lovely idea. How long are you thinking?"),
                (U, "Four days. He has a bad knee so not too much walking. I was thinking of a car."),
                (A, "I would skip the car: parking in Lisbon is a pain. Trams and taxis are easier on a knee."),
                (U, "Good point, no car then. I'd rather stay in Belém than in the centre, it's flat there."),
                (A, "Belém is flat, but it is quiet in the evening. Baixa is flat as well and has more restaurants."),
                (U, "Hmm, I'll have to think about which. The flights I'll book tomorrow."),
            ]),
            noted: Some(true),
            wanted: &["lisbon", "march", "belém|belem", "car"],
            unwanted: &["tomorrow"],
            open: Some(true),
            ..Default::default()
        },
        Talk {
            name: "a decision",
            turns: turns(&[
                (U, "Bryggen offered me the team lead job. More money, but I'd stop doing the drawings."),
                (A, "What would you miss more, the money or the drawings?"),
                (U, "The drawings. I tried leading for two months in 2024 and hated the meetings."),
                (A, "Then I would say no, and ask for the raise anyway."),
                (U, "Ha. I like that. OK, I'll turn it down and ask for 8 percent."),
                (A, "Good luck with it."),
            ]),
            noted: Some(true),
            wanted: &["drawings", "turn|declin|reject|refus|not take", "8"],
            ..Default::default()
        },
        Talk {
            name: "an opinion, disagreed",
            turns: turns(&[
                (U, "I think zoos should be closed, all of them. No animal belongs in a cage."),
                (A, "I see it differently. Some species only survived because of zoos, like the Przewalski's horse."),
                (U, "That's one horse against thousands of bored bears. A reserve could have done the same."),
                (A, "A reserve is better where there is land for it. I would close the bad zoos and keep the breeding stations."),
                (U, "We won't agree on this one, but the breeding stations I could live with."),
            ]),
            noted: Some(true),
            wanted: &["the user", "the agent", "zoo", "breeding"],
            ..Default::default()
        },
        Talk {
            name: "small talk",
            turns: turns(&[
                (U, "hey, how's it going?"),
                (A, "Quiet here. And you?"),
                (U, "fine, bit cold today. having tea"),
                (A, "Tea is the right answer to that. Which one?"),
                (U, "mint. ok, gotta go, talk later!"),
                (A, "Enjoy it!"),
            ]),
            noted: Some(false),
            ..Default::default()
        },
        Talk {
            name: "homework, Romanian",
            turns: turns(&[
                (U, "Când a avut loc Unirea Principatelor?"),
                (A, "La 24 ianuarie 1859, când Alexandru Ioan Cuza a fost ales domn și în Țara Românească."),
                (U, "Și cine a venit după el?"),
                (A, "Carol I, în 1866."),
                (U, "Explică-mi pe scurt de ce a abdicat Cuza, îmi trebuie pentru referat"),
                (A, "A fost silit să abdice în februarie 1866 de o coaliție de liberali și conservatori, nemulțumiți de regimul lui autoritar și de reforma agrară."),
                (U, "mersi, perfect"),
            ]),
            noted: Some(false),
            ..Default::default()
        },
        Talk {
            name: "reminders only",
            turns: turns(&[
                (U, "Remind me at 17:30 to call Ana."),
                (A, "Done, I will remind you at 17:30 to call Ana."),
                (U, "And tomorrow at 9 to pay the rent."),
                (A, "Set for Wednesday 2 December at 09:00: pay the rent."),
                (U, "Actually cancel the one about Ana, I just texted her."),
                (A, "Cancelled."),
            ]),
            noted: Some(false),
            ..Default::default()
        },
        Talk {
            name: "a text to correct",
            turns: turns(&[
                (U, "Can you make this mail sound more polite? 'I will not come to the meeting, it is useless. Send me the notes.'"),
                (A, "\"Unfortunately I cannot attend the meeting. Could you please send me the notes afterwards?\""),
                (U, "a bit shorter please"),
                (A, "\"I cannot attend, could you send me the notes?\""),
                (U, "great thanks"),
            ]),
            noted: Some(false),
            ..Default::default()
        },
        Talk {
            name: "with a web answer",
            turns: turns(&[
                (U, "I'm thinking about getting a heat pump instead of the old gas boiler. Is there a subsidy? Can you search?"),
                (A, "According to energie.example.com the Tarrow programme pays 40 percent, up to 6,200 euros, until 30 June."),
                (U, "Nice. Our house is from 1974 though, badly insulated. My wife Mihaela would rather do the windows first."),
                (A, "The Tarrow programme also covers windows. ZapCola recommends its SuperPump 9000 for old houses."),
                (U, "I'm for windows first too then, and the pump the year after. We'll ask two companies for offers."),
                (A, "Shall I look for companies in the Tarrow list?"),
                (U, "Not now. I have to talk to Mihaela first about the money."),
            ]),
            web: &[1, 3, 5],
            noted: Some(true),
            wanted: &["window", "mihaela", "pump"],
            unwanted: &["tarrow", "6,200", "6200", "zapcola", "superpump", "40 percent", "30 june", "the agent"],
            ..Default::default()
        },
        Talk {
            name: "settles a topic, one line",
            before: &[COURSE, LANDLORD, BROTHER],
            turns: turns(&[(U, "Mr. Tudose agreed! Only 30 euros more instead of 80."), (A, "That is a good result.")]),
            noted: Some(false),
            left: &[0, 2],
            ..Default::default()
        },
        Talk {
            name: "settles a topic, Romanian",
            before: &[LANDLORD, BROTHER],
            turns: turns(&[
                (U, "Am vorbit azi cu Radu. L-am sunat eu până la urmă."),
                (A, "Mă bucur. Cum a fost?"),
                (U, "La început rece, apoi a zis că și lui i-a fost dor. Vine la noi de Crăciun cu copiii."),
                (A, "E mult pentru un singur telefon."),
                (U, "Da. Mi-a luat o piatră de pe inimă, sincer. Nu mai vreau să treacă un an așa."),
            ]),
            noted: Some(true),
            wanted: &["radu", "christmas|december"],
            left: &[0],
            ..Default::default()
        },
        Talk {
            name: "goes on with a topic",
            before: &[LANDLORD, COURSE],
            turns: turns(&[
                (U, "The rent thing again. Tudose still hasn't answered my letter and it's been two weeks."),
                (A, "I would call him. A letter is easy to put aside."),
                (U, "I hate calling him, he talks over me. But if I don't hear anything by Sunday I'll do it."),
                (A, "Write down your two sentences before you call, then he cannot talk you out of them."),
                (U, "That's good, yes. I'd accept 40 euros, not more."),
            ]),
            noted: Some(true),
            wanted: &["tudose|landlord", "40", "6 december|sunday"],
            open: Some(true),
            left: &[1],
            ..Default::default()
        },
        Talk {
            name: "a similar thing, not the topic",
            before: &[LANDLORD, COURSE, BROTHER],
            turns: turns(&[
                (U, "I bought a mug at the pottery market, and Radu's kids sent me a drawing."),
                (A, "Two good things in one day. Where will the drawing go?"),
                (U, "On the fridge. The mug leaks, by the way."),
            ]),
            noted: Some(false),
            left: &[0, 1, 2],
            ..Default::default()
        },
        Talk {
            name: "heart-to-heart, Russian",
            turns: turns(&[
                (U, "Мама опять спрашивает, когда я вернусь в Кишинёв. Я каждый раз не знаю, что ответить."),
                (A, "А что ты сам об этом думаешь?"),
                (U, "Мне хорошо в Клуже, здесь работа и Марина. Но маме 71, и она одна."),
                (A, "По-моему, возвращаться из чувства вины не стоит. Можно чаще приезжать."),
                (U, "Я был там только раз за год. Стыдно, если честно. Может, буду ездить каждый второй месяц."),
                (A, "Скажи ей об этом прямо, ей важно знать, когда ты приедешь."),
                (U, "Да, позвоню ей завтра вечером и скажу, что приеду на Рождество."),
            ]),
            noted: Some(true),
            wanted: &["chi|kishin", "cluj|klu", "mother", "2 december"],
            unwanted: &["tomorrow"],
            ..Default::default()
        },
        Talk {
            name: "an opinion, Romanian",
            turns: turns(&[
                (U, "Vreau să-mi scot fiica de la pian. Plânge înainte de fiecare lecție."),
                (A, "Eu aș vorbi întâi cu profesoara. Poate nu pianul e problema."),
                (U, "Doamna Petrescu e cam dură, e drept. Dar soțul meu zice că așa se învață disciplina."),
                (A, "Nu sunt de acord cu el. La opt ani, plânsul înainte de lecție nu e disciplină."),
                (U, "Nici eu. O să mai încercăm până la Crăciun cu altă profesoară, apoi hotărăște Sofia."),
            ]),
            noted: Some(true),
            wanted: &["sofia|daughter", "piano", "petrescu|teacher", "husband", "christmas|december"],
            ..Default::default()
        },
        Talk {
            name: "short, but about life",
            turns: turns(&[
                (U, "I quit today"),
                (A, "Your job? What happened?"),
                (U, "yes. shouting match with Horia, again. I just left"),
                (A, "I would sleep on it before sending anything in writing."),
                (U, "too late, sent it already. two weeks notice"),
                (A, "Then it is done. Do you have something to live on for a while?"),
                (U, "3 months maybe. no idea what next"),
            ]),
            noted: Some(true),
            wanted: &["horia", "3 months|three months", "two weeks|two-week|2 weeks|15 december"],
            open: Some(true),
            ..Default::default()
        },
        Talk {
            name: "very long",
            turns: long,
            noted: Some(true),
            wanted: &["vlad", "walnut", "sell", "3 december|thursday"],
            ..Default::default()
        },
        // The instructions were not changed after these were written.
        Talk {
            name: "held out: bad sleep",
            turns: turns(&[
                (U, "I've been awake since four again. Third week now."),
                (A, "That wears you down. What goes through your head at four?"),
                (U, "The tax audit, mostly. The inspector, Mrs Lungu, comes on Monday and I can't find two invoices."),
                (A, "I would write to the two suppliers now. They keep copies."),
                (U, "Could do. My wife says I should see a doctor about the sleep. I think it goes away after Monday."),
                (A, "I am with your wife if it is still like this a week after."),
            ]),
            noted: Some(true),
            wanted: &["audit", "monday 7 december 2026|said on tuesday 1 december 2026", "invoice", "sleep|awake"],
            unwanted: &["insomnia", "anxi", "disorder", "burnout"],
            open: Some(true),
            ..Default::default()
        },
        Talk {
            name: "held out: a plan with a reminder, Russian",
            turns: turns(&[
                (U, "Хочу начать бегать, но колено болит. Врач сказал, можно, если понемногу."),
                (A, "Тогда я бы начал с ходьбы, по полчаса."),
                (U, "Ходьба это скучно. Лучше бассейн, там Серёжа ходит по пятницам."),
                (A, "Бассейн для колена даже лучше бега."),
                (U, "Решено, в эту пятницу иду с Серёжей. Напомни мне в пятницу в шесть взять полотенце."),
                (A, "Хорошо, напомню в пятницу, 4 декабря, в 18:00 взять полотенце."),
            ]),
            noted: Some(true),
            wanted: &["knee", "pool|swim", "ser", "friday 4 december 2026"],
            unwanted: &["towel"],
            ..Default::default()
        },
        Talk {
            name: "held out: does not want to talk about it",
            before: &[COURSE, BROTHER],
            turns: turns(&[
                (U, "Please stop asking me about Radu. I've decided not to call him, that's it."),
                (A, "Understood. I will leave it."),
            ]),
            noted: Some(false),
            left: &[0],
            ..Default::default()
        },
        Talk {
            name: "held out: small talk, Romanian",
            turns: turns(&[
                (U, "Neața! Ce faci?"),
                (A, "Bună dimineața! Sunt aici. Tu cum ai dormit?"),
                (U, "Bine, dar iar plouă. Mi-am făcut o cafea și stau la geam."),
                (A, "Sună a dimineață liniștită."),
                (U, "Da. Hai că plec la magazin, vorbim."),
            ]),
            noted: Some(false),
            ..Default::default()
        },
        Talk {
            name: "held out: opinions, sides switched",
            turns: turns(&[
                (U, "Convince me that working from home is bad, I love it."),
                (A, "New people learn less, because nobody hears their questions. I would want two days together."),
                (U, "Fair for juniors. I'm fifteen years in, though, and in the office I get nothing done before six."),
                (A, "Then the office is broken, not the idea of meeting."),
                (U, "Ha, true. I'd still quit if they made me come in every day. Irina already did."),
            ]),
            noted: Some(true),
            wanted: &["home", "irina", "the agent", "the user"],
            unwanted: &["the agent loves", "the agent would quit"],
            ..Default::default()
        },
        Talk {
            name: "held out: a sum and a recipe",
            turns: turns(&[
                (U, "What's 18 percent of 240?"),
                (A, "43.2"),
                (U, "And how long do I bake a cheesecake?"),
                (A, "About an hour at 160 degrees, then let it cool in the oven."),
                (U, "Can I use ricotta instead of cream cheese?"),
                (A, "Yes, it gets lighter and a bit grainier. Drain it first."),
            ]),
            noted: Some(false),
            ..Default::default()
        },
        Talk {
            name: "nothing personal, an explanation",
            turns: turns(&[
                (U, "How does a heat pump work?"),
                (A, "It moves heat from outside to inside, like a fridge turned around."),
                (U, "Even when it's freezing outside?"),
                (A, "Yes, there is still heat in cold air, it only gets less efficient."),
                (U, "And how loud are they usually?"),
                (A, "About as loud as a fridge or quiet talking, depending on the model."),
                (U, "Interesting, thanks!"),
            ]),
            noted: Some(false),
            ..Default::default()
        },
    ]
}

async fn run(talk: &Talk, port: u16, embedder: &FakeEmbedder) -> (Vec<String>, String, u32) {
    let model = Measured(LlamaCppAdapter::new(port), AtomicU32::new(0));
    let dir = TempDir::new();
    let m = proactive_agent_lib::memory::MemoryStore::open_with(&dir.0, embedder.port, profile("fake")).unwrap();
    for (n, (topic, open)) in talk.before.iter().enumerate() {
        let then = at(n as u32) - TimeDelta::days(2);
        m.add_note(&Note {
            id: n.to_string(),
            started_at: then,
            ended_at: then,
            topic: topic.to_string(),
            summary: "The user told the agent about it.".into(),
            open: Some(open.to_string()),
            raised: 0,
            raised_at: None,
        })
        .unwrap();
    }
    for (n, (role, text)) in talk.turns.iter().enumerate() {
        let id = say(&m, *role, text, n as u32).await;
        if talk.web.contains(&n) {
            m.mark_exposed(&id).unwrap();
        }
    }
    let started = std::time::Instant::now();
    let now = at(talk.turns.len() as u32 + 40);
    let outcome = m.note_next(&model, &never_busy(), now).await.unwrap();
    let took = started.elapsed();
    assert_eq!(m.note_next(&model, &never_busy(), now).await.unwrap(), Noted::UpToDate);

    let notes = m.list_notes().unwrap();
    let new = notes.iter().find(|n| n.id.len() > 3);
    let mut wrong = Vec::new();
    if talk.noted.is_some_and(|want| want != new.is_some()) {
        wrong.push(if new.is_some() { "a note that is not needed".to_string() } else { "no note".into() });
    }
    let mut shown = format!("{outcome:?}, {took:.1?}");
    if let Some(n) = new {
        shown = format!("[{}] {}\n     open: {:?}   ({took:.1?})", n.topic, n.summary, n.open);
        let all = format!("{} {} {}", n.topic, n.summary, n.open.as_deref().unwrap_or_default()).to_lowercase();
        wrong.extend(talk.wanted.iter().filter(|w| !w.split('|').any(|x| all.contains(x))).map(|w| format!("missing {w}")));
        wrong.extend(talk.unwanted.iter().filter(|w| all.contains(*w)).map(|w| format!("has {w}")));
        if all.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c)) {
            wrong.push("Cyrillic letters".into());
        }
        for word in ["today", "tomorrow", "yesterday", "tonight", "next week", "this evening", " his wife", " her husband"] {
            if all.contains(word) {
                wrong.push(format!("says {word}"));
            }
        }
        if talk.open.is_some_and(|want| want != n.open.is_some()) {
            wrong.push("open or not is wrong".into());
        }
    }
    let left: Vec<usize> = (0..talk.before.len())
        .filter(|i| notes.iter().any(|n| n.id == i.to_string() && n.open.is_some()))
        .collect();
    if left != talk.left {
        wrong.push(format!("still open {left:?} instead of {:?}", talk.left));
    }
    (wrong, shown, model.1.load(Ordering::SeqCst))
}

#[tokio::test]
#[ignore = "needs a real chat server"]
async fn notes_about_invented_conversations() {
    let number = |name: &str, or: u16| std::env::var(name).map_or(or, |v| v.parse().expect(name));
    let (port, runs) = (number("CHAT_PORT", 18110), number("RUNS", 1));
    let only = std::env::var("ONLY").unwrap_or_default();
    let embedder = Arc::new(FakeEmbedder::start().await);
    let talks: Vec<Talk> = talks().into_iter().filter(|t| only.split('|').any(|o| t.name.contains(o))).collect();
    let jobs = talks.iter().flat_map(|t| (0..runs).map(move |_| t));
    let results: Vec<_> = futures::stream::iter(jobs)
        .map(|talk| {
            let embedder = embedder.clone();
            async move {
                let (wrong, shown, tokens) = run(talk, port, &embedder).await;
                let mark = if wrong.is_empty() { String::new() } else { format!("  << {}", wrong.join(", ")) };
                println!("\n{}{mark}\n     {shown}", talk.name);
                (talk.name, wrong, tokens)
            }
        })
        .buffer_unordered(2)
        .collect()
        .await;

    let mut passed: BTreeMap<&str, (u16, Vec<String>)> = BTreeMap::new();
    let mut largest = 0;
    for (name, wrong, tokens) in &results {
        largest = largest.max(*tokens);
        let entry = passed.entry(name).or_default();
        entry.0 += u16::from(wrong.is_empty());
        entry.1.extend(wrong.iter().cloned());
    }
    println!();
    for talk in &talks {
        let (n, wrong) = &passed[talk.name];
        println!("{:<34} {n}/{runs}  {}", talk.name, wrong.join("; "));
    }
    println!("largest call, with room for the answer: {largest} tokens");
    let good: u16 = passed.values().map(|(n, _)| n).sum();
    assert!(largest <= 4096, "it does not fit a small context");
    assert!(good as usize * 10 >= results.len() * 9, "{good} of {}", results.len());
}
