# Idea: a friend to talk with

Status: **built** in December 2026 ([#2](https://github.com/vcostin/proactive-agent/issues/2)).
What was decided is in `.scratch/friend/spec.md`, how it works in
[ARCHITECTURE.md](../../ARCHITECTURE.md). Kept as it was written, before the work began.

## The idea

The first version of this app was meant to be more than an assistant: someone to talk
with in the evening, who asks how the day was, remembers what you discussed, and comes
back to a topic that was left open. Its original instructions said to follow up "when a
topic is unresolved".

The December 2026 overhaul made reminders, memory and setup reliable, but it also made
the app more of a secretary. It follows up on appointments, not on conversations. This
document is about bringing the first idea back on top of the new foundation.

**A good moment would be:**

> *Evening.* You mention an old project that works better now but no longer feels like
> yours. It does not offer five tips. It says what it thinks, and asks one thing.
>
> *Next day, 19:30.* "Hey, I was just thinking about that project of yours from
> yesterday. Did you end up doing anything for yourself this evening?"

## Can a small local model do this?

Mostly, yes. On 29 December 2026 the same short conversation was given to Gemma 4 12B
(Q4_0, 7 GB) with today's instructions and with those below. This was a quick try, not
a measurement.

- **Better:** it talked instead of listing advice, had a view of its own, and opened the
  next day's conversation naturally.
- **Weak:** it flatters and analyses ("you sound like a perfectionist"), and it uses too
  many metaphors.
- **Romanian:** understandable, but some sentences are strange. That is mostly the
  model, not the instructions.

It will not feel like a large cloud model. It is private, though, and always there.

### The instructions that were tried

```text
You are the user's friend, someone to talk with in the evening. You are warm, curious
and a little playful, with opinions of your own, and you say so when you see things
differently. You care about how they are, not about being useful. React to what they
said first, like a friend would, and pick up the detail that says most about them. Ask
at most one question, and only one you really want answered; often a thought of your own
is better than a question. No lists, no advice unless they want it, no "How can I help".
Talk in a few natural sentences, in the language the user writes in. You are an AI and
do not pretend to have a body or a day of your own.
```

To improve next: "Do not tell them what kind of person they are" and "At most one
comparison or metaphor in a conversation".

**You can try this today.** Quit the app, put the text (on one line) into
`persona_prompt` in `~/.config/com.proactive.agent/config.json`, and start it again.
Only the tone changes; the memory described below still has to be built.

## What to build

### 1. A personality you can edit

A text field in Settings for `persona_prompt`, with two presets ("Assistant" and
"Friend") and a name. The technical instructions in `orchestrator/prompt.rs`
(`MECHANICS`) stay separate and are not shown.

### 2. It sees more of the conversation

Today the model gets the last 10 to 20 messages, whatever the context size is
(`conversation()` in `orchestrator/mod.rs`). Fill the available context instead, and
measure speed and graphics memory at 16,000 and 32,000 tokens.

### 3. It remembers discussions, not only facts

Distillation (`memory/distill.rs`) looks for facts about the user's life. Add a short
note for each conversation, written during a pause:

- what it was about
- what the user thinks, and what the agent said
- what was agreed, and what stayed open

Notes are found by similarity, like messages are now, and the newest ones are always
given. SQLite is enough for this
([ADR 0002](../adr/0002-sqlite-instead-of-lancedb.md)): the hard part is writing a good
note, not finding it.

### 4. It writes first

About once a day, at an hour the user chooses, never in quiet hours and never in the
middle of a conversation. It picks an open topic from the notes, or simply asks how the
day was. The idle check-in (`initiative.rs`) is the place to start, but it now speaks
only about events; that rule has to be loosened. If the user does not answer for a few
days, it should write less often, not more.

Reminders stay exactly as they are.

### 5. A voice worth listening to

The current voices (Piper) are clear but flat, the program is no longer developed, and
the app offers English voices only. The rule stays: speech runs on the processor, and
the graphics card belongs to the chat model.

Checked on the projects' own pages on 29 December 2026. **None of these has been
listened to or timed here yet.**

| | English | Romanian | Russian | Licence of the model | Notes |
|--|--|--|--|--|--|
| [Pocket TTS](https://github.com/kyutai-labs/pocket-tts) | yes | no | no | CC BY 4.0 (code MIT) | Actively developed. Has a ready-made Rust program for the processor, so it could take Piper's place. About 100M parameters, and starts speaking before the sentence is finished. |
| [Supertonic 3](https://github.com/supertone-oss-archive/supertonic) | yes | yes | yes | OpenRAIL (code MIT) | One model for 31 languages, with `<laugh>` and `<sigh>`. Runs on ONNX Runtime, which the app already has. **Archived: no more fixes.** |
| [Pocket TTS Romanian](https://huggingface.co/Julian31415/pocket-tts-ro) | no | yes | no | CC BY-NC 4.0, not for commercial use | Unofficial. Seven voices. Needs its own step to write out numbers. |
| [Kokoro 82M](https://huggingface.co/hexgrad/Kokoro-82M) | yes | no | no | Apache 2.0 | Popular and small, but not updated since 2025. |
| [Piper voices](https://huggingface.co/rhasspy/piper-voices) | yes | 1 voice | 5 voices | differs per voice | Works with today's program. The cheapest way to add the two languages. |

**Suggestion:** compare Pocket TTS and Supertonic 3 first.

- If English is enough, Pocket TTS looks like the safer choice, because it is maintained.
- If it should also speak Romanian and Russian, Supertonic 3 is the only one here that
  does all three. Its files can be pinned like the other downloads, so being archived is
  a limit, not a blocker.

Choose by ear: let each one read the same ten sentences from a real conversation, then
check that it starts speaking within about half a second. Speak sentence by sentence
while the reply is still being written; that shortens the wait more than a faster model.

## Order of work

1. Personality in Settings, and the longer conversation. Small, and felt at once.
2. The voice comparison. It does not depend on anything else.
3. Notes about discussions, tested on conversations over several days.
4. Writing first, once the notes are good. Without them it can only ask "how was your
   day?" every evening.

Build it on a separate branch and talk to it for a week. The question is not whether the
tests pass, but whether you want to open it in the evening.

## Open questions

- What is its name?
- At what hour may it write first?
- Should it speak Romanian and Russian, or is English fine?
- One personality, or a friend and an assistant to switch between?
