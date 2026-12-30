//! How Russian reads numbers, dates and abbreviations.
//!
//! Numbers are declined like nouns, and decide the form of the noun after them. The case is
//! taken from where it is certain: the word before ("до 5 километров") or the ending of the
//! noun after ("в 5 городах"). Otherwise it is the nominative, which is always understood.

use std::sync::LazyLock;

use regex::Regex;

use super::Gender::{self, *};
use super::{pattern, regex, rewrite, roman, Abbreviations, Around, Date, Noun, Number, Quantity, Reader, Rules, Scale, Unit};

pub struct Russian;

/// The accusative is like the nominative, apart from "одну".
#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Nominative,
    Genitive,
    Dative,
    Instrumental,
    Prepositional,
}

use Case::*;

/// The noun for one, for two to four, for five and more, and the dative plural.
const fn noun(gender: Gender, forms: [&'static str; 4]) -> Noun {
    Noun { gender, forms }
}

const fn unit(signs: &'static [&'static str], gender: Gender, forms: [&'static str; 4]) -> Unit {
    Unit { signs, noun: noun(gender, forms), cents: None }
}

const fn money(signs: &'static [&'static str], gender: Gender, forms: [&'static str; 4], cent: Noun) -> Unit {
    Unit { signs, noun: noun(gender, forms), cents: Some(cent) }
}

const CENT: Noun = noun(Masculine, ["цент", "цента", "центов", "центам"]);
const KOPECK: Noun = noun(Feminine, ["копейка", "копейки", "копеек", "копейкам"]);
const PER_HOUR: [&str; 4] = ["километр в час", "километра в час", "километров в час", "километрам в час"];

const UNITS: &[Unit] = &[
    unit(&["км/ч", "km/h"], Masculine, PER_HOUR),
    unit(&["м/с", "m/s"], Masculine, ["метр в секунду", "метра в секунду", "метров в секунду", "метрам в секунду"]),
    unit(&["км²", "кв. км"], Masculine, ["квадратный километр", "квадратных километра", "квадратных километров", "квадратным километрам"]),
    unit(&["м²", "м2", "кв. м"], Masculine, ["квадратный метр", "квадратных метра", "квадратных метров", "квадратным метрам"]),
    unit(&["м³", "м3"], Masculine, ["кубический метр", "кубических метра", "кубических метров", "кубическим метрам"]),
    unit(&["км", "km"], Masculine, ["километр", "километра", "километров", "километрам"]),
    unit(&["см", "cm"], Masculine, ["сантиметр", "сантиметра", "сантиметров", "сантиметрам"]),
    unit(&["мм", "mm"], Masculine, ["миллиметр", "миллиметра", "миллиметров", "миллиметрам"]),
    unit(&["м", "m"], Masculine, ["метр", "метра", "метров", "метрам"]),
    unit(&["кг", "kg"], Masculine, ["килограмм", "килограмма", "килограммов", "килограммам"]),
    unit(&["мг", "mg"], Masculine, ["миллиграмм", "миллиграмма", "миллиграммов", "миллиграммам"]),
    unit(&["г", "гр", "гр.", "g"], Masculine, ["грамм", "грамма", "граммов", "граммам"]),
    unit(&["мл", "ml"], Masculine, ["миллилитр", "миллилитра", "миллилитров", "миллилитрам"]),
    unit(&["л", "l"], Masculine, ["литр", "литра", "литров", "литрам"]),
    unit(&["°C", "° C", "ºC", "℃", "°С", "° С"], Masculine, ["градус Цельсия", "градуса Цельсия", "градусов Цельсия", "градусам Цельсия"]),
    unit(&["°F", "℉"], Masculine, ["градус Фаренгейта", "градуса Фаренгейта", "градусов Фаренгейта", "градусам Фаренгейта"]),
    unit(&["°"], Masculine, ["градус", "градуса", "градусов", "градусам"]),
    unit(&["%"], Masculine, ["процент", "процента", "процентов", "процентам"]),
    unit(&["ТБ", "TB", "Тб"], Masculine, ["терабайт", "терабайта", "терабайт", "терабайтам"]),
    unit(&["ГБ", "GB", "Гб"], Masculine, ["гигабайт", "гигабайта", "гигабайт", "гигабайтам"]),
    unit(&["МБ", "MB", "Мб"], Masculine, ["мегабайт", "мегабайта", "мегабайт", "мегабайтам"]),
    unit(&["КБ", "KB", "Кб"], Masculine, ["килобайт", "килобайта", "килобайт", "килобайтам"]),
    unit(&["ГГц", "GHz"], Masculine, ["гигагерц", "гигагерца", "гигагерц", "гигагерцам"]),
    unit(&["МГц", "MHz"], Masculine, ["мегагерц", "мегагерца", "мегагерц", "мегагерцам"]),
    unit(&["Гц", "Hz"], Masculine, ["герц", "герца", "герц", "герцам"]),
    unit(&["кВт·ч", "кВтч"], Masculine, ["киловатт-час", "киловатт-часа", "киловатт-часов", "киловатт-часам"]),
    unit(&["кВт", "kW"], Masculine, ["киловатт", "киловатта", "киловатт", "киловаттам"]),
    unit(&["Вт", "W"], Masculine, ["ватт", "ватта", "ватт", "ваттам"]),
    unit(&["В"], Masculine, ["вольт", "вольта", "вольт", "вольтам"]),
    unit(&["ккал"], Feminine, ["килокалория", "килокалории", "килокалорий", "килокалориям"]),
    unit(&["ч", "ч."], Masculine, ["час", "часа", "часов", "часам"]),
    unit(&["мин", "мин.", "min"], Feminine, ["минута", "минуты", "минут", "минутам"]),
    unit(&["мс"], Feminine, ["миллисекунда", "миллисекунды", "миллисекунд", "миллисекундам"]),
    unit(&["сек", "сек."], Feminine, ["секунда", "секунды", "секунд", "секундам"]),
    unit(&["чел.", "чел"], Masculine, ["человек", "человека", "человек", "людям"]),
    unit(&["шт.", "шт"], Feminine, ["штука", "штуки", "штук", "штукам"]),
    money(&["₽", "руб.", "руб", "р.", "RUB"], Masculine, ["рубль", "рубля", "рублей", "рублям"], KOPECK),
    unit(&["коп.", "коп"], Feminine, KOPECK.forms),
    money(&["$", "US$", "USD"], Masculine, ["доллар", "доллара", "долларов", "долларам"], CENT),
    money(&["€", "EUR"], Neuter, ["евро", "евро", "евро", "евро"], CENT),
    money(&["£", "GBP"], Masculine, ["фунт", "фунта", "фунтов", "фунтам"], noun(Masculine, ["пенс", "пенса", "пенсов", "пенсам"])),
    money(&["RON"], Masculine, ["румынский лей", "румынских лея", "румынских леев", "румынским леям"], noun(Masculine, ["бан", "бана", "банов", "банам"])),
    money(&["MDL"], Masculine, ["молдавский лей", "молдавских лея", "молдавских леев", "молдавским леям"], noun(Masculine, ["бан", "бана", "банов", "банам"])),
    money(&["₴", "UAH", "грн", "грн."], Feminine, ["гривна", "гривны", "гривен", "гривнам"], KOPECK),
];

const SCALES: &[(&str, Scale)] = &[
    ("тыс.", Scale::Thousand),
    ("тыс", Scale::Thousand),
    ("млн.", Scale::Million),
    ("млн", Scale::Million),
    ("млрд.", Scale::Billion),
    ("млрд", Scale::Billion),
];

const SIGNS: &[(&str, &str)] = &[
    ("+", "плюс"), ("=", "равно"), ("×", "на"), ("÷", "разделить на"), ("-", "минус"), ("~", "примерно"), ("≈", "примерно"),
    ("≥", "не меньше"), ("≤", "не больше"), (">", "больше"), ("<", "меньше"), ("±", "плюс-минус"),
    ("#", "номер"), ("№", "номер"),
];

static RULES: LazyLock<Rules> = LazyLock::new(|| Rules::new(' ', UNITS, SCALES, "точка", SIGNS));

const THOUSAND: Noun = noun(Feminine, ["тысяча", "тысячи", "тысяч", "тысячам"]);
const MILLION: Noun = noun(Masculine, ["миллион", "миллиона", "миллионов", "миллионам"]);
const BILLION: Noun = noun(Masculine, ["миллиард", "миллиарда", "миллиардов", "миллиардам"]);

/// In the order of [`Case`].
const FROM_FIVE: [[&str; 5]; 16] = [
    ["пять", "пяти", "пяти", "пятью", "пяти"],
    ["шесть", "шести", "шести", "шестью", "шести"],
    ["семь", "семи", "семи", "семью", "семи"],
    ["восемь", "восьми", "восьми", "восемью", "восьми"],
    ["девять", "девяти", "девяти", "девятью", "девяти"],
    ["десять", "десяти", "десяти", "десятью", "десяти"],
    ["одиннадцать", "одиннадцати", "одиннадцати", "одиннадцатью", "одиннадцати"],
    ["двенадцать", "двенадцати", "двенадцати", "двенадцатью", "двенадцати"],
    ["тринадцать", "тринадцати", "тринадцати", "тринадцатью", "тринадцати"],
    ["четырнадцать", "четырнадцати", "четырнадцати", "четырнадцатью", "четырнадцати"],
    ["пятнадцать", "пятнадцати", "пятнадцати", "пятнадцатью", "пятнадцати"],
    ["шестнадцать", "шестнадцати", "шестнадцати", "шестнадцатью", "шестнадцати"],
    ["семнадцать", "семнадцати", "семнадцати", "семнадцатью", "семнадцати"],
    ["восемнадцать", "восемнадцати", "восемнадцати", "восемнадцатью", "восемнадцати"],
    ["девятнадцать", "девятнадцати", "девятнадцати", "девятнадцатью", "девятнадцати"],
    ["двадцать", "двадцати", "двадцати", "двадцатью", "двадцати"],
];
const TENS: [[&str; 5]; 7] = [
    ["тридцать", "тридцати", "тридцати", "тридцатью", "тридцати"],
    ["сорок", "сорока", "сорока", "сорока", "сорока"],
    ["пятьдесят", "пятидесяти", "пятидесяти", "пятьюдесятью", "пятидесяти"],
    ["шестьдесят", "шестидесяти", "шестидесяти", "шестьюдесятью", "шестидесяти"],
    ["семьдесят", "семидесяти", "семидесяти", "семьюдесятью", "семидесяти"],
    ["восемьдесят", "восьмидесяти", "восьмидесяти", "восемьюдесятью", "восьмидесяти"],
    ["девяносто", "девяноста", "девяноста", "девяноста", "девяноста"],
];
const HUNDREDS: [[&str; 5]; 9] = [
    ["сто", "ста", "ста", "ста", "ста"],
    ["двести", "двухсот", "двумстам", "двумястами", "двухстах"],
    ["триста", "трёхсот", "трёмстам", "тремястами", "трёхстах"],
    ["четыреста", "четырёхсот", "четырёмстам", "четырьмястами", "четырёхстах"],
    ["пятьсот", "пятисот", "пятистам", "пятьюстами", "пятистах"],
    ["шестьсот", "шестисот", "шестистам", "шестьюстами", "шестистах"],
    ["семьсот", "семисот", "семистам", "семьюстами", "семистах"],
    ["восемьсот", "восьмисот", "восьмистам", "восемьюстами", "восьмистах"],
    ["девятьсот", "девятисот", "девятистам", "девятьюстами", "девятистах"],
];
const MONTHS: [&str; 12] = [
    "января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря",
];

fn small(n: u64, gender: Gender, case: Case) -> &'static str {
    let c = case as usize;
    match n {
        0 => ["ноль", "ноля", "нолю", "нолём", "ноле"][c],
        1 => match gender {
            Masculine => ["один", "одного", "одному", "одним", "одном"][c],
            Feminine => ["одна", "одной", "одной", "одной", "одной"][c],
            Neuter => ["одно", "одного", "одному", "одним", "одном"][c],
        },
        2 if case == Nominative && gender == Feminine => "две",
        2 => ["два", "двух", "двум", "двумя", "двух"][c],
        3 => ["три", "трёх", "трём", "тремя", "трёх"][c],
        4 => ["четыре", "четырёх", "четырём", "четырьмя", "четырёх"][c],
        _ => FROM_FIVE[(n - 5) as usize][c],
    }
}

