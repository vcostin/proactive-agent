# Architecture

A Tauri 2 app: a React front end and a Rust back end that runs the conversation,
memory, audio and downloads. Model inference happens in `llama-server`
(llama.cpp) on loopback ports; speech to text runs inside the app.

```
React UI ──invoke / events── Rust back end ──HTTP──► llama-server :18080  chat, GPU
                                  │       ──HTTP──► llama-server :18081  embeddings, CPU
                                  │       ──spawn─► piper                speech out, CPU
                                  │       ──ort───► Parakeet             speech in, CPU
                                  └── SQLite (chat history, facts, embeddings)
```

## Rules

- **The GPU is for the chat model only.** Embeddings, speech to text and text to
  speech run on the CPU, so the whole of the graphics memory is available to the
  largest model that fits.
- **Local only.** No cloud calls. The network is used for downloads of pinned,
  checksummed files.
- **The model is not trusted to be well-formed.** It states what it wants through
  tool calls; Rust validates the arguments and does all date arithmetic
  ([ADR 0003](docs/adr/0003-tool-calls-instead-of-defer-text.md)).
- **SQLite is the single source of truth** for chat history and memory
  ([ADR 0002](docs/adr/0002-sqlite-instead-of-lancedb.md)).

## Modules (`src-tauri/src/`)

| Path | Responsibility |
|--|--|
| `orchestrator/` | The conversation loop. `adapter.rs` is the only part that knows the model's wire protocol (`ModelAdapter`), so the loop can be tested with a fake model. |
| `sidecars.rs` | Starts, restarts and stops the two llama.cpp servers (chat and embeddings). Only stops processes it started. |
| `memory/` | `MemoryStore`: turns and facts in SQLite, with exact cosine search over embeddings. |
| `proactivity/` | Follow-ups: `FollowupBook` stores them, `SpeakUp` writes the message when one is due. |
| `audio/` | Microphone capture, speech to text, Piper, voices. |
| `platform/` | Per-OS catalog of downloadable artifacts; `pins.rs` holds every version and checksum. |
| `setup/` | Readiness, downloads, installs, chat model list, system checks. |
| `commands/` | The Tauri commands the UI calls. |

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

## Proactivity

Two kinds of follow-up: **reminders**, which the user asked for and which fire on
time, and **check-ins**, the agent's own idea, which respect quiet hours and a
daily limit. A proactive message becomes part of the history, so a reply to it
makes sense to the model.

## Voice

Capture negotiates the device format and converts each utterance to mono 16 kHz.
Speech to text is Parakeet TDT (greedy TDT decoding, not CTC) through ONNX Runtime
loaded at run time from `binaries/ort/`
([ADR 0001](docs/adr/0001-host-stt-ort-hard-cutover.md)). If it cannot load, chat
keeps working and Setup repair is the way back. The mel preprocessing is covered
by fixtures under `src-tauri/tests/fixtures/stt/`.

Replies are spoken by one Piper process per utterance. Read the sample rate from
the WAV header and upmix mono to the output channels; assuming either caused
double-speed and silent playback. `cpal` streams are not `Send`, so capture owns a
dedicated thread.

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
move them together), Piper `2023.11.14-2`, voices `rhasspy/piper-voices` `v1.0.0`.

### Piper

`rhasspy/piper` is archived. Development continues at `OHF-Voice/piper1-gpl`,
which is GPL licensed and publishes Python wheels, not standalone programs. The
app stays on the last `rhasspy/piper` binary. Options for later:

1. Stay on it while it works. No new voices or fixes arrive.
2. Build a standalone binary from `piper1-gpl` and ship it as a separate program,
   following the GPL for that program.
3. Run a different ONNX text-to-speech model in process with the ONNX Runtime the
   app already has.

## Processes and ports

Each sidecar has its own directory under `binaries/`, and the loader path points
there, so their libraries do not collide. Sidecars are killed when the app exits.
The ports are 18080 (chat) and 18081 (embeddings); 8080 is avoided because other
local model tools use it.

Sidecars are not bundled in the package (`externalBin` is empty): listing them
would require them at compile time, before the wizard can have downloaded them.
