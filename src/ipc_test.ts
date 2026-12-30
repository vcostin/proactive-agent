import { assertEquals } from 'jsr:@std/assert@1';
import { api, connect, subscribe } from './ipc.ts';
import { fakeTransport, settle } from './test_fake.ts';

Deno.test('commands use the contract names and argument shapes', async () => {
  const fake = fakeTransport();
  await api.sendMessage('hi');
  await api.getHistory(50);
  await api.forgetFact('m1');
  await api.forgetNote('n1');
  await api.cancelFollowup('f1');
  await api.quitApp();
  await api.setGenSettings({ temperature: 1, top_p: 1, context_window_tokens: 4096, thinking: true, gpu_layers: null });

  assertEquals(fake.calls.slice(0, 6), [
    { command: 'send_message', args: { message: 'hi' } },
    { command: 'get_history', args: { limit: 50 } },
    { command: 'forget_fact', args: { id: 'm1' } },
    { command: 'forget_note', args: { id: 'n1' } },
    { command: 'cancel_followup', args: { id: 'f1' } },
    { command: 'quit_app', args: undefined },
  ]);
  assertEquals(Object.keys(fake.calls[6].args!), ['settings']);
});

Deno.test('a closed subscription hears nothing, even if closed before attaching', async () => {
  const fake = fakeTransport();
  const heard: string[] = [];
  const early = subscribe({ voice_transcript: t => heard.push(t) });
  early.close();
  await early.ready;
  assertEquals(fake.listeners('voice_transcript'), 0);

  const sub = subscribe({ voice_transcript: t => heard.push(t) });
  await sub.ready;
  fake.emit('voice_transcript', 'one');
  sub.close();
  fake.emit('voice_transcript', 'two');
  assertEquals(heard, ['one']);
});

Deno.test('connect reports readiness once after a Strict Mode double mount', async () => {
  const fake = fakeTransport();
  const heard: unknown[] = [];
  const handlers = { proactive_message: (turn: unknown) => heard.push(turn) };

  connect(handlers)(); // first mount, unmounted at once
  const disconnect = connect(handlers);
  await settle();

  assertEquals(fake.called('proactivity_ready').length, 1);
  assertEquals(fake.listeners('proactive_message'), 1);
  fake.emit('proactive_message', { id: 'p1' });
  assertEquals(heard.length, 1);
  disconnect();
});

Deno.test('listeners are attached before readiness is reported', async () => {
  let attached = -1;
  const fake = fakeTransport({ proactivity_ready: () => { attached = fake.listeners('proactive_message'); } });
  const disconnect = connect({ proactive_message: () => {} });
  await settle();
  assertEquals(attached, 1);
  disconnect();
});

Deno.test('personality commands use the contract names and argument shapes', async () => {
  const fake = fakeTransport();
  const settings = { personality: 'friend' as const, agent_name: 'Ada', own_text: '' };
  await api.getPersonalitySettings();
  await api.setPersonalitySettings(settings);
  assertEquals(fake.calls, [
    { command: 'get_personality_settings', args: undefined },
    { command: 'set_personality_settings', args: { settings } },
  ]);
});

Deno.test('internet commands use the contract names and argument shapes', async () => {
  const fake = fakeTransport();
  const settings = {
    read_links: true, search: false, search_service: 'wikipedia' as const, searxng_url: '', tavily_key: '',
  };
  await api.getInternetSettings();
  await api.setInternetSettings(settings);
  await api.testSearch(settings);
  assertEquals(fake.calls, [
    { command: 'get_internet_settings', args: undefined },
    { command: 'set_internet_settings', args: { settings } },
    { command: 'test_search', args: { settings } },
  ]);
});
