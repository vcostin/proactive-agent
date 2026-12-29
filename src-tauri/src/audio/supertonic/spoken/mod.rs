//! Writes out what the model cannot read: numbers, dates, times, units, abbreviations. It reads
//! letters only, and turns "3.5 km" into noise.
//!
//! The rules prefer a correct simple form over a complete one, and whatever they do not know is
//! read as plain numbers. In English, Romanian and Russian no digit is left in the result.
//!
//! [`write_out`] goes over the text several times, from the most particular pattern (a date) to
//! the most general (any number). What one pass has written out holds no digits any more, so
//! the next ones leave it alone. A language says how things are read ([`Reader`]) and adds
//! passes of its own; the patterns that look the same everywhere are here.
//!
//! The crate num2words2-core was tried first. It is under the LGPL, and does not know what
//! number and noun do to each other in Romanian and Russian, which is most of the work.

mod english;
mod romanian;
mod russian;
#[cfg(test)]
mod tests;

use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::audio::language::Language;

pub fn write_out(text: &str, language: Language) -> String {
    let text = tidy(text);
    match language {
        Language::English => read(&text, &english::English),
        Language::Romanian => read(&text, &romanian::Romanian),
        Language::Russian => read(&text, &russian::Russian),
        Language::Other(_) => text,
    }
}

/// How a language reads things.
trait Reader {
    fn rules(&self) -> &'static Rules;
    /// Passes before the shared ones: dates with month names, ordinals, years.
    fn first(&self, text: String) -> String;
    /// `day.month.year` for numbers written like 5/6/2026.
    fn day_first(&self) -> bool {
        true
    }
    fn date(&self, date: Date, around: &Around) -> String;
    fn time(&self, hour: u64, minute: u64, around: &Around) -> String;
    fn time_range(&self, from: &str, to: &str, around: &Around) -> String;
    fn cardinal(&self, n: u64) -> String;
    fn fraction(&self, part: u64, whole: u64) -> Option<String>;
    fn quantity(&self, quantity: &Quantity, around: &Around) -> String;
    /// The last pass, on text without digits: abbreviations, and words the model gets wrong.
    fn last(&self, text: String) -> String;

    /// Digit by digit, with a pause between groups.
    fn digits(&self, groups: &[&str]) -> String {
        let group = |g: &&str| {
            g.chars().filter_map(|c| c.to_digit(10)).map(|d| self.cardinal(d.into())).collect::<Vec<_>>().join(" ")
        };
        groups.iter().map(group).filter(|g| !g.is_empty()).collect::<Vec<_>>().join(", ")
    }

    /// A number that is only a name: one part of a version, a house number.
    fn plain(&self, digits: &str) -> String {
        match digits.parse::<u64>() {
            Ok(n) if digits == "0" || (!digits.starts_with('0') && digits.len() <= 15) => self.cardinal(n),
            _ => self.digits(&digits.as_bytes().chunks(3).filter_map(|g| std::str::from_utf8(g).ok()).collect::<Vec<_>>()),
        }
    }
}

/// The words and patterns of a language that the shared passes need.
struct Rules {
    /// Marks groups of thousands, if the group has three digits.
    thousands: char,
    units: &'static [Unit],
    scales: &'static [(&'static str, Scale)],
    quantity: Regex,
    /// "point" in "version 1.2.3".
    point: &'static str,
    /// Signs between or before numbers.
    signs: &'static [(&'static str, &'static str)],
}

