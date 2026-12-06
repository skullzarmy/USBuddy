# Contributing to USBuddy

USBuddy is built around a strict split between two programs that share one Rust core (`usbuddy-core`):

- **The installer** (`usbuddy-installer-cli`, `usbuddy-installer-tui`, `usbuddy-installer-gui`) runs online on a host machine to prepare or update a drive.
- **The runtime** (`usbuddy-runtime`) runs ephemerally from the USB drive on any host, stays offline by default, and leaves no persistent footprint on the host.

Read [README.md](README.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) before making structural changes. Load-bearing design decisions like the exFAT shadow-tree layout, yank-safe atomic writes, anti-swap RAM gate, and zero-auto-update posture are intentional and should not be quietly relaxed.

## Repository layout

| Path | Responsibility |
| --- | --- |
| `crates/usbuddy-core` | Single source of truth for catalog parsing, drive layout, SHA256 hashing, atomic writes, GGUF RAM-fit math, license tracking, parallel downloads, engine installs, voice packs, and platform detection. |
| `crates/usbuddy-installer-cli` | Scriptable CLI covering every provisioning and maintenance command. |
| `crates/usbuddy-installer-tui` | `ratatui` terminal UI over `usbuddy-core`. |
| `crates/usbuddy-installer-gui` | `eframe`/`egui` desktop installer (Guided Mode and Advanced Mode) over `usbuddy-core`. |
| `crates/usbuddy-runtime` | Localhost `axum` server that supervises `llama-server`, serves the embedded chat SPA, exposes OpenAI/Anthropic/Ollama/System-1 APIs, runs stdio MCP, and hosts pure-Rust Wyoming STT/TTS servers. |
| `ui/web` | React + TypeScript + Vite + Tailwind chat UI. Compiles into `ui/web/dist/` with fixed filenames and embeds directly into `usbuddy-runtime` via `include_str!`. |
| `site` | Independent VitePress documentation site for GitHub Pages. Pulls canonical `docs/*.md`, root community docs, and model/voice catalogs at build time so nothing drifts and Rust builds stay unaffected. |
| `xtask` | Maintainer utilities (`catalog-fetch` for regenerating the catalog from `seed.toml`, `version-check` for release gating). |
| `usbuddy-addon` + `repository.yaml` | Home Assistant Supervisor add-on repository definition and add-on container files. |
| `custom_components/usbuddy` + `hacs.json` | Optional companion Home Assistant integration (1-click HACS installable and auto-installed by `usbuddy-addon`). |
| `extensions/browser` | Opt-in unpacked Manifest V3 browser side panel extension. |
| `docs` | Canonical Markdown user and technical guides. |

Put new business logic in `crates/usbuddy-core` first, then expose it cleanly across the installer surfaces and runtime as needed. Avoid duplicating core logic in the CLI, TUI, or GUI crates.

## Local development setup

You need a current Rust toolchain (edition 2024) and Node.js 22+ (for `ui/web` and `site`). You do **not** need a physical USB stick; any scratch directory works as a drive.

```sh
# Build the Rust workspace
cargo build --release --workspace

# Provision a scratch directory as a test drive
DRIVE=/tmp/usbuddy-dev
cargo run -p usbuddy-installer-cli -- drive init "$DRIVE" 0.1.15
cp fixtures/catalog/official.catalog.json "$DRIVE/catalog.json"
cargo run -p usbuddy-installer-cli -- engine install "$DRIVE" --target host
cargo run -p usbuddy-installer-cli -- install-runtime "$DRIVE"
cargo run -p usbuddy-installer-cli -- model download "$DRIVE" qwen2.5-7b-instruct-q4_k_m

# Launch the runtime against the scratch drive
cargo run -p usbuddy-runtime -- serve --drive "$DRIVE" --open-browser
```

Note that the `launch-*.sh/.command/.bat` scripts at the repo root are templates copied onto provisioned USB drives, not local dev entry points.

### Working on the embedded chat UI (`ui/web`)

```sh
npm --prefix ui/web install
npm --prefix ui/web run dev     # Vite dev server proxying /api to 127.0.0.1:8765
npm --prefix ui/web run lint    # tsc --noEmit
npm --prefix ui/web run test    # vitest
npm --prefix ui/web run build   # regenerates ui/web/dist/
```

