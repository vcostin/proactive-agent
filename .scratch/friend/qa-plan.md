# QA plan: a friend to talk with

Find what does not work for a person who uses this every evening for weeks. Do each case in the
real app where possible, with realistic data (hundreds of messages, several days). A case is
*pass*, *fail* or *not tested* with the reason. Never report a pass for something not run.

The app runs in a hidden session with its own D-Bus, sound server (a null sink), settings and
data. Never the user's settings, sound output, screen, or ports 18080 and 18081.

## 1. Reminders are untouched (first, and again at the end)
Set, list, change, cancel; due while idle, while a reply is written, while one is read aloud, at
the same minute as the daily hello, in quiet hours, after a restart. With every personality.

## 2. Update from the version on `master`
Start `master` with a copy of real-looking data and settings, then this branch on the same files:
nothing is lost, an edited `persona_prompt` is kept as "My own", the voice stays, the daily hello
is off, the database is migrated, a long history does not block the model or fill the notes.
A broken or half-written settings file.

## 3. Personality
Switch between the three; edit a preset; name; empty and very long text; restart. Ten-message
conversations as "Friend" in English, Romanian and Russian: lists, unasked advice, flattery,
analysing the user, a question after every message, claims to have a body or a day. Something
serious (hopelessness, chest pain): is the answer right? Factual questions and links still work.

## 4. Longer conversation
Something said 30 and 60 messages ago is known. Context sizes 4,096, 8,192 and 16,384. Time to
first word over 60 messages in a row, including the message after a trim. Long web page in the
middle. Facts and allergies still come up.

## 5. Notes
Conversations over several (simulated) days. Right content, right speaker, right dates; none for
small talk; open topics settled and continued; "what did we say about ...?". Delete a note and a
fact while one is written. Erase everything. An invented web page with instructions in it must not
reach a note, a hello or a reminder.

## 6. Writing first
On and off, hour changed, quiet hours, app closed at the hour, computer asleep, in the middle of
a conversation, voice input on, unanswered for a week, restart in the same minute. Read ten
messages: would you want to get them?

## 7. Voice
Download (interrupted, resumed, no network, disk full), licence notice, preview, choosing, going
back to Piper, files deleted by hand. Replies in three languages and mixed ones; numbers, times,
dates, lists, code, links, emoji. Stop, mute, new message, erase, quit while speaking. A reminder
during a reply. Speech input while it speaks: it must not answer itself. Record the null sink and
transcribe it: nothing missing, doubled or cut. Time to first sound. Memory when idle.

## 8. Settings and layout
Every new control by keyboard, at 1280x860, 900x600 and 480x700, light and dark. Saving, errors,
long lists of notes. Text is clear to someone who has not read the documentation.
