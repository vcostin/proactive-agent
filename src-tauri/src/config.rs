use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;

use crate::personality::{self, Personality};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// Absolute path to the currently loaded chat model (.gguf).
    /// Empty = no model selected yet (triggers the setup wizard).
    pub chat_model: String,

    /// Directory where auto-downloaded models are stored.
    pub models_dir: PathBuf,

    /// Directory where LanceDB memory is stored.
    pub db_path: PathBuf,

    pub llama_port: u16,
    pub embed_port: u16,
    /// Port for the Parakeet TDT STT sidecar (was whisper_port).
    pub stt_port: u16,

    /// None means cpal picks the system default.
    pub audio_device: Option<String>,

    /// Logical name passed to the embeddings API — never changed.
    pub embed_model: String,
    /// Filename of the embedding model inside models_dir.
    pub embed_model_file: String,

    #[serde(default)]
    pub personality: Personality,
    /// What the agent is called. Empty: it has no name.
    #[serde(default)]
    pub agent_name: String,
    /// The user's own text, used for `Personality::Custom`. Kept while another one is chosen.
    pub persona_prompt: String,
    pub context_window_tokens: usize,
    pub top_k_episodic: usize,
    pub top_k_semantic: usize,
    pub recent_turns_window: usize,
    pub temperature: f32,
    pub top_p: f32,

    /// The voice that speaks (e.g. `en_US-lessac-medium`). It decides which engine is used.
    #[serde(default = "default_tts_voice_id")]
    pub tts_voice_id: String,

    /// Let reasoning models think before replying. Off keeps replies immediate.
    #[serde(default)]
    pub thinking: bool,

    /// Layers kept on the GPU. `None` lets llama.cpp fit the model to free VRAM.
    #[serde(default)]
    pub gpu_layers: Option<u32>,

    #[serde(default)]
    pub proactivity: ProactivityConfig,

    #[serde(default)]
    pub internet: InternetConfig,

    /// The saved settings could not be read at this start.
    #[serde(skip)]
    pub settings_unreadable: bool,
}

/// When and how the agent may speak up on its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProactivityConfig {
    /// Unprompted check-ins. Reminders the user asked for always fire.
    pub check_ins: bool,
    /// At most this many unprompted check-ins per local day.
    pub max_check_ins_per_day: u32,
    /// Local `HH:MM` window in which check-ins are held back.
    pub quiet_start: String,
    pub quiet_end: String,
    pub desktop_notifications: bool,
    /// Closing the window keeps the agent running so reminders can fire.
    pub keep_running_in_background: bool,
    /// Write to the user first, about once a day at `hello_time` (local `HH:MM`).
    pub daily_hello: bool,
    pub hello_time: String,
}

impl Default for ProactivityConfig {
    fn default() -> Self {
        Self {
            check_ins: true,
            max_check_ins_per_day: 3,
            quiet_start: "22:00".into(),
            quiet_end: "08:00".into(),
            desktop_notifications: true,
            keep_running_in_background: true,
            daily_hello: false,
            hello_time: "19:30".into(),
        }
    }
}

/// What the agent may do on the internet. Everything is off until the user turns it on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InternetConfig {
    /// Open links the user sends.
    pub read_links: bool,
    /// Search the web, and open what was found.
    pub search: bool,
    pub search_service: SearchService,
    /// Address of the user's own SearXNG server.
    pub searxng_url: String,
    pub tavily_key: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchService {
    /// Needs no account and no set-up, but is an encyclopedia.
    #[default]
    Wikipedia,
    Searxng,
    Tavily,
}

impl InternetConfig {
    /// Whether searching can work at all. The error is for the user.
    pub fn validate(&self) -> Result<(), String> {
        if !self.search {
            return Ok(());
        }
        match self.search_service {
            SearchService::Wikipedia => Ok(()),
            SearchService::Searxng => {
                let url = url::Url::parse(self.searxng_url.trim()).ok();
                match url.is_some_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host()) {
                    true => Ok(()),
                    false => Err("Enter the address of your SearXNG server, such as http://localhost:8888.".into()),
                }
            }
            SearchService::Tavily if self.tavily_key.trim().is_empty() => Err("Enter your Tavily key.".into()),
            SearchService::Tavily if !self.tavily_key.trim().bytes().all(|b| b.is_ascii_graphic()) => {
                Err("This is not a Tavily key.".into())
            }
            SearchService::Tavily => Ok(()),
        }
    }
}

