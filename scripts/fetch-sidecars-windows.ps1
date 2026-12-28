# Developer setup: installs the pinned runtimes and models into binaries\ and
# models\. Downloads, versions and checksums live in the Rust code
# (src-tauri\src\platform\pins.rs), shared with the Setup Wizard.
#
# Run: deno task setup   |   pwsh -File scripts\fetch-sidecars-windows.ps1
$ErrorActionPreference = "Stop"
$Root = Split-Path $PSScriptRoot -Parent
cargo run --manifest-path (Join-Path $Root "src-tauri\Cargo.toml") --bin setup_artifacts -- @args
exit $LASTEXITCODE