impl Rules {
    fn new(
        thousands: char,
        units: &'static [Unit],
        scales: &'static [(&'static str, Scale)],
        point: &'static str,
        signs: &'static [(&'static str, &'static str)],
    ) -> Self {
        let any = |mut signs: Vec<&str>| {
            signs.sort_by_key(|s| std::cmp::Reverse(s.len()));
            let whole = |s: &&str| {
                let end = if s.ends_with(|c: char| c.is_alphabetic() || c.is_ascii_digit()) { r"\b" } else { "" };
                format!("{}{end}", regex::escape(s).replace(' ', " ?"))
            };
            signs.iter().map(whole).collect::<Vec<_>>().join("|")
        };
        let signs_of = |money_before: bool| {
            let fits = move |s: &&str| !money_before || s.ends_with(['$', '€', '£', '₽', '¥', '₴']);
            units.iter().flat_map(|u| u.signs.iter().copied()).filter(fits).collect::<Vec<_>>()
        };
        let number = r"\d+(?:[.,]\d+)*";
        // " de": Romanian writes "120 de km".
        let pattern = format!(
            r"(?:({money}) ?)?(-)?({number})(?: ?- ?(?:{money})?({number}))?(?: ?({scale}))?(?:(?: de)? ?({unit}))?",
            money = any(signs_of(true)),
            scale = any(scales.iter().map(|(s, _)| *s).collect()),
            unit = any(signs_of(false)),
        );
        Self { thousands, units, scales, quantity: regex(&pattern), point, signs }
    }

    fn unit(&self, sign: &str) -> Option<&'static Unit> {
        let sign = sign.replace(' ', "");
        self.units.iter().find(|u| u.signs.iter().any(|s| s.replace(' ', "") == sign))
    }
}

// ── What is read ─────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Gender {
    Masculine,
    Feminine,
    Neuter,
}

/// A counted noun. English and Romanian use the first two forms: "kilometer, kilometers".
/// Russian: "километр, километра, километров, километрам".
struct Noun {
    gender: Gender,
    forms: [&'static str; 4],
}

struct Unit {
    signs: &'static [&'static str],
    noun: Noun,
    /// The hundredth part of money.
    cents: Option<Noun>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scale {
    Thousand,
    Million,
    Billion,
}

#[derive(Clone, Copy)]
struct Date {
    day: u64,
    month: usize,
    year: Option<u64>,
}

/// A number as it was written.
struct Number {
    int: u64,
    /// The digits after the decimal mark.
    fraction: Option<String>,
    /// Written without marks for the thousands, as years are.
    simple: bool,
}

struct Quantity {
    negative: bool,
    /// Set in "5-10 km".
    from: Option<Number>,
    number: Number,
    scale: Option<Scale>,
    unit: Option<&'static Unit>,
}

impl Number {
    fn whole(&self) -> Option<u64> {
        self.fraction.is_none().then_some(self.int)
    }

    /// `None` for something else made of digits and marks, such as "1,2,3".
    fn parse(text: &str, thousands: char) -> Option<Self> {
        let marks: Vec<char> = text.chars().filter(|c| !c.is_ascii_digit()).collect();
        let groups: Vec<&str> = text.split(['.', ',']).collect();
        let grouped = |groups: &[&str]| groups[0].len() <= 3 && !groups[0].starts_with('0') && groups[1..].iter().all(|g| g.len() == 3);
        let (int, fraction) = match marks[..] {
            [] => (text.to_string(), None),
            // "10,000" is a habit from English that the model keeps in other languages.
            [mark] if grouped(&groups) && (mark == thousands || groups[1] == "000") => (groups.concat(), None),
            [_] => (groups[0].to_string(), Some(groups[1].to_string())),
            [.., last] => {
                let (end, start) = groups.split_last()?;
                let first = marks[0];
                if marks[..marks.len() - 1].iter().any(|m| *m != first) || !grouped(start) {
                    return None;
                }
                match last == first {
                    true if end.len() == 3 => (groups.concat(), None),
                    true => return None,
                    false => (start.concat(), Some(end.to_string())),
                }
            }
        };
        // Longer ones are not amounts, and neither are those that begin with a zero.
        if int.len() > 15 || (int.len() > 1 && int.starts_with('0')) {
            return None;
        }
        Some(Self { int: int.parse().ok()?, fraction, simple: marks.is_empty() })
    }
}

// ── Going over text ──────────────────────────────────────────────────────────

fn regex(pattern: &str) -> Regex {
    // Only the usual digits: the ones of other scripts cannot be parsed.
    Regex::new(&pattern.replace(r"\d", "[0-9]")).expect("a pattern in the source is wrong")
}

macro_rules! pattern {
    ($pattern:expr) => {{
        static PATTERN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| $crate::audio::supertonic::spoken::regex($pattern));
        &*PATTERN
    }};
}
use pattern;

