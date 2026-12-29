//! With an engine that makes a flat sound of a known height for each text, and an output that
//! plays about ten times faster than real time and remembers what it heard.

use std::any::Any;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::Instant;

use async_trait::async_trait;

use super::*;
use crate::audio::speech_engine::{Pcm, SpeechEngine};

/// One sample is one millisecond.
const RATE: u32 = 1000;
const LENGTH: usize = 200;

/// Says "3" as 200 ms at the height 0.03. "slow 3" takes a while, "fail" fails, "never" hangs.
#[derive(Default)]
struct FakeEngine {
    asked: Mutex<Vec<String>>,
    finished: AtomicUsize,
    prepared: AtomicUsize,
    languages: Mutex<Vec<Language>>,
}

struct SharedEngine(Arc<FakeEngine>);

#[async_trait]
impl SpeechEngine for SharedEngine {
    fn has_voice(&self, voice_id: &str) -> bool {
        voice_id == "v"
    }

    async fn prepare(&self) -> Result<()> {
        self.0.prepared.fetch_add(1, SeqCst);
        Ok(())
    }

    async fn synthesize(&self, text: &str, language: Language, _: &str) -> Result<Pcm> {
        self.0.asked.lock().unwrap().push(text.to_string());
        self.0.languages.lock().unwrap().push(language);
        let (how, number) = text.split_once(' ').unwrap_or(("", text));
        match how {
            "slow" => tokio::time::sleep(Duration::from_millis(80)).await,
            "never" => std::future::pending().await,
            "fail" => bail!("cannot say {number}"),
            "panic" => panic!("cannot say {number}"),
            _ => {}
        }
        self.0.finished.fetch_add(1, SeqCst);
        let height = number.parse::<f32>().unwrap_or(99.0) / 100.0;
        Ok(Pcm { samples: vec![height; LENGTH], sample_rate: RATE, channels: 1 })
    }
}

#[derive(Default)]
struct FakeOutput {
    /// Samples of the left channel, and whether speech counted as audible.
    heard: Mutex<Vec<(f32, bool)>>,
    gate: Mutex<Option<Arc<PlaybackGate>>>,
    opened: AtomicUsize,
    closed: AtomicUsize,
    /// Do not ask for samples.
    paused: AtomicBool,
    fails: AtomicBool,
    hangs: AtomicBool,
}

struct SharedOutput(Arc<FakeOutput>);
struct FakeStream(Arc<FakeOutput>, Arc<AtomicBool>);

impl Drop for FakeStream {
    fn drop(&mut self) {
        self.1.store(true, SeqCst);
        self.0.closed.fetch_add(1, SeqCst);
    }
}

impl Output for SharedOutput {
    fn open(&self, source: Arc<dyn Source>) -> Result<Box<dyn Any>> {
        self.0.opened.fetch_add(1, SeqCst);
        if self.0.fails.load(SeqCst) {
            bail!("no device");
        }
        while self.0.hangs.load(SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        source.start(RATE, 2);
        let over = Arc::new(AtomicBool::new(false));
        let (out, ended) = (self.0.clone(), over.clone());
        std::thread::spawn(move || {
            while !ended.load(SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
                if out.paused.load(SeqCst) {
                    continue;
                }
                let mut buffer = [9.0; 20];
                source.fill(&mut buffer);
                let audible = out.gate.lock().unwrap().as_ref().unwrap().is_sounding();
                let mut heard = out.heard.lock().unwrap();
                for frame in buffer.chunks(2) {
                    assert_eq!(frame[0], frame[1]);
                    heard.push((frame[0], audible));
                }
            }
        });
        Ok(Box::new(FakeStream(self.0.clone(), over)))
    }
}

#[derive(Default)]
struct FakeLog(Arc<Mutex<Vec<String>>>);

impl SpeechLog for FakeLog {
    fn log(&self, _: &str) {}
    fn failed(&self, message: &str) {
        self.0.lock().unwrap().push(message.to_string());
    }
}

struct Rig {
    speaker: Speaker,
    engine: Arc<FakeEngine>,
    output: Arc<FakeOutput>,
    failures: Arc<Mutex<Vec<String>>>,
}

fn rig() -> Rig {
    let (engine, output, log) = (Arc::<FakeEngine>::default(), Arc::<FakeOutput>::default(), FakeLog::default());
    let failures = log.0.clone();
    let limits = Limits {
        device: Duration::from_millis(400),
        silence: Duration::from_millis(500),
        tail: Duration::from_millis(20),
    };
    let voices = Voices::new(vec![Arc::new(SharedEngine(engine.clone()))], "v");
    let speaker = Speaker::with_limits(voices, Arc::new(SharedOutput(output.clone())), Box::new(log), limits);
    *output.gate.lock().unwrap() = Some(speaker.gate());
    Rig { speaker, engine, output, failures }
}

fn pieces(texts: &[&str]) -> Vec<SpeechPiece> {
    texts.iter().map(|t| piece(t, Pause::Sentence)).collect()
}

fn piece(text: &str, pause: Pause) -> SpeechPiece {
    SpeechPiece { text: text.into(), pause }
}

async fn until(what: &str, check: impl Fn() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < Duration::from_secs(8), "waited in vain: {what}");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

impl Rig {
    fn reply(&self, texts: &[&str], last: bool) -> u64 {
        let id = self.speaker.begin_reply("v").unwrap();
        self.speaker.add(id, pieces(texts), last).unwrap();
        id
    }

