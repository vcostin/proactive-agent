import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { useState } from 'react';
import { DownloadProgress } from '../../types';
import { formatBytes } from './format';
import { ProgressBar } from './ProgressBar';
import { SetupOverview } from './types';

interface Props {
  overview: SetupOverview;
  /** Path of the model in use, "" when none. */
  currentModel: string;
  progress: Record<string, DownloadProgress>;
  refresh: () => Promise<unknown>;
  onBack: () => void;
  onComplete: (modelPath: string) => void;
}

/** Step 2: the AI model that writes the replies. */
export function ModelStep({ overview, currentModel, progress, refresh, onBack, onComplete }: Props) {
  const { chat_models: models, gpu_memory_bytes: gpu, free_bytes: free } = overview;
  const current = models.find(m => m.path === currentModel);
  const [selected, setSelected] = useState(current?.id ?? overview.preselected_model);
  const [active, setActive] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const model = models.find(m => m.id === selected);

  const use = async (path: string) => {
    await invoke('swap_model', { modelPath: path });
    onComplete(path);
  };

  const downloadAndUse = async () => {
    if (!model) return;
    setError(null);
    setActive(model.id);
    try {
      await use(model.installed ? model.path : await invoke<string>('download_chat_model', { modelId: model.id }));
    } catch (e) {
      setError(String(e));
    } finally {
      setActive(null);
      await refresh();
    }
  };

  const discard = async (id: string) => {
    setError(null);
    try {
      await invoke('discard_model_download', { modelId: id });
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  };

  const pickFile = async () => {
    setError(null);
    try {
      const path = await open({
        title: 'Choose a model file',
        filters: [{ name: 'Model file (.gguf)', extensions: ['gguf'] }],
        multiple: false,
      });
      if (typeof path === 'string') await use(path);
    } catch (e) {
      setError(String(e));
    }
  };

  const action = !model
    ? 'Choose a model above'
    : model.installed
      ? 'Use this model'
      : error
        ? 'Try again'
        : model.partial_bytes > 0
          ? `Resume download (${formatBytes(model.size_bytes - model.partial_bytes)} left)`
          : `Download (${formatBytes(model.size_bytes)})`;

  return (
    <div className="setup-step">
      <p className="setup-text">
        The model is the AI that writes the replies. Bigger models answer better but
        need more memory and disk space. You can change it later; your conversation
        is kept.
      </p>
      <p className="setup-muted">
        {gpu
          ? `Graphics memory: ${Math.round(gpu / 2 ** 30)} GB.`
          : 'Your graphics memory could not be detected. If unsure, pick the smallest model.'}
        {free !== null && ` Free disk space: ${formatBytes(free)}.`}
      </p>

      <ul className="setup-list">
        {models.map(m => (
          <li key={m.id} className={`setup-card${selected === m.id ? ' is-selected' : ''}`}>
            <label className="setup-card-head">
              <input
                type="radio"
                name="chat-model"
                checked={selected === m.id}
                disabled={active !== null}
                onChange={() => { setSelected(m.id); setError(null); }}
              />
              <span className="setup-card-title">
                {m.name}
                {m.recommended && <span className="setup-badge">Recommended</span>}
              </span>
              <span className="setup-card-size">
                {m.installed ? '✓ Downloaded' : formatBytes(m.size_bytes)}
              </span>
            </label>
            <p className="setup-muted">{m.description}</p>
            {m.fits === false && (
              <p className="setup-warning">
                Larger than your graphics memory. It will run, but slowly.
              </p>
            )}
            {active === m.id && !m.installed && <ProgressBar progress={progress[m.id]} />}
            {active === null && !m.installed && m.partial_bytes > 0 && (
              <p className="setup-muted">
                {formatBytes(m.partial_bytes)} already downloaded.{' '}
                <button type="button" className="setup-link" onClick={() => discard(m.id)}>
                  Delete it
                </button>
              </p>
            )}
          </li>
        ))}
      </ul>

      {error && <p className="setup-error" role="alert">{error}</p>}

      <div className="setup-actions">
        {active !== null && !model?.installed ? (
          <button onClick={() => invoke('cancel_download', { id: active })}>Stop download</button>
        ) : (
          <>
            <button onClick={onBack} disabled={active !== null}>Back</button>
            <button className="primary" onClick={downloadAndUse} disabled={!model || active !== null}>
              {action}
            </button>
          </>
        )}
      </div>

      <div className="setup-own-file">
        <p className="setup-muted">
          Already have a model file (its name ends in .gguf)?
        </p>
        <button onClick={pickFile} disabled={active !== null}>Choose my own file…</button>
      </div>
    </div>
  );
}
