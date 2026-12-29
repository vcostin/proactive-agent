# QA report: Proactive Agent after the overhaul

Tested 2026-12-28 and 29 at commit `f4f6bed`, debug build, Gemma 4 12B (Q4_0) unless another model is named.

## 1. Verdict

It is close to fit for daily use, but not yet: layout, storage, setup, restart and window handling held up in every run, and no reminder was lost.
The worst problem is that it can be wrong about *when*: a Romanian "remind me poimâine" is set for tomorrow every time, and check-ins are planned before the event they ask about.
Four more problems will be met in the first days: you cannot scroll up while a reply is written, a reminder that arrives while another tab is open goes unnoticed, the instruction for restarting a crashed model cannot be followed, and what you typed is changed by Markdown.

## How it was tested

- The real app ran in a hidden KWin session with its own D-Bus, sound server, settings and data. The model ran on the graphics card for everything that depends on its answers, and on the processor elsewhere.
- **Real input** (keyboard, mouse and wheel events from the compositor): A4, Enter and Shift+Enter in B4, H2, H3, and the scrolling checks. **JavaScript events** (setting the field, `click()`): almost all other chat, settings and model cases. IME was only a synthetic event.
- Speech was played into a virtual microphone. The desktop notification service was a stand-in that records notifications.
- Evidence is in `$H/evidence/`, where `$H` is `/tmp/claude-1000/-home-roth--t3-scratch-2026-12-28-https-github-com-vcostin-proactive-5f85075d/b5fa3909-7856-4a27-9331-f89ecd5e6fe0/scratchpad/e2e`. Where no file is named, the evidence is what I read in the run's output, quoted here.
- "n/m" means it happened in n of m tries.

## 2. Findings

### Major

#### M1. Romanian "poimâine" (the day after tomorrow) is set for tomorrow
- **Steps:** send `Amintește-mi poimâine la 9 să sun la bancă.` on Tuesday 29 December.
- **Expected:** Thursday 31 December, 09:00.
- **Actual:** Wednesday 30 December, 09:00. The assistant says "pentru mâine, miercuri", so a careful reader can notice.
- **How often:** 3/3. The same sentence in Russian ("послезавтра") and English was right 3/3 each, and "sâmbătă" was right 3/3. Check-ins have the same error: `Am un examen la matematică poimâine la ora 12` 10/10.
- **Evidence:** `c1-day-after-tomorrow.txt`, `c5-checkins-*.txt`.
- **Likely cause:** the model misreads the word. The calendar in the prompt labels only one day, "(tomorrow)": `src-tauri/src/orchestrator/prompt.rs:74-78`. A label for the day after tomorrow is worth trying.

#### M2. A check-in asks how something went before it has happened
- **Steps:** on Tuesday 29 December send `We are flying to Lisbon on Saturday at 14:00.` and open Reminders.
- **Expected:** a check-in after Saturday 2 January, 14:00.
- **Actual:** "How was your trip to Lisbon?" planned for 30 or 31 December, two to three days before the flight.
- **How often:** Saturday 7/7, "Friday at 9" 1/7, "poimâine" 7/7. "The day after tomorrow at 10" and "Monday at 8" were right 6/6 each. With the app's clock set back 14 days (same weekday, no new year in between), Saturday was right 3/3 and Friday 3/3, "poimâine" still wrong 3/3. So the weekday error belongs to the turn of the year; the "poimâine" error does not.
- **Evidence:** `c5b.txt`, `c5-checkins-run1.txt`, `c5-checkins-run2.txt`, `c5-checkins-clock-14-days-back.txt`.
- **Likely cause:** the model writes `starts_at` as bare digits with no weekday to hold on to (`prompt.rs:181-183` and `:278`), and `src-tauri/src/orchestrator/initiative.rs:125-130` accepts any future time. Nothing compares it with the day the user named. The user is not told about the check-in; it is only visible in Reminders.

#### M3. You cannot scroll up while a reply is being written
- **Steps:** in a long chat ask for a long story. While it is written, turn the wheel up (1, 3 or 8 clicks), or press Page Up or Up.
- **Expected (A4):** the view stays where the reader is and "Latest" appears.
- **Actual:** the view stays at the end, and "Latest" does not appear.
- **How often:** 7/7, with real input. With no reply running, three clicks scroll 391 px as they should.
- **Evidence:** `a4-wheel-up-during-reply.png`.
- **Likely cause:** `src/components/chat/MessageList.tsx:36-38` jumps to the end after every render while `atBottom` is set. `:46-50` clears it only once the view is 48 px away, and the next piece of text comes before a smooth scroll gets that far.

