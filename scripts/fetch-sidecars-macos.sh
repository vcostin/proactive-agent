#!/usr/bin/env bash
# Developer setup: installs the pinned runtimes and models into binaries/ and
# models/. Downloads, versions and checksums live in the Rust code
# (src-tauri/src/platform/pins.rs), shared with the Setup Wizard.
#
# Run: deno task setup   |   bash scripts/fetch-sidecars-macos.sh
# Options are passed on, e.g. --list-chat-models or --chat-model <id>.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
exec cargo run --manifest-path "$ROOT/src-tauri/Cargo.toml" --bin setup_artifacts -- "$@"
