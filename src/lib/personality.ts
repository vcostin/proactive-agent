import type { Personality, PersonalitySettings } from '../types.ts';

/** The same limits as in `personality.rs`. */
export const MAX_NAME = 40;
export const MAX_TEXT = 4000;

export const CHOICES: { id: Personality; name: string; hint: string }[] = [
  { id: 'assistant', name: 'Assistant', hint: 'Practical and brief. Follows up on what matters to you.' },
  { id: 'friend', name: 'Friend', hint: 'Someone to talk with. Has opinions, and gives no advice unless you want it.' },
  { id: 'custom', name: 'My own', hint: 'You write how it should be.' },
];

/** As the backend counts: characters, not UTF-16 units. */
const length = (text: string): number => [...text.trim()].length;

export function textOf(settings: PersonalitySettings, which: Personality = settings.personality): string {
  switch (which) {
    case 'assistant': return settings.assistant_text;
    case 'friend': return settings.friend_text;
    case 'custom': return settings.own_text;
  }
}

/** Choosing "My own" for the first time starts from the text that was in use. */
export function choose(settings: PersonalitySettings, personality: Personality): PersonalitySettings {
  const own_text = personality === 'custom' && !settings.own_text.trim() ? textOf(settings) : settings.own_text;
  return { ...settings, personality, own_text };
}

/** Editing any text makes it the user's own. */
export function rewrite(settings: PersonalitySettings, text: string): PersonalitySettings {
  return { ...settings, personality: 'custom', own_text: text };
}

/** Whether `rewrite` would replace a text the user wrote earlier. */
export function wouldReplace(settings: PersonalitySettings): boolean {
  const own = settings.own_text.trim();
  return settings.personality !== 'custom' && own !== '' && own !== textOf(settings).trim();
}

/** What keeps the settings from being saved, or null. `saved` is what is stored now. */
export function personalityProblem(settings: PersonalitySettings, saved: PersonalitySettings): string | null {
  if (length(settings.agent_name) > MAX_NAME) return `the name can have at most ${MAX_NAME} characters.`;
  const over = length(settings.own_text) - MAX_TEXT;
  if (over > 0 && settings.own_text !== saved.own_text) {
    return `the text is ${over.toLocaleString('en-GB')} ${over === 1 ? 'character' : 'characters'} too long. `
      + `At most ${MAX_TEXT.toLocaleString('en-GB')} fit.`;
  }
  if (settings.personality === 'custom' && !settings.own_text.trim()) {
    return 'write a text, or choose another personality.';
  }
  return null;
}
