//! Guest OS (macOS) Platform module. Compile-safe; not verified on macOS.
//!
//! The pinned llama.cpp and ONNX Runtime releases have no x86_64 macOS build,
//! so Intel Macs have to supply those two themselves.

use super::artifact::{ArchiveLayout, ArtifactDef, ArtifactSource};
use super::{pins, shared, PlatformId, PlatformModule};

pub struct MacosPlatform;

#[cfg(target_arch = "aarch64")]
mod sources {
    use super::*;
    pub const LLAMA: ArtifactSource =
        ArtifactSource::Archive(pins::LLAMA_MACOS_ARM64, ArchiveLayout::Llama);
    pub const PIPER: ArtifactSource =
        ArtifactSource::Archive(pins::PIPER_MACOS_ARM64, ArchiveLayout::Piper);
    pub const ORT: ArtifactSource =
        ArtifactSource::Archive(pins::ORT_MACOS_ARM64, ArchiveLayout::OnnxRuntime);
}

#[cfg(not(target_arch = "aarch64"))]
mod sources {
    use super::*;
    pub const LLAMA: ArtifactSource = ArtifactSource::Manual;
    pub const PIPER: ArtifactSource =
        ArtifactSource::Archive(pins::PIPER_MACOS_X64, ArchiveLayout::Piper);
    pub const ORT: ArtifactSource = ArtifactSource::Manual;
}

pub static ARTIFACTS: &[ArtifactDef] = &[
    shared::llama_server(sources::LLAMA),
    shared::piper(sources::PIPER),
    shared::TTS_VOICE,
    shared::TTS_VOICE_CONFIG,
    shared::EMBED_MODEL,
    shared::STT_ENCODER,
    shared::STT_DECODER,
    shared::STT_VOCAB,
    shared::onnxruntime(sources::ORT, "libonnxruntime.dylib"),
];

impl PlatformModule for MacosPlatform {
    fn id(&self) -> PlatformId {
        PlatformId::Macos
    }

    fn artifacts(&self) -> &'static [ArtifactDef] {
        ARTIFACTS
    }
}
