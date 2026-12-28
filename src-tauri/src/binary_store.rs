//! Which sidecar binaries are present. Downloading lives in `setup`.

#[derive(serde::Serialize, Clone)]
pub struct BinariesStatus {
    pub llama_ready: bool,
    pub piper_ready: bool,
    /// App-managed ONNX Runtime shared library under binaries/ort/.
    pub ort_ready: bool,
    /// Human-readable note shown in the wizard for ORT.
    pub ort_note: String,
}

pub fn check_binaries() -> BinariesStatus {
    // Delegate to the setup seam so wizard and status share one readiness answer.
    crate::setup::status::check_binaries_in(&crate::binaries_dir())
}
