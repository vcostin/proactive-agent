import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { loadVoiceOutput, saveVoiceOutput } from '../lib/prefs.ts';
import { createChatSession } from './session.ts';

export function useChat(onVoiceError: (error: string) => void) {
  const [speakReplies, setSpeakReplies] = useState(() => loadVoiceOutput());
  const speakRef = useRef(speakReplies);
  speakRef.current = speakReplies;
  const voiceErrorRef = useRef(onVoiceError);
  voiceErrorRef.current = onVoiceError;

  const [session] = useState(() => createChatSession({
    speakEnabled: () => speakRef.current,
    onVoiceError: error => voiceErrorRef.current(error),
  }));
  const state = useSyncExternalStore(session.subscribe, session.getState);

  useEffect(() => {
    session.start();
    return session.stop;
  }, [session]);

  const toggleSpeakReplies = useCallback(() => {
    setSpeakReplies(on => {
      saveVoiceOutput(!on);
      return !on;
    });
  }, []);

  return { state, session, speakReplies, toggleSpeakReplies };
}

export type Chat = ReturnType<typeof useChat>;
