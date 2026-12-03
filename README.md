<div align="center">

<img src="assets/icon.png" width="180" alt="USBuddy">

# USBuddy

**Your ride-or-die AI on a USB stick. Doesn't judge. Doesn't narc. Always in your back pocket.**

[Architecture](docs/ARCHITECTURE.md) ·
[Catalog spec](docs/CATALOG-SPEC.md) ·
[Editor integration](docs/EDITOR-INTEGRATION.md) ·
[Home Assistant](docs/HOME-ASSISTANT.md) ·
[Footprint](docs/FOOTPRINT.md) ·
[Verification](docs/VERIFICATION.md)

</div>

---

USBuddy is your ride or die. He lives on a USB stick in your back pocket.
He doesn't judge what you ask. He doesn't narc to a cloud provider. He
doesn't lecture you, log your keystrokes, or phone home to an ethics board.

The model, the inference engine, the chat UI, and the wrapper that ties
them together all live on the stick. Plug it into any reasonably modern
Mac, Linux, or Windows machine and you get a private, raw chat window on
`localhost`. Unplug and walk away — the host machine keeps no model, no
prompts, no chat history, no background services, no scheduled tasks.
No paper trail. No trace.

There is no telemetry, no surveillance, no auto-update phoning home, no
cloud account, no background daemon. The chat UI is a static SPA in your
default browser. The engine is `llama.cpp`. The wrapper is a single small
Rust binary. That's the entire stack.

## When to reach for it

- **Borrowed, shared, or locked-down machines** — labs, client boxes, and travel laptops where you can't (or won't) install Ollama, Docker, or a 150 MB Electron app.
- **Private local coding on any host** — flip **Developer bridge** on, point Continue, Cline, Roo Code, Zed, VS Code BYOK, or Claude Code at `127.0.0.1:8765`, unplug, and leave zero trace.
- **Air-gapped & off-grid work** — flights, field work, and offline reference (including optional `.zim` / Kiwix knowledge packs) without paying \$100+ for a closed-source USB stick.
- **Unfiltered & custom weights** — drop any `.gguf` into `models/` and go. Your stick, your rules.

## How USBuddy compares

| | USBuddy | Ollama / LM Studio / Jan | llamafile | DIY USB scripts | Commercial \$80–\$150 AI USBs |
| --- | --- | --- | --- | --- | --- |
| **Zero host footprint** | Yes (RAM-only, no daemon) | No (installed daemon / app) | Mostly (temp extracts) | Partial | Claimed (closed binary) |
| **Multi-OS single stick** | Yes (exFAT shadow tree) | No | APE binary (4 GB Win cap, AV flags) | Varies | Yes |
| **Anti-swap RAM gate** | **Refuses Red band** (GGUF KV math) | Warn / OOM | No | No | No |
| **Atomic upgrades & rollback** | Yes (`versions/` + `current.json`) | Host updater | Re-download whole binary+weights | Manual | Vendor-locked |
| **Verifiable trust root** | SHA256 on launch + SBOM + SLSA | Partial / closed (LM Studio) | Checksums | None | Closed black box |
| **On-drive encryption** | Optional Argon2id + XChaCha20 vault | Host disk | No | No | Proprietary |
| **Editor / Agent bridge** | OpenAI `/v1` + Anthropic `/v1/messages` + `/v1/systemone` + Local Privacy MCP | OpenAI / Anthropic (host daemon) | OpenAI + Anthropic | Rarely | No |
| **Local Voice & Tool Router** | Whistle + whisper.cpp + Piper + Kokoro + Needle 3 (zero Python, Wyoming TCP) | None built-in | No | DIY | No |

## Quickstart

```sh
git clone https://github.com/skullzarmy/USBuddy.git
cd USBuddy
cargo build --release --workspace
cargo run -p usbuddy-installer-gui
```

