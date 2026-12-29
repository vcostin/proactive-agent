/**
 * Turn a reply into something worth reading aloud, in pieces that can be spoken while the
 * rest is still being written.
 */

/** The silence after a piece. `clause`: the sentence goes on. */
export type Pause = 'clause' | 'sentence' | 'paragraph';

export interface SpeechPiece {
  text: string;
  pause: Pause;
}

// Line breaks matter until the text is cut, so they are kept as marks.
const LINE = '\ue000';
const PARAGRAPH = '\ue001';

const FENCE = /```[\s\S]*?(```|$)/g;
const LINK = /!?\[([^\]\n]*)\]\([^)\n]*\)/g;
const CODE = ' (There is code on screen.) ';

/** Markdown without its code blocks to words, still with marks for the ends of lines. */
function words(markdown: string): string {
  return markdown
    .replace(/[\ue000\ue001]/g, '')
    .replace(LINK, '$1')
    // Without the punctuation after it, which belongs to the sentence.
    .replace(/<?https?:\/\/[^\s>)]*[^\s>).,!?;:]>?/g, 'a link')
    .replace(/^[ \t]*\|?[ \t:|-]*-{3,}[ \t:|-]*$/gm, '')
    .replace(/^[ \t]*((#{1,6}|>|[-*+])([ \t]+|$))+/gm, '')
    .replace(/(\d) ?\* ?(?=\d)/g, '$1 × ')
    // Emoji and arrows would be read by their names.
    .replace(/[\u2190-\u21ff\u27f0-\u27ff\u2900-\u297f\u2b00-\u2b11]\ufe0f?/g, ', ')
    .replace(/\p{Extended_Pictographic}|\p{Emoji_Modifier}|\p{Regional_Indicator}|[\u2500-\u27bf\u200d\ufe0f\u20e3]/gu, ' ')
    .replace(/[*`~]+|(?<![\p{L}\p{N}])_+|_+(?![\p{L}\p{N}])/gu, '')
    .replace(/[|_]+/g, ' ')
    // A line without punctuation (heading, list item) still ends a sentence.
    .replace(/([^\s.!?:;,…)])?[ \t]*\n\s*/g, (gap, last) =>
      (last ? `${last}.` : '') + (gap.split('\n').length > 2 ? PARAGRAPH : LINE))
    .replace(/\s*([\ue000\ue001])\s*/g, '$1')
    .replace(/\s+/g, ' ')
    .replace(/ (?=[,.!?;:])/g, '')
    .trimStart();
}

const withoutMarks = (text: string) =>
  text.replace(/[\ue000\ue001]+/g, ' ').replace(/ (?=[,.!?;:])/g, '').trim();

/** All that is said of a complete reply. */
export function speechText(markdown: string): string {
  return withoutMarks(words(markdown.replace(FENCE, CODE)));
}

/** A complete text in pieces. */
export function speechPieces(markdown: string): SpeechPiece[] {
  return new SpeechCutter().finish(markdown);
}

/**
 * How much of an unfinished text (its code blocks already replaced) reads the same whatever
 * comes next. A link or a word may be half there, and `---` may turn out to be a table.
 */
function settled(text: string): string {
  let end = text.length;
  while (end > 0 && !/\s/.test(text[end - 1])) end--;
  if (end === 0) return '';
  const link = text.slice(0, end).replace(LINK, whole => '.'.repeat(whole.length)).search(/!?\[[^\]\n]*(\](\([^)\n]*)?)?$/);
  if (link >= 0) end = link;
  if (end === 0) return '';
  const line = text.lastIndexOf('\n', end - 1) + 1;
  if (/^[\s:|-]*$/.test(text.slice(line, end))) end = line;
  return text.slice(0, end);
}

// ── Where a sentence ends ────────────────────────────────────────────────────

const set = (list: string) => new Set(list.split(' '));

/** Always followed by what they belong to. */
const TITLES = set(
  'mr mrs ms dr prof st mt rev gen col sgt capt lt hon messrs mme mlle vs e.g i.e eg ie cf viz approx incl ' +
  'dl dna d-na d-l dvs ing av str bd ș.a.m.d ex sf jud loc com ' +
  'ул пр просп пер д кв стр г-н г-жа им проф акад гос т.е т.к т.н напр',
);
/** Only in front of a number: "No. 5", but "No. I will not." */
const BEFORE_NUMBER = set(
  'no nos nr nrs p pp pg pag fig figs art alin cap ch chap sec sect vol eq ver v ed min max tel ext bl ap et sc ' +
  'jan feb mar apr jun jul aug sep sept oct nov dec ian iun iul noi № рис гл табл п ст тел',
);

const lastWord = (text: string) => text.match(/[^\s\ue000\ue001("'„“”«»‘’\[]*$/)![0];

/** Whether `text`, which ends with a full stop, goes on with `next` in the same sentence. */
function isAbbreviated(text: string, next: string): boolean {
  const token = lastWord(text.slice(0, -1));
  const word = token.toLowerCase();
  if (/^\d{1,3}$/.test(token)) {
    // A number in a list: "1. Buy milk", also "Steps: 1. Buy milk. 2. Cook."
    const before = text.slice(0, -1 - token.length).trimEnd();
    if (before === '' || /^\d/.test(next)) return true;
    if (new RegExp(`(^|\\D)${+token - 1}\\. `).test(before)) return true; // the item after "1."
    // Not "ap. 7. Then", where the number belongs to the abbreviation.
    return /[.!?:;,…)\ue000\ue001]$/.test(before) && !BEFORE_NUMBER.has(lastWord(before.slice(0, -1)).toLowerCase());
  }
  if (/^\d/.test(next) && BEFORE_NUMBER.has(word)) return true;
  // The city in "г. Москва", not the year in "2026 г. Потом".
  if (word === 'г') return !/\d\s*г\.$/i.test(text);
  // Initials: "J. R. R. Tolkien", "A. S. Pushkin", "the U.S. Army".
  return TITLES.has(word) || /^(\p{L}\.)*\p{Lu}$/u.test(token);
}

/** Shorter pieces are spoken together with the next: a word alone sounds abrupt. */
const SHORT = 24;
/** The first piece may be shorter, because it is waited for: "Sure!" */
const FIRST_SHORT = 4;
/** Longer sentences are cut at a comma or a space. */
const LONG = 240;
/** Nobody waits for the end of a sentence like this one to hear the beginning. */
const FIRST_LONG = 110;

const letters = (text: string) => text.match(/[\p{L}\p{N}]/gu)?.length ?? 0;
const hasWord = (text: string) => /\p{L}{2}/u.test(text);

/** A piece goes up to `end`, and what follows begins at `next`. */
interface Cut {
  end: number;
  next: number;
  pause: Pause;
}

/** Ends of sentences, as far as the text after them shows it. */
function* sentenceEnds(text: string): Generator<Cut> {
  const pattern = /([\ue000\ue001]+)|([.!?…]+)["'”“’»)\]]*(?:\s+|(?=[\ue000\ue001])|$)/g;
  for (const match of text.matchAll(pattern)) {
    const [whole, mark, stop] = match;
    const next = match.index + whole.length;
    if (mark) {
      yield { end: match.index, next, pause: mark.includes(PARAGRAPH) ? 'paragraph' : 'sentence' };
      continue;
    }
    const following = text.slice(next);
    if (!following || /^[\ue000\ue001]/.test(following)) continue; // the mark or the end decides
    // The first word after quotes and dashes: in lower case, the sentence goes on.
    const word = following.match(/^[^\p{L}\p{N}\ue000\ue001]*([\p{L}\p{N}'’]*)/u)![1];
    if (!word || /^\p{Ll}/u.test(word)) continue;
    const upToStop = text.slice(0, match.index + stop.length);
    if (stop === '.' && isAbbreviated(upToStop, word)) continue;
    // "Well... I think", but "Well... Then go."
    if (/^(\.{2,}|…)$/.test(stop) && /^I(['’]\p{L}+)?$/u.test(word)) continue;
    yield { end: match.index + whole.trimEnd().length, next, pause: 'sentence' };
  }
}

/** Where to cut a sentence that is too long. */
function cutWithin(text: string, limit: number, commaOnly: boolean): number {
  const head = text.slice(0, limit);
  const comma = Math.max(...[...head.matchAll(/[,;:–—]["'”’»)]*(?=\s)/g)].map(m => m.index + m[0].length), 0);
  if (hasWord(head.slice(0, comma)) && comma >= Math.min(40, limit / 2)) return comma;
  if (commaOnly) return 0;
  const space = head.lastIndexOf(' ');
  if (space > 0) return space;
  // One endless word. Not between the two halves of a character.
  return /[\ud800-\udbff]$/.test(head) ? limit - 1 : limit;
}

/** Cuts a reply into pieces while it arrives. Together they say what `speechText` says. */
export class SpeechCutter {
  #raw = '';
  /** What was cut off so far, in the text of `words`. */
  #taken = 0;
  #first = true;

  /** Text that has just arrived. Returns what can be spoken now. */
  push(delta: string): SpeechPiece[] {
    this.#raw += delta;
    // Only the end of a word or line can settle anything.
    if (!/\s/.test(delta) && !this.#raw.endsWith('```')) return [];
    const text = this.#raw.replace(FENCE, CODE);
    const sure = settled(text);
    // While a code block is being written nothing else changes, so there is no need to wait.
    const inCode = (this.#raw.match(/```/g)?.length ?? 0) % 2 === 1;
    return this.#cut(words(sure), inCode && sure === text ? 'code' : 'open');
  }

  /** The rest. `complete` is the whole text, in case not all of it has arrived. */
  finish(complete?: string): SpeechPiece[] {
    if (complete?.startsWith(this.#raw.trimEnd())) this.#raw = complete;
    return this.#cut(words(this.#raw.replace(FENCE, CODE)), 'finished');
  }

  #cut(all: string, state: 'open' | 'code' | 'finished'): SpeechPiece[] {
    const pieces: SpeechPiece[] = [];
    for (;;) {
      const text = all.slice(this.#taken);
      const found = this.#next(text, state);
      if (!found) return pieces;
      const spoken = withoutMarks(text.slice(0, found.end));
      this.#taken += found.next;
      if (letters(spoken) === 0) continue; // only at the very end
      this.#first = false;
      pieces.push({ text: spoken, pause: found.pause });
    }
  }

  #next(text: string, state: 'open' | 'code' | 'finished'): Cut | null {
    const long = this.#first ? FIRST_LONG : LONG;
    let sentence: Cut | null = null;
    for (const candidate of sentenceEnds(text)) {
      const piece = text.slice(0, candidate.end);
      if (candidate.next >= text.length) break; // something may still be added to it
      const enough = candidate.pause === 'paragraph'
        ? hasWord(piece)
        : this.#first ? hasWord(piece) && piece.length >= FIRST_SHORT : letters(piece) > 0 && piece.length >= SHORT;
      if (!enough) continue;
      sentence = candidate;
      break;
    }
    if (sentence && sentence.end <= LONG) return sentence;
    if (!sentence && state !== 'open' && text.length <= LONG) {
      const end = text.trimEnd().length;
      return end ? { end, next: end, pause: 'paragraph' } : null;
    }
    const length = sentence?.end ?? text.length;
    if (length <= long) return null;
    const cut = cutWithin(text, long, length <= LONG) || (length > LONG ? cutWithin(text, LONG, false) : 0);
    return cut ? { end: cut, next: cut, pause: 'clause' } : null;
  }
}
