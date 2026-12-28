import { assertEquals } from 'jsr:@std/assert@1';
import { loadVoiceOutput, saveVoiceOutput } from './prefs.ts';

Deno.test('voice output is off by default and survives a restart', () => {
  const data = new Map<string, string>();
  const store = () => ({
    getItem: (k: string) => data.get(k) ?? null,
    setItem: (k: string, v: string) => void data.set(k, v),
    removeItem: (k: string) => void data.delete(k),
  });
  assertEquals(loadVoiceOutput(store), false);
  saveVoiceOutput(true, store);
  assertEquals(loadVoiceOutput(store), true);
});

Deno.test('unavailable storage is not an error', () => {
  const broken = (): never => { throw new Error('denied'); };
  saveVoiceOutput(true, broken);
  assertEquals(loadVoiceOutput(broken), false);
});
