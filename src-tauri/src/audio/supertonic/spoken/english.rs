//! How English reads numbers, dates and abbreviations.

use std::sync::LazyLock;

use regex::Regex;

use super::Gender::Neuter;
use super::{after_mark, pattern, regex, rewrite, Abbreviations, Around, Date, Noun, Number, Quantity, Reader, Rules, Scale, Unit};

pub struct English;

const fn unit(signs: &'static [&'static str], one: &'static str, many: &'static str) -> Unit {
    Unit { signs, noun: Noun { gender: Neuter, forms: [one, many, "", ""] }, cents: None }
}

const fn money(signs: &'static [&'static str], one: &'static str, many: &'static str, cent: &'static str, cents: &'static str) -> Unit {
    let mut u = unit(signs, one, many);
    u.cents = Some(Noun { gender: Neuter, forms: [cent, cents, "", ""] });
    u
}

const UNITS: &[Unit] = &[
    unit(&["km/h", "kph"], "kilometer per hour", "kilometers per hour"),
    unit(&["mph"], "mile per hour", "miles per hour"),
    unit(&["m/s"], "meter per second", "meters per second"),
    unit(&["km²", "km2"], "square kilometer", "square kilometers"),
    unit(&["m²", "m2", "sqm"], "square meter", "square meters"),
    unit(&["m³", "m3"], "cubic meter", "cubic meters"),
    unit(&["km"], "kilometer", "kilometers"),
    unit(&["cm"], "centimeter", "centimeters"),
    unit(&["mm"], "millimeter", "millimeters"),
    unit(&["m"], "meter", "meters"),
    unit(&["mi"], "mile", "miles"),
    unit(&["ft"], "foot", "feet"),
    unit(&["yd"], "yard", "yards"),
    unit(&["kg", "kgs"], "kilogram", "kilograms"),
    unit(&["mg"], "milligram", "milligrams"),
    unit(&["g"], "gram", "grams"),
    unit(&["lb", "lbs"], "pound", "pounds"),
    unit(&["oz"], "ounce", "ounces"),
    unit(&["ml", "mL"], "milliliter", "milliliters"),
    unit(&["l", "L"], "liter", "liters"),
    unit(&["°C", "° C", "ºC", "℃"], "degree Celsius", "degrees Celsius"),
    unit(&["°F", "° F", "ºF", "℉"], "degree Fahrenheit", "degrees Fahrenheit"),
    unit(&["°"], "degree", "degrees"),
    unit(&["%"], "percent", "percent"),
    unit(&["TB"], "terabyte", "terabytes"),
    unit(&["GB"], "gigabyte", "gigabytes"),
    unit(&["MB"], "megabyte", "megabytes"),
    unit(&["KB", "kB"], "kilobyte", "kilobytes"),
    unit(&["Mbps", "Mbit/s"], "megabit per second", "megabits per second"),
    unit(&["GHz"], "gigahertz", "gigahertz"),
    unit(&["MHz"], "megahertz", "megahertz"),
    unit(&["Hz"], "hertz", "hertz"),
    unit(&["kWh"], "kilowatt hour", "kilowatt hours"),
    unit(&["kW"], "kilowatt", "kilowatts"),
    unit(&["W"], "watt", "watts"),
    unit(&["V"], "volt", "volts"),
    unit(&["kcal"], "kilocalorie", "kilocalories"),
    unit(&["h", "hr", "hrs", "hr.", "hrs."], "hour", "hours"),
    unit(&["min", "mins", "min.", "mins."], "minute", "minutes"),
    unit(&["ms"], "millisecond", "milliseconds"),
    unit(&["s", "sec", "secs", "sec."], "second", "seconds"),
    money(&["$", "US$", "USD"], "dollar", "dollars", "cent", "cents"),
    money(&["€", "EUR"], "euro", "euros", "cent", "cents"),
    money(&["£", "GBP"], "pound", "pounds", "penny", "pence"),
    money(&["RON"], "leu", "lei", "ban", "bani"),
    money(&["MDL"], "Moldovan leu", "Moldovan lei", "ban", "bani"),
    money(&["₽", "RUB"], "ruble", "rubles", "kopeck", "kopecks"),
    money(&["₴", "UAH"], "hryvnia", "hryvnias", "kopeck", "kopecks"),
    unit(&["¥", "JPY"], "yen", "yen"),
];

