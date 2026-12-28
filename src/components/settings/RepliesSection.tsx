import { type FormEvent, useState } from 'react';
import { useLoad } from '../../hooks/useLoad.ts';
import { api } from '../../ipc.ts';
import type { GenSettings } from '../../types.ts';

const CONTEXT_SIZES = [2048, 4096, 8192, 16384, 32768, 65536, 131072];

/** Changes not saved yet. Kept outside, so that looking at another tab does not drop them. */
let unsaved: GenSettings | null = null;

export function RepliesSection() {
  const { data: saved, error, reload } = useLoad(api.getGenSettings);
  const [draft, setDraft] = useState(unsaved);
  const [status, setStatus] = useState<string | null>(null);
  const data = draft ?? saved;
  const edit = (next: GenSettings | null) => {
    unsaved = next;
    setDraft(next);
  };

  const change = (patch: Partial<GenSettings>) => {
    if (data) edit({ ...data, ...patch });
    setStatus(null);
  };

  const save = async (e: FormEvent) => {
    e.preventDefault();
    if (!data) return;
    setStatus('Saving…');
    try {
      await api.setGenSettings(data);
      await reload();
      edit(null);
      setStatus('Saved.');
    } catch (err) {
      setStatus(`Not saved: ${String(err)}`);
    }
  };

  const sizes = data && !CONTEXT_SIZES.includes(data.context_window_tokens)
    ? [...CONTEXT_SIZES, data.context_window_tokens].sort((a, b) => a - b)
    : CONTEXT_SIZES;

  return (
    <section className="card" aria-labelledby="replies-heading">
      <h2 id="replies-heading">Replies</h2>
      {error && (
        <p className="error-text" role="alert">
          {error} <button type="button" onClick={() => void reload()}>Retry</button>
        </p>
      )}
      {data && (
        <form onSubmit={e => void save(e)}>
          <label className="check">
            <input type="checkbox" checked={data.thinking} onChange={e => change({ thinking: e.target.checked })} />
            <span>
              Think before replying
              <span className="muted small block">Often better answers, but you wait longer.</span>
            </span>
          </label>

          <Slider label="Creativity" hint="Temperature" min={0} max={2} value={data.temperature}
            onChange={temperature => change({ temperature })} />
          <Slider label="Word variety" hint="Top-p" min={0} max={1} value={data.top_p}
            onChange={top_p => change({ top_p })} />

          <label className="field">
            <span>
              Context size
              <span className="muted small block">How much the model can keep in view at once. Larger uses more memory.</span>
            </span>
            <select
              value={data.context_window_tokens}
              onChange={e => change({ context_window_tokens: Number(e.target.value) })}
            >
              {sizes.map(n => <option key={n} value={n}>{n.toLocaleString('en-GB')} tokens</option>)}
            </select>
          </label>

          <div className="field">
            <label htmlFor="gpu-mode">
              Graphics card
              <span className="muted small block">Model layers placed on the graphics card.</span>
            </label>
            <div className="inline">
              <select
                id="gpu-mode"
                value={data.gpu_layers === null ? 'auto' : 'manual'}
                onChange={e => change({ gpu_layers: e.target.value === 'auto' ? null : 32 })}
              >
                <option value="auto">Automatic</option>
                <option value="manual">Choose a number</option>
              </select>
              {data.gpu_layers !== null && (
                <input
                  type="number" min={0} max={999} step={1} required
                  aria-label="Number of layers on the graphics card"
                  value={Number.isNaN(data.gpu_layers) ? '' : data.gpu_layers}
                  onChange={e => change({ gpu_layers: e.target.valueAsNumber })}
                />
              )}
            </div>
          </div>

          <div className="button-row">
            <button type="submit" className="primary">Save</button>
            {draft && <button type="button" onClick={() => { edit(null); setStatus(null); }}>Undo changes</button>}
            <span role="status">{status ?? (draft && 'Not saved yet.')}</span>
          </div>
          <p className="muted small">Changing the context size or graphics card restarts the model.</p>
        </form>
      )}
    </section>
  );
}

function Slider({ label, hint, min, max, value, onChange }: {
  label: string; hint: string; min: number; max: number; value: number; onChange: (n: number) => void;
}) {
  return (
    <label className="field">
      <span>{label}<span className="muted small block">{hint}</span></span>
      <span className="inline">
        <input type="range" min={min} max={max} step={0.05} value={value}
          onChange={e => onChange(Number(e.target.value))} />
        <output>{value.toFixed(2)}</output>
      </span>
    </label>
  );
}
