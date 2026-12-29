//! Tauri invoke endpoints, one module per product area.

pub mod chat;
pub mod debug;
pub mod internet;
pub mod memory;
pub mod models;
pub mod personality;
pub mod proactivity;
pub mod setup;
pub mod voice;

pub use setup::{check_system_deps, DownloadProgress};

pub(crate) use std::collections::HashMap;
pub(crate) use std::sync::Arc;

pub(crate) use serde::Serialize;
pub(crate) use tauri::{Emitter, Manager, State};
pub(crate) use tauri_plugin_dialog::DialogExt;

pub(crate) use crate::monitor::{AudioState, MemoryStats, ModelInfo, SystemStatus};
pub(crate) use crate::orchestrator::context::AssembledContext;
pub(crate) use crate::monitor::SharedEventLog;
pub(crate) use crate::orchestrator::Agent;
pub(crate) use crate::{
    SharedAgent, SharedAudioEnergy, SharedConfig, SharedPiperSpeak, SharedProactivity, SharedSidecars,
    SharedSttEngine, SharedVoiceSession,
};

pub(crate) type CmdResult<T> = Result<T, String>;

pub(crate) fn to_cmd_err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The agent, or why there is none (the memory database could not be opened).
pub(crate) fn get_agent<'a>(agent: &'a SharedAgent) -> Result<&'a Arc<Agent>, String> {
    agent.as_ref().map_err(Clone::clone)
}
