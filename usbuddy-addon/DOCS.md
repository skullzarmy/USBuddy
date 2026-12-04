# USBuddy Local AI

Run local LLMs, fast smart-home tool routing, and pure-Rust Wyoming speech-to-text / text-to-speech directly off a mounted USBuddy USB stick inside Home Assistant OS. No cloud accounts, no Python voice containers, and no HACS custom components are required for core Assist.

- **Documentation site:** https://skullzarmy.github.io/USBuddy/
- **Full Home Assistant guide:** https://skullzarmy.github.io/USBuddy/docs/home-assistant
- **Model & Voice catalog:** https://skullzarmy.github.io/USBuddy/catalog
- **Getting Started (preparing the stick):** https://skullzarmy.github.io/USBuddy/docs/getting-started

---

## Services exposed by this add-on

| Port | Protocol | What it serves |
| --- | --- | --- |
| `8765` | HTTP (Ollama + OpenAI + System-1) | Home Assistant native Ollama API (`/api/tags`, `/api/show`, `/api/chat`, `/api/generate`, `/api/version`), OpenAI `/v1/*`, Needle 3 fast-path tool router, and System-1 decision API (`/api/systemone`, `/v1/systemone`). |
| `10300` | Wyoming TCP (STT) | Speech-to-text using Whistle (16.9 MB via `libcactus`, supports room/device keyword biasing), `whisper.cpp`, or `sherpa-onnx` (Moonshine / SenseVoice), depending on what is installed on your stick. |
| `10200` | Wyoming TCP (TTS) | Text-to-speech using Piper neural ONNX voices or Kokoro (via `sherpa-onnx`), depending on what is installed on your stick. |

---

## Step 1: Prepare the USBuddy stick on your computer

Before plugging the drive into Home Assistant, make sure the stick contains the Linux binary matching your Home Assistant host architecture:

- **Raspberry Pi 4 / 5, Home Assistant Green, Home Assistant Yellow:** `linux-arm64`
- **Mini PC, Intel NUC, x86_64 VM / server:** `linux-x64`

In the **USBuddy Installer GUI**, choose **Home Assistant Appliance** in **Guided Mode** (it selects the right Linux target, a RAM-appropriate LLM, and optional Whistle STT + Needle 3 + Piper TTS automatically).

Or prepare the stick from the CLI:

```sh
# Replace /Volumes/USBUDDY with your drive path and linux-arm64 with linux-x64 on x86_64 hosts
usbuddy-installer-cli profile set /Volumes/USBUDDY home-assistant
usbuddy-installer-cli engine install /Volumes/USBUDDY --target linux-arm64
usbuddy-installer-cli install-runtime /Volumes/USBUDDY --from-release --target linux-arm64

# Pick a model sized for your HA host's RAM (see sizing table below)
usbuddy-installer-cli model download /Volumes/USBUDDY qwen3.5-2b-instruct-q4_k_m

# Optional: local voice + fast smart-home tool router
usbuddy-installer-cli voice install-engine /Volumes/USBUDDY whistle --target linux-arm64
usbuddy-installer-cli voice install-engine /Volumes/USBUDDY piper --target linux-arm64
usbuddy-installer-cli voice download /Volumes/USBUDDY whistle-multilingual
usbuddy-installer-cli voice download /Volumes/USBUDDY needle3
usbuddy-installer-cli voice download /Volumes/USBUDDY piper-en-us-lessac-medium
```

### Model sizing by Home Assistant hardware

| Host hardware | RAM | Recommended LLM | Notes |
| --- | --- | --- | --- |
| Raspberry Pi 4 / 5 (4 GB) | 4 GB | `qwen3.5-0.8b`, `lfm-2.5-1.2b`, `qwen3-1.7b`, or `qwen3.5-2b` (or Needle 3 alone with `fast-confirm`) | Set `kv_cache_type = "q8_0"` in `.usbuddy/runtime-prefs.toml` so HAOS + STT + TTS + LLM stay out of swap. |
| Raspberry Pi 5 (8 GB) | 8 GB | `qwen3.5-4b` (2.74 GB), `phi-4-mini-3.8b` (2.49 GB), or `qwen3.5-9b` with `q8_0` KV | Plug a USB 3.0+ stick into a blue USB 3.0 port. |
| Mini PC / x86_64 server | 16–32 GB | `qwen2.5-7b-instruct-q4_k_m` or `qwen3.5-9b` | Strong tool-calling reliability and fast prompt evaluation. |

