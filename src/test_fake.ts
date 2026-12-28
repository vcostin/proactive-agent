/** A transport for tests: records calls, lets the test answer and emit. */
import { setTransport, type Transport } from './ipc.ts';

export function fakeTransport(answers: Record<string, (args: Record<string, unknown>) => unknown> = {}) {
  const calls: { command: string; args?: Record<string, unknown> }[] = [];
  const handlers = new Map<string, Set<(payload: unknown) => void>>();

  const transport: Transport = {
    async invoke(command, args) {
      calls.push({ command, args });
      return await answers[command]?.(args ?? {});
    },
    listen(event, handler) {
      const set = handlers.get(event) ?? new Set();
      handlers.set(event, set.add(handler));
      return Promise.resolve(() => void set.delete(handler));
    },
  };
  setTransport(transport);

  return {
    calls,
    called: (command: string) => calls.filter(c => c.command === command),
    emit: (event: string, payload?: unknown) => handlers.get(event)?.forEach(h => h(payload)),
    listeners: (event: string) => handlers.get(event)?.size ?? 0,
  };
}

/** Let pending promise callbacks run. */
export const settle = () => new Promise(resolve => setTimeout(resolve, 0));
