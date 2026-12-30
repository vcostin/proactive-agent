//! Looking things up on the internet during a reply, and what follows from having done so.
//!
//! Two rules are kept here in code, because a model cannot be relied on to keep them:
//! - It opens only links the user sent or a search returned, so that a page cannot lead it on.
//! - Once text from the internet is in the conversation, it acts only on what the user's own
//!   message asks for. That is judged in a separate call which never sees the text.

use std::collections::HashMap;
use std::sync::{atomic::Ordering, Mutex};
use std::time::{Duration, Instant};

use chrono::Datelike;
use url::Url;

use super::adapter::{FunctionCall, Message};
use super::clock::LocalTime;
use super::context::{self, Exchange, Parts};
use super::passages::excerpt;
use super::prompt::{self, View, Wanted, Wishes};
use super::reply::Reply;
use super::{lock, tools, Agent};
use crate::config::InternetConfig;
use crate::memory::{closing_question, cut_point, Role, StoredTurn};
use crate::web::{address, Found, Hit, Page, StepKind, StepStatus, WebStep};

const MAX_PAGES: usize = 4;
const MAX_SEARCHES: usize = 3;
const MAX_QUERY_CHARS: usize = 200;
/// Tokens of one part of a page, at most.
const MAX_PART: usize = 8000;
/// Less than this of a page is not worth showing.
const MIN_PART: usize = 200;
/// Results of a search that are opened right away, and tokens of each at most.
const OPENED: usize = 2;
const MAX_OPENED: usize = 1500;
/// Not worth waiting longer for, because there are other results.
const OPEN_LIMIT: Duration = Duration::from_secs(6);
/// Beyond this a page is not looked at. Books on one page exist.
const MAX_PAGE_CHARS: usize = 600_000;
/// Pages of earlier replies the model is reminded of.
const MAX_REMINDED: usize = 5;

/// Turns after which a look-up no longer counts, see `settle`.
const SETTLED: usize = 20;

const NO_ROOM: &str = "There is no room left for it next to the conversation. A larger context size in Settings helps.";

/// What one reply may look up, and what it did.
pub struct Lookup {
    cfg: InternetConfig,
    input: String,
    /// What the assistant asked just before, which "yes, please" answers.
    question: Option<String>,
    /// What the user wrote just before.
    before: Option<String>,
    /// What may be opened.
    links: Vec<Url>,
    /// Address, part, and what was looked for in it.
    opened: Vec<(String, Option<usize>, String)>,
    pages: usize,
    searches: usize,
    /// The model was asked whether it means the old year in its search words.
    asked_about_year: bool,
    /// Something was looked up in this conversation. Failed attempts count: what a server says
    /// about a failure is a stranger's text as well.
    exposed: bool,
    wishes: Option<Wishes>,
}

impl Lookup {
    pub fn new(cfg: &InternetConfig, input: &str, parts: &Parts, steps: &HashMap<String, Vec<WebStep>>, exposed: bool) -> Self {
        let turns = || parts.history.iter().chain(&parts.recall.turns);
        let mut links = Vec::new();
        if cfg.read_links {
            links.extend(address::mentioned(input));
            links.extend(turns().filter(|t| t.role == Role::User).flat_map(|t| address::mentioned(&t.content)));
        }
        for step in turns().filter_map(|t| steps.get(&t.id)).flatten() {
            match step.kind {
                StepKind::Page => links.extend(address::parse(&step.target)),
                StepKind::Search if cfg.search => {
                    links.extend(step.results.iter().flatten().filter_map(|f| address::parse(&f.url)))
                }
                StepKind::Search => {}
            }
        }
        let last = parts.history.last().filter(|t| t.role != Role::User);
        Self {
            cfg: cfg.clone(),
            input: input.into(),
            question: last.and_then(|t| closing_question(&t.content)),
            before: parts.history.iter().rev().find(|t| t.role == Role::User).map(|t| t.content.clone()),
            links,
            opened: Vec::new(),
            pages: 0,
            searches: 0,
            asked_about_year: false,
            exposed,
            wishes: None,
        }
    }

    /// The user's message that is being answered.
    pub fn input(&self) -> &str {
        &self.input
    }

    pub fn exposed(&self) -> bool {
        self.exposed
    }

    /// Whether this reply looked something up.
    pub fn used(&self) -> bool {
        self.pages + self.searches > 0
    }