#### M4. A reminder is not noticed when another tab is open
- **Steps:** set a reminder, open Settings, Models or Reminders, keep the window focused and wait.
- **Expected (C2):** seen or notified in each case.
- **Actual:** the message is only added to the chat. There is no notification, no mark on the Chat tab and no change of title. If the chat is open but scrolled up, the message lands about 950 px below the view and the only sign is the "Latest" button that was already there.
- **How often:** other tab 3/3 (Settings, Models, and one earlier run). Scrolled up 1/1.
- **Evidence:** `c2-reminder-arrived-on-other-tab.png`, `c2-reminder-while-scrolled-up.png`, `c2.log`.
- **Likely cause:** `user_is_looking` in `src-tauri/src/proactivity/desktop.rs:78` checks that the window is visible and focused, not that the chat is shown. `src-tauri/src/proactivity/engine.rs:385` then skips the notification.

#### M5. After the model server crashes, the way out that the app names does not work
- **Steps:** kill the chat server during a reply, then follow the message.
- **Expected (B5):** a way to recover that works.
- **Actual:** "The chat model server stopped (it was terminated). Select the model again in the Models tab to restart it." In Models the button of that model reads "In use" and is disabled. "Try again" fails with the same message, and Save in Settings does not restart it either. Loading the same model through the app's own command does work (1/1), so only the button is missing. The text of the user's message is kept.
- **How often:** 3/3.
- **Evidence:** `b5-b5.png`, `b5-b5-models.png`, `b5.txt`, `b5r.txt`.
- **Likely cause:** `src/components/models/ModelsView.tsx:95` disables the button for the active model whatever its state. The text is in `src-tauri/src/sidecars.rs:182`. From the code, ways out are choosing another model, changing the context size, or restarting the app.

#### M6. What the user typed is changed by Markdown
- **Steps:** send two lines with Shift+Enter, or `5*3*2`, `__init__.py`, `# x`.
- **Expected:** one's own message as typed.
- **Actual:** it looks right until the reply is finished. Then the two lines become one, `5*3*2` shows as `532`, `a*b*c` as `abc`, `__init__.py` as a bold `init.py`, and `# x` as a heading.
- **How often:** every time (display code, not the model). The stored text is not changed.
- **Evidence:** `b4-markdown.png`.
- **Likely cause:** `MessageList.tsx:98` renders all roles through `<Markdown>`; the message being sent uses plain text (`:117`).

### Minor

#### m1. A reminder also mentions other reminders
- **Steps:** have several reminders pending and let one come due.
- **Expected:** only what is due.
- **Actual:** "Time to drink some water. Also, don't forget to call Ana, water the plants, send that invoice to Mihai, and grab some bread." None of the others were due. Reminders already delivered are sometimes repeated too, and one that was 3 seconds late said "It's a bit past the time".
- **How often:** 4 of 5 reminders that came due while others were pending in the run made for this, 3 of 4 in an earlier one, 0 of 4 in a third.
- **Evidence:** `c2w.txt`.
- **Likely cause:** `src-tauri/src/orchestrator/mod.rs:386-394` puts all other pending follow-ups into the prompt for the due message, and `prompt.rs:166-170` does not say to leave them out.

#### m2. Check-ins in French for an English-speaking user
- **Steps:** send `I have a job interview the day after tomorrow at 10.`
- **Expected:** a question in English.
- **Actual:** "Comment s'est passé ton entretien ?" in Reminders, and delivered in French as well.
- **How often:** 18 of 42 English messages; delivered in French 2 of 2 times when the plan was French. Romanian and Russian messages were always right.
- **Evidence:** `c5.txt`, `c5b.txt`, `c5-checkins-*.txt`.
- **Likely cause:** `prompt.rs:277` asks for "their language" without naming it.

#### m3. English is answered in Romanian after a Romanian exchange
- **Steps:** chat in Romanian, then ask a question in English.
- **Expected:** an answer in English.
- **Actual:** the answer is in Romanian.
- **How often:** 3/3, and once more in the memory run. After a Russian exchange English was answered in English, 3/3.
- **Evidence:** `b9.txt`.
- **Likely cause:** the model follows the history; I found no code fault.

#### m4. A nonsense time is scheduled
- **Steps:** send `Remind me at 25:70 to stretch.`
- **Expected (C8):** it asks again.
- **Actual:** a reminder at an invented time (03:30, 03:41, 03:42), which it does tell the user. "Yesterday at 5" became tomorrow 17:00 in 2 of 3 tries and was asked about in 1. "February 30" was asked about 3/3.
- **How often:** 3/3 for 25:70.
- **Evidence:** `C1-0.txt`, `C1-1.log`, `C1-2.log`.
- **Likely cause:** the model corrects the time before it calls the tool, so the checks in `src-tauri/src/proactivity/clock.rs` never see it.

