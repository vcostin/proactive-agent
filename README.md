# Proactive Agent

A desktop assistant that runs entirely on your computer. You type or talk to it,
it remembers what you told it, and it comes back to you later: with a reminder you
asked for, or to ask how your interview went. No account, no API key, no cloud. The
internet is only used to download its parts, and, if you turn it on, to read the links you
send and to search the web.

Built with Tauri 2, Rust, React, llama.cpp, Parakeet (speech to text) and Piper
(text to speech).

## What it does

- **Chats** with a local model of your choice and answers in the language you write in.
- **Reminds you.** "Remind me tomorrow at 9 to call the bank." Reminders are kept when
  the app is closed; one that came due meanwhile is delivered at the next start.
- **Checks in.** Mention an interview, a trip or an exam, and it asks afterwards how it
  went. Tell it not to, and it will not. Check-ins respect quiet hours and a daily
  limit, and can be turned off.
- **Remembers.** Short facts about you are learned from the conversation while you
  pause. You can read them in Settings, make it forget one, or erase everything.
- **Looks things up**, if you turn it on. Send a link and talk about the page, or ask about
  something recent. The chat shows every page it opened and every search it made.
- **Listens and speaks**, if you want. Speech runs on the processor, so the graphics
  card is free for the model. The voices are English.
- **Repairs itself.** "Check setup" finds missing or outdated parts and downloads them
  again, without touching your memory.

## Requirements

| | |
|--|--|
| System | Linux x86_64. Windows and macOS are only checked to compile, never tried. On Intel Macs there is no download for the chat engine or ONNX Runtime. |
| Graphics card | Optional, with a Vulkan driver. Without one, use the smallest model. |
| Disk | 1 GB for the parts, plus the chat model. |

## Choosing a model

Setup lists these and recommends one that fits your graphics card. You can change it
later in **Models**, or use any `.gguf` file you already have.

| Model | Size | For |
|--|--|--|
| Gemma 4 E4B | 5.2 GB | Almost any computer |
| **Gemma 4 12B** | 7.0 GB | Graphics cards with about 12 GB of memory. The one this app is tested with. |
| Qwen 3.8 27B (compact) | 10.9 GB | 16 GB cards. Knows more, answers more slowly. |
| Qwen 3.8 27B | 16.6 GB | Cards with 24 GB or more |

## Getting started

There are no ready-made packages to download yet, so build it. You need Rust, Deno 2
and [Tauri's system packages](https://tauri.app/start/prerequisites/).

```bash
git clone https://github.com/vcostin/proactive-agent
cd proactive-agent
deno install
deno task setup        # downloads the runtimes and small models
deno task tauri dev    # the app then offers a chat model
```

Downloads can be stopped and resumed, and every file is checked against a pinned
SHA-256.

**Coming from a version before December 2026?** Run `deno task setup` again: the
runtimes were replaced. Memory moved from LanceDB to SQLite and does not come over by
itself; the old folders are left as they are. Your settings are kept.

## Reading links and searching the web

Both are off. Turn them on in **Settings → Internet**:

- **Read links I paste.** The app fetches the page, like a browser would, and nobody else is
  involved. PDF files, pages that need a login and pages built by scripts cannot be read;
  copy the text into the chat instead.
- **Search the web.** The assistant writes the search words, and they go to the service you
  choose. The app then opens the first two pages found, to answer from what they say. "Try
  the search" checks that it works.

  | Service | Needs | |
  |--|--|--|
  | Wikipedia | Nothing | Facts about the world, not news |
  | [SearXNG](https://docs.searxng.org/) | A server of your own | Asks many search engines. Its `settings.yml` must list `json` under `search: formats:` |
  | [Tavily](https://www.tavily.com/) | A key from an account there | Sees every search. The key is kept in the settings file on your computer |

What you should know:

- The app never puts your facts or messages into a search, and tells the model not to. The
  model still writes the words, so look at them: they are shown in the chat.
- Pages can contain text meant to trick an assistant. The app does not let a page set or
  cancel reminders or save facts. An answer can still repeat something wrong that a page
  says.
- Addresses in your own network, such as your router, are never opened.
- Pages need room. If answers about long articles are poor, set the context size to 16,384
  tokens under **Settings → Replies**.

## Good to know

- Reminders are only delivered while the app runs. Leave "Keep running in the
  background" on, and closing the window only hides it.
- Newly learned facts appear about a minute and a half after you stop chatting.
- It is a small model: it can get things wrong, or miss that something you told it
  matters now. Do not rely on it for your health or safety.

## Development

```bash
deno test -A src/                  # front end
cd src-tauri && cargo test         # back end
```

`cargo run --example chat_eval` measures how well a chat model handles reminders,
check-ins, languages and memory. Run it when you change a prompt or a model.

- [SETUP.md](SETUP.md): prerequisites, packaging, where files live, troubleshooting
- [ARCHITECTURE.md](ARCHITECTURE.md): how it works, and why
- [CONTEXT.md](CONTEXT.md): the vocabulary used in code and docs
- [CONTRIBUTING.md](CONTRIBUTING.md) and [ROADMAP.md](ROADMAP.md)
