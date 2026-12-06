# Home Assistant Voice & Local AI (Experimental)

USBuddy gives Home Assistant a pure-Rust, zero-cloud local voice and AI backend (`usbuddy-runtime`) with **two distinct tiers** depending on your hardware:

1. **Tier 1: Local Voice Host (STT + TTS only, runs on almost anything)**
   Run Wyoming speech-to-text (`:10300`) and text-to-speech (`:10200`) directly on your HAOS box (including a Raspberry Pi 4/5, HA Green, or mini-PC) or on an older CPU-only LAN server, paired with Home Assistant's built-in **~50 ms Assist intent engine**. No GPU and no LLM required.
2. **Tier 2: Full Local LLM + Voice LAN Server (Discrete GPU or Apple Silicon)**
   Run Home Assistant's native Ollama Assist API (`:8765`) + Wyoming STT/TTS + System-1 automation decisions on a **dedicated GPU machine** (NVIDIA CUDA / AMD ROCm with 8-16+ GB VRAM) or **Apple Silicon Mac** (M1-M4, 16+ GB unified memory) on your LAN. Keep Home Assistant's **Prefer handling commands locally** enabled so standard device commands stay at ~50 ms and your GPU LLM handles complex, multi-step, history, and conversational fallback queries in ~1-3 seconds.

> **Straight talk on CPU-only LLM inference:** Home Assistant's **Control Home Assistant** Assist API sends thousands of tokens of entity context and tool schemas on every turn. Even after USBuddy prunes unused domains and stabilizes the KV cache, a CPU-only machine (Raspberry Pi, Intel NUC, or an older desktop CPU without a discrete GPU) is bottlenecked by system RAM bandwidth (~25-50 GB/s) and typically takes **15-60+ seconds per turn** on a 4B-8B model. We warn clearly in the installer and default CPU-only machines to **Voice-Only mode (STT + TTS)**, though USBuddy is FOSS and never stops you from loading any `.gguf` on CPU if you want to test it yourself.

## What USBuddy Exposes to Home Assistant

| Service | Protocol & Port | Home Assistant Integration | Hardware Needed |
| --- | --- | --- | --- |
| **Speech-to-Text (STT)** | Wyoming TCP (`:10300`) | Built-in **Wyoming Protocol** (Whistle 16.9 MB with keyword biasing, whisper.cpp, Moonshine, or SenseVoice) | Any CPU (Pi 4/5, HAOS box, old LAN PC, or GPU box) |
| **Text-to-Speech (TTS)** | Wyoming TCP (`:10200`) | Built-in **Wyoming Protocol** (Piper neural ONNX voices or Kokoro) | Any CPU (Pi 4/5, HAOS box, old LAN PC, or GPU box) |
| **LLM + Tool Calling** | Ollama HTTP (`:8765`) + OpenAI (`/v1`) | Built-in **Ollama** integration (zero HACS required) | **Discrete GPU (8+ GB VRAM) or Apple Silicon Mac** recommended |
| **System-1 Decisions** | `/api/systemone` (`:8765`) | Optional companion `custom_components/usbuddy` (`usbuddy.decide`, `usbuddy.sync_keywords`) | Small models (`Laya` 400 MB / `Liquid d1-omni` 970 MB); fast on GPU or modern CPU |
| **Experimental Router** | Built into `:8765` | Optional opt-in **Needle 3** (35 MB, disabled by default) | Off by default; HA's built-in local matcher is faster for standard intents |

---

## Hardware & Tier Sizing Guide

