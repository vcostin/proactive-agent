/** Chat state. Pure: no IPC, clocks or ids of its own. */
import type { ChatDelta, ChatPhase, ChatTurn, WebStep } from '../types.ts';

export type Source = 'typed' | 'voice';

/** A message from the user that the backend has not answered yet. */
export interface Outgoing {
  /** Local key. Real ids come from the backend, via history. */
  key: string;
  text: string;
  source: Source;
  createdAt: string;
  status: 'queued' | 'sending' | 'failed';
  error?: string;
}

export interface LiveReply {
  phase: ChatPhase;
  reasoning: string;
  content: string;
  web: WebStep[];
  stopping: boolean;
}

export interface ChatState {
  turns: ChatTurn[];
  history: 'loading' | 'ready' | 'error';
  historyError: string | null;
  /** There are messages before the first one in `turns`. */
  older: boolean;
  outbox: Outgoing[];
  /** Present exactly while a message is being sent. */
  reply: LiveReply | null;
}

export const initialChatState: ChatState = {
  turns: [],
  history: 'loading',
  historyError: null,
  older: false,
  outbox: [],
  reply: null,
};

export type ChatAction =
  | { type: 'history'; turns: ChatTurn[]; older?: boolean }
  | { type: 'history_failed'; error: string }
  /** Messages left unanswered when the app ended. */
  | { type: 'restore'; messages: Outgoing[] }
  | { type: 'enqueue'; key: string; text: string; source: Source; at: string }
  | { type: 'start'; key: string }
  | { type: 'delta'; delta: ChatDelta }
  | { type: 'phase'; phase: ChatPhase }
  | { type: 'web'; steps: WebStep[] }
  | { type: 'stopping' }
  /** `history` is the backend's view after the reply, if it could be read. */
  | { type: 'replied'; key: string; turn: ChatTurn; history?: ChatTurn[]; older?: boolean }
  | { type: 'failed'; key: string; error: string }
  | { type: 'retry'; key: string }
  | { type: 'withdraw'; key: string }
  | { type: 'proactive'; turn: ChatTurn }
  | { type: 'reset' };

/** Stand-in ids for turns shown before history has been read back. */
const LOCAL = 'local:';

/** The message to send next, or null while one is in flight or none waits. */
export function nextToSend(state: ChatState): Outgoing | null {
  if (state.history === 'loading' || state.reply) return null;
  return state.outbox.find(m => m.status === 'queued') ?? null;
}

/**
 * The backend's history wins. Keep only what it cannot know about yet: newer
 * turns that arrived while it was being read.
 */
function mergeHistory(current: ChatTurn[], history: ChatTurn[]): ChatTurn[] {
  const known = new Set(history.map(t => t.id));
  const last = history.length ? Date.parse(history[history.length - 1].created_at) : 0;
  const newer = current.filter(
    t => !t.id.startsWith(LOCAL) && !known.has(t.id) && Date.parse(t.created_at) > last,
  );
  return [...history, ...newer];
}

function addTurn(turns: ChatTurn[], turn: ChatTurn): ChatTurn[] {
  return turns.some(t => t.id === turn.id) ? turns : [...turns, turn];
}

