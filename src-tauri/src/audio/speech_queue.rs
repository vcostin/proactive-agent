//! What is to be spoken, in which order, and the samples that come out of it.
//!
//! There are two lanes. A *reply* arrives piece by piece while it is being written, and a new
//! one takes the place of the last. An *aside* is a complete message of its own, such as a
//! reminder: it is spoken at the end of the sentence that is under way, and then the reply
//! goes on. So a reminder is neither lost nor kept waiting by a long reply.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use tokio::sync::oneshot;

use super::language::Language;
use super::output::Audible;
use super::speech_engine::Voice;

/// This many pieces are made while an earlier one sounds.
const AHEAD: usize = 3;
/// An aside waits this long for the rest of a sentence that is still being written.
const SENTENCE_WAIT: Duration = Duration::from_secs(2);
/// Stopping in the middle of a sound would click.
const FADE_OUT: Duration = Duration::from_millis(6);

/// The silence after a piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pause {
    /// The sentence goes on.
    Clause,
    Sentence,
    Paragraph,
}

impl Pause {
    fn length(self) -> Duration {
        Duration::from_millis(match self {
            Pause::Clause => 100,
            Pause::Sentence => 280,
            Pause::Paragraph => 650,
        })
    }
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct SpeechPiece {
    pub text: String,
    pub pause: Pause,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Reply,
    Aside,
}

pub type Outcome = Result<(), String>;

struct Utterance {
    id: u64,
    lane: Lane,
    voice: Voice,
    /// Of its pieces so far, or the one expected. See [`Language::of`].
    language: Option<Language>,
    /// More pieces may come.
    open: bool,
    error: Option<String>,
    done: Option<oneshot::Sender<Outcome>>,
    began: Instant,
    sounded: bool,
}

struct Piece {
    id: u64,
    utterance: u64,
    text: String,
    language: Language,
    pause: Pause,
    /// Mono, at the rate of the device.
    sound: Option<Vec<f32>>,
}

struct Playing {
    utterance: u64,
    sound: Vec<f32>,
    at: usize,
    /// Falls to zero when it is stopped.
    gain: f32,
    stopped: bool,
}

/// One open output stream.
struct Stream {
    id: u64,
    rate: u32,
    channels: usize,
    lost: Option<String>,
    /// Set at the first sound.
    audible: Option<Audible>,
    last_fill: Instant,
    quiet_since: Instant,
    /// Samples since the last sound.
    quiet: usize,
    /// The utterance heard last, and the pause that belongs after it.
    last: Option<(u64, Pause)>,
}

/// A piece whose sound has to be made.
pub struct Order {
    pub piece: u64,
    pub text: String,
    pub language: Language,
    pub voice: Voice,
}

/// How long things may take before something is wrong.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The device stops asking for samples.
    pub device: Duration,
    /// Silence in the middle of a reply, for example while a page is read. Longer than this,
    /// and the microphone gets its turn until the reply goes on.
    pub silence: Duration,
    /// What was handed to the device is still sounding when it asks for more.
    pub tail: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            device: Duration::from_secs(4),
            silence: Duration::from_secs(15),
            tail: Duration::from_millis(300),
        }
    }
}

#[derive(Default)]
pub struct SpeechQueue {
    last_id: u64,
    utterances: Vec<Utterance>,
    replies: VecDeque<Piece>,
    asides: VecDeque<Piece>,
    playing: Option<Playing>,
    stream: Option<Stream>,
    first_sound: Option<Duration>,
    /// Expected of the next utterance, which may begin with a word like "Super!": the language
    /// of what the user wrote or of what was spoken last.
    pub language: Option<Language>,
}

impl SpeechQueue {
    fn new_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    /// A new utterance. A reply takes the place of the one before it.
    pub fn begin(&mut self, lane: Lane, voice: Voice, done: Option<oneshot::Sender<Outcome>>) -> u64 {
        if lane == Lane::Reply {
            self.stop(false);
        }
        let id = self.new_id();
        let language = self.language;
        self.utterances.push(Utterance {
            id, lane, voice, language, open: true, error: None, done, began: Instant::now(), sounded: false,
        });
        id
    }

    /// Ends the replies, or everything. Pieces of theirs that arrive later are dropped.
    pub fn stop(&mut self, asides_too: bool) {
        let ended: Vec<u64> =
            self.utterances.iter().filter(|u| asides_too || u.lane == Lane::Reply).map(|u| u.id).collect();
        self.replies.clear();
        if asides_too {
            self.asides.clear();
        }
        if let Some(playing) = self.playing.as_mut().filter(|p| ended.contains(&p.utterance)) {
            playing.stopped = true;
        }
        for u in self.utterances.extract_if(.., |u| ended.contains(&u.id)) {
            u.tell(Ok(()));
        }
    }

