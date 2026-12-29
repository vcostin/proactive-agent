// Mirror types for the Rust structs exposed via Tauri commands.

export interface BinariesStatus {
  llama_ready: boolean;
  piper_ready: boolean;
  /** App-managed ONNX Runtime library under binaries/ort/ */
  ort_ready: boolean;
  ort_note: string;
}

export interface SetupStatus {
  /** Core agent ready: chat model + required_for_core catalog. Piper is not required. */
  ready: boolean;
  chat_model: string;
  embed_model_ready: boolean;
  /** Parakeet TDT encoder + decoder ONNX present */
  stt_model_ready: boolean;
  /** Vocabulary file present */
  stt_vocab_ready: boolean;
  /** Host STT path: required_for_stt catalog artifacts (encoder + decoder + vocab + ORT) */
  stt_ready: boolean;
  data_dir: string;
  binaries: BinariesStatus;
  /** Why the user is asked for something they had already set up. */
  notice: string | null;
}

export interface DownloadProgress {
  filename: string;
  downloaded: number;
  total: number;
  done: boolean;
  /** Set for downloads of voices. */
  voice_id?: string;
}

/** A voice as Settings shows it. */
export interface CuratedPiperVoice {
  id: string;
  label: string;
  /** What tells it apart: "British accent", "Woman". */
  about: string;
  kind: 'natural' | 'simple';
  /** English names of the languages it speaks. */
  languages: string[];
  installed: boolean;
  /** What is still to be downloaded. */
  download_bytes: number;
  /** The user has to agree to its terms of use before the download. */
  needs_consent: boolean;
}

export interface PrerequisiteCheck {
  id: string;
  label: string;
  status: 'ok' | 'missing' | 'degraded' | 'not_applicable';
  guidance: string | null;
  applicable: boolean;
}

export interface SystemDeps {
  /** "windows" | "linux" | "macos" */
  platform: string;
  /** Windows-only check; always true elsewhere */
  vcredist_ok: boolean;
  vulkan_ok: boolean;
  llama_server_ok: boolean;
  llama_server_msg: string;
  /** Structured detect+suggest rows */
  prerequisites: PrerequisiteCheck[];
}


export interface ModelInfo {
  filename: string;
  quant_type: string;
  param_count: string;
  file_size_bytes: number;
  last_modified: string;
  /** Absolute path, if the backend provides one (`filename` may be relative). */
  path?: string;
}

// ── IPC contract ─────────────────────────────────────────────────────────────

export type ChatRole = 'user' | 'assistant' | 'proactive';

export interface ChatTurn {
  id: string;
  role: ChatRole;
  content: string;
  created_at: string;
  stopped?: boolean;
  /** Absent when nothing was looked up. */
  web?: WebStep[];
}

/** Something the assistant did on the internet for a reply. */
export interface WebStep {
  kind: 'page' | 'search';
  /** The address of the page, or the search words. */
  target: string;
  /** partial: only the title and description of the page could be read. */
  status: 'running' | 'done' | 'partial' | 'failed';
  title?: string;
  /** What a search found; may be empty. */
  results?: { title: string; url: string }[];
  /** Why it failed, worded for the user, a full sentence. */
  error?: string;
}

export type ChatPhase = 'waiting_for_model' | 'thinking' | 'writing' | 'idle';

export interface ChatDelta {
  kind: 'reasoning' | 'content';
  text: string;
}

export interface GenSettings {
  temperature: number;
  top_p: number;
  context_window_tokens: number;
  thinking: boolean;
  /** null means Automatic. */
  gpu_layers: number | null;
}

export interface Fact {
  id: string;
  text: string;
  category: string;
  created_at: string;
}

/** A note about a discussion that is over. */
export interface Note {
  id: string;
  started_at: string;
  ended_at: string;
  topic: string;
  summary: string;
  /** What stayed open; null if nothing did, or once it is settled. */
  open: string | null;
  /** How often the agent came back to it without being asked, and when it last did. */
  raised: number;
  raised_at: string | null;
}

export interface Followup {
  id: string;
  kind: 'reminder' | 'check_in';
  message: string;
  reason: string;
  fire_at: string;
  created_at: string;
}

export interface ProactivityConfig {
  check_ins: boolean;
  max_check_ins_per_day: number;
  quiet_start: string;
  quiet_end: string;
  desktop_notifications: boolean;
  keep_running_in_background: boolean;
  /** Write first, about once a day at `hello_time` (HH:MM). */
  daily_hello: boolean;
  hello_time: string;
}

export type Personality = 'assistant' | 'friend' | 'custom';

export interface PersonalityConfig {
  personality: Personality;
  /** Empty: it has no name. */
  agent_name: string;
  /** The user's own text, also while another personality is chosen. */
  own_text: string;
}

export interface PersonalitySettings extends PersonalityConfig {
  assistant_text: string;
  friend_text: string;
}

export interface InternetConfig {
  read_links: boolean;
  search: boolean;
  search_service: 'wikipedia' | 'searxng' | 'tavily';
  searxng_url: string;
  tavily_key: string;
}

// ── Debug / monitor types ─────────────────────────────────────────────────────

export interface SidecarHealthEvent {
  name: string;
  alive: boolean;
  state: 'online' | 'loading' | 'offline';
  port: number;
  latency_ms: number;
  status_code: number;
}

export interface MemoryStats {
  episodic_count: number;
  semantic_count: number;
  last_write: string | null;
  last_distillation: string | null;
  last_embed_latency_ms: number;
}

export interface AudioState {
  device_name: string;
  sample_rate: number;
  channels: number;
  vad_state: 'Silent' | 'Active';
  energy_level: number;
  last_stt_result: string | null;
  last_stt_latency_ms: number;
  last_tts_latency_ms: number;
  tts_buffer_fill_pct: number;
}

export interface SystemStatus {
  sidecars: Record<string, SidecarHealthEvent>;
  active_model: ModelInfo | null;
  memory: MemoryStats;
  audio: AudioState;
}

export interface ContextBlock {
  label: string;
  content: string;
  token_count: number;
}

export interface Turn {
  role: string;
  content: string;
}

export interface AssembledContext {
  persona: ContextBlock;
  semantic: ContextBlock;
  episodic: ContextBlock;
  recent_turns: Turn[];
  user_input: string;
  assembled_at: string;
}

export interface DebugEvent {
  timestamp: string;
  component: string;
  message: string;
}
