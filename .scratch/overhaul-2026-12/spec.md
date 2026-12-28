# Overhaul, December 2026: make it work as intended

Baseline tag: `pre-overhaul-2026-12-28`. Integration branch: `overhaul/foundation`.

## The problem

All 80 Rust tests passed while the product's main promise failed, because no test touched
the conversation loop. Measured on the Host with Qwen3-8B and the app's own prompt:

- "I have an interview tomorrow at 10": follow-up unparseable, 2 of 2 tries.
- "Remind me at 17:30": always scheduled "in 60 minutes". The model is never told the time.
- 1.7 to 4.0 s before the first visible word, spent on reasoning that is discarded.

Found by reading the code:

| # | Defect | Owner |
|---|--------|-------|
| 1 | Follow-ups are a `<defer>` text tag parsed by regex; one per reply, integer minutes only, raw tag streamed to the user | brain |
| 2 | No current date or time in the prompt; memories carry no dates | brain |
| 3 | The model forgets the conversation on restart while the UI still shows it | brain |
| 4 | Context setting goes to 131072 but the server is always started with 4096 | brain |
| 5 | One global lock is held for a whole reply, blocking status, memory and debug views; no way to stop a reply | brain |
| 6 | Messages sent while the model loads fail, although the UI promises they are queued | brain + ui |
| 7 | Distillation read the *first* 30 turns forever, re-adding the same facts every 10 minutes, and blocked chat meanwhile | memory |
| 8 | Recall has no relevance cutoff, so unrelated memories enter every prompt; when space is short the best match is dropped first | memory + brain |
| 9 | Embed server limited to 512 tokens: longer turns silently never became searchable. Runs on the GPU despite the CPU-only decision | memory |
| 10 | A proactive message is canned text and never enters history, so replying "yes, done" confuses the model | brain + proactivity |
| 11 | Reminders fire only while the window is open, with no desktop notification | proactivity |
| 12 | A due message leaves the queue before it is delivered; a corrupt queue file is silently overwritten | proactivity |
| 13 | Enter during a reply clears the input and loses the text; voice transcripts use a stale closure and can start two replies at once | ui |
| 14 | Message ids restart at `msg-1` each launch and collide with saved history | ui |
| 15 | Wizard recommends 2024 models; llama.cpp is unpinned, so setup results vary by day | setup |

## Decisions

- **Stack stays** Tauri 2 + Rust + React + llama.cpp + Piper + Parakeet. Local only, no cloud.
- **SQLite replaces LanceDB** (done in the foundation). Thousands of rows do not need a vector
  database; exact cosine search is instant, and ordering, updates and dedup become trivial.
- **Native tool calling replaces `<defer>`.** The model states intent; Rust validates it and
  does all date arithmetic. Nothing the model writes is trusted to be well-formed.
- **GPU for the chat model only.** Embeddings, STT and TTS stay on the CPU.
- **Chat history lives in SQLite** and is the single source of truth. No `localStorage` copy.

## Shared code contract

`src-tauri/src/proactivity/mod.rs` (follow-ups, `FollowupBook`, `Occasion`, `SpeakUp`),
`memory/store.rs` (`MemoryStore`), `orchestrator/adapter.rs` (`ModelAdapter`) and
`config.rs` (`ProactivityConfig`, `thinking`, `gpu_layers`). Code against these. If one must
change, make the smallest change and say so prominently in your report.

`MemoryStore` is cheap to clone. Never hold a lock across a model call.

## IPC contract

Commands (invoke):

| Command | Args | Returns | Owner |
|---|---|---|---|
| `send_message` | `message` | `ChatTurn` (the assistant turn) | brain |
| `stop_generation` | | `void` | brain |
| `get_history` | `limit` | `ChatTurn[]`, oldest first | brain |
| `reset_chat` | | `void` | brain |
| `get_gen_settings` / `set_gen_settings` | `settings` | `{temperature, top_p, context_window_tokens, thinking, gpu_layers: number \| null}` | brain |
| `list_facts` / `forget_fact` | / `id` | `Fact[]` / `void` | memory |
| `list_followups` / `cancel_followup` / `fire_followup_now` | / `id` / `id` | `Followup[]` / `void` / `void` | proactivity |
| `get_proactivity_settings` / `set_proactivity_settings` | / `settings` | `ProactivityConfig` / `void` | proactivity |
| `proactivity_ready` | | `void`; the UI calls it once listeners are attached, only then may messages be delivered | proactivity |

`ChatTurn = { id, role: 'user'|'assistant'|'proactive', content, created_at, stopped?: boolean }`

Events (listen):

| Event | Payload | Owner |
|---|---|---|
| `chat_delta` | `{ kind: 'reasoning'\|'content', text }` | brain |
| `chat_state` | `{ state: 'waiting_for_model'\|'thinking'\|'writing'\|'idle' }` | brain |
| `proactive_message` | `ChatTurn` | proactivity |
| `followups_changed` | none | proactivity |

`send_message` waits for a loading model (emitting `waiting_for_model`), and queues behind a
running reply. It fails with a clear message if the server is not running or exited.
Removed: `chat_token`, `scheduler_updated`, `flush_due_deferred`, `fire_deferred_now`,
`cancel_deferred`, `test_defer`.

## Working rules

- Own only your files. For anything else, make the smallest change needed and report it.
- Test behaviour through public seams with a fake model, embedder or clock. No mocks of internals.
- `export CARGO_BUILD_JOBS=8`: several builds run at once on this machine.
- `binaries/` and `models/` are gitignored. In a worktree, symlink them from
  `/home/roth/Work/proactive-agent/`, treat them as read-only, and do not commit the links.
- Never touch the real `~/.config/com.proactive.agent`, `~/.local/share/com.proactive.agent`
  or `/home/roth/Work/proactive-agent/data`. To run the app set `XDG_CONFIG_HOME` and
  `XDG_DATA_HOME` to temporary directories.
- One model server on the GPU at a time: wrap live model runs in
  `flock /tmp/proactive-agent-gpu.lock`, on ports 18100 to 18199, and stop what you start.
- Commit in small steps on your branch. Do not push, open PRs or merge.
