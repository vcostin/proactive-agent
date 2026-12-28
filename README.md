# Proactive Agent

A desktop assistant that runs entirely on your computer. You type or talk to it,
it remembers what you told it, and it can come back to you later with a reminder.
No account, no API key, no cloud. The internet is only used to download its parts.

Built with Tauri 2, Rust, React, llama.cpp, Parakeet (speech to text) and Piper
(text to speech).

## What it does

- Chat with a local model of your choice.
- Voice typing and spoken replies, both on the CPU.
- Memory: earlier conversation and short facts about you, stored in SQLite.
- Reminders you ask for, and occasional check-ins you can turn off.
- Setup repair: check and restore downloaded parts without losing memory.

Linux x86_64 is the platform it is developed and verified on. Windows and macOS
are meant to compile (CI checks them) but are not verified. On Intel Macs there
is no download for the chat engine or ONNX Runtime.

## Using it

On first start the Setup Wizard downloads what is missing, showing what each part
is for and how large it is, and then offers a chat model that fits your graphics
card. You can also point it at a `.gguf` model file you already have. Downloads
can be stopped and resumed, and every file is checked against a pinned SHA-256.

Rough disk space: 1 GB for the parts, plus 5 to 17 GB for a chat model.

To erase the conversation and memories, type `RESET` in the chat and confirm.

## Building it

```bash
deno install
deno task setup        # pinned runtimes and small models into binaries/ and models/
deno task tauri dev
```

See [SETUP.md](SETUP.md) for prerequisites, packaging and troubleshooting,
[ARCHITECTURE.md](ARCHITECTURE.md) for how it works, and
[CONTEXT.md](CONTEXT.md) for the vocabulary used in code and docs.