const SCALES: &[(&str, Scale)] = &[
    ("k", Scale::Thousand),
    ("K", Scale::Thousand),
    ("thousand", Scale::Thousand),
    ("M", Scale::Million),
    ("mln", Scale::Million),
    ("million", Scale::Million),
    ("bn", Scale::Billion),
    ("B", Scale::Billion),
    ("billion", Scale::Billion),
];

const SIGNS: &[(&str, &str)] = &[
    ("+", "plus"), ("=", "equals"), ("×", "times"), ("÷", "divided by"), ("-", "minus"), ("~", "about"), ("≈", "about"),
    ("≥", "at least"), ("≤", "at most"), (">", "more than"), ("<", "less than"), ("±", "plus or minus"),
    ("#", "number"), ("№", "number"),
];

static RULES: LazyLock<Rules> = LazyLock::new(|| Rules::new(',', UNITS, SCALES, "point", SIGNS));

const ONES: [&str; 20] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve",
    "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen",
];
const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
];
const MONTH: &str = r"(January|February|March|April|May|June|July|August|September|October|November|December|Jan|Feb|Mar|Apr|Jun|Jul|Aug|Sept|Sep|Oct|Nov|Dec)\b\.?";

fn cardinal(n: u64) -> String {
    let with_rest = |head: String, rest: u64| if rest == 0 { head } else { format!("{head} {}", cardinal(rest)) };
    match n {
        0..=19 => ONES[n as usize].into(),
        20..=99 if n.is_multiple_of(10) => TENS[(n / 10) as usize].into(),
        20..=99 => format!("{}-{}", TENS[(n / 10) as usize], ONES[(n % 10) as usize]),
        100..=999 if n.is_multiple_of(100) => format!("{} hundred", cardinal(n / 100)),
        100..=999 => format!("{} hundred and {}", cardinal(n / 100), cardinal(n % 100)),
        1_000..=999_999 => with_rest(format!("{} thousand", cardinal(n / 1_000)), n % 1_000),
        1_000_000..=999_999_999 => with_rest(format!("{} million", cardinal(n / 1_000_000)), n % 1_000_000),
        1_000_000_000..=999_999_999_999 => with_rest(format!("{} billion", cardinal(n / 1_000_000_000)), n % 1_000_000_000),
        _ => with_rest(format!("{} trillion", cardinal(n / 1_000_000_000_000)), n % 1_000_000_000_000),
    }
}

fn ordinal(n: u64) -> String {
    let words = cardinal(n);
    let at = words.rfind([' ', '-']).map_or(0, |i| i + 1);
    let (start, last) = words.split_at(at);
    let last = match last {
        "one" => "first".into(),
        "two" => "second".into(),
        "three" => "third".into(),
        "five" => "fifth".into(),
        "eight" => "eighth".into(),
        "nine" => "ninth".into(),
        "twelve" => "twelfth".into(),
        w if w.ends_with('y') => format!("{}ieth", &w[..w.len() - 1]),
        w => format!("{w}th"),
    };
    format!("{start}{last}")
}

fn year(n: u64) -> String {
    let (century, rest) = (n / 100, n % 100);
    match n {
        1100..=1999 | 2010..=2099 => match rest {
            0 => format!("{} hundred", cardinal(century)),
            1..=9 => format!("{} oh {}", cardinal(century), cardinal(rest)),
            _ => format!("{} {}", cardinal(century), cardinal(rest)),
        },
        _ => cardinal(n),
    }
}

/// "nineties"
fn decade(tens: u64) -> String {
    match tens {
        10 => "tens".into(),
        0 => "hundreds".into(),
        _ => format!("{}ies", TENS[(tens / 10) as usize].trim_end_matches('y')),
    }
}

/// Words before a year, also one that is not of this century or the last.
const BEFORE_YEAR: [&str; 14] = [
    "in", "since", "from", "until", "till", "by", "of", "year", "early", "late", "mid", "around", "before", "after"
];

impl English {
    fn number(&self, number: &Number, around: &Around) -> String {
        let n = number.int;
        match &number.fraction {
            None if number.simple && ((1900..=2099).contains(&n) || (1100..=2099).contains(&n) && BEFORE_YEAR.contains(&around.previous().as_str())) => year(n),
            None => cardinal(n),
            // "Python 3.12" is three point twelve.
            Some(digits) if is_version(around) => format!("{} point {}", cardinal(n), after_mark(digits, cardinal)),
            Some(digits) => {
                let digits: Vec<String> = digits.chars().filter_map(|c| c.to_digit(10)).map(|d| cardinal(d.into())).collect();
                format!("{} point {}", cardinal(n), digits.join(" "))
            }
        }
    }

