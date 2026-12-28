import { useCallback, useState } from 'react';
import { api } from '../ipc.ts';

export function useVoiceInput() {
  const [listening, setListening] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const toggle = useCallback(async () => {
    setError(null);
    try {
      if (listening) {
        setListening(false);
        await api.stopVoiceInput();
      } else {
        await api.startVoiceInput();
        setListening(true);
      }
    } catch (e) {
      setListening(false);
      setError(String(e));
    }
  }, [listening]);

  /** A failure while listening, reported by the backend. */
  const fail = useCallback((message: string) => {
    setError(message);
    setListening(false);
    api.stopVoiceInput().catch(() => {});
  }, []);

  const dismiss = useCallback(() => setError(null), []);

  return { listening, error, toggle, fail, dismiss };
}

export type VoiceInput = ReturnType<typeof useVoiceInput>;
