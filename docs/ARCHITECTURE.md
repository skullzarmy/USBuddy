# Architecture

USBuddy splits into two binaries over one Rust core (`crates/usbuddy-core`).

## Binaries

- **Installer (`usbuddy-installer-cli`, `usbuddy-installer-tui`, `usbuddy-installer-gui`):** Runs on a host machine to format/initialize a drive or folder, download engines, models, and voice packs, and stage upgrades or rollbacks.
- **Runtime (`usbuddy-runtime`):** Runs from the drive or local folder. Serves the embedded React chat UI from RAM, manages `llama-server`, exposes local HTTP/MCP/Wyoming endpoints, and exits when stopped.

`crates/usbuddy-core` owns catalog parsing, release checks, SHA256 verification, atomic writes, drive layout, license records, platform detection, GGUF header parsing, RAM-fit estimation, voice packs, and vault encryption.

## Drive layout

Each runtime version installs into its own directory under `versions/`. `current.json` points to the active version; upgrades stage side-by-side and swap the pointer atomically.

```
/USBuddy/
├── current.json                { "active": "0.1.15", "previous": "0.1.14" }
├── USBuddy.command             macOS launcher
├── USBuddy.sh                  Linux desktop launcher
├── USBuddy-HA.sh               Headless Home Assistant launcher
├── USBuddy.bat                 Windows launcher
├── versions/
│   └── 0.1.15/
│       └── bin/<os>-<arch>/    usbuddy-runtime + llama-server (+ GPU libs)
├── models/                     Shared .gguf weights and mmproj projectors
├── voice/                      Optional STT/TTS engines and packs
├── knowledge/                  Optional Kiwix .zim archives
├── catalog.json                Model catalog snapshot
└── .usbuddy/                   User state across upgrades
    ├── license-prefs.toml
    ├── runtime-prefs.toml
    ├── voice-prefs.toml
    ├── profile.toml
    ├── prompts/
    ├── chats/
    └── vault.json              Present when vault encryption is enabled
```

The chat SPA (`ui/web/dist/`) is embedded directly into `usbuddy-runtime` at compile time.

## Lifecycle

### Install
Initializes the directory tree, writes `current.json`, copies `catalog.json`, writes launcher scripts, stages `usbuddy-runtime` (local build or `--from-release --target all`), and downloads pinned `llama.cpp` binaries per target platform.

### Launch
A launcher reads `current.json` and execs `versions/<active>/bin/<os>-<arch>/usbuddy-runtime`.
- **Desktop mode (default):** binds `127.0.0.1:8765`, opens the browser, and loads `llama-server` on `127.0.0.1:8766` when you select a model.
- **Home Assistant / LAN mode (`--homeassistant --bind 0.0.0.0`):** enables Ollama (`/api/*`), System-1 (`/api/systemone`), and Wyoming STT (`:10300`) / TTS (`:10200`).

### Model load
1. Resolves the model file under `models/` and verifies SHA256 for catalog entries.
2. Parses the GGUF header (layers, attention/KV heads, embedding size, trained context).
3. Runs the RAM-fit check against available memory and KV precision (`f16`, `q8_0`, `q4_0`). Red-band loads abort with a diagnostic.
4. Spawns `llama-server` with `--jinja` (and optional `--mmproj`, `--model-draft`, `--parallel 1` in HA mode).
5. Polls `/health` every 250 ms until HTTP 200.

### Upgrade and rollback
New versions download into `versions/<new>.tmp/`, verify SHA256, rename to `versions/<new>/`, and atomically rewrite `current.json`. Models, voice packs, and `.usbuddy/` stay untouched. Rolling back swaps `active` and `previous` in `current.json`.

## Core rules

- **Catalog SHA256:** Every curated entry verifies SHA256 on download and launch. Unknown schema versions fail hard.
- **GGUF RAM check:** Red-band loads are refused based on parsed GGUF KV geometry and available memory.
- **Atomic writes:** Persistent writes under `versions/`, `current.json`, and `.usbuddy/` use temp-file + rename via `usbuddy_core::atomic`.
- **No background network:** Catalog refreshes, downloads, and update checks run only on explicit user action (or opt-in add-on setting).
- **Idle unload:** Stops `llama-server` after 5 minutes of inactivity by default (`--idle-timeout-secs 0` disables).
- **Pinned engine:** `llama-server` ships per runtime version under `versions/<ver>/` so runtime and engine evolve together.

## Stack choices

- **Browser SPA instead of Electron/Tauri/Wails:** avoids bundling Chromium or requiring system WebKitGTK on Linux.
- **`egui` for the desktop installer:** static Rust binary with minimal host UI overhead.
- **Separate `llama-server` + `.gguf` weights instead of `llamafile`:** lets you swap models or update the runtime without re-downloading multi-GB weights.