    fn with_unit(&self, number: &Number, scale: Option<Scale>, unit: Option<&Unit>, around: &Around) -> String {
        if let (Some(unit), None) = (unit, scale) {
            let count = |n: u64, noun: &Noun| format!("{} {}", cardinal(n), noun.forms[usize::from(n != 1)]);
            return match (&number.fraction, &unit.cents) {
                (None, _) => count(number.int, &unit.noun),
                (Some(cents), Some(noun)) if cents.len() == 2 => {
                    let cents: u64 = cents.parse().unwrap_or(0);
                    match (number.int, cents) {
                        (n, 0) => count(n, &unit.noun),
                        (0, c) => count(c, noun),
                        (n, c) => format!("{} and {}", count(n, &unit.noun), count(c, noun)),
                    }
                }
                _ => format!("{} {}", self.number(number, around), unit.noun.forms[1]),
            };
        }
        let mut out = if scale.is_some() && number.fraction.is_none() { cardinal(number.int) } else { self.number(number, around) };
        if let Some(scale) = scale {
            out += match scale {
                Scale::Thousand => " thousand",
                Scale::Million => " million",
                Scale::Billion => " billion",
            };
        }
        if let Some(unit) = unit {
            out = format!("{out} {}", unit.noun.forms[1]);
        }
        out
    }
}

/// After "version" or a name in Latin letters.
fn is_version(around: &Around) -> bool {
    matches!(around.previous().as_str(), "version" | "v" | "release" | "python" | "llama" | "gpt" | "gpt-" | "android" | "ios" | "gemma" | "claude" | "qwen")
}