The installer GUI walks you through preparing a USB drive (or any folder) with **4 Installation Modes**:
- **Chat on the Go** — Portable desktop/laptop chat UI with optional **Whistle** local speech input.
- **Home Assistant Appliance *(Experimental)*** — Headless Raspberry Pi / Linux server stick (`USBuddy-HA.sh`) with Ollama LLM + **Needle 3** fast-path tool calling + Wyoming STT/TTS.
- **USBuddy × Mimir (Meeting Notes)** — Co-branded 100% local Fathom alternative paired with [Mimir](https://github.com/skullzarmy/Mimir) + **Whistle AI**.
- **All-in-One** — Desktop Chat + Mimir Meeting Notes + Home Assistant on a single stick.

Pick a one-click **Stick Preset** (*Pocket Essential 16 GB+*, *Developer Stick 32–64 GB*, *Field & Unfiltered Kit 64 GB+*), optionally add local voice & tool-router packs on the **`3 · Voice`** tab, then double-click `USBuddy.command` / `.bat` / `.sh` at the drive's root (or `./USBuddy-HA.sh` on a headless Pi).

CLI and TUI installers are also available (`usbuddy-installer-cli`,
`usbuddy-installer-tui`) — same Rust core, different surface.

## Requirements & drive speed

- **OS:** 64-bit macOS, Linux, or Windows.
- **RAM:** 16 GB for a 7–8B Q4 model (enable **Q8_0 KV cache** in the sidebar to unlock 16k+ coding contexts on 16 GB); 32 GB for headroom.
- **Compute:** CPU inference works everywhere; Metal / CUDA / Vulkan / ROCm are used automatically when present and surfaced live in the chat header.
- **USB drive (exFAT):** Model load time depends directly on sequential read speed:
  - **USB 2.0:** Avoid (~2–3+ min to load a 5 GB model; USBuddy warns you if it detects a slow link).
  - **USB 3.0 flash drive (~100–150 MB/s):** Works (~30–45s load).
  - **USB 3.2 Gen 2 / USB-C NVMe thumb drive (~400–1,000+ MB/s, 64 GB+):** Recommended (~5–10s load, room for multiple models); dual USB-A/USB-C drives are ideal for moving across hosts.

The first time you launch an unsigned binary on macOS or Windows you'll
need to dismiss Gatekeeper or SmartScreen. There's no Apple Developer
ID or Authenticode cert in scope; release artifacts are verified via
SHA256SUMS, a CycloneDX SBOM, and SLSA build provenance attestations
instead. See [docs/VERIFICATION.md](docs/VERIFICATION.md).

## Zero-trace & security guarantees

- **Anti-swap RAM gate:** Parses each model's real KV-cache shape from its GGUF header (scaled by `F16` / `Q8_0` / `Q4_0` KV precision) and **refuses** Red-band loads so prompts and weights never spill to host swap.
- **Optional on-drive encrypted vault:** Protect saved chats and tokens against physical stick loss with **Argon2id + XChaCha20-Poly1305** (per-file domain-separated AAD, key zeroized in RAM on lock, idle-unload, or quit). Preferences (`runtime-prefs.toml`, `license-prefs.toml`) remain plaintext and auditable.
- **Ephemeral in-RAM document drop:** Attach PDFs, Markdown, CSVs, logs, or source code directly in the chat box. Text extraction and BM25 retrieval run strictly in RAM — zero disk writes, wiped on close.
- **Hardened loopback HTTP:** Binds to `127.0.0.1` only (never `0.0.0.0`), enforces a strict `Origin` allowlist across every route, and gates `/v1/*` with a CSPRNG bearer token.
- **Yank-survivable atomic writes & cryptographic verification:** Shadow-tree `versions/{ver}/` layout with atomic `current.json` rollback; catalog models and vision `mmproj` sidecars are verified against SHA256 on download and launch.

Full design rationale, threat model, and the stacks ruled out and why
are in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Models, knowledge & chat features

USBuddy ships a curated 24-model catalog covering **Qwen 3.5** (4B / 9B with vision),
**Gemma 4** (12B & 26B-A4B MoE with vision, Apache-2.0), **Moonshot Kimi**
(`Kimi-VL-A3B-Thinking` & `Kimi-Linear-48B-A3B`, MIT), **Qwen 3 Coder 30B-A3B**,
**Devstral Small 2 24B**, **Phi-4 Mini**, **Liquid LFM 2.5 24B-A2B**,
**DeepSeek R1 distill**, **Dolphin 3.0**, **abliterated/uncensored** variants,
and **System-1 decision models** (**Laya** & **Liquid d1-omni 600M**).
Drop any `.gguf` into the drive's `models/` directory and it's
discovered as a community model. Uncensored models, custom finetunes,
specialized weights — your stick, your rules. No preachy guardrails.
Catalog schema and content profiles are in [docs/CATALOG-SPEC.md](docs/CATALOG-SPEC.md).

- **Reasoning & editing UX:** Collapsible `<think>` reasoning blocks, message edit-and-resend, response regeneration, live `tok/s` + GPU backend badge, and plaintext system-prompt presets (drop `.md` or `.toml` files into `.usbuddy/prompts/`).
- **Vision & speculative decoding:** Supports SHA256-verified `mmproj` vision sidecars and optional draft-model speculative decoding (`-md`) gated by the combined RAM-fit advisor.
- **Offline `.zim` knowledge packs:** Drop Kiwix `.zim` archives (Wikipedia Mini, WikiMed, DevDocs) into `knowledge/` at the drive root and toggle **Offline Knowledge** in the chat bar for grounded, air-gapped answers with zero vector DB overhead.

## Use it from your editor (OpenAI, Anthropic & Local Privacy MCP)

Turn on **Developer bridge** in the chat UI sidebar and the runtime
serves both **OpenAI-compatible (`/v1/chat/completions`, `/v1/completions`, `/v1/models`)**
and **Anthropic-compatible (`/v1/messages`)** endpoints on loopback. Point
Continue, Cline, Roo Code, Zed, VS Code BYOK, Aider, or **Claude Code**
at it and your coding assistant thinks with the model on the stick —
nothing leaves the host, and nothing gets fed into corporate cloud
training sets.

Off by default, bearer-token gated, `127.0.0.1` only. It starts and
swaps models on demand under the same RAM-fit gate as the chat UI.

Cursor's base-URL override routes through Cursor's servers and can't
reach loopback — run Continue or Cline inside Cursor instead. Per-editor
setup, plus the autocomplete and VS Code extension plans, is in
[docs/EDITOR-INTEGRATION.md](docs/EDITOR-INTEGRATION.md).

### Local Privacy MCP Server

Want to keep using a cloud agent (Claude Code, Copilot, etc.) while
keeping sensitive payloads strictly on your machine? Run USBuddy as a
stdio MCP server:

```sh
usbuddy-runtime mcp --drive /Volumes/USBuddy
```

It exposes `summarize_locally`, `redact_locally`, and `classify_locally`
backed by the offline model on the stick under the same RAM-fit gate —
sensitive bytes never leave the host.

### Browser Side Panel Companion (Opt-In)

Want to chat privately about the webpage you're looking at or draft replies
locally? Load [extensions/browser/](extensions/browser/README.md) as an
unpacked Manifest V3 extension in Chrome, Edge, Brave, or Arc. It uses
`activeTab` only (zero background tracking), talks strictly to your
token-gated `127.0.0.1:8765/v1` bridge, and supports one-click **Read current
tab** + human-in-the-loop **Insert into focused box**.

### Local Voice (STT & TTS) & Speech Input

USBuddy bundles SHA256-verified, zero-Python local voice engines straight into the USB shadow tree — selectable on the **`3 · Voice`** installer page (and via `usbuddy-installer-cli voice`):

- **Speech-to-Text (STT):** **Whistle** (Cactus Compute `4.2.2`, 16.9 MB CPU-native via `libcactus` with dynamic keyword biasing), **whisper.cpp** (`tiny.en`, `base.en`, `small.en`, `large-v3-turbo-q5_0`), and **sherpa-onnx** (**Moonshine Tiny**, **SenseVoice Multilingual**).
- **Text-to-Speech (TTS):** **Piper** neural ONNX voices (`Lessac`, `Amy`, `Alba`) and **Kokoro** (`11` English / `53` multilingual voices via `sherpa-onnx`).
- **Chat UI Microphone Input:** When any STT engine + model is installed, the chat composer automatically shows a local **Microphone button** (records 16 kHz WAV in-browser → `POST /api/voice/transcribe`, zero cloud calls). OpenAI-compatible `POST /v1/audio/transcriptions` and `POST /v1/audio/speech` are also available on the authenticated bridge.

### USBuddy × Mimir — 100% Local Meeting Notes

Pair USBuddy with **[Mimir](https://github.com/skullzarmy/Mimir)** (covert dual-channel local mic + system audio transcription powered by **Whistle AI**, zero telemetry) for a completely offline, zero-cloud alternative to Fathom:

- Choose **USBuddy × Mimir (Meeting Notes)** in the installer.
- Record calls locally with Mimir (`mimir start --tail`), select the built-in **Mimir Meeting Notes** persona in USBuddy Chat, and drop your transcript into RAM to generate structured summaries, key decisions, and action items offline.

### Home Assistant Local AI & Voice Appliance *(Experimental)*

> **Experimental:** Headless Home Assistant mode, Wyoming voice servers, Needle 3 fast-path routing, System-1 decisions, and the HA companion integration are marked **Experimental** (`HA_EXPERIMENTAL = true`) while undergoing live Raspberry Pi / HAOS testing.

Plug your USBuddy stick into a **Raspberry Pi**, **Home Assistant Green/Yellow**, or **Linux server** and launch `./USBuddy-HA.sh` (or install the included [Home Assistant OS Add-on](integrations/homeassistant/usbuddy/config.yaml)):

- **Native Ollama API (`:8765`):** Works directly with Home Assistant's built-in Ollama integration — zero HACS required for Assist.
- **Hybrid Needle 3 Fast-Path + Chat LLM Loop:** Install **Needle 3** (`needle3.cact`, 35 MB on the same `libcactus` engine as Whistle) for ~30 ms CPU grammar-constrained smart-home tool calls with calibrated confidence gating. Off-topic prompts and Turn-2 spoken replies seamlessly loop into `llama-server` (or return instant fast confirmations on 2–4 GB Pis with zero gigabyte LLM loaded).
- **Pure-Rust Wyoming Voice (`:10300` STT / `:10200` TTS):** Connects directly to Home Assistant's built-in **Wyoming Protocol** integration for Whistle / Whisper / Moonshine STT and Piper / Kokoro TTS.
- **Open-Weight System-1 Decisions (`/api/systemone` & `/v1/systemone`):** Run **Laya** (`laya-q8_0`, Apache-2.0 open-weight Jev alternative) and **Liquid d1-omni 600M** (`liquid-d1-omni-600m-q8_0`, text + image + audio) natively on `llama-server` for single-pass calibrated `Choice` / `Score` / `Noul` decisions.
- **Optional Companion HA Integration ([custom_components/usbuddy/](integrations/homeassistant/custom_components/usbuddy/)):** Adds GUI Config Flow plus native HA automation actions: **`usbuddy.decide`** (System-1 decisions with live `camera_entity` snapshots, e.g. doorbell package checks) and **`usbuddy.sync_keywords`** (auto-syncs all your HA area & entity names into Whistle's keyword biasing list).

Full setup guide: [docs/HOME-ASSISTANT.md](docs/HOME-ASSISTANT.md).

## Status

Pre-release. Build from source; tagged releases will appear on the
[Releases page](https://github.com/skullzarmy/USBuddy/releases) when
ready.

## Development

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npm --prefix ui/web run lint && npm --prefix ui/web run test
```

Project conventions and workspace layout are in
[CLAUDE.md](CLAUDE.md). The web UI under `ui/web/` is a React + Vite SPA
whose built bundle (`ui/web/dist/`, committed) is embedded into the
runtime binary via `include_str!` — `cargo build` already bundles it.
After changing UI sources, run `npm --prefix ui/web run build` to
regenerate the bundle.

## License

[Apache-2.0](LICENSE). See [NOTICE](NOTICE) for upstream attribution.
