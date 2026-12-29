//! One table for each language: what is written, and what is said.

use super::*;
use Language::*;

fn check(language: Language, table: &[(&str, &str)]) {
    let wrong: Vec<String> = table
        .iter()
        .filter_map(|(text, wanted)| {
            let said = write_out(text, language).split_whitespace().collect::<Vec<_>>().join(" ");
            (said != *wanted).then(|| format!("  {text}\n    wanted: {wanted}\n    said:   {said}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{} of {} wrong:\n{}", wrong.len(), table.len(), wrong.join("\n"));
}

#[test]
fn english() {
    check(English, &[
        // Numbers
        ("I have 1 cat and 2 dogs.", "I have one cat and two dogs."),
        ("It took 21 days, not 100.", "It took twenty-one days, not one hundred."),
        ("There were 1,234 people.", "There were one thousand two hundred and thirty-four people."),
        ("About 2,500,000 views", "About two million five hundred thousand views"),
        ("Pi is 3.14.", "Pi is three point one four."),
        ("It is 0.5 at most.", "It is zero point five at most."),
        ("It was -5 outside.", "It was minus five outside."),
        ("One in 1000.", "One in one thousand."),
        ("He is 6 now.", "He is six now."),
        ("I got 105 points.", "I got one hundred and five points."),
        // Units
        ("That was 3.5 km, about 40%.", "That was three point five kilometers, about forty percent."),
        ("Just 1 km left.", "Just one kilometer left."),
        ("It is 21°C and 70 °F inside.", "It is twenty-one degrees Celsius and seventy degrees Fahrenheit inside."),
        ("Add 250 g of flour and 1 l of milk.", "Add two hundred and fifty grams of flour and one liter of milk."),
        ("5-10 km a day", "five to ten kilometers a day"),
        ("5–10 minutes", "five to ten minutes"),
        ("10%–15% off", "ten to fifteen percent off"),
        ("He drove at 120 km/h.", "He drove at one hundred and twenty kilometers per hour."),
        ("16 GB of RAM", "sixteen gigabytes of RAM"),
        ("Wait 5 min.", "Wait five minutes."),
        ("Turn 90° left.", "Turn ninety degrees left."),
        ("a 60 m² flat", "a sixty square meters flat"),
        // Money
        ("It costs $5.", "It costs five dollars."),
        ("It costs $5.50.", "It costs five dollars and fifty cents."),
        ("$1 or €20 or £3.01", "one dollar or twenty euros or three pounds and one penny"),
        ("20 € and 50 EUR", "twenty euros and fifty euros"),
        ("They raised $3.5 million.", "They raised three point five million dollars."),
        ("They raised $3M.", "They raised three million dollars."),
        ("$10-15", "ten to fifteen dollars"),
        // Times
        ("It is 19:30.", "It is seven thirty PM."),
        ("At 7:05 we left.", "At seven oh five we left."),
        ("At 19:00 sharp", "At seven PM sharp"),
        ("At 8:00, not 12:00.", "At eight o'clock, not noon."),
        ("At 7:30 PM.", "At seven thirty PM."),
        ("At 7 p.m. we eat.", "At seven PM we eat."),
        ("We eat at 7 p.m. Then we talk.", "We eat at seven PM. Then we talk."),
        ("From 10:00-12:30.", "From ten o'clock to twelve thirty."),
        ("At 00:15", "At twelve fifteen AM"),
        // Dates
        ("on 29 December 2026", "on the twenty-ninth of December, twenty twenty-six"),
        ("on December 29, 2026.", "on December twenty-ninth, twenty twenty-six."),
        ("the 1st of May", "the first of May"),
        ("Dec 3rd", "December third"),
        ("on 2026-12-29", "on December twenty-ninth, twenty twenty-six"),
        ("at 2026-12-29 19:30", "at December twenty-ninth, twenty twenty-six, seven thirty PM"),
        ("on 29.12.2026", "on December twenty-ninth, twenty twenty-six"),
        ("on 12/29/2026", "on December twenty-ninth, twenty twenty-six"),
        ("on 29/12/2026", "on December twenty-ninth, twenty twenty-six"),
        ("5-7 May", "the fifth to seventh of May"),
        ("June 3-5", "June third to fifth"),
        ("It may 5 times fail.", "It may five times fail."),
        // Years
        ("In 1999 and 2005", "In nineteen ninety-nine and two thousand five"),
        ("since 1905", "since nineteen oh five"),
        ("in 1848", "in eighteen forty-eight"),
        ("2019–2023", "twenty nineteen to twenty twenty-three"),
        ("the 1990s and the '80s", "the nineteen nineties and the eighties"),
        ("2000", "two thousand"),
        // Ordinals
        ("the 2nd time, the 21st, the 12th and the 20th", "the second time, the twenty-first, the twelfth and the twentieth"),
        ("my 100th try", "my one hundredth try"),
        // Digits
        ("Call +373 69 123 456.", "Call plus three seven three, six nine, one two three, four five six."),
        ("Call 0722123456.", "Call zero seven two, two one two, three four, five six."),
        ("Call 555-123-4567.", "Call five five five, one two three, four five six seven."),
        ("version 1.24.4", "version one point twenty-four point four"),
        ("Python 3.12", "Python three point twelve"),
        ("GPT-4 and B12 and mp3", "GPT four and B twelve and mp three"),
        ("agent 007", "agent zero zero seven"),
        // Signs
        ("2 + 2 = 4", "two plus two equals four"),
        ("5 - 3 = 2", "five minus three equals two"),
        ("3 × 4", "three times four"),
        ("~5 people, >100", "about five people, more than one hundred"),
        ("We are #1.", "We are number one."),
        ("Room No. 5", "Room number five"),
        ("1/2 a cup, 9/10, 24/7", "one half a cup, nine out of ten, twenty-four seven"),
        ("½ cup", "one half cup"),
        ("a score of 3-1", "a score of three to one"),
        ("1,2,3", "one,two,three"),
        // Abbreviations
        ("I live at 221 Baker St. Call me.", "I live at two hundred and twenty-one Baker Street. Call me."),
        ("On Baker St., near St. John.", "On Baker Street, near Saint John."),
        ("Visit St. Paul.", "Visit Saint Paul."),
        ("Dr. Smith vs. Mr. Lee", "Doctor Smith versus Mister Lee"),
        ("Fruit, e.g. apples, i.e. food.", "Fruit, for example apples, that is food."),
        ("Apples, pears, etc.", "Apples, pears, et cetera."),
        ("Apples etc. are good. Etc. And so on.", "Apples et cetera are good. Et cetera. And so on."),
        ("salt & pepper", "salt and pepper"),
        // Nothing to do
        ("Hey, how was your day?", "Hey, how was your day?"),
        ("", ""),
    ]);
}

#[test]
fn romanian() {
    check(Romanian, &[
        // Agreement
        ("Am 1 frate și 2 surori.", "Am un frate și două surori."),
        ("1 oră, 2 ore, 21 de ore, 22 de ore", "o oră, două ore, douăzeci și una de ore, douăzeci și două de ore"),
        ("2 ani și 2 luni", "doi ani și două luni"),
        ("12 zile, 12 băieți", "douăsprezece zile, doisprezece băieți"),
        ("2 cărți, 2 pisici și 2 câini", "două cărți, două pisici și doi câini"),
        ("2 minute sau 1 minut", "două minute sau un minut"),
        ("Au venit 102 persoane.", "Au venit o sută două persoane."),
        ("Sunt 2.", "Sunt doi."),
        ("1 și 2 fac 3.", "unu și doi fac trei."),
        ("2 mii de oameni", "două mii de oameni"),
        ("2 prieteni și 2 prietene", "doi prieteni și două prietene"),
        // "de"
        ("20 km, 19 km, 101 km, 120 km", "douăzeci de kilometri, nouăsprezece kilometri, o sută unu kilometri, o sută douăzeci de kilometri"),
        ("100 kg", "o sută de kilograme"),
        ("20 ani", "douăzeci de ani"),
        ("0 grade", "zero grade"),
        // Numbers
        ("Au fost 1.234 de oameni.", "Au fost o mie două sute treizeci și patru de oameni."),
        ("1 234 567 lei", "un milion două sute treizeci și patru de mii cinci sute șaizeci și șapte de lei"),
        ("21.000 de euro", "douăzeci și una de mii de euro"),
        ("10,000 de pași", "zece mii de pași"),
        ("E 3,14.", "E trei virgulă paisprezece."),
        ("E 2.5.", "E doi virgulă cinci."),
        ("0,05", "zero virgulă zero cinci"),
        ("Sunt -5 grade.", "Sunt minus cinci grade."),
        // Units
        ("Au fost 3,5 km, adică vreo 40%.", "Au fost trei virgulă cinci kilometri, adică vreo patruzeci la sută."),
        ("1 km și 2 kg", "un kilometru și două kilograme"),
        ("1,25 l", "unu virgulă douăzeci și cinci de litri"),
        ("Afară sunt 21 °C.", "Afară sunt douăzeci și unu de grade Celsius."),
        ("120 km/h", "o sută douăzeci de kilometri pe oră"),
        ("5–10 minute", "cinci până la zece minute"),
        ("2-3 ore", "două până la trei ore"),
        ("10-15%", "zece până la cincisprezece la sută"),
        ("60 m²", "șaizeci de metri pătrați"),
        ("Aștept 5 min.", "Aștept cinci minute."),
        ("16 GB", "șaisprezece gigabaiți"),
        // Money
        ("Costă 50 lei.", "Costă cincizeci de lei."),
        ("Costă 50 de lei.", "Costă cincizeci de lei."),
        ("Costă 1 leu, nu 5,50 lei.", "Costă un leu, nu cinci lei și cincizeci de bani."),
        ("20 € sau $5", "douăzeci de euro sau cinci dolari"),
        ("2,5 mil. €", "două virgulă cinci milioane de euro"),
        ("3 milioane de euro", "trei milioane de euro"),
        ("1 milion de lei", "un milion de lei"),
        // Times
        ("Este ora 19:30.", "Este ora nouăsprezece și treizeci."),
        ("la 7:05", "la șapte și cinci"),
        ("la 19:00", "la ora nouăsprezece"),
        ("la ora 2:00 sau la ora 12:15", "la ora două sau la ora douăsprezece și cincisprezece"),
        ("între 10:00 și 12:00", "între ora zece și douăsprezece"),
        ("10:00–12:30", "ora zece până la douăsprezece și treizeci"),
        ("ora 19.30", "ora nouăsprezece și treizeci"),
        // Dates
        ("pe 29 decembrie 2026.", "pe douăzeci și nouă decembrie două mii douăzeci și șase."),
        ("pe 29.12.2026", "pe douăzeci și nouă decembrie două mii douăzeci și șase"),
        ("pe 2026-12-29", "pe douăzeci și nouă decembrie două mii douăzeci și șase"),
        ("pe 1 mai și pe 2 iunie", "pe întâi mai și pe doi iunie"),
        ("12-15 martie", "doisprezece până la cincisprezece martie"),
        ("în 1989 și în 2005", "în o mie nouă sute optzeci și nouă și în două mii cinci"),
        ("anii '90", "anii nouăzeci"),
        ("5 dec. 2026", "cinci decembrie două mii douăzeci și șase"),
        // Ordinals
        ("al 3-lea, a 3-a, al 2-lea, a 2-a", "al treilea, a treia, al doilea, a doua"),
        ("al 21-lea, a 21-a, al 10-lea, a 10-a", "al douăzeci și unulea, a douăzeci și una, al zecelea, a zecea"),
        ("a 4-a, a 5-a, a 8-a, a 9-a, a 12-a, a 20-a", "a patra, a cincea, a opta, a noua, a douăsprezecea, a douăzecea"),
        ("al 4-lea, al 8-lea, al 9-lea, al 100-lea", "al patrulea, al optulea, al nouălea, al o sutălea"),
        ("secolul al XXI-lea", "secolul al douăzeci și unulea"),
        ("în sec. XX", "în secolul douăzeci"),
        ("sec. al XIX-lea", "secolul al nouăsprezecelea"),
        ("clasa a V-a", "clasa a cincea"),
        // Digits
        ("Sună la 0722 123 456.", "Sună la zero șapte doi doi, unu doi trei, patru cinci șase."),
        ("+40 722 123 456", "plus patru zero, șapte doi doi, unu doi trei, patru cinci șase"),
        ("versiunea 1.24.4", "versiunea unu punct douăzeci și patru punct patru"),
        // Signs and abbreviations
        ("2 + 2 = 4", "doi plus doi egal patru"),
        ("~5 persoane", "cam cinci persoane"),
        ("scorul 3-1", "scorul trei la unu"),
        ("1/2 din tort, 9/10", "o jumătate din tort, nouă din zece"),
        ("dl. Popescu și dna. Ionescu", "domnul Popescu și doamna Ionescu"),
        ("Dr. Popescu, str. Florilor nr. 5, ap. 12", "Doctor Popescu, strada Florilor numărul cinci, apartamentul doisprezece"),
        ("Mere, pere etc.", "Mere, pere etcetera."),
        ("de ex. mere, ș.a.m.d.", "de exemplu mere, și așa mai departe."),
        ("Şi ţara noastră", "Și țara noastră"),
        ("Ai chef de vorbă?", "Ai kef de vorbă?"),
        ("Gheața s-a topit.", "Ghiața s-a topit."),
        ("Mergea cu 120 de km/h.", "Mergea cu o sută douăzeci de kilometri pe oră."),
        ("Are 5 de toate.", "Are cinci de toate."),
        ("Bucătarul-șef are cheile.", "Bucătarul-șef are cheile."),
        ("Oricum, sunt aici.", "Oricum, sunt aici."),
    ]);
}

#[test]
fn russian() {
    check(Russian, &[
        ("Он пришёл 5-м.", "Он пришёл пятым."),
        ("Мы живём на 5-м этаже.", "Мы живём на пятом этаже."),
        ("Половина из 1250 человек", "Половина из одной тысячи двухсот пятидесяти человек"),
        // Forms of the noun
        ("1 км, 2 км, 5 км, 11 км, 21 км, 22 км, 112 км", "один километр, два километра, пять километров, одиннадцать километров, двадцать один километр, двадцать два километра, сто двенадцать километров"),
        ("1 минута, 2 минуты, 5 минут", "одна минута, две минуты, пять минут"),
        ("Подожди 1 минуту.", "Подожди одну минуту."),
        ("2 часа, 2 дня, 2 недели, 2 книги", "два часа, два дня, две недели, две книги"),
        ("1 окно, 1 день, 1 ночь", "одно окно, один день, одна ночь"),
        ("2 новых книги и 2 новых дома", "две новых книги и два новых дома"),
        ("Их было 2.", "Их было два."),
        ("22 минуты", "двадцать две минуты"),
        // Cases
        ("около 20 минут", "около двадцати минут"),
        ("до 5 км", "до пяти километров"),
        ("более 100 человек", "более ста человек"),
        ("в 5 городах", "в пяти городах"),
        ("с 3 друзьями", "с тремя друзьями"),
        ("к 5 часам", "к пяти часам"),
        ("в 5 км от дома", "в пяти километрах от дома"),
        ("с 9 до 18", "с девяти до восемнадцати"),
        ("после 40 лет", "после сорока лет"),
        ("около 250 рублей", "около двухсот пятидесяти рублей"),
        // Numbers
        ("1 234 человека", "тысяча двести тридцать четыре человека"),
        ("2 000 000 человек", "два миллиона человек"),
        ("21 000 рублей", "двадцать одна тысяча рублей"),
        ("Это было 3,5 км, примерно 40%.", "Это было три с половиной километра, примерно сорок процентов."),
        ("1,5 литра и 1,5 минуты", "полтора литра и полторы минуты"),
        ("3,14", "три целых четырнадцать сотых"),
        ("2,1%", "две целых одна десятая процента"),
        ("0,5 л", "ноль целых пять десятых литра"),
        ("На улице -5 °C.", "На улице минус пять градусов Цельсия."),
        ("1%, 3%, 25%", "один процент, три процента, двадцать пять процентов"),
        ("10–15 минут", "десять - пятнадцать минут"),
        ("90 км/ч", "девяносто километров в час"),
        ("Жди 5 мин.", "Жди пять минут."),
        // Money
        ("100 ₽, 1 руб., 2 руб.", "сто рублей, один рубль, два рубля."),
        ("5,50 ₽", "пять рублей пятьдесят копеек"),
        ("$5 и 20 €", "пять долларов и двадцать евро"),
        ("5 тыс. рублей", "пять тысяч рублей"),
        ("2,5 млн евро", "два с половиной миллиона евро"),
        // Times
        ("Сейчас 19:30.", "Сейчас девятнадцать тридцать."),
        ("в 7:05", "в семь ноль пять"),
        ("в 19:00", "в девятнадцать часов"),
        ("в 1:00 и в 2:00", "в час и в два часа"),
        ("до 19:30", "до девятнадцати тридцати"),
        ("после 18:00", "после восемнадцати часов"),
        ("с 10:00 до 12:30", "с десяти часов до двенадцати тридцати"),
        ("10:00–12:30", "с десяти часов до двенадцати тридцати"),
        ("в 5 утра", "в пять утра"),
        // Dates
        ("Сейчас 19:30, 29 декабря 2026 года.", "Сейчас девятнадцать тридцать, двадцать девятого декабря две тысячи двадцать шестого года."),
        ("Приду 5 мая.", "Приду пятого мая."),
        ("Сегодня 3 марта.", "Сегодня третье марта."),
        ("к 1 июня", "к первому июня"),
        ("29.12.2026", "двадцать девятого декабря две тысячи двадцать шестого года"),
        ("2026-12-29", "двадцать девятого декабря две тысячи двадцать шестого года"),
        ("29 дек. 2026 г.", "двадцать девятого декабря две тысячи двадцать шестого года."),
        ("5-7 мая", "с пятого по седьмое мая"),
        // Years
        ("в 2026 году", "в две тысячи двадцать шестом году"),
        ("в 2000 г. было", "в двухтысячном году было"),
        ("1999 год", "тысяча девятьсот девяносто девятый год"),
        ("весной 1945 года", "весной тысяча девятьсот сорок пятого года"),
        ("Это было в 2019.", "Это было в две тысячи девятнадцатом году."),
        ("до 2000 рублей", "до двух тысяч рублей"),
        ("2019–2023 годы", "с две тысячи девятнадцатого по две тысячи двадцать третий год"),
        // Ordinals
        ("2-й этаж, 3-я дверь, 5-е место", "второй этаж, третья дверь, пятое место"),
        ("90-е годы, в 90-х", "девяностые годы, в девяностых"),
        ("с 1-го раза", "с первого раза"),
        ("3-го числа", "третьего числа"),
        ("5-летний, 2-комнатная, 100-летний", "пятилетний, двухкомнатная, столетний"),
        ("XXI век, в XIX веке", "двадцать первый век, в девятнадцатом веке"),
        // Digits
        ("+7 912 345-67-89", "плюс семь, девять один два, три четыре пять, шесть семь, восемь девять"),
        ("8 (800) 555-35-35", "восемь, восемь ноль ноль, пять пять пять, три пять, три пять"),
        ("версия 1.24.4", "версия один точка двадцать четыре точка четыре"),
        // Signs and abbreviations
        ("2 + 2 = 4", "два плюс два равно четыре"),
        ("№ 5", "номер пять"),
        ("1/2 и 9/10", "одна вторая и девять из десяти"),
        ("Д-р Смирнов, т. е. врач", "Доктор Смирнов, то есть врач"),
        ("Он живёт в г. Москве на ул. Ленина, д. 5, кв. 12.", "Он живёт в городе Москве на улице Ленина, дом пять, квартира двенадцать."),
        ("яблоки, груши и т. д.", "яблоки, груши и так далее."),
        ("яблоки и т.п. фрукты", "яблоки и тому подобное фрукты"),
        ("В общем, я рядом.", "В общем, я рядом."),
    ]);
}

#[test]
fn other_languages_are_left_as_they_are() {
    check(Other("de"), &[("Es sind 3,5 km.", "Es sind 3,5 km.")]);
}

/// Whatever comes, no digit is left for the model to stumble over, and nothing panics.
#[test]
fn no_input_leaves_digits_or_panics() {
    let parts = [
        "1", "2", "05", "21", "2026", "1.234", "3,5", "99999999999999999999999", "12:30", "25:99", "32.13.2026", "-", "–", " ", "  ", ".", ",",
        "/", "%", "€", "$", "°C", " km", " m", " г.", " г", "-й", "-lea", "-a", "th", " de ", " до ", "в ", "la ", "ora ", "мая", " mai", " May ",
        "XXI", " век", "+", "=", "x", "(", ")", "🙂", "ş", "\u{301}", "\n", "№", "#", "'", "k", " mil.", " млн", "½", "٣", "²", "中", "\0", "a.m.",
    ];
    // A small generator, so that a failure can be repeated.
    let mut seed = 7_u32;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as usize % n
    };
    for _ in 0..6_000 {
        let text: String = (0..1 + next(8)).map(|_| parts[next(parts.len())]).collect();
        for language in [English, Romanian, Russian] {
            let said = write_out(&text, language);
            assert!(!said.contains(|c: char| c.is_ascii_digit()), "{language:?} {text:?} -> {said:?}");
        }
    }
}
