/**
 * Drives the reducer from the backend: history, the send queue, incoming events
 * and speaking. Plain TypeScript so the behaviour can be tested with a fake
 * transport; `useChat` is the React wrapper.
 */
import { api, connect } from '../ipc.ts';
import type { ChatTurn } from '../types.ts';
import { loadUnanswered, removeOldHistory, saveUnanswered, type Unanswered } from '../lib/prefs.ts';
import { speechPieces } from '../lib/speech.ts';
import {
  type ChatAction, type ChatState, chatReducer, initialChatState, nextToSend, type Source,
} from './reducer.ts';
import { SpokenReply } from './spokenReply.ts';

/** Messages shown at first, and added by "Show older messages". */
export const HISTORY_LIMIT = 200;
const RETRY_DELAYS = [500, 1000, 2000, 5000, 10000];

export interface SessionOptions {
  speakEnabled: () => boolean;
  onVoiceError?: (error: string) => void;
  /** Something could not be read aloud. */
  onSpeechError?: (error: string) => void;
}

export function createChatSession({ speakEnabled, onVoiceError, onSpeechError }: SessionOptions) {
  let state: ChatState = initialChatState;
  const listeners = new Set<() => void>();
  let counter = 0;
  let generation = 0; // bumped on erase, so late results are dropped
  let disconnect: (() => void) | null = null;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let attempts = 0;
  let limit = HISTORY_LIMIT;
  let unanswered: Unanswered[] = []; // from the last run, until history shows what became of them
  let erasing = false; // nothing new is sent meanwhile
  let spoken: SpokenReply | null = null; // the reply being written, if it is read aloud
  let hushed = false; // the reply being written was silenced, and stays so

  function dispatch(action: ChatAction) {
    const next = chatReducer(state, action);
    if (next === state) return;
    const outboxChanged = next.outbox !== state.outbox;
    state = next;
    // The backend saves a message only with its answer.
    if (outboxChanged) {
      saveUnanswered([...unanswered, ...state.outbox.map(({ text, source, createdAt }) => ({ text, source, createdAt }))]);
    }
    for (const listener of listeners) listener();
    void drain();
  }

  function speechFailed(e: unknown) {
    console.error('[tts] could not speak:', e);
    onSpeechError?.(String(e));
  }

  /** Something new to say of the reply being written. Voice may be turned on in the middle of it. */
  function readAloud(delta: string) {
    if (!state.reply || state.reply.stopping || hushed || !speakEnabled()) return;
    if (spoken) return spoken.add(delta);
    spoken = new SpokenReply(speechFailed);
    spoken.add(state.reply.content);
  }

  /** End the reading of replies, or with `everything` that of reminders too. */
  function hush(everything = false) {
    if (spoken) {
      hushed ||= spoken.begun;
      spoken.abandon();
      spoken = null;
    }
    api.stopSpeaking(everything).catch(e => console.error('[tts] could not stop:', e));
  }

  /** The reply being written ended before it was complete. */
  function breakOff() {
    if (spoken?.begun) hush();
  }

  /** A message the assistant sent on its own. The backend lets a sentence of a reply end first. */
  function sayNext(turn: ChatTurn) {
    const pieces = speakEnabled() ? speechPieces(turn.content) : [];
    if (pieces.length) api.speakNext(pieces).catch(speechFailed);
  }

  async function readHistory(): Promise<{ turns: ChatTurn[]; older: boolean }> {
    const turns = await api.getHistory(limit + 1); // one more, to know whether there are more
    removeOldHistory();
    return { turns: turns.slice(-limit), older: turns.length > limit };
  }

  function restoreUnanswered(turns: ChatTurn[]) {
    const lost = unanswered.filter(m => !turns.some(t =>
      t.role === 'user' && t.content === m.text && Date.parse(t.created_at) >= Date.parse(m.createdAt)));
    unanswered = [];
    dispatch({
      type: 'restore',
      messages: lost.map(m => ({
        ...m, key: `out-${++counter}`, status: 'failed', error: 'The app was closed before it could answer.',
      })),
    });
  }

  async function loadHistory() {
    clearTimeout(retryTimer);
    const asked = generation;
    try {
      const { turns, older } = await readHistory();
      if (asked !== generation) return;
      dispatch({ type: 'history', turns, older });
      restoreUnanswered(turns);
    } catch (e) {
      if (!disconnect || asked !== generation) return;
      dispatch({ type: 'history_failed', error: String(e) });
      const delay = RETRY_DELAYS[Math.min(attempts++, RETRY_DELAYS.length - 1)];
      clearTimeout(retryTimer);
      retryTimer = setTimeout(loadHistory, delay);
    }
  }

  async function drain() {
    const message = erasing ? null : nextToSend(state);
    if (!message) return;
    const sentIn = generation;
    // The reply before may still be heard. It goes on until this one has something to say.
    spoken = null;
    hushed = false;
    dispatch({ type: 'start', key: message.key });
    // A failure shows when there is something to say.
    if (speakEnabled()) api.prepareSpeech(message.text).catch(() => {});
    try {
      const turn = await api.sendMessage(message.text);
      if (sentIn === generation) endOfReply(turn);
      // Read back before sending the next one, so it cannot appear twice.
      const history = await readHistory().catch(() => undefined);
      if (sentIn !== generation) return;
      dispatch({ type: 'replied', key: message.key, turn, history: history?.turns, older: history?.older });
    } catch (e) {
      if (sentIn !== generation) return;
      // The text so far is gone from the screen, and a retry says it again.
      breakOff();
      dispatch({ type: 'failed', key: message.key, error: String(e) });
    }
  }

  function endOfReply(turn: ChatTurn) {
    if (turn.stopped) {
      breakOff();
    } else if (!hushed && speakEnabled()) {
      spoken ??= new SpokenReply(speechFailed);
      spoken.finish(turn.content);
    }
  }

  function send(text: string, source: Source = 'typed') {
    if (text.trim() && speakEnabled()) hush();
    dispatch({
      type: 'enqueue', key: `out-${++counter}`, text, source, at: new Date().toISOString(),
    });
  }

  return {
    getState: () => state,
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },

    start() {
      unanswered = loadUnanswered();
      disconnect = connect({
        chat_delta: delta => {
          dispatch({ type: 'delta', delta });
          if (delta.kind === 'content') readAloud(delta.text);
        },
        chat_state: ({ state: phase }) => dispatch({ type: 'phase', phase }),
        chat_web: steps => dispatch({ type: 'web', steps }),
        proactive_message: turn => {
          const isNew = !state.turns.some(t => t.id === turn.id);
          dispatch({ type: 'proactive', turn });
          if (isNew) sayNext(turn);
        },
        voice_transcript: text => send(text, 'voice'),
        voice_error: error => onVoiceError?.(error),
        speech_error: error => onSpeechError?.(error),
      });
      void loadHistory();
    },
    stop() {
      clearTimeout(retryTimer);
      if (spoken) hush(); // its end would not be noticed
      disconnect?.();
      disconnect = null;
    },

    send,
    async showOlder() {
      limit += HISTORY_LIMIT;
      await loadHistory();
    },
    retry(key: string) {
      if (speakEnabled()) hush();
      dispatch({ type: 'retry', key });
    },
    withdraw: (key: string) => dispatch({ type: 'withdraw', key }),
    async stopReply() {
      dispatch({ type: 'stopping' });
      if (speakEnabled()) hush();
      hushed = true; // even if it turns out to have been complete
      await api.stopGeneration();
    },
    /** Silence, when voice is turned off. */
    silence: () => hush(true),
    /** Erases the conversation and everything remembered, queue included. */
    async erase() {
      erasing = true;
      hush(true);
      hushed = true;
      try {
        if (state.reply) await api.stopGeneration().catch(() => {});
        await api.resetChat();
        generation++;
        limit = HISTORY_LIMIT;
        dispatch({ type: 'reset' });
      } finally {
        erasing = false;
        void drain(); // after a failure, what was waiting goes on
      }
    },
  };
}

export type ChatSession = ReturnType<typeof createChatSession>;
