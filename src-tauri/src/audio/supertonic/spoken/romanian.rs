//! How Romanian reads numbers, dates and abbreviations.
//!
//! What makes it hard: 1, 2 and 12 agree with the noun ("doi ani", "două ore"), nouns of a
//! third gender count as masculine for one and feminine for more, and from 20 on a "de" comes
//! in between ("douăzeci de ani", but "o sută cinci ani").

use std::sync::LazyLock;

use regex::Regex;

use super::Gender::{self, *};
use super::{after_mark, pattern, regex, respell, rewrite, roman, Abbreviations, Around, Date, Noun, Number, Quantity, Reader, Rules, Scale, Unit};

pub struct Romanian;

const fn noun(gender: Gender, one: &'static str, many: &'static str) -> Noun {
    Noun { gender, forms: [one, many, "", ""] }
}

const fn unit(signs: &'static [&'static str], gender: Gender, one: &'static str, many: &'static str) -> Unit {
    Unit { signs, noun: noun(gender, one, many), cents: None }
}

const fn money(signs: &'static [&'static str], one: &'static str, many: &'static str, cent: Noun) -> Unit {
    Unit { signs, noun: noun(Masculine, one, many), cents: Some(cent) }
}

const UNITS: &[Unit] = &[
    unit(&["km/h", "km/oră"], Masculine, "kilometru pe oră", "kilometri pe oră"),
    unit(&["m/s"], Masculine, "metru pe secundă", "metri pe secundă"),
    unit(&["km²", "km2", "kmp"], Masculine, "kilometru pătrat", "kilometri pătrați"),
    unit(&["m²", "m2", "mp"], Masculine, "metru pătrat", "metri pătrați"),
    unit(&["m³", "m3", "mc"], Masculine, "metru cub", "metri cubi"),
    unit(&["km"], Masculine, "kilometru", "kilometri"),
    unit(&["cm"], Masculine, "centimetru", "centimetri"),
    unit(&["mm"], Masculine, "milimetru", "milimetri"),
    unit(&["m"], Masculine, "metru", "metri"),
    unit(&["kg"], Neuter, "kilogram", "kilograme"),
    unit(&["mg"], Neuter, "miligram", "miligrame"),
    unit(&["g", "gr", "gr."], Neuter, "gram", "grame"),
    unit(&["ml"], Masculine, "mililitru", "mililitri"),
    unit(&["l"], Masculine, "litru", "litri"),
    unit(&["°C", "° C", "ºC", "℃"], Neuter, "grad Celsius", "grade Celsius"),
    unit(&["°F", "° F", "℉"], Neuter, "grad Fahrenheit", "grade Fahrenheit"),
    unit(&["°"], Neuter, "grad", "grade"),
    unit(&["%"], Masculine, "la sută", "la sută"),
    unit(&["TB"], Masculine, "terabait", "terabaiți"),
    unit(&["GB"], Masculine, "gigabait", "gigabaiți"),
    unit(&["MB"], Masculine, "megabait", "megabaiți"),
    unit(&["KB", "kB"], Masculine, "kilobait", "kilobaiți"),
    unit(&["GHz"], Masculine, "gigahertz", "gigahertzi"),
    unit(&["MHz"], Masculine, "megahertz", "megahertzi"),
    unit(&["Hz"], Masculine, "hertz", "hertzi"),
    unit(&["kWh"], Masculine, "kilowatt oră", "kilowați oră"),
    unit(&["kW"], Masculine, "kilowatt", "kilowați"),
    unit(&["W"], Masculine, "watt", "wați"),
    unit(&["V"], Masculine, "volt", "volți"),
    unit(&["kcal"], Feminine, "kilocalorie", "kilocalorii"),
    unit(&["h"], Feminine, "oră", "ore"),
    unit(&["min", "min."], Neuter, "minut", "minute"),
    unit(&["ms"], Feminine, "milisecundă", "milisecunde"),
    unit(&["s", "sec", "sec."], Feminine, "secundă", "secunde"),
    money(&["lei", "leu", "RON", "Lei"], "leu", "lei", noun(Masculine, "ban", "bani")),
    money(&["MDL"], "leu moldovenesc", "lei moldovenești", noun(Masculine, "ban", "bani")),
    money(&["€", "EUR", "euro", "Euro"], "euro", "euro", noun(Masculine, "cent", "cenți")),
    money(&["$", "US$", "USD", "dolari"], "dolar", "dolari", noun(Masculine, "cent", "cenți")),
    Unit { signs: &["£", "GBP"], noun: noun(Feminine, "liră", "lire"), cents: Some(noun(Masculine, "penny", "pence")) },
    Unit { signs: &["₽", "RUB"], noun: noun(Feminine, "rublă", "ruble"), cents: Some(noun(Feminine, "copeică", "copeici")) },
    Unit { signs: &["₴", "UAH"], noun: noun(Feminine, "hrivnă", "hrivne"), cents: Some(noun(Feminine, "copeică", "copeici")) },
];