| Host Hardware | Recommended Tier | Recommended Models | Expected Assist Speed |
| --- | --- | --- | --- |
| **Linux LAN Server with Discrete GPU (Recommended for LLM)** | Full LLM + Voice (`:8765` + `:10300` + `:10200`) | **Qwen 2.5 7B**, **Qwen 3 8B**, **Qwen 3.5 9B**, or **Gemma 4 12B** (CUDA / ROCm / discrete Vulkan) | ~50 ms standard commands (HA local matcher) + **1-3s** LLM fallback turns (40-120+ tok/s). |
| **LAN Mac (Apple Silicon M1-M4, 16-64 GB)** | Full LLM + Voice | **Qwen 2.5 7B**, **Qwen 3.5 9B**, or **Gemma 4 12B** (Metal) | ~50 ms standard commands + **1.5-4s** LLM fallback turns (30-80+ tok/s). |
| **Windows Desktop with Discrete GPU** | Full LLM + Voice | **Qwen 2.5 7B**, **Qwen 3.5 9B**, or **Gemma 4 12B** (Vulkan / CUDA) | ~50 ms standard commands + **1-3s** LLM fallback turns. |
| **HAOS Box (Raspberry Pi 4/5, HA Green, NUC) or Old CPU-Only LAN Server** | **Voice-Only Host** (`:10300` + `:10200`, no LLM) | **Whistle STT** (17 MB) + **Piper TTS** (60 MB) + HA's built-in Assist | **< 1s total** voice round-trip using HA's 50 ms built-in intent engine. |
| **CPU-Only Box (If You Insist on LLM)** | Experimental / Not Recommended | Any GGUF (2B-4B is least painful, e.g. `qwen3.5-2b-q4_k_m`) | **15-60s+ per turn** due to CPU RAM bandwidth. You have been warned, but nothing blocks you from trying. |

---

## Setup Path 1 (Recommended): Ubuntu / Linux LAN Server (Local Folder + `systemd`)

No USB stick is needed on a dedicated LAN server. USBuddy runs cleanly out of a regular folder (`/opt/usbuddy`) using the exact same verified directory layout and atomic upgrades.

### 1. Run the interactive CLI wizard on your Ubuntu / Linux box

```sh
curl -fsSL https://raw.githubusercontent.com/skullzarmy/USBuddy/main/contrib/linux-lan/install-ha-service.sh -o install-ha-service.sh
sudo bash install-ha-service.sh
```

What the wizard walks you through:
1. **Hardware inspection:** detects your CPU, RAM, NVIDIA/AMD/discrete Vulkan GPU + VRAM, and any mounted USBuddy stick (if a stick is plugged in, it offers to copy already-downloaded models offline instead of re-downloading).
2. **GPU backend selection:** pre-selects NVIDIA CUDA 12.8 (+ bundled `cudart`), AMD ROCm, or discrete Vulkan for `llama.cpp`. Integrated GPUs and CPU-only hosts default safely to CPU + Voice-Only mode (you can still opt into Vulkan or CPU LLMs if you want).
3. **Interactive LLM picker (live `catalog.json`):**
   - On a **discrete GPU host**, lists tool-capable models with `[fits VRAM]` tags and recommends a 7B-12B+ model sized to your VRAM.
   - On a **CPU-only host**, prints a clear latency warning and defaults to **`s` (Voice-Only: STT + TTS)** while still letting you pick any catalog model if you insist.
4. **Voice & smart-home add-ons:** choose your Wyoming STT engine/model (Whistle, Whisper Base/Small/Large-v3-Turbo, Moonshine, SenseVoice, or skip), Wyoming TTS voice (Piper Lessac/Amy/Alba, Kokoro English/Multilingual, or skip), optional System-1 decision models (`Laya`, `Liquid d1-omni`), and opt-in experimental Needle 3 (off by default).
5. **Service & verification:** sets up `/etc/systemd/system/usbuddy-ha.service`, optionally opens UFW ports, verifies `/api/version`, and prints your server's LAN IP and Home Assistant connection steps.

For scripted / unattended installs:

