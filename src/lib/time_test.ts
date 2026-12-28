import { assertEquals } from 'jsr:@std/assert@1';
import { clockTime, dayLabel, friendlyWhen, sameDay } from './time.ts';

// Local constructors, so these hold in any time zone.
const now = new Date(2026, 11, 28, 16, 0); // Monday
const on = (month: number, day: number, hour = 9, minute = 0, year = 2026) =>
  new Date(year, month, day, hour, minute);

Deno.test('friendly times', () => {
  assertEquals(friendlyWhen(on(11, 28, 17, 30), now), 'today 17:30');
  assertEquals(friendlyWhen(on(11, 29), now), 'tomorrow 09:00');
  assertEquals(friendlyWhen(on(11, 27, 23, 5), now), 'yesterday 23:05');
  assertEquals(friendlyWhen(on(11, 31), now), 'Thursday 09:00');
  assertEquals(friendlyWhen(on(0, 3, 9, 0, 2027), now), 'Sunday 09:00');
  assertEquals(friendlyWhen(on(0, 14, 9, 0, 2027), now), '14 Jan 2027 09:00');
  assertEquals(friendlyWhen(on(11, 1), now), '1 Dec 09:00');
});

Deno.test('tomorrow is a calendar day, not 24 hours', () => {
  assertEquals(friendlyWhen(on(11, 29, 0, 5), new Date(2026, 11, 28, 23, 55)), 'tomorrow 00:05');
});

Deno.test('days across a daylight saving change still count as one', () => {
  assertEquals(friendlyWhen(new Date(2027, 2, 29, 9), new Date(2027, 2, 28, 1)), 'tomorrow 09:00');
});

Deno.test('day headings', () => {
  assertEquals(dayLabel(on(11, 28, 0, 0), now), 'Today');
  assertEquals(dayLabel(on(11, 27), now), 'Yesterday');
  assertEquals(dayLabel(on(11, 21), now), 'Monday 21 December');
  assertEquals(dayLabel(on(11, 31, 9, 0, 2025), now), 'Wednesday 31 December 2025');
});

Deno.test('clock and same day', () => {
  assertEquals(clockTime(on(11, 28, 7, 4)), '07:04');
  assertEquals(sameDay(on(11, 28, 0), on(11, 28, 23)), true);
  assertEquals(sameDay(on(11, 28, 23), on(11, 29, 0)), false);
});
