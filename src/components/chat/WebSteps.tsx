import { hostOf, isWebAddress } from '../../lib/web.ts';
import type { WebStep } from '../../types.ts';
import { ExternalLink } from '../common/ExternalLink.tsx';

/** What was looked up for a reply. Titles and addresses come from strangers: plain text only. */
export function WebSteps({ steps }: { steps?: WebStep[] }) {
  if (!steps?.length) return null;
  return (
    <ul className="web-steps" aria-label="Looked up on the internet">
      {steps.map((step, i) => (
        <li key={i} className={step.status}>
          {step.kind === 'page' ? <Page step={step} /> : <Search step={step} />}
          {step.status === 'failed' && step.error && <div>{step.error}</div>}
        </li>
      ))}
    </ul>
  );
}

function Page({ step }: { step: WebStep }) {
  const host = hostOf(step.target);
  if (step.status === 'running' || step.status === 'failed') {
    return (
      <div className="web-line">
        <span className="web-what">{step.status === 'running' ? 'Reading' : 'Could not read'}</span>
        <bdi className="web-cut" title={step.target}>{host}{step.status === 'running' && '…'}</bdi>
      </div>
    );
  }
  return (
    <div className="web-line">
      <span className="web-what">{step.status === 'partial' ? 'Only the description could be read:' : 'Read'}</span>
      <PageLink title={step.title} url={step.target} />
    </div>
  );
}

function PageLink({ title, url }: { title?: string; url: string }) {
  const host = hostOf(url);
  const name = title?.trim() || url;
  return (
    <>
      {isWebAddress(url)
        ? <ExternalLink href={url} className="web-cut"><bdi>{name}</bdi></ExternalLink>
        : <bdi className="web-cut">{name}</bdi>}
      {host !== name && <bdi className="web-cut">({host})</bdi>}
    </>
  );
}

function Search({ step }: { step: WebStep }) {
  const words = <>“<bdi>{step.target}</bdi>”</>;
  if (step.status === 'running') return <div className="web-what">Searching for {words}…</div>;
  if (step.status === 'failed') return <div className="web-what">Could not search for {words}</div>;
  const found = step.results ?? [];
  return (
    <>
      <div className="web-what">Searched for {words}</div>
      {found.length === 0 ? <div>No pages found.</div> : (
        <details>
          <summary>{found.length === 1 ? '1 page found' : `${found.length} pages found`}</summary>
          <ul className="web-results">
            {found.map((result, i) => (
              <li key={i}><div className="web-line"><PageLink title={result.title} url={result.url} /></div></li>
            ))}
          </ul>
        </details>
      )}
    </>
  );
}
