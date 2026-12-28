//! Curated chat models: what is offered, what is installed, what to preselect.

use std::path::Path;

pub use super::chat_model_list::CHAT_MODELS;
use super::download::{self, DownloadError, Job};
use crate::platform::pins::Pin;

#[derive(Debug, Clone, Copy)]
pub struct ChatModel {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub file_name: &'static str,
    pub min_gpu_gib: u64,
    pub recommended: bool,
    pub pin: Pin,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ChatModelInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub size_bytes: u64,
    pub recommended: bool,
    /// `None` when the graphics memory is unknown.
    pub fits: Option<bool>,
    pub installed: bool,
    /// Where the file is, or will be.
    pub path: String,
    /// Bytes already downloaded and waiting to be resumed.
    pub partial_bytes: u64,
}

pub fn find(id: &str) -> Option<&'static ChatModel> {
    CHAT_MODELS.iter().find(|m| m.id == id)
}

fn fits(model: &ChatModel, gpu_bytes: u64) -> bool {
    gpu_bytes >= model.min_gpu_gib << 30
}

/// The model to select for the user: the recommended one if it fits, otherwise
/// the largest that does. `None` when graphics memory is unknown.
pub fn preselect(models: &[ChatModel], gpu_bytes: Option<u64>) -> Option<&'static str> {
    let gpu = gpu_bytes?;
    let fitting = || models.iter().filter(|m| fits(m, gpu));
    fitting()
        .find(|m| m.recommended)
        .or_else(|| fitting().max_by_key(|m| m.pin.size))
        .or_else(|| models.iter().min_by_key(|m| m.pin.size))
        .map(|m| m.id)
}

pub fn list(models_dir: &Path, gpu_bytes: Option<u64>) -> Vec<ChatModelInfo> {
    CHAT_MODELS
        .iter()
        .map(|m| {
            let path = models_dir.join(m.file_name);
            ChatModelInfo {
                id: m.id,
                name: m.name,
                description: m.description,
                size_bytes: m.pin.size,
                recommended: m.recommended,
                fits: gpu_bytes.map(|gpu| fits(m, gpu)),
                installed: std::fs::metadata(&path).is_ok_and(|f| f.len() == m.pin.size),
                partial_bytes: download::partial_bytes(&path, &m.pin),
                path: path.to_string_lossy().into_owned(),
            }
        })
        .collect()
}

/// Download `model` into `models_dir` (or finish an earlier attempt).
/// Returns the path of the finished file.
pub async fn download_model(
    model: &ChatModel,
    models_dir: &Path,
    job: &Job,
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<std::path::PathBuf, DownloadError> {
    let dest = models_dir.join(model.file_name);
    let present = std::fs::metadata(&dest).is_ok_and(|f| f.len() == model.pin.size)
        && download::hash_of(&dest).await? == model.pin.sha256;
    if !present {
        download::fetch(&download::client()?, &model.pin, &dest, job, progress).await?;
    }
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    #[test]
    fn exactly_one_model_is_recommended_and_ids_are_unique() {
        assert_eq!(CHAT_MODELS.iter().filter(|m| m.recommended).count(), 1);
        assert!((3..=4).contains(&CHAT_MODELS.len()));
        for m in CHAT_MODELS {
            assert_eq!(CHAT_MODELS.iter().filter(|o| o.id == m.id).count(), 1);
            assert_eq!(m.pin.sha256.len(), 64, "{}", m.id);
            assert!(m.file_name.ends_with(".gguf"));
            assert!(m.pin.url.ends_with(m.file_name), "{}", m.id);
        }
    }

    #[test]
    fn preselects_only_what_fits() {
        let pick = |gpu| preselect(CHAT_MODELS, gpu);
        let recommended = CHAT_MODELS.iter().find(|m| m.recommended).unwrap();
        assert_eq!(pick(None), None);
        assert_eq!(pick(Some(24 * GIB)), Some(recommended.id));
        // A built-in GPU gets the smallest model.
        assert_eq!(pick(Some(GIB / 2)), Some("gemma-4-e4b"));
        for gib in [8, 12, 16, 24] {
            let chosen = find(pick(Some(gib * GIB)).unwrap()).unwrap();
            assert!(fits(chosen, gib * GIB), "{} on {gib} GiB", chosen.id);
        }
    }

    #[test]
    fn a_sixteen_gib_card_that_reports_slightly_less_still_counts() {
        assert!(fits(find("qwen-3.8-27b-small").unwrap(), 17_163_091_968));
        assert!(!fits(find("qwen-3.8-27b").unwrap(), 17_163_091_968));
    }
}
