/**
 * The installed and downloadable voices. Choosing one persists it in the
 * backend; downloading does not change the selection.
 */
import { useCallback, useEffect, useState } from 'react';
import { api, subscribe } from '../../ipc.ts';
import { keepFocus } from '../../lib/focus.ts';
import type { CuratedPiperVoice, DownloadProgress } from '../../types.ts';

export function VoicePicker() {
  const [voices, setVoices] = useState<CuratedPiperVoice[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [progress, setProgress] = useState<DownloadProgress | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    const [catalog, current] = await Promise.all([api.listVoices(), api.getVoice()]);
    setVoices(catalog);
    setSelectedId(current);
  }, []);

  useEffect(() => {
    refresh().catch(e => setError(String(e)));
  }, [refresh]);

  useEffect(() => subscribe({
    download_progress: p => { if (p.voice_id) setProgress(p); },
  }).close, []);

  const run = (id: string, action: () => Promise<void>) => keepFocus(async () => {
    setError(null);
    setBusyId(id);
    setProgress(null);
    try {
      await action();
    } catch (e) {
      setError(String(e));
    } finally {
      await refresh().catch(() => {});
      setBusyId(null);
      setProgress(null);
    }
  });

  const percent = progress && progress.total > 0
    ? Math.min(100, Math.round(100 * progress.downloaded / progress.total))
    : null;

  return (
    <div>
      <ul className="rows">
        {voices.map(voice => {
          const selected = voice.id === selectedId;
          const busy = busyId === voice.id;
          return (
            <li key={voice.id} className="row">
              <div className="row-text">
                <strong>{voice.label}</strong> <span className="muted">{voice.locale}</span>
                <div className="muted small">
                  {voice.installed ? 'Installed' : 'Not installed'}
                  {busy && (percent != null ? ` · ${percent}%` : ' · working…')}
                </div>
              </div>
              <div className="row-actions">
                <button
                  type="button"
                  aria-label={`Preview ${voice.label}`}
                  disabled={busyId != null}
                  onClick={() => run(voice.id, () => api.previewVoice(voice.id))}
                >
                  Preview
                </button>
                {voice.installed
                  ? (
                    <button
                      type="button"
                      aria-label={`Use ${voice.label}`}
                      aria-pressed={selected}
                      disabled={busyId != null}
                      onClick={() => run(voice.id, () => api.setVoice(voice.id))}
                    >
                      {selected ? 'In use' : 'Use'}
                    </button>
                  )
                  : (
                    <button
                      type="button"
                      aria-label={`Download ${voice.label}`}
                      disabled={busyId != null}
                      onClick={() => run(voice.id, () => api.downloadVoice(voice.id))}
                    >
                      Download
                    </button>
                  )}
              </div>
            </li>
          );
        })}
      </ul>
      {error && <p className="error-text" role="alert">{error}</p>}
    </div>
  );
}
