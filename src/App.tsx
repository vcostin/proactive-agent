import { useCallback, useEffect, useState } from 'react';
import { useChat } from './chat/useChat.ts';
import { ChatView } from './components/chat/ChatView.tsx';
import { DebugPanel } from './components/debug/DebugPanel.tsx';
import { ModelsView } from './components/models/ModelsView.tsx';
import { RemindersView } from './components/reminders/RemindersView.tsx';
import { QuitDialog, SettingsView } from './components/settings/SettingsView.tsx';
import { RequirementsBanner } from './components/setup/RequirementsBanner';
import { SetupWizard } from './components/setup/SetupWizard';
import { useModelState } from './hooks/useModelState.ts';
import { useVoiceInput } from './hooks/useVoiceInput.ts';
import { api, subscribe } from './ipc.ts';
import type { SetupStatus } from './types.ts';

const TABS = [
  ['chat', 'Chat'],
  ['reminders', 'Reminders'],
  ['models', 'Models'],
  ['settings', 'Settings'],
  ['debug', 'Debug'],
] as const;

type Tab = (typeof TABS)[number][0];

export default function App() {
  const [setupStatus, setSetupStatus] = useState<SetupStatus | null>(null);
  const [setupError, setSetupError] = useState<string | null>(null);
  const [initError, setInitError] = useState<string | null>(null);
  const [tab, setTab] = useState<Tab>('chat');
  const [activeModel, setActiveModel] = useState('');
  /** Reopened from Settings: re-checks the installation without clearing anything. */
  const [repairOpen, setRepairOpen] = useState(false);
  const [quitting, setQuitting] = useState(false);

  // Held here so the conversation and its queue survive tab changes and setup.
  const voice = useVoiceInput();
  const chat = useChat(voice.fail);
  const modelState = useModelState();

  const refreshStatus = useCallback(() => {
    api.getSetupStatus()
      .then(status => {
        setSetupStatus(status);
        setSetupError(null);
        if (status.chat_model) setActiveModel(status.chat_model);
      })
      .catch(e => setSetupError(String(e)));
  }, []);

  useEffect(() => {
    refreshStatus();
    window.addEventListener('focus', refreshStatus);
    return () => window.removeEventListener('focus', refreshStatus);
  }, [refreshStatus]);

  useEffect(() => subscribe({ init_error: setInitError }).close, []);

  if (setupStatus === null) {
    return (
      <div className="splash">
        {setupError ? <p className="error-text" role="alert">{setupError}</p> : <p>Starting…</p>}
      </div>
    );
  }

  // The backend decides what is required (`ready`).
  if (!setupStatus.ready || repairOpen) {
    return (
      <SetupWizard
        status={setupStatus}
        repair={repairOpen && setupStatus.ready}
        onComplete={path => {
          setActiveModel(path);
          setRepairOpen(false);
          refreshStatus();
        }}
        onClose={repairOpen ? () => { setRepairOpen(false); refreshStatus(); } : undefined}
      />
    );
  }

  return (
    <div className="app">
      <RequirementsBanner />
      <header className="topbar">
        <nav aria-label="Views">
          {TABS.map(([id, label]) => (
            <button
              key={id}
              type="button"
              className="tab"
              aria-current={tab === id ? 'page' : undefined}
              onClick={() => setTab(id)}
            >
              {label}
            </button>
          ))}
        </nav>
        <button type="button" className="quit" onClick={() => setQuitting(true)}>Quit</button>
      </header>

      {initError && <div className="banner warning" role="alert">Could not start: {initError}</div>}

      <main>
        {/* The chat stays mounted to keep the draft and scroll position. */}
        <div className={tab === 'chat' ? 'view' : 'view hidden'}>
          <ChatView chat={chat} voice={voice} modelState={modelState} />
        </div>
        {tab === 'reminders' && <div className="view scroll"><RemindersView /></div>}
        {tab === 'models' && (
          <div className="view scroll">
            <ModelsView
              activeModel={activeModel}
              modelState={modelState}
              onModelLoaded={path => { setActiveModel(path); setTab('chat'); }}
              onModelCleared={() => { setActiveModel(''); refreshStatus(); }}
            />
          </div>
        )}
        {tab === 'settings' && (
          <div className="view scroll">
            <SettingsView chat={chat} onCheckSetup={() => setRepairOpen(true)} onQuit={() => setQuitting(true)} />
          </div>
        )}
        {tab === 'debug' && <div className="view"><DebugPanel /></div>}
      </main>

      {quitting && <QuitDialog onCancel={() => setQuitting(false)} />}
    </div>
  );
}