const SCALES: &[(&str, Scale)] = &[
    ("mii de", Scale::Thousand),
    ("mii", Scale::Thousand),
    ("k", Scale::Thousand),
    ("mil.", Scale::Million),
    ("mil", Scale::Million),
    ("mln", Scale::Million),
    ("milioane de", Scale::Million),
    ("milioane", Scale::Million),
    ("milion de", Scale::Million),
    ("milion", Scale::Million),
    ("mld.", Scale::Billion),
    ("mld", Scale::Billion),
    ("miliarde de", Scale::Billion),
    ("miliarde", Scale::Billion),
];

const SIGNS: &[(&str, &str)] = &[
    ("+", "plus"), ("=", "egal"), ("×", "ori"), ("÷", "împărțit la"), ("-", "minus"), ("~", "cam"), ("≈", "cam"),
    ("≥", "cel puțin"), ("≤", "cel mult"), (">", "peste"), ("<", "sub"), ("±", "plus minus"),
    ("#", "numărul"), ("№", "numărul"),
];

static RULES: LazyLock<Rules> = LazyLock::new(|| Rules::new('.', UNITS, SCALES, "punct", SIGNS));

const ONES: [&str; 20] = [
    "zero", "unu", "doi", "trei", "patru", "cinci", "șase", "șapte", "opt", "nouă", "zece", "unsprezece", "doisprezece",
    "treisprezece", "paisprezece", "cincisprezece", "șaisprezece", "șaptesprezece", "optsprezece", "nouăsprezece",
];
const TENS: [&str; 10] = ["", "", "douăzeci", "treizeci", "patruzeci", "cincizeci", "șaizeci", "șaptezeci", "optzeci", "nouăzeci"];
const MONTHS: [&str; 12] = [
    "ianuarie", "februarie", "martie", "aprilie", "mai", "iunie", "iulie", "august", "septembrie", "octombrie", "noiembrie", "decembrie",
];

const THOUSAND: Noun = noun(Feminine, "mie", "mii");
const MILLION: Noun = noun(Neuter, "milion", "milioane");
const BILLION: Noun = noun(Neuter, "miliard", "miliarde");

/// Standing alone, or in front of a plural: "unu", "două", "douăzeci și una".
fn cardinal(n: u64, gender: Gender) -> String {
    let feminine = gender != Masculine;
    let with_rest = |head: String, rest: u64| if rest == 0 { head } else { format!("{head} {}", cardinal(rest, gender)) };
    match n {
        1 if gender == Feminine => "una".into(),
        2 if feminine => "două".into(),
        12 if feminine => "douăsprezece".into(),
        0..=19 => ONES[n as usize].into(),
        20..=99 if n.is_multiple_of(10) => TENS[(n / 10) as usize].into(),
        20..=99 => format!("{} și {}", TENS[(n / 10) as usize], cardinal(n % 10, gender)),
        100..=199 => with_rest("o sută".into(), n % 100),
        200..=999 => with_rest(format!("{} sute", cardinal(n / 100, Feminine)), n % 100),
        1_000..=999_999 => with_rest(counted(n / 1_000, &THOUSAND), n % 1_000),
        1_000_000..=999_999_999 => with_rest(counted(n / 1_000_000, &MILLION), n % 1_000_000),
        _ => with_rest(counted(n / 1_000_000_000, &BILLION), n % 1_000_000_000),
    }
}

