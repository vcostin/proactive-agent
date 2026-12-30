/**
 * The only place in the UI that talks to the Rust backend. Tests replace the
 * transport with `setTransport`.
 */
import { invoke as tauriInvoke } from '@tauri-apps/api/core';
import { listen as tauriListen } from '@tauri-apps/api/event';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { open as shellOpen } from '@tauri-apps/plugin-shell';
import type {
  AssembledContext, ChatDelta, ChatPhase, ChatTurn, CuratedPiperVoice, DebugEvent,
  DownloadProgress, Fact, Followup, GenSettings, InternetConfig, ModelInfo, Note, PersonalityConfig,
  PersonalitySettings, ProactivityConfig, SetupStatus, SidecarHealthEvent, SystemStatus, WebStep,
} from './types.ts';
import type { SpeechPiece } from './lib/speech.ts';

export interface BackendEvents {
  chat_delta: ChatDelta;
  chat_state: { state: ChatPhase };
  /** All steps of the reply in progress so far; replaces the previous list. */
  chat_web: WebStep[];
  proactive_message: ChatTurn;
  followups_changed: null;
  voice_transcript: string;
  voice_error: string;
  /** Something could not be read aloud. */
  speech_error: string;
  sidecar_health: SidecarHealthEvent;
  download_progress: DownloadProgress;
  debug_event: DebugEvent;
}

export type EventName = keyof BackendEvents;
export type Unlisten = () => void;

export interface Transport {
  invoke(command: string, args?: Record<string, unknown>): Promise<unknown>;
  listen(event: string, handler: (payload: unknown) => void): Promise<Unlisten>;
}

const tauriTransport: Transport = {
  invoke: (command, args) => tauriInvoke(command, args),
  listen: (event, handler) => tauriListen(event, e => handler(e.payload)),
};

let transport = tauriTransport;

export function setTransport(next: Transport | null): void {
  transport = next ?? tauriTransport;
}

function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  return transport.invoke(command, args) as Promise<T>;
}

export type Handlers = { [E in EventName]?: (payload: BackendEvents[E]) => void };

export interface Subscription {
  /** Resolves once every listener is attached. */
  ready: Promise<void>;
  /** Safe to call before `ready`; no handler runs afterwards. */
  close: () => void;
}

export function subscribe(handlers: Handlers): Subscription {
  let closed = false;
  const unlisteners: Unlisten[] = [];
  const attached = Object.entries(handlers).map(async ([event, handler]) => {
    const unlisten = await transport.listen(event, payload => {
      if (!closed) (handler as (p: unknown) => void)(payload);
    });
    if (closed) unlisten();
    else unlisteners.push(unlisten);
  });
  return {
    ready: Promise.all(attached).then(() => {}),
    close() {
      closed = true;
      for (const unlisten of unlisteners.splice(0)) unlisten();
    },
  };
}

/**
 * Attach listeners, then tell the backend it may deliver proactive messages.
 * A subscription closed in the meantime (React Strict Mode) does not report.
 */
export function connect(handlers: Handlers): Unlisten {
  const sub = subscribe(handlers);
  let closed = false;
  sub.ready
    .then(() => (closed ? undefined : api.proactivityReady()))
    .catch(e => console.error('[ipc] could not connect to the backend:', e));
  return () => {
    closed = true;
    sub.close();
  };
}

