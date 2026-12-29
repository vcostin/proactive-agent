//! From words to the numbers the model reads. It takes characters, not sounds: each one has a
//! place in a table that comes with the model.

use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Context, Result};
use icu_normalizer::DecomposingNormalizerBorrowed;
use regex::{Captures, Regex};

use crate::audio::language::Language;

/// Longer pieces are cut, in characters. The model was made for up to this length.
const MAX_PIECE: usize = 300;

const AFTER_SENTENCE: Duration = Duration::from_millis(300);
const AFTER_CLAUSE: Duration = Duration::from_millis(120);

pub struct Piece {
    pub text: String,
    /// Silence between the piece before and this one.
    pub pause_before: Duration,
}

/// Put the number of a short list item on a line of its own, as in "3. Milk." Said together the
/// model swallows one or the other; apart, both are clear.
pub fn items_apart(text: &str) -> String {
    // In the middle of a text only before a capital letter, as "on the 3. of May" is no item.
    static ITEM: LazyLock<Regex> = LazyLock::new(|| {
        let item = r"\d{1,3}[.)]";
        Regex::new(&format!(r"(?:^({item})\s+(\p{{L}})|\s({item})\s+(\p{{Lu}}))([^.!?\n]{{0,23}}(?:[.!?]|$))"))
            .expect("the pattern is valid")
    });
    let apart = |found: &Captures| {
        let part = |a: usize, b: usize| found.get(a).or(found.get(b)).map_or("", |m| m.as_str()).to_string();
        format!("\n{}\n{}{}", part(1, 3), part(2, 4), &found[5])
    };
    ITEM.replace_all(text, apart).trim_start().to_string()
}

/// Cut `text` into pieces of whole sentences, or of clauses or words where a sentence is too
/// long.
pub fn pieces(text: &str) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    for sentence in split_after(text, &['.', '!', '?', '…', '\n'], MAX_PIECE) {
        let mut pause = AFTER_SENTENCE;
        for clause in split_after(&sentence, &[',', ';', ':'], MAX_PIECE) {
            for words in split_after(&clause, &[' '], MAX_PIECE) {
                // One endless word: nobody can say it, but nothing may break either.
                for part in words.chars().collect::<Vec<_>>().chunks(MAX_PIECE) {
                    let text = part.iter().collect::<String>().trim().to_string();
                    if !text.is_empty() {
                        out.push(Piece { text, pause_before: pause });
                        pause = AFTER_CLAUSE;
                    }
                }
            }
        }
    }
    out
}

/// Cut after any of `marks` that a space follows, and join the parts again up to `max`
/// characters. A line break always cuts.
fn split_after(text: &str, marks: &[char], max: usize) -> Vec<String> {
    let mut parts: Vec<(String, usize)> = Vec::new();
    let mut add = |part: &str, hard: bool| {
        let length = part.chars().count();
        match parts.last_mut() {
            Some((last, n)) if !hard && *n + length <= max => {
                last.push_str(part);
                *n += length;
            }
            _ => parts.push((part.to_string(), length)),
        }
    };
    let mut start = 0;
    let mut after_break = true;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let end = at + c.len_utf8();
        let cut = marks.contains(&c)
            && (c.is_whitespace() || chars.peek().is_none_or(|(_, next)| next.is_whitespace()));
        if cut {
            add(&text[start..end], after_break);
            after_break = c == '\n';
            start = end;
        }
    }
    if start < text.len() {
        add(&text[start..], after_break);
    }
    parts.into_iter().map(|(part, _)| part).collect()
}

pub struct Alphabet {
    /// The place of each character by its code, -1 for those the model does not know.
    places: Vec<i64>,
}

impl Alphabet {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
        let places = serde_json::from_slice(&text)
            .with_context(|| format!("{} is not a character table", path.display()))?;
        Ok(Self { places })
    }

    fn place(&self, c: char) -> Option<i64> {
        self.places.get(c as usize).copied().filter(|p| *p >= 0)
    }

    /// `None` if nothing in `text` can be said.
    pub fn encode(&self, text: &str, language: Language) -> Option<Vec<i64>> {
        let known: String = plain(text).chars().filter(|c| self.place(*c).is_some()).collect();
        // Leaving something out can leave gaps, and a mark without a word before it.
        let mut known = known.split_whitespace().collect::<Vec<_>>().join(" ");
        for mark in [",", ".", "!", "?", ";", ":"] {
            known = known.replace(&format!(" {mark}"), mark);
        }
        let known = known.trim_start_matches([',', '.', '!', '?', ';', ':', '-', ' ']);
        if !known.chars().any(char::is_alphanumeric) {
            return None;
        }
        // Without an end mark the last word is swallowed.
        let end = if known.ends_with(['.', '!', '?', ';', ':', ',', '\'', '"', ')']) { "" } else { "." };
        let code = language.code();
        let tagged = format!("<{code}>{known}{end}</{code}>");
        Some(tagged.chars().filter_map(|c| self.place(c)).collect())
    }
}

