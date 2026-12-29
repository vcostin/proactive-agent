//! Word and passage handling for English, Romanian and Russian text.

use std::collections::HashSet;

/// Longest passage given to the embedder, in bytes. No token is shorter than a byte, so a
/// passage and its prefix always fit a 2048-token window, whatever the language.
const PASSAGE_BYTES: usize = 1200;
/// Repeated between neighbouring passages so a sentence on the border stays findable.
const OVERLAP_BYTES: usize = 150;

/// Words too common to say anything about a topic. Written without diacritics, `ё` as `е`.
const STOPWORDS: &str = "
a an the and or but if of to in on at by for from with about into is are was were be been am do does did
have has had can could should would will shall may might must i it its this that these those there here what
which who whom whose when where why how my your his her our their me you he she we they him them us not no
yes so as than then too very just now up down out off over again more most some any all get got go going
know tell let please thanks thank ok okay hello hi hey good like really much many remind
ce care cine cand unde cum cat cate de la din pe cu pentru si sau dar daca sa se ma mi te ti ne va le ii
il lui ei lor un una unei unui niste este e sunt era ai avem aveti au fi fost nu da mai prea foarte tot
toate asta aceasta acest acel meu mea mei mele tau ta imi iti isi ca o al ale ori doar aici acolo buna
multumesc
что кто где когда как какой какая какие какое почему зачем сколько чем чего кого кому ком это этот эта эти
тот та те то и или но а если в во на по с со к ко о об от до из за у для при над под не ни да нет же ли бы
был была были быть есть я ты он она мы вы они меня мне мой моя мои мое мою тебя тебе твой его ее их нас вас
нам вам там тут здесь уже еще очень так тоже только все привет спасибо";

/// Lower-case words. The result holds only letters and digits, never search syntax.
pub(super) fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn without_diacritics(word: &str) -> String {
    word.chars()
        .map(|c| match c {
            'ă' | 'â' => 'a',
            'î' => 'i',
            'ș' | 'ş' => 's',
            'ț' | 'ţ' => 't',
            'ё' => 'е',
            c => c,
        })
        .collect()
}

/// One word to look for, with how much a match says about the topic.
pub(super) struct Term {
    /// FTS5 query matching this word.
    pub fts: String,
    pub weight: f32,
}

/// The words of `query` worth looking up, at most 32.
pub(super) fn search_terms(query: &str) -> Vec<Term> {
    let stop: HashSet<&str> = STOPWORDS.split_whitespace().collect();
    let mut seen = HashSet::new();
    let mut terms = Vec::new();
    let mut sentence_start = true;
    for raw in query.split_inclusive(|c: char| !c.is_alphanumeric()) {
        let word = raw.trim_end_matches(|c: char| !c.is_alphanumeric());
        if !word.is_empty() {
            let lower = word.to_lowercase();
            let is_name = !sentence_start && word.chars().next().is_some_and(char::is_uppercase);
            let long_enough = word.chars().count() > 1 || word.chars().all(|c| c.is_ascii_digit());
            if long_enough && !stop.contains(without_diacritics(&lower).as_str()) && seen.insert(lower.clone()) {
                terms.push(Term { fts: fts_prefix(&lower), weight: if is_name { 4.0 } else { 1.0 } });
            }
            sentence_start = false;
        }
        if raw.ends_with(['.', '!', '?', '\n']) {
            sentence_start = true;
        }
    }
    terms.truncate(32);
    terms
}

/// Romanian and Russian inflect word endings, names included ("Андрей", "Андреем"), so
/// longer words match on their beginning.
fn fts_prefix(word: &str) -> String {
    let n = word.chars().count();
    if n < 5 || word.chars().any(|c| c.is_ascii_digit()) {
        return format!("\"{word}\"");
    }
    let stem: String = word.chars().take((n - 2).max(4)).collect();
    format!("\"{stem}\"*")
}

pub(super) fn same_words(a: &str, b: &str) -> bool {
    words(a) == words(b)
}

/// Nearly the same wording. Embeddings cannot decide this: they score "on the 22nd" and
/// "on the 29th" as equal, so differing numbers always count as different.
pub(super) fn nearly_same(a: &str, b: &str) -> bool {
    let (a, b): (HashSet<_>, HashSet<_>) = (words(a).into_iter().collect(), words(b).into_iter().collect());
    let has_digit = |w: &&String| w.chars().any(|c| c.is_ascii_digit());
    if a.symmetric_difference(&b).any(|w| has_digit(&w)) {
        return false;
    }
    let union = a.union(&b).count();
    union > 0 && a.intersection(&b).count() * 5 >= union * 4
}

/// Where to cut `text` so the first part has at most `max` bytes, preferring the end of a
/// paragraph, then of a sentence, then of a word.
pub(crate) fn cut_point(text: &str, max: usize) -> usize {
    if text.len() <= max {
        return text.len();
    }
    let end = floor_char_boundary(text, max);
    let head = &text[..end];
    let late = |i: &usize| *i > end / 2;
    let after = |i: usize| i + head[i..].chars().next().map_or(0, char::len_utf8);
    head.rfind('\n')
        .map(after)
        .filter(late)
        .or_else(|| {
            head.char_indices()
                .rev()
                .find(|(i, c)| c.is_whitespace() && head[..*i].ends_with(['.', '!', '?', '…']))
                .map(|(i, _)| after(i))
                .filter(late)
        })
        .or_else(|| head.rfind(char::is_whitespace).map(after).filter(late))
        .unwrap_or(end)
}

fn floor_char_boundary(text: &str, mut i: usize) -> usize {
    while !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Split a text into passages that fit the embedder. Short texts give one passage.
pub(super) fn passages(text: &str) -> Vec<&str> {
    let text = text.trim();
    let mut out = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let end = start + cut_point(&text[start..], PASSAGE_BYTES);
        out.push(text[start..end].trim());
        if end == text.len() {
            break;
        }
        let back = floor_char_boundary(text, end - OVERLAP_BYTES);
        start = text[back..end].find(char::is_whitespace).map_or(end, |i| back + i);
    }
    out.retain(|p| !p.is_empty());
    out
}

/// Shorten a search text to one passage. A long message usually states its point at the
/// beginning or the end.
pub(super) fn clip_query(text: &str) -> String {
    let text = text.trim();
    if text.len() <= PASSAGE_BYTES {
        return text.to_string();
    }
    let head = &text[..cut_point(text, PASSAGE_BYTES / 2)];
    let mut tail = text.len() - PASSAGE_BYTES / 2;
    while !text.is_char_boundary(tail) {
        tail += 1;
    }
    format!("{head}\n{}", &text[tail..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passages_fit_the_window_and_cover_the_text() {
        for unit in ["Ana are mere. ", "Андрей пришёл домой. ", "🍕", "x"] {
            let text = unit.repeat(2000);
            let parts = passages(&text);
            assert!(parts.len() > 1);
            assert!(parts.iter().all(|p| p.len() <= PASSAGE_BYTES), "{unit}");
            assert!(parts.iter().map(|p| p.len()).sum::<usize>() >= text.trim().len() - parts.len());
        }
        assert_eq!(passages("  short "), ["short"]);
        assert!(passages(" \n ").is_empty());
    }

    #[test]
    fn different_numbers_are_never_the_same_memory() {
        assert!(!nearly_same("The dentist is on the 22nd of May", "The dentist is on the 29th of May"));
        assert!(nearly_same("The boiler shows error E119.", "the boiler shows error E119 again"));
    }
}