/// Whether "de" comes between the number and the noun.
fn takes_de(n: u64) -> bool {
    n >= 20 && (n.is_multiple_of(100) || n % 100 >= 20)
}

fn counted(n: u64, noun: &Noun) -> String {
    match n {
        1 if noun.gender == Feminine => format!("o {}", noun.forms[0]),
        1 => format!("un {}", noun.forms[0]),
        _ => format!("{} {}{}", cardinal(n, noun.gender), if takes_de(n) { "de " } else { "" }, noun.forms[1]),
    }
}

/// The part before the comma agrees with the noun: "două virgulă cinci ore".
fn decimal(n: u64, digits: &str, gender: Gender) -> String {
    format!("{} virgulă {}", cardinal(n, gender), after_mark(digits, |n| cardinal(n, Masculine)))
}

/// "al treilea", "a treia"
fn ordinal(n: u64, feminine: bool) -> String {
    let masculine = |n: u64| -> String {
        match n {
            1 => "unulea".into(),
            4 => "patrulea".into(),
            8 => "optulea".into(),
            9 => "nouălea".into(),
            100 => "o sutălea".into(),
            1000 => "o mielea".into(),
            // Ends in "e", or in another vowel that stays: treilea, cincilea, zecelea.
            _ => format!("{}lea", cardinal(n, Masculine)),
        }
    };
    match (n, feminine) {
        (1, false) => return "primul".into(),
        (1, true) => return "prima".into(),
        _ => {}
    }
    if !feminine {
        let (head, last) = if n > 20 && n < 100 && !n.is_multiple_of(10) { (n - n % 10, n % 10) } else { (0, n) };
        return if head > 0 { format!("al {} și {}", cardinal(head, Masculine), masculine(last)) } else { format!("al {}", masculine(last)) };
    }
    let word = cardinal(n, Feminine);
    let end = match n % 10 {
        _ if (11..=19).contains(&(n % 100)) || n.is_multiple_of(10) => match word.strip_suffix("zeci").or(word.strip_suffix("sute")) {
            Some(_) => format!("{word}a").replace("zecia", "zecea").replace("sutea", "suta"),
            None => format!("{}a", word),
        },
        1 => word,
        2 => word.replace("două", "doua"),
        3 => word + "a",
        4 => word.trim_end_matches('u').to_string() + "a",
        5 => word.trim_end_matches('i').to_string() + "ea",
        8 => word + "a",
        9 => word.replace("nouă", "noua"),
        _ => word + "a",
    };
    format!("a {end}")
}

/// Words that follow a number without being counted.
const NOT_COUNTED: &str = "și si sau la pe în in din cu e este sunt ori plus minus până pana a al ale pentru că ca nu dar iar am ai are \
    au era cam mai de se s-a să sa fi fost către spre fără după înainte ani-i dimineața seara noaptea ziua egal punct virgulă";

/// Whether `word` can be what a number before it counts.
fn counts(word: &str) -> bool {
    !word.is_empty() && !listed(NOT_COUNTED, word)
}

fn listed(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|w| w == word)
}

/// Feminine plurals in "-i", which looks masculine.
const FEMININE_PLURALS: &str = "zile ore luni săptămâni mii cărți nopți dimineți seri zi părți țări străzi mașini camere pisici bărci bănci fântâni \
    stații flori lecții mese scări inimi limbi insule vești rochii cutii familii pagini grădini ferestre roți uși chei linii poezii povești bucăți \
    felii căni linguri lingurițe porții pastile guri palme femei fete surori mătuși verișoare colege prietene ";

/// The gender of a word as it stands after this number.
fn gender_of(word: &str, n: u64) -> Gender {
    if n == 1 {
        return match word {
            "tată" | "popă" | "coleg" | "frate" | "câine" | "perete" | "munte" | "pește" | "sâmbure" | "nume" | "kilometru" => Masculine,
            "zi" | "carte" | "noapte" | "parte" | "floare" | "stea" | "cafea" => Feminine,
            _ if word.ends_with(['ă', 'a', 'e']) => Feminine,
            _ => Masculine,
        };
    }
    let feminine_i = ["ări", "eri", "iri", "ții", "sii", "uni", "ăți", "rii", "nii", "lii", "gini", "âni"];
    if word.ends_with(['e', 'ă']) || word.ends_with("uri") || listed(FEMININE_PLURALS, word)
        || (feminine_i.iter().any(|e| word.ends_with(e)) && !matches!(word, "oameni" | "români" | "copii" | "membrii" | "tineri" | "câini" | "miri" | "veri" | "feciori"))
    {
        Feminine
    } else {
        Masculine
    }
}