USBuddy enforces an anti-swap RAM gate read from each model's GGUF header and refuses Red-band loads rather than swapping to your SD card or eMMC.

---

## Step 2: Mount the stick in Home Assistant OS

1. Plug the prepared exFAT USBuddy stick into a **USB 3.0** port on your Home Assistant host.
2. Open **Settings -> System -> Storage**.
3. Under **Local Disk Storage**, select your USBuddy partition and mount it as **Media** (HAOS mounts it under `/media/<drive-label>`).
4. Start the **USBuddy Local AI** add-on and open the **Log** tab. You should see:
   - `USBuddy Add-on: starting runtime <version> from /media/<label> (linux-arm64)`
   - `USBuddy Home Assistant mode active (Ollama + OpenAI compatible)`

---

## Step 3: Find your add-on hostname and connect integrations

Check the **Hostname** field on this add-on's **Info** tab in Home Assistant:
- If installed from the GitHub repository, Supervisor assigns a prefixed hostname such as `<repo_hash>-usbuddy` (for example `a1b2c3d4-usbuddy`).
- If installed manually under `/addons/local/usbuddy/`, the hostname is `local-usbuddy`.
- You can also use `localhost` or your Home Assistant host's LAN IP because ports `8765`, `10300`, and `10200` are mapped to the host.

### Connect the LLM (built-in Ollama integration)
1. Go to **Settings -> Devices & Services -> Add Integration -> Ollama**.
2. Enter `http://<addon-hostname>:8765` (for example `http://localhost:8765` or the exact Hostname shown on the Info tab) and submit.
3. Home Assistant automatically discovers every GGUF model on your stick.

### Connect local Voice (built-in Wyoming Protocol integration)
1. Go to **Settings -> Devices & Services -> Add Integration -> Wyoming Protocol**.
2. Add STT: Host `<addon-hostname>` (or `localhost`), Port **`10300`** (default).
3. Add Wyoming Protocol a second time for TTS: Host `<addon-hostname>` (or `localhost`), Port **`10200`** (default).

### Wire up your Assist pipeline
1. Go to **Settings -> Voice Assistants** and open your Assist pipeline.
2. Set **Conversation agent** to your **Ollama** entry, pick your model, and enable **Control Home Assistant** for smart-home tool calling.
3. Set **Speech-to-text** to your Wyoming STT server (`:10300`) and **Text-to-speech** to your Wyoming TTS server (`:10200`).

---

## Add-on configuration options

Configure these on the add-on's **Configuration** tab:

