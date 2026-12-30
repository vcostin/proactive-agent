import { assertEquals, assertRejects } from 'jsr:@std/assert@1';
import type { ChatTurn } from '../types.ts';
import { fakeTransport, settle } from '../test_fake.ts';
import { createChatSession, type SessionOptions } from './session.ts';

const turn = (id: string, role: ChatTurn['role'], content: string, extra: Partial<ChatTurn> = {}): ChatTurn =>
  ({ id, role, content, created_at: new Date().toISOString(), ...extra });

/** A backend whose replies the test releases one at a time. */
function backend() {
  localStorage.clear();
  const history: ChatTurn[] = [];
  const pending: { message: string; reply: (text: string, extra?: Partial<ChatTurn>) => void; fail: (e: string) => void }[] = [];
  let n = 0;
  let replies = 0;
  const fake = fakeTransport({
    get_history: () => [...history],
    begin_reply_speech: () => ++replies,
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

type Fake = ReturnType<typeof fakeTransport>;

/** Everything about speech that the backend was told, in order. */
const speech = (fake: Fake) => fake.calls.flatMap(({ command, args }) => {
  const texts = ((args?.pieces ?? []) as { text: string }[]).map(p => p.text);
  switch (command) {
    case 'begin_reply_speech': return ['begin'];
    case 'add_reply_speech': return [...texts, ...(args?.last ? ['end'] : [])];
    case 'speak_next': return texts.map(t => `next: ${t}`);
    case 'stop_speaking': return [args?.everything ? 'stop all' : 'stop reply'];
    default: return [];
  }
});

const write = (fake: Fake, ...deltas: string[]) =>
  deltas.forEach(text => fake.emit('chat_delta', { kind: 'content', text }));

async function started(speak = false, onVoiceError?: (e: string) => void) {
  return await startedWith({ speakEnabled: () => speak, onVoiceError });
}

async function startedWith(options: SessionOptions) {
  const session = createChatSession(options);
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

  assertEquals(speech(fake), ['stop reply', 'begin', 'Hello there.', 'end', 'next: Time to call Ana.']);
  assertEquals(session.getState().turns.filter(t => t.role === 'proactive').length, 1);
  session.stop();
});

Deno.test('voice off: nothing is spoken, and a speak failure is harmless', async () => {
  const fake = backend();
  const quiet = await started(false);
  fake.emit('proactive_message', turn('p1', 'proactive', 'ping'));
  quiet.send('hi');
  await settle();
  write(fake, 'Hello there, my friend. ', 'How are you?');
  fake.pending[0].reply('Hello there, my friend. How are you?');
  await settle();
  assertEquals(speech(fake), []);
  quiet.stop();

  const failing = fakeTransport({ get_history: () => [], speak_next: () => { throw 'piper missing'; } });
  const told: string[] = [];
  const loud = await startedWith({ speakEnabled: () => true, onSpeechError: e => told.push(e) });
  const logged: unknown[] = [];
  const original = console.error;
  console.error = (...args) => logged.push(args);
  failing.emit('proactive_message', turn('p2', 'proactive', 'still shown'));
  await settle();
  console.error = original;
  assertEquals(loud.getState().turns.map(t => t.content), ['still shown']);
  assertEquals([logged.length, told], [1, ['piper missing']]);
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
  assertEquals(speech(fake).filter(s => !s.startsWith('stop')), []);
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
  assertEquals(speech(fake), ['stop reply', 'begin', 'A summary.', 'end']);
  session.stop();
});

Deno.test('a reply is read aloud while it is written, also after a pause for a tool, and never its thinking', async () => {
  const fake = backend();
  const session = await started(true);
  session.send('hi');
  await settle();
  fake.emit('chat_delta', { kind: 'reasoning', text: 'The user greets me. I should be nice. ' });
  write(fake, 'That is ', 'a good idea', '. I will ', 'look it up');
  await settle();
  assertEquals(speech(fake), ['stop reply', 'begin', 'That is a good idea.']);

  fake.emit('chat_state', { state: 'thinking' });
  fake.emit('chat_delta', { kind: 'reasoning', text: 'Now I know. ' });
  write(fake, '.', '\n\nIt opens at 9.30 in ', 'the morning. Shall we');
  await settle();
  assertEquals(speech(fake).slice(3), ['I will look it up.', 'It opens at 9.30 in the morning.']);

  // The last words may arrive only with the finished turn.
  fake.pending[0].reply('That is a good idea. I will look it up.\n\nIt opens at 9.30 in the morning. Shall we go?');
  await settle();
  write(fake, ' go?');
  await settle();
  assertEquals(speech(fake).slice(5), ['Shall we go?', 'end']);
  assertEquals(fake.called('add_reply_speech').map(c => c.args?.reply), [1, 1, 1, 1]);
  session.stop();
});

Deno.test('the pieces of a reply arrive in order, however slow the backend is', async () => {
  localStorage.clear();
  const waiting: (() => void)[] = [];
  const slow = (answer?: unknown) => new Promise(resolve => waiting.push(() => resolve(answer)));
  const fake = fakeTransport({
    get_history: () => [], send_message: () => new Promise(() => {}),
    begin_reply_speech: () => slow(1), add_reply_speech: () => slow(),
  });
  const session = await started(true);
  session.send('hi');
  await settle();
  write(fake, 'This is the first sentence. ', 'This is the second sentence. ', 'And ');
  await settle();
  assertEquals(speech(fake), ['stop reply', 'begin']);
  waiting.shift()!();
  await settle();
  assertEquals(speech(fake).slice(2), ['This is the first sentence.']);
  waiting.shift()!();
  await settle();
  assertEquals(speech(fake).slice(3), ['This is the second sentence.']);
  session.stop();
});

Deno.test('stopping, failing or erasing in the middle silences the reply for good', async () => {
  for (const end of ['stop', 'fail', 'erase'] as const) {
    const fake = backend();
    const session = await started(true);
    session.send('hi');
    await settle();
    write(fake, 'This is the first sentence. ', 'This ');
    await settle();
    if (end === 'stop') await session.stopReply();
    if (end === 'erase') await session.erase();
    if (end === 'fail') fake.pending[0].fail('gone');
    await settle();
    write(fake, 'is the second sentence. ', 'And ');
    // Even if it was complete before the backend heard of the end.
    if (end !== 'fail') fake.pending[0].reply('This is the first sentence. This is the second sentence. And more.');
    await settle();
    assertEquals(speech(fake).slice(1, 4), [
      'begin', 'This is the first sentence.', end === 'erase' ? 'stop all' : 'stop reply',
    ], end);
    assertEquals(speech(fake).length, 4, end);

    session.send('again');
    await settle();
    write(fake, 'Here I am again. ', 'So ');
    await settle();
    assertEquals(speech(fake).slice(5), ['begin', 'Here I am again.'], end);
    session.stop();
  }
});

Deno.test('a new message silences the last reply', async () => {
  const fake = backend();
  const session = await started(true);
  session.send('one');
  await settle();
  fake.pending[0].reply('This is a long story.');
  await settle();
  session.send('   ');
  assertEquals(speech(fake).at(-1), 'end', 'nothing was sent');
  session.send('two');
  assertEquals(speech(fake).at(-1), 'stop reply');
  await settle();

  // While a reply is being written, too. The message itself waits for its turn.
  write(fake, 'This is the first sentence. ', 'And ');
  await settle();
  session.send('three');
  write(fake, 'this the second. ', 'More');
  fake.pending[1].reply('This is the first sentence. And this the second. More.');
  await settle();
  assertEquals(speech(fake).slice(-3), ['begin', 'This is the first sentence.', 'stop reply']);
  fake.pending[2].reply('A third reply.');
  await settle();
  assertEquals(speech(fake).slice(-3), ['begin', 'A third reply.', 'end']);
  session.stop();
});

Deno.test('a message sent before the reply had begun does not cost the reply its voice', async () => {
  const fake = backend();
  const session = await started(true);
  session.send('one');
  await settle();
  fake.emit('voice_transcript', 'and two');
  fake.pending[0].reply('An answer to one.');
  await settle();
  assertEquals(fake.pending.length, 2);
  // It is heard until the next reply has something to say.
  assertEquals(speech(fake), ['stop reply', 'stop reply', 'begin', 'An answer to one.', 'end']);
  session.stop();
});

Deno.test('voice can be turned off and on in the middle of a reply', async () => {
  const fake = backend();
  let on = false;
  const session = await startedWith({ speakEnabled: () => on });
  session.send('hi');
  await settle();
  write(fake, 'This is the first sentence. ', 'This ');
  await settle();
  assertEquals(speech(fake), []);
  on = true; // from the beginning, as nothing was heard yet
  write(fake, 'is the second sentence. ', 'And ');
  await settle();
  assertEquals(speech(fake), ['begin', 'This is the first sentence.', 'This is the second sentence.']);
  on = false;
  session.silence();
  on = true;
  write(fake, 'this is the third sentence. ', 'End.');
  fake.pending[0].reply('This is the first sentence. This is the second sentence. And this is the third sentence. End.');
  await settle();
  assertEquals(speech(fake).slice(3), ['stop all']);
  session.stop();
});

Deno.test('a reminder during a reply is handed over whole and the reply goes on', async () => {
  const fake = backend();
  const session = await started(true);
  session.send('hi');
  await settle();
  write(fake, 'This is the first sentence. ', 'This ');
  await settle();
  fake.emit('proactive_message', turn('p1', 'proactive', 'It is time to call Ana. She is at home now.'));
  write(fake, 'is the second sentence. ', 'End ');
  await settle();
  assertEquals(speech(fake).slice(3), [
    'next: It is time to call Ana.', 'next: She is at home now.', 'This is the second sentence.',
  ]);
  session.stop();
});

Deno.test('an error while speaking is told once for each reply', async () => {
  localStorage.clear();
  const told: string[] = [];
  const fake = fakeTransport({
    get_history: () => [], send_message: () => new Promise(() => {}),
    begin_reply_speech: () => { throw 'no voice'; },
  });
  const original = console.error;
  console.error = () => {};
  const session = await startedWith({ speakEnabled: () => true, onSpeechError: e => told.push(e) });
  session.send('hi');
  await settle();
  write(fake, 'This is the first sentence. ', 'This is the second sentence. ', 'And ');
  await settle();
  write(fake, 'this is the third sentence. ', 'End');
  await settle();
  fake.emit('speech_error', 'The device is gone.');
  console.error = original;
  assertEquals(told, ['no voice', 'The device is gone.']);
  assertEquals(fake.called('begin_reply_speech').length, 1);
  session.stop();
});

Deno.test('the voice gets ready while the reply is still being thought about', async () => {
  for (const speak of [true, false]) {
    const fake = backend();
    const session = await started(speak);
    session.send('Mai plecăm mâine?');
    await settle();
    const told = fake.calls.filter(c => c.command === 'prepare_speech').map(c => c.args?.message);
    assertEquals(told, speak ? ['Mai plecăm mâine?'] : []);
    session.stop();
  }
});
