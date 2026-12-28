/** Local-time formatting for people. `now` is passed in so it can be tested. */

const WEEKDAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July',
  'August', 'September', 'October', 'November', 'December'];

const pad = (n: number) => String(n).padStart(2, '0');

export function clockTime(date: Date): string {
  return `${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/** Whole calendar days from `now` to `date`, unaffected by daylight saving. */
function daysFrom(now: Date, date: Date): number {
  const midnight = (d: Date) => Date.UTC(d.getFullYear(), d.getMonth(), d.getDate());
  return Math.round((midnight(date) - midnight(now)) / 86_400_000);
}

const yearSuffix = (date: Date, now: Date) =>
  date.getFullYear() === now.getFullYear() ? '' : ` ${date.getFullYear()}`;

/** Heading between messages of different days. */
export function dayLabel(date: Date, now: Date): string {
  const days = daysFrom(now, date);
  if (days === 0) return 'Today';
  if (days === -1) return 'Yesterday';
  return `${WEEKDAYS[date.getDay()]} ${date.getDate()} ${MONTHS[date.getMonth()]}${yearSuffix(date, now)}`;
}

export function sameDay(a: Date, b: Date): boolean {
  return daysFrom(a, b) === 0;
}

/** When something will happen: "today 17:30", "tomorrow 09:00", "Friday 09:00". */
export function friendlyWhen(date: Date, now: Date): string {
  const days = daysFrom(now, date);
  const time = clockTime(date);
  if (days === 0) return `today ${time}`;
  if (days === 1) return `tomorrow ${time}`;
  if (days === -1) return `yesterday ${time}`;
  if (days > 1 && days < 7) return `${WEEKDAYS[date.getDay()]} ${time}`;
  return `${date.getDate()} ${MONTHS[date.getMonth()].slice(0, 3)}${yearSuffix(date, now)} ${time}`;
}