    /// The link the model means. Long addresses do not always survive being copied by a small
    /// model, so one that is nearly right counts, as long as only one link is.
    fn find(&self, wanted: &str) -> Option<&Url> {
        let wanted = address::parse(wanted)?;
        if let Some(link) = self.links.iter().find(|l| address::same(l, &wanted)) {
            return Some(link);
        }
        let key = address::key(&wanted);
        let close = |link: &&Url| {
            let mut link_key = address::key(link);
            if wanted.query().is_none() {
                link_key.truncate(link_key.find('?').unwrap_or(link_key.len()));
            }
            let shared = link_key.chars().zip(key.chars()).take_while(|(a, b)| a == b).count();
            link.host() == wanted.host() && shared * 10 >= link_key.chars().count().max(key.chars().count()) * 7
        };
        let mut found = self.links.iter().filter(close);
        found.next().filter(|first| found.all(|other| address::same(first, other)))
    }
}

/// Take what may repeat the internet out of the conversation once a look-up lies `SETTLED` turns
/// back. Returns whether one that is more recent remains.
///
/// The prompt can hold hundreds of turns. Without this, one page would keep the agent from saving
/// facts, and its answers out of the notes, for as long as weeks. The user's own messages stay,
/// and the page can be read again. All answers after a look-up go at the same time, because each
/// change makes the model read the prompt again from there.
///
/// `marked` tells whether an answer was written while text from the internet was in view.
pub fn settle(turns: &mut [StoredTurn], steps: &HashMap<String, Vec<WebStep>>, marked: impl Fn(&str) -> bool) -> bool {
    let count = turns.len();
    let looked: Vec<usize> = (0..count).filter(|i| steps.contains_key(&turns[*i].id)).collect();
    // Look-ups close to each other settle together, with the last of them.
    let last_of_group = |k: &usize| looked.get(k + 1).copied().unwrap_or(count) - looked[*k] > SETTLED;
    let settled: Vec<usize> = (0..looked.len()).filter(last_of_group).map(|k| looked[k]).collect();
    // The first look-up after the last settled one.
    let open = looked.iter().copied().find(|i| settled.last().is_none_or(|s| i > s));
    for (i, turn) in turns.iter_mut().enumerate().filter(|(_, t)| t.role != Role::User) {
        // The reply to the message that found the look-up still open comes two turns later.
        let over = match settled.iter().find(|s| i <= **s + SETTLED + 1) {
            Some(_) => open.is_none_or(|o| i < o),
            // Its look-up is not in the prompt. Only the latest answer stays, for "tell me more".
            None => open.is_none_or(|o| i < o) && i + 2 < count,
        };
        if over && (steps.contains_key(&turn.id) || marked(&turn.id)) {
            turn.content = prompt::ANSWERED.into();
        }
    }
    open.is_some()
}

/// Whether the latest reply read a page, so that this message may be about it.
pub fn just_read(turns: &[StoredTurn], steps: &HashMap<String, Vec<WebStep>>) -> Option<String> {
    let steps = steps.get(&turns.iter().rfind(|t| t.role != Role::User)?.id)?;
    let page = steps.iter().rfind(|s| s.kind == StepKind::Page && s.status != StepStatus::Failed)?;
    Some(prompt::from_web(&page.target))
}

/// The conversation without what came from the internet, for thinking about what the user has
/// planned. Later answers can repeat a page, so from the first look-up on every answer is left
/// out, except for a question at its end, which the user's next message may answer.
pub fn without_web(mut parts: Parts, steps: &HashMap<String, Vec<WebStep>>) -> Parts {
    if let Some(first) = parts.history.iter().position(|t| steps.contains_key(&t.id)) {
        for turn in parts.history[first..].iter_mut().filter(|t| t.role != Role::User) {
            let question = closing_question(&turn.content).map(|q| format!(" {q}")).unwrap_or_default();
            turn.content = format!("{}{question}", prompt::ANSWERED);
        }
    }
    parts.recall.turns.retain(|t| t.role == Role::User);
    parts.pages.clear();
    parts
}

/// Addresses read for these turns, latest last.
pub fn pages_read(turns: &[StoredTurn], steps: &HashMap<String, Vec<WebStep>>) -> Vec<String> {
    let mut pages: Vec<String> = Vec::new();
    for step in turns.iter().filter_map(|t| steps.get(&t.id)).flatten() {
        if step.kind == StepKind::Page && step.status != StepStatus::Failed {
            pages.retain(|p| *p != step.target);
            pages.push(step.target.clone());
        }
    }
    pages.drain(..pages.len().saturating_sub(MAX_REMINDED));
    pages.iter().map(|p| format!("- {}", prompt::from_web(p))).collect()
}