    /// The sounds in order as (number, length), with silences in between as (0, length).
    fn heard(&self) -> Vec<(u32, usize)> {
        let mut parts: Vec<(u32, usize)> = Vec::new();
        for (sample, _) in self.output.heard.lock().unwrap().iter() {
            match parts.last_mut() {
                // Fading in and out belongs to the sound.
                Some((height, length)) if (*height > 0) == (*sample > 0.0) => {
                    *height = (*height).max((sample * 100.0).round() as u32);
                    *length += 1;
                }
                _ => parts.push(((sample * 100.0).ceil() as u32, 1)),
            }
        }
        parts
    }

    fn numbers(&self) -> Vec<u32> {
        self.heard().into_iter().map(|(n, _)| n).filter(|n| *n > 0).collect()
    }

    async fn hears(&self, number: u32) {
        until(&format!("hear {number}"), || self.numbers().last() == Some(&number)).await;
    }

    async fn closes(&self) {
        until("close", || {
            !self.speaker.0.queue().has_stream() && self.output.closed.load(SeqCst) == self.output.opened.load(SeqCst)
        })
        .await;
        assert!(!self.speaker.gate().is_sounding());
    }

    /// From the first sound to the last.
    fn always_audible(&self) -> bool {
        let heard = self.output.heard.lock().unwrap();
        let sound = |s: &(f32, bool)| s.0 > 0.0;
        let (first, last) = (heard.iter().position(sound).unwrap(), heard.iter().rposition(sound).unwrap());
        heard[first..=last].iter().all(|(_, audible)| *audible)
    }

