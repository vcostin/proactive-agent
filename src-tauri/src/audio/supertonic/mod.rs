//! Supertonic 3, the more natural speech engine. It runs inside the app on the ONNX Runtime
//! that speech recognition uses, on the processor only.
//!
//! text ─ [`spoken`] ─► words ─ [`script`] ─► characters the model knows ─ [`engine`] ─► sound

pub mod engine;
pub mod files;
mod script;
pub mod speech;
pub mod spoken;
pub mod voices;

pub use engine::{Supertonic, SAMPLE_RATE};
pub use speech::SupertonicEngine;