/// Plurals that are counted so often that a missing "de" is certainly missing.
const TAKES_DE: &str = "ani ore zile minute secunde luni săptămâni lei oameni persoane kilometri metri grade ori pași pagini euro copii kilograme";

/// A number in front of whatever word comes next.
fn in_front_of(n: u64, around: &Around) -> String {
    let mut next = around.next();
    let first = next.next().unwrap_or_default();
    let noun = if first == "de" { next.next().unwrap_or_default() } else { first.clone() };
    if !counts(&noun) {
        return cardinal(n, Masculine);
    }
    let gender = gender_of(&noun, n);
    match n {
        1 if gender == Feminine => "o".into(),
        1 => "un".into(),
        _ if takes_de(n) && first != "de" && listed(TAKES_DE, &first) && first != "ori" => format!("{} de", cardinal(n, gender)),
        _ => cardinal(n, gender),
    }
}

impl Romanian {
    fn number(&self, number: &Number, around: &Around) -> String {
        match &number.fraction {
            Some(digits) if is_version(around) => {
                format!("{} punct {}", cardinal(number.int, Masculine), after_mark(digits, |n| cardinal(n, Masculine)))
            }
            Some(digits) => {
                let word = around.next_word();
                let gender = if counts(&word) { gender_of(&word, 5) } else { Masculine };
                decimal(number.int, digits, gender)
            }
            None => in_front_of(number.int, around),
        }
    }

    fn with_noun(&self, number: &Number, noun: &Noun) -> String {
        match &number.fraction {
            None => counted(number.int, noun),
            Some(digits) => {
                let de = digits.len() <= 3 && !digits.starts_with('0') && digits.parse().is_ok_and(takes_de);
                format!("{} {}{}", decimal(number.int, digits, noun.gender), if de { "de " } else { "" }, noun.forms[1])
            }
        }
    }

    fn with_unit(&self, number: &Number, scale: Option<Scale>, unit: Option<&Unit>, around: &Around) -> String {
        if let Some(scale) = scale {
            let noun = match scale {
                Scale::Thousand => &THOUSAND,
                Scale::Million => &MILLION,
                Scale::Billion => &BILLION,
            };
            let of = match unit {
                Some(unit) => format!(" de {}", unit.noun.forms[1]),
                // "5 mil. locuitori"
                None if around.next().next().is_some_and(|w| counts(&w) && w.ends_with(['i', 'e'])) => " de".into(),
                None => String::new(),
            };
            return self.with_noun(number, noun) + &of;
        }
        let Some(unit) = unit else { return self.number(number, around) };
        if unit.signs == ["%"] {
            let n = match &number.fraction {
                None => cardinal(number.int, Masculine),
                Some(digits) => decimal(number.int, digits, Masculine),
            };
            return format!("{n} la sută");
        }
        if let (Some(digits), Some(cents)) = (number.fraction.as_deref().filter(|d| d.len() == 2), &unit.cents) {
            let (whole, cents) = (counted(number.int, &unit.noun), (digits.parse().unwrap_or(0), cents));
            return match (number.int, cents) {
                (_, (0, _)) => whole,
                (0, (c, noun)) => counted(c, noun),
                (_, (c, noun)) => format!("{whole} și {}", counted(c, noun)),
            };
        }
        self.with_noun(number, &unit.noun)
    }
}

/// After "versiunea" or the name of a program.
fn is_version(around: &Around) -> bool {
    matches!(around.previous().as_str(), "versiunea" | "versiune" | "v" | "python" | "llama" | "gpt" | "gpt-" | "android" | "ios" | "gemma" | "claude" | "qwen")
}

fn day(n: u64) -> String {
    if n == 1 { "întâi".into() } else { cardinal(n, Masculine) }
}

