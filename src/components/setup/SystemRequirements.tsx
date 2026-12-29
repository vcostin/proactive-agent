import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-shell';
import { useEffect, useState } from 'react';
import { SystemDeps } from '../../types';
import './setup.css';

const VCREDIST_PAGE =
  'https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist';

interface Props {
  /** Called whenever the checks are re-run. */
  onChange?: (deps: SystemDeps) => void;
  /** Leave out the chat engine row while the engine is not downloaded yet. */
  hideEngine?: boolean;
}

/** What the computer itself has to provide. The app only reports and explains. */
export function SystemRequirements({ onChange, hideEngine = false }: Props) {
  const [deps, setDeps] = useState<SystemDeps | null>(null);
  const [checking, setChecking] = useState(true);
  const [failed, setFailed] = useState(false);

  const check = async () => {
    setChecking(true);
    setFailed(false);
    try {
      const result = await invoke<SystemDeps>('check_system_deps');
      setDeps(result);
      onChange?.(result);
    } catch {
      setFailed(true);
    } finally {
      setChecking(false);
    }
  };

  // Also re-checks when the engine has just been downloaded.
  useEffect(() => { check(); }, [hideEngine]);

  const rows = (deps?.prerequisites ?? []).filter(
    r => !(hideEngine && r.id === 'llama_server'),
  );

  return (
    <section className="setup-requirements">
      <div className="setup-card-head">
        <span className="setup-card-title">Your computer</span>
        <button onClick={check} disabled={checking}>
          {checking ? 'Checking…' : 'Check again'}
        </button>
      </div>
      {failed && <p className="setup-error">The check failed. Press “Check again”.</p>}
      {rows.map(row => (
        <div key={row.id}>
          <p className={row.status === 'ok' ? 'setup-muted' : 'setup-warning'}>
            {row.status === 'ok' ? '✓' : '!'}{' '}
            {row.id === 'vulkan' ? 'Graphics driver' : row.label}
            {row.status === 'ok' ? ' found' : ' needs attention'}
          </p>
          {row.guidance && <p className="setup-muted">{row.guidance}</p>}
          {row.id === 'vcredist' && row.status !== 'ok' && (
            <button onClick={() => open(VCREDIST_PAGE)}>Open Microsoft's download page</button>
          )}
        </div>
      ))}
    </section>
  );
}
