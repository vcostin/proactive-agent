//! Every version the app downloads, in one place.
//!
//! Both the Setup Wizard and Developer setup install exactly these bytes.
//! To bump a version: change `version`, `url`, `sha256` and `size` together.
//! GitHub publishes asset digests in its release API; Hugging Face publishes
//! the SHA-256 of large files as the LFS object id.

/// One downloadable file, pinned by content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Pin {
    pub version: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
}

// ── llama.cpp (github.com/ggml-org/llama.cpp) ────────────────────────────────
//
// The Vulkan archives hold the complete server plus every CPU backend, so one
// archive is enough. Without a Vulkan driver the server still runs on the CPU.
// There is no macOS x86_64 build in this release.
pub const LLAMA_LINUX_X64: Pin = Pin {
    version: "b13759",
    url: "https://github.com/ggml-org/llama.cpp/releases/download/b13759/llama-b13759-bin-ubuntu-vulkan-x64.tar.gz",
    sha256: "0dc442a5f2968debc1d2cb823c485ba93e603943af046d30ee0c214c50890282",
    size: 29564357,
};
pub const LLAMA_WINDOWS_X64: Pin = Pin {
    version: "b13759",
    url: "https://github.com/ggml-org/llama.cpp/releases/download/b13759/llama-b13759-bin-win-vulkan-x64.zip",
    sha256: "fd87831806e9cfb0287c46d0d923fd31fc040abbc57b0e3c72177a800963d8b8",
    size: 31213082,
};
pub const LLAMA_MACOS_ARM64: Pin = Pin {
    version: "b13759",
    url: "https://github.com/ggml-org/llama.cpp/releases/download/b13759/llama-b13759-bin-macos-arm64.tar.gz",
    sha256: "9cb644957c6151059fa6879d76b39dc96ba8cb5695d1bf3eaa411ce5a2f95f30",
    size: 17935166,
};

// ── Piper (github.com/rhasspy/piper, archived) ───────────────────────────────
//
// The last release before the project moved to OHF-Voice/piper1-gpl, which is
// GPL and ships Python wheels only. See ARCHITECTURE.md.
pub const PIPER_LINUX_X64: Pin = Pin {
    version: "2023.11.14-2",
    url: "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_linux_x86_64.tar.gz",
    sha256: "a50cb45f355b7af1f6d758c1b360717877ba0a398cc8cbe6d2a7a3a26e225992",
    size: 26460462,
};
pub const PIPER_WINDOWS_X64: Pin = Pin {
    version: "2023.11.14-2",
    url: "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip",
    sha256: "f3c58906402b24f3a96d92145f58acba6d86c9b5db896d207f78dc80811efcea",
    size: 22477236,
};
pub const PIPER_MACOS_ARM64: Pin = Pin {
    version: "2023.11.14-2",
    url: "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_macos_aarch64.tar.gz",
    sha256: "6b1eb03b3735946cb35216e063e7eebcc33a6bbf5dd96ec0217959bf1cdcb0cc",
    size: 19146957,
};
pub const PIPER_MACOS_X64: Pin = Pin {
    version: "2023.11.14-2",
    url: "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_macos_x64.tar.gz",
    sha256: "ced85c0a3df13945b1e623b878a48fdc2854d5c485b4b67f62857cf551deaf8b",
    size: 19146927,
};

// ── ONNX Runtime (github.com/microsoft/onnxruntime) ──────────────────────────
//
// `ort` 2.0.0-rc.12 with the `api-24` feature is designed for ONNX Runtime
// 1.24.x. Move this only together with the `ort` / `parakeet-rs` crates.
pub const ORT_LINUX_X64: Pin = Pin {
    version: "1.24.4",
    url: "https://github.com/microsoft/onnxruntime/releases/download/v1.24.4/onnxruntime-linux-x64-1.24.4.tgz",
    sha256: "3a211fbea252c1e66290658f1b735b772056149f28321e71c308942cdb54b747",
    size: 8155822,
};
pub const ORT_WINDOWS_X64: Pin = Pin {
    version: "1.24.4",
    url: "https://github.com/microsoft/onnxruntime/releases/download/v1.24.4/onnxruntime-win-x64-1.24.4.zip",
    sha256: "d2319fddfb6ea4db99ccc4b60c85c517bcd855721f5daa6a06d40d7cb2ee2357",
    size: 74442783,
};
pub const ORT_MACOS_ARM64: Pin = Pin {
    version: "1.24.4",
    url: "https://github.com/microsoft/onnxruntime/releases/download/v1.24.4/onnxruntime-osx-arm64-1.24.4.tgz",
    sha256: "93787795f47e1eee369182e43ed51b9e5da0878ab0346aecf4258979b8bba989",
    size: 30937282,
};

// ── Models (Hugging Face, pinned by repository revision) ─────────────────────

