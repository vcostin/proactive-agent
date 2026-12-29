//! The text of a reply while it is being written.

use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard};

use super::adapter::Delta;
use super::{lock, ChatEvent, ChatState, EventSink};
use crate::web::{StepStatus, WebStep};

/// Passes a reply on to the UI and keeps what was shown, so that a stopped reply is not lost.
///
/// A reply can take several model calls ("rounds") when tools are used. Some models write
/// their answer, call a tool, and then write the same answer again. So once there is text,
/// that of a later round is held back until it is complete, and only what is new is shown.
pub struct Reply {
    on_event: EventSink,
    text: Mutex<Text>,
    /// What was looked up on the internet.
    web: Mutex<Vec<WebStep>>,
}

#[derive(Default)]
struct Text {
    shown: String,
    /// The current round goes straight to the UI.
    live: bool,
    /// Text of the current round that is not shown yet.
    held: String,
}

impl Reply {
    pub fn new(on_event: EventSink) -> Self {
        Self { on_event, text: Mutex::default(), web: Mutex::default() }
    }

    /// Reports `Idle` when dropped, however the reply ends.
    pub fn idle_when_done(&self) -> impl Drop + '_ {
        struct Idle<'a>(&'a Reply);
        impl Drop for Idle<'_> {
            fn drop(&mut self) {
                self.0.state(ChatState::Idle);
            }
        }
        Idle(self)
    }

    pub fn state(&self, state: ChatState) {
        (self.on_event)(ChatEvent::State(state));
    }

    /// Everything shown so far.
    pub fn text(&self) -> String {
        lock(&self.text).shown.trim().to_string()
    }

    pub fn is_blank(&self) -> bool {
        self.text().is_empty()
    }

    /// Show that something is being looked up. Report the outcome with the returned number.
    pub fn web_begins(&self, step: WebStep) -> usize {
        let mut web = lock(&self.web);
        web.push(step);
        (self.on_event)(ChatEvent::Web(web.clone()));
        web.len() - 1
    }

    pub fn web_ends(&self, n: usize, step: WebStep) {
        let mut web = lock(&self.web);
        web[n] = step;
        (self.on_event)(ChatEvent::Web(web.clone()));
    }

    /// Everything looked up so far. What was still under way has been stopped.
    pub fn web(&self) -> Vec<WebStep> {
        let steps = lock(&self.web).clone();
        steps.into_iter().map(|s| if s.status == StepStatus::Running { s.failed("Stopped.") } else { s }).collect()
    }

    pub fn begin_round(&self) {
        let mut text = lock(&self.text);
        text.live = false;
        text.held.clear();
    }

    pub fn delta(&self, delta: Delta) {
        let piece = match delta {
            Delta::Reasoning(_) => return (self.on_event)(ChatEvent::Delta(delta)),
            Delta::Content(piece) => piece,
        };
        let mut text = lock(&self.text);
        if text.live {
            text.shown.push_str(&piece);
            drop(text);
            return (self.on_event)(ChatEvent::Delta(Delta::Content(piece)));
        }
        text.held.push_str(&piece);
        // Models often open with blank lines.
        if text.shown.is_empty() && !text.held.trim_start().is_empty() {
            let start = std::mem::take(&mut text.held).trim_start().to_string();
            self.show(text, start);
        }
    }

    pub fn end_round(&self) {
        let mut text = lock(&self.text);
        let held = std::mem::take(&mut text.held);
        let new = without_repeats(&text.shown, &held);
        if !new.is_empty() {
            let gap = if text.shown.is_empty() { "" } else { "\n\n" };
            self.show(text, format!("{gap}{new}"));
        }
    }

    fn show(&self, mut text: MutexGuard<'_, Text>, piece: String) {
        text.live = true;
        text.shown.push_str(&piece);
        drop(text);
        self.state(ChatState::Writing);
        (self.on_event)(ChatEvent::Delta(Delta::Content(piece)));
    }
}

/// `new` without the sentences that say again, more or less, what `shown` already says.
/// A sentence with a number that was not mentioned is kept: it may correct a time.
fn without_repeats(shown: &str, new: &str) -> String {
    let words = |s: &str| -> HashSet<String> {
        s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
    };
    let known: Vec<HashSet<String>> = sentences(shown).into_iter().map(words).collect();
    let repeats = |sentence: &str| {
        let said = words(sentence);
        known.iter().any(|k| {
            let new_number = said.iter().any(|w| w.contains(|c: char| c.is_numeric()) && !k.contains(w));
            !new_number && said.intersection(k).count() * 10 >= said.len() * 7
        })
    };
    let kept: String = sentences(new).into_iter().filter(|s| !repeats(s)).collect();
    kept.trim().to_string()
}

/// Split after sentence ends and line breaks. Joining the parts gives the text again.
fn sentences(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut start, mut prev) = (0, ' ');
    for (i, c) in text.char_indices() {
        if prev == '\n' && c != '\n' || matches!(prev, '.' | '!' | '?' | '…') && c.is_whitespace() {
            parts.push(&text[start..i]);
            start = i;
        }
        prev = c;
    }
    parts.push(&text[start..]);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_sentences_are_dropped_and_new_ones_kept() {
        let shown = "You've got this! I've scheduled a check-in for tomorrow afternoon to see how it went.";
        for (new, want) in [
            (shown, ""),
            ("\n\nYou've got this!", ""),
            ("I scheduled a check-in for tomorrow afternoon to see how it went.", ""),
            ("You've got this! Shall we practise?", "Shall we practise?"),
            ("I've scheduled a check-in for tomorrow at 13:00.", "I've scheduled a check-in for tomorrow at 13:00."),
            ("- 14:25 pizza\n- 17:30 mum", "- 14:25 pizza\n- 17:30 mum"),
        ] {
            assert_eq!(without_repeats(shown, new), want, "{new}");
        }
        assert_eq!(without_repeats("", "Bună! Ce faci?"), "Bună! Ce faci?");
    }
}
