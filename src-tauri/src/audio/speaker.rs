//! Speaks: has the pieces of a text turned into sound ahead of time, one after the other, and
//! plays them without gaps through one output stream. The order is up to [`SpeechQueue`].

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use tokio::sync::{oneshot, watch, Notify};

use super::language::Language;
use super::output::{Output, PlaybackGate, Source};
use super::playable::playable;
use super::speech_engine::{Voice, Voices};
use super::speech_queue::{Lane, Limits, Order, Outcome, Pause, SpeechPiece, SpeechQueue, Trouble};

/// Far more than a sentence. A guard, not something a reply runs into.
const MAX_PIECE_BYTES: usize = 4096;
/// An engine that takes longer for one piece will not come back.
const ENGINE_LIMIT: Duration = Duration::from_secs(60);

pub trait SpeechLog: Send + Sync {
    fn log(&self, message: &str);
    /// Something could not be spoken. Told once for each utterance.
    fn failed(&self, message: &str);
}

/// Debug events, and `speech_error` for the UI.
pub struct EventSpeechLog {
    app: tauri::AppHandle,
}

impl EventSpeechLog {
    pub fn new(app: tauri::AppHandle) -> Self {
        Self { app }
    }
}

impl SpeechLog for EventSpeechLog {
    fn log(&self, message: &str) {
        super::debug_event(&self.app, message.to_string());
    }

    fn failed(&self, message: &str) {
        use tauri::Emitter;
        self.log(&format!("TTS failed: {message}"));
        let _ = self.app.emit("speech_error", message);
    }
}

#[derive(Clone)]
pub struct Speaker(Arc<Inner>);

struct Inner {
    voices: Voices,
    output: Arc<dyn Output>,
    log: Box<dyn SpeechLog>,
    gate: Arc<PlaybackGate>,
    limits: Limits,
    queue: Mutex<SpeechQueue>,
    /// Something in the queue or the stream has changed.
    changed: Notify,
}

impl Speaker {
    pub fn new(voices: Voices, output: impl Output + 'static, log: impl SpeechLog + 'static) -> Self {
        Self::with_limits(voices, Arc::new(output), Box::new(log), Limits::default())
    }

    fn with_limits(voices: Voices, output: Arc<dyn Output>, log: Box<dyn SpeechLog>, limits: Limits) -> Self {
        Self(Arc::new(Inner {
            voices, output, log, limits,
            gate: Arc::default(),
            queue: Mutex::default(),
            changed: Notify::new(),
        }))
    }

    /// Tells the microphone when to be deaf.
    pub fn gate(&self) -> Arc<PlaybackGate> {
        self.0.gate.clone()
    }

    /// A reply to `message` will probably have to be read aloud soon. Returns at once.
    pub fn prepare(&self, voice_id: &str, message: &str) {
        if let Some(language) = Language::detect(message) {
            self.0.queue().language = Some(language);
        }
        // Without a voice, speaking will say so.
        let Ok(voice) = self.0.voices.find(voice_id) else { return };
        let speaker = self.0.clone();
        tokio::spawn(async move {
            if let Err(e) = voice.engine.prepare().await {
                speaker.log.log(&format!("TTS: could not get ready: {e:#}"));
            }
        });
    }

    /// A reply that will arrive in pieces. Ends the reply before it.
    pub fn begin_reply(&self, voice_id: &str) -> Result<u64> {
        self.0.begin(Lane::Reply, voice_id, None)
    }

    /// The next pieces of an utterance. They are dropped if it was ended meanwhile.
    pub fn add(&self, utterance: u64, pieces: Vec<SpeechPiece>, last: bool) -> Result<()> {
        if pieces.iter().any(|p| p.text.len() > MAX_PIECE_BYTES) {
            bail!("a piece of speech is longer than {MAX_PIECE_BYTES} bytes");
        }
        let pieces = pieces.into_iter().filter(|p| !p.text.trim().is_empty()).collect();
        let mut queue = self.0.queue();
        if queue.add(utterance, pieces, last) {
            let stream = queue.open_stream();
            tokio::spawn(self.0.clone().run_stream(stream));
        }
        drop(queue);
        self.0.changed.notify_one();
        Ok(())
    }

    /// A message of its own, such as a reminder: spoken as soon as the sentence under way is over.
    pub fn say_next(&self, voice_id: &str, pieces: Vec<SpeechPiece>) -> Result<()> {
        let id = self.0.begin(Lane::Aside, voice_id, None)?;
        self.add(id, pieces, true)
    }

    /// Speak a sample in place of a reply. Returns when it has been played or was ended.
    pub async fn preview(&self, voice_id: &str, sample: &str) -> Result<()> {
        let (done, outcome) = oneshot::channel();
        let id = self.0.begin(Lane::Reply, voice_id, Some(done))?;
        self.add(id, vec![SpeechPiece { text: sample.into(), pause: Pause::Sentence }], true)?;
        outcome.await?.map_err(|e| anyhow!(e))
    }

    /// Silence at once, also for reminders.
    pub fn stop(&self) {
        self.0.stop(true);
    }

    pub fn stop_reply(&self) {
        self.0.stop(false);
    }
}