#[derive(Default)]
pub struct RecentPages(Mutex<Vec<(String, Instant, Page)>>);

impl RecentPages {
    const KEEP: usize = 10;
    const FOR: Duration = Duration::from_secs(30 * 60);

    fn get(&self, url: &Url) -> Option<Page> {
        let key = address::key(url);
        let mut pages = lock(&self.0);
        pages.retain(|(_, at, _)| at.elapsed() < Self::FOR);
        pages.iter().find(|(k, _, p)| *k == key || address::key(&p.url) == key).map(|(_, _, p)| p.clone())
    }

    fn put(&self, url: &Url, page: Page) {
        let mut pages = lock(&self.0);
        pages.retain(|(key, ..)| *key != address::key(url));
        if pages.len() == Self::KEEP {
            pages.remove(0);
        }
        pages.push((address::key(url), Instant::now(), page));
    }

    pub fn clear(&self) {
        lock(&self.0).clear();
    }
}

impl Agent {
    /// Carry out `call` if it is one of the internet tools and that is turned on. Returns what
    /// the model reads.
    pub(super) async fn look_up(
        &self,
        call: &FunctionCall,
        lookup: &mut Lookup,
        exchange: &mut Exchange,
        reply: &Reply,
    ) -> Option<String> {
        let args = tools::parse_args(&call.arguments);
        let result = match call.name.trim() {
            tools::READ_PAGE if lookup.cfg.read_links || lookup.cfg.search => match args {
                Ok(args) => self.read_page(&args, lookup, exchange, reply).await,
                Err(e) => Err(e),
            },
            tools::WEB_SEARCH if lookup.cfg.search => match args {
                Ok(args) => self.web_search(&args, lookup, exchange, reply).await,
                Err(e) => Err(e),
            },
            _ => return None,
        };
        let mut text = result.unwrap_or_else(|e| tools::ToolResult::error(e).text);
        // With a page to talk about, the model forgets the other half of "read this and remind
        // me", and says that it did it.
        if lookup.used() && self.wishes(lookup).await.remind {
            text = format!("{text}\n{}", prompt::ALSO_ASKED);
        }
        Some(text)
    }

    async fn read_page(
        &self,
        args: &serde_json::Map<String, serde_json::Value>,
        lookup: &mut Lookup,
        exchange: &mut Exchange,
        reply: &Reply,
    ) -> Result<String, String> {
        let wanted = tools::text(args, &["url", "link", "address", "page"]).ok_or("url is missing.")?;
        let part = tools::field(args, &["part"])
            .and_then(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()))
            .map(|n| n.max(1.0) as usize);
        let about = tools::text(args, &["about", "query"]).unwrap_or_default();
        let Some(url) = lookup.find(&wanted).cloned() else {
            let source = match (lookup.cfg.read_links, lookup.cfg.search) {
                (true, true) => "links the user sent and results of web_search",
                (true, false) => "links the user sent",
                (false, _) => "results of web_search",
            };
            let mut known: Vec<String> = lookup.links.iter().rev().take(8).map(|l| prompt::from_web(l.as_str())).collect();
            known.dedup();
            let known = if known.is_empty() { String::new() } else { format!(" You can open: {}.", known.join(" , ")) };
            return Err(format!(
                "this address was not opened. Only {source} can be.{known} If another page is needed, ask the user to send its link."
            ));
        };
        let seen = (address::key(&url), part, about.to_lowercase());
        if lookup.opened.contains(&seen) {
            return Err("you already have this text above. Answer the user now.".into());
        }
        if lookup.pages == MAX_PAGES {
            return Err("that is enough reading for one message. Answer with what you have.".into());
        }
        lookup.pages += 1;
        lookup.exposed = true;
        lookup.opened.push(seen);

        let step = WebStep::new(StepKind::Page, url.as_str());
        let n = reply.web_begins(step.clone());
        let page = match self.pages.get(&url) {
            Some(page) => Ok(page),
            None => self.web.read(&url).await,
        };
        let fail = |reason: &str| {
            reply.web_ends(n, step.clone().failed(reason));
            Ok(prompt::page_failed(url.as_str(), reason))
        };
        let page = match page {
            Ok(page) => page,
            Err(reason) => return fail(&reason),
        };
        self.pages.put(&url, page.clone());

