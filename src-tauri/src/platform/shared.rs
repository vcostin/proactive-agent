//! Artifacts that are the same file on every OS.

use super::artifact::{ArtifactDef, ArtifactRoot, ArtifactSource, VerifyRule};
use super::pins::{self, Pin};
use crate::constants;

const fn file(
    id: &'static str,
    root: ArtifactRoot,
    relative_dir: &'static str,
    filename: &'static str,
    pin: Pin,
    required_for_stt: bool,
) -> ArtifactDef {
    ArtifactDef {
        id,
        root,
        relative_dir,
        filename,
        sidecar_name: false,
        source: ArtifactSource::File(pin),
        verify: VerifyRule::Exists,
        required_for_core: false,
        required_for_stt,
    }
}

pub const EMBED_MODEL: ArtifactDef = file(
    "embed-model",
    ArtifactRoot::Models,
    "",
    constants::EMBED_MODEL_FILE,
    pins::EMBED_MODEL,
    false,
);

pub const TTS_VOICE: ArtifactDef = file(
    "tts-voice",
    ArtifactRoot::Models,
    "tts",
    constants::TTS_MODEL_FILE,
    pins::VOICE_LESSAC,
    false,
);

pub const TTS_VOICE_CONFIG: ArtifactDef = file(
    "tts-voice-config",
    ArtifactRoot::Models,
    "tts",
    constants::TTS_MODEL_CONFIG_FILE,
    pins::VOICE_LESSAC_CONFIG,
    false,
);

pub const STT_ENCODER: ArtifactDef = file(
    "stt-encoder",
    ArtifactRoot::Binaries,
    constants::STT_MODEL_REL_DIR,
    constants::STT_ENCODER_FILE,
    pins::STT_ENCODER,
    true,
);

pub const STT_DECODER: ArtifactDef = file(
    "stt-decoder",
    ArtifactRoot::Binaries,
    constants::STT_MODEL_REL_DIR,
    constants::STT_DECODER_FILE,
    pins::STT_DECODER,
    true,
);

pub const STT_VOCAB: ArtifactDef = file(
    "stt-vocab",
    ArtifactRoot::Binaries,
    constants::STT_MODEL_REL_DIR,
    constants::STT_VOCAB_FILE,
    pins::STT_VOCAB,
    true,
);

pub const fn llama_server(source: ArtifactSource) -> ArtifactDef {
    ArtifactDef {
        id: "llama-server",
        root: ArtifactRoot::Binaries,
        relative_dir: "",
        filename: "llama-server",
        sidecar_name: true,
        source,
        verify: VerifyRule::SidecarUsable,
        required_for_core: true,
        required_for_stt: false,
    }
}

pub const fn piper(source: ArtifactSource) -> ArtifactDef {
    ArtifactDef {
        id: "piper",
        root: ArtifactRoot::Binaries,
        relative_dir: "",
        filename: "piper",
        sidecar_name: true,
        source,
        verify: VerifyRule::SidecarUsable,
        required_for_core: false,
        required_for_stt: false,
    }
}

pub const fn onnxruntime(source: ArtifactSource, filename: &'static str) -> ArtifactDef {
    ArtifactDef {
        id: "onnxruntime",
        root: ArtifactRoot::Binaries,
        relative_dir: constants::ORT_LIB_REL_DIR,
        filename,
        sidecar_name: false,
        source,
        verify: VerifyRule::SharedLibPresent,
        required_for_core: false,
        required_for_stt: true,
    }
}
