import { useState } from 'react';
import { useLoad } from '../../hooks/useLoad.ts';
import { api } from '../../ipc.ts';
import { keepFocus } from '../../lib/focus.ts';

export function NotesSection() {
  const { data, error, reload } = useLoad(api.listNotes);
  const [actionError, setActionError] = useState<string | null>(null);

  const forget = async (id: string) => {
    setActionError(null);
    try {
      await api.forgetNote(id);
      await reload();
    } catch (e) {
      setActionError(String(e));
    }
  };

  return (
    <section className="card" aria-labelledby="notes-heading">
      <h2 id="notes-heading">What we talked about</h2>
      {(error || actionError) && (
        <p className="error-text" role="alert">
          {actionError ?? error} <button type="button" onClick={() => void reload()}>Reload</button>
        </p>
      )}
      {data && data.length > 0 && (
        <p className="muted small">
          Deleting a note does not delete the messages or the facts from that conversation.
        </p>
      )}
      {data && data.length === 0 && (
        <p className="muted">Nothing yet. About half an hour after a longer talk, a short note about it appears here.</p>
      )}
      <ul className="rows">
        {(data ?? []).map(note => (
          <li key={note.id} className="row">
            <div className="row-text">
              <strong>{note.topic}</strong>
              <div>{note.summary}</div>
              {note.open && <div>Still open: {note.open}</div>}
              <div className="muted small">
                {new Date(note.started_at).toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year: 'numeric' })}
              </div>
            </div>
            <div className="row-actions">
              <button type="button" aria-label={`Delete the note: ${note.topic}`} onClick={() => void keepFocus(() => forget(note.id))}>
                Delete
              </button>
            </div>
          </li>
        ))}
      </ul>
    </section>
  );
}
