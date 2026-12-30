import { useEffect, useRef, useState } from 'react';
import { useLoad } from '../../hooks/useLoad.ts';
import { api } from '../../ipc.ts';
import { CHOICES, choose, personalityProblem, rewrite, textOf, wouldReplace } from '../../lib/personality.ts';
import type { PersonalitySettings } from '../../types.ts';
import { ConfirmDialog } from '../common/Dialog.tsx';

/** Each change is saved at once; text fields when you leave them. */
export function PersonalitySection() {
  const saved = useRef<PersonalitySettings | null>(null);
  const { data, setData, error, reload } = useLoad(async () => {
    const settings = await api.getPersonalitySettings();
    saved.current = settings;
    return settings;
  });
  const [status, setStatus] = useState<string | null>(null);
  /** An edit of a ready-made text that would replace the user's own. */
  const [replacing, setReplacing] = useState<PersonalitySettings | null>(null);

  const edit = (next: PersonalitySettings) => {
    setData(next);
    const problem = saved.current && personalityProblem(next, saved.current);
    setStatus(problem ? `Not saved yet: ${problem}` : 'Not saved yet.');
  };

  const save = async (next: PersonalitySettings) => {
    const before = saved.current;
    if (!before) return;
    if (next.personality === before.personality && next.agent_name.trim() === before.agent_name
      && next.own_text === before.own_text) {
      setStatus(null);
      return;
    }
    const problem = personalityProblem(next, before);
    if (problem) {
      setStatus(`Not saved yet: ${problem}`);
      return;
    }
    const send = { ...next, agent_name: next.agent_name.trim() };
    saved.current = send;
    try {
      await api.setPersonalitySettings({
        personality: send.personality, agent_name: send.agent_name, own_text: send.own_text,
      });
      setStatus('Saved. It applies from the next message.');
    } catch (e) {
      // What was typed stays on screen, so that it can be tried again.
      if (saved.current === send) saved.current = before;
      setStatus(`Not saved: ${String(e)}`);
    }
  };

  const change = (next: PersonalitySettings) => {
    edit(next);
    void save(next);
  };

  // Going to another tab takes the field away without the user leaving it first.
  const leave = useRef(() => {});
  leave.current = () => { if (data) void save(data); };
  useEffect(() => () => leave.current(), []);

  const type = (text: string) => {
    if (!data) return;
    const next = rewrite(data, text);
    if (wouldReplace(data)) setReplacing(next);
    else edit(next);
  };

  return (
    <section className="card" aria-labelledby="personality-heading">
      <h2 id="personality-heading">Personality</h2>
      {error && (
        <p className="error-text" role="alert">
          {error} <button type="button" onClick={() => void reload()}>Retry</button>
        </p>
      )}
      {data && (
        <>
          <fieldset className="choices">
            <legend>How it talks with you</legend>
            {CHOICES.map(choice => (
              <label className="check" key={choice.id}>
                <input
                  type="radio" name="personality"
                  checked={data.personality === choice.id}
                  onChange={() => change(choose(data, choice.id))}
                />
                <span>{choice.name}<span className="muted small block">{choice.hint}</span></span>
              </label>
            ))}
          </fieldset>

          <label className="field">
            <span>
              Name
              <span className="muted small block">What you call it. Can stay empty.</span>
            </span>
            <input
              className="text-field" type="text" autoComplete="off" spellCheck={false} value={data.agent_name}
              onChange={e => edit({ ...data, agent_name: e.target.value })}
              onBlur={() => void save(data)}
              onKeyDown={e => { if (e.key === 'Enter' && !e.nativeEvent.isComposing) void save(data); }}
            />
          </label>

          <div className="stacked">
            <label htmlFor="personality-text">What it is told about itself</label>
            <span className="muted small" id="personality-text-hint">
              {data.personality === 'custom'
                ? 'Your own text. It is kept when you choose another personality.'
                : 'If you change this text, it becomes “My own”.'}
              {' '}Reminders and memory work the same with any text.
            </span>
            <textarea
              id="personality-text" rows={9} aria-describedby="personality-text-hint"
              value={textOf(data)}
              onChange={e => type(e.target.value)}
              onBlur={() => void save(data)}
            />
          </div>
          <p role="status" className="muted small">{status}</p>
        </>
      )}

      {replacing && (
        <ConfirmDialog
          title="Replace your own text?"
          confirm="Replace it"
          danger
          onConfirm={() => { edit(replacing); setReplacing(null); }}
          onCancel={() => setReplacing(null)}
        >
          <p>
            You already wrote a text of your own. Changing this one puts it in its place. To go on
            with the text you wrote, cancel and choose “My own”.
          </p>
        </ConfirmDialog>
      )}
    </section>
  );
}
