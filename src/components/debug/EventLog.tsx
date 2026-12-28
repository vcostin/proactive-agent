import { useEffect, useState } from 'react';
import { api, subscribe } from '../../ipc.ts';
import type { DebugEvent } from '../../types.ts';

const MAX = 500;
const TAGS = ['[MEMORY]', '[AUDIO]', '[SCHEDULER]', '[ADAPTER]', '[ORCHESTRATOR]', '[MONITOR]'];

/** Newest first, seeded from the backend's ring buffer. */
function useDebugEvents() {
  const [events, setEvents] = useState<DebugEvent[]>([]);
  useEffect(() => {
    let active = true;
    const sub = subscribe({
      debug_event: event => setEvents(prev => [event, ...prev].slice(0, MAX)),
    });
    api.getDebugEvents(MAX).then(initial => { if (active) setEvents(initial); }).catch(() => {});
    return () => { active = false; sub.close(); };
  }, []);
  return { events, clear: () => setEvents([]) };
}

export function EventLog() {
  const { events, clear } = useDebugEvents();
  const [filter, setFilter] = useState('');
  const shown = filter ? events.filter(e => e.component.includes(filter)) : events;

  return (
    <>
      <div className="button-row">
        {['', ...TAGS].map(tag => (
          <button key={tag} type="button" aria-pressed={filter === tag} onClick={() => setFilter(tag)}>
            {tag || 'all'}
          </button>
        ))}
        <span className="muted">{shown.length}</span>
        <button type="button" onClick={clear}>clear</button>
      </div>
      <div className="event-log" tabIndex={0}>
        {shown.length === 0 && <p className="muted">no events</p>}
        {shown.map((e, i) => (
          <div key={i} className="event">
            <span className="muted">{new Date(e.timestamp).toLocaleTimeString('en-GB')}</span>
            <span>{e.component}</span>
            <span>{e.message}</span>
          </div>
        ))}
      </div>
    </>
  );
}
