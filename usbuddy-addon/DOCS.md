# USBuddy Local AI

Pure-Rust Wyoming STT/TTS voice host (and optional Ollama LLM server) running off a mounted USBuddy drive inside Home Assistant OS.

- **Voice Host (STT + TTS):** Runs Whistle/Whisper (`:10300`) and Piper/Kokoro (`:10200`) on Pi 4/5, HA Green, or x86-64 Mini PCs with HA's 50 ms built-in Assist.
- **LLM + Voice:** For fast local LLM Assist (1-3s), run USBuddy on a discrete GPU Linux box (`install-ha-service.sh`) or Apple Silicon Mac over LAN. CPU-only LLM Assist takes 15-60s+ per turn.

Docs: https://skullzarmy.github.io/USBuddy/docs/home-assistant

## Ports

| Port | Protocol | Service |
| --- | --- | --- |
| `10300` | Wyoming TCP | STT (Whistle, whisper.cpp, Moonshine, SenseVoice) |
| `10200` | Wyoming TCP | TTS (Piper, Kokoro) |
| `8765` | HTTP | Ollama API, OpenAI `/v1`, System-1 `/api/systemone` |

## 1. Prepare the drive

Match your HAOS host architecture (`linux-x64` for x86-64, `linux-arm64` for Raspberry Pi 4/5):

```sh
usbuddy-installer-cli profile set /Volumes/USBUDDY home-assistant
usbuddy-installer-cli install-runtime /Volumes/USBUDDY --from-release --target linux-arm64
usbuddy-installer-cli voice install-engine /Volumes/USBUDDY whistle --target linux-arm64
usbuddy-installer-cli voice install-engine /Volumes/USBUDDY piper --target linux-arm64
usbuddy-installer-cli voice download /Volumes/USBUDDY whistle-multilingual
usbuddy-installer-cli voice download /Volumes/USBUDDY piper-en-us-lessac-medium
```

## 2. Mount and start

1. Plug the exFAT drive into your HAOS host.
2. Mount it as **Media** under **Settings -> System -> Storage -> Local Disk Storage**.
3. Start **USBuddy Local AI** (`host_network: true`).

## 3. Connect Home Assistant

1. **Settings -> Devices & Services -> Add Integration -> Wyoming Protocol**:
   - STT: `localhost` port `10300`
   - TTS: `localhost` port `10200`
2. *(Optional, if an LLM `.gguf` is on the drive)* **Add Integration -> Ollama** -> `http://localhost:8765`, then open Ollama -> **Add Conversation agent** -> enable **Control Home Assistant**.
3. **Settings -> Voice Assistants**: assign STT (`:10300`), TTS (`:10200`), and keep **Prefer handling commands locally** enabled.

## Configuration

```yaml
drive_path: ""
preload_model: "none"
context_length: 24576
kv_cache_type: "q8_0"
idle_timeout_secs: 0
wyoming_stt_port: 10300
wyoming_tts_port: 10200
auto_install_integration: true
auto_update_stick: false
```

| Option | Default | Description |
| --- | --- | --- |
| `drive_path` | `""` | Explicit mount path (e.g. `/media/AIstick`). Blank auto-detects `current.json` under `/media`, `/share`, or `/mnt`. |
| `preload_model` | `"none"` | `"none"` for Voice-Only mode, `"auto"` for the first `.gguf`, or a specific model ID. |
| `context_length` | `24576` | Max LLM context tokens (`1024`-`65536`), clamped to fit RAM. |
| `kv_cache_type` | `"q8_0"` | `q8_0`, `q4_0`, `f16`, or `auto`. |
| `idle_timeout_secs` | `0` | Unload LLM after idle seconds (`0` keeps loaded). |
| `wyoming_stt_port` | `10300` | Wyoming STT port (`0` disables). |
| `wyoming_tts_port` | `10200` | Wyoming TTS port (`0` disables). |
| `auto_install_integration` | `true` | Installs `custom_components/usbuddy` for `usbuddy.decide` and `usbuddy.sync_keywords`. |
| `auto_update_stick` | `false` | Opt-in runtime update check against GitHub Releases. |
