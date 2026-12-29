//! What turns text into sound. An engine only computes: playing is up to [`super::speaker`].

use std::sync::Arc;

use anyhow::{bail, Result};
use async_trait::async_trait;

use super::language::Language;

/// Sound as an engine made it. With several channels, their samples alternate.
#[derive(Debug, Clone, PartialEq)]
pub struct Pcm {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub channels: u16,
}

#[async_trait]
pub trait SpeechEngine: Send + Sync {
    /// This voice belongs to the engine, and its files are there.
    fn has_voice(&self, voice_id: &str) -> bool;

    /// There will soon be something to say. An engine that has to load first can do it now.
    async fn prepare(&self) -> Result<()> {
        Ok(())
    }

    /// Say `text`, one or a few sentences of plain text, with a voice the engine has.
    ///
    /// `language` is what the text is written in, as far as can be told. An engine whose voices
    /// have one language only can ignore it.
    ///
    /// The future is dropped when the speech is no longer wanted, and that has to end the
    /// work. It must not block the thread it runs on: an engine that computes in this process
    /// can use [`super::kept_loaded::KeptLoaded`].
    async fn synthesize(&self, text: &str, language: Language, voice_id: &str) -> Result<Pcm>;
}

/// An engine together with one of its voices.
#[derive(Clone)]
pub struct Voice {
    pub id: String,
    pub engine: Arc<dyn SpeechEngine>,
}

/// All engines. The only place that decides which one speaks.
pub struct Voices {
    engines: Vec<Arc<dyn SpeechEngine>>,
    default_voice: String,
}

impl Voices {
    /// `default_voice` speaks when the chosen voice is not installed.
    pub fn new(engines: Vec<Arc<dyn SpeechEngine>>, default_voice: &str) -> Self {
        Self { engines, default_voice: default_voice.to_string() }
    }

    pub fn find(&self, voice_id: &str) -> Result<Voice> {
        for id in [voice_id, &self.default_voice] {
            if let Some(engine) = self.engines.iter().find(|e| e.has_voice(id)) {
                return Ok(Voice { id: id.to_string(), engine: engine.clone() });
            }
        }
        bail!("The voice '{voice_id}' is not installed. Choose another one in Settings, or open Setup repair.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Knows(&'static [&'static str]);

    #[async_trait]
    impl SpeechEngine for Knows {
        fn has_voice(&self, voice_id: &str) -> bool {
            self.0.contains(&voice_id)
        }
        async fn synthesize(&self, _: &str, _: Language, _: &str) -> Result<Pcm> {
            Ok(Pcm { samples: vec![], sample_rate: self.0.len() as u32, channels: 1 })
        }
    }

    #[tokio::test]
    async fn the_voice_decides_which_engine_speaks() {
        let voices = Voices::new(vec![Arc::new(Knows(&["a"])), Arc::new(Knows(&["b", "c"]))], "a");
        for (asked, id, engine) in [("a", "a", 1), ("c", "c", 2), ("removed", "a", 1)] {
            let voice = voices.find(asked).unwrap();
            assert_eq!(voice.id, id);
            assert_eq!(voice.engine.synthesize("", Language::English, id).await.unwrap().sample_rate, engine);
        }
        let none = Voices::new(vec![Arc::new(Knows(&["b"]))], "a");
        assert!(none.find("x").err().unwrap().to_string().contains("'x' is not installed"));
    }
}
