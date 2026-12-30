# Architecture

A Tauri 2 app: a React front end and a Rust back end that runs the conversation,
memory, audio and downloads. Model inference happens in `llama-server`
(llama.cpp) on loopback ports; speech to text runs inside the app.

```
React UI ──invoke / events── Rust back end ──HTTP──► llama-server :18080  chat, GPU
                                  │       ──HTTP──► llama-server :18081  embeddings, CPU
                                  │       ──spawn─► piper                speech out (simple voices), CPU
                                  │       ──ort───► Supertonic 3         speech out (natural voices), CPU
                                  │       ──ort───► Parakeet             speech in, CPU
                                  │       ──HTTPS─► web pages, search    only if turned on
                                  └── SQLite (chat history, facts, notes, embeddings)
```

## Rules

- **The GPU is for the chat model only.** Embeddings, speech to text and text to
  speech run on the CPU, so the whole of the graphics memory is available to the
  largest model that fits.
- **Local by default.** The network is used for downloads of pinned, checksummed files,
  and by `web/` once the user has turned that on. Nothing else makes calls, and nothing
  about the user is ever added to one
  ([ADR 0004](docs/adr/0004-internet-only-when-turned-on.md)).
- **Text from the internet is never trusted.** It cannot make the agent act.
- **The model is not trusted to be well-formed.** It states what it wants through
  tool calls; Rust validates the arguments and does all date arithmetic
  ([ADR 0003](docs/adr/0003-tool-calls-instead-of-defer-text.md)).
- **SQLite is the single source of truth** for chat history and memory
  ([ADR 0002](docs/adr/0002-sqlite-instead-of-lancedb.md)).

## Modules (`src-tauri/src/`)

| Path | Responsibility |
|--|--|
| `orchestrator/` | The conversation loop. `adapter.rs` is the only part that knows the model's wire protocol (`ModelAdapter`), so the loop can be tested with a fake model. `window.rs` decides how much of the conversation the model sees. |
| `personality.rs` | The ready-made texts "Assistant" and "Friend", the user's own text and the name. Tone only: how tools and memory work is explained by `orchestrator/prompt.rs`, which no personality can change. |
| `sidecars.rs` | Starts, restarts and stops the two llama.cpp servers (chat and embeddings). Only stops processes it started. |
| `memory/` | `MemoryStore`: turns, facts and notes about discussions in SQLite, with exact cosine search over embeddings. |
| `proactivity/` | Follow-ups: `FollowupBook` stores them, `SpeakUp` writes the message when one is due. `policy.rs` says when the agent may speak without being asked. |
| `web/` | Reads pages and searches: which addresses are allowed, fetching with limits, finding the article, search services. |
| `audio/` | Microphone capture, speech to text, the two speech engines, voices, and the queue of what is spoken. |
| `platform/` | Per-OS catalog of downloadable artifacts; `pins.rs` holds every version and checksum. |
| `setup/` | Readiness, downloads, installs, chat model list, system checks. |
| `commands/` | The Tauri commands the UI calls. |

## The conversation in the prompt

The prompt holds as many of the latest turns as fit, next to the instructions, the memories
(a sixth of the context is left for them) and the answer (an eighth).

Reading the prompt is what the user waits for, and llama.cpp skips the part it has read
before. So the stretch of turns begins at the same turn from one reply to the next and only
grows at its end. When it is full, half of it is given up at once, right after a reply and in
the background, so that the next message does not wait for it. With Gemma 4 12B and 16,384
tokens on a 16 GB Radeon the first word took 0.7 to 1.7 s, and 3.3 to 4.9 s when the long read
could not be done ahead.

Every prompt is put together by `Agent::parts_for`. That is also the one place that finds out
whether text from the internet is in it.

## Memory

Every turn is stored with its role (`user`, `assistant` or `proactive`) and time.
Short facts about the user are distilled from the conversation. Recall combines
embedding similarity with keyword search and returns nothing when nothing is
relevant enough. Facts that do not match the message are still given to the model as
far as there is room, because whether an allergy matters for a dinner invitation is
for the model to judge.

**Keep the role on every stored and recalled turn.** When recalled text was
injected without labels, the model lost track of who had said what and started
answering as the user.

The embedding model is EmbeddingGemma 300M, on the CPU. It replaced
nomic-embed-text because it finds clearly more in Romanian and Russian. Vectors are
stored with the model's id, and changing the model re-embeds everything in the
background. Each model needs its own relevance cutoff in `memory::EmbedderProfile`;
`tests/recall_quality.rs` measures it.

### Notes about discussions

Half an hour without a message ends a discussion. `memory/discussions.rs` then has the model
fill in a form about it: the topic, what the user thinks, what the agent said, what was agreed
and what stayed open. Code decides from that form whether there is anything to note; small
talk, reminders and plain questions get no note. A second call says which of the older open
topics this discussion settled. A topic that nobody comes back to is closed after three weeks.

