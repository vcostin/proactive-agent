import { useEffect, useState } from 'react';
import { subscribe } from '../../ipc.ts';
import type { SidecarHealthEvent } from '../../types.ts';

export function SidecarHealth() {
  const [health, setHealth] = useState<Record<string, SidecarHealthEvent>>({});

  useEffect(() => subscribe({
    sidecar_health: e => setHealth(prev => ({ ...prev, [e.name]: e })),
  }).close, []);

  return (
    <>
      {['llama', 'embed'].map(name => {
        const s = health[name];
        return (
          <div key={name} className="kv">
            <span><span className={`dot ${s?.state ?? ''}`} aria-hidden="true" /> {name} :{s?.port ?? '—'}</span>
            <span className="muted">
              {s ? `${s.state} · ${s.latency_ms} ms · ${s.status_code || '—'}` : 'no report yet'}
            </span>
          </div>
        );
      })}
    </>
  );
}
