//! Host OS (Linux x86_64) Platform module.

use super::artifact::{ArchiveLayout, ArtifactDef, ArtifactSource};
use super::{pins, shared, PlatformId, PlatformModule};

pub struct LinuxPlatform;

pub static ARTIFACTS: &[ArtifactDef] = &[
    shared::llama_server(ArtifactSource::Archive(pins::LLAMA_LINUX_X64, ArchiveLayout::Llama)),
    shared::piper(ArtifactSource::Archive(pins::PIPER_LINUX_X64, ArchiveLayout::Piper)),
    shared::TTS_VOICE,
    shared::TTS_VOICE_CONFIG,
    shared::EMBED_MODEL,
    shared::STT_ENCODER,
    shared::STT_DECODER,
    shared::STT_VOCAB,
    shared::onnxruntime(ArtifactSource::Archive(pins::ORT_LINUX_X64, ArchiveLayout::OnnxRuntime), "libonnxruntime.so"),
];

impl PlatformModule for LinuxPlatform {
    fn id(&self) -> PlatformId {
        PlatformId::Linux
    }

    fn artifacts(&self) -> &'static [ArtifactDef] {
        ARTIFACTS
    }
}
