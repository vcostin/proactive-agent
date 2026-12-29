import { useState } from 'react';
import type { Chat } from '../../chat/useChat.ts';
import { api } from '../../ipc.ts';
import { ConfirmDialog } from '../common/Dialog.tsx';
import { VoicePicker } from '../chat/VoicePicker.tsx';
import { InternetSection } from './InternetSection.tsx';
import { MemorySection } from './MemorySection.tsx';
import { NotesSection } from './NotesSection.tsx';
import { PersonalitySection } from './PersonalitySection.tsx';
import { ProactivitySection } from './ProactivitySection.tsx';
import { RepliesSection } from './RepliesSection.tsx';

interface Props {
  chat: Chat;
  onCheckSetup: () => void;
  onQuit: () => void;
}

export function SettingsView({ chat, onCheckSetup, onQuit }: Props) {
  const [confirming, setConfirming] = useState(false);
  const [erasing, setErasing] = useState(false);
  const [eraseError, setEraseError] = useState<string | null>(null);
  const [erasedCount, setErasedCount] = useState(0);

  const erase = async () => {
    setErasing(true);
    setEraseError(null);
    try {
      await chat.session.erase();
      setConfirming(false);
      setErasedCount(n => n + 1);
    } catch (e) {
      setEraseError(String(e));
    } finally {
      setErasing(false);
    }
  };

  return (
    <div className="page">
      <h1>Settings</h1>
      <PersonalitySection />
      <RepliesSection />
      <InternetSection />
      <ProactivitySection />

      <section className="card" aria-labelledby="voice-heading">
        <h2 id="voice-heading">Voice</h2>
        <label className="check">
          <input type="checkbox" checked={chat.speakReplies} onChange={chat.toggleSpeakReplies} />
          <span>Read replies and reminders aloud</span>
        </label>
        <VoicePicker />
      </section>

      <MemorySection key={`facts-${erasedCount}`} />
      <NotesSection key={`notes-${erasedCount}`} />

      <section className="card" aria-labelledby="erase-heading">
        <h2 id="erase-heading">Erase all memory</h2>
        <p className="muted">
          Deletes the conversation and everything remembered about you. This cannot be undone.
        </p>
        <button type="button" className="danger" onClick={() => setConfirming(true)}>
          Erase all memory…
        </button>
        {erasedCount > 0 && <p role="status">Memory erased.</p>}
      </section>

      <section className="card" aria-labelledby="app-heading">
        <h2 id="app-heading">App</h2>
        <p className="muted">
          With “Keep running in the background” on, closing the window only hides it, so reminders can
          still reach you. Quit stops everything.
        </p>
        <div className="button-row">
          <button type="button" onClick={onCheckSetup}>Check setup…</button>
          <button type="button" className="danger" onClick={onQuit}>Quit</button>
        </div>
      </section>

      {confirming && (
        <ConfirmDialog
          title="Erase all memory?"
          confirm={erasing ? 'Erasing…' : 'Erase everything'}
          danger
          busy={erasing}
          error={eraseError}
          onConfirm={() => void erase()}
          onCancel={() => setConfirming(false)}
        >
          <p>
            The whole conversation, every remembered fact and every note will be deleted. Pending
            reminders stay; cancel them under Reminders.
          </p>
        </ConfirmDialog>
      )}
    </div>
  );
}

export function QuitDialog({ onCancel }: { onCancel: () => void }) {
  const [error, setError] = useState<string | null>(null);
  return (
    <ConfirmDialog
      title="Quit Proactive Agent?"
      confirm="Quit"
      error={error}
      onConfirm={() => { api.quitApp().catch(e => setError(String(e))); }}
      onCancel={onCancel}
    >
      <p>Reminders and check-ins cannot reach you until you open it again.</p>
    </ConfirmDialog>
  );
}
