# Home Assistant Voice & Local AI (Experimental)

Run a **100% local, zero-cloud Home Assistant Assist stack** (LLM + smart-home tool calling + speech-to-text + text-to-speech + System-1 automation decisions) backed by a single lightweight Rust runtime (`usbuddy-runtime`).

> **Recommended architecture:** Run USBuddy as a **Linux LAN service in a local folder (`/opt/usbuddy`) on an Ubuntu/Linux box with a GPU** (NVIDIA CUDA, AMD ROCm, or Vulkan) and point Home Assistant at `http://<lan-ip>:8765`. Home Assistant's **Control Home Assistant** Assist API attaches ~12,000 to 15,000 tokens of JSON tool schemas and exposed entities to every conversation, which a GPU box evaluates in under a second (and caches across turns via `--parallel 1`), whereas low-power SBC CPUs take minutes. **Raspberry Pi 4 is not supported** for Assist LLM inference.

## What USBuddy Exposes to Home Assistant

| Service | Protocol & Port | Home Assistant Integration |
| --- | --- | --- |
| **LLM + Tool Calling** | Ollama HTTP (`:8765`) + OpenAI (`/v1`) | Built-in **Ollama** integration (zero HACS required) |
| **Speech-to-Text (STT)** | Wyoming TCP (`:10300`) | Built-in **Wyoming Protocol** (Whistle 16.9 MB with keyword biasing, whisper.cpp, Moonshine, or SenseVoice) |
| **Text-to-Speech (TTS)** | Wyoming TCP (`:10200`) | Built-in **Wyoming Protocol** (Piper neural ONNX voices or Kokoro) |
| **Fast Smart-Home Router** | Built into `:8765` | Optional **Needle 3** (35 MB) fast-path tool router before hitting the LLM |
| **System-1 Decisions** | `/api/systemone` (`:8765`) | Optional companion `custom_components/usbuddy` (`usbuddy.decide`, `usbuddy.sync_keywords`) |

---

## Hardware & Model Sizing Guide

| Host Hardware | RAM / VRAM | Recommended LLM | Expected Assist Speed |
| --- | --- | --- | --- |
| **Ubuntu / Linux LAN Server with GPU (Recommended)** | 16–32+ GB RAM + 6–16+ GB GPU (NVIDIA CUDA, AMD ROCm, or Vulkan) | **Qwen 2.5 7B Instruct Q4** or **Qwen 3.5 9B Q4** | Sub-second prompt cache hits, 40–100+ tok/s generation. |
| **LAN Mac (Apple Silicon) or GPU Windows PC** | 16–64 GB unified / VRAM | **Qwen 2.5 7B**, **Qwen 3.5 9B**, or **Gemma 4 12B** | 30–80+ tok/s via Metal / Vulkan. |
| **x86-64 Mini PC / NUC (CPU-only)** | 16–32 GB RAM | **Qwen 3.5 4B** or **Qwen 2.5 7B** (`--ctx-tokens 24576`, `q8_0` KV) | Workable on modern x86 CPUs; slot 0 caches the ~15k HA tool prefix after turn 1. |
| **Raspberry Pi 5 (8 GB, Lightweight / Experimental)** | 8 GB RAM | **Qwen 3.5 2B** or **Qwen 3.5 4B** + **Prefer handling commands locally** ON | Voice (Whistle/Piper) + small/occasional LLM queries only; slower prompt eval on CPU. |

**Not supported:** Raspberry Pi 4 (4 GB / Cortex-A72 CPU) cannot evaluate Home Assistant's ~15k-token Assist tool prompt fast enough for real-time voice or chat. Keep Home Assistant on your Pi if you like, and run USBuddy on a LAN box.

---

## Setup Path 1 (Recommended): Ubuntu / Linux LAN Server (Local Folder + `systemd`)

No USB stick is needed on a dedicated LAN server. USBuddy runs cleanly out of a regular folder (`/opt/usbuddy`) using the exact same verified directory layout and atomic upgrades.

### 1. Run the interactive CLI wizard on your Ubuntu / Linux box

```sh
curl -fsSL https://raw.githubusercontent.com/skullzarmy/USBuddy/main/contrib/linux-lan/install-ha-service.sh -o install-ha-service.sh
sudo bash install-ha-service.sh
```

What the wizard walks you through:
1. **Hardware inspection:** detects your CPU, RAM, NVIDIA/AMD/Vulkan GPU + VRAM, and any mounted USBuddy stick (if a stick is plugged in, it offers to copy your already-downloaded models offline instead of re-downloading).
2. **GPU backend selection:** pre-selects NVIDIA CUDA 12.8 (+ bundled `cudart`), AMD ROCm, Vulkan, or CPU for `llama.cpp`.
3. **Interactive LLM picker (live `catalog.json`):** lists tool-capable models with real file sizes and `[fits VRAM]` / `[fits RAM]` tags for your machine — pick one or multiple models (comma-separated), browse all 28 catalog models, or skip to use drop-in `.gguf` files, then choose which model to preload on boot.
4. **Voice & smart-home add-ons:** choose your Wyoming STT engine/model (Whistle, Whisper Base/Small/Large-v3-Turbo, Moonshine, SenseVoice, or skip), Wyoming TTS voice (Piper Lessac/Amy/Alba, Kokoro English/Multilingual, or skip), Needle 3 fast-path tool router, and optional System-1 decision models (`Laya`, `Liquid d1-omni`).
5. **Service & verification:** sets up `/etc/systemd/system/usbuddy-ha.service`, optionally opens UFW ports, verifies `/api/version` and `/api/tags`, and prints your server's LAN IP and ready-to-paste Assist prompt.

