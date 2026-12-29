/**
 * Drives the reducer from the backend: history, the send queue, incoming events
 * and speaking. Plain TypeScript so the behaviour can be tested with a fake
 * transport; `useChat` is the React wrapper.
 */
import { api, connect } from '../ipc.ts';
import type { ChatTurn } from '../types.ts';
import { loadUnanswered, removeOldHistory, saveUnanswered, type Unanswered } from '../lib/prefs.ts';
import { speechText } from '../lib/speech.ts';
import {
  type ChatAction, type ChatState, chatReducer, initialChatState, nextToSend, type Source,
} from './reducer.ts';

/** Messages shown at first, and added by "Show older messages". */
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
  let limit = HISTORY_LIMIT;
  let unanswered: Unanswered[] = []; // from the last run, until history shows what became of them
  let erasing = false; // nothing new is sent meanwhile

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

  function say(turn: ChatTurn) {
    if (!speakEnabled()) return;
    const text = speechText(turn.content);
    if (text) api.speak(text).catch(e => console.error('[tts] speak failed:', e));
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
    dispatch({ type: 'start', key: message.key });
    try {
      const turn = await api.sendMessage(message.text);
      // Read back before sending the next one, so it cannot appear twice.
      const history = await readHistory().catch(() => undefined);
      if (sentIn !== generation) return;
      dispatch({ type: 'replied', key: message.key, turn, history: history?.turns, older: history?.older });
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
      unanswered = loadUnanswered();
      disconnect = connect({
        chat_delta: delta => dispatch({ type: 'delta', delta }),
        chat_state: ({ state: phase }) => dispatch({ type: 'phase', phase }),
        chat_web: steps => dispatch({ type: 'web', steps }),
        proactive_message: turn => {
          const isNew = !state.turns.some(t => t.id === turn.id);
          dispatch({ type: 'proactive', turn });
          if (isNew) say(turn);
        },
        voice_transcript: text => send(text, 'voice'),
        voice_error: error => onVoiceError?.(error),
      });
      void loadHistory();
    },
    stop() {
      clearTimeout(retryTimer);
      disconnect?.();
      disconnect = null;
    },

    send,
    async showOlder() {
      limit += HISTORY_LIMIT;
      await loadHistory();
    },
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
