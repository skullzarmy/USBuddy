# USBuddy Local AI

Run local LLMs, fast smart-home tool routing, and pure-Rust Wyoming speech-to-text / text-to-speech directly off a mounted USBuddy drive inside Home Assistant OS. No cloud accounts, no Python voice containers, and no HACS custom components are required for core Assist.

> **Hardware recommendation:** Home Assistant's **Control Home Assistant** Assist API sends ~12,000 to 15,000 tokens of tool schemas and exposed entities per prompt. For responsive voice/chat latency, we strongly recommend running USBuddy as a **Linux LAN service on a GPU-equipped Ubuntu/Linux host** (installed in a local folder like `/opt/usbuddy`, no USB stick required) instead of on an underpowered SBC CPU. This HAOS add-on is best suited for **x86-64 HAOS Mini PCs (16 GB+)** or lightweight **8 GB Raspberry Pi 5** setups. **Raspberry Pi 4 is not supported** for Assist LLM inference.

- **Documentation site:** https://skullzarmy.github.io/USBuddy/
- **Full Home Assistant guide (including Ubuntu/Linux LAN GPU installer):** https://skullzarmy.github.io/USBuddy/docs/home-assistant
- **Model & Voice catalog:** https://skullzarmy.github.io/USBuddy/catalog
- **Getting Started:** https://skullzarmy.github.io/USBuddy/docs/getting-started

---

## Services exposed by this add-on

| Port | Protocol | What it serves |
| --- | --- | --- |
| `8765` | HTTP (Ollama + OpenAI + System-1) | Home Assistant native Ollama API (`/api/tags`, `/api/ps`, `/api/show`, `/api/chat`, `/api/generate`, `/api/version`), OpenAI `/v1/*`, Needle 3 fast-path tool router, and System-1 decision API (`/api/systemone`, `/v1/systemone`). |
| `10300` | Wyoming TCP (STT) | Speech-to-text using Whistle (16.9 MB via `libcactus`, supports room/device keyword biasing), `whisper.cpp`, or `sherpa-onnx` (Moonshine / SenseVoice), depending on what is installed on your drive. |
| `10200` | Wyoming TCP (TTS) | Text-to-speech using Piper neural ONNX voices or Kokoro (via `sherpa-onnx`), depending on what is installed on your drive. |

---

## Step 1: Prepare the USBuddy drive on your computer

Before plugging the drive into Home Assistant, make sure it contains the Linux binary matching your Home Assistant host architecture:

- **x86-64 Mini PC / Intel NUC / VM (Recommended for HAOS add-on):** `linux-x64`
- **Raspberry Pi 5 (8 GB, lightweight / experimental):** `linux-arm64`

In the **USBuddy Installer GUI**, choose **Home Assistant** in **Guided Mode**, or prepare the drive from the CLI:

```sh
# Replace /Volumes/USBUDDY with your drive path and linux-x64 with linux-arm64 on Pi 5
usbuddy-installer-cli profile set /Volumes/USBUDDY home-assistant
usbuddy-installer-cli engine install /Volumes/USBUDDY linux-x64
usbuddy-installer-cli install-runtime /Volumes/USBUDDY --from-release --target linux-x64

# Pick a model sized for your HA host's RAM (see sizing table below)
usbuddy-installer-cli model download /Volumes/USBUDDY qwen2.5-7b-instruct-q4_k_m

# Optional: local voice + fast smart-home tool router
usbuddy-installer-cli voice install-engine /Volumes/USBUDDY whistle --target linux-x64
usbuddy-installer-cli voice install-engine /Volumes/USBUDDY piper --target linux-x64
usbuddy-installer-cli voice download /Volumes/USBUDDY whistle-multilingual
usbuddy-installer-cli voice download /Volumes/USBUDDY needle3
usbuddy-installer-cli voice download /Volumes/USBUDDY piper-en-us-lessac-medium
```

### Model sizing by Home Assistant hardware

| Host hardware | RAM | Recommended LLM | Notes |
| --- | --- | --- | --- |
| **Linux / GPU LAN box (Recommended)** | 16–32+ GB + GPU | `qwen2.5-7b-instruct-q4_k_m` or `qwen3.5-9b-q4_k_m` | Best experience: install into `/opt/usbuddy` with `install-ha-service.sh` (CUDA / Vulkan / ROCm) and point HA at `http://<lan-ip>:8765`. |
| **x86-64 Mini PC / HAOS VM** | 16–32 GB | `qwen2.5-7b-instruct-q4_k_m` or `qwen3.5-4b-q4_k_m` | Use `context_length: 24576` and `kv_cache_type: "q8_0"`. |
| **Raspberry Pi 5 (8 GB)** | 8 GB | `qwen3.5-4b-q4_k_m` or `qwen3.5-2b-q4_k_m` | Lightweight/experimental on CPU; keep **Prefer handling commands locally** ON in Assist. |

> **Not supported:** Raspberry Pi 4 (4 GB / ARM Cortex-A72 CPU) is too slow to evaluate Home Assistant's ~15k-token Assist tool prompts in real time. Run USBuddy on a GPU-equipped LAN box instead and keep Home Assistant on your Pi.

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
