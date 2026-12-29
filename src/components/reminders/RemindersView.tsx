import { useEffect, useState } from 'react';
import { useLoad } from '../../hooks/useLoad.ts';
import { api, subscribe } from '../../ipc.ts';
import { keepFocus } from '../../lib/focus.ts';
import { friendlyWhen } from '../../lib/time.ts';

export function RemindersView() {
  const { data, error, reload } = useLoad(api.listFollowups);
  const [now, setNow] = useState(() => new Date());
  const [actionError, setActionError] = useState<string | null>(null);

  useEffect(() => subscribe({ followups_changed: () => void reload() }).close, [reload]);
  // Keep "today" and "tomorrow" true while the view stays open.
  useEffect(() => {
    const timer = setInterval(() => setNow(new Date()), 30_000);
    return () => clearInterval(timer);
  }, []);

  const cancel = async (id: string) => {
    setActionError(null);
    try {
      await api.cancelFollowup(id);
      await reload();
    } catch (e) {
      setActionError(String(e));
    }
  };

  const followups = [...(data ?? [])].sort((a, b) => Date.parse(a.fire_at) - Date.parse(b.fire_at));

  return (
    <div className="page">
      <h1>Reminders</h1>
      <p className="muted">
        What your assistant plans to say later. Reminders you asked for arrive on time; check-ins
        are its own idea and wait for quiet hours to end.
      </p>
      {(error || actionError) && (
        <p className="error-text" role="alert">
          {actionError ?? error} <button type="button" onClick={() => void reload()}>Reload</button>
        </p>
      )}
      {data && followups.length === 0 && (
        <p className="card">Nothing is pending. Try “remind me at 17:30 to call Ana” in the chat.</p>
      )}
      <ul className="rows">
        {followups.map(f => (
          <li key={f.id} className="row card">
            <div className="row-text">
              <div className="when">
                <time dateTime={f.fire_at}>{friendlyWhen(new Date(f.fire_at), now)}</time>
                <span className={`tag ${f.kind}`}>{f.kind === 'reminder' ? 'Reminder' : 'Check-in'}</span>
              </div>
              <div>{f.message}</div>
              {f.reason && <div className="muted small">Why: {f.reason}</div>}
            </div>
            <div className="row-actions">
              <button type="button" aria-label={`Cancel: ${f.message}`} onClick={() => void keepFocus(() => cancel(f.id))}>
                Cancel
              </button>
            </div>
          </li>
        ))}
      </ul>
    </div>
  );
}
