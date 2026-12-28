//! Verification for voice files that `audio::piper_download` fetches on demand.

use std::path::Path;

use super::download::sha256_file;
use crate::platform::pins::VOICE_FILES;

/// Check a file downloaded from `url` against its pin. Every curated voice is
/// pinned, so an unpinned URL is an error.
pub fn verify_voice_download(url: &str, file: &Path) -> Result<(), String> {
    let pin = VOICE_FILES
        .iter()
        .find(|p| p.url == url)
        .ok_or_else(|| format!("no pinned checksum for {url}"))?;
    let actual = sha256_file(file).map_err(|e| format!("read downloaded voice: {e}"))?;
    if actual != pin.sha256 {
        return Err("the downloaded voice did not match the expected contents".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::piper_download::curated_voice_download_urls;

    #[test]
    fn every_curated_voice_file_is_pinned() {
        for voice in crate::audio::list_curated_piper_voices(Path::new("/nonexistent")) {
            let (onnx, json) = curated_voice_download_urls(&voice.id).unwrap();
            for url in [onnx, json] {
                assert!(VOICE_FILES.iter().any(|p| p.url == url), "{url}");
            }
        }
    }

    #[test]
    fn wrong_contents_are_rejected() {
        let file = std::env::temp_dir().join(format!("pa-voice-{}", uuid::Uuid::new_v4()));
        std::fs::write(&file, b"not the voice").unwrap();
        assert!(verify_voice_download(VOICE_FILES[0].url, &file).is_err());
        assert!(verify_voice_download("https://example.invalid/x", &file).is_err());
        std::fs::remove_file(file).unwrap();
    }
}
