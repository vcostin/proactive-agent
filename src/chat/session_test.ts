import { assertEquals, assertRejects } from 'jsr:@std/assert@1';
import type { ChatTurn } from '../types.ts';
import { fakeTransport, settle } from '../test_fake.ts';
import { createChatSession } from './session.ts';

const turn = (id: string, role: ChatTurn['role'], content: string, extra: Partial<ChatTurn> = {}): ChatTurn =>
  ({ id, role, content, created_at: new Date().toISOString(), ...extra });

/** A backend whose replies the test releases one at a time. */
function backend() {
  localStorage.clear();
  const history: ChatTurn[] = [];
  const pending: { message: string; reply: (text: string, extra?: Partial<ChatTurn>) => void; fail: (e: string) => void }[] = [];
  let n = 0;
  const fake = fakeTransport({
    get_history: () => [...history],
    send_message: ({ message }) => new Promise((resolve, reject) => {
      pending.push({
        message: message as string,
        reply(text, extra) {
          history.push(turn(`t${++n}`, 'user', message as string));
          const answer = turn(`t${++n}`, 'assistant', text, extra);
          history.push(answer);
          resolve(answer);
        },
        fail: reject,
      });
    }),
  });
  return { ...fake, history, pending };
}

async function started(speak = false, onVoiceError?: (e: string) => void) {
  const session = createChatSession({ speakEnabled: () => speak, onVoiceError });
  session.start();
  await settle();
  return session;
}

Deno.test('typed and spoken input are sent one at a time, ids from the backend', async () => {
  const fake = backend();
  const session = await started();

  session.send('one');
  fake.emit('voice_transcript', 'two');
  session.send('three');
  await settle();
  assertEquals(fake.pending.map(p => p.message), ['one']);

  for (let i = 0; i < 3; i++) {
    fake.pending[i].reply(`re ${i}`);
    await settle();
  }
  assertEquals(fake.pending.map(p => p.message), ['one', 'two', 'three']);
  assertEquals(session.getState().turns.map(t => t.id), ['t1', 't2', 't3', 't4', 't5', 't6']);
  session.stop();
});

Deno.test('a failed send keeps the text and retry sends it again', async () => {
  const fake = backend();
  const session = await started();
  session.send('keep me');
  await settle();
  fake.pending[0].fail('llama-server exited');
  await settle();

  const [failed] = session.getState().outbox;
  assertEquals([failed.text, failed.status, failed.error], ['keep me', 'failed', 'llama-server exited']);

  session.retry(failed.key);
  await settle();
  assertEquals(fake.pending[1].message, 'keep me');
  session.stop();
});

Deno.test('replies and proactive messages are spoken when voice is on, once each', async () => {
  const fake = backend();
  const session = await started(true);
  session.send('hi');
  await settle();
  fake.pending[0].reply('**Hello** there.');
  await settle();
  const pro = turn('p1', 'proactive', 'Time to call Ana.');
  fake.emit('proactive_message', pro);
  fake.emit('proactive_message', pro);
  await settle();

  assertEquals(fake.called('speak_text').map(c => c.args?.text), ['Hello there.', 'Time to call Ana.']);
  assertEquals(session.getState().turns.filter(t => t.role === 'proactive').length, 1);
  session.stop();
});

Deno.test('voice off: nothing is spoken, and a speak failure is harmless', async () => {
  const fake = backend();
  const quiet = await started(false);
  fake.emit('proactive_message', turn('p1', 'proactive', 'ping'));
  assertEquals(fake.called('speak_text'), []);
  quiet.stop();

  const failing = fakeTransport({ get_history: () => [], speak_text: () => { throw new Error('piper missing'); } });
  const loud = await started(true);
  const logged: unknown[] = [];
  const original = console.error;
  console.error = (...args) => logged.push(args);
  failing.emit('proactive_message', turn('p2', 'proactive', 'still shown'));
  await settle();
  console.error = original;
  assertEquals(loud.getState().turns.map(t => t.content), ['still shown']);
  assertEquals(logged.length, 1);
  loud.stop();
});

Deno.test('stop asks the backend and keeps the partial reply, unspoken', async () => {
  const fake = backend();
  const session = await started(true);
  session.send('long one');
  await settle();
  fake.emit('chat_delta', { kind: 'content', text: 'Part' });
  await session.stopReply();
  assertEquals(session.getState().reply?.stopping, true);
  assertEquals(fake.called('stop_generation').length, 1);

  fake.pending[0].reply('Part', { stopped: true });
  await settle();
  assertEquals(session.getState().turns.at(-1)?.stopped, true);
  assertEquals(fake.called('speak_text'), []);
  session.stop();
});

