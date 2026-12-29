# Proactive Agent

Local, voice-enabled desktop assistant with persistent memory and proactive follow-ups. No cloud required for the core path; it uses the internet only for downloads and for what the user turned on.

## Language

### Product

**Proactive Agent**:
The local desktop assistant product: chat, memory, mic voice input (STT), spoken replies (TTS), and scheduled follow-ups on the user's machine.
_Avoid_: chatbot, copilot, cloud agent

**Personality**:
Who the agent is in tone: "Assistant" (default), "Friend", or the user's own text, with an optional name. It never changes how reminders, tools or memory work.
_Avoid_: persona mode, system prompt (that also holds the technical instructions), character

**Discussion**:
A stretch of conversation that ends with half an hour without a message.
_Avoid_: session, thread, chat (the app has one conversation)

**Note**:
What the agent wrote down about one discussion: topic, summary, and what stayed open. Different from a **fact**, which is a short lasting statement about the user.
_Avoid_: summary, journal, log

**Open topic**:
What a note says was left undecided or unfinished. Closed when a later discussion settles it, or after three weeks.
_Avoid_: task, todo, follow-up

**Daily hello**:
The message the agent writes first, at about the hour the user chose. Off by default. In Settings it is called "Write to me first, once a day". Neither a reminder nor a check-in.
_Avoid_: notification, ping, idle check-in

### Platforms

**Host OS**:
The operating system where this repo is currently being developed and primarily verified. Full out-of-box behaviour is required here first.
_Avoid_: primary OS, target OS (ambiguous with end-user machines)

**Guest OS**:
Any supported OS that is not the current Host OS. It must stay modular and compile-safe so opening the project there does not break shared core behaviour; full parity is required when that OS becomes the Host OS. Voice/STT on a Guest OS may remain not-ready — Core agent must still run.
_Avoid_: secondary OS, unsupported OS, requiring Guest STT parity in a Host-only STT iteration

**Platform module**:
The isolated, per-OS unit of code and assets for setup and runtime differences. Shared core must not depend on one OS's internals. Holds the single source of truth for that OS’s app-managed artifact definitions (names, fetch sources, destinations, verify rules) consumed by both Developer setup and the Setup Wizard.
_Avoid_: ifdefs sprinkled through shared code, platform soup, duplicated URL lists per tool

### Setup

**Setup Wizard**:
The in-app flow that installs and verifies **app-managed artifacts** (sidecars, bundled runtime libs, models, STT assets under app data dirs) and that can report missing **system prerequisites**. It is a setup/repair surface only — it does not introduce new product features or capabilities.
_Avoid_: installer (the OS package/MSI), setup script (CLI-only path), feature delivery vehicle

**App-managed artifact**:
A binary, library, model, or data tree the application downloads and places under its own writable locations (project `binaries/`/`models/` in dev, or OS app-data in release). After the Host STT `ort` cutover, this includes the ONNX Runtime shared library used by in-process STT — not a system-installed ORT.
_Avoid_: dependency (too broad), system package, system ONNX Runtime as the Host STT requirement

**System prerequisite**:
An OS- or toolchain-level requirement the app does not install (e.g. WebView/WebKit, GPU drivers; for developers Rust/Deno). The Setup Wizard detects presence/absence and may explain how to install what’s missing; it does not elevate or run a package manager for the user.
_Avoid_: dependency, sidecar

**Setup repair**:
Re-opening the Setup Wizard after a prior successful setup to re-check prerequisites and app-managed artifacts and fix what’s missing or broken, without wiping memory or unrelated config. Memory wipe stays a separate user action (the erase button in Settings), not a wizard default. Host STT soft-failures (artifacts present but engine load fails) must remain repairable here and must surface maximum Host-debuggable diagnostics for follow-up Host work.
_Avoid_: full reset (as the default wizard re-entry), first-run only, shipping features through the wizard, silent STT failure

**Developer setup**:
The CLI/dev-toolchain path (`deno task setup` and related scripts) that prepares a development machine to build and run the project. It is not the end-user product surface and may assume Deno, Rust, and other system prerequisites.
_Avoid_: Setup Wizard, installer

**Shipped app**:
The standalone Tauri binary and the services/sidecars it runs for end users. It must not require Deno or a Rust toolchain on the user’s machine.
_Avoid_: development build, deno task

### Internet

**Internet access**:
Reading links and searching the web, each with its own switch, both off until the user turns them on. Not required for anything else to work.
_Avoid_: online mode, browsing, cloud

**Read links**:
The user sends a link and the app fetches that page itself. Only links the user sent, or that a web search returned, are opened.
_Avoid_: crawling, scraping, browsing

**Web search**:
The model writes search words and the app sends them to the **search service** the user chose (Wikipedia, their own SearXNG server, or Tavily).
_Avoid_: "googling", a built-in default that sends words anywhere without the user's choice

**Web step**:
One page opened or one search made for a reply, with its outcome. Shown in the chat and stored with the turn. The text of the page is not stored.
_Avoid_: citation (it says what was opened, not what supports which sentence), log entry

**Exposed conversation**:
A conversation whose prompt contains text from the internet, directly or through an earlier answer. The agent then acts only on what the user's own message asks for.
_Avoid_: tainted, infected, unsafe mode

### Voice

**Host STT path**:
The speech-to-text integration used on the current Host OS: in-process ONNX Runtime (`ort`) loading the Parakeet TDT ONNX encoder/decoder and vocabulary as app-managed artifacts (plus the app-managed ORT shared library). Out-of-box voice input on the Host OS means this path works via Setup Wizard / Setup repair. Soft-fail keeps the Core agent up with maximum Host-debuggable diagnostics.
_Avoid_: Whisper (retired), Parakeet HTTP sidecar / `:5092` as the live path, expand–contract dual STT

**Target STT path**:
Historical name for in-process `ort` STT before Host cutover. After ADR 0001 cutover, this *is* the Host STT path — prefer “Host STT path” in new writing.
_Avoid_: treating sidecar as the end state, Python STT as the end state

**STT input contract**:
The fixed audio format the Host STT path expects before inference: mono PCM at 16 kHz. The capture path adapts raw mic audio to this contract; device format is negotiated when a capture session starts (or restarts), and each utterance is converted using that session’s rate and channel layout. Not a Setup Wizard concern.
_Avoid_: wizard sample-rate tuning, assuming the device native rate equals the STT rate, re-probing hardware on every utterance

**Core agent**:
The product’s primary capability: local chat, memory, and proactive follow-ups. It must work on the Host OS even when voice input or output is unavailable.
_Avoid_: voice app, STT-first product

**Voice**:
Speech capabilities around the Core agent. On the Host OS, **STT** (mic → text) is part of the out-of-box completion bar when that path is already proven. **TTS** (spoken replies) has two engines: **natural voices** (Supertonic 3, in process) and **simple voices** (Piper, a separate program). Voice workloads stay on CPU so GPU/VRAM remain for the chat model. On a Guest OS, missing Voice must degrade gracefully — never take down the Core agent.
_Avoid_: TTV, requiring GPU for STT/TTS