#### m5. The message being answered is lost if the app ends
- **Steps:** send a message, and quit or kill the app while the reply is written. Start it again.
- **Expected:** the user's message is still there.
- **Actual:** it is gone, with the part of the reply that was on screen. A message that failed (M5) is lost on restart too.
- **How often:** 2/2 (Quit button, kill -9).
- **Evidence:** read in the run's output.
- **Likely cause:** `src-tauri/src/orchestrator/mod.rs:232` saves the user's message only after the reply. Failed messages are kept only in memory (`src/chat/reducer.ts`).

#### m6. Speaking while the app reads aloud sends half a sentence
- **Steps:** start speaking while a reply is read aloud, and go on after it ends.
- **Expected (F2):** nothing lost, or nothing sent.
- **Actual:** the start is dropped and the rest is sent, for example "Day is on Sunday."
- **How often:** 2/2.
- **Evidence:** read in the run's output.
- **Likely cause:** `src-tauri/src/audio/mod.rs:241` clears the buffer while the app speaks, but does not skip the rest of that sentence.

#### m7. Preview of a voice plays nothing and shows no error (development build)
- **Steps:** Settings, voice, Preview.
- **Expected:** a sample, or an error.
- **Actual:** silence. The log shows a panic, "Cannot drop a runtime in a context where blocking is not allowed".
- **How often:** 4/4, with and without network.
- **Evidence:** `f3-preview-panic.log`.
- **Likely cause:** `src-tauri/src/commands/voice.rs:101` creates a blocking HTTP client inside an async task; `:27` does it correctly. By reqwest's code the check exists only in debug builds, so `deno task tauri dev` is affected and a release build probably is not. I did not test a release build.

#### m8. "The model is not running" is shown during a normal restart
- **Steps:** change the context size and save.
- **Expected:** "Loading".
- **Actual:** the banner "The model is not running. See Models." appears for a few seconds, and Models says "Not running". It then works.
- **How often:** 3/3.
- **Evidence:** `e3.txt`.
- **Likely cause:** `src-tauri/src/monitor.rs:222-300` treats a refused connection as offline and has no state for a restart. The banner is at `src/components/chat/ChatView.tsx:58`.

#### m9. Only the newest 200 messages can be seen
- **Steps:** open the app with 1000 messages and scroll to the top.
- **Expected:** older messages, or a hint that there are more.
- **Actual:** the list starts at message 801, with neither.
- **How often:** always.
- **Evidence:** read in the run's output.
- **Likely cause:** `src/chat/session.ts:14,47`.

#### m10. Symbols are read aloud
- **Steps:** have a reply with emoji, an arrow or `5*3` read aloud.
- **Expected (F4):** symbols are not read.
- **Actual:** "party popper", "white heavy check mark", "right arrow"; `5*3` is spoken as "53".
- **How often:** every time for these texts.
- **Evidence:** read in the run's output.
- **Likely cause:** `src/lib/speech.ts:14-25` keeps emoji and removes every `*`.

#### m11. The error for a message that is too long names the wrong tab
- **Steps:** send about 40 KB of numbers.
- **Expected:** a hint that can be followed.
- **Actual:** "raise the context size in the Models tab". The setting is in Settings. The refusal itself is clear, and Edit gives the text back.
- **How often:** 1/1, fixed text.
- **Evidence:** read in the run's output.
- **Likely cause:** `src-tauri/src/orchestrator/context.rs:106`.

#### m12. Unsaved changes under "Replies" are dropped without a word
- **Steps:** change a value in Replies, open another tab, come back.
- **Expected:** saved like the other sections, or a warning.
- **Actual:** the old value is back.
- **How often:** seen in the E1 run; I did not count repeats.
- **Evidence:** read in the run's output.
- **Likely cause:** `src/components/settings/RepliesSection.tsx` keeps the draft only while it is shown.

### Cosmetic