`ui/web/dist/` is committed to git so a plain `cargo build` always embeds a working SPA without requiring Node. Whenever you modify files under `ui/web/src/`, run `npm --prefix ui/web run build` and commit the updated `ui/web/dist/` output in the same pull request.

### Working on docs and the GitHub Pages site (`site`)

Edit documentation in its canonical location:
- User and technical guides live in `docs/*.md`.
- Community and governance docs live at the repository root (`README.md`, `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`).
- Model and voice tables are generated automatically from `fixtures/catalog/official.catalog.json` and `crates/usbuddy-core/src/voice.rs`.

Never hand-edit generated files under `site/src/docs/` or `site/src/.generated/` (they are gitignored and overwritten on every build). To preview or build the site locally:

```sh
npm --prefix site install
npm --prefix site run dev
npm --prefix site run build
```

## Engineering invariants

Changes that break any of the following rules will be asked for revision:

1. **Yank-safe atomic drive writes.** Every persistent write to the USB drive (updates to `versions/`, `current.json`, `.usbuddy/` config) must go through `usbuddy_core::atomic` (write to temp file/tree, verify, atomic rename).
2. **RAM-only runtime sessions.** Never write temporary state, caches, or logs to the host disk or back to the USB drive during normal chat execution (explicit user-initiated vault saves are the sole exception).
3. **Catalog as trust root.** Curated catalog entries require SHA256 hashes verified both on download and on launch. `usbuddy.catalog/v1` schema mismatches must fail hard rather than silently falling back.
4. **Anti-swap RAM gate.** `usbuddy_core::ram` classifies models into Green, Yellow, and Red bands from GGUF header metadata and KV cache settings. Red-band loads must be refused to prevent swap leaks onto host storage.
5. **No phone-home or background updaters.** Every network request (catalog refresh, engine download, model download, update check) must be explicitly triggered by the user.
6. **Zero heavy desktop UI runtimes.** Do not introduce Electron, Tauri, WebView, GTK, WebKit, or Qt dependencies. The runtime UI is a static SPA in the user's browser; the desktop installer uses `egui`.
7. **Paired engine and runtime versions.** `llama-server` binaries live inside `versions/{ver}/` alongside `usbuddy-runtime` and are tested as a single versioned unit.

## Updating the model and voice catalogs

- **LLMs:** Edit `fixtures/catalog/seed.toml`, then run `cargo run -p xtask -- catalog-fetch` (pass `HF_TOKEN=...` when updating gated entries). The tool inspects Hugging Face LFS pointers for exact byte size and SHA256 without downloading weights, and writes `fixtures/catalog/official.catalog.json`.
- **Voice and tool packs:** Edit the curated definitions in `crates/usbuddy-core/src/voice.rs` and run `cargo test -p usbuddy-core voice` to validate hashes and unique IDs.

## Validation before opening a pull request

GitHub Actions `ci.yml` is manual `workflow_dispatch` to conserve Actions minutes, so local validation is the primary quality gate. Run the checks that match your changes before pushing:

```sh
# Rust changes
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Embedded chat UI changes
npm --prefix ui/web run lint
npm --prefix ui/web run test
npm --prefix ui/web run build

# Docs or site changes
npm --prefix site run build
```

### Version bumps and releases

If your PR changes runtime behavior or drive layout, bump `[workspace.package] version` in the root `Cargo.toml` and `version` in `usbuddy-addon/config.yaml` in lockstep in the same commit. Because drives key binaries under `versions/{ver}/` and flip `current.json`, reusing an already-released version overwrites the active tree instead of staging a rollback-safe upgrade.

Verify locally with:

```sh
cargo run -p xtask -- version-check
```

## Branching, commits, and pull requests

- Branch from `main` using a descriptive name (`feat/...`, `fix/...`, `docs/...`, `refactor/...`).
- Use [Conventional Commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `chore:`) with clear, concise subjects.
- Keep pull requests focused on one logical change. Include before/after screenshots or logs for UI, installer, or Home Assistant changes.
- By submitting a contribution, you agree that your work will be licensed under the repository's [Apache-2.0 License](LICENSE).

## Community standards and security

- All participants are expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md).
- For security vulnerabilities, do not open a public issue. Follow the private reporting process in [SECURITY.md](SECURITY.md).