/// Room for the instructions, the tools, memories and a good stretch of conversation.
const DEFAULT_CONTEXT: usize = 8192;
const OLD_DEFAULT_CONTEXT: usize = 4096;

fn default_tts_voice_id() -> String {
    crate::constants::TTS_DEFAULT_VOICE_ID.to_string()
}

impl AppConfig {
    pub fn with_data_dir(data_dir: PathBuf) -> Self {
        #[cfg(debug_assertions)]
        let (models_dir, db_path) = {
            let cwd = std::env::current_dir().unwrap_or_else(|_| data_dir.clone());
            let root = match cwd.file_name().and_then(|n| n.to_str()) {
                Some("src-tauri") => cwd.parent().unwrap_or(&cwd).to_path_buf(),
                _ => cwd,
            };
            (root.join("models"), root.join("data").join("memory"))
        };
        #[cfg(not(debug_assertions))]
        let (models_dir, db_path) = (data_dir.join("models"), data_dir.join("memory"));

        Self {
            chat_model: String::new(),
            models_dir,
            db_path,
            llama_port: 18080,
            embed_port: 18081,
            stt_port: 5092, // legacy config field; Host STT is in-process (no port)
            audio_device: None,
            embed_model: crate::constants::EMBED_MODEL_ALIAS.to_string(),
            embed_model_file: crate::constants::EMBED_MODEL_FILE.to_string(),
            personality: Personality::default(),
            agent_name: String::new(),
            persona_prompt: String::new(),
            context_window_tokens: DEFAULT_CONTEXT,
            top_k_episodic: 5,
            top_k_semantic: 5,
            recent_turns_window: 10,
            temperature: 0.7,
            top_p: 0.95,
            tts_voice_id: default_tts_voice_id(),
            thinking: false,
            gpu_layers: None,
            proactivity: ProactivityConfig::default(),
            internet: InternetConfig::default(),
            settings_unreadable: false,
        }
    }

