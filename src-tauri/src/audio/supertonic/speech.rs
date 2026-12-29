//! Supertonic as one of the engines of the app.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, Result};
use async_trait::async_trait;

use super::engine::{Supertonic, SAMPLE_RATE};
use super::{files, voices};
use crate::audio::kept_loaded::KeptLoaded;
use crate::audio::language::Language;
use crate::audio::speech_engine::{Pcm, SpeechEngine};

/// Long enough for a conversation with pauses to go on without loading again.
const IDLE: Duration = Duration::from_secs(5 * 60);

pub struct SupertonicEngine {
    dir: PathBuf,
    model: KeptLoaded<Supertonic>,
}

impl SupertonicEngine {
    /// `tts_dir` is `models/tts`. Loads nothing yet.
    pub fn new(tts_dir: &Path, ort_lib_dir: PathBuf) -> Self {
        let dir = files::dir(tts_dir);
        let from = dir.clone();
        let model = KeptLoaded::new(IDLE, move || {
            // Without this, a file damaged on disk would count as installed forever.
            Supertonic::load(&from, &ort_lib_dir).map_err(|e| files::explain_failure(&from, &files::MODEL, e))
        });
        Self { dir, model }
    }
}

#[async_trait]
impl SpeechEngine for SupertonicEngine {
    fn has_voice(&self, voice_id: &str) -> bool {
        voices::find(voice_id).is_some_and(|voice| files::installed(&self.dir, voice))
    }

    async fn prepare(&self) -> Result<()> {
        self.model.run(|_, _| Ok(())).await
    }

    async fn synthesize(&self, text: &str, language: Language, voice_id: &str) -> Result<Pcm> {
        let voice = voices::find(voice_id).ok_or_else(|| anyhow!("unknown voice: {voice_id}"))?;
        let text = text.to_string();
        let samples = self.model.run(move |model, cancelled| model.synthesize(&text, language, voice, cancelled)).await?;
        Ok(Pcm { samples, sample_rate: SAMPLE_RATE, channels: 1 })
    }
}
