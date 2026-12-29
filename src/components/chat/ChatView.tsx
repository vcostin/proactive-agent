import { type KeyboardEvent, useLayoutEffect, useRef, useState } from 'react';
import type { Outgoing } from '../../chat/reducer.ts';
import type { Chat } from '../../chat/useChat.ts';
import type { VoiceInput } from '../../hooks/useVoiceInput.ts';
import type { useModelState } from '../../hooks/useModelState.ts';
import { Icon } from '../common/Icon.tsx';
import { MessageList } from './MessageList.tsx';
import { WaveformVisualizer } from './WaveformVisualizer.tsx';

interface Props {
  chat: Chat;
  voice: VoiceInput;
  modelState: ReturnType<typeof useModelState>;
  onRestartModel: () => Promise<void>;
}

export function ChatView({ chat, voice, modelState, onRestartModel }: Props) {
  const { state, session, speakReplies, toggleSpeakReplies, speechError, dismissSpeechError } = chat;
  const [draft, setDraft] = useState('');
  const [restartError, setRestartError] = useState<string | null>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const busy = !!state.reply || state.outbox.some(m => m.status === 'queued');

  useLayoutEffect(() => {
    const el = input.current!;
    el.style.height = 'auto';
    el.style.height = `${el.scrollHeight + el.offsetHeight - el.clientHeight}px`;
  }, [draft]);

  const submit = () => {
    if (!draft.trim()) return;
    session.send(draft);
    setDraft('');
  };

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    // isComposing: Enter is confirming an input method's suggestion.
    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      submit();
    }
  };

  const edit = (message: Outgoing) => {
    session.withdraw(message.key);
    setDraft(current => current.trim() ? `${current}\n${message.text}` : message.text);
    input.current?.focus();
  };

  const restart = () => {
    setRestartError(null);
    onRestartModel().catch(e => setRestartError(String(e)));
  };

  const stop = () => {
    session.stopReply().catch(e => console.error('could not stop the reply:', e));
  };

  return (
    <div className="chat">
      {modelState === 'loading' && (
        <div className="banner" role="status">The model is loading. Messages you send now wait for it.</div>
      )}
      {modelState === 'offline' && (
        <div className="banner warning" role="status">
          <span>{restartError ? `The model could not be restarted: ${restartError}` : 'The model is not running.'}</span>
          <button type="button" onClick={restart}>Restart the model</button>
        </div>
      )}
      {state.history === 'error' && (
        <div className="banner warning" role="status">
          Could not load the conversation yet, retrying. {state.historyError}
        </div>
      )}
      {voice.error && (
        <div className="banner warning" role="alert">
          <span>Voice input failed: {voice.error}</span>
          <button type="button" onClick={voice.dismiss}>Dismiss</button>
        </div>
      )}
      {speechError && (
        <div className="banner warning" role="alert">
          <span>Could not read aloud: {speechError}</span>
          <button type="button" onClick={dismissSpeechError}>Dismiss</button>
        </div>
      )}

      <MessageList
        state={state}
        onRetry={session.retry}
        onEdit={edit}
        onShowOlder={() => void session.showOlder()}
        empty={
          <div className="empty">
            {state.history === 'loading'
              ? <p>Loading the conversation…</p>
              : (
                <>
                  <h1>What is on your mind?</h1>
                  <p>Tell me about your plans, or ask me to remind you of something.</p>
                </>
              )}
          </div>
        }
      />

      <div className="composer">
        <div className="composer-row">
          <button
            type="button"
            className="icon-button"
            aria-label="Voice input"
            aria-pressed={voice.listening}
            title={voice.listening ? 'Stop listening' : 'Speak a message'}
            onClick={voice.toggle}
          >
            <Icon name="mic" />
          </button>
          <textarea
            ref={input}
            value={draft}
            rows={1}
            aria-label="Message"
            placeholder="Write a message"
            onChange={e => setDraft(e.target.value)}
            onKeyDown={onKeyDown}
          />
          {state.reply && (
            <button type="button" onClick={stop} disabled={state.reply.stopping}>
              <Icon name="stop" /> Stop
            </button>
          )}
          <button type="button" className="primary" onClick={submit} disabled={!draft.trim()}>
            {busy ? 'Queue' : 'Send'}
          </button>
        </div>
        <div className="composer-options">
          <button type="button" className="quiet" aria-pressed={speakReplies} onClick={toggleSpeakReplies}>
            <Icon name={speakReplies ? 'speaker' : 'muted'} />
            {speakReplies ? 'Reading replies aloud' : 'Read replies aloud'}
          </button>
          {voice.listening && <Listening />}
          <span className="hint">Shift+Enter for a new line</span>
        </div>
      </div>
    </div>
  );
}

function Listening() {
  return (
    <span className="listening" role="status">
      <WaveformVisualizer /> Listening…
    </span>
  );
}