    fn failures(&self) -> Vec<String> {
        self.failures.lock().unwrap().clone()
    }
}

#[tokio::test]
async fn pieces_are_heard_in_order_through_one_stream_with_the_right_pauses() {
    let r = rig();
    let id = r.speaker.begin_reply("v").unwrap();
    r.speaker.add(id, vec![piece("1", Pause::Clause), piece("2", Pause::Sentence)], false).unwrap();
    r.speaker.add(id, vec![piece("3", Pause::Paragraph), piece("4", Pause::Sentence)], true).unwrap();
    r.closes().await;

    let heard = r.heard();
    let from_first = heard.iter().position(|(n, _)| *n > 0).unwrap();
    // The first and the last sample of a sound are zero, because it is faded.
    let sound = LENGTH - 2;
    assert_eq!(heard[from_first..from_first + 7], [
        (1, sound), (0, 102), (2, sound), (0, 282), (3, sound), (0, 652), (4, sound),
    ]);
    assert_eq!(r.output.opened.load(SeqCst), 1);
    assert!(r.always_audible());
    assert_eq!(r.failures(), Vec::<String>::new());
}

#[tokio::test]
async fn a_slow_engine_leaves_gaps_but_nothing_out_and_the_microphone_stays_muted() {
    let r = rig();
    r.reply(&["slow 1", "slow 2", "slow 3", "slow 4"], true);
    r.closes().await;
    assert_eq!(r.numbers(), [1, 2, 3, 4]);
    assert!(r.heard().iter().any(|(n, length)| *n == 0 && *length > 300), "{:?}", r.heard());
    assert!(r.always_audible());
}

#[tokio::test]
async fn only_a_few_pieces_are_made_ahead() {
    let r = rig();
    r.output.paused.store(true, SeqCst);
    r.reply(&["1", "2", "3", "4", "5", "6"], true);
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(r.engine.asked.lock().unwrap().len(), 3);
    r.output.paused.store(false, SeqCst);
    r.closes().await;
    assert_eq!(r.numbers(), [1, 2, 3, 4, 5, 6]);
}

#[tokio::test]
async fn stopping_ends_everything_in_every_phase() {
    for phase in ["opening", "making", "sounding", "pausing", "waiting for more"] {
        let r = rig();
        r.output.hangs.store(phase == "opening", SeqCst);
        let id = r.speaker.begin_reply("v").unwrap();
        let first = if phase == "making" { "never 1" } else { "1" };
        let after = if phase == "waiting for more" { vec![] } else { pieces(&["2", "3"]) };
        r.speaker.add(id, vec![piece(first, Pause::Paragraph)], false).unwrap();
        r.speaker.add(id, after, false).unwrap();
        match phase {
            "opening" => until(phase, || r.output.opened.load(SeqCst) == 1).await,
            "making" => until(phase, || !r.engine.asked.lock().unwrap().is_empty()).await,
            "sounding" => r.hears(1).await,
            _ => until(phase, || r.heard().last().is_some_and(|(n, length)| *n == 0 && *length > 50) && r.numbers() == [1]).await,
        }
        r.speaker.stop();
        r.output.hangs.store(false, SeqCst);
        r.speaker.add(id, pieces(&["4"]), true).unwrap(); // too late
        r.closes().await;
        let heard = r.heard();
        match phase {
            "opening" | "making" => assert_eq!(r.numbers(), Vec::<u32>::new(), "{phase}"),
            _ => assert_eq!(r.numbers(), [1], "{phase}"),
        }
        if phase == "sounding" {
            let length = heard.iter().find(|(n, _)| *n == 1).unwrap().1;
            assert!(length < LENGTH - 2, "cut off, not played to its end");
        }
        assert_eq!(r.failures(), Vec::<String>::new(), "{phase}");

        r.reply(&["5"], true);
        r.hears(5).await;
        r.closes().await;
    }
}

#[tokio::test]
async fn a_new_reply_takes_the_place_of_the_old_one() {
    let r = rig();
    let old = r.reply(&["1", "2"], false);
    r.hears(1).await;
    let new = r.reply(&["3"], false);
    r.speaker.add(old, pieces(&["4"]), true).unwrap();
    r.speaker.add(new, pieces(&["5"]), true).unwrap();
    r.closes().await;
    assert_eq!(r.numbers(), [1, 3, 5]);
    assert!(r.always_audible());
}

#[tokio::test]
async fn a_reminder_comes_after_the_sentence_and_the_reply_goes_on() {
    let r = rig();
    let id = r.speaker.begin_reply("v").unwrap();
    r.speaker.add(id, vec![piece("1", Pause::Clause)], false).unwrap();
    r.hears(1).await;
    r.speaker.say_next("v", pieces(&["7", "8"])).unwrap();
    r.speaker.say_next("v", pieces(&["9"])).unwrap();
    // The rest of the sentence is written only now.
    r.speaker.add(id, vec![piece("2", Pause::Sentence), piece("3", Pause::Sentence)], true).unwrap();
    r.closes().await;
    assert_eq!(r.numbers(), [1, 2, 7, 8, 9, 3]);
    assert!(r.always_audible());
}

#[tokio::test]
async fn a_reminder_does_not_wait_for_a_sentence_that_never_ends() {
    let r = rig();
    let id = r.speaker.begin_reply("v").unwrap();
    r.speaker.add(id, vec![piece("1", Pause::Clause)], false).unwrap();
    r.hears(1).await;
    r.speaker.say_next("v", pieces(&["7"])).unwrap();
    r.hears(7).await;
    let gap = r.heard().iter().rev().find(|(n, _)| *n == 0).unwrap().1;
    assert!((1900..2200).contains(&gap), "{gap}");
}

#[tokio::test]
async fn a_new_reply_or_its_end_leaves_a_reminder_alone_but_stop_does_not() {
    let r = rig();
    r.reply(&["1", "2"], false);
    r.hears(1).await;
    r.speaker.say_next("v", pieces(&["7", "8"])).unwrap();
    r.hears(7).await;
    r.speaker.stop_reply();
    r.reply(&["3"], true);
    r.closes().await;
    assert_eq!(r.numbers(), [1, 7, 8, 3]);

    r.speaker.say_next("v", pieces(&["7", "8"])).unwrap();
    r.hears(7).await;
    r.speaker.stop();
    r.closes().await;
    assert_eq!(r.numbers().last(), Some(&7));
}

#[tokio::test]
async fn an_error_skips_its_piece_and_is_told_once() {
    let r = rig();
    r.reply(&["1", "fail 2", "3", "fail 4", "5"], true);
    r.closes().await;
    assert_eq!(r.numbers(), [1, 3, 5]);
    assert!(r.always_audible());
    assert_eq!(r.failures(), ["cannot say 2"]);

    r.reply(&["fail 6"], true);
    r.closes().await;
    assert_eq!(r.failures().len(), 2, "once for each reply");
}

#[tokio::test]
async fn a_crash_of_an_engine_does_not_end_speech_for_good() {
    let r = rig();
    r.reply(&["1", "panic 2"], true);
    r.closes().await;
    r.reply(&["3"], true);
    r.hears(3).await;
}

#[tokio::test]
async fn a_preview_returns_when_it_was_heard_ended_or_failed() {
    let r = rig();
    r.speaker.preview("v", "7").await.unwrap();
    assert_eq!(r.numbers(), [7]);

    r.closes().await;
    let speaker = r.speaker.clone();
    let preview = tokio::spawn(async move { speaker.preview("v", "7").await });
    until("preview", || r.numbers().len() == 2).await;
    r.reply(&["1"], true);
    preview.await.unwrap().unwrap();

    r.closes().await;
    r.output.fails.store(true, SeqCst);
    assert!(r.speaker.preview("v", "7").await.unwrap_err().to_string().contains("no device"));
}

#[tokio::test]
async fn a_device_that_is_missing_stuck_or_gone_hangs_nothing() {
    for trouble in ["missing", "stuck", "gone"] {
        let r = rig();
        r.output.fails.store(trouble == "missing", SeqCst);
        r.output.hangs.store(trouble == "stuck", SeqCst);
        let id = r.reply(&["1", "2", "3"], false);
        if trouble == "gone" {
            r.hears(1).await;
            r.output.paused.store(true, SeqCst);
        }
        until(trouble, || r.failures().len() == 1).await;
        assert!(!r.speaker.gate().is_sounding(), "{trouble}");
        r.speaker.add(id, pieces(&["4"]), true).unwrap(); // not worth a second try
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!((r.output.opened.load(SeqCst), r.failures().len()), (1, 1), "{trouble}");

        for flag in [&r.output.fails, &r.output.hangs, &r.output.paused] {
            flag.store(false, SeqCst);
        }
        r.reply(&["5"], true);
        r.hears(5).await;
    }
}

#[tokio::test]
async fn in_a_long_silence_the_microphone_gets_its_turn_and_the_reply_goes_on_later() {
    let r = rig();
    let id = r.reply(&["1"], false);
    r.hears(1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(r.speaker.gate().is_sounding(), "a short silence");
    r.closes().await;
    r.speaker.add(id, pieces(&["2"]), true).unwrap();
    r.closes().await;
    assert_eq!(r.numbers(), [1, 2]);
    assert_eq!(r.output.opened.load(SeqCst), 2);
}

#[tokio::test]
async fn a_missing_voice_is_an_error_at_once() {
    let voices = Voices::new(vec![], "v");
    let speaker = Speaker::new(voices, SharedOutput(Arc::default()), FakeLog::default());
    assert!(speaker.begin_reply("x").unwrap_err().to_string().contains("not installed"));
    assert!(speaker.say_next("x", pieces(&["1"])).is_err());
}

#[tokio::test]
async fn a_short_first_piece_is_spoken_in_the_language_of_the_user() {
    for (message, language) in [("Mai plecăm mâine la munte?", Language::Romanian), ("Shall we go tomorrow?", Language::English)] {
        let r = rig();
        r.speaker.prepare("v", message);
        r.reply(&["Super!", "Da."], true);
        r.closes().await;
        assert_eq!(*r.engine.languages.lock().unwrap(), [language; 2], "{message}");
        assert_eq!(r.engine.prepared.load(SeqCst), 1);
    }
}

#[tokio::test]
async fn a_reply_may_go_on_in_another_language_and_short_pieces_follow() {
    let r = rig();
    r.speaker.prepare("v", "How do I say that in Russian?");
    r.reply(&["You say it like this.", "Я хочу пойти домой.", "OK."], true);
    r.closes().await;
    let languages = r.engine.languages.lock().unwrap().clone();
    assert_eq!(languages, [Language::English, Language::Russian, Language::Russian]);
}

#[tokio::test]
async fn getting_ready_without_a_voice_is_no_failure() {
    let r = rig();
    r.speaker.prepare("another", "Hello, how are you?");
    r.reply(&["1"], true);
    r.closes().await;
    assert_eq!((r.numbers(), r.failures()), (vec![1], vec![]));
}
