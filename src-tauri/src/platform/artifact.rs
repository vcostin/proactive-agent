//! App-managed artifact definitions and verify/"ready?" rules.

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::pins::Pin;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactRoot {
    /// Under the app binaries directory (sidecars, STT assets).
    Binaries,
    /// Under the models directory (embed GGUF, TTS voice files).
    Models,
}

/// How to unpack a release archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveLayout {
    /// llama.cpp: the server and its libraries; other tools are left out.
    Llama,
    /// Piper: everything, including `espeak-ng-data/`.
    Piper,
    /// ONNX Runtime: the shared libraries in `lib/`.
    OnnxRuntime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactSource {
    /// Downloaded and placed as is.
    File(Pin),
    /// Downloaded and unpacked into a directory the artifact owns.
    Archive(Pin, ArchiveLayout),
    /// No pinned download exists for this platform.
    Manual,
}

impl ArtifactSource {
    pub fn pin(&self) -> Option<&Pin> {
        match self {
            Self::File(pin) | Self::Archive(pin, _) => Some(pin),
            Self::Manual => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyRule {
    /// Path exists as a file.
    Exists,
    /// Sidecar usability gate (size + executable bit / Windows size floor).
    SidecarUsable,
    /// Directory `relative_dir` under root contains at least one shared library (.so / .dll).
    SharedLibPresent,
}

/// One app-managed artifact owned by a Platform module.
#[derive(Debug, Clone, Copy)]
pub struct ArtifactDef {
    pub id: &'static str,
    pub root: ArtifactRoot,
    /// Directory relative to the chosen root (may be "").
    pub relative_dir: &'static str,
    /// Destination filename (or sidecar logical name resolved via `sidecar_filename`).
    pub filename: &'static str,
    /// When true, `filename` is a logical sidecar name (`llama-server`) not a literal file.
    pub sidecar_name: bool,
    pub source: ArtifactSource,
    pub verify: VerifyRule,
    /// Required for Core agent main-UI readiness.
    pub required_for_core: bool,
    /// Part of Host STT (mic → text) path.
    pub required_for_stt: bool,
}

#[derive(Debug, Clone)]
pub struct LayoutRoots {
    pub binaries: PathBuf,
    pub models: PathBuf,
}

impl LayoutRoots {
    fn base(&self, def: &ArtifactDef) -> &Path {
        match def.root {
            ArtifactRoot::Binaries => &self.binaries,
            ArtifactRoot::Models => &self.models,
        }
    }

    /// The directory an artifact is installed into. A sidecar gets one named
    /// after its short name (`llama-server` → `llama/`).
    pub fn install_dir(&self, def: &ArtifactDef) -> PathBuf {
        let mut dir = self.base(def).to_path_buf();
        if !def.relative_dir.is_empty() {
            dir.push(def.relative_dir);
        }
        if def.sidecar_name {
            dir.push(def.filename.split('-').next().unwrap_or(def.filename));
        }
        dir
    }

    pub fn resolve(&self, def: &ArtifactDef) -> PathBuf {
        if def.sidecar_name {
            let triple_name = crate::sidecar_filename(def.filename);
            let nested = self.install_dir(def).join(&triple_name);
            if nested.exists() {
                return nested;
            }
            let alt = self.base(def).join(def.filename).join(&triple_name);
            if alt.exists() {
                return alt;
            }
            return nested;
        }
        self.install_dir(def).join(def.filename)
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct VerifyStatus {
    pub id: String,
    pub ready: bool,
    pub path: String,
}

/// Whether the artifact is present and usable, whatever its version.
pub fn artifact_ready(def: &ArtifactDef, roots: &LayoutRoots) -> bool {
    match def.verify {
        VerifyRule::Exists => roots.resolve(def).is_file(),
        VerifyRule::SidecarUsable => crate::sidecar_file_usable(&roots.resolve(def)),
        VerifyRule::SharedLibPresent => {
            let Ok(rd) = std::fs::read_dir(roots.install_dir(def)) else {
                return false;
            };
            rd.filter_map(Result::ok).any(|e| {
                let name = e.file_name();
                let s = name.to_string_lossy();
                e.file_type().map(|t| t.is_file()).unwrap_or(false)
                    && (s.contains(".so") || s.ends_with(".dll") || s.ends_with(".dylib"))
            })
        }
    }
}

pub fn verify_catalog(artifacts: &[ArtifactDef], roots: &LayoutRoots) -> Vec<VerifyStatus> {
    artifacts
        .iter()
        .map(|def| VerifyStatus {
            id: def.id.to_string(),
            ready: artifact_ready(def, roots),
            path: roots.resolve(def).to_string_lossy().into_owned(),
        })
        .collect()
}

/// Look up an artifact by id in a catalog.
pub fn find_artifact<'a>(artifacts: &'a [ArtifactDef], id: &str) -> Option<&'a ArtifactDef> {
    artifacts.iter().find(|a| a.id == id)
}
