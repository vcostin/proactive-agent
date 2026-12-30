//! Curated Piper voice catalog and installed detection.
//!
//! Lists the locked P0 shortlist with human-readable labels/locale and
//! reports whether each voice’s `.onnx` + `.onnx.json` pair is present
//! under the models/tts directory.

use std::path::Path;

use super::piper_voice::piper_voice_pair_present;

/// Static curated entry (id / label / locale / HF path stem) for the locked P0 shortlist.
struct CuratedMeta {
    id: &'static str,
    label: &'static str,
    locale: &'static str,
    /// Path under `rhasspy/piper-voices` `v1.0.0` without file extension.
    /// e.g. `en/en_US/joe/medium/en_US-joe-medium`
    hf_stem: &'static str,
}

/// Locked P0 Piper shortlist — order is the picker order.
const CURATED: &[CuratedMeta] = &[
    CuratedMeta {
        id: "en_US-lessac-medium",
        label: "Lessac",
        locale: "en_US",
        hf_stem: "en/en_US/lessac/medium/en_US-lessac-medium",
    },
    CuratedMeta {
        id: "en_US-joe-medium",
        label: "Joe",
        locale: "en_US",
        hf_stem: "en/en_US/joe/medium/en_US-joe-medium",
    },
    CuratedMeta {
        id: "en_US-kristin-medium",
        label: "Kristin",
        locale: "en_US",
        hf_stem: "en/en_US/kristin/medium/en_US-kristin-medium",
    },
    CuratedMeta {
        id: "en_US-bryce-medium",
        label: "Bryce",
        locale: "en_US",
        hf_stem: "en/en_US/bryce/medium/en_US-bryce-medium",
    },
    CuratedMeta {
        id: "en_US-sam-medium",
        label: "Sam",
        locale: "en_US",
        hf_stem: "en/en_US/sam/medium/en_US-sam-medium",
    },
    CuratedMeta {
        id: "en_GB-cori-medium",
        label: "Cori",
        locale: "en_GB",
        hf_stem: "en/en_GB/cori/medium/en_GB-cori-medium",
    },
];

/// How the picker groups the voices, one group for each engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VoiceKind {
    /// Supertonic.
    Natural,
    /// Piper.
    Simple,
}

/// One voice as shown to callers (picker, tests, download).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CuratedPiperVoice {
    pub id: String,
    pub label: String,
    /// What tells it apart: "US accent", "Woman".
    pub about: String,
    pub kind: VoiceKind,
    /// English names of the languages it speaks.
    pub languages: Vec<&'static str>,
    pub installed: bool,
    /// What is still to be downloaded.
    pub download_bytes: u64,
    /// The user has to agree to the license of the model before the download.
    pub needs_consent: bool,
}

/// Curated P0 catalog with installed state for files under `tts_dir`.
pub fn list_curated_piper_voices(tts_dir: &Path) -> Vec<CuratedPiperVoice> {
    CURATED
        .iter()
        .map(|meta| CuratedPiperVoice {
            id: meta.id.to_string(),
            label: meta.label.to_string(),
            about: if meta.locale == "en_GB" { "British accent" } else { "American accent" }.to_string(),
            kind: VoiceKind::Simple,
            languages: vec!["English"],
            installed: piper_voice_pair_present(tts_dir, meta.id),
            download_bytes: if piper_voice_pair_present(tts_dir, meta.id) { 0 } else { pinned_bytes(meta.id) },
            needs_consent: false,
        })
        .collect()
}

/// The size of both files of a voice.
fn pinned_bytes(id: &str) -> u64 {
    let of_voice = |url: &str| url.rsplit('/').next().is_some_and(|name| name.split(".onnx").next() == Some(id));
    crate::platform::pins::VOICE_FILES.iter().filter(|pin| of_voice(pin.url)).map(|pin| pin.size).sum()
}

/// Whether `id` is on the locked P0 curated shortlist.
pub fn is_curated_piper_voice_id(id: &str) -> bool {
    CURATED.iter().any(|m| m.id == id)
}