fn cardinal(n: u64, gender: Gender, case: Case) -> String {
    let with_rest = |head: String, rest: u64| if rest == 0 { head } else { format!("{head} {}", cardinal(rest, gender, case)) };
    let many = |size: u64, noun: &Noun| {
        let count = n / size;
        // "тысяча рублей", not "одна тысяча рублей". But "из одной
        // тысячи двухсот": without "одной" the model often swallows what follows, with it less.
        let head = if count == 1 && (case != Genitive || n == size) { form(1, noun, case) } else { counted(count, noun, case) };
        with_rest(head, n % size)
    };
    match n {
        0..=20 => small(n, gender, case).into(),
        21..=99 => with_rest(if n < 30 { small(20, gender, case) } else { TENS[(n / 10 - 3) as usize][case as usize] }.into(), n % 10),
        100..=999 => with_rest(HUNDREDS[(n / 100 - 1) as usize][case as usize].into(), n % 100),
        1_000..=999_999 => many(1_000, &THOUSAND),
        1_000_000..=999_999_999 => many(1_000_000, &MILLION),
        _ => many(1_000_000_000, &BILLION),
    }
}

/// Which form a noun takes after a number: that for one, for two to four, or for more.
fn plural(n: u64) -> usize {
    match (n % 10, n % 100) {
        (_, 11..=14) => 2,
        (1, _) => 0,
        (2..=4, _) => 1,
        _ => 2,
    }
}