impl Reader for Romanian {
    fn rules(&self) -> &'static Rules {
        &RULES
    }

    fn first(&self, text: String) -> String {
        // The model knows only the letters with a comma below.
        let text: String = text
            .chars()
            .map(|c| match c {
                'ş' => 'ș',
                'Ş' => 'Ș',
                'ţ' => 'ț',
                'Ţ' => 'Ț',
                c => c,
            })
            .collect();
        static DATE: LazyLock<Regex> = LazyLock::new(|| {
            regex(r"(?i)\b(\d{1,2})(?: ?- ?(\d{1,2}))? (ianuarie|februarie|martie|aprilie|mai|iunie|iulie|august|septembrie|octombrie|noiembrie|decembrie|(?:ian|feb|mart|apr|iun|iul|aug|sept|oct|nov|dec)\b\.?)(?: (\d{4})\b)?")
        });
        let text = rewrite(&text, &DATE, |found, _| {
            let valid = |d: &str| d.parse::<u64>().ok().filter(|d| (1..=31).contains(d));
            let name = found[3].to_lowercase();
            let month = MONTHS.iter().find(|m| m.starts_with(name.trim_end_matches('.')))?;
            let to = match found.get(2) {
                Some(d) => format!(" până la {}", day(valid(d.as_str())?)),
                None => String::new(),
            };
            let year = match found.get(4) {
                Some(y) => format!(" {}", cardinal(y.as_str().parse().ok()?, Masculine)),
                None => String::new(),
            };
            Some(format!("{}{to} {month}{year}", day(valid(&found[1])?)))
        });
        let text = rewrite(&text, pattern!(r"\b[Ss]ec\. ?((?:al )?[IVXLC]+\b)"), |found, _| Some(format!("secolul {}", &found[1])));
        // "al 3-lea", "a 2-a", "clasa a V-a", "secolul al XXI-lea"
        let text = rewrite(&text, pattern!(r"(?:\b(al|a|Al|A) )?(\d{1,4}|[IVXLC]+)-(lea|a)\b"), |found, _| {
            let n = found[2].parse().ok().or_else(|| roman(&found[2]))?;
            let words = ordinal(n, &found[3] == "a");
            let bare = words.trim_start_matches("al ").trim_start_matches("a ");
            Some(match found.get(1) {
                Some(article) if n > 1 => format!("{} {bare}", article.as_str()),
                _ if n == 1 => words,
                _ => bare.to_string(),
            })
        });
        let text = rewrite(&text, pattern!(r"\b(secolul|secolului|Secolul) ([IVXLC]+)\b"), |found, _| {
            Some(format!("{} {}", &found[1], cardinal(roman(&found[2])?, Masculine)))
        });
        // "anii '90"
        let text = rewrite(&text, pattern!(r"['’](\d{2})\b"), |found, _| Some(cardinal(found[1].parse().ok()?, Masculine)));
        let text = rewrite(&text, pattern!(r"(?i)\b(nr|art|pag|ap|bl|et|sc|cap|vol)(?:\. ?| )"), |found, around| {
            if !around.after.starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
            let word = match found[1].to_lowercase().as_str() {
                "nr" => "numărul",
                "art" => "articolul",
                "pag" => "pagina",
                "ap" => "apartamentul",
                "bl" => "blocul",
                "et" => "etajul",
                "sc" => "scara",
                "cap" => "capitolul",
                _ => "volumul",
            };
            Some(format!("{word} "))
        });
        // "ora 19.30"
        rewrite(&text, pattern!(r"\b(ora|orele|Ora) (\d{1,2})\.(\d{2})\b"), |found, _| Some(format!("{} {}:{}", &found[1], &found[2], &found[3])))
    }

    fn date(&self, date: Date, _: &Around) -> String {
        let year = date.year.map_or(String::new(), |y| format!(" {}", cardinal(y, Masculine)));
        format!("{} {}{year}", day(date.day), MONTHS[date.month - 1])
    }

    fn time(&self, hour: u64, minute: u64, around: &Around) -> String {
        let hours = match hour {
            1 | 21 => cardinal(hour, Masculine),
            _ => cardinal(hour, Feminine),
        };
        let previous = around.previous();
        match minute {
            // "la nouăsprezece" could be a number of anything.
            0 if !matches!(previous.as_str(), "ora" | "orele" | "și") => format!("ora {hours}"),
            0 => hours,
            1 => format!("{hours} și un minut"),
            2 => format!("{hours} și două minute"),
            _ => format!("{hours} și {}", cardinal(minute, Feminine)),
        }
    }

    fn time_range(&self, from: &str, to: &str, _: &Around) -> String {
        format!("{from} până la {to}")
    }

    fn cardinal(&self, n: u64) -> String {
        cardinal(n, Masculine)
    }

    fn fraction(&self, part: u64, whole: u64) -> Option<String> {
        Some(match (part, whole) {
            (1, 2) => "o jumătate".into(),
            (1, 3) => "o treime".into(),
            (2, 3) => "două treimi".into(),
            (1, 4) => "un sfert".into(),
            (3, 4) => "trei sferturi".into(),
            _ => format!("{} din {}", cardinal(part, Masculine), cardinal(whole, Masculine)),
        })
    }

    fn quantity(&self, q: &Quantity, around: &Around) -> String {
        let mut out = self.with_unit(&q.number, q.scale, q.unit, around);
        if let Some(from) = &q.from {
            // "3-1" is a score.
            let score = q.unit.is_none() && q.scale.is_none() && from.int >= q.number.int;
            // The first one agrees with the noun too: "două până la trei ore".
            let gender = match (q.unit, around.next_word()) {
                (Some(unit), _) => unit.noun.gender,
                (None, word) if !score && counts(&word) => gender_of(&word, 5),
                _ => Masculine,
            };
            let first = match from.whole() {
                Some(n) => cardinal(n, gender),
                None => decimal(from.int, from.fraction.as_deref().unwrap_or("0"), gender),
            };
            out = format!("{first} {} {out}", if score { "la" } else { "până la" });
        }
        if q.negative { format!("minus {out}") } else { out }
    }

    fn last(&self, text: String) -> String {
        static ABBREVIATIONS: LazyLock<Abbreviations> = LazyLock::new(|| Abbreviations::new(&[
            ("dl.", "domnul", true),
            ("d-l", "domnul", true),
            ("dl", "domnul", true),
            ("d-lui", "domnului", true),
            ("dna.", "doamna", true),
            ("d-na", "doamna", true),
            ("dna", "doamna", true),
            ("d-ra", "domnișoara", true),
            ("dra.", "domnișoara", true),
            ("dvs.", "dumneavoastră", false),
            ("dvs", "dumneavoastră", false),
            ("dr.", "doctor", true),
            ("prof.", "profesor", true),
            ("ing.", "inginer", true),
            ("str.", "strada", true),
            ("bd.", "bulevardul", true),
            ("b-dul", "bulevardul", true),
            ("nr.", "numărul", true),
            ("pag.", "pagina", true),
            ("tel.", "telefon", true),
            ("jud.", "județul", true),
            ("min.", "minute", false),
            ("max.", "maxim", true),
            ("aprox.", "aproximativ", true),
            ("cca.", "circa", true),
            ("cca", "circa", true),
            ("etc.", "etcetera", false),
            ("etc", "etcetera", false),
            ("ș.a.m.d.", "și așa mai departe", false),
            ("ș.a.", "și altele", false),
            ("de ex.", "de exemplu", true),
            ("ex.", "exemplu", true),
            ("p. ex.", "de exemplu", true),
            ("vs.", "versus", true),
            ("a.c.", "anul curent", false),
            ("î.Hr.", "înainte de Hristos", false),
            ("d.Hr.", "după Hristos", false),
            ("sf.", "sfântul", true),
        ]));
        let text = ABBREVIATIONS.write_out(&text);
        let text = text.replace('&', " și ").replace("și/sau", "și sau").replace('%', " la sută").replace('°', " grade ");
        respell(&text, RESPELLED)
    }
}

/// Words that the model reads by the wrong rule. Checked with the recogniser.
const RESPELLED: &[(&str, &str)] = &[
    ("chef", "kef"),
    ("cheful", "keful"),
    ("chefuri", "kefuri"),
    ("chefului", "kefului"),
    ("gheață", "ghiață"),
    ("gheața", "ghiața"),
];