impl Reader for English {
    fn rules(&self) -> &'static Rules {
        &RULES
    }

    fn first(&self, text: String) -> String {
        let valid = |d: &str| d.parse::<u64>().ok().filter(|d| (1..=31).contains(d));
        let month = |m: &str| MONTHS.iter().position(|full| full.starts_with(&m[..3])).unwrap_or(0);

        static DAY_FIRST: LazyLock<Regex> = LazyLock::new(|| {
            let day = r"(\d{1,2})(?:st|nd|rd|th)?";
            regex(&format!(r"\b{day}(?: ?- ?{day})? (?:of )?{MONTH}(?:,? (\d{{4}})\b)?"))
        });
        let text = rewrite(&text, &DAY_FIRST, |found, around| {
            let to = match found.get(2) {
                Some(d) => format!(" to {}", ordinal(valid(d.as_str())?)),
                None => String::new(),
            };
            let the = if around.previous() == "the" { "" } else { "the " };
            let year = found.get(4).and_then(|y| y.as_str().parse().ok()).map_or(String::new(), |y| format!(", {}", year(y)));
            Some(format!("{the}{}{to} of {}{year}", ordinal(valid(&found[1])?), MONTHS[month(&found[3])]))
        });
        static MONTH_FIRST: LazyLock<Regex> = LazyLock::new(|| {
            let day = r"(\d{1,2})(?:st|nd|rd|th)?\b";
            regex(&format!(r"\b{MONTH} {day}(?: ?- ?{day})?(?:,? (\d{{4}})\b)?"))
        });
        let text = rewrite(&text, &MONTH_FIRST, |found, around| {
            // "May 5 people": hardly. "Nov 19:30" is a time.
            if around.after.starts_with([':', '%', '.']) && around.after[1..].starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
            let to = match found.get(3) {
                Some(d) => format!(" to {}", ordinal(valid(d.as_str())?)),
                None => String::new(),
            };
            let year = found.get(4).and_then(|y| y.as_str().parse().ok()).map_or(String::new(), |y| format!(", {}", year(y)));
            Some(format!("{} {}{to}{year}", MONTHS[month(&found[1])], ordinal(valid(&found[2])?)))
        });
        let text = rewrite(&text, pattern!(r"(\d{1,3}(?:,\d{3})+|\d+)(?:st|nd|rd|th)\b"), |found, _| {
            Some(ordinal(found[1].replace(',', "").parse().ok().filter(|n| *n < 1_000_000_000)?))
        });
        let text = rewrite(&text, pattern!(r"['’]?(\d{2})?(\d0)['’]?s\b"), |found, _| {
            let tens = decade(found[2].parse().ok()?);
            Some(match found.get(1) {
                Some(century) => format!("{} {tens}", cardinal(century.as_str().parse().ok()?)),
                None => tens,
            })
        });
        let text = rewrite(&text, pattern!(r"(\d{1,2})(?::(\d{2}))? ?(?:([ap])\.m\.|([AP])M\b|([ap])m\b)"), |found, around| {
            let hour = found[1].parse().ok().filter(|h| (1..=12).contains(h))?;
            let minute = found.get(2).map_or(Some(0), |m| m.as_str().parse().ok().filter(|m| *m < 60))?;
            let half = [3, 4, 5].iter().find_map(|i| found.get(*i))?.as_str().to_uppercase();
            let stop = if found[0].ends_with('.') && around.at_end() { "." } else { "" };
            Some(format!("{} {half}M{stop}", clock(hour, minute)))
        });
        // "221 Baker St.", but "St. John"
        let text = rewrite(&text, pattern!(r"(\d+ )?((?:[A-Z][A-Za-z'’-]+ )+)St\."), |found, around| {
            let next = around.after.trim_start().chars().next();
            let sentence_ends = next.is_none_or(char::is_uppercase);
            let street = found.get(1).is_some() || next.is_none_or(|c| !c.is_uppercase());
            let number = found.get(1).map_or("", |n| n.as_str());
            street.then(|| format!("{number}{}Street{}", &found[2], if sentence_ends { "." } else { "" }))
        });
        rewrite(&text, pattern!(r"\b(?:No|no|Nos|nos)\. ?"), |_, around| {
            around.after.starts_with(|c: char| c.is_ascii_digit()).then(|| "number ".into())
        })
    }

    fn day_first(&self) -> bool {
        false
    }

    fn date(&self, date: Date, _: &Around) -> String {
        let year = date.year.map_or(String::new(), |y| format!(", {}", year(y)));
        format!("{} {}{year}", MONTHS[date.month - 1], ordinal(date.day))
    }

    fn time(&self, hour: u64, minute: u64, _: &Around) -> String {
        match (hour, minute) {
            (0 | 24, 0) => "midnight".into(),
            (12, 0) => "noon".into(),
            (1..=11, 0) => format!("{} o'clock", cardinal(hour)),
            (0 | 24, _) => format!("{} AM", clock(12, minute)),
            (13.., _) => format!("{} PM", clock(hour - 12, minute)),
            _ => clock(hour, minute),
        }
    }

    fn time_range(&self, from: &str, to: &str, _: &Around) -> String {
        format!("{from} to {to}")
    }

    fn cardinal(&self, n: u64) -> String {
        cardinal(n)
    }

    fn fraction(&self, part: u64, whole: u64) -> Option<String> {
        Some(match (part, whole) {
            (1, 2) => "one half".into(),
            (1, 3) => "one third".into(),
            (2, 3) => "two thirds".into(),
            (1, 4) => "one quarter".into(),
            (3, 4) => "three quarters".into(),
            (24, 7) => "twenty-four seven".into(),
            _ => format!("{} out of {}", cardinal(part), cardinal(whole)),
        })
    }

    fn quantity(&self, q: &Quantity, around: &Around) -> String {
        let mut out = self.with_unit(&q.number, q.scale, q.unit, around);
        if let Some(from) = &q.from {
            out = format!("{} to {out}", self.number(from, around));
        }
        if q.negative { format!("minus {out}") } else { out }
    }

    fn last(&self, text: String) -> String {
        static ABBREVIATIONS: LazyLock<Abbreviations> = LazyLock::new(|| Abbreviations::new(&[
            ("Dr.", "Doctor", true),
            ("Mr.", "Mister", true),
            ("Mrs.", "Missus", true),
            ("Ms.", "Miz", true),
            ("Prof.", "Professor", true),
            ("St.", "Saint", true),
            ("e.g.", "for example", true),
            ("i.e.", "that is", true),
            ("etc.", "et cetera", false),
            ("vs.", "versus", true),
            ("vs", "versus", true),
            ("approx.", "approximately", true),
            ("Jr.", "Junior", false),
            ("Sr.", "Senior", false),
            ("a.m.", "AM", false),
            ("p.m.", "PM", false),
            ("w/o", "without", true),
            ("P.S.", "P S", true),
            ("U.S.", "US", false),
            ("U.K.", "UK", false),
        ]));
        let text = ABBREVIATIONS.write_out(&text);
        text.replace('&', " and ").replace(" / ", " or ").replace('%', " percent").replace("°", " degrees ")
    }
}

/// "seven oh five"
fn clock(hour: u64, minute: u64) -> String {
    match minute {
        0 => cardinal(hour),
        1..=9 => format!("{} oh {}", cardinal(hour), cardinal(minute)),
        _ => format!("{} {}", cardinal(hour), cardinal(minute)),
    }
}
