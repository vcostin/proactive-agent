import { useEffect, useState } from 'react';
import { useLoad } from '../../hooks/useLoad.ts';
import { api, subscribe } from '../../ipc.ts';

export function FollowupsPanel() {
  const { data, error, reload } = useLoad(api.listFollowups);
  const [actionError, setActionError] = useState<string | null>(null);

  useEffect(() => subscribe({ followups_changed: () => void reload() }).close, [reload]);

  const run = (action: Promise<void>) => {
    setActionError(null);
    action.then(reload).catch(e => setActionError(String(e)));
  };

  return (
    <>
      {(error || actionError) && <p className="error-text">{actionError ?? error}</p>}
      {data?.length === 0 && <p className="muted">no pending follow-ups</p>}
      {data?.map(f => (
        <div key={f.id} className="debug-item">
          <div>{f.message}</div>
          <div className="muted">{f.id} · {f.kind} · {f.fire_at}</div>
          <div className="button-row">
            <button type="button" onClick={() => run(api.fireFollowupNow(f.id))}>Fire now</button>
            <button type="button" onClick={() => run(api.cancelFollowup(f.id))}>Cancel</button>
          </div>
        </div>
      ))}
    </>
  );
}
