//! Guest OS (Windows x86_64) Platform module. Compile-safe; not verified on Windows.

use super::artifact::{ArchiveLayout, ArtifactDef, ArtifactSource};
use super::{pins, shared, PlatformId, PlatformModule};

pub struct WindowsPlatform;

pub static ARTIFACTS: &[ArtifactDef] = &[
    shared::llama_server(ArtifactSource::Archive(pins::LLAMA_WINDOWS_X64, ArchiveLayout::Llama)),
    shared::piper(ArtifactSource::Archive(pins::PIPER_WINDOWS_X64, ArchiveLayout::Piper)),
    shared::TTS_VOICE,
    shared::TTS_VOICE_CONFIG,
    shared::EMBED_MODEL,
    shared::STT_ENCODER,
    shared::STT_DECODER,
    shared::STT_VOCAB,
    shared::onnxruntime(ArtifactSource::Archive(pins::ORT_WINDOWS_X64, ArchiveLayout::OnnxRuntime), "onnxruntime.dll"),
];

impl PlatformModule for WindowsPlatform {
    fn id(&self) -> PlatformId {
        PlatformId::Windows
    }

    fn artifacts(&self) -> &'static [ArtifactDef] {
        ARTIFACTS
    }
}
