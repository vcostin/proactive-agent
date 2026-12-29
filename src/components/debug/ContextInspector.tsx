import { useEffect, useState } from 'react';
import { useLoad } from '../../hooks/useLoad.ts';
import { api } from '../../ipc.ts';

/** Rough estimate, only for the parts the backend does not count. */
const estimate = (text: string) => Math.ceil(text.split(/\s+/).length * 4 / 3);

export function ContextInspector() {
  const { data: ctx, reload } = useLoad(api.getLastContext);
  const [window_, setWindow] = useState<number | null>(null);

  useEffect(() => {
    api.getGenSettings().then(s => setWindow(s.context_window_tokens)).catch(() => {});
    const timer = setInterval(() => void reload(), 3000);
    return () => clearInterval(timer);
  }, [reload]);

  if (!ctx) return <p className="muted">no context yet — send a message first</p>;

  const recent = ctx.recent_turns.map(t => `[${t.role}] ${t.content}`).join('\n\n');
  const sections = [
    { label: ctx.persona.label, tokens: ctx.persona.token_count, content: ctx.persona.content },
    { label: ctx.semantic.label, tokens: ctx.semantic.token_count, content: ctx.semantic.content },
    { label: ctx.episodic.label, tokens: ctx.episodic.token_count, content: ctx.episodic.content },
    { label: `recent turns (${ctx.recent_turns.length})`, tokens: estimate(recent), content: recent },
    { label: 'user input', tokens: estimate(ctx.user_input), content: ctx.user_input },
  ];
  const total = sections.reduce((sum, s) => sum + s.tokens, 0);

  return (
    <>
      <p className="muted">{total} / {window_ ?? '?'} tokens</p>
      {sections.map((s, i) => (
        <details key={i}>
          <summary>{s.label} <span className="muted">{s.tokens} tok</span></summary>
          <pre>{s.content || '(empty)'}</pre>
        </details>
      ))}
    </>
  );
}