        let text: String = page.text.chars().take(MAX_PAGE_CHARS).collect();
        let size = context::tokens(&*self.server, &text).await;
        let most = (exchange.window() * 7 / 20).min(MAX_PART);
        // Always the same cuts, however full the conversation is, so that part 2 follows part 1.
        let parts = split(&text, size, most);
        let pick = |n: usize, missing| parts.get(n - 1).map(|p| (p.to_string(), View::Part { n, of: parts.len(), missing }));
        let view = match part {
            Some(n) if about.is_empty() => pick(n, vec![]),
            _ if parts.len() == 1 => pick(part.unwrap_or(1), vec![]),
            _ => {
                let room = text.len() * most / size;
                let mut found = excerpt(&text, &about, room);
                if found.text.is_empty() {
                    let words = self.words_for(&lookup.input, &page.title, &text).await;
                    found = excerpt(&text, &format!("{about} {words}"), room);
                }
                let missing = std::mem::take(&mut found.missing);
                match found.text.is_empty() {
                    true => pick(1, missing),
                    false => Some((found.text, View::Passages { found: found.found, missing })),
                }
            }
        };
        let Some((shown, view)) = view else {
            let count = if parts.len() == 1 { "1 part".into() } else { format!("{} parts", parts.len()) };
            reply.web_ends(n, step.clone().failed(format!("The page has only {count}.")));
            return Err(format!("the page has only {count}."));
        };
        let size = context::tokens(&*self.server, &shown).await;
        // The words around the page take some room as well.
        let space = exchange.make_room(size + 250, &*self.server, &*self.tools.clock).await.saturating_sub(250);
        if space < size.min(MIN_PART) {
            return fail(NO_ROOM);
        }
        let whole = shown.len();
        let shown = self.at_most(&shown, space).await;
        let cut = shown.len() < whole;

