/** Per-device conveniences. Storage may be unavailable; never rely on it. */

const VOICE_OUTPUT = 'voice_output';
const UNANSWERED = 'unanswered_messages';
/** Duplicate of the backend's history, left over from earlier versions. */
const OLD_HISTORY = 'proactive_chat_history';

type Store = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;

const defaultStore = (): Store => localStorage;

export function loadVoiceOutput(store: () => Store = defaultStore): boolean {
  try {
    return store().getItem(VOICE_OUTPUT) === 'on';
  } catch {
    return false;
  }
}

export function saveVoiceOutput(on: boolean, store: () => Store = defaultStore): void {
  try {
    store().setItem(VOICE_OUTPUT, on ? 'on' : 'off');
  } catch { /* stays for this session only */ }
}

/** A message the user sent that has no saved answer yet. */
export interface Unanswered {
  text: string;
  source: 'typed' | 'voice';
  createdAt: string;
}

export function loadUnanswered(store: () => Store = defaultStore): Unanswered[] {
  try {
    const saved: unknown = JSON.parse(store().getItem(UNANSWERED) ?? '[]');
    return Array.isArray(saved) ? saved.filter(m => typeof m?.text === 'string' && !Number.isNaN(Date.parse(m.createdAt))) : [];
  } catch {
    return [];
  }
}

export function saveUnanswered(messages: Unanswered[], store: () => Store = defaultStore): void {
  try {
    if (messages.length) store().setItem(UNANSWERED, JSON.stringify(messages));
    else store().removeItem(UNANSWERED);
  } catch { /* lost if the app ends before the answer */ }
}

export function removeOldHistory(store: () => Store = defaultStore): void {
  try {
    store().removeItem(OLD_HISTORY);
  } catch { /* nothing to remove */ }
}
