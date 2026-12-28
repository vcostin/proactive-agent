/** Per-device conveniences. Storage may be unavailable; never rely on it. */

const VOICE_OUTPUT = 'voice_output';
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

export function removeOldHistory(store: () => Store = defaultStore): void {
  try {
    store().removeItem(OLD_HISTORY);
  } catch { /* nothing to remove */ }
}
