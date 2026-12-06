<div align="center">

<img src="assets/icon.png" width="160" alt="USBuddy">

# USBuddy

**Portable local AI on a USB stick.**

[Documentation Site](https://skullzarmy.github.io/USBuddy/) ·
[Getting Started](docs/GETTING-STARTED.md) ·
[Chat on the Go](docs/CHAT-ON-THE-GO.md) ·
[Home Assistant](docs/HOME-ASSISTANT.md) ·
[Editor & MCP](docs/EDITOR-INTEGRATION.md) ·
[Mimir Meetings](docs/MIMIR-MEETINGS.md)

</div>

---

USBuddy puts the inference engine, model weights, local voice tools, and chat interface onto a single exFAT USB drive. Plug it into a Mac, Linux, or Windows machine and launch a private local server on `127.0.0.1:8765`. Pull the stick when you finish and the host keeps neither a background daemon nor your conversation history.

The stack stays small on purpose. A single Rust binary (`usbuddy-runtime`) serves an embedded web UI from memory, manages `llama-server`, and enforces an anti-swap RAM gate read straight from each model's GGUF header.

## Choose what you are building

USBuddy supports four distinct workflows from the same drive layout. The graphical installer opens with a recipe-driven **Guided Mode** that shows required versus optional parts and model trade-offs for your hardware, plus an **Advanced Mode** for full manual control.

### Portable Chat on the Go
Carry private chat, vision, in-RAM document drop, offline Kiwix `.zim` knowledge packs, and local microphone dictation between borrowed laptops or air-gapped workstations. Optional `Argon2id` + `XChaCha20-Poly1305` vault encryption protects saved chats if you lose the physical stick. Drop any community `.gguf` file into `models/` to run custom or unfiltered weights.

Read the guide: [docs/CHAT-ON-THE-GO.md](docs/CHAT-ON-THE-GO.md)

### Home Assistant Voice & AI Backend *(Experimental)*
USBuddy supports two clear Home Assistant setups:
- **Local Voice Host (STT + TTS only):** Run pure-Rust Wyoming STT (`:10300`, Whistle / Whisper / Moonshine) and TTS (`:10200`, Piper / Kokoro) with zero Python containers directly inside the HAOS add-on (even on a Raspberry Pi 4/5 or HA Green) or on an old CPU-only LAN server, paired with Home Assistant's built-in 50 ms Assist engine.
- **Full Local LLM + Voice LAN Server (GPU or Apple Silicon):** Run Ollama-compatible Assist LLMs (`:8765`) plus Wyoming voice and System-1 automation decisions (`Laya`, `Liquid d1-omni 600M`) on a Linux box with a discrete GPU (NVIDIA CUDA / AMD ROCm, 8+ GB VRAM) or an Apple Silicon Mac on your LAN. CPU-only LLM inference is warned against (15-60s+ per turn on Assist) but never blocked if you want to try it anyway.

[![Open your Home Assistant instance and show the add add-on repository dialog with a pre-filled URL.](https://my.home-assistant.io/badges/supervisor_add_addon_repository.svg)](https://my.home-assistant.io/redirect/supervisor_add_addon_repository/?repository_url=https%3A%2F%2Fgithub.com%2Fskullzarmy%2FUSBuddy)

Read the guide: [docs/HOME-ASSISTANT.md](docs/HOME-ASSISTANT.md)

### Coding Assistants & Local Privacy MCP
Enable **Developer bridge** in the sidebar to serve token-gated OpenAI (`/v1/*`) and Anthropic (`/v1/messages`) endpoints on loopback for Continue, Cline, Roo Code, Zed, VS Code BYOK, Aider, or Claude Code. Prefer to keep a cloud coding agent while keeping sensitive payloads local? Run `usbuddy-runtime mcp --drive /Volumes/USBUDDY` to expose `summarize_locally`, `redact_locally`, and `classify_locally` over stdio MCP. An opt-in Manifest V3 browser side panel lives in [extensions/browser/](extensions/browser/README.md).

Read the guide: [docs/EDITOR-INTEGRATION.md](docs/EDITOR-INTEGRATION.md)

### Offline Meeting Notes (USBuddy x Mimir)
USBuddy Chat has a built-in **Mimir MCP client** that connects directly to [Mimir](https://github.com/skullzarmy/Mimir) over local loopback HTTP (`127.0.0.1:7331/mcp`) or stdio (`mimir mcp`). Start or stop local Whistle AI call recordings, search transcripts, pull live or completed calls straight into RAM, run 1-click local summaries, and write summaries back into Mimir (`save_summary`) directly from USBuddy's own chat UI.

Read the guide: [docs/MIMIR-MEETINGS.md](docs/MIMIR-MEETINGS.md)

## Quickstart

Build the workspace and run the graphical installer:

```sh
git clone https://github.com/skullzarmy/USBuddy.git
cd USBuddy
cargo build --release --workspace
./target/release/usbuddy-installer-gui
```

Pick your goal, target hardware, and USB drive in **Guided Mode**, review the recipe, and click **Install Everything in Recipe**. The installer probes your drive's sustained write speed to pick safe parallel download concurrency (`1` stream on USB 2.0/HDDs, up to `4` on fast NVMe sticks) and monitors for accidental unmount or pull mid-transfer.

Prefer a terminal? `usbuddy-installer-cli` and `usbuddy-installer-tui` share the exact same Rust core. Full drive speed tables and setup steps live in [docs/GETTING-STARTED.md](docs/GETTING-STARTED.md).

## How USBuddy compares

| Capability | USBuddy | Ollama / LM Studio / Jan | llamafile | Commercial AI USB sticks |
| --- | --- | --- | --- | --- |
| Zero host installation | Yes (RAM-only runtime) | No (installed app/daemon) | Partial (temp extraction) | Claimed (closed binary) |
| Single multi-OS stick | Yes (exFAT shadow tree) | No | APE binary (4 GB Win cap) | Yes |
| Anti-swap RAM gate | Refuses Red-band loads via GGUF KV math | Warns or OOMs | No | No |
| Atomic upgrades & rollback | `versions/` + `current.json` | Host updater | Full re-download | Vendor-locked |
| Supply-chain verification | SHA256 on launch + SBOM + SLSA | Partial / closed | Checksums | Closed black box |
| On-drive chat encryption | Optional Argon2id + XChaCha20 vault | Host disk | No | Proprietary |
| Editor & agent protocols | OpenAI `/v1`, Anthropic `/v1/messages`, `/v1/systemone`, stdio MCP | OpenAI / Anthropic | OpenAI / Anthropic | No |
| Local voice & HA stack | Whistle, whisper.cpp, Piper, Kokoro, Needle 3, Wyoming TCP | None built-in | No | No |

## Technical documentation

- [Architecture](docs/ARCHITECTURE.md): two-executable split, shadow-tree upgrades, threat model, and rejected stacks.
- [Host Footprint](docs/FOOTPRINT.md): exact persistence boundaries and what the host OS still records.
- [Verification](docs/VERIFICATION.md): SHA256SUMS, CycloneDX SBOMs, and SLSA provenance verification for unsigned releases.
- [Catalog Specification](docs/CATALOG-SPEC.md): `usbuddy.catalog/v1` schema, content profiles, and `mmproj` sidecars (28 curated models in [fixtures/catalog/official.catalog.json](fixtures/catalog/official.catalog.json)).

## Contributing & security

Contributions are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) for the workspace layout, scratch-drive development loop, engineering invariants, commit conventions, and pre-PR validation commands.

- **Security issues:** Follow the private reporting process in [SECURITY.md](SECURITY.md) rather than opening a public issue.
- **Community standards:** Participation is governed by the [Code of Conduct](CODE_OF_CONDUCT.md).

## License

[Apache-2.0](LICENSE). See [NOTICE](NOTICE) for upstream attributions.