/// The text on both sides of what is being read.
struct Around<'a> {
    before: &'a str,
    after: &'a str,
}

impl Around<'_> {
    /// The word right before, in lower case. Empty if there is a mark in between.
    fn previous(&self) -> String {
        let before = self.before.trim_end();
        let start = before.char_indices().rev().take_while(|(_, c)| c.is_alphabetic() || *c == '-').last();
        start.map_or(String::new(), |(i, _)| before[i..].to_lowercase())
    }

    /// The words that follow, in lower case, up to the next mark.
    fn next(&self) -> impl Iterator<Item = String> + '_ {
        let end = self.after.find(|c: char| !(c.is_alphabetic() || c == ' ' || c == '-')).unwrap_or(self.after.len());
        let attached = !self.after.starts_with(' ');
        self.after[..if attached { 0 } else { end }].split_whitespace().map(str::to_lowercase)
    }

    fn next_word(&self) -> String {
        self.next().next().unwrap_or_default()
    }

    /// A sentence can end here.
    fn at_end(&self) -> bool {
        let after = self.after.trim_start();
        after.is_empty() || (after.len() < self.after.len() && after.starts_with(char::is_uppercase))
    }
}

/// Replace what `pattern` finds with what `with` makes of it. Where that is `None`, or the
/// match begins or ends inside a word, the text stays. With words written in place of digits,
/// "B12" needs a space.
fn rewrite(text: &str, pattern: &Regex, mut with: impl FnMut(&Captures, &Around) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut copied, mut from) = (0, 0);
    while let Some(found) = pattern.captures_at(text, from) {
        let Some(whole) = found.get(0).filter(|m| !m.is_empty()) else { break };
        let around = Around { before: &text[..whole.start()], after: &text[whole.end()..] };
        let first = whole.as_str().chars().next().unwrap_or(' ');
        let cuts = |a: Option<char>, b: Option<char>| match (a, b) {
            (Some(a), Some(b)) => (a.is_alphabetic() && b.is_alphabetic()) || (a.is_ascii_digit() && b.is_ascii_digit()),
            _ => false,
        };
        let inside = cuts(around.before.chars().next_back(), Some(first))
            || cuts(whole.as_str().chars().next_back(), around.after.chars().next());
        match (!inside).then(|| with(&found, &around)).flatten() {
            Some(new) => {
                out.push_str(&text[copied..whole.start()]);
                if out.ends_with(char::is_alphanumeric) && new.starts_with(char::is_alphanumeric) {
                    out.push(' ');
                }
                out.push_str(&new);
                if new.ends_with(char::is_alphanumeric) && around.after.starts_with(char::is_alphanumeric) {
                    out.push(' ');
                }
                copied = whole.end();
                from = copied;
            }
            None => from = whole.start() + first.len_utf8(),
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// Replace abbreviations. Those in `table` with a full stop at the end lose it, unless the
/// sentence ends there. The ones marked `true` never end one ("Dr.").
struct Abbreviations {
    pattern: Regex,
    table: &'static [(&'static str, &'static str, bool)],
}

impl Abbreviations {
    fn new(table: &'static [(&'static str, &'static str, bool)]) -> Self {
        let mut keys: Vec<&str> = table.iter().map(|(key, ..)| *key).collect();
        keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
        let one = |k: &&str| {
            let end = if k.ends_with('.') { "" } else { r"\b" };
            format!("{}{end}", regex::escape(k).replace(' ', r"\s?"))
        };
        Self { pattern: regex(&format!("(?i){}", keys.iter().map(one).collect::<Vec<_>>().join("|"))), table }
    }

    fn write_out(&self, text: &str) -> String {
        let bare = |s: &str| s.replace(' ', "").to_lowercase();
        rewrite(text, &self.pattern, |found, around| {
            let written = &found[0];
            let (key, meaning, goes_on) = self.table.iter().find(|(key, ..)| bare(key) == bare(written))?;
            let mut out = capital_like(written, meaning);
            if key.ends_with('.') && !goes_on && around.at_end() {
                out.push('.');
            }
            Some(out)
        })
    }
}

fn capital_like(model: &str, text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if model.starts_with(char::is_uppercase) => first.to_uppercase().chain(chars).collect(),
        _ => text.to_string(),
    }
}

/// Replace whole words, keeping a capital at the beginning.
fn respell(text: &str, table: &[(&str, &str)]) -> String {
    rewrite(text, pattern!(r"\p{L}+"), |found, _| {
        let word = found[0].to_lowercase();
        table.iter().find(|(from, _)| *from == word).map(|(_, to)| capital_like(&found[0], to))
    })
}

// ── The shared passes ────────────────────────────────────────────────────────

/// One kind of space, dash and fraction, so that the patterns need to know only that one.
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{a0}' | '\u{2007}' | '\u{2009}' | '\u{202f}' => out.push(' '),
            '\u{ad}' | '\u{200b}' | '\u{feff}' => {}
            '\u{2010}' | '\u{2011}' => out.push('-'),
            '\u{2212}' => out.push('-'),
            '½' | '¼' | '¾' | '⅓' | '⅔' => {
                if out.ends_with(|c: char| c.is_ascii_digit()) {
                    out.push(' ');
                }
                out.push_str(match c { '½' => "1/2", '¼' => "1/4", '¾' => "3/4", '⅓' => "1/3", _ => "2/3" });
            }
            c => out.push(c),
        }
    }
    // A range: "5–10", "5 – 10", "10%–15%".
    pattern!(r"(\d)(?:%|°C|°|€)? ?[-–—] ?(\d)").replace_all(&out, |found: &Captures| {
        // A date or "5 - 3" keeps what it has.
        if found[0].contains(['–', '—', '%', '°', '€']) { format!("{}-{}", &found[1], &found[2]) } else { found[0].to_string() }
    }).into_owned()
}

