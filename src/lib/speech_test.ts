import { assert, assertEquals } from 'jsr:@std/assert@1';
import { SpeechCutter, type SpeechPiece, speechPieces, speechText } from './speech.ts';

const texts = (markdown: string) => speechPieces(markdown).map(p => p.text);

/** The pieces when the text arrives cut at random places. */
function arriving(markdown: string, random: () => number, longest: number): SpeechPiece[] {
  const cutter = new SpeechCutter();
  const pieces: SpeechPiece[] = [];
  for (let at = 0; at < markdown.length;) {
    const length = 1 + Math.floor(random() * longest);
    pieces.push(...cutter.push(markdown.slice(at, at + length)));
    at += length;
  }
  pieces.push(...cutter.finish(markdown));
  return pieces;
}

/** Random, but the same in each run. */
function seeded(seed: number) {
  return () => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** Where a space is, and signs at the very end, make no difference to what is heard. */
const heard = (text: string) => text.replace(/\s+/g, '').replace(/[^\p{L}\p{N}]+$/u, '');

Deno.test('markdown is read as words', () => {
  assertEquals(
    speechText('## Plan\n\n- **call** _Ana_\n- see [the docs](https://x.test/a)\n\n> at `17:30`'),
    'Plan. call Ana. see the docs. at 17:30',
  );
  assertEquals(speechText('Run:\n```sh\nrm -rf x\n```\nDone.'), 'Run: (There is code on screen.) Done.');
  assertEquals(speechText('| a | b |\n|---|---|\n| 1 | 2 |'), 'a b. 1 2');
  assertEquals(speechText('the file_name and 2 < 3'), 'the file name and 2 < 3');
  assertEquals(speechText('> one\n>\n> - two'), 'one. two');
  assertEquals(speechText('See https://a.test/b. Then go.'), 'See a link. Then go.');
});

Deno.test('emoji and arrows are not read by name, and products stay products', () => {
  assertEquals(speechText('Done ✅! 🎉👍🏽 Go home → sleep.'), 'Done! Go home, sleep.');
  assertEquals(speechText('👨‍👩‍👧 🇷🇴 1️⃣ first'), '1 first');
  assertEquals(speechText('5*3*2 is **30**'), '5 × 3 × 2 is 30');
});

Deno.test('a sentence is a piece, and very short ones go with the next', () => {
  assertEquals(texts('Sure! That sounds like a good plan. It is short. Call her before noon tomorrow.'), [
    'Sure!', 'That sounds like a good plan.', 'It is short. Call her before noon tomorrow.',
  ]);
  assertEquals(texts('Hi! How was your day?'), ['Hi! How was your day?']);
  assertEquals(texts('👍'), []);
  assertEquals(texts('42.'), ['42.']);
  assertEquals(texts(''), []);
});

Deno.test('what only looks like the end of a sentence is not', () => {
  for (const sentence of [
    'I met Dr. Smith and Mrs. Jones at the clinic yesterday',
    'Bring some fruit, e.g. Granny Smith apples or i.e. Golden ones',
    'Your train leaves at 19:30 on 29.12.2026 and costs 3.14 euros',
    'The train leaves at 7 p.m. from platform four',
    'It was written by J. R. R. Tolkien and A. S. Byatt',
    'He joined the U.S. Army and then the F.B.I. Academy',
    'You will find it in No. 5 and on p. 12 of the book',
    'Well... I think so, but wait... maybe it is not true',
    'She asked "Are you sure?" and he said "Yes!" at once',
    'Îl cheamă dl. Popescu și stă pe str. Lungă nr. 5, bl. 3, ap. 7',
    'Ia fructe, de ex. Mere, pere etc. și vino la ora 19.30',
    'Он живёт в г. Москва, ул. Ленина, д. 5, кв. 7, т.е. Рядом',
    'Его зовут А. С. Пушкин, он родился в 1799 г. в Москве',
    '«Стой!» — сказал он. — и пошёл дальше по дороге',
    'Steps: 1. Buy milk and 2. Cook it',
    'It is on 29. 12. 2026 at noon in the old town hall',
  ]) {
    assertEquals(texts(`${sentence}. Then it ends here for good.`), [`${sentence}.`, 'Then it ends here for good.']);
  }
});

Deno.test('what is the end of a sentence is one, also in quotes and in other languages', () => {
  for (const [first, second] of [
    ['No, I will not do it, no.', 'That is final, my dear friend.'],
    ['He said "Go home and sleep."', 'Then the door was closed.'],
    ['It opens at nine in the morning (or ten).', 'We could meet there.'],
    ['Are you really sure about that?!', '“Yes” is a fine answer to this.'],
    ['Am vorbit cu Ana și cu Ion, etc.', 'Șase dintre ei vin mâine.'],
    ['Это случилось давно, в 1999 г.', 'Потом всё было хорошо.'],
    ['We waited for a very long time…', 'Then the bus came at last.'],
    ['The world changed a lot in 2024.', '15 people were in the room.'],
  ]) assertEquals(texts(`${first} ${second}`), [first, second]);
});

Deno.test('lists and headings are cut between their lines, never after the number', () => {
  const pieces = speechPieces('## Your plan\n\n1. Buy milk\n2. Call Ana before noon\n3. Sleep\n\nIs that all right?');
  assertEquals(pieces, [
    { text: 'Your plan.', pause: 'paragraph' },
    { text: '1. Buy milk. 2. Call Ana before noon.', pause: 'sentence' },
    { text: '3. Sleep.', pause: 'paragraph' },
    { text: 'Is that all right?', pause: 'paragraph' },
  ]);
});

Deno.test('a long sentence is cut at a comma, or else at a space', () => {
  const clauses = Array.from({ length: 12 }, () => 'and then we went on to the next town').join(', ');
  const pieces = speechPieces(`${clauses}.`);
  assert(pieces.length > 1);
  for (const { text, pause } of pieces.slice(0, -1)) {
    assert(text.length <= 240 && text.endsWith(','), text);
    assertEquals(pause, 'clause');
  }
  assert(speechPieces('word '.repeat(300)).every(p => p.text.length <= 240 && /^(word ?)+$/.test(p.text)));
  assert(speechPieces('𠮷'.repeat(900)).every(p => p.text.length <= 240 && p.text.isWellFormed()));
});

Deno.test('the first piece comes as soon as the next word shows that the sentence is over', () => {
  const cutter = new SpeechCutter();
  const said: string[] = [];
  let read = '';
  for (const word of 'Yes, that works for me. Let us meet at ten, then.'.match(/\S+\s*/g)!) {
    read += word;
    for (const { text } of cutter.push(word)) said.push(`${text} | ${read.trim()}`);
  }
  assertEquals(said, ['Yes, that works for me. | Yes, that works for me. Let']);
  assertEquals(cutter.finish().map(p => p.text), ['Let us meet at ten, then.']);
  assertEquals(cutter.finish(), [], 'nothing twice');
});

Deno.test('a code block is announced while it is being written', () => {
  const cutter = new SpeechCutter();
  const said = ['Try this:\n', '``', '`js\n', 'let a = [1;\n', 'x. Y\n', '``', '`\n', 'Did it work for you this time? Tell me.']
    .map(delta => cutter.push(delta).map(p => p.text));
  assertEquals(said, [[], [], ['Try this:', '(There is code on screen.)'], [], [], [], [], ['Did it work for you this time?']]);
  assertEquals(cutter.finish().map(p => p.text), ['Tell me.']);
});

Deno.test('a long reply is spoken to its end', () => {
  const text = 'This is one sentence of the reply. '.repeat(900);
  assertEquals(texts(text).join(' '), text.trim());
});

const SAMPLES = [
  '## Plan\n\n- **call** _Ana_\n- see [the docs](https://x.test/a "Title")\n\n> at `17:30`\n\n---\n\nDone, right?',
  'Run:\n```sh\nrm -rf x; [a](b\n```\nDone. Now try ``` again ```, please. And ``````. End',
  '| Day | What |\n|:---|---:|\n| Mon | **Swim** - 5*3 |\n| - | -- |\n\nThat is all. - Really.',
  'Done ✅! 🎉👍🏽 Go home → sleep. 👨‍👩‍👧 🇷🇴 1️⃣ first ... then ✅ . Ok',
  'Dr. Smith said "Go." Then e.g. Ana left at 19:30, on 29.12.2026. J. R. Tolkien? Yes!! [sic] (no link) [open',
  'Bună! Ce faci? Mâine, 5. Mai, dl. Popescu vine la 19.30... Și tu?\nBine.\n\nPa',
  'Привет! «Стой!» — сказал он. — Это в г. Москва, 2026 г. Потом т.е. 5 руб. и т.д. Всё.',
  '1. One\n2. Two\n   - nested **bold. Text** here\n   - [ ] task [x](y)\n3. Three *a* * b\n\n* * *\n\nEnd - of --- it.',
  'See https://a.test/b?c=1. Or <https://b.test>, or ![img](https://c.test/i.png)! More_words __here__ a_b _c_.',
  `${'A very long sentence without an end, '.repeat(20)}and ${'word '.repeat(80)}${'x'.repeat(700)} y.`,
  'Read [this one. Then that](https://a.test) and [Ana? Yes!](b) now. [No link. At all\nhere] it is.',
  '\n\n  Text.\n\n\n-\n#\n>\n\n--- foo\n- | -\n:\nx\n\\*literal\\* ~~gone~~ 5 * 3 * 2.\n',
  'Well... I think. "Quoted." \'Single.\' (In brackets.) [In square.] — Dash. …And? !! … end…',
];

Deno.test('however it arrives, the pieces say what the complete reply says', () => {
  const random = seeded(7);
  const parts = SAMPLES.flatMap(s => s.match(/\S+\s*|\s+/g)!);
  const mixed = Array.from({ length: 400 }, () =>
    Array.from({ length: 5 + Math.floor(random() * 60) }, () => parts[Math.floor(random() * parts.length)]).join(''));
  for (const [i, text] of [...SAMPLES, ...mixed].entries()) {
    const want = heard(speechText(text));
    for (const longest of i < SAMPLES.length ? [1, 2, 3, 5, 8, 20, 90, 1e6] : [1, 6, 30]) {
      const pieces = arriving(text, random, longest);
      assertEquals(heard(pieces.map(p => p.text).join(' ')), want, JSON.stringify(text));
      for (const piece of pieces) {
        assert(piece.text.length <= 240 && /[\p{L}\p{N}]/u.test(piece.text), JSON.stringify(piece));
        assert(!/[\ue000\ue001]|```/.test(piece.text), piece.text);
      }
      for (const piece of pieces.slice(0, -1)) assert(!/^\d{1,3}\.$/.test(piece.text), `${piece.text} in ${text}`);
    }
  }
});
