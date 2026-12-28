# Setup guide (developers)

## Prerequisites

- Rust (current stable) and Deno 2. npm also works for the JavaScript tasks.
- [Tauri's system packages](https://tauri.app/start/prerequisites/). For Arch:
  `webkit2gtk-4.1 base-devel librsvg libayatana-appindicator alsa-lib`.
  The Debian/Ubuntu list is in [.github/workflows/ci.yml](.github/workflows/ci.yml).
- A Vulkan driver to run the chat model on the GPU. Without one it runs on the CPU.

## Install the runtimes

```bash
deno install
deno task setup
```

This builds and runs `setup_artifacts`, which uses the same pinned versions,
checksums and installer as the in-app Setup Wizard. It installs llama.cpp, Piper,
ONNX Runtime, the embedding model, the Parakeet speech model and the default
voice. Run it again after pulling: only missing or outdated parts are downloaded.

Chat models are large and are not downloaded unless you ask:

```bash
bash scripts/fetch-sidecars-linux.sh --list-chat-models
bash scripts/fetch-sidecars-linux.sh --chat-model <id>
```

`--binaries-dir` and `--models-dir` install somewhere else.

## Run, test, package

```bash
deno task tauri dev
cd src-tauri && cargo test
deno test -A src/
deno task tauri build      # packages under src-tauri/target/release/bundle/
```

On Linux this builds a `.deb` and an `.rpm`. For an AppImage run
`NO_STRIP=true deno task tauri build --bundles appimage`: without `NO_STRIP`,
linuxdeploy fails on distributions with newer system libraries (Arch, for one).

Packages contain the app only. An installed app downloads its parts through the
Setup Wizard into its data directory.

## Where files live

| | Development build | Release build (Linux) |
|--|--|--|
| Runtimes, speech model | `binaries/` | `$XDG_DATA_HOME/com.proactive.agent/binaries/` |
| Chat, embedding, voice models | `models/` | `$XDG_DATA_HOME/com.proactive.agent/models/` |
| Memory database | `data/memory/memory.sqlite3` | `$XDG_DATA_HOME/com.proactive.agent/memory/memory.sqlite3` |
| Settings | `$XDG_CONFIG_HOME/com.proactive.agent/config.json` | same |

`XDG_DATA_HOME` defaults to `~/.local/share` and `XDG_CONFIG_HOME` to `~/.config`.
To try the app without touching your real settings, set both to temporary
directories.

Deleting `config.json` resets the settings.

## Changing a pinned version

Edit `src-tauri/src/platform/pins.rs` (runtimes, speech, embedding, voices) or
`src-tauri/src/setup/chat_model_list.rs` (chat models). Change the version, URL,
SHA-256 and size together. Setup repair then offers the update.

## Troubleshooting

- **The chat engine can't start.** Open Setup repair. To see the error directly,
  run `binaries/llama/llama-server-x86_64-unknown-linux-gnu --version`.
- **Replies are very slow.** Check that a Vulkan driver is installed and that the
  model fits in your graphics memory.
- **Voice typing is off after downloading it.** The Debug tab's event log says why
  the speech engine could not be loaded (`[STT]`).