```sh
# GPU LAN box (Full LLM + Voice):
sudo bash install-ha-service.sh --yes \
  --dir /opt/usbuddy \
  --gpu cuda \
  --models qwen3.5-9b-q4_k_m,qwen2.5-7b-instruct-q4_k_m \
  --preload qwen3.5-9b-q4_k_m \
  --stt whisper-small-en \
  --tts kokoro-en-v0_19 \
  --ctx 24576

# Older / CPU-only LAN box (Voice-Only STT + TTS, zero LLM):
sudo bash install-ha-service.sh --yes \
  --dir /opt/usbuddy \
  --gpu cpu \
  --model none \
  --stt whistle-multilingual \
  --tts piper-en-us-lessac-medium

# Fast 5-second in-place runtime update later:
sudo bash install-ha-service.sh --update

# Check live logs anytime:
journalctl -u usbuddy-ha -f
```

> **Firewall note (UFW):** If Ubuntu's firewall is enabled, allow your Home Assistant host to reach ports `8765` (Ollama), `10300` (Wyoming STT), and `10200` (Wyoming TTS):
> ```sh
> sudo ufw allow from <ha-ip> to any port 8765,10200,10300 proto tcp
> ```

### 2. Connect Home Assistant to your LAN server

Replace `<lan-ip>` below with the IP address printed by the installer (for example `192.168.1.50`).

#### Connect Local Voice (built-in Wyoming Protocol integration — all setups)
1. Go to **Settings -> Devices & Services -> Add Integration -> Wyoming Protocol**.
2. Add STT: Host **`<lan-ip>`** (bare IP/hostname, no `http://`), Port **`10300`**.
3. Add Wyoming Protocol a second time for TTS: Host **`<lan-ip>`**, Port **`10200`**.

#### Connect the LLM (built-in Ollama integration — GPU / Apple Silicon setups)
1. Go to **Settings -> Devices & Services -> Add Integration -> Ollama**.
2. Enter **`http://<lan-ip>:8765`** and click **Submit**. This creates the Ollama server entry.
3. Open that **Ollama** entry under **Settings -> Devices & Services -> Ollama** and click **Add Conversation agent**.
4. Pick your downloaded model (for example `qwen3.5-9b-q4_k_m (downloaded)`), enable **Control Home Assistant** (Assist), and paste this tool-calling prompt:

```text
You are a fast, local Home Assistant voice assistant.
When asked to control a device, scene, timer, or check home state, call the provided Home Assistant tools immediately instead of saying you did it.
Only reference devices, areas, and states listed in the context. Never invent entities or guess results.
Reply in 1-2 short plain-text sentences meant to be spoken aloud. No markdown, asterisks, bullet lists, or emojis, and never narrate tool calls.
```

#### Wire Up Your Assist Pipeline
1. Go to **Settings -> Voice Assistants** and open **Home Assistant** (or click **+ Add assistant**).
2. Set **Speech-to-text** to your Wyoming STT server (`:10300`) and **Text-to-speech** to your Wyoming TTS server (`:10200`).
3. **Voice-Only setup:** Leave **Conversation agent** set to **Home Assistant** for ~50 ms local intent execution with zero LLM.
4. **GPU / Apple Silicon LLM setup:** Set **Conversation agent** to your Ollama agent and **keep "Prefer handling commands locally" enabled** so standard commands (*"turn both bedroom lamps orange"*) finish in ~50 ms while complex, history, and conversational queries fall through to your local GPU LLM.

---

## Setup Path 2: Running on a LAN Mac (Apple Silicon) or Windows GPU Desktop

If you already have an Apple Silicon Mac (M1-M4, 16 GB+) or Windows GPU desktop on your home network, you can run USBuddy straight off a stick or local folder and let Home Assistant talk to it over LAN:

```sh
usbuddy-runtime serve \
  --drive /Volumes/USBUDDY \
  --bind 0.0.0.0 \
  --port 8765 \
  --headless \
  --homeassistant \
  --preload auto \
  --ctx-tokens 24576 \
  --kv-cache-type q8_0 \
  --idle-timeout-secs 0
```

Then connect Home Assistant using **`http://<desktop-lan-ip>:8765`**, `<desktop-lan-ip>:10300`, and `<desktop-lan-ip>:10200` with the exact same steps above.

---

## Setup Path 3: Home Assistant OS Add-on (On-Device Voice Host for Pi / Mini-PC)

