/**
 * Drives the reducer from the backend: history, the send queue, incoming events
 * and speaking. Plain TypeScript so the behaviour can be tested with a fake
 * transport; `useChat` is the React wrapper.
 */
import { api, connect } from '../ipc.ts';
import type { ChatTurn } from '../types.ts';
import { removeOldHistory } from '../lib/prefs.ts';
import { speechText } from '../lib/speech.ts';
import {
  type ChatAction, type ChatState, chatReducer, initialChatState, nextToSend, type Source,
} from './reducer.ts';

export const HISTORY_LIMIT = 200;
const RETRY_DELAYS = [500, 1000, 2000, 5000, 10000];

export interface SessionOptions {
  speakEnabled: () => boolean;
  onVoiceError?: (error: string) => void;
}

export function createChatSession({ speakEnabled, onVoiceError }: SessionOptions) {
  let state: ChatState = initialChatState;
  const listeners = new Set<() => void>();
  let counter = 0;
  let generation = 0; // bumped on erase, so late results are dropped
  let disconnect: (() => void) | null = null;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let attempts = 0;
  let erasing = false; // nothing new is sent meanwhile

  function dispatch(action: ChatAction) {
    const next = chatReducer(state, action);
    if (next === state) return;
    state = next;
    for (const listener of listeners) listener();
    void drain();
  }

  function say(turn: ChatTurn) {
    if (!speakEnabled()) return;
    const text = speechText(turn.content);
    if (text) api.speak(text).catch(e => console.error('[tts] speak failed:', e));
  }

  async function readHistory(): Promise<ChatTurn[]> {
    const turns = await api.getHistory(HISTORY_LIMIT);
    removeOldHistory();
    return turns;
  }

  async function loadHistory() {
    clearTimeout(retryTimer);
    const asked = generation;
    try {
      const turns = await readHistory();
      if (asked === generation) dispatch({ type: 'history', turns });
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
    dispatch({ type: 'start', key: message.key });
    try {
      const turn = await api.sendMessage(message.text);
      // Read back before sending the next one, so it cannot appear twice.
      const history = await readHistory().catch(() => undefined);
      if (sentIn !== generation) return;
      dispatch({ type: 'replied', key: message.key, turn, history });
      if (!turn.stopped) say(turn);
    } catch (e) {
      if (sentIn === generation) dispatch({ type: 'failed', key: message.key, error: String(e) });
    }
  }

  function send(text: string, source: Source = 'typed') {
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
      disconnect = connect({
        chat_delta: delta => dispatch({ type: 'delta', delta }),
        chat_state: ({ state: phase }) => dispatch({ type: 'phase', phase }),
        proactive_message: turn => {
          const isNew = !state.turns.some(t => t.id === turn.id);
          dispatch({ type: 'proactive', turn });
          if (isNew) say(turn);
        },
        voice_transcript: text => send(text, 'voice'),
        voice_error: error => onVoiceError?.(error),
        orchestrator_ready: () => {
          if (state.history !== 'ready') void loadHistory();
        },
      });
      void loadHistory();
    },
    stop() {
      clearTimeout(retryTimer);
      disconnect?.();
      disconnect = null;
    },

    send,
    retry: (key: string) => dispatch({ type: 'retry', key }),
    withdraw: (key: string) => dispatch({ type: 'withdraw', key }),
    async stopReply() {
      dispatch({ type: 'stopping' });
      await api.stopGeneration();
    },
    /** Erases the conversation and everything remembered, queue included. */
    async erase() {
      erasing = true;
      try {
        if (state.reply) await api.stopGeneration().catch(() => {});
        await api.resetChat();
        generation++;
        dispatch({ type: 'reset' });
      } finally {
        erasing = false;
        void drain(); // after a failure, what was waiting goes on
      }
    },
  };
}

export type ChatSession = ReturnType<typeof createChatSession>;