    /// Returns whether there is something to play for which a stream has to be opened.
    pub fn add(&mut self, utterance: u64, pieces: Vec<SpeechPiece>, last: bool) -> bool {
        let Some(u) = self.utterances.iter_mut().find(|u| u.id == utterance && u.open) else { return false };
        u.open = !last;
        let lane = u.lane;
        let mut language = u.language;
        let mut in_language = Vec::with_capacity(pieces.len());
        for piece in pieces {
            let of_piece = Language::of(&piece.text, language);
            language = Some(of_piece);
            in_language.push((piece, of_piece));
        }
        u.language = language;
        self.language = language.or(self.language);
        for (SpeechPiece { text, pause }, language) in in_language {
            let id = self.new_id();
            let piece = Piece { id, utterance, text, language, pause, sound: None };
            match lane {
                Lane::Reply => self.replies.push_back(piece),
                Lane::Aside => self.asides.push_back(piece),
            }
        }
        self.sweep();
        self.stream.is_none() && !self.is_empty()
    }

    fn is_empty(&self) -> bool {
        self.replies.is_empty() && self.asides.is_empty()
    }

    /// Lets go of utterances of which everything has been said.
    fn sweep(&mut self) {
        let Self { utterances, replies, asides, playing, .. } = self;
        let going_on = |u: &Utterance| {
            u.open
                || replies.iter().chain(asides.iter()).any(|p| p.utterance == u.id)
                || playing.as_ref().is_some_and(|p| p.utterance == u.id)
        };
        for mut u in utterances.extract_if(.., |u| !going_on(u)) {
            let outcome = u.error.take().map_or(Ok(()), Err);
            u.tell(outcome);
        }
    }

    // ── Making sound ─────────────────────────────────────────────────────────

    /// The reply stands in the middle of a sentence.
    fn in_sentence(&self) -> bool {
        self.stream.as_ref().and_then(|s| s.last).is_some_and(|(utterance, pause)| {
            pause == Pause::Clause
                && self.utterances.iter().any(|u| u.id == utterance && u.lane == Lane::Reply)
        })
    }

    /// The waiting pieces in the order in which they will be heard.
    fn in_order(&self) -> impl Iterator<Item = &Piece> {
        let rest_of_sentence = if self.in_sentence() {
            self.replies.iter().position(|p| p.pause != Pause::Clause).map_or(self.replies.len(), |i| i + 1)
        } else {
            0
        };
        let (now, later) = (self.replies.range(..rest_of_sentence), self.replies.range(rest_of_sentence..));
        now.chain(self.asides.iter()).chain(later)
    }

    /// The piece to make next, if enough is not already waiting.
    pub fn next_order(&self) -> Option<Order> {
        self.in_order().take(AHEAD).filter(|p| p.sound.is_none()).find_map(|p| {
            let voice = self.utterances.iter().find(|u| u.id == p.utterance)?.voice.clone();
            Some(Order { piece: p.id, text: p.text.clone(), language: p.language, voice })
        })
    }

    pub fn wants(&self, piece: u64) -> bool {
        self.in_order().any(|p| p.id == piece)
    }

    /// The sound of a piece, or why there is none. Returns an error that was not reported yet:
    /// one for each utterance.
    pub fn made(&mut self, piece: u64, result: anyhow::Result<Vec<f32>>) -> Option<String> {
        let lane = if self.replies.iter().any(|p| p.id == piece) { &mut self.replies } else { &mut self.asides };
        let i = lane.iter().position(|p| p.id == piece)?;
        let (error, utterance) = match result {
            Ok(sound) if !sound.is_empty() => {
                lane[i].sound = Some(sound);
                return None;
            }
            Ok(_) => (None, lane[i].utterance),
            Err(e) => (Some(format!("{e:#}")), lane[i].utterance),
        };
        lane.remove(i);
        let error = error.filter(|error| {
            self.utterances
                .iter_mut()
                .find(|u| u.id == utterance)
                .is_some_and(|u| u.error.replace(error.clone()).is_none())
        });
        self.sweep();
        error
    }

    // ── The stream ───────────────────────────────────────────────────────────

    #[cfg(test)]
    pub fn has_stream(&self) -> bool {
        self.stream.is_some()
    }

    pub fn open_stream(&mut self) -> u64 {
        let id = self.new_id();
        let now = Instant::now();
        self.stream = Some(Stream {
            id, rate: 0, channels: 1, lost: None, audible: None, last_fill: now, quiet_since: now, quiet: 0, last: None,
        });
        id
    }