fn form(n: u64, noun: &Noun, case: Case) -> String {
    let [one, few, many, dative] = noun.forms;
    match (case, plural(n)) {
        (Nominative, p) => [one, few, many][p].into(),
        (Genitive, 0) => few.into(),
        (Genitive, _) => many.into(),
        // The singular of these is rare enough to be left as it is.
        (_, 0) => one.into(),
        (Dative, _) => dative.into(),
        (Instrumental, _) => last_letter(dative, "ми"),
        (Prepositional, _) => last_letter(dative, "х"),
    }
}

/// From the dative plural: "километрам" to "километрами" and "километрах". What follows the
/// noun ("в час") stays.
fn last_letter(dative: &str, ending: &str) -> String {
    let (word, rest) = match dative.find(" в ") {
        Some(at) => dative.split_at(at),
        None => (dative, ""),
    };
    word.strip_suffix('м').map_or(dative.to_string(), |stem| format!("{stem}{ending}{rest}"))
}

fn counted(n: u64, noun: &Noun, case: Case) -> String {
    format!("{} {}", cardinal(n, noun.gender, case), form(n, noun, case))
}

/// "три с половиной", "две целых пять сотых". With a noun, it goes into the genitive singular.
fn decimal(n: u64, digits: &str, noun: Option<&Noun>) -> String {
    let after = noun.map_or(String::new(), |noun| format!(" {}", noun.forms[1]));
    let feminine = noun.is_some_and(|n| n.gender == Feminine);
    let kind = noun.map_or(Masculine, |n| n.gender);
    let digits = if digits.len() > 1 { digits.trim_end_matches('0') } else { digits };
    match (n, digits) {
        (_, "" | "0") => return noun.map_or_else(|| cardinal(n, Masculine, Nominative), |noun| counted(n, noun, Nominative)),
        (1, "5") => return format!("{}{after}", if feminine { "полторы" } else { "полтора" }),
        (1.., "5") => return format!("{} с половиной{after}", cardinal(n, kind, Nominative)),
        _ => {}
    }
    let parts = digits.parse::<u64>().ok().filter(|_| digits.len() <= 3);
    let Some(parts) = parts else {
        let each: Vec<String> = digits.chars().filter_map(|c| c.to_digit(10)).map(|d| cardinal(d.into(), Masculine, Nominative)).collect();
        return format!("{} запятая {}{after}", cardinal(n, Masculine, Nominative), each.join(" "));
    };
    let name = [("десятая", "десятых"), ("сотая", "сотых"), ("тысячная", "тысячных")][digits.len() - 1];
    let one = |n: u64| plural(n) == 0;
    format!(
        "{} {} {} {}{after}",
        cardinal(n, Feminine, Nominative),
        if one(n) { "целая" } else { "целых" },
        cardinal(parts, Feminine, Nominative),
        if one(parts) { name.0 } else { name.1 },
    )
}

