import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { useCallback, useEffect, useState } from 'react';
import { DownloadProgress, SetupStatus } from '../../types';
import { ComponentsStep } from './ComponentsStep';
import { ModelStep } from './ModelStep';
import { SetupOverview } from './types';
import './setup.css';

interface Props {
  status: SetupStatus;
  /** True when reopened via Setup repair (memory/config intact). */
  repair?: boolean;
  onComplete: (modelPath: string) => void;
  /** Close repair and return to main UI without changing the chat model. */
  onClose?: () => void;
}

type Step = 'parts' | 'model';

export function SetupWizard({ status, repair = false, onComplete, onClose }: Props) {
  const [overview, setOverview] = useState<SetupOverview | null>(null);
  const [step, setStep] = useState<Step | null>(null);
  const [progress, setProgress] = useState<Record<string, DownloadProgress>>({});
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const fresh = await invoke<SetupOverview>('get_setup_overview');
      setOverview(fresh);
      setError(null);
      // Decided once: later refreshes must not move the user between steps.
      setStep(prev =>
        prev ?? (repair || fresh.components.some(c => c.state === 'missing') ? 'parts' : 'model'),
      );
    } catch (e) {
      setError(String(e));
    }
  }, [repair]);

  useEffect(() => { refresh(); }, [refresh]);

  useEffect(() => {
    const unlisten = listen<DownloadProgress>('download_progress', e => {
      setProgress(prev => ({ ...prev, [e.payload.filename]: e.payload }));
    });
    return () => { unlisten.then(stop => stop()); };
  }, []);

  return (
    <div className="setup-screen">
      <div className="setup-panel">
        <header className="setup-header">
          <div>
            <h1>Proactive Agent</h1>
            <p className="setup-muted">
              {repair ? 'Setup repair: check and restore downloads' : 'Setup'}
              {step && ` · step ${step === 'parts' ? 1 : 2} of 2`}
            </p>
          </div>
          {repair && onClose && <button onClick={onClose}>Back to app</button>}
        </header>

        <main className="setup-body">
          {!repair && status.notice && <p className="setup-error" role="alert">{status.notice}</p>}
          {error && (
            <>
              <p className="setup-error" role="alert">{error}</p>
              <div className="setup-actions">
                <button onClick={refresh}>Try again</button>
              </div>
            </>
          )}
          {!overview && !error && <p className="setup-muted">Checking your computer…</p>}
          {overview && step === 'parts' && (
            <ComponentsStep
              components={overview.components}
              progress={progress}
              refresh={refresh}
              onNext={() => setStep('model')}
            />
          )}
          {overview && step === 'model' && (
            <ModelStep
              overview={overview}
              currentModel={status.chat_model}
              progress={progress}
              refresh={refresh}
              onBack={() => setStep('parts')}
              onComplete={onComplete}
            />
          )}
        </main>

        <footer className="setup-footer setup-muted">Saved in {status.data_dir}</footer>
      </div>
    </div>
  );
}