Deno.test('erase drops the queue and ignores the reply that was running', async () => {
  const fake = backend();
  const session = await started();
  session.send('running');
  session.send('waiting');
  await settle();
  await session.erase();
  fake.pending[0].reply('late');
  await settle();

  assertEquals(session.getState().turns, []);
  assertEquals(session.getState().outbox, []);
  assertEquals(fake.pending.length, 1);
  assertEquals(fake.called('reset_chat').length, 1);
  session.stop();
});

Deno.test('a failed erase loses nothing and sending goes on', async () => {
  const sent: unknown[] = [];
  let finish!: (turn: ChatTurn) => void;
  fakeTransport({
    get_history: () => [],
    send_message: ({ message }) => new Promise<ChatTurn>(resolve => { sent.push(message); finish = resolve; }),
    stop_generation: () => finish(turn('t1', 'assistant', '', { stopped: true })),
    reset_chat: async () => { await settle(); throw 'database is locked'; },
  });
  const session = await started();
  session.send('running');
  session.send('waiting');
  await assertRejects(() => session.erase());
  await settle();
  assertEquals(sent, ['running', 'waiting']);
  session.stop();
});

Deno.test('the old localStorage history is removed only once get_history works', async () => {
  localStorage.setItem('proactive_chat_history', '[{"id":"msg-1"}]');
  let works = false;
  fakeTransport({ get_history: () => { if (!works) throw 'not ready'; return []; } });
  const session = await started();
  assertEquals(session.getState().history, 'error');
  assertEquals(localStorage.getItem('proactive_chat_history') !== null, true);

  works = true;
  session.stop();
  session.start();
  await settle();
  assertEquals(session.getState().history, 'ready');
  assertEquals(localStorage.getItem('proactive_chat_history'), null);
  session.stop();
});

Deno.test('voice errors are passed on', async () => {
  const fake = backend();
  const errors: string[] = [];
  const session = await started(false, e => errors.push(e));
  fake.emit('voice_error', 'mic unplugged');
  assertEquals(errors, ['mic unplugged']);
  session.stop();
});

Deno.test('a message without an answer survives the end of the app', async () => {
  const fake = backend();
  const first = await started();
  first.send('answered');
  first.send('lost');
  await settle();
  fake.pending[0].reply('yes');
  await settle();
  first.stop(); // the app ends while "lost" is being answered

  const second = await started();
  assertEquals(second.getState().outbox.map(m => [m.text, m.status]), [['lost', 'failed']]);
  second.retry(second.getState().outbox[0].key);
  await settle();
  fake.pending[2].reply('now');
  await settle();
  second.stop();

  const third = await started();
  assertEquals(third.getState().outbox, []);
  third.stop();
});

Deno.test('a message the backend did save is not offered again', async () => {
  const sent = new Date(Date.now() - 1000).toISOString();
  const fake = backend();
  localStorage.setItem('unanswered_messages', JSON.stringify([{ text: 'hi', source: 'typed', createdAt: sent }]));
  fake.history.push(turn('t1', 'user', 'hi'), turn('t2', 'assistant', 'hello'));
  const session = await started();
  assertEquals(session.getState().outbox, []);
  assertEquals(localStorage.getItem('unanswered_messages'), null);
  session.stop();
});

Deno.test('older messages can be shown on request', async () => {
  const all = Array.from({ length: 450 }, (_, i) => turn(`t${i}`, 'user', `${i}`));
  localStorage.clear();
  fakeTransport({ get_history: ({ limit }) => all.slice(-(limit as number)) });
  const session = await started();
  const view = () => [session.getState().turns[0].id, session.getState().older];
  assertEquals(view(), ['t250', true]);
  await session.showOlder();
  assertEquals(view(), ['t50', true]);
  await session.showOlder();
  assertEquals(view(), ['t0', false]);
  session.stop();
});

Deno.test('web steps show during the reply and stay on the finished turn', async () => {
  const fake = backend();
  const session = await started(true);
  session.send('what is this? https://a.example');
  await settle();
  const step = { kind: 'page' as const, target: 'https://a.example', status: 'done' as const, title: 'A title' };
  fake.emit('chat_web', [step]);
  assertEquals(session.getState().reply?.web, [step]);

  fake.pending[0].reply('A summary.', { web: [step] });
  await settle();
  assertEquals(session.getState().turns.at(-1)?.web, [step]);
  assertEquals(fake.called('speak_text').map(c => c.args?.text), ['A summary.']);
  session.stop();
});