// ── Ordinals ─────────────────────────────────────────────────────────────────

/// Endings of an ordinal, for "перв-", "втор-" and "трет-".
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    Masculine,
    Feminine,
    Neuter,
    Plural,
    Genitive,
    /// Every other case of the feminine is the same.
    OfFeminine,
    FeminineAccusative,
    Dative,
    Instrumental,
    Prepositional,
    OfPlural,
    DativePlural,
}

/// The last word declined, the ones before it as they are: "две тысячи двадцать шестого".
fn ordinal(n: u64, ending: Ending) -> String {
    let (head, last) = match n {
        0 => return "нулевой".into(),
        _ if n.is_multiple_of(1_000_000) => (0, n),
        _ if n.is_multiple_of(1_000) => (n - n % 1_000_000, n % 1_000_000),
        _ if n.is_multiple_of(100) => (n - n % 1_000, n % 1_000),
        _ if n % 100 <= 20 => (n - n % 100, n % 100),
        _ if n.is_multiple_of(10) => (n - n % 100, n % 100),
        _ => (n - n % 10, n % 10),
    };
    // Joined to one word: "двухтысячный".
    let joined = |k: u64, end: &str| match k {
        1 => end.to_string(),
        _ => cardinal(k, Masculine, Genitive).replace(' ', "").replace("ста", "сто").replace("девяноста", "девяносто") + end,
    };
    let (stem, stressed) = match last {
        1 => ("перв".into(), false),
        2 => ("втор".into(), true),
        3 => ("трет".into(), false),
        4 => ("четвёрт".into(), false),
        6 => ("шест".into(), true),
        7 => ("седьм".into(), true),
        8 => ("восьм".into(), true),
        40 => ("сороков".into(), true),
        90 => ("девяност".into(), false),
        5..=20 | 30 => (cardinal(last, Masculine, Nominative).trim_end_matches('ь').to_string(), false),
        50..=80 => (cardinal(last, Masculine, Genitive).trim_end_matches('и').to_string(), false),
        100 => ("сот".into(), false),
        200..=900 => (cardinal(last, Masculine, Genitive), false),
        1_000..=999_999 => (joined(last / 1_000, "тысячн"), false),
        _ => (joined(last / 1_000_000, "миллионн"), false),
    };
    let ends = if last == 3 {
        ["ий", "ья", "ье", "ьи", "ьего", "ьей", "ью", "ьему", "ьим", "ьем", "ьих", "ьим"]
    } else {
        [if stressed { "ой" } else { "ый" }, "ая", "ое", "ые", "ого", "ой", "ую", "ому", "ым", "ом", "ых", "ым"]
    };
    let word = format!("{stem}{}", ends[ending as usize]);
    if head == 0 { word } else { format!("{} {word}", cardinal(head, Masculine, Nominative)) }
}