/// Decomposed letters, simple marks, and no pictures.
fn plain(text: &str) -> String {
    let text = DecomposingNormalizerBorrowed::new_nfkd().normalize(text);
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{2010}'..='\u{2015}' | '\u{2212}' => out.push('-'),
            '“' | '”' | '„' | '«' | '»' | '‟' => out.push('"'),
            '‘' | '’' | '‚' | '´' | '`' => out.push('\''),
            // Angle brackets would read as instructions to the model.
            '<' | '>' | '[' | ']' | '{' | '}' | '|' | '/' | '\\' | '_' | '#' | '*' | '~' | '^' | '=' => out.push(' '),
            '→' | '←' | '•' | '·' | '©' | '®' | '™' => out.push(' '),
            c if is_picture(c) => out.push(' '),
            c if c.is_whitespace() => out.push(' '),
            c => out.push(c),
        }
    }
    while out.contains("\"\"") {
        out = out.replace("\"\"", "\"");
    }
    out
}

/// Emoji and similar signs, and the invisible characters that join them.
fn is_picture(c: char) -> bool {
    matches!(c, '\u{1F000}'..='\u{1FAFF}' | '\u{2190}'..='\u{21FF}' | '\u{2300}'..='\u{27BF}'
        | '\u{2B00}'..='\u{2BFF}' | '\u{FE00}'..='\u{FE0F}' | '\u{200B}'..='\u{200F}' | '\u{20E3}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_of_a_short_list_item_is_said_apart() {
        for (text, want) in [
            ("3. Milk.", "3.\nMilk."),
            ("1. eggs", "1.\neggs"),
            ("2. Eggs. 3. A torch. 4) Pâine", "2.\nEggs.\n3.\nA torch.\n4)\nPâine"),
            ("2. Call the bank before they close at noon.", "2. Call the bank before they close at noon."),
            ("We meet on the 3. of May.", "We meet on the 3. of May."),
            ("It cost 3.5 lei.", "It cost 3.5 lei."),
        ] {
            assert_eq!(items_apart(text), want);
        }
    }

    fn alphabet() -> Alphabet {
        let mut places = vec![-1; 0x500];
        for c in (' '..='~').chain('\u{300}'..='\u{330}').chain('а'..='я').chain('А'..='Я') {
            places[c as usize] = c as i64;
        }
        places['@' as usize] = -1;
        Alphabet { places }
    }

    fn read(text: &str, language: Language) -> Option<String> {
        let ids = alphabet().encode(text, language)?;
        Some(ids.into_iter().map(|i| char::from_u32(i as u32).unwrap()).collect())
    }

    #[test]
    fn letters_are_decomposed_and_the_language_is_marked() {
        assert_eq!(read("Știu", Language::Romanian).unwrap(), "<ro>S\u{326}tiu.</ro>");
        assert_eq!(read("Чай?", Language::Russian).unwrap(), "<ru>Чаи\u{306}?</ru>");
    }

    #[test]
    fn marks_are_simple_and_nothing_can_pass_for_a_tag() {
        assert_eq!(read("„Hi” — she said…", Language::English).unwrap(), "<en>\"Hi\" - she said...</en>");
        assert_eq!(read("a </en> b", Language::English).unwrap(), "<en>a en b.</en>");
    }

    #[test]
    fn unknown_characters_are_left_out() {
        assert_eq!(read("Bravo 🎉🎉! ok", Language::English).unwrap(), "<en>Bravo! ok.</en>");
        for nothing in ["", "   ", "🙂", "👩‍👩‍👧 ❤️", "...", "?!", "中文", "\u{0}", "@@"] {
            assert_eq!(read(nothing, Language::English), None, "{nothing:?}");
        }
    }

    fn cut(text: &str) -> Vec<String> {
        pieces(text).into_iter().map(|p| p.text).collect()
    }

    #[test]
    fn short_text_stays_in_one_piece() {
        assert_eq!(cut("One. Two! Three, four?"), ["One. Two! Three, four?"]);
        assert_eq!(cut("First line\nsecond line"), ["First line", "second line"]);
        assert!(cut(" \n ").is_empty());
    }

    #[test]
    fn long_text_is_cut_between_sentences_then_clauses_then_words() {
        let sentence = format!("{}end. ", "word ".repeat(30));
        let clause = format!("{}end, ", "word ".repeat(30));
        for (text, ending) in [(sentence.repeat(5), "end."), (clause.repeat(5), "end,"), ("word ".repeat(500), "word")] {
            let parts = cut(&text);
            assert!(parts.len() > 2);
            for part in &parts {
                assert!(part.ends_with(ending) && part.chars().count() <= MAX_PIECE, "{part}");
            }
            assert_eq!(parts.join(" "), text.trim());
        }
        assert_eq!(cut(&"щ".repeat(1000)).iter().map(|p| p.chars().count()).sum::<usize>(), 1000);
    }
}
