//! The voices of both engines in one list, for Settings.

use std::path::Path;

use super::piper_catalog::{self, CuratedPiperVoice};
use super::supertonic::voices;

/// The natural ones first.
pub fn list_voices(tts_dir: &Path) -> Vec<CuratedPiperVoice> {
    let mut all = voices::list(tts_dir);
    all.extend(piper_catalog::list_curated_piper_voices(tts_dir));
    all
}

/// Whether a voice may be chosen: the app offers it, and its files are there.
pub fn ensure_selectable(tts_dir: &Path, voice_id: &str) -> Result<(), String> {
    match list_voices(tts_dir).into_iter().find(|v| v.id == voice_id) {
        None => Err(format!("unknown voice: {voice_id}")),
        Some(voice) if !voice.installed => {
            Err(format!("The voice {} is not installed. Download it first.", voice.label))
        }
        Some(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::piper_catalog::VoiceKind;
    use crate::constants::TTS_DEFAULT_VOICE_ID;

    #[test]
    fn both_engines_are_in_the_list_and_ids_and_names_are_unique() {
        let voices = list_voices(Path::new("/nonexistent"));
        let kinds: Vec<_> = voices.iter().map(|v| v.kind).collect();
        assert_eq!(kinds, [[VoiceKind::Natural; 8].as_slice(), &[VoiceKind::Simple; 6]].concat());
        for (i, voice) in voices.iter().enumerate() {
            assert!(!voice.installed && voice.download_bytes > 0, "{}", voice.id);
            assert!(voices[..i].iter().all(|v| v.id != voice.id && v.label != voice.label), "{}", voice.id);
            assert_eq!(voice.needs_consent, voice.kind == VoiceKind::Natural);
        }
        assert!(voices.iter().any(|v| v.id == TTS_DEFAULT_VOICE_ID));
    }

    #[test]
    fn only_an_installed_voice_can_be_chosen() {
        let tts = std::env::temp_dir().join(format!("pa-voices-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tts).unwrap();
        let id = TTS_DEFAULT_VOICE_ID;
        assert!(ensure_selectable(&tts, id).unwrap_err().contains("Lessac is not installed"));
        assert!(ensure_selectable(&tts, "supertonic-3-F1").unwrap_err().contains("not installed"));
        assert!(ensure_selectable(&tts, "removed").unwrap_err().contains("unknown"));
        std::fs::write(tts.join(format!("{id}.onnx")), "x").unwrap();
        std::fs::write(tts.join(format!("{id}.onnx.json")), "{}").unwrap();
        assert!(ensure_selectable(&tts, id).is_ok());
        std::fs::remove_dir_all(tts).unwrap();
    }
}
