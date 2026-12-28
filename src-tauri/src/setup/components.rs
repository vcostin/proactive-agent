//! The groups of downloads the Setup Wizard offers, in plain words.

use super::download::{self, DownloadError, Job};
use super::install::{self, InstallState};
use crate::platform::{find_artifact, ArtifactDef, ArtifactRoot, LayoutRoots};

pub struct Component {
    pub id: &'static str,
    pub title: &'static str,
    pub purpose: &'static str,
    /// The app cannot chat without it.
    pub required: bool,
    pub artifact_ids: &'static [&'static str],
}

pub const COMPONENTS: &[Component] = &[
    Component {
        id: "engine",
        title: "Chat engine",
        purpose: "The program that runs the AI model on your computer. Needed to chat.",
        required: true,
        artifact_ids: &["llama-server"],
    },
    Component {
        id: "memory",
        title: "Memory search",
        purpose: "Lets the assistant find things you told it earlier.",
        required: false,
        artifact_ids: &["embed-model"],
    },
    Component {
        id: "voice-input",
        title: "Voice typing",
        purpose: "Turns what you say into text. Skip it if you only want to type.",
        required: false,
        artifact_ids: &["onnxruntime", "stt-encoder", "stt-decoder", "stt-vocab"],
    },
    Component {
        id: "voice-output",
        title: "Spoken replies",
        purpose: "Lets the assistant read its replies aloud.",
        required: false,
        artifact_ids: &["piper", "tts-voice", "tts-voice-config"],
    },
];

#[derive(Debug, Clone, serde::Serialize)]
pub struct ComponentInfo {
    pub id: &'static str,
    pub title: &'static str,
    pub purpose: &'static str,
    pub required: bool,
    pub state: InstallState,
    /// Still to download; 0 when ready.
    pub download_bytes: u64,
    /// False when this OS has no download for part of it.
    pub downloadable: bool,
}

pub fn find(id: &str) -> Option<&'static Component> {
    COMPONENTS.iter().find(|c| c.id == id)
}

impl Component {
    fn artifacts<'a>(
        &self,
        catalog: &'a [ArtifactDef],
    ) -> impl Iterator<Item = &'a ArtifactDef> + 'a {
        let ids = self.artifact_ids;
        ids.iter().filter_map(|id| find_artifact(catalog, id))
    }

    pub fn info(&self, catalog: &[ArtifactDef], roots: &LayoutRoots) -> ComponentInfo {
        let mut states = Vec::new();
        let mut download_bytes = 0;
        let mut downloadable = true;
        for def in self.artifacts(catalog) {
            let state = install::install_state(def, roots);
            states.push(state);
            if state == InstallState::Ready {
                continue;
            }
            downloadable &= def.source.pin().is_some();
            download_bytes += install::remaining_bytes(def, roots);
        }
        let state = if states.contains(&InstallState::Missing) {
            InstallState::Missing
        } else if states.contains(&InstallState::Outdated) {
            InstallState::Outdated
        } else {
            InstallState::Ready
        };
        ComponentInfo {
            id: self.id,
            title: self.title,
            purpose: self.purpose,
            required: self.required,
            state,
            download_bytes,
            downloadable,
        }
    }

    /// Install every artifact of this component that is missing or outdated.
    /// `progress` covers the whole component.
    pub async fn install(
        &self,
        catalog: &[ArtifactDef],
        roots: &LayoutRoots,
        job: &Job,
        progress: &mut (dyn FnMut(u64, u64) + Send),
    ) -> Result<(), DownloadError> {
        let pending: Vec<&ArtifactDef> = self
            .artifacts(catalog)
            .filter(|def| install::install_state(def, roots) != InstallState::Ready)
            .collect();
        let size = |def: &ArtifactDef| def.source.pin().map_or(0, |p| p.size);
        let total: u64 = pending.iter().map(|def| size(def)).sum();
        // The two roots may be on different disks.
        for (root, dir) in [
            (ArtifactRoot::Binaries, &roots.binaries),
            (ArtifactRoot::Models, &roots.models),
        ] {
            let needed = pending
                .iter()
                .filter(|def| def.root == root)
                .map(|def| install::remaining_bytes(def, roots))
                .sum();
            if needed > 0 {
                download::check_space(dir, needed)?;
            }
        }

        let client = download::client()?;
        let mut done = 0;
        for def in pending {
            install::install(&client, def, roots, job, &mut |bytes, _| {
                progress(done + bytes, total)
            })
            .await?;
            done += size(def);
            progress(done, total);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::all_modules;

    #[test]
    fn every_catalog_artifact_belongs_to_exactly_one_component() {
        for module in all_modules() {
            for def in module.artifacts() {
                let owners = COMPONENTS
                    .iter()
                    .filter(|c| c.artifact_ids.contains(&def.id))
                    .count();
                assert_eq!(owners, 1, "{} on {}", def.id, module.id().as_str());
            }
        }
    }
}
