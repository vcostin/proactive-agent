import { assertEquals } from 'jsr:@std/assert@1';
import type { ChatTurn } from '../types.ts';
import { type ChatAction, type ChatState, chatItems, chatReducer, initialChatState, nextToSend } from './reducer.ts';

const at = (minute: number) => `2026-12-28T10:${String(minute).padStart(2, '0')}:00Z`;
const turn = (id: string, role: ChatTurn['role'], content: string, minute: number): ChatTurn =>
  ({ id, role, content, created_at: at(minute) });
const run = (actions: ChatAction[], from: ChatState = initialChatState) => actions.reduce(chatReducer, from);
const ready = run([{ type: 'history', turns: [] }]);
const enqueue = (key: string, text: string, minute = 1, source: 'typed' | 'voice' = 'typed'): ChatAction =>
  ({ type: 'enqueue', key, text, source, at: at(minute) });
const statuses = (s: ChatState) => s.outbox.map(m => `${m.text}:${m.status}`);

Deno.test('nothing is sent while history is loading', () => {
  const state = run([enqueue('a', 'hello')]);
  assertEquals(nextToSend(state), null);
  assertEquals(nextToSend(run([{ type: 'history', turns: [] }], state))?.key, 'a');
});

Deno.test('a history failure does not block sending', () => {
  const state = run([enqueue('a', 'hello'), { type: 'history_failed', error: 'no db' }]);
  assertEquals(nextToSend(state)?.key, 'a');
});

Deno.test('messages typed or spoken during a reply wait in one queue, in order', () => {
  let state = run([enqueue('a', 'first'), { type: 'start', key: 'a' }], ready);
  state = run([enqueue('b', 'spoken', 2, 'voice'), enqueue('c', 'typed', 3)], state);
  assertEquals(statuses(state), ['first:sending', 'spoken:queued', 'typed:queued']);
  assertEquals(nextToSend(state), null);
  assertEquals(run([{ type: 'start', key: 'b' }], state), state);

  state = run([{ type: 'replied', key: 'a', turn: turn('t2', 'assistant', 'ok', 4) }], state);
  assertEquals(nextToSend(state)?.key, 'b');
});

Deno.test('blank input is not queued', () => {
  assertEquals(run([enqueue('a', '  \n ')], ready), ready);
});

Deno.test('deltas and phase build the live reply; idle does not end it', () => {
  const state = run([
    enqueue('a', 'q'), { type: 'start', key: 'a' },
    { type: 'phase', phase: 'waiting_for_model' },
    { type: 'delta', delta: { kind: 'reasoning', text: 'hm ' } },
    { type: 'delta', delta: { kind: 'content', text: 'Hel' } },
    { type: 'delta', delta: { kind: 'content', text: 'lo' } },
    { type: 'phase', phase: 'writing' },
    { type: 'phase', phase: 'idle' },
  ], ready);
  assertEquals(state.reply, { phase: 'writing', reasoning: 'hm ', content: 'Hello', web: [], stopping: false });
});

Deno.test('deltas outside a reply are ignored', () => {
  assertEquals(run([{ type: 'delta', delta: { kind: 'content', text: 'x' } }], ready), ready);
});

Deno.test('backend history replaces the local copy and its ids', () => {
  const state = run([
    enqueue('a', 'q'), { type: 'start', key: 'a' },
    {
      type: 'replied', key: 'a', turn: turn('t2', 'assistant', 'answer', 2),
      history: [turn('t1', 'user', 'q', 1), turn('t2', 'assistant', 'answer', 2)],
    },
  ], ready);
  assertEquals(state.turns.map(t => t.id), ['t1', 't2']);
  assertEquals(state.outbox, []);
  assertEquals(state.reply, null);
});

