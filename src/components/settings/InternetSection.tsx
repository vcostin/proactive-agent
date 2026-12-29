import { type KeyboardEvent, useRef, useState } from 'react';
import { useLoad } from '../../hooks/useLoad.ts';
import { api } from '../../ipc.ts';
import { searchUnfinished } from '../../lib/web.ts';
import type { InternetConfig } from '../../types.ts';

const SERVICES: { id: InternetConfig['search_service']; name: string; hint: string }[] = [
  { id: 'wikipedia', name: 'Wikipedia', hint: 'Nothing to set up. An encyclopedia, not news.' },
  { id: 'searxng', name: 'SearXNG', hint: 'Your own search server.' },
  { id: 'tavily', name: 'Tavily', hint: 'A search service that needs a key. It sees every search.' },
];

type Test = { state: 'running' } | { state: 'found'; titles: string[] } | { state: 'failed'; error: string };

/** Each change is saved at once; text fields when you leave them or press Enter. */
export function InternetSection() {
  const saved = useRef<InternetConfig | null>(null);
  const { data, setData, error, reload } = useLoad(async () => {
    const settings = await api.getInternetSettings();
    saved.current = settings;
    return settings;
  });
  const [status, setStatus] = useState<string | null>(null);
  const [test, setTest] = useState<Test | null>(null);
  const testRun = useRef(0);

  /** Shows a change without saving it. An earlier test no longer applies. */
  const edit = (next: InternetConfig) => {
    setData(next);
    testRun.current++;
    setTest(null);
    setStatus('Not saved yet.');
  };

  const save = async (next: InternetConfig) => {
    const before = saved.current;
    if (!before) return;
    const problem = searchUnfinished(next);
    let send = {
      ...next, searxng_url: next.searxng_url.trim(), tavily_key: next.tavily_key.trim(),
    };
    if (problem) {
      setStatus(`Not saved yet: ${problem}`);
      // The switch for links must work even while the search is half set up.
      if (next.read_links === before.read_links) return;
      send = { ...before, read_links: next.read_links };
    }
    saved.current = send;
    try {
      await api.setInternetSettings(send);
      setStatus(problem ? `Link reading saved. Search not saved yet: ${problem}` : 'Saved.');
    } catch (e) {
      saved.current = before;
      setStatus(`Not saved: ${String(e)}`);
      void reload();
    }
  };

  const change = (patch: Partial<InternetConfig>) => {
    if (!data) return;
    const next = { ...data, ...patch };
    edit(next);
    void save(next);
  };

  const commit = () => {
    const before = saved.current;
    if (!data || !before) return;
    if (data.searxng_url !== before.searxng_url || data.tavily_key !== before.tavily_key
      || data.search !== before.search || data.search_service !== before.search_service) void save(data);
  };

  const onEnter = (e: KeyboardEvent) => {
    if (e.key === 'Enter' && !e.nativeEvent.isComposing) commit();
  };

  const trySearch = async () => {
    if (!data) return;
    const problem = searchUnfinished(data);
    if (problem) {
      setStatus(`Not saved yet: ${problem}`);
      return;
    }
    const run = ++testRun.current;
    setTest({ state: 'running' });
    let result: Test;
    try {
      result = { state: 'found', titles: await api.testSearch(data) };
    } catch (e) {
      result = { state: 'failed', error: String(e) };
    }
    if (run === testRun.current) setTest(result);
  };

  return (
    <section className="card" aria-labelledby="internet-heading">
      <h2 id="internet-heading">Internet</h2>
      <p className="muted">
        Everything else stays on this computer. These two use the internet, and are off until you
        turn them on.
      </p>
      {error && (
        <p className="error-text" role="alert">
          {error} <button type="button" onClick={() => void reload()}>Retry</button>
        </p>
      )}
      {data && (
        <>
          <label className="check">
            <input type="checkbox" checked={data.read_links} onChange={e => change({ read_links: e.target.checked })} />
            <span>
              Read links I paste
              <span className="muted small block">The site sees a visit from this computer, as when you open it in a browser.</span>
            </span>
          </label>
          <label className="check">
            <input type="checkbox" checked={data.search} onChange={e => change({ search: e.target.checked })} />
            <span>
              Search the web
              <span className="muted small block">
                The assistant writes the search words, and they are sent to the service you choose.
                The first pages found are opened. You see all of it in the chat.
              </span>
            </span>
          </label>

          {data.search && (
            <>
              <fieldset className="choices">
                <legend>Search with</legend>
                {SERVICES.map(service => (
                  <label className="check" key={service.id}>
                    <input
                      type="radio" name="search-service"
                      checked={data.search_service === service.id}
                      onChange={() => change({ search_service: service.id })}
                    />
                    <span>{service.name}<span className="muted small block">{service.hint}</span></span>
                  </label>
                ))}
              </fieldset>

              {data.search_service === 'searxng' && (
                <label className="field">
                  <span>
                    Server address
                    <span className="muted small block">
                      Starts with http:// or https://. The server’s settings must allow the <code>json</code> format.
                    </span>
                  </span>
                  <input
                    className="text-field" type="url" spellCheck={false} value={data.searxng_url}
                    onChange={e => edit({ ...data, searxng_url: e.target.value })}
                    onBlur={commit} onKeyDown={onEnter}
                  />
                </label>
              )}
              {data.search_service === 'tavily' && (
                <label className="field">
                  <span>
                    Tavily key
                    <span className="muted small block">Stored on this computer, in the settings file.</span>
                  </span>
                  <input
                    className="text-field" type="password" autoComplete="off" spellCheck={false} value={data.tavily_key}
                    onChange={e => edit({ ...data, tavily_key: e.target.value })}
                    onBlur={commit} onKeyDown={onEnter}
                  />
                </label>
              )}

              <div className="button-row">
                <button type="button" onClick={() => void trySearch()} disabled={test?.state === 'running'}>
                  Try the search
                </button>
              </div>
              <div role="status">
                {test?.state === 'running' && <p className="muted">Searching…</p>}
                {test?.state === 'failed' && <p className="error-text">{test.error}</p>}
                {test?.state === 'found' && (test.titles.length === 0
                  ? <p>The search works, but found nothing.</p>
                  : (
                    <>
                      <p>The search works. It found:</p>
                      <ul className="found-titles">
                        {test.titles.map((title, i) => <li key={i} title={title}>{title}</li>)}
                      </ul>
                    </>
                  ))}
              </div>
            </>
          )}

          <p className="muted small">
            Pages need room: with a context size of 16,384 tokens (above, under Replies) it can read
            longer articles.
          </p>
          <p role="status" className="muted small">{status}</p>
        </>
      )}
    </section>
  );
}
