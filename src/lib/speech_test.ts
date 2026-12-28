import { assert, assertEquals } from 'jsr:@std/assert@1';
import { MAX_SPEECH_BYTES, plainText, speechText } from './speech.ts';

const bytes = (s: string) => new TextEncoder().encode(s).length;

Deno.test('markdown is read as words', () => {
  assertEquals(
    plainText('## Plan\n\n- **call** _Ana_\n- see [the docs](https://x.test/a)\n\n> at `17:30`'),
    'Plan. call Ana. see the docs. at 17:30',
  );
  assertEquals(plainText('Run:\n```sh\nrm -rf x\n```\nDone.'), 'Run: (There is code on screen.) Done.');
  assertEquals(plainText('| a | b |\n|---|---|\n| 1 | 2 |').includes('---'), false);
  assertEquals(plainText('keep file_name and 2 < 3'), 'keep file_name and 2 < 3');
});

Deno.test('emoji and arrows are not read by name, and products stay products', () => {
  assertEquals(plainText('Done ✅! 🎉👍🏽 Go home → sleep.'), 'Done! Go home, sleep.');
  assertEquals(plainText('👨‍👩‍👧 🇷🇴 1️⃣ first'), '1 first');
  assertEquals(plainText('5*3*2 is **30**'), '5 × 3 × 2 is 30');
});

Deno.test('short text is spoken whole', () => {
  assertEquals(speechText('Hello.'), 'Hello.');
});

Deno.test('long text stops at a sentence and fits the byte limit', () => {
  const text = 'This is one sentence of the reply. '.repeat(300);
  const spoken = speechText(text);
  assert(bytes(spoken) <= MAX_SPEECH_BYTES);
  assert(spoken.endsWith('reply. The rest is on screen.'));
});

Deno.test('the limit counts bytes, and characters are never cut in half', () => {
  for (const unit of ['Привет, как дела. ', 'ăâîșț ', '𠮷', 'x']) {
    const spoken = speechText(unit.repeat(3000));
    assert(bytes(spoken) <= MAX_SPEECH_BYTES, unit);
    assert(!spoken.includes('�') && spoken.isWellFormed(), unit);
    assert(spoken.length > 100, unit);
  }
});