Deno.test('without history the reply is still shown, then corrected later', () => {
  const state = run([
    enqueue('a', 'q'), { type: 'start', key: 'a' },
    { type: 'replied', key: 'a', turn: turn('t2', 'assistant', 'answer', 2) },
  ], ready);
  assertEquals(state.turns.map(t => t.content), ['q', 'answer']);
  const later = run([{ type: 'history', turns: [turn('t1', 'user', 'q', 1), turn('t2', 'assistant', 'answer', 2)] }], state);
  assertEquals(later.turns.map(t => t.id), ['t1', 't2']);
});

Deno.test('a proactive message is not duplicated and survives an older history', () => {
  const pro = turn('p1', 'proactive', 'call Ana', 5);
  const state = run([
    { type: 'proactive', turn: pro },
    { type: 'proactive', turn: pro },
    { type: 'history', turns: [turn('t1', 'user', 'hi', 1)] },
  ]);
  assertEquals(state.turns.map(t => t.id), ['t1', 'p1']);
  const again = run([{ type: 'history', turns: [turn('t1', 'user', 'hi', 1), pro] }], state);
  assertEquals(again.turns.map(t => t.id), ['t1', 'p1']);
});

Deno.test('a failed message keeps its text, lets the queue go on, and can be retried', () => {
  let state = run([
    enqueue('a', 'important'), { type: 'start', key: 'a' }, enqueue('b', 'next', 2),
    { type: 'failed', key: 'a', error: 'server not running' },
  ], ready);
  assertEquals(statuses(state), ['important:failed', 'next:queued']);
  assertEquals(state.outbox[0].error, 'server not running');
  assertEquals(state.reply, null);
  assertEquals(nextToSend(state)?.key, 'b');

  state = run([{ type: 'retry', key: 'a' }], state);
  assertEquals(statuses(state), ['next:queued', 'important:queued']);
  assertEquals(state.outbox[1].error, undefined);
});

Deno.test('queued and failed messages can be withdrawn, the one being sent cannot', () => {
  const state = run([
    enqueue('a', 'one'), { type: 'start', key: 'a' }, enqueue('b', 'two'),
    { type: 'withdraw', key: 'a' }, { type: 'withdraw', key: 'b' },
  ], ready);
  assertEquals(statuses(state), ['one:sending']);
});

Deno.test('erase clears everything, and a late reply does not come back', () => {
  const state = run([
    enqueue('a', 'q'), { type: 'start', key: 'a' }, { type: 'reset' },
    { type: 'replied', key: 'a', turn: turn('t2', 'assistant', 'late', 2) },
  ], ready);
  assertEquals(state.turns, []);
  assertEquals(state.outbox, []);
  assertEquals(state.reply, null);
});

Deno.test('rows: history and failures by time, then sending, then queued', () => {
  const state = run([
    { type: 'history', turns: [turn('t1', 'user', 'old', 0)] },
    enqueue('a', 'failed', 1), { type: 'start', key: 'a' }, { type: 'failed', key: 'a', error: 'x' },
    { type: 'proactive', turn: turn('p', 'proactive', 'ping', 2) },
    enqueue('b', 'sending', 3), { type: 'start', key: 'b' }, enqueue('c', 'queued', 4),
  ]);
  const name = (i: ReturnType<typeof chatItems>['settled'][number]) =>
    i.kind === 'turn' ? i.turn.content : i.message.text;
  const { settled, queued } = chatItems(state);
  assertEquals(settled.map(name), ['old', 'failed', 'ping', 'sending']);
  assertEquals(queued.map(name), ['queued']);
});

Deno.test('web steps replace the previous list, only while a reply is in progress', () => {
  const reading: ChatAction = { type: 'web', steps: [{ kind: 'page', target: 'https://a.example', status: 'running' }] };
  assertEquals(run([reading], ready), ready);

  const state = run([
    enqueue('a', 'q'), { type: 'start', key: 'a' }, reading,
    { type: 'web', steps: [{ kind: 'page', target: 'https://a.example', status: 'done', title: 'A' }] },
  ], ready);
  assertEquals(state.reply?.web.map(s => s.status), ['done']);
});
