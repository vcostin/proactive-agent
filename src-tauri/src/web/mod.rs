//! Reading web pages and searching the web. Off until the user turns it on.
//!
//! Everything that comes back is written by strangers. This module makes sure that a page
//! cannot reach into the user's own network and cannot take up unlimited time or memory. That
//! its text cannot give orders is up to the orchestrator.
//!
//! Errors are sentences for the user.

pub mod address;
mod fetch;
mod page;
mod search;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::config::InternetConfig;
use address::Reach;
use fetch::Http;

/// The readable part of a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// Where it was found in the end, after redirects.
    pub url: Url,
    pub title: String,
    pub text: String,
    /// The page has no readable text; `text` is only its description of itself.
    pub partial: bool,
}

/// One result of a search.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub title: String,
    pub url: Url,
    pub snippet: String,
}

/// Something that was looked up for a reply, as the user sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WebStep {
    pub kind: StepKind,
    /// The address of the page, or the search words.
    pub target: String,
    pub status: StepStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub results: Option<Vec<Found>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Page,
    Search,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Running,
    Done,
    /// Only the description of the page could be read.
    Partial,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub title: String,
    pub url: String,
}

impl WebStep {
    pub fn new(kind: StepKind, target: impl Into<String>) -> Self {
        Self { kind, target: target.into(), status: StepStatus::Running, title: None, results: None, error: None }
    }

    pub fn failed(self, error: impl Into<String>) -> Self {
        Self { status: StepStatus::Failed, error: Some(error.into()), ..self }
    }
}

#[async_trait]
pub trait Web: Send + Sync {
    async fn read(&self, url: &Url) -> Result<Page, String>;
    /// `language` is the English name of the language of the search words, if known.
    async fn search(&self, words: &str, language: Option<&str>, cfg: &InternetConfig) -> Result<Vec<Hit>, String>;
}

/// The real internet.
pub struct Internet {
    public: Http,
    /// For the search server the user entered, which may well run on this computer.
    own: Http,
}

impl Internet {
    pub fn new() -> Self {
        Self { public: Http::new(Reach::Public), own: Http::new(Reach::Anywhere) }
    }

    /// Also opens pages on this computer. Only for tests and `chat_eval`.
    #[doc(hidden)]
    pub fn with_local_pages() -> Self {
        Self { public: Http::new(Reach::Anywhere), own: Http::new(Reach::Anywhere) }
    }
}

impl Default for Internet {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Web for Internet {
    async fn read(&self, url: &Url) -> Result<Page, String> {
        page::extract(self.public.get(url).await?).await
    }

    async fn search(&self, words: &str, language: Option<&str>, cfg: &InternetConfig) -> Result<Vec<Hit>, String> {
        search::search(&self.public, &self.own, words, language, cfg).await
    }
}
