import { useState } from 'react';
import { useLoad } from '../../hooks/useLoad.ts';
import { api } from '../../ipc.ts';
import type { ProactivityConfig } from '../../types.ts';

const MAX_PER_DAY = 50;
const TIME = /^([01]\d|2[0-3]):[0-5]\d$/;

/** Whether `time` lies in the quiet hours, which may go past midnight. "HH:MM" sorts as text. */
const isQuiet = (time: string, start: string, end: string) =>
  start <= end ? start <= time && time < end : time >= start || time < end;

/** Each change is saved at once. */
export function ProactivitySection() {
  const { data, setData, error, reload } = useLoad(api.getProactivitySettings);
  const [status, setStatus] = useState<string | null>(null);

  const change = async (patch: Partial<ProactivityConfig>) => {
    if (!data) return;
    const next = { ...data, ...patch };
    setData(next);
    // A half-typed value is kept on screen but not saved.
    if (!TIME.test(next.quiet_start) || !TIME.test(next.quiet_end) || !TIME.test(next.hello_time)
      || !Number.isInteger(next.max_check_ins_per_day) || next.max_check_ins_per_day < 0) {
      setStatus('Not saved yet: finish the value.');
      return;
    }
    if (next.max_check_ins_per_day > MAX_PER_DAY) {
      setStatus(`Not saved: at most ${MAX_PER_DAY} check-ins per day.`);
      return;
    }
    if (next.daily_hello && isQuiet(next.hello_time, next.quiet_start, next.quiet_end)) {
      setStatus(`Not saved yet: ${next.hello_time}, the hour to write to you first, is within the quiet hours. Change one of the two.`);
      return;
    }
    try {
      await api.setProactivitySettings(next);
      setStatus('Saved.');
    } catch (e) {
      setStatus(`Not saved: ${String(e)}`);
      void reload();
    }
  };

  const toggle = (
    key: 'check_ins' | 'daily_hello' | 'desktop_notifications' | 'keep_running_in_background',
    label: string, hint: string, disabled = false,
  ) => (
    <label className="check">
      <input type="checkbox" checked={data![key]} disabled={disabled} onChange={e => void change({ [key]: e.target.checked })} />
      <span>{label}<span className="muted small block">{hint}</span></span>
    </label>
  );

  return (
    <section className="card" aria-labelledby="proactivity-heading">
      <h2 id="proactivity-heading">Speaking up</h2>
      {error && (
        <p className="error-text" role="alert">
          {error} <button type="button" onClick={() => void reload()}>Retry</button>
        </p>
      )}
      {data && (
        <>
          {toggle('check_ins', 'Check in with me', 'Messages I did not ask for. Reminders always arrive.')}
          <label className="field">
            <span>Check-ins per day, at most</span>
            <input
              type="number" min={0} max={MAX_PER_DAY} step={1}
              disabled={!data.check_ins}
              value={Number.isNaN(data.max_check_ins_per_day) ? '' : data.max_check_ins_per_day}
              onChange={e => void change({ max_check_ins_per_day: e.target.valueAsNumber })}
            />
          </label>
          {toggle(
            'daily_hello', 'Write to me first, once a day',
            data.check_ins
              ? 'Just to talk, and on top of the check-ins above. Less often when you do not answer.'
              : 'Needs "Check in with me" to be on.',
            !data.check_ins,
          )}
          <label className="field">
            <span>At about</span>
            <input
              type="time" required disabled={!data.check_ins || !data.daily_hello} value={data.hello_time}
              onChange={e => void change({ hello_time: e.target.value })}
            />
          </label>
          <fieldset className="field">
            <legend>Quiet hours<span className="muted small block">No check-ins and no daily message between these times.</span></legend>
            <div className="inline">
              <input type="time" required aria-label="Quiet hours start" value={data.quiet_start}
                onChange={e => void change({ quiet_start: e.target.value })} />
              <span>to</span>
              <input type="time" required aria-label="Quiet hours end" value={data.quiet_end}
                onChange={e => void change({ quiet_end: e.target.value })} />
            </div>
          </fieldset>
          {toggle('desktop_notifications', 'Desktop notifications', 'Show a notification when the window is not in front.')}
          {toggle('keep_running_in_background', 'Keep running in the background', 'Closing the window hides it instead of quitting.')}
          <p role="status" className="muted small">{status}</p>
        </>
      )}
    </section>
  );
}
