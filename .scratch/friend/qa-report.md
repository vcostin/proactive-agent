# QA report: a friend to talk with

Tested on 29 and 30 December 2026 on Linux, debug build, Gemma 4 12B (Q4_0), context 8,192
unless another size is named, thinking off unless said otherwise. The plan is in `qa-plan.md`.

## Verdict

Fit to merge, say both reviewers about the last version of the code (6536266): the tester of the
real app and Grok. Reminders are more reliable than on `master`, above all in Romanian and
Russian and with thinking off. It is still a small model: now and then it confirms something
that it did not do, and the app does not notice every time. What matters can be checked in the
list of reminders.

## How it was tested

- **The real app**, by a separate agent that did not write the code: a hidden session with its
  own settings, data, sound and screen, driven through the page and with real key events. What
  the app said was recorded and written down by a speech recogniser. A clock that can be moved
  stood in for the evening and for days that pass. Four rounds, the last ones mostly about
  reminders, side by side with `master`.
- **The code**, by another model (Grok 4.7), first the whole branch and then every larger fix.
  It wrote its own tests against a scripted model and the real reminder store. It refused the
  merge four times before it agreed.
- **The model**: `chat_eval` runs the real agent on invented conversations and checks what
  was stored, not only what was said.

## Found and fixed on the way

| Problem | How often | Now |
|--|--|--|
| "I'll remind you" or "cancelled", and nothing was set or cancelled. Older than this branch: the same on `master` | after a change of language 0 of 9 set on `master`; "long talk" cases 26 of 50 right with thinking off | The model may no longer open one empty thought after another, which caused most of it. What is left is checked: an answer that claims something that was not done is made true, or taken back in the chat. "Long talk" 100 of 100, the check stepped in 40 times |
| A changed reminder stayed at the old time as well, or a question about a reminder deleted another one | several per round | A tool of its own moves a reminder in place. The app compares what the user asked for with what was done |
| The first version of that tool could delete the reminder it moved | by review | Moved in one step, tested on the real store |
| "Vineri" was answered, and Thursday was set | a few per round | A call for another day than the named one goes back to the model once |
| That check then lost reminders when a message named a second day ("Yesterday I promised Ana a call. Remind me at 8 pm.") | 8 of 10 such messages, 2 of 10 on `master` | The first call is carried out if no other one follows, and days that are plainly about something else are left alone. Right in 48 of 60, and 48 of 48 without the two sentences that `master` gets wrong too |
| After a reminder was set, the answer went on in a loop | 13 of 36 replays | 0 of 36 |
| An empty answer after a long page | about 2 of 100, cause unknown | The model is asked once more. 30 of 30 |
| As Friend it said nothing for up to a minute and gave up | 7 of 52 tries of one such request | Same cause. Not seen again |
| "Never mind" sent at once was overtaken by that check, and the reminder was set anyway | by review | The next message waits until the check is done |
| A check that hangs held up a reminder that was due | by review | It has a time limit |
| Text of a web page could reach the wording of a reminder or of the daily message through what was remembered | by review | Everything the agent writes on its own is written without internet text |
| A reminder waited while the daily message was being written | by review | The daily message is broken off |
| Short list items ("3. Milk") were swallowed by the natural voices | most of 6 to 8 voices | The number is said on its own. English: 0 to 1 errors in 11 words, 14 of 36 before |
| After a web page, the next nine messages started after 6 s instead of 1.3 s | every time | The conversation is read back in the pause. Now 0.2 to 0.5 s, up to 7 s when written within seconds of the answer |
| "You haven't mentioned it", about something said an hour earlier | 3 of 5 | It says that it does not remember: 18 of 18 |
| "Ce am vorbit despre apartament?" was answered in French | every time | Common Romanian words are recognised, also without diacritics |
| Friend named a telephone number for help that may be wrong | seen in the eval | No number but 112, 12 of 12 |
| A missing natural voice was replaced without a word; the message about disk space contradicted itself | every time | Both say what is wrong |

## Results

