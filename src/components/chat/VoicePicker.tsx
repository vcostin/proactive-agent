/**
 * The installed and downloadable voices. Choosing one persists it in the
 * backend; downloading does not change the selection.
 */
import { useCallback, useEffect, useState } from 'react';
import { api, subscribe } from '../../ipc.ts';
import { keepFocus } from '../../lib/focus.ts';
import type { CuratedPiperVoice, DownloadProgress } from '../../types.ts';
import { formatBytes } from '../setup/format.ts';
import { VoiceTermsDialog } from './VoiceTermsDialog.tsx';

type Voice = CuratedPiperVoice;

const GROUPS: { kind: Voice['kind']; title: string; about: string }[] = [
  {
    kind: 'natural',
    title: 'Natural',
    about: 'More like a person talking. Needs about 500 MB of memory while it speaks. ' +
      'The first one is a large download, the others are then tiny.',
  },
  {
    kind: 'simple',
    title: 'Simple',
    about: 'Clear but flat, and light on the computer.',
  },
];

export function VoicePicker() {
  const [voices, setVoices] = useState<Voice[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [progress, setProgress] = useState<DownloadProgress | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** What to do once the user has agreed to the terms. */
  const [asking, setAsking] = useState<{ voice: Voice; action: Action } | null>(null);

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

  type Action = (accepted: boolean) => Promise<void>;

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

  /** Something that may have to download the voice first. */
  const fetchAnd = (voice: Voice, action: Action) => {
    if (voice.needs_consent && !voice.installed) setAsking({ voice, action });
    else void run(voice.id, () => action(false));
  };

  const row = (voice: Voice) => {
    const selected = voice.id === selectedId;
    const busy = busyId === voice.id;
    const loading = busy && progress && progress.downloaded < progress.total;
    const status = loading
      ? `${formatBytes(progress.downloaded)} of ${formatBytes(progress.total)}`
      : busy ? 'working…' : voice.installed ? 'Installed' : `${formatBytes(voice.download_bytes)} to download`;
    return (
      <li key={voice.id} className="row">
        <div className="row-text">
          <strong>{voice.label}</strong> <span className="muted">{voice.about}</span>
          <div className="muted small">
            {voice.languages.join(', ')} · {status}
          </div>
        </div>
        <div className="row-actions">
          {loading && voice.kind === 'natural' && (
            <button
              type="button"
              aria-label={`Stop downloading ${voice.label}`}
              onClick={() => { api.cancelVoiceDownload().catch(e => setError(String(e))); }}
            >
              Stop
            </button>
          )}
          <button
            type="button"
            aria-label={`Preview ${voice.label}`}
            disabled={busyId != null}
            onClick={() => fetchAnd(voice, accepted => api.previewVoice(voice.id, accepted))}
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
                onClick={() => fetchAnd(voice, accepted => api.downloadVoice(voice.id, accepted))}
              >
                Download
              </button>
            )}
        </div>
      </li>
    );
  };

  const missing = busyId === null && voices.find(v => v.id === selectedId && !v.installed);

  return (
    <div>
      {missing && (
        <p className="error-text">
          The files of {missing.label}, the voice you chose, are missing. Until you download it again, a simple voice
          reads to you.
        </p>
      )}
      {GROUPS.map(({ kind, title, about }) => (
        <section key={kind} aria-labelledby={`voices-${kind}`} className="voice-group">
          <h3 id={`voices-${kind}`}>{title}</h3>
          <p className="muted small">{about}</p>
          <ul className="rows">{voices.filter(v => v.kind === kind).map(row)}</ul>
        </section>
      ))}
      {error && <p className="error-text" role="alert">{error}</p>}
      {asking && (
        <VoiceTermsDialog
          size={formatBytes(asking.voice.download_bytes)}
          onCancel={() => setAsking(null)}
          onAgree={() => {
            setAsking(null);
            void run(asking.voice.id, () => asking.action(true));
          }}
        />
      )}
    </div>
  );
}
