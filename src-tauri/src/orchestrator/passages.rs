//! The places in a long page that are about something.
//!
//! A small model that is given a long page part by part gives up early, or says that
//! something is not there. Finding words in a text is a job for code.

use crate::memory::cut_point;

/// About one paragraph, in bytes.
const PASSAGE: usize = 700;

pub struct Excerpt {
    /// Passages in the order of the page, with `[...]` where something was left out.
    pub text: String,
    /// The wanted words that are on the page, and those that are nowhere on it.
    pub found: Vec<String>,
    pub missing: Vec<String>,
}

/// The beginning of `text` and the passages that contain the words of `about`, in about `room`
/// bytes. The text is empty if no word tells the passages apart.
pub fn excerpt(text: &str, about: &str, room: usize) -> Excerpt {
    let passages = passages(text);
    let folded: Vec<String> = passages.iter().map(|p| fold(p)).collect();
    let mut out = Excerpt { text: String::new(), found: vec![], missing: vec![] };
    // For each word that says something, how much it says about each passage.
    let mut weights: Vec<Vec<f64>> = Vec::new();
    for word in words(about) {
        let stem = stem(&word);
        let counts: Vec<usize> = folded.iter().map(|p| count(p, &stem)).collect();
        let with = counts.iter().filter(|n| **n > 0).count();
        if with == 0 {
            out.missing.push(word);
        } else if with <= passages.len().div_ceil(3) {
            let rare = (passages.len() as f64 / with as f64).ln();
            weights.push(counts.iter().map(|n| if *n > 0 { rare * (1.0 + (*n as f64).ln()) } else { 0.0 }).collect());
            out.found.push(word);
        }
    }
    if weights.is_empty() {
        return out;
    }

    let own: Vec<f64> = (0..passages.len()).map(|i| weights.iter().map(|w| w[i]).sum()).collect();
    // A heading has the word, and the paragraph after it the answer.
    let near = |i: usize| {
        let before = if i > 0 { own[i - 1] } else { 0.0 };
        own[i] + 0.4 * before + 0.2 * own.get(i + 1).unwrap_or(&0.0)
    };
    let score: Vec<f64> = (0..passages.len()).map(near).collect();
    // Something about each word first, so that one topic does not crowd out another.
    let best = |w: &Vec<f64>| (0..w.len()).filter(|i| w[*i] > 0.0).max_by(|a, b| score[*a].total_cmp(&score[*b]));
    let mut order: Vec<usize> = weights.iter().filter_map(best).collect();
    let mut rest: Vec<usize> = (0..passages.len()).filter(|i| score[*i] > 0.0).collect();
    rest.sort_by(|a, b| score[*b].total_cmp(&score[*a]));
    order.extend(rest);

    let mut chosen = vec![false; passages.len()];
    let mut used = 0;
    let mut take = |order: &mut dyn Iterator<Item = usize>, room: usize| {
        for i in order {
            if chosen[i] {
                continue;
            }
            if used + passages[i].len() > room {
                break;
            }
            chosen[i] = true;
            used += passages[i].len();
        }
    };
    take(&mut order.into_iter(), room * 2 / 3);
    // What is left goes to the beginning, which says what the page is.
    take(&mut (0..passages.len()), room);

    let mut skipped = false;
    for (passage, chosen) in passages.iter().zip(chosen) {
        if chosen {
            if skipped {
                out.text.push_str("[...]\n");
            }
            out.text.push_str(passage);
            out.text.push('\n');
        }
        skipped = !chosen;
    }
    if skipped {
        out.text.push_str("[...]");
    }
    out.text = out.text.trim().to_string();
    out
}

/// Cut at line ends, several short lines together.
fn passages(text: &str) -> Vec<&str> {
    let (mut out, mut start, mut end) = (Vec::new(), 0, 0);
    for line in text.split_inclusive('\n') {
        end += line.len();
        while end - start > 2 * PASSAGE {
            let cut = start + cut_point(&text[start..end], PASSAGE);
            out.push(text[start..cut].trim());
            start = cut;
        }
        if end - start >= PASSAGE {
            out.push(text[start..end].trim());
            start = end;
        }
    }
    out.push(text[start..].trim());
    out.retain(|p| !p.is_empty());
    out
}

fn words(about: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for word in about.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3) {
        let word = word.to_lowercase();
        if !words.iter().any(|w| stem(w) == stem(&word)) {
            words.push(word);
        }
    }
    words
}

/// Without its end, "deposits" is found as "deposit", and "chiriei" as "chirie".
fn stem(word: &str) -> String {
    let length = word.chars().count();
    let keep = match length {
        _ if word.contains(|c: char| c.is_ascii_digit()) => length,
        0..=4 => length,
        5..=6 => length - 1,
        _ => 6,
    };
    fold(word).chars().take(keep).collect()
}

/// Lower case, and without the diacritics that people leave out when they type Romanian.
fn fold(text: &str) -> String {
    let plain = |c: char| match c {
        'ă' | 'â' => 'a',
        'î' => 'i',
        'ș' | 'ş' => 's',
        'ț' | 'ţ' => 't',
        c => c,
    };
    text.chars().flat_map(char::to_lowercase).map(plain).collect()
}

/// How many words of `text` begin with `stem`.
fn count(text: &str, stem: &str) -> usize {
    text.match_indices(stem).filter(|(i, _)| !text[..*i].ends_with(char::is_alphanumeric)).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> String {
        let filler = |n: usize| format!("Paragraph {n} tells about the country in general, and does so at some length. ").repeat(9);
        let mut lines: Vec<String> = (0..60).map(filler).collect();
        lines[0] = "The country at a glance.".into();
        lines[30] = "Rail transport".into();
        lines[31] = format!("There are 22,298 km of track. {}", filler(31));
        lines[45] = "Energie nucleară: centrala are două reactoare.".into();
        lines[50] = "The highest mountain has 2,544 metres.".into();
        lines.join("\n")
    }

    #[test]
    fn it_finds_each_topic_and_keeps_the_beginning() {
        let found = excerpt(&page(), "railways, rail, mountains, volcano", 6000);
        for wanted in ["at a glance", "22,298", "2,544"] {
            assert!(found.text.contains(wanted), "{wanted}");
        }
        assert!(found.text.len() < 6500 && found.text.matches("[...]").count() >= 2, "{}", found.text.len());
        assert_eq!((found.found, found.missing), (vec!["rail".to_string(), "mountains".into()], vec!["railways".to_string(), "volcano".into()]));
        assert!(excerpt(&page(), "energia nucleara", 6000).text.contains("două reactoare"), "without diacritics");
    }

    #[test]
    fn words_that_are_everywhere_or_nowhere_find_nothing() {
        for about in ["paragraph country", "volcano", "", "?!", "a an"] {
            assert!(excerpt(&page(), about, 6000).text.is_empty(), "{about}");
        }
        assert!(excerpt(&page(), "count", 6000).missing.is_empty());
        assert_eq!(excerpt("", "word", 100).missing, ["word"]);
    }

    #[test]
    fn nothing_is_lost_when_cutting_into_passages() {
        for text in [page(), "ăîș".repeat(3000), "x\n".repeat(5000), "one line".into()] {
            let bare = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
            assert_eq!(bare(&passages(&text).concat()), bare(&text));
            assert!(passages(&text).iter().all(|p| p.len() <= 2 * PASSAGE));
        }
    }
}
