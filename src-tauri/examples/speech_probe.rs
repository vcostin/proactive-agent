//! Speak through the default output and tell when sound begins and ends.
//!
//! `cargo run --example speech_probe -- <models dir> <voice id> < pieces.json`, where the
//! input is `[{"at": 1200, "text": "Hello there.", "pause": "sentence"}, ...]` and `at` is
//! when the piece is known, in milliseconds after the first word of the reply.

use std::io::Read;
use std::sync::Arc;
use std::time::{Duration, Instant};

use proactive_agent_lib::audio::{
    quiet_backend_probe_noise, DefaultOutput, PiperEngine, Speaker, SpeechLog, SpeechPiece, Voices,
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

    let start = Instant::now();
    let engine = Arc::new(PiperEngine::new(std::path::Path::new(&models).join("tts")));
    let speaker = Speaker::new(Voices::new(vec![engine], &voice), DefaultOutput, Print(start));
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