fn read(text: &str, reader: &impl Reader) -> String {
    let rules = reader.rules();
    let mut text = phones(text, reader);
    text = numeric_dates(&text, reader);
    text = reader.first(text);
    text = times(&text, reader);
    text = versions(&text, reader);
    text = signs(&text, reader);
    text = rewrite(&text, pattern!(r"(\d+)/(\d+)"), |found, around| {
        if around.after.starts_with('/') || around.before.ends_with('/') {
            return None;
        }
        reader.fraction(found[1].parse().ok()?, found[2].parse().ok()?)
    });
    text = quantities(&text, reader, rules);
    // Whatever was refused so far.
    text = rewrite(&text, pattern!(r"\d+"), |found, _| Some(reader.plain(&found[0])));
    reader.last(text)
}

/// Read digit by digit: what begins with + or 0 and is long enough, or is grouped like a phone
/// number.
fn phones(text: &str, reader: &impl Reader) -> String {
    let grouped = pattern!(r"\(?\d{3}\)?[ -]\d{3}-(?:\d{4}|\d{2}-\d{2})$");
    rewrite(text, pattern!(r"\+?\(?\d[\d ()-]{6,}\d"), |found, around| {
        let written = &found[0];
        let count = written.chars().filter(char::is_ascii_digit).count();
        let starts = written.starts_with(['+', '0']) || written.starts_with("(0");
        let long = !written.contains([' ', '-']) && count >= 10;
        if !(8..=15).contains(&count) || !(starts || long || grouped.is_match(written)) {
            return None;
        }
        // Not a number like 1.234.567,00.
        if around.before.ends_with(['.', ',', ':', '/']) || around.after.starts_with(['/', ':']) {
            return None;
        }
        let groups: Vec<&str> = written.split(|c: char| !c.is_ascii_digit()).filter(|g| !g.is_empty()).collect();
        let short: Vec<&str> = groups.iter().flat_map(|g| in_threes(g)).collect();
        let plus = if written.starts_with('+') { "plus " } else { "" };
        let plus = if reader.rules().point == "точка" { plus.replace("plus", "плюс") } else { plus.into() };
        Some(plus + &reader.digits(&short))
    })
}