fn year_of(n: u64) -> String {
    format!("{} года", ordinal(n, Ending::Genitive))
}

// ── Reading the context ──────────────────────────────────────────────────────

fn listed(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|w| w == word)
}

/// These ask for the genitive.
const OF: &str = "до от около более менее больше меньше свыше без из после порядка для кроме ближе дольше старше младше выше ниже";

/// Words that follow a number without being counted.
const NOT_COUNTED: &str = "и а но в во на с со до от по к ко за из у о об при для или либо не ни что чтобы как то это же бы ли уже ещё еще мы вы он она они оно я ты \
    там сам нам вам вот если потом раз тоже также только плюс минус равно на утра вечера дня ночи";

/// Feminine nouns that end in "ь", in the nominative.
const FEMININE: &str = "ночь дочь вещь часть область степень роль мысль жизнь площадь кровать тетрадь очередь речь помощь запись церковь соль \
    цель осень модель новость возможность";

/// The noun that is counted: the first word that is not an adjective.
fn counted_word(around: &Around) -> Option<String> {
    let mut words = around.next().take(3);
    let first = words.next().filter(|w| !listed(NOT_COUNTED, w))?;
    let adjective = |w: &str| w.chars().count() > 3 && ["ых", "их", "ые", "ие", "ый", "ий", "ая", "ую"].iter().any(|e| w.ends_with(e));
    if !adjective(&first) {
        return Some(first);
    }
    words.find(|w| !adjective(w)).filter(|w| !listed(NOT_COUNTED, w)).or(Some(first))
}

fn case_from(around: &Around, noun: Option<&str>) -> Case {
    let previous = around.previous();
    if let Some(noun) = noun.filter(|n| n.chars().count() >= 4) {
        for (ending, case) in [("ами", Instrumental), ("ями", Instrumental), ("ьми", Instrumental), ("ам", Dative), ("ям", Dative), ("ах", Prepositional), ("ях", Prepositional)] {
            if noun.ends_with(ending) {
                return case;
            }
        }
    }
    let next = around.next_word();
    match previous.as_str() {
        "к" | "ко" => Dative,
        // "с 9 до 18", "с 5 утра": from a time.
        "с" | "со" if matches!(next.as_str(), "до" | "утра" | "вечера" | "дня" | "ночи" | "часов" | "по") => Genitive,
        p if listed(OF, p) => Genitive,
        _ => Nominative,
    }
}

/// A number in front of whatever word comes next.
fn in_front_of(n: u64, around: &Around) -> String {
    let noun = counted_word(around);
    let case = case_from(around, noun.as_deref());
    let Some(noun) = noun else { return cardinal(n, Masculine, case) };
    let ends = |endings: &[&str]| endings.iter().any(|e| noun.ends_with(e));
    match plural(n) {
        0 if n % 10 == 1 => {
            if case == Nominative && ends(&["у", "ю"]) {
                // "одну минуту"
                let words = cardinal(n, Feminine, Nominative);
                return words.strip_suffix("одна").map_or(words.clone(), |head| format!("{head}одну"));
            }
            let gender = if ends(&["а", "я", "сть"]) || listed(FEMININE, &noun) || (ends(&["ы", "и", "ой", "ей"]) && case != Nominative) {
                Feminine
            } else if ends(&["о", "е"]) {
                Neuter
            } else {
                Masculine
            };
            cardinal(n, gender, case)
        }
        // After two to four the noun is in the genitive singular: "минуты", but "часа".
        1 if ends(&["ы", "и"]) => cardinal(n, Feminine, case),
        _ => cardinal(n, Masculine, case),
    }
}