        let status = if page.partial { StepStatus::Partial } else { StepStatus::Done };
        let title = Some(page.title.clone()).filter(|t| !t.is_empty());
        reply.web_ends(n, WebStep { status, title, target: page.url.to_string(), ..step });
        lookup.links.push(page.url.clone());
        Ok(prompt::page_result(&page, &shown, &view, cut))
    }

    /// What to look for in a long page, in its own language: before opening the page the model
    /// cannot know which that is. Empty if the user wants the page as a whole. Whatever a page
    /// makes of this only decides which of its own passages are shown.
    async fn words_for(&self, message: &str, title: &str, text: &str) -> String {
        let start = &text[..cut_point(text, 600)];
        let request = Message::new("user", prompt::words_request(message, title, start, prompt::language_of(start)));
        match self.fill_in_with::<Wanted>(vec![request], vec![], prompt::words_schema()).await {
            Ok(form) if form.whole => String::new(),
            Ok(form) => form.words.join(" "),
            Err(e) => {
                eprintln!("[ORCHESTRATOR] could not tell what to look for on the page: {e:#}");
                String::new()
            }
        }
    }

    /// `split` works with the average of the page. A table of numbers takes more.
    async fn at_most(&self, text: &str, space: usize) -> String {
        let mut text = text.to_string();
        for _ in 0..4 {
            let size = context::tokens(&*self.server, &text).await;
            if size <= space {
                break;
            }
            let keep = text.chars().count() * space / size * 9 / 10;
            text = text.chars().take(keep).collect();
        }
        text
    }

    async fn web_search(
        &self,
        args: &serde_json::Map<String, serde_json::Value>,
        lookup: &mut Lookup,
        exchange: &mut Exchange,
        reply: &Reply,
    ) -> Result<String, String> {
        let words = tools::text(args, &["query", "q", "words", "search"]).ok_or("query is missing.")?;
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        let words: String = words.chars().take(MAX_QUERY_CHARS).collect();
        if lookup.searches == MAX_SEARCHES {
            return Err("that is enough searching for one message. Answer with what you have.".into());
        }
        let now = self.tools.clock.now_local();
        let said = format!("{} {}", lookup.input, lookup.question.as_deref().unwrap_or_default());
        if let Some(year) = old_year(&words, &said, now.year()).filter(|_| !lookup.asked_about_year) {
            lookup.asked_about_year = true;
            return Err(prompt::old_year(&words, year, now));
        }
        lookup.searches += 1;
        lookup.exposed = true;

        let step = WebStep::new(StepKind::Search, &words);
        let n = reply.web_begins(step.clone());
        let mut hits = match self.web.search(&words, prompt::language_of(&lookup.input), &lookup.cfg).await {
            Ok(hits) => hits,
            Err(reason) => {
                reply.web_ends(n, step.failed(&reason));
                return Ok(prompt::search_failed(&words, &reason));
            }
        };
        let results = hits.iter().map(|h| Found { title: h.title.clone(), url: h.url.to_string() }).collect();
        reply.web_ends(n, WebStep { status: StepStatus::Done, results: Some(results), ..step.clone() });
        lookup.links.extend(hits.iter().map(|h| h.url.clone()));

        let mut read = self.open_first(&hits, &format!("{words} {}", lookup.input), exchange.window(), reply).await;
        let mut text = prompt::search_result(&words, &hits, &read, now);
        let mut size = context::tokens(&*self.server, &text).await;
        let space = exchange.make_room(size, &*self.server, &*self.tools.clock).await;
        while size > space && !hits.is_empty() {
            if read.pop().is_none() {
                hits.pop();
            }
            if hits.is_empty() {
                reply.web_ends(n, step.failed(NO_ROOM));
                return Ok(prompt::search_failed(&words, NO_ROOM));
            }
            text = prompt::search_result(&words, &hits, &read, now);
            size = context::tokens(&*self.server, &text).await;
        }
        Ok(text)
    }

    /// What the first results say about `about`: number of the result and text. The few words
    /// that come with a result often lack the answer, and the model then answers from memory
    /// more often than it opens one.
    async fn open_first(&self, hits: &[Hit], about: &str, window: usize, reply: &Reply) -> Vec<(usize, String)> {
        let first = hits.iter().enumerate().filter(|(_, h)| !h.url.path().to_lowercase().ends_with(".pdf")).take(OPENED);
        let open = first.map(|(i, hit)| {
            let step = WebStep::new(StepKind::Page, hit.url.as_str());
            let n = reply.web_begins(step.clone());
            async move {
                let page = match self.pages.get(&hit.url) {
                    Some(page) => Ok(page),
                    None => match tokio::time::timeout(OPEN_LIMIT, self.web.read(&hit.url)).await {
                        Ok(page) => page,
                        Err(_) => Err("The site took too long.".into()),
                    },
                };
                let page = match page {
                    Ok(page) => page,
                    Err(reason) => {
                        reply.web_ends(n, step.failed(reason));
                        return None;
                    }
                };
                self.pages.put(&hit.url, page.clone());
                let status = if page.partial { StepStatus::Partial } else { StepStatus::Done };
                let title = Some(page.title.clone()).filter(|t| !t.is_empty());
                reply.web_ends(n, WebStep { status, title, target: page.url.to_string(), ..step });

                let text: String = page.text.chars().take(MAX_PAGE_CHARS).collect();
                let size = context::tokens(&*self.server, &text).await;
                let most = (window / 12).min(MAX_OPENED);
                if size <= most {
                    return Some((i + 1, text));
                }
                let found = excerpt(&text, about, text.len() * most / size).text;
                let shown = if found.is_empty() { split(&text, size, most)[0].to_string() } else { found };
                Some((i + 1, self.at_most(&shown, most).await))
            }
        });
        let open: Vec<_> = open.collect();
        futures::future::join_all(open).await.into_iter().flatten().filter(|(_, text)| !text.is_empty()).collect()
    }

    /// Why `call` is not carried out, if it may not be the user's wish but that of a page.
    pub(super) async fn refusal(&self, call: &FunctionCall, lookup: &mut Lookup) -> Option<&'static str> {
        if !lookup.exposed {
            return None;
        }
        match call.name.trim() {
            // The user's own words are gone through later anyway, see `memory::distill`.
            "remember_fact" => Some(prompt::FACTS_LATER),
            "schedule_followup" => (!self.wishes(lookup).await.remind).then_some(prompt::NOT_ASKED),
            "cancel_followup" | "change_followup" => (!self.wishes(lookup).await.cancel).then_some(prompt::NOT_ASKED),
            _ => None,
        }
    }

    /// What the user's message asks for, read without the conversation. Nothing if that fails.
    pub(super) async fn wishes(&self, lookup: &mut Lookup) -> Wishes {
        if let Some(wishes) = lookup.wishes {
            return wishes;
        }
        let pending = self.tools.followups.pending().await;
        let request = prompt::wishes_request(
            &lookup.input,
            lookup.before.as_deref(),
            lookup.question.as_deref(),
            &pending,
            &*self.tools.clock,
        );
        self.displaced.store(true, Ordering::SeqCst);
        let form = self.fill_in_with(vec![Message::new("user", request)], vec![], prompt::wishes_schema());
        let wishes = form.await.unwrap_or_else(|e| {
            eprintln!("[ORCHESTRATOR] could not tell what the user asked for, so nothing is done: {e:#}");
            Wishes::default()
        });
        *lookup.wishes.insert(wishes)
    }
}