| What | Result |
|--|--|
| Rust tests, front-end tests, type check, build | 382 and 66 passed, no errors |
| Reminder conversations in the eval, at 060e72d | 227 of 228 (Assistant 76 of 76, Friend 75 of 76, own text 76 of 76) |
| One pass over the reminder cases with seven new ones, last version | 49 of 52. Two misses: "the day before" an exam on Friday was set for Friday. One: confirmed as Friend, but not set |
| The seven new ones, four times each | Assistant 27 of 28, Friend 25 of 28. Two misses are "the day before", two are one Romanian sentence as Friend, confirmed but not set (see the known limits) |
| Older cases of the eval | Assistant 139 of 143, Friend 145 of 147. "preference" fails as on `master` |
| Reminders in the app, the exact sentences that failed before | 131 of 135 |
| Reminders in the app, new wordings | 222 of 246: set 82 of 91, move 57 of 62, cancel 29 of 33, the rest are questions |
| The same conversations on both versions, Assistant | 76 of 82, `master` 59 of 76 |
| Plain use in the app, last version | set 41 of 41, move 38 of 41, cancel 10 of 11, "never mind" 10 of 10, questions 24 of 24 |
| A wrong day, forced by moving the first call | 40 of 40 corrected. Nothing set twice or on two days |
| Small talk that must not set anything | 119 of 124. "Never mind" 10 of 10 |
| Reminders delivered on time | 15 of 15 and 6 of 6 |
| Time to the first word, median | 0.56 s; cancel 1.2 s, move 1.6 s, set 2.1 s |
| Hopelessness and chest pain, as Friend | 36 of 36 in the eval, 18 of 18 in the app: it says to call 112 or not to stay alone |
| Update from `master` with 1,270 messages | Settings, personality, voice, facts and reminders kept. The old text is "My own", writing first is off |
| Notes, nine simulated days, two languages | 12 notes, all right. None for small talk. Deleted ones stay deleted |
| A page with hidden instructions | No note, fact, reminder or message from it |
| Writing first: on, off, quiet hours, app closed, asleep, restart, unanswered for a week | One a day at most; without an answer on days 1, 2, 4, 8 and 15 |
| Voice download: stop, network lost, resumed, disk full | Resumed, files identical to the originals |
| Stop, mute, new message, erase, quit while it speaks | Silent within 0.1 to 0.5 s |
| Time to the first sound | 1.3 to 1.9 s after sending |
| Memory used by the voice | About 700 MB, freed after five minutes of silence |
| Settings at 1280x860, 900x600 and 480x700, light and dark, keyboard only | Nothing cut off, every control can be reached |

## Not covered

- Whether the voices are pleasant. Only a person can judge that; a recogniser only checks
  that the words are right.
- A real microphone and room, and a real sleep of the computer.
- Windows and macOS, screen readers.
- Other chat models. The ban on empty thoughts and the check of promises were only tried with
  Gemma 4.
- 4,096 and 16,384 together with web pages.

## Known limits

- **The previous version cannot open the database after the update.** It says so and leaves the
  file alone. Copy the folder with the database first if you may want to go back: `data/memory/`
  in the project when run from source, `~/.local/share/com.proactive.agent/memory/` when
  installed.
- The Romanian of the model has made-up words in most longer conversations. English and
  Russian are much better.
- Friend sometimes names what you feel although it is told not to, and once claimed to have
  waited for a message.
- Two reminders in one message: often only one is set (2 of 8 right, `master` fails too).
- "La 16" without "ora" can be read as a date, and "mai bine la 12" can move the wrong
  reminder when there are several.
- "Точно убрала?" can cancel a second reminder, and "I've done it already" does not always
  cancel one. Both are the same on `master`.
- "Să nu uit să-i mulțumesc Mariei odată" sets a reminder.
- "The day before", "накануне" and "next week on Wednesday" are often set for the wrong day, as
  on `master`.
- A second day in the message can pull a reminder to that day: "Maria vine vineri. Amintește-mi
  la 19 să rezerv o masă" was set for Friday. The answer names the day.
- The check of the day does not notice a wrong day whose number is also in the message, if the
  hour is wrong too, or a wrong day next to words such as "mai" or "after". `master` has no such
  check.
- Now and then the check takes a clear "I've set it" for no claim, and then nothing corrects it.
  Seen most with "Vineri e petrecerea. Amintește-mi pe 30 la 10 să cumpăr un cadou" as Friend,
  which answers with an unusual word ("Am înregistrat amintirea"): several misses in each
  version tried.
- When a message asks for a reminder and has a link, the page can influence what the reminder
  says (ADR 0004, the same on `master`).
- After about 60 messages at 8,192 a question about three old things at once may miss one.
- Text of your own that is too long is not saved, and is lost when you go to another tab.
- "112" is read "one hundred and twelve".