type Making = Pin<Box<dyn Future<Output = Result<Vec<f32>>> + Send>>;

impl Inner {
    fn queue(&self) -> MutexGuard<'_, SpeechQueue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn begin(&self, lane: Lane, voice_id: &str, done: Option<oneshot::Sender<Outcome>>) -> Result<u64> {
        let voice = self.voices.find(voice_id)?;
        if voice.id != voice_id {
            self.log.log(&format!("TTS: the voice '{voice_id}' is not installed, using '{}'", voice.id));
        }
        let id = self.queue().begin(lane, voice, done);
        self.changed.notify_one();
        Ok(id)
    }

    fn stop(&self, asides_too: bool) {
        self.queue().stop(asides_too);
        self.changed.notify_one();
    }

    /// Owns one output stream from opening to closing, and makes the sound for it.
    async fn run_stream(self: Arc<Self>, id: u64) {
        let (rate_known, rate) = watch::channel(0);
        let source = Arc::new(StreamSource { speaker: self.clone(), stream: id, rate_known });
        // A stream has to stay on one thread. If opening or closing hangs, only that thread does.
        let (_close, closed) = std::sync::mpsc::channel::<()>();
        let output = self.output.clone();
        let thread = std::thread::Builder::new().name("speech-output".into()).spawn(move || {
            match output.open(source.clone()) {
                Ok(_stream) => {
                    let _ = closed.recv();
                }
                Err(e) => source.lost(format!("{e:#}")),
            }
        });
        if let Err(e) = thread {
            if let Some(mut s) = self.queue().stream(id) {
                s.set_lost(e.to_string());
            }
        }

        let _forget = ForgetStream(&self, id);
        let mut making: Option<(u64, Making)> = None;
        loop {
            let first_sound = self.queue().take_first_sound();
            if let Some(after) = first_sound {
                self.log.log(&format!("TTS: first sound after {} ms", after.as_millis()));
            }
            {
                let mut queue = self.queue();
                if let Some(Trouble(why)) = queue.stream_trouble(&self.limits) {
                    drop(queue);
                    return why.iter().for_each(|why| self.log.failed(why));
                }
                if queue.stream_is_over(&self.limits) {
                    return;
                }
                // Dropping the work ends it.
                if making.as_ref().is_some_and(|(piece, _)| !queue.wants(*piece)) {
                    making = None;
                }
                if making.is_none() {
                    making = queue
                        .next_order()
                        .map(|Order { piece, text, language, voice }| (piece, make(text, language, voice, rate.clone())));
                }
            }
            let work = async {
                match &mut making {
                    Some((piece, work)) => (*piece, work.await),
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                (piece, sound) = work => {
                    making = None;
                    let error = self.queue().made(piece, sound);
                    if let Some(error) = error {
                        self.log.failed(&error);
                    }
                }
                _ = self.changed.notified() => {}
                // Time passes without anything happening: pauses end, devices disappear.
                _ = tokio::time::sleep(Duration::from_millis(50)) => {}
            }
        }
    }
}

/// If an engine panics, the microphone must not stay deaf, nor the next reply silent.
struct ForgetStream<'a>(&'a Inner, u64);

impl Drop for ForgetStream<'_> {
    fn drop(&mut self) {
        let mut queue = self.0.queue();
        if let Some(mut stream) = queue.stream(self.1) {
            stream.set_lost("speaking ended unexpectedly".into());
            queue.stream_trouble(&self.0.limits);
        }
    }
}

fn make(text: String, language: Language, voice: Voice, mut rate: watch::Receiver<u32>) -> Making {
    Box::pin(async move {
        let pcm = tokio::time::timeout(ENGINE_LIMIT, voice.engine.synthesize(&text, language, &voice.id))
            .await
            .map_err(|_| anyhow!("The voice '{}' took too long.", voice.id))??;
        // The device opens meanwhile.
        let rate = rate.wait_for(|rate| *rate > 0).await.ok().map(|rate| *rate);
        // It could not be opened, which ends the stream and this work with it.
        let Some(rate) = rate else { return std::future::pending().await };
        tokio::task::spawn_blocking(move || playable(&pcm, rate)).await?
    })
}

/// Connects one output stream with the queue.
struct StreamSource {
    speaker: Arc<Inner>,
    stream: u64,
    rate_known: watch::Sender<u32>,
}

impl Source for StreamSource {
    fn start(&self, rate: u32, channels: u16) {
        if let Some(mut s) = self.speaker.queue().stream(self.stream) {
            s.set_format(rate, channels);
        }
        self.rate_known.send_replace(rate);
    }

    fn fill(&self, out: &mut [f32]) {
        let gate = &self.speaker.gate;
        let changed = self.speaker.queue().fill(self.stream, out, || gate.mark_audible());
        if changed {
            self.speaker.changed.notify_one();
        }
    }

    fn lost(&self, why: String) {
        if let Some(mut s) = self.speaker.queue().stream(self.stream) {
            s.set_lost(why);
        }
        self.speaker.changed.notify_one();
    }
}

#[cfg(test)]
#[path = "speaker_tests.rs"]
mod tests;