export const api = {
  // Chat
  sendMessage: (message: string) => call<ChatTurn>('send_message', { message }),
  stopGeneration: () => call<void>('stop_generation'),
  getHistory: (limit: number) => call<ChatTurn[]>('get_history', { limit }),
  resetChat: () => call<void>('reset_chat'),

  // Model
  getGenSettings: () => call<GenSettings>('get_gen_settings'),
  setGenSettings: (settings: GenSettings) => call<void>('set_gen_settings', { settings }),
  listModels: () => call<ModelInfo[]>('list_models'),
  swapModel: (modelPath: string) => call<void>('swap_model', { modelPath }),
  clearModel: () => call<void>('clear_model'),

  // Memory
  listFacts: () => call<Fact[]>('list_facts'),
  forgetFact: (id: string) => call<void>('forget_fact', { id }),
  listNotes: () => call<Note[]>('list_notes'),
  forgetNote: (id: string) => call<void>('forget_note', { id }),
  searchMemory: (query: string) => call<string[]>('get_memories', { query }),

  // Proactivity
  listFollowups: () => call<Followup[]>('list_followups'),
  cancelFollowup: (id: string) => call<void>('cancel_followup', { id }),
  fireFollowupNow: (id: string) => call<void>('fire_followup_now', { id }),
  getProactivitySettings: () => call<ProactivityConfig>('get_proactivity_settings'),
  setProactivitySettings: (settings: ProactivityConfig) =>
    call<void>('set_proactivity_settings', { settings }),
  proactivityReady: () => call<void>('proactivity_ready'),
  quitApp: () => call<void>('quit_app'),

  // Personality
  getPersonalitySettings: () => call<PersonalitySettings>('get_personality_settings'),
  setPersonalitySettings: (settings: PersonalityConfig) =>
    call<void>('set_personality_settings', { settings }),

  // Internet
  getInternetSettings: () => call<InternetConfig>('get_internet_settings'),
  setInternetSettings: (settings: InternetConfig) =>
    call<void>('set_internet_settings', { settings }),
  testSearch: (settings: InternetConfig) => call<string[]>('test_search', { settings }),

  // Voice
  /** Ends the reading of the reply before. Returns the number to send the pieces with. */
  /** The answer to `message` will be read aloud. */
  prepareSpeech: (message: string) => call<void>('prepare_speech', { message }),
  beginReplySpeech: () => call<number>('begin_reply_speech'),
  addReplySpeech: (reply: number, pieces: SpeechPiece[], last: boolean) =>
    call<void>('add_reply_speech', { reply, pieces, last }),
  /** A message of its own. It does not interrupt a sentence of a reply. */
  speakNext: (pieces: SpeechPiece[]) => call<void>('speak_next', { pieces }),
  /** Ends the reading of a reply, or with `everything` that of a reminder too. */
  stopSpeaking: (everything: boolean) => call<void>('stop_speaking', { everything }),
  startVoiceInput: () => call<void>('start_voice_input'),
  stopVoiceInput: () => call<void>('stop_voice_input'),
  getAudioEnergy: () => call<number>('get_audio_energy'),
  listVoices: () => call<CuratedPiperVoice[]>('list_curated_voices'),
  getVoice: () => call<string>('get_tts_voice'),
  setVoice: (voiceId: string) => call<void>('set_tts_voice', { voiceId }),
  downloadVoice: (voiceId: string, acceptLicense: boolean) =>
    call<void>('download_curated_voice', { voiceId, acceptLicense }),
  previewVoice: (voiceId: string, acceptLicense: boolean) =>
    call<void>('preview_voice', { voiceId, acceptLicense, locale: navigator.language }),
  getVoiceLicense: () => call<string>('get_voice_license'),
  /** Stops the download of a natural voice. What has arrived is kept. */
  cancelVoiceDownload: () => call<void>('cancel_download', { id: 'supertonic-3' }),

  // Setup and debug
  getSetupStatus: () => call<SetupStatus>('get_setup_status'),
  getSystemStatus: () => call<SystemStatus>('get_system_status'),
  getLastContext: () => call<AssembledContext | null>('get_last_context'),
  getDebugEvents: (limit: number) => call<DebugEvent[]>('get_debug_events', { limit }),
  diagnoseChatServer: () => call<string>('diagnose_chat_server'),
};

export function pickModelFile(): Promise<string | null> {
  return openDialog({
    title: 'Choose a model file',
    filters: [{ name: 'Model files (.gguf)', extensions: ['gguf'] }],
    multiple: false,
  }) as Promise<string | null>;
}

/** Open a web or mail link in the system's own application. */
export async function openExternal(url: string): Promise<void> {
  if (!/^(https?:|mailto:)/i.test(url)) return;
  await shellOpen(url);
}
