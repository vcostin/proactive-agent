import { useEffect, useState } from 'react';
import { subscribe } from '../ipc.ts';
import type { SidecarHealthEvent } from '../types.ts';

/** State of the chat model server; null until the first health report. */
export function useModelState() {
  const [state, setState] = useState<SidecarHealthEvent['state'] | null>(null);

  useEffect(() => subscribe({
    sidecar_health: health => {
      if (health.name === 'llama') setState(health.state ?? (health.alive ? 'online' : 'offline'));
    },
  }).close, []);

  return state;
}
