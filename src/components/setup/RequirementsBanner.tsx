import { listen } from '@tauri-apps/api/event';
import { useEffect, useState } from 'react';
import { SystemDeps } from '../../types';
import { SystemRequirements } from './SystemRequirements';
import './setup.css';

/**
 * Persistent banner shown at the top of the app whenever the chat engine cannot
 * start, even after setup is complete.
 */
export function RequirementsBanner() {
  const [deps, setDeps] = useState<SystemDeps | null>(null);
  const [showDetails, setShowDetails] = useState(false);
  const [dismissed, setDismissed] = useState(false);

  useEffect(() => {
    const unlisten = listen<SystemDeps>('system_deps_checked', e => {
      setDeps(e.payload);
      if (!e.payload.llama_server_ok) setDismissed(false);
    });
    return () => { unlisten.then(stop => stop()); };
  }, []);

  if (!deps || (deps.llama_server_ok && !showDetails) || dismissed) return null;

  return (
    <>
      <div className="setup-banner" role="alert">
        <span>
          <strong>The chat engine can't start.</strong> {deps.llama_server_msg}
        </span>
        <button onClick={() => setShowDetails(true)}>Details</button>
        <button onClick={() => setDismissed(true)} title="Hide until the next start">✕</button>
      </div>

      {showDetails && (
        <div className="setup-modal">
          <div className="setup-panel">
            <header className="setup-header">
              <h1>System requirements</h1>
              <button onClick={() => setShowDetails(false)}>Close</button>
            </header>
            <div className="setup-body setup-step">
              <SystemRequirements onChange={setDeps} />
              <p className="setup-muted">
                If the chat engine is missing or damaged, use “Setup repair” to download it again.
              </p>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
