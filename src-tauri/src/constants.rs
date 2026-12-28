/// Application-wide constants.
///
/// Rule: no model filenames, timeout values, or magic numbers outside this file
/// (or their owning module if strictly local). Download URLs and versions live
/// in `platform/pins.rs`.

// ── Sidecar networking ────────────────────────────────────────────────────────

/// Loopback address for all sidecar HTTP servers. Explicitly IPv4 —
/// "localhost" can resolve to ::1 (IPv6) on some systems.
/// Defined here AND re-exported from lib.rs as `crate::SIDECAR_HOST`.
pub const SIDECAR_HOST: &str = "127.0.0.1";

// ── Audio ─────────────────────────────────────────────────────────────────────

/// Target sample rate for STT input. Parakeet TDT expects 16 kHz mono —
/// the capture path negotiates device format then converts to this contract.
pub const STT_SAMPLE_RATE: u32 = 16_000;

// ── Model filenames ───────────────────────────────────────────────────────────

/// Embed model filename inside `models_dir`. After a change, stored memories are
/// embedded again in the background (see `memory::EmbedderProfile`).
pub const EMBED_MODEL_FILE: &str = "embeddinggemma-300M-Q8_0.gguf";

/// Embed models that earlier versions wrote into config.json.
pub const RETIRED_EMBED_MODEL_FILES: &[&str] = &["nomic-embed-text-v1.5.Q8_0.gguf"];

/// Embed model alias sent to llama-server via --alias. Must match the
/// string used in embedding HTTP requests.
pub const EMBED_MODEL_ALIAS: &str = "memory-embedder";

/// Default Piper voice id (stable config value; files live under `models/tts/`).
/// Must stay in sync with [`TTS_MODEL_FILE`]’s stem.
pub const TTS_DEFAULT_VOICE_ID: &str = "en_US-lessac-medium";

/// Piper TTS default voice `.onnx` filename inside `models/tts/`.
/// Stem must match [`TTS_DEFAULT_VOICE_ID`].
pub const TTS_MODEL_FILE: &str = "en_US-lessac-medium.onnx";

/// The default voice's configuration file, next to [`TTS_MODEL_FILE`].
pub const TTS_MODEL_CONFIG_FILE: &str = "en_US-lessac-medium.onnx.json";

/// Directory under binaries/ holding Host STT model artifacts.
pub const STT_MODEL_REL_DIR: &str = "parakeet/models";

/// Parakeet TDT encoder ONNX (int8) inside `binaries/parakeet/models/`.
pub const STT_ENCODER_FILE: &str = "encoder-model.int8.onnx";

/// Parakeet TDT decoder-joint ONNX (int8) inside `binaries/parakeet/models/`.
pub const STT_DECODER_FILE: &str = "decoder_joint-model.int8.onnx";

/// Parakeet TDT vocabulary file alongside the ONNX models.
pub const STT_VOCAB_FILE: &str = "vocab.txt";

/// Directory under binaries/ for the app-managed ONNX Runtime shared library.
pub const ORT_LIB_REL_DIR: &str = "ort";

/// Documented ORT shared-library basename (verify uses SharedLibPresent).
#[cfg(target_os = "windows")]
pub const ORT_LIB_FILENAME: &str = "onnxruntime.dll";
#[cfg(target_os = "macos")]
pub const ORT_LIB_FILENAME: &str = "libonnxruntime.dylib";
#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
pub const ORT_LIB_FILENAME: &str = "libonnxruntime.so";

// ── Timing ────────────────────────────────────────────────────────────────────

/// Milliseconds to wait after killing the old chat server before starting
/// a new one (lets the OS release the port and file handles).
pub const CHAT_SERVER_RESTART_DELAY_MS: u64 = 600;

/// Milliseconds to wait after startup before emitting system_deps_checked,
/// giving the frontend time to mount its event listener.
pub const DEPS_CHECK_STARTUP_DELAY_MS: u64 = 800;