impl Russian {
    fn number(&self, number: &Number, around: &Around) -> String {
        match &number.fraction {
            Some(digits) if is_version(around) => {
                let zeros = "ноль ".repeat(digits.len() - digits.trim_start_matches('0').len());
                let rest = digits.trim_start_matches('0').parse().ok().map_or(String::new(), |n| cardinal(n, Masculine, Nominative));
                format!("{} точка {zeros}{rest}", cardinal(number.int, Masculine, Nominative)).trim_end().to_string()
            }
            Some(digits) => {
                let feminine = counted_word(around).is_some_and(|w| w.ends_with(['ы', 'и']));
                let words = decimal(number.int, digits, None);
                match words.as_str() {
                    "полтора" if feminine => "полторы".into(),
                    "два с половиной" if feminine => "две с половиной".into(),
                    _ => words,
                }
            }
            None => in_front_of(number.int, around),
        }
    }

    fn with_noun(&self, number: &Number, noun: &Noun, case: Case) -> String {
        match &number.fraction {
            None => counted(number.int, noun, case),
            Some(digits) => decimal(number.int, digits, Some(noun)),
        }
    }

    fn with_unit(&self, number: &Number, scale: Option<Scale>, unit: Option<&Unit>, around: &Around) -> String {
        let after = around.next_word();
        let case = match around.previous().as_str() {
            "в" | "во" if unit.is_some() && after == "от" => Prepositional,
            _ if unit.is_none() && scale.is_none() => Nominative,
            "к" | "ко" => Dative,
            p if listed(OF, p) => Genitive,
            _ => Nominative,
        };
        if let Some(scale) = scale {
            let noun = match scale {
                Scale::Thousand => &THOUSAND,
                Scale::Million => &MILLION,
                Scale::Billion => &BILLION,
            };
            let of = unit.map_or(String::new(), |u| format!(" {}", u.noun.forms[2]));
            let count = if number.whole() == Some(1) { form(1, noun, case) } else { self.with_noun(number, noun, case) };
            return count + &of;
        }
        let Some(unit) = unit else { return self.number(number, around) };
        if let (Some(digits), Some(cents)) = (number.fraction.as_deref().filter(|d| d.len() == 2), &unit.cents) {
            let whole = counted(number.int, &unit.noun, case);
            return match (number.int, digits.parse().unwrap_or(0)) {
                (_, 0) => whole,
                (0, c) => counted(c, cents, case),
                (_, c) => format!("{whole} {}", counted(c, cents, case)),
            };
        }
        self.with_noun(number, &unit.noun, case)
    }
}

/// After "версия" or the name of a program.
fn is_version(around: &Around) -> bool {
    matches!(around.previous().as_str(), "версия" | "версии" | "версию" | "v" | "python" | "llama" | "gpt" | "gpt-" | "android" | "ios" | "gemma" | "claude" | "qwen")
}

/// The day of a date. Mostly it tells when something is: "приду 5 мая" (пятого).
fn day(n: u64, around: &Around) -> String {
    let previous = around.previous();
    let ending = match previous.as_str() {
        "сегодня" | "завтра" | "вчера" | "послезавтра" | "это" | "по" | "на" | "было" | "будет" => Ending::Neuter,
        "к" | "ко" => Ending::Dative,
        _ if around.before.trim().is_empty() && around.after.trim_start().starts_with(['—', '–']) => Ending::Neuter,
        _ => Ending::Genitive,
    };
    ordinal(n, ending)
}

