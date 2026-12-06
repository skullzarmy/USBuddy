# USBuddy Local AI

Run pure-Rust local Wyoming speech-to-text / text-to-speech (and optionally local LLMs) directly off a mounted USBuddy drive inside Home Assistant OS. No cloud accounts, no Python voice containers, and no HACS custom components are required for core Assist.

> **Choose the right tier for your hardware:**
> - **On-device HAOS Voice Host (STT + TTS only — recommended for this add-on):** Runs Whistle/Whisper STT (`:10300`) and Piper/Kokoro TTS (`:10200`) cleanly on Raspberry Pi 4/5, HA Green, or x86-64 Mini PCs alongside Home Assistant's built-in **~50 ms Assist engine**. No LLM needed.
> - **Full Local LLM + Voice (Discrete GPU or Apple Silicon LAN box):** Home Assistant Assist tool calling on CPU-only hardware typically takes **15-60s+ per turn** due to RAM bandwidth. For responsive 1-3s LLM fallback turns, run USBuddy on an Ubuntu/Linux box with a discrete NVIDIA/AMD GPU (`install-ha-service.sh`) or an Apple Silicon Mac on your LAN, and point HA at `http://<lan-ip>:8765`. (You can still drop any `.gguf` into `models/` and run CPU inference inside this add-on if you want to test it — we warn upfront, we never block you.)

- **Documentation site:** https://skullzarmy.github.io/USBuddy/
- **Full Home Assistant guide (Voice-Only vs GPU LAN server):** https://skullzarmy.github.io/USBuddy/docs/home-assistant
- **Model & Voice catalog:** https://skullzarmy.github.io/USBuddy/catalog
- **Getting Started:** https://skullzarmy.github.io/USBuddy/docs/getting-started

---

## Services exposed by this add-on

| Port | Protocol | What it serves |
| --- | --- | --- |
| `10300` | Wyoming TCP (STT) | Speech-to-text using Whistle (16.9 MB via `libcactus`, supports room/device keyword biasing), `whisper.cpp`, or `sherpa-onnx` (Moonshine / SenseVoice), depending on what is installed on your drive. |
| `10200` | Wyoming TCP (TTS) | Text-to-speech using Piper neural ONNX voices or Kokoro (via `sherpa-onnx`), depending on what is installed on your drive. |
| `8765` | HTTP (Ollama + OpenAI + System-1) | Optional local LLM Ollama API (`/api/tags`, `/api/ps`, `/api/show`, `/api/chat`, `/api/generate`, `/api/version`), OpenAI `/v1/*`, and System-1 decision API (`/api/systemone`, `/v1/systemone`). |

---

## Step 1: Prepare the USBuddy drive on your computer

Before plugging the drive into Home Assistant, make sure it contains the Linux binary matching your Home Assistant host architecture:

- **x86-64 Mini PC / Intel NUC / VM:** `linux-x64`
- **Raspberry Pi 4 / Pi 5 / ARM64 HAOS:** `linux-arm64`

In the **USBuddy Installer GUI**, choose **Home Assistant** in **Guided Mode**, or prepare a Voice-Only drive from the CLI:

```sh
# Replace /Volumes/USBUDDY with your drive path and linux-arm64 with linux-x64 on x86-64
usbuddy-installer-cli profile set /Volumes/USBUDDY home-assistant
usbuddy-installer-cli install-runtime /Volumes/USBUDDY --from-release --target linux-arm64

# Local Wyoming STT + TTS (works cleanly on Pi 4/5 and x86-64 HAOS)
usbuddy-installer-cli voice install-engine /Volumes/USBUDDY whistle --target linux-arm64
usbuddy-installer-cli voice install-engine /Volumes/USBUDDY piper --target linux-arm64
usbuddy-installer-cli voice download /Volumes/USBUDDY whistle-multilingual
usbuddy-installer-cli voice download /Volumes/USBUDDY piper-en-us-lessac-medium

# Optional (slow on CPU-only HAOS; recommended on GPU/Apple Silicon LAN hosts instead):
# usbuddy-installer-cli engine install /Volumes/USBUDDY linux-x64
# usbuddy-installer-cli model download /Volumes/USBUDDY qwen3.5-4b-q4_k_m
```

### Hardware & tier guide

| Host hardware | Recommended setup | Notes |
| --- | --- | --- |
| **Linux / GPU LAN box (Recommended for LLM)** | Full LLM + Voice (`qwen3.5-9b`, `qwen2.5-7b`, or `gemma-4-12b`) | Install into `/opt/usbuddy` with `install-ha-service.sh` (CUDA / ROCm / discrete Vulkan) and point HA at `http://<lan-ip>:8765`. |
| **Apple Silicon Mac / Windows GPU PC on LAN** | Full LLM + Voice (`qwen3.5-9b`, `qwen2.5-7b`, or `gemma-4-12b`) | Run `usbuddy-runtime serve --bind 0.0.0.0 --homeassistant --headless` and point HA at your LAN IP. |
| **HAOS Add-on (Pi 4/5, HA Green, x86 Mini PC)** | **Voice-Only (Whistle STT + Piper TTS)** | Pair with Home Assistant's built-in ~50 ms Assist engine. Leave `preload_model: "none"` when no LLM is installed. |
| **CPU-Only LLM (Opt-in / Experimental)** | Any GGUF (`2B-4B` least slow) | Expect 15-60s+ per turn on CPU. Keep **Prefer handling commands locally** ON in Assist. |