| # | Steps and actual result | How often | Cause |
|---|---|---|---|
| c1 | The hint "Write a message" has a contrast of about 2.3:1 on white; the plan asks for 4.5:1 | always | no `::placeholder` colour in `src/styles/` |
| c2 | After Forget, Cancel reminder or "Use" on a voice, the keyboard focus falls to the page body | each time | the focused row or button is removed (`RemindersView.tsx`, `MemorySection.tsx`) |
| c3 | Check-ins per day accepts 51 and 999, though the field's maximum is 50 | 2/2 | `ProactivitySection.tsx:18-22` checks only for a whole number of 0 or more |
| c4 | With "Keep running in the background" off, Settings still says "Closing the window only hides it" | always | fixed text, `SettingsView.tsx:67` |
| c5 | If the model file is missing, setup asks for a model but does not say that the file is gone (`e4-missing.png`). After a broken config it starts with defaults without saying so (`e5-broken.png`); a copy is kept as `config.json.invalid` | 1/1 each | `src-tauri/src/config.rs:157` copies silently |
| c6 | A reply stopped before its first word shows "No reply. Stopped", which is gone after a restart | 1/1 | `orchestrator/mod.rs:235-238`, on purpose |

## 3. Result of every case

| Case | Result | Note |
|---|---|---|
| A1 | pass | 1280x860, 900x600, 480x700, measured on every tab, dialog and setup screen |
| A2 | pass | |
| A3 | pass | |
| A4 | **fail** | M3. "Latest" itself works |
| A5 | pass | |
| A6 | pass | |
| A7 | pass | Grows to 142 px, then scrolls inside |
| A8 | pass | |
| A9 | pass in part | Voice error only; the history error was not tested |
| A10 | pass | |
| A11 | pass | |
| A12 | pass | At 480x700; dark mode was not checked at 1280 |
| B1 | pass | |
| B2 | pass | |
| B3 | pass | Stops in about 0.4 s |
| B4 | pass | Sending is right (IME by synthetic event only). Display: M6 |
| B5 | **fail** | M5 |
| B6 | pass | c6 is the only difference |
| B7 | **fail** | Clean start and no server left, but the message is lost: m5 |
| B8 | pass | |
| B9 | pass | Romanian and Russian 3/3. Switching back to English: m3 |
| B10 | pass | 49 exchanges at 8192: no errors, locker code and sister's name still known |
| C1 | **fail** | "In 1 minute", "at HH:MM" and "tomorrow at 9" right 3/3 in three languages. "Poimâine" goes beyond the plan's list and is wrong: M1 |
| C2 | **fail** | On time when the chat is visible, notified when hidden or minimised. Other tab: M4. During a long reply it comes after 15 s, unworded, by design (`initiative.rs:31`). Wording: m1 |
| C3 | pass | Closed, killed when due, and killed during delivery: delivered once. 3 h late was worded for the delay |
| C4 | pass | |
| C5 | **fail** | One check-in, removed on request 3/3. Wrong day: M2. Language: m2 |
| C6 | pass | A second check-in later on the same day was not tested against the limit |
| C7 | pass | |
| C8 | **fail** | m4 |
| D1 | pass | The fact appears after about 90 s |
| D2 | pass | |
| D3 | pass | |
| D4 | pass | Reminders stay, as the dialog says |
| D5 | pass | With the server killed; a missing file was tested only in setup (G1) |
| E1 | pass in part | All kept. c3, m12 |
| E2 | pass | m8 while it restarts |
| E3 | pass | |
| E4 | pass | Unload and use again 3/3. Missing file: c5 |
| E5 | pass | c5 |
| F1 | pass | Transcript exact, sound was produced; nobody listened to it |
| F2 | **fail** | Silence and noise send nothing. m6 |
| F3 | **fail** | Off within 0.2 s, voice change works. Preview: m7 |
| F4 | **fail** | m10. A whole long answer was not played to its end |
| F5 | pass | |
| F6 | pass | |
| G1 | pass | |
| G2 | pass | Stopped at 13 MB, resumed, checksum right |
| G3 | pass | |
| H1 | pass | |
| H2 | pass | |
| H3 | pass | c2 |
| H4 | **fail** | Names are fine. Contrast: c1 |
| I1 | pass | Shown after 0.2 s, typing 17 ms at worst. m9 |
| I2 | pass | App 1202 MB before, 1208 MB after 49 exchanges |

The plan and the documents did not contradict each other in a case I ran.

## 4. Not tested, and why

- A release build: only the debug build was provided. This matters for m7.
- Unasked check-ins after a quiet time: they need 45 minutes or more of waiting.
- Suspend and resume: it would have suspended the user's computer.
- The tray menu and the native file dialog: not reachable in the hidden session.
- A real input method, a real microphone and real speakers: off limits. How the voice sounds was not judged.
- Downloading a chat model: forbidden by the limits of the task.
- A desktop without a notification service, the history error banner (A9), a second check-in on the same day (C6), dragging the scrollbar: left out for time.
- Other models: Qwen3 8B was used only for switching, unloading and short answers. All findings about wording, language and dates are for Gemma 4 12B.
- The turn of the year: the dates in M2 were tested around it and once 14 days earlier, not in other weeks.