/// Embedding model. Chosen for Romanian and Russian recall as well as English;
/// measured with `tests/recall_quality.rs`.
pub const EMBED_MODEL: Pin = Pin {
    version: "0f741b5a",
    url: "https://huggingface.co/ggml-org/embeddinggemma-300M-GGUF/resolve/0f741b5a6585bd53aeb15cd1372c56f2a0f65e12/embeddinggemma-300M-Q8_0.gguf",
    sha256: "b5ce9d77a3fc4b3b39ccb5643c36777911cc4eb46a66962eadfa3f5f60490d63",
    size: 333590944,
};
pub const STT_ENCODER: Pin = Pin {
    version: "14bad591",
    url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/14bad591109f9512ad41f964d38c55b3c5d4a67e/encoder-model.int8.onnx",
    sha256: "9aae7296cc0207f48dab8f983a8a359ec21cf7bdc224d0e70af1a817681cc441",
    size: 636386400,
};
pub const STT_DECODER: Pin = Pin {
    version: "14bad591",
    url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/14bad591109f9512ad41f964d38c55b3c5d4a67e/decoder_joint-model.int8.onnx",
    sha256: "4a4a463225c6fb65618ce2d26b4a38e825a372a170b7dcbc1cd23a3e6d6dc5b0",
    size: 23543873,
};
pub const STT_VOCAB: Pin = Pin {
    version: "14bad591",
    url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/14bad591109f9512ad41f964d38c55b3c5d4a67e/vocab.txt",
    sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
    size: 93939,
};

// ── Piper voices (rhasspy/piper-voices, tag v1.0.0) ──────────────────────────

pub const VOICE_LESSAC: Pin = Pin {
    version: "v1.0.0",
    url: "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_US/lessac/medium/en_US-lessac-medium.onnx",
    sha256: "5efe09e69902187827af646e1a6e9d269dee769f9877d17b16b1b46eeaaf019f",
    size: 63201294,
};
pub const VOICE_LESSAC_CONFIG: Pin = Pin {
    version: "v1.0.0",
    url: "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_US/lessac/medium/en_US-lessac-medium.onnx.json",
    sha256: "efe19c417bed055f2d69908248c6ba650fa135bc868b0e6abb3da181dab690a0",
    size: 4885,
};
pub const VOICE_JOE: Pin = Pin {
    version: "v1.0.0",
    url: "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_US/joe/medium/en_US-joe-medium.onnx",
    sha256: "58afce0321b8d9c46d7cdf9c16500cc55a793b4220212dba6b70fb788b3baf06",
    size: 63201294,
};
pub const VOICE_JOE_CONFIG: Pin = Pin {
    version: "v1.0.0",
    url: "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_US/joe/medium/en_US-joe-medium.onnx.json",
    sha256: "3d6d5410b3795cb1950595247ef8f06190719e6fdbfa3a2356d8ec368e1aad33",
    size: 4794,
};
pub const VOICE_KRISTIN: Pin = Pin {
    version: "v1.0.0",
    url: "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_US/kristin/medium/en_US-kristin-medium.onnx",
    sha256: "5849957f929cbf720c258f8458692d6103fff2f0e3d3b19c8259474bb06a18d4",
    size: 63531379,
};
pub const VOICE_KRISTIN_CONFIG: Pin = Pin {
    version: "v1.0.0",
    url: "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_US/kristin/medium/en_US-kristin-medium.onnx.json",
    sha256: "5681426d4aead22195de70531eeeeddb46493cfaffc5764b2ea3db73428b651c",
    size: 4968,
};
pub const VOICE_BRYCE: Pin = Pin {
    version: "v1.0.0",
    url: "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_US/bryce/medium/en_US-bryce-medium.onnx",
    sha256: "dc9caa6c313199ffb5ac698b6e542fa6cba388aeaf2731e25262e33b9810aef1",
    size: 63531379,
};
pub const VOICE_BRYCE_CONFIG: Pin = Pin {
    version: "v1.0.0",
    url: "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_US/bryce/medium/en_US-bryce-medium.onnx.json",
    sha256: "7ceb1bc4af6d4e41b6d1edbb86c67e91e01eaa71f66db4cd0ae92ac704d415be",
    size: 4966,
};
pub const VOICE_SAM: Pin = Pin {
    version: "v1.0.0",
    url: "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_US/sam/medium/en_US-sam-medium.onnx",
    sha256: "56417b3b4afe8ec6bb4cabf06e17d67261fdd5bf334592abcfc80052fba11163",
    size: 62950044,
};
pub const VOICE_SAM_CONFIG: Pin = Pin {
    version: "v1.0.0",
    url: "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_US/sam/medium/en_US-sam-medium.onnx.json",
    sha256: "8c7fb47f19683b0b81037c5564f9a5ad4699a9da685e0e5da0a72fd3c3f5c1c4",
    size: 5040,
};
pub const VOICE_CORI: Pin = Pin {
    version: "v1.0.0",
    url: "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_GB/cori/medium/en_GB-cori-medium.onnx",
    sha256: "1899f98e5fb8310154f3c2973f4b8a929ba7245e722b3d3a85680b833d95f10d",
    size: 63531379,
};
pub const VOICE_CORI_CONFIG: Pin = Pin {
    version: "v1.0.0",
    url: "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_GB/cori/medium/en_GB-cori-medium.onnx.json",
    sha256: "e262c16d7f192f69d4edd6b4ef8a5915379e67495fcc402f1ab15eeb33da3d36",
    size: 4966,
};

/// Every voice file the app may download, for verification by URL.
pub const VOICE_FILES: &[Pin] = &[
    VOICE_LESSAC,
    VOICE_LESSAC_CONFIG,
    VOICE_JOE,
    VOICE_JOE_CONFIG,
    VOICE_KRISTIN,
    VOICE_KRISTIN_CONFIG,
    VOICE_BRYCE,
    VOICE_BRYCE_CONFIG,
    VOICE_SAM,
    VOICE_SAM_CONFIG,
    VOICE_CORI,
    VOICE_CORI_CONFIG,
];
