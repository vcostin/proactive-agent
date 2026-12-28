import { type FormEvent, useState } from 'react';
import { api } from '../../ipc.ts';
import { Dialog } from '../common/Dialog.tsx';

export function MemoryBrowser({ onClose }: { onClose: () => void }) {
  const [query, setQuery] = useState('');
  const [results, setResults] = useState<string[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const search = (e: FormEvent) => {
    e.preventDefault();
    if (!query.trim()) return;
    setError(null);
    api.searchMemory(query).then(setResults).catch(err => setError(String(err)));
  };

  return (
    <Dialog title="Search memory" onClose={onClose} wide>
      <form className="inline" onSubmit={search}>
        <input value={query} onChange={e => setQuery(e.target.value)} aria-label="Search query" autoFocus />
        <button type="submit" className="primary" disabled={!query.trim()}>Search</button>
      </form>
      {error && <p className="error-text" role="alert">{error}</p>}
      {results?.length === 0 && <p className="muted">no results</p>}
      {results?.map((r, i) => <div key={i} className="debug-item">{r}</div>)}
      <div className="dialog-actions">
        <button type="button" onClick={onClose}>Close</button>
      </div>
    </Dialog>
  );
}