The newest notes are always in the prompt, others when they match the message. Each discussion
is handled once, and the position moves in the same transaction that stores the note, so an
interrupted pass is repeated. The first time, it goes back three days, not through years of
history. Settings lists them under "What we talked about", where each can be deleted.

Answers written while text from the internet was in view are marked in `meta` as
`exposed:<turn id>` and are left out of what a note is written from.

## Proactivity

Two kinds of follow-up: **reminders**, which the user asked for and which fire on
time, and **check-ins**, the agent's own idea, which respect quiet hours and a
daily limit. A proactive message becomes part of the history, so a reply to it
makes sense to the model.

**A reminder that was promised is set.** With thinking off, Gemma 4 12B often answered "I'll
remind you" without calling the tool, above all in Romanian and Russian after a reminder in
English: it sees its own earlier confirmations, but not the tool calls behind them. Several
things guard against that:

- `LlamaCppAdapter` forbids the token that opens a thought when thinking is off. The prompt then
  already ends in an empty thought, and the model otherwise opened more of them, up to thousands,
  or skipped the tool call. After a tool result the model has to open the empty one itself, so
  there the token is only made unlikely.
- Gemma sometimes writes a tool call as text (`call:schedule_followup{...}`). The adapter reads it
  and hands it on as a call, and `Reply` never shows or speaks it. When nothing at all comes, the
  model is asked once more.
- A reminder is moved with one tool, `change_followup`, and in place (`Book::reschedule`). As two
  calls, cancel and schedule, the model often stopped after one of them.
- The app works out the day that the user names ("vineri", "послезавтра"). A call for another
  day goes back to the model once (`Tools::other_day`). If no other call follows, the first one is
  carried out, because the day can stand for something else ("Friday is a holiday, so ...").
- `Agent::keep_word` (`promise.rs`) looks over each answer that set no follow-up. In a form the
  model says what the message asked for, about which planned reminder, and whether the answer
  claims it. If that was not done, it is done now. A second question, about the user's message
  alone (`Agent::wishes`), must agree first, because "did you delete it?" is easily taken for an
  order. If it cannot be done, the app says so in the chat, in words of its own.

The next message waits for this check, usually half a second, because it may be "never mind". A
reminder that is due waits 2 s at most. The rules for text from the internet apply there too.

Whatever the agent writes on its own, also the wording of a reminder, is written without text
from the internet (`Agent::own_prompt`). The daily hello and idle check-ins are broken off as soon
as a reminder is due.

The third thing it can say unasked is the **daily hello**, off until the user turns it on, and only
possible while check-ins are on. At about the chosen hour it comes back to an open topic from
the notes, or asks how the day was. Reminders go first, then check-ins, then the hello, and
`proactivity/policy.rs` holds its rules:

- Not in quiet hours, not in the middle of a conversation, and not within three hours of an
  idle check-in.
- At most 90 minutes late, counted from the hour or from the end of a conversation that began
  before then. Otherwise it waits for the next day.
- Without an answer it comes after one more day, then after 2, 4 and 7 days.
- The same topic is raised at most twice, at least four days apart.

Code decides when to write and which topics may come up. The model picks one of those and words
the message, and it does not see anything that came from the internet while it does.

## The internet

`orchestrator/lookup.rs` decides what may be looked up and what follows from it; `web/` does
the work and knows nothing about the conversation. [ADR
0004](docs/adr/0004-internet-only-when-turned-on.md) has the reasons.

1. The model calls `read_page` or `web_search`. The tools are only offered when their switch
   is on. A link is matched against those the user sent or a search found; anything else is
   refused.
2. The page is fetched (at most 20 s, 5 MB, 5 redirects, public addresses only) and reduced
   to its article with a port of Mozilla's Readability. If that finds next to nothing, all
   visible text is used; if there is none, the description of the page.
3. A page takes at most 7/20 of the context. Of a longer one the model gets the beginning and
   the passages with the words it asked for in `about` (`passages.rs`). If there are none, a
   separate call sees the message and the start of the page and gives words in the language
   of the page. For a page as a whole it is the first part. `Exchange::make_room` gives up older messages and memories for as
   long as this reply lasts, and then earlier results of the same reply.
   With the results of a search the model gets what the first two of them say about it
   (`open_first`), at most 1/12 of the context each.
4. The steps are sent to the UI (`chat_web`) while they happen, and stored with the turn in
   `meta` as `web:<turn id>`. The text is not stored. Pages are kept in memory for 30
   minutes, so that a second question does not fetch them again.
   After an answer about a page, a note tells the model that it can read the page again.
