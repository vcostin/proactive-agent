//! Speak through the default output and tell when sound begins and ends.
//!
//! `cargo run --example speech_probe -- <models dir> <voice id> < pieces.json`, where the
//! input is `[{"at": 1200, "text": "Hello there.", "pause": "sentence"}, ...]` and `at` is
//! when the piece is known, in milliseconds after the first word of the reply. The model is
//! loaded `PREPARE` milliseconds (2000) before that word, or with the first piece if it is 0.

use std::io::Read;
use std::sync::Arc;
use std::time::{Duration, Instant};

use proactive_agent_lib::audio::{
    quiet_backend_probe_noise, DefaultOutput, PiperEngine, Speaker, SpeechLog, SpeechPiece, SupertonicEngine, Voices,
};

#[derive(serde::Deserialize)]
struct Timed {
    at: u64,
    #[serde(flatten)]
    piece: SpeechPiece,
}

struct Print(Instant);

impl SpeechLog for Print {
    fn log(&self, message: &str) {
        println!("{:>6} ms  {message}", self.0.elapsed().as_millis());
    }
    fn failed(&self, message: &str) {
        self.log(&format!("FAILED {message}"));
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    quiet_backend_probe_noise();
    let mut args = std::env::args().skip(1);
    let (Some(models), Some(voice)) = (args.next(), args.next()) else {
        anyhow::bail!("usage: speech_probe <models dir> <voice id> < pieces.json");
    };
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let pieces: Vec<Timed> = serde_json::from_str(&input)?;

    let tts = std::path::Path::new(&models).join("tts");
    let ort = std::path::Path::new(&models).join("../binaries/ort");
    let engines = Voices::new(vec![Arc::new(SupertonicEngine::new(&tts, ort)), Arc::new(PiperEngine::new(tts))], &voice);
    let early = std::env::var("PREPARE").ok().and_then(|ms| ms.parse().ok()).unwrap_or(2000);
    let start = Instant::now() + Duration::from_millis(early);
    let speaker = Speaker::new(engines, DefaultOutput, Print(start));
    if early > 0 {
        speaker.prepare(&voice, "");
        tokio::time::sleep_until(start.into()).await;
    }
    let gate = speaker.gate();
    let watching = tokio::spawn(async move {
        let mut audible = false;
        loop {
            if gate.is_audible() != audible {
                audible = !audible;
                println!("{:>6} ms  audible: {audible}", start.elapsed().as_millis());
                if !audible {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    });

    let count = pieces.len();
    let mut reply = None;
    for (i, Timed { at, piece }) in pieces.into_iter().enumerate() {
        tokio::time::sleep_until((start + Duration::from_millis(at)).into()).await;
        println!("{at:>6} ms  piece: {}", piece.text);
        let id = match reply {
            Some(id) => id,
            None => *reply.insert(speaker.begin_reply(&voice)?),
        };
        speaker.add(id, vec![piece], i + 1 == count)?;
    }
    tokio::time::timeout(Duration::from_secs(120), watching).await??;
    Ok(())
}
