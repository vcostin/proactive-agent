import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { loadVoiceOutput, saveVoiceOutput } from '../lib/prefs.ts';
import { createChatSession } from './session.ts';

export function useChat(onVoiceError: (error: string) => void) {
  const [speakReplies, setSpeakReplies] = useState(() => loadVoiceOutput());
  const speakRef = useRef(speakReplies);
  speakRef.current = speakReplies;
  const voiceErrorRef = useRef(onVoiceError);
  voiceErrorRef.current = onVoiceError;

  const [speechError, setSpeechError] = useState<string | null>(null);
  const dismissSpeechError = useCallback(() => setSpeechError(null), []);

  const [session] = useState(() => createChatSession({
    speakEnabled: () => speakRef.current,
    onVoiceError: error => voiceErrorRef.current(error),
    onSpeechError: setSpeechError,
  }));
  const state = useSyncExternalStore(session.subscribe, session.getState);

  useEffect(() => {
    session.start();
    return session.stop;
  }, [session]);

  const toggleSpeakReplies = useCallback(() => {
    const on = !speakRef.current;
    saveVoiceOutput(on);
    setSpeakReplies(on);
    speakRef.current = on;
    setSpeechError(null);
    if (!on) session.silence();
  }, [session]);

  return { state, session, speakReplies, toggleSpeakReplies, speechError, dismissSpeechError };
}

export type Chat = ReturnType<typeof useChat>;