    pub fn stream(&mut self, id: u64) -> Option<StreamState<'_>> {
        self.stream.as_mut().filter(|s| s.id == id).map(StreamState)
    }

    /// Whether the stream has done its work. If so it is forgotten: the next piece needs a new one.
    pub fn stream_is_over(&mut self, limits: &Limits) -> bool {
        self.sweep();
        let Some(stream) = &self.stream else { return true };
        let wait = match (self.utterances.is_empty(), &stream.audible) {
            (true, None) => Duration::ZERO,
            (true, Some(_)) => limits.tail,
            (false, _) => limits.silence,
        };
        let over = self.playing.is_none() && self.is_empty() && stream.quiet_since.elapsed() >= wait;
        if over {
            self.stream = None;
        }
        over
    }

    /// Whether the stream can no longer be used. Nothing that was waiting for it is kept, and
    /// if there was something, the reason is worth telling.
    pub fn stream_trouble(&mut self, limits: &Limits) -> Option<Trouble> {
        let stream = self.stream.as_mut()?;
        let why = stream.lost.take().or_else(|| {
            (stream.last_fill.elapsed() > limits.device).then(|| "the audio device does not respond".to_string())
        })?;
        let why = format!("There is no sound output: {why}");
        self.stream = None;
        self.playing = None;
        self.replies.clear();
        self.asides.clear();
        let missed = !self.utterances.is_empty();
        for u in self.utterances.drain(..) {
            u.tell(Err(why.clone()));
        }
        Some(Trouble(missed.then_some(why)))
    }

    /// How long an utterance that has just been heard for the first time took to get there.
    pub fn take_first_sound(&mut self) -> Option<Duration> {
        self.first_sound.take()
    }

    /// Fill a buffer of the stream. Returns whether a piece began or ended.
    pub fn fill(&mut self, stream: u64, out: &mut [f32], mark_audible: impl Fn() -> Audible) -> bool {
        let mut changed = false;
        let Some(channels) = self.stream.as_mut().filter(|s| s.id == stream).map(|s| {
            s.last_fill = Instant::now();
            s.channels
        }) else {
            out.fill(0.0);
            return changed;
        };
        for frame in out.chunks_mut(channels) {
            let sample = self.next_sample(&mut changed, &mark_audible);
            frame.fill(sample);
        }
        changed
    }

    fn next_sample(&mut self, changed: &mut bool, mark_audible: &impl Fn() -> Audible) -> f32 {
        let Some(rate) = self.stream.as_ref().map(|s| s.rate) else { return 0.0 };
        if self.playing.is_none() {
            self.start_next(rate, changed, mark_audible);
        }
        let Some(stream) = &mut self.stream else { return 0.0 };
        let Some(playing) = &mut self.playing else {
            stream.quiet += 1;
            return 0.0;
        };
        let sample = playing.sound[playing.at] * playing.gain;
        playing.at += 1;
        if playing.stopped {
            playing.gain -= 1.0 / samples(FADE_OUT, rate) as f32;
        }
        if playing.at == playing.sound.len() || playing.gain <= 0.0 {
            self.playing = None;
            stream.quiet = 0;
            stream.quiet_since = Instant::now();
            *changed = true;
        }
        sample
    }

    /// Begin the next piece if it is ready and the pause before it is over.
    fn start_next(&mut self, rate: u32, changed: &mut bool, mark_audible: &impl Fn() -> Audible) {
        let Some(stream) = &self.stream else { return };
        let Some(next) = self.in_order().next().filter(|p| p.sound.is_some()) else { return };
        let pause = match stream.last {
            None => Duration::ZERO,
            Some((utterance, pause)) if utterance == next.utterance => pause.length(),
            // The rest of the sentence may only not be written yet.
            Some(_) if self.in_sentence() => SENTENCE_WAIT,
            Some(_) => Pause::Paragraph.length(),
        };
        if stream.quiet < samples(pause, rate) {
            return;
        }
        let id = next.id;
        let lane = if self.asides.front().is_some_and(|p| p.id == id) { &mut self.asides } else { &mut self.replies };
        let Some(Piece { utterance, pause, sound: Some(sound), .. }) = lane.pop_front() else { return };
        if let Some(stream) = &mut self.stream {
            stream.last = Some((utterance, pause));
            stream.audible.get_or_insert_with(mark_audible);
        }
        self.playing = Some(Playing { utterance, sound, at: 0, gain: 1.0, stopped: false });
        *changed = true;
        if let Some(u) = self.utterances.iter_mut().find(|u| u.id == utterance && !u.sounded) {
            u.sounded = true;
            self.first_sound = Some(u.began.elapsed());
        }
    }
}

fn samples(time: Duration, rate: u32) -> usize {
    (time.as_secs_f64() * rate as f64) as usize
}

impl Utterance {
    fn tell(self, outcome: Outcome) {
        if let Some(done) = self.done {
            let _ = done.send(outcome);
        }
    }
}

pub struct Trouble(pub Option<String>);

pub struct StreamState<'a>(&'a mut Stream);

impl StreamState<'_> {
    pub fn set_format(&mut self, rate: u32, channels: u16) {
        self.0.rate = rate.max(1);
        self.0.channels = channels.max(1) as usize;
        self.0.last_fill = Instant::now();
    }

    pub fn set_lost(&mut self, why: String) {
        self.0.lost.get_or_insert(why);
    }
}
