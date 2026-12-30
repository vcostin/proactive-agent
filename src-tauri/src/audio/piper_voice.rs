//! Which Piper voices are there. A voice is usable only when both `{id}.onnx` and
//! `{id}.onnx.json` exist under `models/tts/`.

use std::path::Path;

/// Whether both `{id}.onnx` and `{id}.onnx.json` exist under `tts_dir`.
pub fn piper_voice_pair_present(tts_dir: &Path, id: &str) -> bool {
    if id.is_empty() {
        return false;
    }
    let onnx_path = tts_dir.join(format!("{id}.onnx"));
    let json_path = tts_dir.join(format!("{id}.onnx.json"));
    onnx_path.is_file() && json_path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_voice_needs_both_files() {
        let tts = std::env::temp_dir().join(format!("pa-piper-voice-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tts).unwrap();
        fs::write(tts.join("a.onnx"), b"onnx").unwrap();
        assert!(!piper_voice_pair_present(&tts, "a"));
        fs::write(tts.join("a.onnx.json"), b"{}").unwrap();
        assert!(piper_voice_pair_present(&tts, "a"));
        assert!(!piper_voice_pair_present(&tts, ""));
        let _ = fs::remove_dir_all(&tts);
    }
}