For scripted / unattended installs, pass `--yes` with explicit flags:

```sh
sudo bash install-ha-service.sh --yes \
  --dir /opt/usbuddy \
  --gpu cuda \
  --models qwen3.5-9b-q4_k_m,qwen2.5-7b-instruct-q4_k_m \
  --preload qwen3.5-9b-q4_k_m \
  --stt whisper-small-en \
  --tts kokoro-en-v0_19 \
  --ctx 24576

# Check live GPU backend and HA request logs anytime:
journalctl -u usbuddy-ha -f
```

> **Firewall note (UFW):** If Ubuntu's firewall is enabled, allow your Home Assistant host to reach ports `8765` (Ollama), `10300` (Wyoming STT), and `10200` (Wyoming TTS):
> ```sh
> sudo ufw allow from <ha-ip> to any port 8765,10200,10300 proto tcp
> ```

### 2. Connect Home Assistant to your LAN server

Replace `<lan-ip>` below with the IP address printed by the installer (for example `192.168.1.50`).

#### Connect the LLM (built-in Ollama integration)
1. Go to **Settings -> Devices & Services -> Add Integration -> Ollama**.
2. Enter **`http://<lan-ip>:8765`** and click **Submit**. This creates the Ollama server entry.
3. Open that **Ollama** entry under **Settings -> Devices & Services -> Ollama** and click **Add Conversation agent**.
4. Pick your downloaded model (for example `qwen2.5-7b-instruct-q4_k_m (downloaded)`), enable **Control Home Assistant** (Assist), and paste this tool-calling prompt:

```text
You are a fast, local Home Assistant voice assistant.
When asked to control a device, scene, timer, or check home state, call the provided Home Assistant tools immediately instead of saying you did it.
Only reference devices, areas, and states listed in the context. Never invent entities or guess results.
Reply in 1-2 short plain-text sentences meant to be spoken aloud. No markdown, asterisks, bullet lists, or emojis, and never narrate tool calls.
```

#### Connect Local Voice (built-in Wyoming Protocol integration)
1. Go to **Settings -> Devices & Services -> Add Integration -> Wyoming Protocol**.
2. Add STT: Host **`<lan-ip>`**, Port **`10300`**.
3. Add Wyoming Protocol a second time for TTS: Host **`<lan-ip>`**, Port **`10200`**.

#### Wire Up Your Assist Pipeline
1. Go to **Settings -> Voice Assistants** and open **Home Assistant** (or click **+ Add assistant**).
2. Set **Conversation agent** to the Ollama agent you created above.
3. Keep **Prefer handling commands locally** enabled if you want HA's ~10 ms built-in rule matcher to handle exact commands (*"turn on kitchen light"*) instantly while conversational and multi-step requests fall through to USBuddy. Turn it off if you want every command routed to USBuddy.
4. Set **Speech-to-text** to your Wyoming STT server (`:10300`) and **Text-to-speech** to your Wyoming TTS server (`:10200`).

---

## Setup Path 2: Running on a LAN Mac or Windows GPU Desktop

If you already have an Apple Silicon Mac or Windows GPU desktop on your home network, you can run USBuddy straight off a stick or local folder and let Home Assistant talk to it over LAN:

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

## Setup Path 3: Home Assistant OS Add-on (x86-64 Mini PCs & 8 GB Pi 5)

If your Home Assistant OS machine itself is an x86-64 Mini PC (16 GB+) or an 8 GB Raspberry Pi 5 and you want USBuddy running directly inside HAOS off a mounted drive:

1. Mount your prepared exFAT USBuddy drive as **Media** under **Settings -> System -> Storage -> Local Disk Storage**.
2. Add the USBuddy repository in HA Supervisor:

[![Open your Home Assistant instance and show the add add-on repository dialog with a pre-filled URL.](https://my.home-assistant.io/badges/supervisor_add_addon_repository.svg)](https://my.home-assistant.io/redirect/supervisor_add_addon_repository/?repository_url=https%3A%2F%2Fgithub.com%2Fskullzarmy%2FUSBuddy)

3. Install and start **USBuddy Local AI** (`host_network: true`, dual-stack IPv4/IPv6).
4. Connect Ollama at **`http://localhost:8765`** (or `http://127.0.0.1:8765`) and Wyoming at `localhost:10300` / `localhost:10200`, then add the **Conversation agent** subentry as shown in Setup Path 1.

See [usbuddy-addon/DOCS.md](../usbuddy-addon/DOCS.md) for all add-on configuration options (`context_length`, `kv_cache_type`, `auto_install_integration`, `auto_update_stick`).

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