/// "0722123456" as 072 212 34 56: groups of three, and no single digit left over.
fn in_threes(digits: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = digits;
    while rest.len() > 4 {
        let (group, after) = rest.split_at(3);
        out.push(group);
        rest = after;
    }
    if rest.len() == 4 && !out.is_empty() {
        let (a, b) = rest.split_at(2);
        out.extend([a, b]);
    } else {
        out.push(rest);
    }
    out
}

fn numeric_dates(text: &str, reader: &impl Reader) -> String {
    let valid = |day: u64, month: usize, year: Option<u64>| {
        ((1..=31).contains(&day) && (1..=12).contains(&month)).then_some(Date { day, month, year })
    };
    let text = rewrite(text, pattern!(r"(\d{4})-(\d{2})-(\d{2})(?:(?:T| )(\d{2}:\d{2})(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:\d{2})?)?"), |found, around| {
        let date = valid(found[3].parse().ok()?, found[2].parse().ok()?, found[1].parse().ok())?;
        let time = found.get(4).map_or(String::new(), |t| format!(", {}", t.as_str()));
        Some(reader.date(date, around) + &time)
    });
    rewrite(&text, pattern!(r"(\d{1,2})([./])(\d{1,2})([./])(\d{4}|\d{2})"), |found, around| {
        let year = &found[5];
        // "1.2.10" is a version, "01.02.10" a date.
        let certain = year.len() == 4 || (found[1].len() == 2 && found[3].len() == 2);
        if found[2] != found[4] || !certain || (around.after.starts_with(['.', '/']) && around.after[1..].starts_with(|c: char| c.is_ascii_digit())) {
            return None;
        }
        if around.before.ends_with(['.', '/']) {
            return None;
        }
        let (a, b): (u64, u64) = (found[1].parse().ok()?, found[3].parse().ok()?);
        let year = year.parse::<u64>().ok().map(|y| if y < 100 { 2000 + y } else { y });
        let day_first = reader.day_first() || &found[2] == "." || a > 12;
        let (day, month) = if day_first && b <= 12 { (a, b) } else { (b, a) };
        Some(reader.date(valid(day, month as usize, year)?, around))
    })
}

fn times(text: &str, reader: &impl Reader) -> String {
    let text = rewrite(text, pattern!(r"(\d{1,2}:\d{2}) ?- ?(\d{1,2}:\d{2})"), |found, around| {
        Some(reader.time_range(&found[1], &found[2], around))
    });
    rewrite(&text, pattern!(r"(\d{1,2}):(\d{2})(?::\d{2})?"), |found, around| {
        let (hour, minute) = (found[1].parse().ok()?, found[2].parse().ok()?);
        (hour <= 24 && minute < 60).then(|| reader.time(hour, minute, around))
    })
}

fn versions(text: &str, reader: &impl Reader) -> String {
    rewrite(text, pattern!(r"(\d+)((?:\.\d+){2,})"), |found, _| {
        // Groups of three are thousands, if this language writes them like that.
        if Number::parse(&found[0], reader.rules().thousands).is_some() {
            return None;
        }
        let parts: Vec<String> = found[0].split('.').map(|p| reader.plain(p)).collect();
        Some(parts.join(&format!(" {} ", reader.rules().point)))
    })
}