---

## Step 2: Mount the drive in Home Assistant OS

1. Plug the prepared exFAT USBuddy drive into a **USB 3.0** port on your Home Assistant host.
2. Open **Settings -> System -> Storage**.
3. Under **Local Disk Storage**, select your USBuddy partition and mount it as **Media** (HAOS mounts it under `/media/<drive-label>`).
4. Start the **USBuddy Local AI** add-on and open the **Log** tab. You should see:
   - `USBuddy Add-on: starting runtime <version> from /media/<label> (..., host_network=true)`
   - `USBuddy Add-on: Ollama API live on http://localhost:8765 and http://127.0.0.1:8765`

---

## Step 3: Connect Home Assistant integrations

The add-on uses `host_network: true` and binds both IPv4 and IPv6 directly on your Home Assistant host with no Docker port proxy or container hostname lookup needed.

### Connect the LLM (built-in Ollama integration)
1. Go to **Settings -> Devices & Services -> Add Integration -> Ollama**.
2. Enter **`http://localhost:8765`** (or `http://127.0.0.1:8765`) and submit. This creates the Ollama server entry.
3. Open that **Ollama** entry under **Settings -> Devices & Services -> Ollama** and click **Add Conversation agent**.
4. Pick one of your downloaded models (for example `qwen2.5-7b-instruct-q4_k_m (downloaded)`), enable **Control Home Assistant** (Assist) for device control, and replace the default prompt with this tool-calling prompt:

```text
You are a fast, local Home Assistant voice assistant.
When asked to control a device, scene, timer, or check home state, call the provided Home Assistant tools immediately instead of saying you did it.
Only reference devices, areas, and states listed in the context. Never invent entities or guess results.
Reply in 1-2 short plain-text sentences meant to be spoken aloud. No markdown, asterisks, bullet lists, or emojis, and never narrate tool calls.
```

### Connect local Voice (built-in Wyoming Protocol integration)
1. Go to **Settings -> Devices & Services -> Add Integration -> Wyoming Protocol**.
2. Add STT: Host **`localhost`** (or `127.0.0.1`), Port **`10300`** (default).
3. Add Wyoming Protocol a second time for TTS: Host **`localhost`** (or `127.0.0.1`), Port **`10200`** (default).

### Wire up your Assist pipeline
1. Go to **Settings -> Voice Assistants** and open **Home Assistant** (or click **+ Add assistant**).
2. Set **Conversation agent** to the Ollama conversation agent you just created, and keep **Prefer handling commands locally** enabled so standard device commands execute in ~10 ms via HA's built-in matcher while natural/multi-step requests go to USBuddy.
3. Set **Speech-to-text** to your Wyoming STT server (`:10300`) and **Text-to-speech** to your Wyoming TTS server (`:10200`).

---

## Add-on configuration options

Configure these on the add-on's **Configuration** tab:

```yaml
drive_path: ""
preload_model: "auto"
context_length: 24576
kv_cache_type: "q8_0"
idle_timeout_secs: 0
wyoming_stt_port: 10300
wyoming_tts_port: 10200
auto_install_integration: true
auto_update_stick: false
```

| Option | Type | Default | Description |
| --- | --- | --- | --- |
| `drive_path` | string (optional) | `""` | Explicit mount path to the USBuddy drive (for example `/media/AIstick`). Leave blank to auto-detect any mounted drive containing `current.json` under `/media`, `/share`, or `/mnt`. |
| `preload_model` | string (optional) | `"auto"` | Model to warm up at startup so the first voice command has no cold-load delay. Use `"auto"` to preload the active/default model, a specific catalog model ID, or `"none"` to load lazily on the first request. |
| `context_length` | integer (`1024`–`65536`) | `24576` | Maximum context window in tokens. Home Assistant's Assist tool schemas consume ~12k-15k tokens on their own, so `24576` leaves comfortable headroom. USBuddy automatically steps this down if RAM is tight. |
| `kv_cache_type` | `auto` / `q8_0` / `q4_0` / `f16` | `"q8_0"` | KV-cache quantization. `q8_0` cuts context memory nearly in half with negligible quality loss; `q4_0` saves even more on 8 GB hosts; `f16` uses full precision. |
| `idle_timeout_secs` | integer (`0`–`86400`) | `0` | Seconds of inactivity before unloading the LLM from RAM. `0` keeps the model pinned in memory (with the Assist tool prefix cached in slot 0) for instant follow-up turns. |
| `wyoming_stt_port` | integer (`0`–`65535`) | `10300` | TCP port for the Wyoming speech-to-text server. Set to `0` to disable Wyoming STT. |
| `wyoming_tts_port` | integer (`0`–`65535`) | `10200` | TCP port for the Wyoming text-to-speech server. Set to `0` to disable Wyoming TTS. |
| `auto_install_integration` | boolean | `true` | Automatically installs/updates `custom_components/usbuddy` into your Home Assistant config directory so `usbuddy.decide` and `usbuddy.sync_keywords` work with zero manual copying. Restart Home Assistant once after the initial install. |
| `auto_update_stick` | boolean | `false` | Opt-in in-place updater (off by default to stay strictly offline). When enabled, checks GitHub Releases on startup and periodically while running, verifies `SHA256SUMS.txt`, atomically updates `versions/<new>/` with rollback preserved in `current.json`, and hot-restarts into the new runtime automatically. |
