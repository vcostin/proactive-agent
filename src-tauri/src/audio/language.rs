//! Which language a sentence is spoken in.

use crate::orchestrator::prompt::language_of;

/// A language the model speaks. Numbers and abbreviations are written out in the first three.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    English,
    Romanian,
    Russian,
    /// Any other, by its two-letter code.
    Other(&'static str),
}

use Language::*;

/// The other languages that [`language_of`] can tell apart. The model speaks more than these.
const OTHERS: [(&str, &str); 8] = [
    ("Ukrainian", "uk"),
    ("German", "de"),
    ("French", "fr"),
    ("Spanish", "es"),
    ("Italian", "it"),
    ("Portuguese", "pt"),
    ("Dutch", "nl"),
    ("Polish", "pl"),
];

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            English => "en",
            Romanian => "ro",
            Russian => "ru",
            Other(code) => code,
        }
    }

    /// From a language code or a locale: "ro", "ro-MD", "ru_RU.UTF-8".
    pub fn from_code(code: &str) -> Option<Self> {
        let code = code.split(['-', '_', '.']).next()?.to_lowercase();
        match code.as_str() {
            "en" => Some(English),
            "ro" | "mo" => Some(Romanian),
            "ru" => Some(Russian),
            _ => OTHERS.iter().find(|(_, c)| *c == code).map(|(_, c)| Other(c)),
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        match name {
            "English" => Some(English),
            "Romanian" => Some(Romanian),
            "Russian" => Some(Russian),
            _ => OTHERS.iter().find(|(n, _)| *n == name).map(|(_, c)| Other(c)),
        }
    }

    fn is_cyrillic(self) -> bool {
        matches!(self, Russian | Other("uk"))
    }

    /// The language of what somebody wrote, unless it is too short to tell.
    pub fn detect(text: &str) -> Option<Self> {
        let words = words(text);
        let found = Self::of(text, None);
        (words.len() >= 3 || marks(&words, text, found) > 0 || found.is_cyrillic()).then_some(found)
    }

    /// The language of `text`. `so_far` is the language of the reply up to here, or of what
    /// the user wrote for the first sentence. It is kept unless `text` is clearly in another
    /// one, so that "Da.", a name or a film title does not change the voice's accent.
    pub fn of(text: &str, so_far: Option<Self>) -> Self {
        let cyrillic = text.chars().filter(|c| ('\u{400}'..='\u{4ff}').contains(c)).count();
        let letters = text.chars().filter(|c| c.is_alphabetic()).count();
        // Another alphabet cannot be read with the rules of the language so far. A third is enough,
        // because Russian text may be full of Latin names.
        let mostly_cyrillic = cyrillic * 3 > letters;
        let fits = |l: &Self| l.is_cyrillic() == mostly_cyrillic;
        let words = words(text);
        let detected = language_of(text).and_then(Self::from_name).filter(fits);

        match so_far {
            // Latin names are common in Russian, but whole sentences are not.
            Some(l) if letters == 0 || (l.is_cyrillic() && !mostly_cyrillic && words.len() < 4) => l,
            Some(l) if fits(&l) => match detected {
                Some(d) if d != l && words.len() >= 4 && marks(&words, text, d) > marks(&words, text, l) => d,
                _ => l,
            },
            _ => by_marks(&words, text).filter(fits).or(detected).unwrap_or(if mostly_cyrillic { Russian } else { English }),
        }
    }
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// Small words that show the language even in a short sentence. Words that two of the
/// languages share ("a", "in", "care", "o") are left out.
const ENGLISH: &str = "the and is are was were you your i it that this of to what have has not with for my we they he she \
    be do does did don will would can how when just about yes hello hi hey thanks good really so if but there been very sure";
const ROMANIAN: &str = "și si să sa nu este sunt că ca cu pe la mai ai am ce de din fost te mă îți iti ți ți-am bine da ești \
    esti dar pentru era vrei cum dacă daca acum azi mâine maine bună buna salut mulțumesc multumesc foarte asta un după spre fi unde";
const RUSSIAN: &str = "и не что это на ты я как да нет но мне тебе так привет хорошо в с он она мы вы был было есть";

/// How much in the text speaks for the language.
fn marks(words: &[String], text: &str, language: Language) -> usize {
    let (list, letters): (&str, &[char]) = match language {
        English => (ENGLISH, &[]),
        Romanian => (ROMANIAN, &['ă', 'ș', 'ț', 'ş', 'ţ', 'â', 'î']),
        // Many small words are the same in Ukrainian.
        Russian if text.contains(['і', 'ї', 'є', 'ґ']) => return 0,
        Russian => (RUSSIAN, &['ы', 'э', 'ё', 'ъ']),
        // Only the detector knows these, and it was sure.
        Other(_) => return 1,
    };
    let small = words.iter().filter(|w| list.split_whitespace().any(|l| l == w.as_str())).count();
    small + words.iter().filter(|w| w.contains(letters)).count()
}

/// The one of the three languages that the marks point to, if they do.
fn by_marks(words: &[String], text: &str) -> Option<Language> {
    let mut found = [English, Romanian, Russian].map(|l| (marks(words, text, l), l));
    found.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    (found[0].0 > found[1].0).then_some(found[0].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_language_of_a_first_sentence() {
        for (text, language) in [
            ("Hey, how was your day?", English),
            ("Yes.", English),
            ("That sounds lovely.", English),
            ("Bună! Cum a fost ziua ta?", Romanian),
            ("Da, sigur.", Romanian),
            ("Ce mai faci?", Romanian),
            ("Salut!", Romanian),
            ("Привет! Как прошёл день?", Russian),
            ("Да.", Russian),
            ("Ладно.", Russian),
            ("Ich habe heute leider keine Zeit, aber morgen komme ich gerne vorbei.", Other("de")),
            ("Сьогодні ввечері ми підемо до моєї бабусі на вечерю.", Other("uk")),
            ("", English),
            ("12:30", English),
            ("🙂", English),
        ] {
            assert_eq!(Language::of(text, None), language, "{text}");
        }
    }

    #[test]
    fn short_answers_and_names_keep_the_language() {
        for so_far in [English, Romanian] {
            for text in ["Da.", "OK.", "No.", "Ana Popescu.", "Leonardo da Vinci.", "Super!", "19:30.", "The Great Gatsby.", "La la land."] {
                assert_eq!(Language::of(text, Some(so_far)), so_far, "{text}");
            }
        }
        for text in ["Да.", "WhatsApp.", "The Great Gatsby.", "Анна Каренина.", "2026.", "Ок!"] {
            assert_eq!(Language::of(text, Some(Russian)), Russian, "{text}");
        }
        assert_eq!(Language::of("Ja.", Some(Other("de"))), Other("de"));
    }

    #[test]
    fn a_whole_sentence_in_another_language_changes_it() {
        for (text, so_far, language) in [
            ("That is what I wanted to tell you about.", Romanian, English),
            ("Asta am vrut să îți spun aseară.", English, Romanian),
            ("Это я и хотел тебе сказать.", English, Russian),
            ("Да.", Romanian, Russian),
            ("Asta am vrut să îți spun aseară.", Russian, Romanian),
            ("That is what I wanted to tell you about.", Russian, English),
            ("Ich habe heute leider keine Zeit, aber morgen komme ich gerne vorbei.", English, Other("de")),
        ] {
            assert_eq!(Language::of(text, Some(so_far)), language, "{text}");
        }
    }

    #[test]
    fn a_title_in_another_language_does_not() {
        for (text, language) in [
            ("Am văzut aseară The Lord of the Rings și mi-a plăcut mult.", Romanian),
            ("We ate sarmale and mămăligă at my grandmother's house.", English),
            ("Вчера я смотрел The Lord of the Rings.", Russian),
        ] {
            assert_eq!(Language::of(text, Some(language)), language, "{text}");
            assert_eq!(Language::of(text, None), language, "{text}");
        }
    }

    #[test]
    fn reads_locales() {
        assert_eq!(Language::from_code("ro-MD"), Some(Romanian));
        assert_eq!(Language::from_code("ru_RU.UTF-8"), Some(Russian));
        assert_eq!(Language::from_code("en"), Some(English));
        assert_eq!(Language::from_code("ja-JP"), None);
        assert_eq!(Language::from_code(""), None);
    }
}
