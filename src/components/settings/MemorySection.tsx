import { useState } from 'react';
import { useLoad } from '../../hooks/useLoad.ts';
import { api } from '../../ipc.ts';
import { keepFocus } from '../../lib/focus.ts';

export function MemorySection() {
  const { data, error, reload } = useLoad(api.listFacts);
  const [actionError, setActionError] = useState<string | null>(null);

  const forget = async (id: string) => {
    setActionError(null);
    try {
      await api.forgetFact(id);
      await reload();
    } catch (e) {
      setActionError(String(e));
    }
  };

  return (
    <section className="card" aria-labelledby="memory-heading">
      <h2 id="memory-heading">What I remember about you</h2>
      {(error || actionError) && (
        <p className="error-text" role="alert">
          {actionError ?? error} <button type="button" onClick={() => void reload()}>Reload</button>
        </p>
      )}
      {data && data.length > 0 && (
        <p className="muted small">
          Forgetting a fact does not delete the message it came from, nor a note below that mentions it. You can
          delete notes one by one. To delete messages too, erase the whole chat.
        </p>
      )}
      {data && data.length === 0 && <p className="muted">Nothing yet. Facts appear here as we talk.</p>}
      <ul className="rows">
        {(data ?? []).map(fact => (
          <li key={fact.id} className="row">
            <div className="row-text">
              {fact.text}
              <div className="muted small">
                {fact.category && `${fact.category} · `}
                {new Date(fact.created_at).toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year: 'numeric' })}
              </div>
            </div>
            <div className="row-actions">
              <button type="button" aria-label={`Forget: ${fact.text}`} onClick={() => void keepFocus(() => forget(fact.id))}>
                Forget
              </button>
            </div>
          </li>
        ))}
      </ul>
    </section>
  );
}
