import { assertEquals, assertMatch } from 'jsr:@std/assert@1';
import type { PersonalitySettings } from '../types.ts';
import { choose, personalityProblem, rewrite, textOf, wouldReplace } from './personality.ts';

const start: PersonalitySettings = {
  personality: 'assistant', agent_name: '', own_text: '', assistant_text: 'Be useful.', friend_text: 'Be kind.',
};

Deno.test('the own text starts from the one in use and is kept while another is chosen', () => {
  const own = choose(choose(start, 'friend'), 'custom');
  assertEquals([own.personality, textOf(own)], ['custom', 'Be kind.']);
  const edited = rewrite(own, 'Be kind and brief.');
  const back = choose(choose(edited, 'assistant'), 'custom');
  assertEquals(textOf(back), 'Be kind and brief.');
});

Deno.test('editing a ready-made text makes it the own one, and says when that replaces another', () => {
  assertEquals(wouldReplace(start), false);
  const edited = rewrite(start, 'Be useful!');
  assertEquals([edited.personality, edited.own_text, edited.assistant_text], ['custom', 'Be useful!', 'Be useful.']);
  assertEquals(wouldReplace(edited), false);
  assertEquals(wouldReplace(choose(edited, 'friend')), true);
  // A copy that was never changed is no loss.
  assertEquals(wouldReplace(choose(choose(start, 'custom'), 'assistant')), false);
});

Deno.test('what cannot be saved is explained', () => {
  const problem = (patch: Partial<PersonalitySettings>, saved = start) =>
    personalityProblem({ ...start, ...patch }, saved);
  assertEquals(problem({ agent_name: '😀'.repeat(40) }), null);
  assertMatch(problem({ agent_name: 'a'.repeat(41) })!, /at most 40/);
  assertEquals(problem({ personality: 'custom', own_text: 'x'.repeat(4000) }), null);
  assertMatch(problem({ personality: 'custom', own_text: 'x'.repeat(4012) })!, /12 characters too long.*4,000/);
  assertMatch(problem({ personality: 'custom', own_text: ' \n' })!, /write a text/);
  // A text from a settings file that was too long already does not block the rest.
  const long = 'x'.repeat(9000);
  assertEquals(problem({ own_text: long, agent_name: 'Ada' }, { ...start, own_text: long }), null);
});
