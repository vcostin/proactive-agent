# A friend to talk with

Status: ready-for-human
GitHub issue: #2. The idea and first tries: `docs/ideas/discussion-partner.md`.

## Goal

Someone to talk with in the evening: asks how the day was, remembers what was discussed, comes
back to a topic that was left open, and has a voice that is pleasant to listen to.

## Rules

1. Reminders stay exactly as they are. Nothing here may delay, reword or lose one.
2. Nothing changes for someone who does not touch the new settings, except that the model sees
   more of the conversation, notes are kept, and speech starts sooner.
3. The model fills in forms; code decides. Small models are bad at restraint and at comparing
   times (see `orchestrator/initiative.rs`).
4. Text from the internet never gets into notes, and never makes the agent act (ADR 0004).
5. Speech runs on the processor. The graphics card belongs to the chat model.
6. What the app remembers can be seen and deleted by the user.

## Decided (the questions of issue #2)

| Question | Decision |
|--|--|
| Name? | A text field, empty by default |
| When may it write first? | Off until the user turns it on. The hour is a setting, 19:30 to begin with |
| One personality or two? | Presets "Assistant" (default) and "Friend", and "My own" with a free text |
| Romanian and Russian? | If the chosen voice engine can. A reply is spoken in its own language |

## Parts

**A. Personality and a longer conversation.** Settings for personality and name. The prompt holds
as much of the conversation as fits, instead of 10 to 20 messages.

**B. Speech engine.** A more natural engine next to Piper, chosen by comparison.

**C. Notes about discussions.** Written in a pause: what it was about, what the user thinks, what
the agent said, what was agreed, what stayed open. The newest are always in the prompt, others
when they match. An open topic is closed when a later conversation settles it.

**D. Writing first.** Once a day at about the chosen hour, never in quiet hours or in the middle
of a conversation. Comes back to an open topic from the notes, or asks how the day was. Less
often when the user does not answer.

**E. Speaking while writing.** The first sentence is spoken as soon as it is complete.