impl Reader for Russian {
    fn rules(&self) -> &'static Rules {
        &RULES
    }

    fn first(&self, text: String) -> String {
        static DATE: LazyLock<Regex> = LazyLock::new(|| {
            regex(r"(?i)\b(\d{1,2})(?:-?(?:го|е|му))?(?: ?- ?(\d{1,2})(?:-?(?:го|е))?)? (января|февраля|марта|апреля|мая|июня|июля|августа|сентября|октября|ноября|декабря|(?:янв|фев|февр|апр|авг|сент|сен|окт|нояб|ноя|дек)\b\.?)(?: (\d{4})\b(?: ?(?:года|г\.|г\b))?)?")
        });
        let text = rewrite(&text, &DATE, |found, around| {
            let valid = |d: &str| d.parse::<u64>().ok().filter(|d| (1..=31).contains(d));
            let name = found[3].to_lowercase();
            let month = MONTHS.iter().find(|m| m.starts_with(name.trim_end_matches('.')))?;
            let first = valid(&found[1])?;
            let days = match found.get(2) {
                Some(d) => {
                    let from = if around.previous() == "с" { "" } else { "с " };
                    format!("{from}{} по {}", ordinal(first, Ending::Genitive), ordinal(valid(d.as_str())?, Ending::Neuter))
                }
                None => day(first, around),
            };
            let year = match found.get(4) {
                Some(y) => format!(" {}", year_of(y.as_str().parse().ok()?)),
                None => String::new(),
            };
            let stop = if found[0].ends_with("г.") && around.at_end() { "." } else { "" };
            Some(format!("{days} {month}{year}{stop}"))
        });
        // "2019-2023 годы", "в 2026 году", "2026 г."
        let text = rewrite(&text, pattern!(r"(\d{3,4})(?: ?- ?(\d{4}))? ?(годами|годам|годах|годов|годы|году|годом|года|год|гг\.|г\.|гг\b|г\b)"), |found, around| {
            let n: u64 = found[1].parse().ok().filter(|n| (900..2200).contains(n))?;
            let (word, previous) = (&found[3], around.previous());
            let inside = matches!(previous.as_str(), "в" | "во" | "о");
            let stop = if word.ends_with('.') && around.at_end() { "." } else { "" };
            if let Some(to) = found.get(2) {
                let to = to.as_str().parse().ok()?;
                let from = if previous == "с" { "" } else if inside { "период с " } else { "с " };
                return Some(format!("{from}{} по {} год{stop}", ordinal(n, Ending::Genitive), ordinal(to, Ending::Masculine)));
            }
            let (ending, word) = match word {
                "год" => (Ending::Masculine, "год"),
                "году" if previous == "к" => (Ending::Dative, "году"),
                "году" => (Ending::Prepositional, "году"),
                "годом" => (Ending::Instrumental, "годом"),
                "года" => (Ending::Genitive, "года"),
                "г." | "г" if inside => (Ending::Prepositional, "году"),
                "г." | "г" => (Ending::Genitive, "года"),
                _ => return None,
            };
            Some(format!("{} {word}{stop}", ordinal(n, ending)))
        });
        // A year without the word: "в 2026", "с 2019", but not "до 2000 рублей".
        let text = rewrite(&text, pattern!(r"\b((?:19|20)\d{2})\b"), |found, around| {
            let next = around.next_word();
            if !(next.is_empty() || listed(NOT_COUNTED, &next)) || around.after.starts_with([',', '.']) && around.after[1..].starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
            if !next.is_empty() || around.after.starts_with(['.', ',', '!', '?', ';', ':', ')']) || around.after.trim().is_empty() {
                let (ending, word) = match around.previous().as_str() {
                    "в" => (Ending::Prepositional, "году"),
                    "с" | "до" | "после" => (Ending::Genitive, "года"),
                    "к" => (Ending::Dative, "году"),
                    "по" => (Ending::Masculine, "год"),
                    _ => return None,
                };
                return Some(format!("{} {word}", ordinal(found[1].parse().ok()?, ending)));
            }
            None
        });
        // "2-й", "90-е", "5-го", and "5-летний"
        let text = rewrite(&text, pattern!(r"(\d{1,9})-(\p{Cyrillic}+)"), |found, around| {
            let n: u64 = found[1].parse().ok()?;
            let ending = match &found[2] {
                "й" | "ый" | "ой" | "ий" => Ending::Masculine,
                "я" | "ая" => Ending::Feminine,
                "е" | "ые" | "ое" if n >= 20 && n.is_multiple_of(10) => Ending::Plural,
                "е" | "ое" => Ending::Neuter,
                "го" | "ого" => Ending::Genitive,
                "му" | "ому" => Ending::Dative,
                "ю" | "ую" => Ending::FeminineAccusative,
                "м" if around.previous() == "с" => Ending::Instrumental,
                "м" if around.next_word().ends_with("ам") => Ending::DativePlural,
                "м" if ["в", "во", "на", "о", "об", "при"].contains(&around.previous().as_str()) => Ending::Prepositional,
                "м" => Ending::Instrumental,
                "х" | "ых" => Ending::OfPlural,
                "ей" => Ending::OfFeminine,
                rest if rest.chars().count() >= 4 => {
                    let head = match n {
                        1 => "одно".to_string(),
                        _ => cardinal(n, Masculine, Genitive).replace(' ', "").replace("девяноста", "девяносто").replace("ста", "сто"),
                    };
                    return Some(head + rest);
                }
                _ => return None,
            };
            Some(ordinal(n, ending))
        });
        let text = rewrite(&text, pattern!(r"\b([IVXLC]+) (век|века|веке|веку)\b"), |found, _| {
            let ending = match &found[2] {
                "век" => Ending::Masculine,
                "века" => Ending::Genitive,
                "веке" => Ending::Prepositional,
                _ => Ending::Dative,
            };
            Some(format!("{} {}", ordinal(roman(&found[1])?, ending), &found[2]))
        });
        rewrite(&text, pattern!(r"(?i)\b(д|кв|стр|ул|корп|эт|гл|п|ст)\. ?"), |found, around| {
            if !around.after.starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
            let word = match found[1].to_lowercase().as_str() {
                "д" => "дом",
                "кв" => "квартира",
                "стр" => "страница",
                "ул" => "улица",
                "корп" => "корпус",
                "эт" => "этаж",
                "гл" => "глава",
                "п" => "пункт",
                _ => "статья",
            };
            Some(format!("{word} "))
        })
    }

    fn date(&self, date: Date, around: &Around) -> String {
        let year = date.year.map_or(String::new(), |y| format!(" {}", year_of(y)));
        format!("{} {}{year}", day(date.day, around), MONTHS[date.month - 1])
    }

    fn time(&self, hour: u64, minute: u64, around: &Around) -> String {
        let case = match around.previous().as_str() {
            "до" | "от" | "с" | "со" | "после" | "около" | "раньше" | "позже" => Genitive,
            "к" | "ко" => Dative,
            _ => Nominative,
        };
        const HOUR: Noun = noun(Masculine, ["час", "часа", "часов", "часам"]);
        match minute {
            0 if hour == 1 => if case == Dative { "часу".into() } else { form(1, &HOUR, case) },
            0 => counted(hour, &HOUR, case),
            1..=9 => format!("{} ноль {}", cardinal(hour, Masculine, case), cardinal(minute, Feminine, Nominative)),
            _ => format!("{} {}", cardinal(hour, Masculine, case), cardinal(minute, Feminine, case)),
        }
    }

    fn time_range(&self, from: &str, to: &str, around: &Around) -> String {
        format!("{}{from} до {to}", if around.previous() == "с" { "" } else { "с " })
    }

    fn cardinal(&self, n: u64) -> String {
        cardinal(n, Masculine, Nominative)
    }

    fn fraction(&self, part: u64, whole: u64) -> Option<String> {
        Some(match (part, whole) {
            (1, 2) => "одна вторая".into(),
            (1, 3) => "одна треть".into(),
            (2, 3) => "две трети".into(),
            (1, 4) => "одна четверть".into(),
            (3, 4) => "три четверти".into(),
            _ => format!("{} из {}", cardinal(part, Masculine, Nominative), cardinal(whole, Masculine, Genitive)),
        })
    }

    fn quantity(&self, q: &Quantity, around: &Around) -> String {
        let mut out = self.with_unit(&q.number, q.scale, q.unit, around);
        if let Some(from) = &q.from {
            // "десять пятнадцать минут", as people say it.
            let gender = q.unit.map_or(Masculine, |u| u.noun.gender);
            let feminine = counted_word(around).is_some_and(|w| w.ends_with(['ы', 'и']) && plural(q.number.int) == 1);
            let gender = if q.unit.is_none() && feminine { Feminine } else { gender };
            let case = case_from(around, counted_word(around).as_deref());
            let first = match &from.fraction {
                None => cardinal(from.int, gender, case),
                Some(digits) => decimal(from.int, digits, None),
            };
            out = format!("{first} - {out}");
        }
        if q.negative { format!("минус {out}") } else { out }
    }

    fn last(&self, text: String) -> String {
        static ABBREVIATIONS: LazyLock<Abbreviations> = LazyLock::new(|| Abbreviations::new(&[
            ("д-р", "доктор", true),
            ("г-н", "господин", true),
            ("г-жа", "госпожа", true),
            ("проф.", "профессор", true),
            ("ул.", "улица", true),
            ("пр-т", "проспект", true),
            ("просп.", "проспект", true),
            ("пл.", "площадь", true),
            ("обл.", "область", false),
            ("р-н", "район", false),
            ("тел.", "телефон", true),
            ("им.", "имени", true),
            ("см.", "смотри", true),
            ("стр.", "страница", true),
            ("напр.", "например", true),
            ("т. е.", "то есть", true),
            ("т. к.", "так как", true),
            ("т. н.", "так называемый", true),
            ("и т. д.", "и так далее", false),
            ("и т. п.", "и тому подобное", false),
            ("и др.", "и другие", false),
            ("и пр.", "и прочее", false),
            ("в т. ч.", "в том числе", true),
            ("до н. э.", "до нашей эры", false),
            ("н. э.", "нашей эры", false),
            ("тыс.", "тысяч", false),
            ("млн", "миллионов", false),
            ("млрд", "миллиардов", false),
            ("руб.", "рублей", false),
            ("мин.", "минут", false),
            ("сек.", "секунд", false),
            ("чел.", "человек", false),
        ]));
        // "в г. Москве", "на ул. Ленина"
        let text = rewrite(&text, pattern!(r"\b([Вв]|[Нн]а) (г|ул)\. ?"), |found, around| {
            let word = if &found[2] == "г" { "городе" } else { "улице" };
            around.after.starts_with(char::is_uppercase).then(|| format!("{} {word} ", &found[1]))
        });
        let text = rewrite(&text, pattern!(r"\bг\. ?"), |_, around| {
            around.after.starts_with(char::is_uppercase).then(|| "город ".into())
        });
        let text = ABBREVIATIONS.write_out(&text);
        text.replace('&', " и ").replace('%', " процентов").replace('°', " градусов ")
    }
}
