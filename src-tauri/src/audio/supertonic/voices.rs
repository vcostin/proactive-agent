//! The voices of Supertonic 3 that the app offers.

use std::path::Path;

use super::files;
use crate::audio::language::Language;
use crate::audio::piper_catalog::{CuratedPiperVoice, VoiceKind};
use crate::platform::pins::{self, Pin};

pub struct Voice {
    /// Kept in the settings.
    pub id: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    pub pin: Pin,
}

/// In the order of the picker. Two of the ten are left out because they misread test
/// sentences: F4 repeated a word in Romanian, M3 swallowed part of a date in English.
pub const VOICES: [Voice; 8] = [
    Voice { id: "supertonic-3-F1", label: "Anna", about: "Woman", pin: pins::SUPERTONIC_F1 },
    Voice { id: "supertonic-3-F2", label: "Maria", about: "Woman", pin: pins::SUPERTONIC_F2 },
    Voice { id: "supertonic-3-F3", label: "Elena", about: "Woman", pin: pins::SUPERTONIC_F3 },
    Voice { id: "supertonic-3-F5", label: "Sofia", about: "Woman", pin: pins::SUPERTONIC_F5 },
    Voice { id: "supertonic-3-M1", label: "Victor", about: "Man", pin: pins::SUPERTONIC_M1 },
    Voice { id: "supertonic-3-M2", label: "Daniel", about: "Man", pin: pins::SUPERTONIC_M2 },
    Voice { id: "supertonic-3-M4", label: "Adrian", about: "Man", pin: pins::SUPERTONIC_M4 },
    Voice { id: "supertonic-3-M5", label: "Martin", about: "Man", pin: pins::SUPERTONIC_M5 },
];

pub fn find(id: &str) -> Option<&'static Voice> {
    VOICES.iter().find(|v| v.id == id)
}

/// The voices for the picker, with what is still to be downloaded for each.
pub fn list(tts_dir: &Path) -> Vec<CuratedPiperVoice> {
    let dir = files::dir(tts_dir);
    VOICES
        .iter()
        .map(|voice| {
            let missing = files::missing_bytes(&dir, voice);
            CuratedPiperVoice {
                id: voice.id.into(),
                label: voice.label.into(),
                about: voice.about.into(),
                installed: missing == 0,
                kind: VoiceKind::Natural,
                languages: vec!["English", "Romanian", "Russian"],
                download_bytes: missing,
                needs_consent: !files::license_accepted(&dir),
            }
        })
        .collect()
}

pub const SAMPLE_ENGLISH: &str = "Hey, good to hear from you. So tell me, how was your day?";

/// What a voice says when the user tries it out.
pub fn sample(language: Language) -> &'static str {
    match language {
        Language::Romanian => "Hei, mă bucur că ai venit. Povestește-mi, cum a fost ziua ta?",
        Language::Russian => "Привет, рад тебя слышать. Расскажи, как прошёл твой день?",
        _ => SAMPLE_ENGLISH,
    }
}

/// The language to try a voice in: that of the conversation if the user is having one, else
/// that of the computer. `messages` are the user's, newest first.
pub fn sample_language<'a>(messages: impl IntoIterator<Item = &'a str>, locale: Option<&str>) -> Language {
    let spoken = |l: &Language| !matches!(l, Language::Other(_));
    let of_conversation = messages.into_iter().find_map(|m| {
        // "ok" and "12" say nothing about the language.
        (m.split_whitespace().count() >= 3).then(|| Language::of(m, None))
    });
    of_conversation.filter(spoken).or(locale.and_then(Language::from_code).filter(spoken)).unwrap_or(Language::English)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faulty_voices_are_not_offered() {
        assert!(find("supertonic-3-F4").is_none() && find("supertonic-3-M3").is_none());
        for voice in &VOICES {
            let name = voice.id.strip_prefix("supertonic-3-").unwrap();
            assert!(voice.pin.url.ends_with(&format!("/{name}.json")), "{}", voice.id);
        }
    }

    #[test]
    fn the_sample_is_in_the_language_of_the_conversation() {
        let messages = ["ok", "Ce mai faci astăzi, prietene?", "How are you today?"];
        assert_eq!(sample_language(messages, Some("ru-RU")), Language::Romanian);
        assert_eq!(sample_language(["ok"], Some("ru-RU")), Language::Russian);
        assert_eq!(sample_language([], Some("de-DE")), Language::English);
        assert_eq!(sample_language([], None), Language::English);
    }
}
