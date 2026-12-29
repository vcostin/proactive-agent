import type { MouseEvent, ReactNode } from 'react';
import { openExternal } from '../../ipc.ts';

/** Links open outside the app; the window itself must never navigate. */
export function ExternalLink({ href, className, children }: {
  href?: string; className?: string; children?: ReactNode;
}) {
  const open = (e: MouseEvent) => {
    e.preventDefault();
    if (href) openExternal(href).catch(err => console.error('could not open link:', err));
  };
  return (
    <a href={href} title={href} className={className} draggable={false} onClick={open} onAuxClick={open}>
      {children}
    </a>
  );
}