```yaml
drive_path: ""
preload_model: "auto"
context_length: 4096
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
| `preload_model` | string (optional) | `"auto"` | Model to warm up at startup so the first voice command has no cold-load delay. Use `"auto"` to preload the active/default model, a specific catalog model ID (for example `"qwen3.5-0.8b-q4_k_m"`), or `"none"` to load lazily on the first request. |
| `context_length` | integer (`1024`–`65536`) | `4096` | Maximum context window in tokens. `4096` is ideal on 4 GB Raspberry Pis / HA Green; raise to `8192`–`16384` on 8 GB+ hosts. USBuddy automatically steps this down if RAM is tight. |
| `kv_cache_type` | `auto` / `q8_0` / `q4_0` / `f16` | `"q8_0"` | KV-cache quantization. `q8_0` cuts context memory nearly in half with negligible quality loss; `q4_0` saves even more on 4 GB boards; `f16` uses full precision. |
| `idle_timeout_secs` | integer (`0`–`86400`) | `0` | Seconds of inactivity before unloading the LLM from RAM. `0` keeps the model pinned in memory for instant Assist responses. Set to `300`–`900` on tight 4 GB machines if you want RAM freed between bursts. |
| `wyoming_stt_port` | integer (`0`–`65535`) | `10300` | TCP port for the Wyoming speech-to-text server. Set to `0` to disable Wyoming STT. If you change this value, update the matching host port mapping in the **Network** section of the Configuration tab. |
| `wyoming_tts_port` | integer (`0`–`65535`) | `10200` | TCP port for the Wyoming text-to-speech server. Set to `0` to disable Wyoming TTS. If you change this value, update the matching host port mapping in the **Network** section of the Configuration tab. |
| `auto_install_integration` | boolean | `true` | Automatically installs and updates `custom_components/usbuddy` inside your Home Assistant config directory so `usbuddy.decide` (System-1) and `usbuddy.sync_keywords` (Whistle entity biasing) work with zero manual file copying or HACS. Restart Home Assistant once after the first install, then add **USBuddy Local AI** under **Settings -> Devices & Services**. |
| `auto_update_stick` | boolean | `false` | Opt-in in-place stick updater (off by default to keep zero outbound traffic). When enabled, checks GitHub Releases on add-on startup, verifies `SHA256SUMS.txt` + runs `--version`, atomically stages `versions/<new>/` while preserving `previous` in `current.json` for rollback, and boots the new runtime without unplugging the stick. Falls back cleanly when offline. |

---

## Advanced on-drive tuning (`.usbuddy/runtime-prefs.toml` & `voice.toml`)

Power-user settings live on the USB stick itself so they follow the drive across machines:

- **Context memory / KV cache quantization** (`.usbuddy/runtime-prefs.toml`):
  - `kv_cache_type = "q8_0"` cuts KV cache RAM nearly in half with negligible quality loss (strongly recommended on 4 GB and 8 GB Pis).
  - `kv_cache_type = "q4_0"` saves further memory at longer contexts.
- **Needle 3 fast-path tool router** (`.usbuddy/voice.toml`):
  - `needle_reply_mode = "chat-llm"` (default): Needle 3 (~30 ms on CPU) emits the Home Assistant tool call, then passes the result to your chat LLM for a natural spoken reply.
  - `needle_reply_mode = "fast-confirm"`: skips waking a gigabyte LLM for simple device commands and speaks an instant deterministic confirmation. Ideal on 2–4 GB Pis.
- **Whistle keyword biasing** (`.usbuddy/voice.toml`):
  - `whistle_keywords = ["kitchen", "thermostat", "living room", ...]` improves accuracy for unusual room and entity names.
  - With `auto_install_integration: true` (on by default), restart Home Assistant once and add **USBuddy Local AI** under **Settings -> Devices & Services** to call `usbuddy.sync_keywords` automatically from an automation and unlock `usbuddy.decide` for System-1 decision models (`laya-q8_0` and `liquid-d1-omni-600m-q8_0` with live `camera_entity` snapshots).

Full details and YAML automation examples: https://skullzarmy.github.io/USBuddy/docs/home-assistant

---

## Troubleshooting

- **`could not find a mounted USBuddy drive (missing current.json)`**
  - Verify the drive is mounted as **Media** under **Settings -> System -> Storage -> Local Disk Storage**, and verify `current.json` exists at the root of the stick. If mounted in a custom subfolder, set `drive_path` explicitly (for example `/media/USBuddy`).
- **`linux-arm64 runtime not installed on the stick` (or `linux-x64`)**
  - Your stick only has binaries for another OS/arch (such as macOS). Re-run `engine install` and `install-runtime --from-release --target linux-arm64` (or check "Include Raspberry Pi / Linux ARM64" in the installer GUI).
- **Model refused to load (Red-band RAM gate)**
  - The chosen model + KV cache exceeds available free RAM on the HA host. Pick a smaller model from https://skullzarmy.github.io/USBuddy/catalog or set `kv_cache_type = "q8_0"` in `.usbuddy/runtime-prefs.toml`.
- **Ollama or Wyoming integration cannot connect**
  - Confirm the add-on **Log** shows the ports listening and check the exact **Hostname** on the add-on **Info** tab (`<hash>-usbuddy` vs `localhost`). Do not use `local-usbuddy` unless you installed the add-on manually under `/addons/local/`.
- **Voice works but device commands fail or hallucinate**
  - Ensure **Control Home Assistant** is enabled on the Assist pipeline's conversation agent, expose the target entities under **Settings -> Voice Assistants -> Expose**, and consider installing `needle3` for deterministic grammar-constrained tool routing.
- **First response takes 20+ seconds**
  - Confirm `preload_model: "auto"` and `idle_timeout_secs: 0` are set, and make sure the stick is plugged into a blue USB 3.0 port rather than USB 2.0.
