//! Searching, with the service the user chose.

use reqwest::{RequestBuilder, StatusCode};
use serde_json::{json, Value};
use url::Url;

use super::address;
use super::fetch::Http;
use super::Hit;
use crate::config::{InternetConfig, SearchService};

const MAX_HITS: usize = 6;

pub(super) async fn search(
    public: &Http,
    own: &Http,
    words: &str,
    language: Option<&str>,
    cfg: &InternetConfig,
) -> Result<Vec<Hit>, String> {
    cfg.validate()?;
    let answer = match cfg.search_service {
        SearchService::Wikipedia => ask(public, |c| c.get(wikipedia(words, language))).await,
        SearchService::Searxng => {
            let url = searxng(&cfg.searxng_url, words)?;
            ask(own, |c| c.get(url)).await
        }
        SearchService::Tavily => {
            ask(public, |c| {
                c.post("https://api.tavily.com/search")
                    .bearer_auth(cfg.tavily_key.trim())
                    .json(&json!({ "query": words, "max_results": MAX_HITS, "search_depth": "basic" }))
            })
            .await
        }
    };
    let answer = answer.map_err(|(status, reason)| match (cfg.search_service, status) {
        (SearchService::Searxng, Some(403)) => {
            "The SearXNG server refused. Add \"json\" to the formats under \"search\" in its settings.yml and restart it.".into()
        }
        (SearchService::Tavily, Some(401 | 403)) => "Tavily did not accept the key. Check it in Settings.".into(),
        (SearchService::Tavily, Some(429 | 432 | 433)) => "The limit of your Tavily account has been reached.".into(),
        _ => reason,
    })?;
    Ok(match cfg.search_service {
        SearchService::Wikipedia => wikipedia_hits(&answer),
        _ => hits(&answer["results"], "content"),
    })
}

/// The JSON a service answers with, or the HTTP status, if there was one, and the reason.
async fn ask(
    http: &Http,
    build: impl FnOnce(&reqwest::Client) -> RequestBuilder,
) -> Result<Value, (Option<u16>, String)> {
    let (status, body) = http.call(build).await.map_err(|e| (None, e.replace("The site", "The search service")))?;
    if status != StatusCode::OK {
        return Err((Some(status.as_u16()), format!("The search service answered with error {}.", status.as_u16())));
    }
    serde_json::from_slice(&body)
        .map_err(|_| (None, "The search service sent an answer that is not search results. Check its address in Settings.".into()))
}

fn wikipedia(words: &str, language: Option<&str>) -> Url {
    let edition = match language {
        Some("Romanian") => "ro",
        Some("Russian") => "ru",
        Some("Ukrainian") => "uk",
        Some("German") => "de",
        Some("French") => "fr",
        Some("Spanish") => "es",
        Some("Italian") => "it",
        Some("Portuguese") => "pt",
        Some("Dutch") => "nl",
        Some("Polish") => "pl",
        _ => "en",
    };
    let limit = MAX_HITS.to_string();
    Url::parse_with_params(
        &format!("https://{edition}.wikipedia.org/w/api.php"),
        [
            ("action", "query"), ("format", "json"), ("formatversion", "2"),
            ("generator", "search"), ("gsrsearch", words), ("gsrlimit", &limit),
            ("prop", "extracts|info"), ("inprop", "url"),
            ("exintro", "1"), ("explaintext", "1"), ("exlimit", "max"), ("exchars", "500"),
        ],
    )
    .expect("static address is valid")
}

fn wikipedia_hits(answer: &Value) -> Vec<Hit> {
    let mut pages = answer["query"]["pages"].as_array().cloned().unwrap_or_default();
    pages.sort_by_key(|p| p["index"].as_i64());
    for page in &mut pages {
        page["url"] = page["fullurl"].take();
    }
    hits(&Value::Array(pages), "extract")
}

fn searxng(base: &str, words: &str) -> Result<Url, String> {
    let mut url = Url::parse(base.trim()).map_err(|_| "The address of the SearXNG server is not valid.")?;
    let path = url.path().trim_end_matches('/').trim_end_matches("/search").to_string();
    url.set_path(&format!("{path}/search"));
    url.set_query(None);
    url.query_pairs_mut().append_pair("q", words).append_pair("format", "json");
    Ok(url)
}

fn hits(results: &Value, snippet: &str) -> Vec<Hit> {
    let results = results.as_array().into_iter().flatten();
    let text = |v: &Value| v.as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
    results
        .filter_map(|r| {
            let url = Url::parse(r["url"].as_str()?).ok()?;
            // Only what could be opened, so that a result cannot point into the local network.
            address::check(&url, address::Reach::Public).ok()?;
            let title = Some(text(&r["title"])).filter(|t| !t.is_empty()).unwrap_or_else(|| url.to_string());
            Some(Hit { title, snippet: text(&r[snippet]), url })
        })
        .take(MAX_HITS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_are_read_and_those_that_cannot_be_opened_left_out() {
        let answer = json!({"results": [
            {"title": "Rust\n 1.95", "url": "https://blog.rust-lang.org/", "content": "Released  today", "score": 1.0},
            {"title": "Router", "url": "http://192.168.1.1/", "content": "x"},
            {"title": "", "url": "https://example.com/a", "content": null},
            {"title": "broken", "url": "nonsense"},
        ]});
        let found = hits(&answer["results"], "content");
        let brief: Vec<_> = found.iter().map(|h| (h.title.as_str(), h.snippet.as_str())).collect();
        assert_eq!(brief, [("Rust 1.95", "Released today"), ("https://example.com/a", "")]);
        assert!(hits(&json!(null), "content").is_empty());
    }

    #[test]
    fn wikipedia_results_are_in_order_of_relevance_and_in_the_right_language() {
        let answer = json!({"query": {"pages": [
            {"title": "B", "index": 2, "extract": "b", "fullurl": "https://en.wikipedia.org/wiki/B"},
            {"title": "A", "index": 1, "extract": "a", "fullurl": "https://en.wikipedia.org/wiki/A"},
        ]}});
        assert_eq!(wikipedia_hits(&answer).iter().map(|h| h.title.as_str()).collect::<Vec<_>>(), ["A", "B"]);
        assert!(wikipedia_hits(&json!({"batchcomplete": true})).is_empty());
        assert!(wikipedia("pod București", Some("Romanian")).as_str().starts_with("https://ro.wikipedia.org/w/api.php?"));
    }

    #[test]
    fn the_searxng_address_may_be_given_in_several_ways() {
        for base in ["http://localhost:8888", "http://localhost:8888/", " http://localhost:8888/search?q=x "] {
            assert_eq!(searxng(base, "a & b").unwrap().as_str(), "http://localhost:8888/search?q=a+%26+b&format=json");
        }
        assert_eq!(searxng("https://a.org/searx/", "x").unwrap().as_str(), "https://a.org/searx/search?q=x&format=json");
    }
}