Want zero extra hardware? Run the **USBuddy Local AI** add-on directly inside Home Assistant OS as a lightweight, zero-Python **Wyoming STT + TTS voice host** (works on Raspberry Pi 4/5, HA Green, and x86-64 Mini PCs alongside HA's 50 ms built-in Assist). You can also drop a `.gguf` into `models/` if your HAOS machine has fast hardware or you want to experiment with CPU inference anyway.

1. Mount your prepared exFAT USBuddy drive as **Media** under **Settings -> System -> Storage -> Local Disk Storage**.
2. Add the USBuddy repository in HA Supervisor:

[![Open your Home Assistant instance and show the add add-on repository dialog with a pre-filled URL.](https://my.home-assistant.io/badges/supervisor_add_addon_repository.svg)](https://my.home-assistant.io/redirect/supervisor_add_addon_repository/?repository_url=https%3A%2F%2Fgithub.com%2Fskullzarmy%2FUSBuddy)

3. Install and start **USBuddy Local AI** (`host_network: true`, dual-stack IPv4/IPv6).
4. Connect Wyoming STT at `localhost:10300` and Wyoming TTS at `localhost:10200` (and optionally Ollama at `http://localhost:8765` if you loaded an LLM).

See [usbuddy-addon/DOCS.md](../usbuddy-addon/DOCS.md) for all add-on configuration options (`preload_model`, `context_length`, `kv_cache_type`, `auto_install_integration`, `auto_update_stick`).

---

## Optional Companion HA Integration (`usbuddy.decide` & `usbuddy.sync_keywords`)

Built-in Home Assistant **Ollama** + **Wyoming Protocol** cover Assist with zero custom components. To unlock **System-1 Decisions (`Laya` / `Liquid d1-omni`)** and **1-click Whistle entity-name biasing** in Home Assistant Automations:

- **Home Assistant OS Add-on:** Automatically installed into `custom_components/usbuddy` when `auto_install_integration: true` is enabled. Restart HA once after initial install.
- **Home Assistant Container / Core / LAN setup (1-click via HACS):**

[![Open your Home Assistant instance and open a repository inside the Home Assistant Community Store.](https://my.home-assistant.io/badges/hacs_repository.svg)](https://my.home-assistant.io/redirect/hacs_repository/?owner=skullzarmy&repository=USBuddy&category=integration)

[![Open your Home Assistant instance and start setting up a new integration.](https://my.home-assistant.io/badges/config_flow_start.svg)](https://my.home-assistant.io/redirect/config_flow_start/?domain=usbuddy)

Enter `http://<lan-ip>:8765` (or `http://localhost:8765` on HAOS), then use:
- **`usbuddy.sync_keywords`**: pulls your HA area and entity names and pushes them into Whistle's `whistle_keywords` biasing list.
- **`usbuddy.decide`**: runs zero-token calibrated `Choice` / `Score` / `Noul` decisions on **Laya** or **Liquid d1-omni**, with optional live `camera_entity` snapshots:

```yaml
action: usbuddy.decide
data:
  state: "Front doorbell motion triggered."
  camera_entity: camera.front_door
  model: liquid-d1-omni-600m-q8_0
  questions:
    - name: package_at_door
      type: noul
      statement: "There is a delivery package visible at the front door."
response_variable: decision
```

---

## Security & Footprints in Home Assistant Mode

- **Loopback by default:** Plain `usbuddy-runtime serve` still binds `127.0.0.1:8765` with Ollama routes disabled. LAN binding (`--bind 0.0.0.0`) and Ollama/Wyoming servers activate only when `--homeassistant` (or `enable_homeassistant = true`) is explicitly enabled.
- **Anti-swap RAM gate stays enforced:** USBuddy parses GGUF KV geometry before starting `llama-server` and steps down context or refuses Red-band loads rather than pushing the host into swap.
- **Zero-write voice processing:** Temporary WAV buffers for Whistle and Piper live in `/dev/shm` (RAM) on Linux and are deleted immediately after each utterance.
