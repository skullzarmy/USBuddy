<div align="center">

<img src="assets/icon.png" width="160" alt="USBuddy">

# USBuddy

**Local AI on a USB stick.**

[Website](https://skullzarmy.github.io/USBuddy/) ·
[Getting Started](docs/GETTING-STARTED.md) ·
[Chat](docs/CHAT-ON-THE-GO.md) ·
[Home Assistant](docs/HOME-ASSISTANT.md) ·
[Editor & MCP](docs/EDITOR-INTEGRATION.md) ·
[Mimir Meetings](docs/MIMIR-MEETINGS.md)

</div>

---

Engine, model weights, local voice, and chat UI on one exFAT drive. Plug it into macOS, Linux, or Windows, run on `127.0.0.1:8765`, and unplug with no daemon or chat history left on the host.

Single Rust binary (`usbuddy-runtime`), embedded web UI served from RAM, `llama-server` lifecycle management, and GGUF-based RAM checks before load.

## Workflows

### Chat on the Go
Browser chat, vision, in-RAM PDF/code attachments, offline Kiwix `.zim` packs, local mic dictation, and optional Argon2id + XChaCha20-Poly1305 vault encryption. Drop any `.gguf` into `models/`.

[Chat guide](docs/CHAT-ON-THE-GO.md)

### Home Assistant *(Experimental)*
- **Voice Host (STT + TTS):** Pure-Rust Wyoming STT (`:10300`) and TTS (`:10200`) on HAOS (Pi 4/5, HA Green, Mini PC) or any LAN Linux box, paired with HA's 50 ms built-in Assist.
- **LLM + Voice LAN Server:** Native Ollama API (`:8765`), Wyoming voice, and System-1 automation decisions (`Laya`, `Liquid d1-omni`) on a discrete GPU Linux box (8+ GB VRAM) or Apple Silicon Mac (16+ GB).

[![Add USBuddy Add-on Repository to Home Assistant](https://my.home-assistant.io/badges/supervisor_add_addon_repository.svg)](https://my.home-assistant.io/redirect/supervisor_add_addon_repository/?repository_url=https%3A%2F%2Fgithub.com%2Fskullzarmy%2FUSBuddy)

[Home Assistant guide](docs/HOME-ASSISTANT.md)

### Coding Assistants & Privacy MCP
Token-gated OpenAI (`/v1`) and Anthropic (`/v1/messages`) endpoints on `127.0.0.1:8765` for Continue, Cline, Roo Code, Zed, VS Code BYOK, Aider, and Claude Code. Stdio MCP (`usbuddy-runtime mcp --drive /Volumes/USBUDDY`) exposes `summarize_locally`, `redact_locally`, and `classify_locally`. Browser side panel in [extensions/browser/](extensions/browser/README.md).

[Editor & MCP guide](docs/EDITOR-INTEGRATION.md)

### Offline Meeting Notes (Mimir)
Built-in [Mimir](https://github.com/skullzarmy/Mimir) MCP client (`127.0.0.1:7331/mcp` or `mimir mcp`). Record calls locally, pull live transcripts into RAM, summarize with your local model, and write action items back to Mimir.

[Mimir guide](docs/MIMIR-MEETINGS.md)

## Quickstart

Download a release from [GitHub Releases](https://github.com/skullzarmy/USBuddy/releases), or build from source:

```sh
git clone https://github.com/skullzarmy/USBuddy.git
cd USBuddy
cargo build --release --workspace
./target/release/usbuddy-installer-gui
```

CLI (`usbuddy-installer-cli`) and terminal UI (`usbuddy-installer-tui`) use the same core. See [Getting Started](docs/GETTING-STARTED.md).

## Comparison

| Capability | USBuddy | Ollama / LM Studio / Jan | llamafile | Commercial AI sticks |
| --- | --- | --- | --- | --- |
| Zero host install | Yes | No | Partial | Claimed (closed) |
| Multi-OS exFAT stick | Yes | No | 4 GB Win cap | Yes |
| Anti-swap RAM gate | GGUF KV math | Warns or OOMs | No | No |
| Atomic upgrades & rollback | `versions/` + `current.json` | Host updater | Full re-download | Vendor-locked |
| Verification | SHA256 + SBOM + SLSA | Partial / closed | Checksums | Closed |
| On-drive encryption | Argon2id + XChaCha20 | Host disk | No | Proprietary |
| Agent protocols | OpenAI, Anthropic, System-1, MCP | OpenAI / Anthropic | OpenAI / Anthropic | No |
| Local voice & HA | Whistle, Whisper, Piper, Kokoro, Wyoming | None | No | No |

## Reference

- [Architecture](docs/ARCHITECTURE.md)
- [Host Footprint](docs/FOOTPRINT.md)
- [Verification](docs/VERIFICATION.md)
- [Catalog Spec](docs/CATALOG-SPEC.md) (28 models in [official.catalog.json](fixtures/catalog/official.catalog.json))
- [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Code of Conduct](CODE_OF_CONDUCT.md)