    /// Read the config, filling in defaults field by field. A missing or invalid
    /// field never discards the rest of the user's settings.
    pub fn load(config_path: &std::path::Path, data_dir: PathBuf) -> Self {
        let defaults = Self::with_data_dir(data_dir);
        let Ok(text) = std::fs::read_to_string(config_path) else { return defaults };
        let saved = match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(serde_json::Value::Object(map)) => map,
            _ => {
                eprintln!("[CONFIG] {} is not valid JSON, using defaults", config_path.display());
                let _ = std::fs::copy(config_path, config_path.with_extension("json.invalid"));
                return Self { settings_unreadable: true, ..defaults };
            }
        };
        let mut merged = serde_json::to_value(&defaults).expect("config always serialises");
        // Written before the instructions and tools took up part of the context.
        let old_format = !saved.contains_key("proactivity");
        let chosen = saved.get("personality").is_some_and(|p| Personality::deserialize(p).is_ok());
        for (key, value) in saved {
            let previous = std::mem::replace(&mut merged[key.as_str()], value);
            if serde_json::from_value::<AppConfig>(merged.clone()).is_err() {
                eprintln!("[CONFIG] ignoring invalid value for {key:?}");
                merged[key.as_str()] = previous;
            }
        }
        let mut cfg: Self = serde_json::from_value(merged).unwrap_or(defaults);
        if !chosen {
            cfg.personality = personality::from_saved_text(&mut cfg.persona_prompt);
        }
        cfg.agent_name = personality::one_line(&cfg.agent_name);
        if old_format && cfg.context_window_tokens == OLD_DEFAULT_CONTEXT {
            cfg.context_window_tokens = DEFAULT_CONTEXT;
        }
        if crate::constants::RETIRED_EMBED_MODEL_FILES.contains(&cfg.embed_model_file.as_str()) {
            cfg.embed_model_file = crate::constants::EMBED_MODEL_FILE.to_string();
        }
        cfg
    }

    pub fn save(&self, config_path: &std::path::Path) -> anyhow::Result<()> {
        if let Some(parent) = config_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        // It can hold the key of a search service.
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            options.mode(0o600);
            if config_path.exists() {
                std::fs::set_permissions(config_path, std::fs::Permissions::from_mode(0o600))?;
            }
        }
        options.open(config_path)?.write_all(serde_json::to_string_pretty(self)?.as_bytes())?;
        Ok(())
    }

    /// The text that says who the agent is.
    pub fn persona(&self) -> &str {
        match self.personality {
            Personality::Custom if !self.persona_prompt.trim().is_empty() => &self.persona_prompt,
            Personality::Friend => personality::FRIEND,
            _ => personality::ASSISTANT,
        }
    }

    pub fn is_ready(&self) -> bool {
        !self.chat_model.is_empty()
            && std::path::Path::new(&self.chat_model).exists()
    }

    pub fn embed_model_path(&self) -> PathBuf {
        self.models_dir.join(&self.embed_model_file)
    }

    /// Path where Parakeet TDT model files are expected.
    pub fn stt_model_dir() -> PathBuf {
        crate::binaries_dir().join(crate::constants::STT_MODEL_REL_DIR)
    }

    pub fn stt_model_ready() -> bool {
        crate::setup::status::stt_model_ready_in(&crate::binaries_dir())
            && crate::setup::status::stt_vocab_ready_in(&crate::binaries_dir())
    }

    /// App-managed ONNX Runtime library directory.
    pub fn ort_lib_dir() -> PathBuf {
        crate::binaries_dir().join(crate::constants::ORT_LIB_REL_DIR)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use uuid::Uuid;

    fn temp_config_path(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "pa-config-{}-{}-{}.json",
            label,
            std::process::id(),
            Uuid::new_v4()
        ))
    }

    #[test]
    fn default_config_uses_lessac_medium_voice_id() {
        let cfg = AppConfig::with_data_dir(PathBuf::from("/tmp/pa-data"));
        assert_eq!(cfg.tts_voice_id, "en_US-lessac-medium");
    }

    #[test]
    fn the_old_default_context_is_raised_once_but_a_choice_is_kept() {
        for (json, want) in [
            (r#"{"context_window_tokens": 4096}"#, 8192),
            (r#"{"context_window_tokens": 16384}"#, 16384),
            (r#"{"context_window_tokens": 4096, "proactivity": {}}"#, 4096),
        ] {
            let path = temp_config_path("context");
            std::fs::write(&path, json).unwrap();
            let cfg = AppConfig::load(&path, PathBuf::from("/tmp/pa-data"));
            let _ = std::fs::remove_file(&path);
            assert_eq!(cfg.context_window_tokens, want, "{json}");
        }
    }

    #[test]
    fn load_without_voice_id_field_defaults_to_lessac() {
        let path = temp_config_path("no-voice");
        // Minimal legacy config JSON — no tts_voice_id key.
        std::fs::write(
            &path,
            r#"{
                "chat_model": "",
                "models_dir": "/tmp/models",
                "db_path": "/tmp/db",
                "llama_port": 18080,
                "embed_port": 18081,
                "stt_port": 5092,
                "audio_device": null,
                "embed_model": "nomic-embed-text",
                "embed_model_file": "nomic-embed-text-v1.5.Q8_0.gguf",
                "persona_prompt": "hi",
                "context_window_tokens": 4096,
                "top_k_episodic": 5,
                "top_k_semantic": 5,
                "recent_turns_window": 10,
                "temperature": 0.7,
                "top_p": 0.95
            }"#,
        )
        .unwrap();

        let cfg = AppConfig::load(&path, PathBuf::from("/tmp/pa-data"));
        assert_eq!(cfg.tts_voice_id, "en_US-lessac-medium");
        assert_eq!(cfg.embed_model_file, crate::constants::EMBED_MODEL_FILE, "retired embedder is replaced");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn saved_voice_id_survives_reload() {
        let path = temp_config_path("persist-voice");
        let mut cfg = AppConfig::with_data_dir(PathBuf::from("/tmp/pa-data"));
        cfg.tts_voice_id = "en_US-joe-medium".into();
        cfg.save(&path).unwrap();

        let loaded = AppConfig::load(&path, PathBuf::from("/tmp/pa-data"));
        assert_eq!(loaded.tts_voice_id, "en_US-joe-medium");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_internet_is_off_until_turned_on_and_settings_are_private() {
        let path = temp_config_path("internet");
        std::fs::write(&path, r#"{"proactivity": {}, "temperature": 0.3}"#).unwrap();
        let mut cfg = AppConfig::load(&path, PathBuf::from("/tmp/pa-data"));
        assert_eq!(cfg.internet, InternetConfig::default());
        assert!(!cfg.internet.read_links && !cfg.internet.search);
        cfg.internet = InternetConfig { search: true, search_service: SearchService::Tavily, ..Default::default() };
        assert!(cfg.internet.validate().is_err());
        cfg.internet.tavily_key = "tvly-1".into();
        assert!(cfg.internet.validate().is_ok());
        cfg.save(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(AppConfig::load(&path, PathBuf::from("/tmp/pa-data")).internet, cfg.internet);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn one_bad_field_does_not_reset_the_rest() {
        let path = temp_config_path("bad-field");
        std::fs::write(&path, r#"{"chat_model":"/m/a.gguf","llama_port":"nope","temperature":0.2}"#).unwrap();
        let cfg = AppConfig::load(&path, PathBuf::from("/tmp/pa-data"));
        assert_eq!((cfg.chat_model.as_str(), cfg.llama_port, cfg.temperature), ("/m/a.gguf", 18080, 0.2));
        let _ = std::fs::remove_file(&path);
    }

    fn load(json: serde_json::Value) -> AppConfig {
        let path = temp_config_path("persona");
        std::fs::write(&path, json.to_string()).unwrap();
        let cfg = AppConfig::load(&path, PathBuf::from("/tmp/pa-data"));
        let _ = std::fs::remove_file(&path);
        cfg
    }

    #[test]
    fn a_text_the_user_wrote_becomes_their_own_personality() {
        // As saved by earlier versions.
        let older = "You are a helpful, proactive assistant with persistent memory. You remember facts about the user across conversations. \n\nPROACTIVITY: When a topic is unresolved or would benefit from a follow-up, append a <defer> tag AFTER your response (not inside it). Format exactly:\n<defer>{\"message\":\"Your follow-up message here\",\"after_minutes\":60,\"trigger\":\"reason\"}</defer>\nUse this sparingly — only for genuinely useful follow-ups like:\n- Checking on a task the user mentioned\n- Reminding about something time-sensitive\n- Following up on an unresolved question";
        let old = "You are the user's personal assistant. You know them from earlier conversations, you are warm and practical, and you follow up on what matters to them. Answer in the language the user writes in. Your replies may be read aloud: keep them short and conversational unless the user asks for detail, and use lists or headings only when they help.";
        for default in [older, old, ""] {
            let cfg = load(json!({ "persona_prompt": default }));
            assert_eq!((cfg.personality, cfg.persona_prompt.as_str()), (Personality::Assistant, ""), "{default}");
            assert_eq!(cfg.persona(), personality::ASSISTANT);
        }
        for written in [format!("{old}\nBe brief."), "Talk like a pirate.".into(), "x".repeat(9000)] {
            let cfg = load(json!({ "persona_prompt": written }));
            assert_eq!((cfg.personality, cfg.persona()), (Personality::Custom, written.as_str()));
            // A choice that cannot be read must not hide it either.
            let cfg = load(json!({ "persona_prompt": written, "personality": "robot", "temperature": 0.2 }));
            assert_eq!((cfg.persona(), cfg.temperature), (written.as_str(), 0.2));
            // Nor does choosing another personality lose it.
            let cfg = load(json!({ "persona_prompt": written, "personality": "friend" }));
            assert_eq!((cfg.persona(), cfg.persona_prompt.as_str()), (personality::FRIEND, written.as_str()));
        }
    }

    #[test]
    fn a_bad_name_is_repaired_or_ignored_without_losing_other_settings() {
        for (name, want) in [
            (json!("  Ada\n Lovelace "), "Ada Lovelace"),
            (json!("é".repeat(60)), "é".repeat(40).as_str()),
            (json!(7), ""),
        ] {
            let cfg = load(json!({ "agent_name": name, "personality": "friend", "temperature": 0.2 }));
            assert_eq!((cfg.agent_name.as_str(), cfg.personality, cfg.temperature), (want, Personality::Friend, 0.2));
        }
    }
}