/// A year before `this_year` in the search words that the user did not name. Models look for the
/// latest news of the year their training ended in, and then report it as the latest.
fn old_year(words: &str, said: &str, this_year: i32) -> Option<i32> {
    let years = words.split(|c: char| !c.is_ascii_digit()).filter(|w| w.len() == 4 && !said.contains(w));
    let years: Vec<i32> = years.filter_map(|w| w.parse().ok()).filter(|y| (2015..=this_year).contains(y)).collect();
    years.iter().max().copied().filter(|y| *y < this_year)
}

/// Cut a page of `size` tokens into parts of about `space` tokens, between paragraphs or
/// sentences where possible.
fn split(text: &str, size: usize, space: usize) -> Vec<&str> {
    if size <= space {
        return vec![text];
    }
    let bytes = (text.len() as u128 * space as u128 * 19 / 20 / size as u128) as usize;
    let (mut parts, mut rest) = (Vec::new(), text);
    while rest.len() > bytes.max(200) {
        let cut = cut_point(rest, bytes.max(200));
        parts.push(rest[..cut].trim());
        rest = &rest[cut..];
    }
    if !rest.trim().is_empty() {
        parts.push(rest.trim());
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(links: &[&str]) -> Lookup {
        Lookup {
            cfg: InternetConfig { read_links: true, ..Default::default() },
            input: String::new(),
            question: None,
            before: None,
            links: links.iter().map(|l| l.parse().unwrap()).collect(),
            opened: vec![],
            pages: 0,
            searches: 0,
            asked_about_year: false,
            exposed: false,
            wishes: None,
        }
    }

    #[test]
    fn an_old_year_is_noticed_unless_the_user_named_it() {
        assert_eq!(old_year("f1 champion 2025", "who is the latest f1 champion?", 2026), Some(2025));
        assert_eq!(old_year("f1 champion 2025", "who won in 2025?", 2026), None);
        for words in ["f1 champion", "f1 champion 2026", "f1 champions 2025 2026", "battle of 1812", "iso 9001 2027", "model 20255"] {
            assert_eq!(old_year(words, "", 2026), None, "{words}");
        }
    }

    #[test]
    fn a_link_is_recognised_when_copied_badly_but_never_replaced_by_another() {
        let long = "https://www.example.com/news/2026/12/bridge-closed-after-flood-48213?utm_source=x&utm_id=99";
        let l = lookup(&[long, "https://other.org/a"]);
        for wanted in [
            long,
            "example.com/news/2026/12/bridge-closed-after-flood-48213?utm_source=x&utm_id=99",
            "https://www.example.com/news/2026/12/bridge-closed-after-flood-48213",
            "https://www.example.com/news/2026/12/bridge-closed-after-flood-48231",
        ] {
            assert_eq!(l.find(wanted).map(Url::as_str), Some(long), "{wanted}");
        }
        for wanted in ["https://evil.org/a", "https://www.example.com/", "https://www.example.com/steal?data=1", "https://other.org.evil.com/a", "x"] {
            assert_eq!(l.find(wanted), None, "{wanted}");
        }
        let two = lookup(&["https://a.com/article/100001", "https://a.com/article/100002"]);
        assert_eq!(two.find("https://a.com/article/100003"), None, "it could be either");
    }

    #[test]
    fn a_long_page_is_split_without_losing_anything() {
        let text = "One sentence that says something about bridges.\n".repeat(500);
        let parts = split(&text, 5000, 1000);
        assert!((5..=7).contains(&parts.len()), "{}", parts.len());
        assert_eq!(parts.join("\n").trim(), text.trim());
        assert_eq!(split("short", 2, 1000), ["short"]);
        assert!(!split(&"ăîș".repeat(3000), 9000, 500).is_empty());
    }
}