/// Signs that only mean something next to a number: "~5", "#3", "2 + 2 = 4".
fn signs(text: &str, reader: &impl Reader) -> String {
    let word = |sign: &str| reader.rules().signs.iter().find(|(s, _)| *s == sign).map(|(_, w)| *w);
    let is_sum = text.contains('=');
    let mut text = rewrite(text, pattern!(r" ?([+=×÷xх]|- ) ?"), |found, around| {
        let sign = found[1].trim();
        if !around.before.ends_with(|c: char| c.is_ascii_digit()) || !around.after.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        match sign {
            "-" if !is_sum || !found[0].starts_with(' ') => None,
            "x" | "х" => word("×"),
            _ => word(sign),
        }
        .map(|w| format!(" {w} "))
    });
    // The minus of "=" sums is a word now; the rest are signs before a number.
    text = rewrite(&text, pattern!(r"(>=|<=|[~≈≥≤<>±#№+]) ?"), |found, around| {
        let number = around.after.trim_start_matches(['$', '€', '£', '-']).starts_with(|c: char| c.is_ascii_digit());
        let sign = match &found[1] {
            ">=" => "≥",
            "<=" => "≤",
            sign => sign,
        };
        (number && !around.before.ends_with(char::is_alphanumeric)).then(|| word(sign))?.map(|w| format!("{w} "))
    });
    text
}

fn quantities(text: &str, reader: &impl Reader, rules: &'static Rules) -> String {
    // "1 234 567" loses its spaces. Not in English, where nobody writes so.
    let joined = if rules.thousands == ',' {
        text.to_string()
    } else {
        rewrite(text, pattern!(r"\d{1,3}(?: \d{3})+"), |found, around| {
            let part_of_more = around.before.ends_with(['.', ',']) || found[0].starts_with('0');
            (!part_of_more).then(|| found[0].replace(' ', ""))
        })
    };
    rewrite(&joined, &rules.quantity, |found, around| {
        let part = |i: usize| found.get(i).map(|m| m.as_str());
        let parse = |text: &str| Number::parse(text, rules.thousands);
        let minus = part(2).is_some();
        // The dash of "GPT-4" and "COVID-19".
        let hyphen = minus && !(around.before.is_empty() || around.before.ends_with(|c: char| c.is_whitespace() || "([\"„«“".contains(c)));
        let (first, second) = (part(3)?, part(4));
        let (Some(number), true) = (parse(first), second.is_none_or(|s| parse(s).is_some())) else {
            // Digits and marks that are no number, such as "1,2,3": one by one.
            return Some(rewrite(&found[0], pattern!(r"\d+"), |digits, _| Some(reader.plain(&digits[0]))));
        };
        let (from, number) = match second.and_then(parse) {
            Some(to) => (Some(number), to),
            None => (None, number),
        };
        let quantity = Quantity {
            negative: minus && !hyphen,
            from,
            number,
            scale: part(5).and_then(|s| rules.scales.iter().find(|(sign, _)| *sign == s)).map(|(_, scale)| *scale),
            unit: part(1).or(part(6)).and_then(|sign| rules.unit(sign)),
        };
        let words = reader.quantity(&quantity, around);
        // A full stop that belonged to the sign may also have ended the sentence.
        let stop = part(6).or(part(5)).is_some_and(|s| s.ends_with('.')) && around.at_end();
        Some(format!("{}{words}{}", if hyphen { " " } else { "" }, if stop { "." } else { "" }))
    })
}

/// "05" after the decimal mark is "zero five". Longer than three digits, one by one.
fn after_mark(digits: &str, say: impl Fn(u64) -> String) -> String {
    let rest = digits.trim_start_matches('0');
    let zeros = digits.len() - rest.len();
    let mut words: Vec<String> = Vec::new();
    if rest.len() > 3 {
        words.extend(digits.chars().filter_map(|c| c.to_digit(10)).map(|d| say(d.into())));
    } else {
        words.extend((0..zeros).map(|_| say(0)));
        words.extend(rest.parse().ok().map(&say));
    }
    words.join(" ")
}

/// The value of a Roman numeral, if it is one.
fn roman(text: &str) -> Option<u64> {
    let value = |c| Some(match c { 'I' => 1, 'V' => 5, 'X' => 10, 'L' => 50, 'C' => 100, _ => return None });
    let values = text.chars().map(value).collect::<Option<Vec<u64>>>()?;
    let mut sum = 0;
    for (i, v) in values.iter().enumerate() {
        if values.get(i + 1).is_some_and(|next| next > v) { sum -= *v as i64 } else { sum += *v as i64 }
    }
    u64::try_from(sum).ok().filter(|n| *n > 0)
}
