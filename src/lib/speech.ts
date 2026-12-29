/**
 * Turn a reply into something worth reading aloud. `speak_text` rejects more
 * than 4096 bytes, and a new call cuts off the previous one, so a long reply is
 * shortened at a sentence boundary rather than split into several calls.
 */

export const MAX_SPEECH_BYTES = 4096;
const CONTINUED = ' The rest is on screen.';

const bytes = (s: string) => new TextEncoder().encode(s).length;

export function plainText(markdown: string): string {
  return markdown
    .replace(/```[\s\S]*?(```|$)/g, ' (There is code on screen.) ')
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/<?https?:\/\/[^\s>)]+>?/g, 'a link')
    .replace(/^\s*\|?[\s:|-]*-{3,}[\s:|-]*$/gm, '')
    .replace(/^\s{0,3}(#{1,6}|>|[-*+])\s+/gm, '')
    .replace(/(\d) ?\* ?(?=\d)/g, '$1 × ')
    // Emoji and arrows would be read by their names.
    .replace(/[\u2190-\u21ff\u27f0-\u27ff\u2900-\u297f\u2b00-\u2b11]\ufe0f?/g, ', ')
    .replace(/\p{Extended_Pictographic}|\p{Emoji_Modifier}|\p{Regional_Indicator}|[\u2500-\u27bf\u200d\ufe0f\u20e3]/gu, ' ')
    .replace(/[*`~]+|(?<!\w)_+|_+(?!\w)/g, '')
    .replace(/\|/g, ' ')
    // A line without punctuation (heading, list item) still ends a sentence.
    .replace(/([^\s.!?:;,…)])[ \t]*\n\s*/g, '$1. ')
    .replace(/\s+/g, ' ')
    .replace(/ (?=[,.!?;:])/g, '')
    .trim();
}

/** Longest prefix of whole characters that fits in `limit` bytes. */
function cut(text: string, limit: number): string {
  let size = 0;
  let out = '';
  for (const char of text) {
    size += bytes(char);
    if (size > limit) break;
    out += char;
  }
  return out;
}

export function speechText(markdown: string, limit = MAX_SPEECH_BYTES): string {
  const text = plainText(markdown);
  if (bytes(text) <= limit) return text;

  const room = limit - bytes(CONTINUED);
  const head = cut(text, room);
  const sentenceEnd = Math.max(
    ...[...head.matchAll(/[.!?…]["')\]]?(?=\s)/g)].map(m => m.index + m[0].length),
    0,
  );
  const wordEnd = head.lastIndexOf(' ');
  const end = sentenceEnd > head.length / 2 ? sentenceEnd : wordEnd > 0 ? wordEnd : head.length;
  return head.slice(0, end).trim() + CONTINUED;
}
