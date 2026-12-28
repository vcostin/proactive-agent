/**
 * Run an action started by a button that may be gone or disabled afterwards, then give
 * the keyboard focus to the button, to its successor in the list, or to the page heading.
 */
export async function keepFocus(action: () => Promise<void>): Promise<void> {
  const button = document.activeElement as HTMLElement | null;
  const list = button?.closest('ul');
  const buttons = () => [...(list?.isConnected ? list.querySelectorAll<HTMLButtonElement>('button') : [])];
  const index = buttons().findIndex(b => b === button);
  await action();
  requestAnimationFrame(() => {
    if (!button || (document.activeElement && document.activeElement !== document.body)) return;
    const left = buttons();
    const next = button.isConnected ? button : left[Math.min(index, left.length - 1)];
    const heading = document.querySelector<HTMLElement>('.view:not(.hidden) h1');
    if (next) return next.focus();
    heading?.setAttribute('tabindex', '-1');
    heading?.focus();
  });
}
