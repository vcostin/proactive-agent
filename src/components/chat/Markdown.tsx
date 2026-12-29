import { memo } from 'react';
import ReactMarkdown, { type Components } from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { ExternalLink } from '../common/ExternalLink.tsx';

const components: Components = {
  a: ({ href, children }) => <ExternalLink href={href}>{children}</ExternalLink>,
  // Remote images are not loaded; offer the address instead.
  img: ({ src, alt }) => (
    <ExternalLink href={typeof src === 'string' ? src : undefined}>{alt || 'image'}</ExternalLink>
  ),
  table: ({ children }) => (
    <div className="table-scroll" tabIndex={0}><table>{children}</table></div>
  ),
  pre: ({ children }) => <pre tabIndex={0}>{children}</pre>,
};

/** Raw HTML in the text is shown as text: react-markdown does not render it. */
export const Markdown = memo(function Markdown({ text }: { text: string }) {
  return (
    <div className="markdown">
      <ReactMarkdown remarkPlugins={[remarkGfm]} components={components}>{text}</ReactMarkdown>
    </div>
  );
});
