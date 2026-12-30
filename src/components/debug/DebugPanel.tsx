import { type ReactNode, useEffect, useState } from 'react';
import { api } from '../../ipc.ts';
import { basename } from '../../lib/paths.ts';
import type { SystemStatus } from '../../types.ts';
import { SystemRequirements } from '../setup/SystemRequirements';
import { AudioState } from './AudioState.tsx';
import { ContextInspector } from './ContextInspector.tsx';
import { EventLog } from './EventLog.tsx';
import { FollowupsPanel } from './FollowupsPanel.tsx';
import { MemoryBrowser } from './MemoryBrowser.tsx';
import { MemoryStats } from './MemoryStats.tsx';
import { SidecarHealth } from './SidecarHealth.tsx';
import './debug.css';

function useSystemStatus(intervalMs = 5000) {
  const [status, setStatus] = useState<SystemStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let active = true;
    const poll = () => api.getSystemStatus()
      .then(s => { if (active) { setStatus(s); setError(null); } })
      .catch(e => { if (active) setError(String(e)); });
    void poll();
    const timer = setInterval(poll, intervalMs);
    return () => { active = false; clearInterval(timer); };
  }, [intervalMs]);
  return { status, error };
}

export function DebugPanel() {
  const { status, error } = useSystemStatus();
  const [showBrowser, setShowBrowser] = useState(false);
  const model = status?.active_model;

  return (
    <div className="debug">
      <div className="debug-head">
        <h1>Debug</h1>
        <span className="muted">status polled every 5s</span>
        {error && <span className="error-text">{error}</span>}
        {model && (
          <span className="muted">
            {[basename(model.filename), model.quant_type, model.param_count].filter(Boolean).join(' · ')}
          </span>
        )}
      </div>

      <div className="debug-grid">
        <Panel title="Sidecar health"><SidecarHealth /></Panel>
        <Panel title="System requirements"><SystemRequirements /></Panel>
        <Panel title="Follow-ups"><FollowupsPanel /></Panel>
        <Panel title="Memory">
          {status && <MemoryStats stats={status.memory} />}
          <button type="button" onClick={() => setShowBrowser(true)}>Search memory</button>
        </Panel>
        <Panel title="Context inspector"><ContextInspector /></Panel>
        <Panel title="Audio">{status && <AudioState audio={status.audio} />}</Panel>
        <Panel title="Event log" wide><EventLog /></Panel>
        <Panel title="Dev tools" wide><DevTools /></Panel>
      </div>

      {showBrowser && <MemoryBrowser onClose={() => setShowBrowser(false)} />}
    </div>
  );
}

function DevTools() {
  const [result, setResult] = useState('');
  const run = (action: () => Promise<string>) => {
    setResult('working…');
    action().then(setResult).catch(e => setResult(String(e)));
  };
  return (
    <>
      <div className="button-row">
        <button type="button" onClick={() => run(async () => {
          await api.speakNext([{ text: 'Hello. Voice synthesis is working.', pause: 'sentence' }]);
          return 'speak_next ok — check the [AUDIO] log';
        })}>
          Test voice
        </button>
        <button type="button" onClick={() => run(api.diagnoseChatServer)}>Diagnose chat server</button>
      </div>
      {result && <pre>{result}</pre>}
    </>
  );
}

function Panel({ title, wide, children }: { title: string; wide?: boolean; children: ReactNode }) {
  return (
    <section className={wide ? 'panel wide' : 'panel'}>
      <h2>{title}</h2>
      <div className="panel-body">{children}</div>
    </section>
  );
}