export function chatReducer(state: ChatState, action: ChatAction): ChatState {
  switch (action.type) {
    case 'history':
      return {
        ...state,
        history: 'ready',
        historyError: null,
        turns: mergeHistory(state.turns, action.turns),
        older: action.older ?? state.older,
      };

    case 'history_failed':
      return state.history === 'ready'
        ? state
        : { ...state, history: 'error', historyError: action.error };

    case 'restore':
      return { ...state, outbox: [...action.messages, ...state.outbox] };

    case 'enqueue': {
      const text = action.text.trim();
      if (!text) return state;
      const item: Outgoing = {
        key: action.key, text, source: action.source, createdAt: action.at, status: 'queued',
      };
      return { ...state, outbox: [...state.outbox, item] };
    }

    case 'start': {
      if (state.reply) return state;
      if (!state.outbox.some(m => m.key === action.key && m.status === 'queued')) return state;
      return {
        ...state,
        outbox: state.outbox.map(m => m.key === action.key ? { ...m, status: 'sending' } : m),
        reply: { phase: 'thinking', reasoning: '', content: '', web: [], stopping: false },
      };
    }

    case 'delta': {
      if (!state.reply) return state;
      const { kind, text } = action.delta;
      return { ...state, reply: { ...state.reply, [kind]: state.reply[kind] + text } };
    }

    case 'phase':
      // 'idle' is ignored: the reply ends when send_message settles.
      if (!state.reply || action.phase === 'idle') return state;
      return { ...state, reply: { ...state.reply, phase: action.phase } };

    case 'web':
      return state.reply ? { ...state, reply: { ...state.reply, web: action.steps } } : state;

    case 'stopping':
      return state.reply ? { ...state, reply: { ...state.reply, stopping: true } } : state;

    case 'replied': {
      const sent = state.outbox.find(m => m.key === action.key);
      if (!sent) return state; // chat was erased meanwhile
      const user: ChatTurn = {
        id: LOCAL + sent.key, role: 'user', content: sent.text, created_at: sent.createdAt,
      };
      const turns = addTurn(addTurn(state.turns, user), action.turn);
      return {
        ...state,
        turns: action.history ? mergeHistory(turns, action.history) : turns,
        history: action.history ? 'ready' : state.history,
        historyError: action.history ? null : state.historyError,
        older: action.older ?? state.older,
        outbox: state.outbox.filter(m => m.key !== action.key),
        reply: null,
      };
    }

    case 'failed':
      if (!state.outbox.some(m => m.key === action.key)) return state;
      return {
        ...state,
        outbox: state.outbox.map(m =>
          m.key === action.key ? { ...m, status: 'failed', error: action.error } : m),
        reply: null,
      };

    case 'retry': {
      const item = state.outbox.find(m => m.key === action.key && m.status === 'failed');
      if (!item) return state;
      // To the back of the queue: it is sent after what is already waiting.
      return {
        ...state,
        outbox: [
          ...state.outbox.filter(m => m !== item),
          { ...item, status: 'queued', error: undefined },
        ],
      };
    }

    case 'withdraw':
      return {
        ...state,
        outbox: state.outbox.filter(m => m.key !== action.key || m.status === 'sending'),
      };

    case 'proactive':
      return { ...state, turns: addTurn(state.turns, action.turn) };

    case 'reset':
      return { ...initialChatState, history: 'ready' };
  }
}

/** The latest message the assistant sent on its own. */
export function lastOwnMessage(turns: ChatTurn[]): ChatTurn | undefined {
  return turns.filter(t => t.role === 'proactive').pop();
}

/** One row of the conversation. */
export type ChatItem =
  | { kind: 'turn'; turn: ChatTurn }
  | { kind: 'outgoing'; message: Outgoing };

/**
 * `settled`: turns and failed messages by time, then the message being sent.
 * The live reply is shown after it, and `queued` messages after that.
 */
export function chatItems(state: ChatState): { settled: ChatItem[]; queued: ChatItem[] } {
  const outgoing = (status: Outgoing['status']) =>
    state.outbox.filter(m => m.status === status).map(
      (message): ChatItem => ({ kind: 'outgoing', message }),
    );
  const at = (item: ChatItem) =>
    Date.parse(item.kind === 'turn' ? item.turn.created_at : item.message.createdAt);
  const past: ChatItem[] = [
    ...state.turns.map((turn): ChatItem => ({ kind: 'turn', turn })),
    ...outgoing('failed'),
  ].sort((a, b) => at(a) - at(b));
  return { settled: [...past, ...outgoing('sending')], queued: outgoing('queued') };
}
