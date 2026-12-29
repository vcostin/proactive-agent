import { useState } from 'react';
import { useLoad } from '../../hooks/useLoad.ts';
import type { useModelState } from '../../hooks/useModelState.ts';
import { api, pickModelFile } from '../../ipc.ts';
import { basename } from '../../lib/paths.ts';
import { ConfirmDialog } from '../common/Dialog.tsx';

interface Props {
  activeModel: string;
  modelState: ReturnType<typeof useModelState>;
  onModelLoaded: (path: string) => void;
  onModelCleared: () => void;
}

const STATE_LABEL = { online: 'Ready', loading: 'Loading…', offline: 'Not running' };

export function ModelsView({ activeModel, modelState, onModelLoaded, onModelCleared }: Props) {
  const { data: models, error, reload } = useLoad(api.listModels);
  const [loading, setLoading] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [unloading, setUnloading] = useState(false);

  const load = async (path: string) => {
    setLoading(path);
    setActionError(null);
    try {
      await api.swapModel(path);
      onModelLoaded(path);
      await reload();
    } catch (e) {
      setActionError(String(e));
    } finally {
      setLoading(null);
    }
  };

  const browse = async () => {
    setActionError(null);
    try {
      const path = await pickModelFile();
      if (path) await load(path);
    } catch (e) {
      setActionError(String(e));
    }
  };

  const unload = async () => {
    try {
      await api.clearModel();
      setUnloading(false);
      onModelCleared();
    } catch (e) {
      setUnloading(false);
      setActionError(String(e));
    }
  };

  return (
    <div className="page">
      <h1>Models</h1>
      <p className="muted">
        The model is the part that writes the replies. It is a file ending in .gguf on this computer.
      </p>
      <div className="button-row">
        <button type="button" className="primary" onClick={() => void browse()} disabled={loading !== null}>
          Choose a file…
        </button>
        <button type="button" onClick={() => void reload()}>Refresh</button>
        {activeModel && (
          <button type="button" className="danger" onClick={() => setUnloading(true)}>Unload model…</button>
        )}
      </div>
      {(error || actionError) && <p className="error-text" role="alert">{actionError ?? error}</p>}
      {models && models.length === 0 && (
        <p className="card">No model files found. Choose one from anywhere on your computer.</p>
      )}
      <ul className="rows">
        {(models ?? []).map(model => {
          const name = basename(model.filename);
          const active = name === basename(activeModel);
          const path = model.path ?? model.filename;
          const stopped = active && modelState === 'offline';
          return (
            <li key={model.filename} className={active ? 'row card active' : 'row card'}>
              <div className="row-text">
                <strong>{name}</strong>
                <div className="muted small">
                  {[model.param_count, model.quant_type, size(model.file_size_bytes)].filter(Boolean).join(' · ')}
                </div>
                {active && modelState && <div className="small">In use · {STATE_LABEL[modelState]}</div>}
              </div>
              <div className="row-actions">
                <button
                  type="button"
                  aria-label={`${stopped ? 'Restart' : 'Use'} ${name}`}
                  disabled={(active && !stopped) || loading !== null}
                  onClick={() => void load(path)}
                >
                  {loading === path ? 'Loading…' : stopped ? 'Restart' : active ? 'In use' : 'Use'}
                </button>
              </div>
            </li>
          );
        })}
      </ul>

      {unloading && (
        <ConfirmDialog
          title="Unload the model?"
          confirm="Unload"
          danger
          onConfirm={() => void unload()}
          onCancel={() => setUnloading(false)}
        >
          <p>
            You go back to setup to choose a model again. Your conversation and memory are kept.
          </p>
        </ConfirmDialog>
      )}
    </div>
  );
}

function size(bytes: number) {
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
  if (bytes >= 1024 ** 2) return `${Math.round(bytes / 1024 ** 2)} MB`;
  return '';
}
