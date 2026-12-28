//! Tauri invoke endpoints, one module per product area.

pub mod chat;
pub mod debug;
pub mod memory;
pub mod models;
pub mod proactivity;
pub mod setup;
pub mod voice;

pub use setup::{check_system_deps, DownloadProgress};

pub(crate) use std::collections::HashMap;
pub(crate) use std::sync::Arc;

pub(crate) use chrono::Utc;
pub(crate) use futures::StreamExt;
pub(crate) use serde::Serialize;
pub(crate) use tauri::{Emitter, Manager, State};
pub(crate) use tauri_plugin_dialog::DialogExt;

pub(crate) use crate::monitor::{AudioState, MemoryStats, ModelInfo, SystemStatus};
pub(crate) use crate::orchestrator::context::AssembledContext;
pub(crate) use crate::monitor::SharedEventLog;
pub(crate) use crate::{
    SharedAudioEnergy, SharedChatChild, SharedConfig, SharedOrchestrator, SharedPiperSpeak,
    SharedProcessPids, SharedProactivity, SharedSttEngine, SharedVoiceSession,
};

pub(crate) type CmdResult<T> = Result<T, String>;

pub(crate) fn to_cmd_err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
