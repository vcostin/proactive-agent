import { invoke } from '@tauri-apps/api/core';
import { useRef, useState } from 'react';
import { DownloadProgress } from '../../types';
import { formatBytes } from './format';
import { ProgressBar } from './ProgressBar';
import { SystemRequirements } from './SystemRequirements';
import { SetupComponent } from './types';

interface Props {
  components: SetupComponent[];
  progress: Record<string, DownloadProgress>;
  refresh: () => Promise<unknown>;
  onNext: () => void;
}

/** Step 1: the programs and small models the app needs. */
export function ComponentsStep({ components, progress, refresh, onNext }: Props) {
  const [skipped, setSkipped] = useState<Set<string>>(new Set());
  const [active, setActive] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [installed, setInstalled] = useState(false);
  const stopRequested = useRef(false);

  const pending = components.filter(c => c.state !== 'ready' && c.downloadable);
  const chosen = pending.filter(c => c.required || !skipped.has(c.id));
  const bytes = chosen.reduce((sum, c) => sum + c.download_bytes, 0);
  const engineReady = components.every(c => !c.required || c.state !== 'missing');

  const download = async () => {
    setError(null);
    stopRequested.current = false;
    try {
      for (const component of chosen) {
        if (stopRequested.current) break;
        setActive(component.id);
        await invoke('install_component', { component: component.id });
        setInstalled(true);
        await refresh();
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setActive(null);
      await refresh();
    }
  };

  const stop = () => {
    stopRequested.current = true;
    if (active) invoke('cancel_download', { id: active });
  };

  const toggle = (id: string) =>
    setSkipped(prev => {
      const next = new Set(prev);
      if (!next.delete(id)) next.add(id);
      return next;
    });

  return (
    <div className="setup-step">
      <p className="setup-text">
        Everything runs on your computer. These parts are downloaded once from the
        internet; afterwards no connection is needed.
      </p>

      <SystemRequirements hideEngine={!engineReady} />

      <ul className="setup-list">
        {components.map(c => (
          <li key={c.id} className={`setup-card${c.state === 'ready' ? ' is-ready' : ''}`}>
            <label className="setup-card-head">
              <input
                type="checkbox"
                checked={c.state === 'ready' || c.required || !skipped.has(c.id)}
                disabled={c.state === 'ready' || c.required || !c.downloadable || active !== null}
                onChange={() => toggle(c.id)}
              />
              <span className="setup-card-title">
                {c.title}
                {!c.required && <span className="setup-muted"> (optional)</span>}
              </span>
              <span className="setup-card-size">
                {c.state === 'ready'
                  ? '✓ Ready'
                  : !c.downloadable
                    ? 'Not available here'
                    : `${c.state === 'outdated' ? 'Update, ' : ''}${formatBytes(c.download_bytes)}`}
              </span>
            </label>
            <p className="setup-muted">{c.purpose}</p>
            {active === c.id && <ProgressBar progress={progress[c.id]} />}
          </li>
        ))}
      </ul>

      {error && <p className="setup-error" role="alert">{error}</p>}
      {installed && active === null && (
        <p className="setup-muted">
          Restart Proactive Agent after setup so that newly downloaded parts are loaded.
        </p>
      )}

      <div className="setup-actions">
        {active !== null ? (
          <button onClick={stop}>Stop download</button>
        ) : (
          <>
            {chosen.length > 0 && (
              <button className="primary" onClick={download}>
                {error ? 'Try again' : 'Download'} ({formatBytes(bytes)})
              </button>
            )}
            <button
              className={chosen.length === 0 ? 'primary' : ''}
              onClick={onNext}
              disabled={!engineReady}
              title={engineReady ? undefined : 'The chat engine is needed first'}
            >
              Next
            </button>
          </>
        )}
      </div>
    </div>
  );
}