5. An attempt to look something up marks the conversation as exposed, also when it fails.
   While it is, `Agent::refusal` guards the tools that change something. Twenty turns after the
   last look-up `lookup::settle` takes the answers that may repeat the page out of the prompt,
   and with them the mark. Otherwise one link would count for weeks, now that the prompt holds
   hundreds of turns.

Check-ins are planned without the page, the answer about it and every answer after that
(`lookup::without_web`), because those can repeat the page. That prompt takes the place of the
conversation in the model server, so the conversation is read back in the background before the
next message (`make_room_ahead`).

`cargo run --example web_probe -- ADDRESS` shows what the app gets to see of a page.

## Voice

Capture negotiates the device format and converts each utterance to mono 16 kHz.
Speech to text is Parakeet TDT (greedy TDT decoding, not CTC) through ONNX Runtime
loaded at run time from `binaries/ort/`
([ADR 0001](docs/adr/0001-host-stt-ort-hard-cutover.md)). If it cannot load, chat
keeps working and Setup repair is the way back. The mel preprocessing is covered
by fixtures under `src-tauri/tests/fixtures/stt/`.

A reply is spoken sentence by sentence while it is being written. The front end cuts the
sentences (`src/lib/speech.ts`), because it knows what is code, a list or a link. In the back
end there is one output stream and one queue with two lanes (`audio/speech_queue.rs`): the
reply, and everything that is a message of its own. A reminder is spoken at the end of the
sentence under way, and then the reply goes on. Up to three sentences are prepared ahead.

`audio/speech_engine.rs` is what an engine has to be able to do. There are two:

- **Supertonic 3** (`audio/supertonic/`), the "Natural" voices. It runs in the app on the ONNX
  Runtime that Parakeet uses. The model reads digits and abbreviations badly, so `spoken/`
  writes them out first, separately for English, Romanian and Russian. `language.rs` decides
  which language each sentence is in. About 0.9 s from the first word to the first sound. It
  is unloaded after five minutes of silence, which frees about 500 MB.
- **Piper**, the "Simple" voices: one process per sentence, which writes a WAV file. Read the
  sample rate from its header; assuming it caused double-speed playback.

A natural voice changes nothing by itself: who updates keeps the voice they had.

Mono is upmixed to the channels of the device (`playable.rs`); without that, playback was silent.
`cpal` streams are not `Send`, so capture and output each own a dedicated thread.

| Tool | For |
|--|--|
| `cargo run --example say` | Reads a text with a voice into a file |
| `cargo run --example speech_check` | Speech recognition listens to a voice and shows what it heard differently |
| `cargo run --example speech_probe` | Time to the first sound. Plays aloud |
| `cargo test --test supertonic -- --ignored` | Memory and speed with the real model. Run it alone |

Whisper was dropped because it was unusable on the developer's voice. The bar for
a change of speech engine is that same voice, not benchmarks.

## Downloads

One installer serves the Setup Wizard and `deno task setup`:

- Files are written to a `.partial-<hash>` name, resumed with HTTP range requests,
  and renamed only after size and SHA-256 match.
- Archives unpack into a staging directory that replaces the old one whole.
  Mixing libraries from two llama.cpp releases in one directory crashed the server.
- The installed SHA-256 is recorded beside the files, which is how Setup repair
  tells "outdated" from "ready". Outdated parts still work; they do not block chat.

Versions: llama.cpp `b13759` (the Vulkan archive holds the complete server and the
CPU backends), ONNX Runtime 1.24.4 (the version `ort` 2.0.0-rc.12 is built for;
move them together), Piper `2023.11.14-2`, voices `rhasspy/piper-voices` `v1.0.0`,
Supertonic 3 from `supertone-oss-archive`.

### Piper

`rhasspy/piper` is archived. Development continues at `OHF-Voice/piper1-gpl`,
which is GPL licensed and publishes Python wheels, not standalone programs. The
app stays on the last `rhasspy/piper` binary while it works. It is small and quick, and
the natural voices need a large download, so it remains the voice of a new installation.

### Supertonic 3

Chosen because it is the only one compared that speaks English, Romanian and Russian, and it
needs no new runtime. Its makers archived it: no fixes will come, but the files are pinned like
all others. Pocket TTS is maintained and sounds good, but speaks only English of the three.

The weights are under the OpenRAIL-M licence, whose use restrictions bind every user. So the
app shows the terms before the first download and keeps the licence in
`src-tauri/licenses/supertonic-3/`.

## Processes and ports

Each sidecar has its own directory under `binaries/`, and the loader path points
there, so their libraries do not collide. Sidecars are killed when the app exits.
The ports are 18080 (chat) and 18081 (embeddings); 8080 is avoided because other
local model tools use it.

Sidecars are not bundled in the package (`externalBin` is empty): listing them
would require them at compile time, before the wizard can have downloaded them.
