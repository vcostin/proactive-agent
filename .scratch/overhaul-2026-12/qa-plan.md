# QA plan: Proactive Agent after the overhaul

Goal: find what does not work for a person using the app for days, not to confirm that it
works. The first bug found by the user was one every earlier test missed: with a long
conversation the whole page scrolled and took the message box with it. All tests until then
used an almost empty chat. So test with realistic amounts of data, small windows, restarts
and interruptions.

For each case: do it in the real app, compare with "Expected", keep evidence (measurement,
log line or screenshot). Look at the screenshots yourself. A case is *pass*, *fail* or *not
tested* with the reason. Never report a pass for something that was not run.

Priority: **P1** must work, **P2** should work, **P3** if time allows.

## A. Layout and scrolling (P1)

Do these at 1280x860, 900x600 and 480x700, and once in dark mode.
Data: 200 messages, including a very long answer, a 300-character word without spaces, a URL,
a wide table, a wide code block, lists, Romanian, Russian and emoji. 30 facts. 30 reminders.

| # | Case | Expected |
|---|---|---|
| A1 | Measure the page on every tab, dialog and setup screen | The document never scrolls in either direction. Only the intended area does |
| A2 | Scroll the chat to the top, middle and end | Top bar and message box stay in place. The first and last message can be reached completely |
| A3 | Open the app with a long conversation | It opens at the newest message |
| A4 | Scroll up while a reply is being written | The view stays where the reader is. "Latest" appears and goes to the end |
| A5 | Send a message while scrolled up | The view goes to the new message |
| A6 | Switch tabs and come back | Draft and scroll position are kept |
| A7 | Type 20 lines, paste 5000 characters, then send | The box grows to its limit, then scrolls inside. Send stays visible. After sending it shrinks back |
| A8 | Wide table, code and long word in a message | They scroll or wrap inside the message. Nothing is cut off without a way to see it |
| A9 | Banners together with a long chat (voice error, history error) | The message box stays visible |
| A10 | Every tab with much data | Last item reachable, no overlap, no text cut off |
| A11 | Every dialog (erase, quit, unload model) in the smallest window | Completely usable |
| A12 | Dark mode, all tabs | Everything readable, no light leftovers |

## B. Chat (P1)

| # | Case | Expected |
|---|---|---|
| B1 | Send while the model loads | Answered once ready. The wait is explained |
| B2 | Send three messages quickly | Answered in order, none lost or doubled |
| B3 | Stop a long reply | Stops at once, the text so far is kept and marked, the next message works |
| B4 | Enter, Shift+Enter, only spaces, Enter while composing text (IME) | Sends, new line, nothing, nothing |
| B5 | Kill the chat server during a reply (only the one your run started) | Clear message, the user's text is not lost, a way to recover that works |
| B6 | Restart the app | The conversation is complete, in order, not doubled |
| B7 | Quit and kill the app during a reply | Next start is clean, no server left behind |
| B8 | "Think before replying" on | Thoughts are kept apart from the answer. Reply and tools still work |
| B9 | Chat in Romanian and in Russian | Answers in that language |
| B10 | 40 or more messages with the real model at 8192 context | No errors when the context fills. Early facts are still known |

## C. Reminders and check-ins (P1)

| # | Case | Expected |
|---|---|---|
| C1 | "in 1 minute", "at HH:MM", "tomorrow at 9", in English, Romanian and Russian | Correct time in the Reminders tab |
| C2 | A reminder comes due: chat visible, other tab open, a reply in progress, window hidden | Arrives once, within seconds. Seen or notified in each case |
| C3 | The app is closed or killed while one is due | Delivered after the next start, worded for the delay |
| C4 | Cancel in the tab, and by asking in the chat | It is gone and does not fire |
| C5 | Mention an interview | One check-in after the event, not a reminder. Asking not to be asked removes it |
| C6 | Check-ins off, quiet hours, limit per day | Respected. Reminders still arrive |
| C7 | Two reminders at the same minute | Both are delivered |
| C8 | A time in the past, a nonsense time | Asked again or explained. Nothing wrong is scheduled silently |

## D. Memory (P1)

| # | Case | Expected |
|---|---|---|
| D1 | State a fact, wait 2 minutes, restart | Listed in Settings, used in a later answer |
| D2 | Correct a fact ("I moved to Cluj") | The old one is replaced |
| D3 | Forget a fact | Gone, and does not return after a restart |
| D4 | Erase everything | Chat and facts are empty, also after a restart. Reminders behave as the dialog says |
| D5 | Embedding model missing or its server down | Chat works |

## E. Settings and models (P1)

| # | Case | Expected |
|---|---|---|
| E1 | Change every setting, restart | All are kept. Invalid numbers are refused with a reason |
| E2 | Change the context size | The model restarts, the chat works afterwards |
| E3 | Switch the model during a reply | Clean switch, no stuck state |
| E4 | Unload the model, model file missing | Explained, with a way out |
| E5 | Start with the user's old config, a broken config, no config | Settings migrated, defaults used, setup shown |

## F. Voice (P2)

| # | Case | Expected |
|---|---|---|
| F1 | Speak a question, hear the answer | Correct text, audible answer |
| F2 | Long silence, noise only, speech while a reply is written | Nothing invented is sent, nothing lost |
| F3 | Stop speaking replies, change the voice, preview | Works at once |
| F4 | Read aloud a long answer with Markdown, code and emoji | Completes, does not read symbols |
| F5 | No microphone | Clear error, the rest works |
| F6 | The assistant speaks while the microphone is on | It does not answer itself |

## G. Setup (P2)

| # | Case | Expected |
|---|---|---|
| G1 | A part is missing (hide it in the clone only) | Setup says what is missing and restores it |
| G2 | Cancel and resume a download | Continues, ends verified |
| G3 | No chat model chosen | Model choice with sizes, a fitting recommendation |

## H. Window, keyboard, accessibility (P2)

| # | Case | Expected |
|---|---|---|
| H1 | Close the window, open the app again | Hidden with one explanation, comes back, no second copy |
| H2 | "Keep running in the background" off, then close | Quits, no server left |
| H3 | Everything with the keyboard only | All reachable, focus visible, dialogs keep and return the focus, Escape closes |
| H4 | Names of buttons and fields, contrast | Every control has a name. Contrast at least 4.5:1 for text |

## I. Endurance (P3)

| # | Case | Expected |
|---|---|---|
| I1 | 1000 messages in the database | Opens within 2 s, typing is smooth |
| I2 | Memory use of the app over 30 messages | No steady growth |

## Report

`qa-report.md` next to this file:

1. Verdict in three sentences: is it fit for daily use, and what is the worst problem.
2. Findings, worst first. For each: severity (blocker, major, minor, cosmetic), exact steps,
   expected, actual, evidence, how often it happens, and the likely cause with file and line.
3. Table with the result of every case above.
4. What was not tested and why.