/// Hugging Face path stem for a curated id (no extension), if curated.
pub fn curated_voice_hf_stem(id: &str) -> Option<&'static str> {
    CURATED.iter().find(|m| m.id == id).map(|m| m.hf_stem)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("pa-piper-catalog-{label}-{nanos}"))
    }

    fn write_voice_pair(tts_dir: &Path, id: &str) {
        fs::create_dir_all(tts_dir).unwrap();
        fs::write(tts_dir.join(format!("{id}.onnx")), b"onnx").unwrap();
        fs::write(tts_dir.join(format!("{id}.onnx.json")), b"{}").unwrap();
    }

    fn entry<'a>(catalog: &'a [CuratedPiperVoice], id: &str) -> &'a CuratedPiperVoice {
        catalog
            .iter()
            .find(|v| v.id == id)
            .unwrap_or_else(|| panic!("missing curated id {id}"))
    }

    #[test]
    fn curated_catalog_exposes_p0_ids_with_labels_and_locale() {
        let root = unique_temp("meta");
        let tts = root.join("tts");
        fs::create_dir_all(&tts).unwrap();

        let catalog = list_curated_piper_voices(&tts);
        let by_id: Vec<_> = catalog.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(
            by_id,
            [
                "en_US-lessac-medium",
                "en_US-joe-medium",
                "en_US-kristin-medium",
                "en_US-bryce-medium",
                "en_US-sam-medium",
                "en_GB-cori-medium",
            ]
        );

        let lessac = entry(&catalog, "en_US-lessac-medium");
        assert_eq!(lessac.label, "Lessac");
        assert_eq!(lessac.about, "American accent");
        assert_eq!(lessac.download_bytes, 63_201_294 + 4_885);

        assert_eq!(entry(&catalog, "en_US-joe-medium").label, "Joe");
        assert_eq!(entry(&catalog, "en_US-kristin-medium").label, "Kristin");
        assert_eq!(entry(&catalog, "en_US-bryce-medium").label, "Bryce");
        assert_eq!(entry(&catalog, "en_US-sam-medium").label, "Sam");

        let cori = entry(&catalog, "en_GB-cori-medium");
        assert_eq!(cori.label, "Cori");
        assert_eq!(cori.about, "British accent");
        assert!(catalog.iter().all(|v| v.languages == ["English"] && v.download_bytes > 60_000_000));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_tts_dir_reports_all_voices_available_not_installed() {
        let root = unique_temp("empty");
        let tts = root.join("tts");
        fs::create_dir_all(&tts).unwrap();

        let catalog = list_curated_piper_voices(&tts);
        assert!(
            catalog.iter().all(|v| !v.installed),
            "no voice pair present → none installed"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn default_lessac_reports_installed_when_pair_present() {
        let root = unique_temp("lessac");
        let tts = root.join("tts");
        write_voice_pair(&tts, "en_US-lessac-medium");

        let catalog = list_curated_piper_voices(&tts);
        assert!(
            entry(&catalog, "en_US-lessac-medium").installed,
            "lessac onnx+json should count as installed"
        );
        assert!(
            !entry(&catalog, "en_US-joe-medium").installed,
            "other curated voices stay available-only"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn installed_requires_both_onnx_and_json() {
        let root = unique_temp("onnx-only");
        let tts = root.join("tts");
        fs::create_dir_all(&tts).unwrap();
        fs::write(tts.join("en_US-joe-medium.onnx"), b"onnx").unwrap();

        let catalog = list_curated_piper_voices(&tts);
        assert!(
            !entry(&catalog, "en_US-joe-medium").installed,
            "onnx without json must not count as installed"
        );

        fs::write(tts.join("en_US-joe-medium.onnx.json"), b"{}").unwrap();
        let catalog = list_curated_piper_voices(&tts);
        assert!(
            entry(&catalog, "en_US-joe-medium").installed,
            "onnx+json pair should count as installed"
        );

        let _ = fs::remove_dir_all(&root);
    }
}
