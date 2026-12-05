# Home Assistant Integration (Experimental)

> **Experimental:** Home Assistant headless appliance mode, the HAOS add-on, and pure-Rust Wyoming STT/TTS voice servers are currently marked **Experimental** (`HA_EXPERIMENTAL = true`) while undergoing live Raspberry Pi / HAOS hardware testing.

[![Open your Home Assistant instance and show the add add-on repository dialog with a pre-filled URL.](https://my.home-assistant.io/badges/supervisor_add_addon_repository.svg)](https://my.home-assistant.io/redirect/supervisor_add_addon_repository/?repository_url=https%3A%2F%2Fgithub.com%2Fskullzarmy%2FUSBuddy)

Plug your USBuddy stick into a **Raspberry Pi**, **Home Assistant Green/Yellow**, **Mini PC**, or **LAN desktop** to run a fully local, offline **LLM + Voice (STT & TTS)** appliance for **Home Assistant Assist**. Smart-home tool calling (*"turn off the kitchen lights"*, *"what's the living room temperature?"*) works with zero cloud accounts and zero HACS custom components.

USBuddy speaks:
- **Home Assistant's native Ollama API** (`/api/tags`, `/api/show`, `/api/chat`, `/api/generate`, `/api/version`) + **OpenAI `/v1`** API on port **`8765`**
- **Needle 3 Fast-Path Tool Router** (`needle3.cact`, 35 MB via `libcactus`, ~30 ms CPU grammar-constrained tool calling with calibrated confidence and automatic fallback to `llama-server` for natural spoken replies or off-topic questions)
- **System-1 Decision API** (`/api/systemone` & `/v1/systemone` via `llama-server`) for open-weight decision models: **Laya** (`laya-q8_0`, Apache-2.0 Jev alternative) and **Liquid d1-omni 600M** (`liquid-d1-omni-600m-q8_0`, multimodal text/image/audio decisions)
- **Home Assistant's native Wyoming Protocol (TCP)** for local voice:
  - **Wyoming STT** on port **`10300`**: **Whistle** (Cactus Compute, 16.9 MB CPU-native with keyword biasing via `libcactus`), **whisper.cpp**, and **sherpa-onnx** (**Moonshine**, **SenseVoice**)
  - **Wyoming TTS** on port **`10200`**: **Piper** neural ONNX voices and **Kokoro** (via `sherpa-onnx`, 11–53 voices)

---

## Local Voice, Needle 3 Tool Routing & System-1 Decisions

Install voice & tool-router packs onto your stick via the **Installer GUI → 3 · Voice**, **TUI**, or **CLI**:

```sh
# Recommended Raspberry Pi stack: Whistle STT (16.9 MB) + Needle 3 (35 MB) + Piper TTS (63 MB)
usbuddy-installer-cli profile set /Volumes/USBUDDY home-assistant
usbuddy-installer-cli voice install-engine /Volumes/USBUDDY whistle --target linux-arm64
usbuddy-installer-cli voice install-engine /Volumes/USBUDDY piper --target linux-arm64
usbuddy-installer-cli voice download /Volumes/USBUDDY whistle-multilingual
usbuddy-installer-cli voice download /Volumes/USBUDDY needle3
usbuddy-installer-cli voice download /Volumes/USBUDDY piper-en-us-lessac-medium

# Optional: System-1 Decision models (Laya & Liquid d1-omni) from the main model catalog:
usbuddy-installer-cli model download /Volumes/USBUDDY laya-q8_0
usbuddy-installer-cli model download /Volumes/USBUDDY liquid-d1-omni-600m-q8_0

# Optional: add whisper.cpp or sherpa-onnx (Kokoro TTS / Moonshine / SenseVoice)
usbuddy-installer-cli voice install-engine /Volumes/USBUDDY sherpa-onnx --target linux-arm64
usbuddy-installer-cli voice download /Volumes/USBUDDY kokoro-en-v0_19
```

### How the Hybrid Assist Loop Works
1. **Whistle STT** (`:10300`) transcribes your voice command locally.
2. **Needle 3** (~30 ms on CPU) checks Home Assistant's tool schemas first:
   - High-confidence smart-home command → returns `tool_calls` immediately without waking `llama-server`.
   - Off-topic / general question → automatically escalates to your `llama-server` chat LLM.
3. After HA executes the device action, USBuddy either loops the result into your **chat LLM** for a natural spoken reply (`needle_reply_mode = "chat-llm"`, default) or returns an instant confirmation (`needle_reply_mode = "fast-confirm"`, ideal for 2–4 GB Pis with no gigabyte LLM loaded), sent straight to **Piper / Kokoro TTS** (`:10200`).

In Home Assistant, go to **Settings → Devices & Services → Add Integration → Wyoming Protocol**:
- **Speech-to-Text (Whistle / Whisper / Moonshine):** `<usbuddy-host>` port **`10300`**
- **Text-to-Speech (Piper / Kokoro):** `<usbuddy-host>` port **`10200`**

Then select USBuddy for **Conversation agent**, **Speech-to-text**, and **Text-to-speech** under **Settings → Voice Assistants → Assist**!

### Optional Companion HA Integration (`usbuddy.decide` & `usbuddy.sync_keywords`)

Built-in Home Assistant **Ollama** + **Wyoming Protocol** cover Assist (LLM, Needle 3 tool calls, Whistle/Whisper STT, Piper/Kokoro TTS) with zero custom components. To unlock **System-1 Decisions (`Laya` / `Liquid d1-omni`)** and **1-click Whistle entity-name biasing** inside Home Assistant Automations:

- **Home Assistant OS (automatic, zero manual steps):** The **USBuddy Local AI** add-on ships with `auto_install_integration: true` enabled by default. When the add-on starts, it automatically installs and updates `custom_components/usbuddy` in your Home Assistant config directory. Restart Home Assistant once after the initial install, then add **USBuddy Local AI** via the button below.
- **Home Assistant Container / Core (1-click via HACS):**

[![Open your Home Assistant instance and open a repository inside the Home Assistant Community Store.](https://my.home-assistant.io/badges/hacs_repository.svg)](https://my.home-assistant.io/redirect/hacs_repository/?owner=skullzarmy&repository=USBuddy&category=integration)

Then click to add the integration:

[![Open your Home Assistant instance and start setting up a new integration.](https://my.home-assistant.io/badges/config_flow_start.svg)](https://my.home-assistant.io/redirect/config_flow_start/?domain=usbuddy)

Enter `http://<usbuddy-host>:8765` (or `http://localhost:8765` on HAOS), then use the two native HA actions in any automation or **Developer Tools → Actions**:
   - **`usbuddy.sync_keywords`**: pulls your HA area and entity names (`light`, `switch`, `fan`, `climate`, `cover`, `lock`, `media_player`, `scene`, etc.) and pushes them into Whistle's `whistle_keywords` biasing list.
   - **`usbuddy.decide`**: runs zero-token calibrated `Choice` / `Score` / `Noul` decisions on **Laya** or **Liquid d1-omni**, with optional live **`camera_entity`** snapshots:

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

## USBuddy × Mimir (100% Local Meeting Notes)

USBuddy Chat includes a built-in **Mimir MCP client** that connects directly to **[Mimir](https://github.com/skullzarmy/Mimir)** (`127.0.0.1:7331/mcp` or `mimir mcp` stdio) so you can record calls, search and pull transcripts into RAM, summarize locally, and write summaries back via `save_summary` right inside USBuddy's own UI. See [Offline Meeting Notes with Mimir](MIMIR-MEETINGS.md).

---

## Before You Plug In: Prepare the Stick

Make sure your stick has the `linux-arm64` (Raspberry Pi 4/5, HA Green/Yellow) or `linux-x64` (Mini PC / x86 server) engine and runtime installed:

```sh
# In the installer GUI: click "Make it fully portable (ALL 6 platforms)"
# Or via CLI for Raspberry Pi (ARM64):
usbuddy-installer-cli engine install /Volumes/USBUDDY --target linux-arm64
usbuddy-installer-cli install-runtime /Volumes/USBUDDY --from-release --target linux-arm64
```

### Hardware & Model Sizing Guide

| Home Assistant Host | RAM | Recommended Models | Notes |
| --- | --- | --- | --- |
| **Raspberry Pi 4 / 5 (4 GB)** | 4 GB | **Needle 3** (35 MB, no LLM needed!) or **Qwen 3.5 0.8B** (0.53 GB), **LFM 2.5 1.2B** (0.73 GB), **Qwen 3 1.7B** (1.11 GB), **Qwen 3.5 2B** (1.28 GB) | All 4 catalog models fit comfortably alongside HAOS + Whistle + Piper with `kv_cache_type = "q8_0"`. |
| **Raspberry Pi 5 (8 GB)** | 8 GB | **Qwen 3.5 4B** (2.74 GB), **Phi-4 Mini 3.8B** (2.49 GB), or **Qwen 3.5 9B** (5.68 GB with `q8_0` KV) | Use a **USB 3.0 / USB-C NVMe** stick plugged into a blue USB 3.0 port. |
| **Mini PC / Server (16 GB+)** | 16–32 GB | **Qwen 2.5 7B Instruct Q4** (great tool calling) | Fast prompt eval and reliable smart-home control. |
| **LAN Mac / GPU Desktop** | 16–64 GB | **7B–32B** | Best voice latency (50+ tok/s). HA on your Pi calls USBuddy over your local LAN. |

> **Tip for Raspberry Pi:** Set `kv_cache_type = "q8_0"` in `.usbuddy/runtime-prefs.toml` (or **Advanced tuning → Context memory → Balanced** in the chat UI) to cut context RAM usage nearly in half.

---

## Setup Path 1: Home Assistant OS (Raspberry Pi, HA Green/Yellow, Mini PC)

### Step 1: Mount the USBuddy stick in Home Assistant
1. Plug your USBuddy stick into a **USB 3.0** port on your Home Assistant machine.
2. In Home Assistant, go to **Settings → System → Storage**.
3. Under **Local Disk Storage**, select your USBuddy drive and mount it as **Media** (this mounts it at `/media/<drive-name>`).

### Step 2: Install the USBuddy Add-on

Click the button below to add this repository directly in Home Assistant Supervisor:

[![Open your Home Assistant instance and show the add add-on repository dialog with a pre-filled URL.](https://my.home-assistant.io/badges/supervisor_add_addon_repository.svg)](https://my.home-assistant.io/redirect/supervisor_add_addon_repository/?repository_url=https%3A%2F%2Fgithub.com%2Fskullzarmy%2FUSBuddy)

Or add it manually:
1. Open **Settings → Add-ons → Add-on Store → ⋮ → Repositories** and add `https://github.com/skullzarmy/USBuddy` (or copy `usbuddy-addon/` into `/addons/local/usbuddy/` via Samba/SSH).
2. Open the **USBuddy Local AI** add-on and click **Install**.
3. (Optional) Under **Configuration**, leave `drive_path` blank for automatic USBuddy stick detection, keep `preload_model: "auto"` so your first voice command is instant, and keep `idle_timeout_secs: 0` so the model stays warm.
4. Click **Start** and check the **Log** tab. You should see:
   `USBuddy Home Assistant mode active (Ollama + OpenAI compatible)`

### Step 3: Connect Ollama and Wyoming in Home Assistant (Zero HACS)

Use these one-click shortcuts (or open **Settings → Devices & Services → Add Integration**):

- **Ollama LLM (`:8765`):**
  [![Open your Home Assistant instance and start setting up a new integration.](https://my.home-assistant.io/badges/config_flow_start.svg)](https://my.home-assistant.io/redirect/config_flow_start/?domain=ollama)
- **Wyoming Protocol STT (`:10300`) & TTS (`:10200`):**
  [![Open your Home Assistant instance and start setting up a new integration.](https://my.home-assistant.io/badges/config_flow_start.svg)](https://my.home-assistant.io/redirect/config_flow_start/?domain=wyoming)

1. In the **Ollama** integration dialog, enter **`http://localhost:8765`** (or `http://127.0.0.1:8765` on HAOS, or `http://<lan-ip>:8765` if running USBuddy on another host on your LAN) and click **Submit**. This adds the Ollama server entry.
2. Open that **Ollama** entry under **Settings → Devices & Services → Ollama**, click **Add Conversation agent**, pick one of your downloaded models (for example `qwen3.5-0.8b-q4_k_m (downloaded)`), enable **Control Home Assistant** (Assist) for smart-home tool calling, and submit.
3. For voice, add **Wyoming Protocol** twice using `localhost` (or `127.0.0.1`): once for port `10300` (STT) and once for port `10200` (TTS).
4. Go to **Settings → Voice Assistants**, open **Home Assistant** (or click **+ Add assistant**), set **Conversation agent** to the Ollama agent you created in step 2, and select your Wyoming STT/TTS endpoints.

### Add-on Configuration Options

On the add-on's **Configuration** tab you can tune:

| Option | Default | Notes |
| --- | --- | --- |
| `drive_path` | `""` | Leave blank to auto-detect `current.json` under `/media`, `/share`, or `/mnt`, or set an explicit path such as `/media/AIstick`. |
| `preload_model` | `"auto"` | `"auto"` warms up the default model on boot, a specific catalog model ID pins that model, or `"none"` loads lazily on first request. |
| `context_length` | `4096` | Context window in tokens (`1024`–`65536`). `4096` fits comfortably on 4 GB Raspberry Pis; raise to `8192`–`16384` on 8 GB+ hosts. USBuddy steps down automatically if RAM is tight. |
| `kv_cache_type` | `"q8_0"` | `q8_0` (recommended) cuts context RAM nearly in half, `q4_0` saves more on 4 GB boards, `f16` uses full precision, `auto` selects `q8_0` on `< 8 GB` hosts. |
| `idle_timeout_secs` | `0` | `0` keeps the LLM pinned in RAM for instant Assist latency. Set `300`–`900` on tight 4 GB machines to release RAM between bursts. |
| `wyoming_stt_port` | `10300` | Wyoming STT TCP port (`0` disables STT). Update the Network port mapping if changed. |
| `wyoming_tts_port` | `10200` | Wyoming TTS TCP port (`0` disables TTS). Update the Network port mapping if changed. |
| `auto_install_integration` | `true` | Automatically installs/updates `custom_components/usbuddy` into your HA config directory (no manual copying or HACS required). Restart HA once after initial install. |
| `auto_update_stick` | `false` | Opt-in in-place stick updater (off by default to stay offline-only). Checks GitHub Releases on add-on startup, verifies `SHA256SUMS.txt`, atomically stages `versions/<new>/` + flips `current.json` with `previous` rollback, and boots the updated runtime without unplugging. |

---

## Setup Path 2: Linux Server / Raspberry Pi OS (HA Container or HA Core)

Mount your stick (e.g. `/mnt/usbuddy`) and launch USBuddy in headless Home Assistant mode:

```sh
/mnt/usbuddy/versions/$(sed -n 's/.*"active"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' /mnt/usbuddy/current.json | head -1)/bin/linux-arm64/usbuddy-runtime \
  serve \
  --drive /mnt/usbuddy \
  --bind 0.0.0.0 \
  --port 8765 \
  --headless \
  --homeassistant \
  --preload auto \
  --idle-timeout-secs 0
```

*(Replace `linux-arm64` with `linux-x64` on x86_64 servers.)*

To run it automatically on boot, install the included systemd unit:
```sh
sudo cp usbuddy-addon/systemd/usbuddy-ha.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now usbuddy-ha
```

Then in Home Assistant: **Settings → Devices & Services → Add Integration → Ollama** → enter `http://127.0.0.1:8765` (or `http://host.docker.internal:8765` / your host's LAN IP if HA is in Docker).

---

## Setup Path 3: Remote GPU Desktop / Mac Mini on Your LAN

If your Raspberry Pi is low on RAM or you want instant 50+ tok/s voice responses, plug the USBuddy stick into a Mac, Linux, or Windows machine with a GPU on the same local network:

```sh
usbuddy-runtime serve \
  --drive /Volumes/USBUDDY \
  --bind 0.0.0.0 \
  --port 8765 \
  --headless \
  --homeassistant \
  --preload auto \
  --idle-timeout-secs 0
```

Then in Home Assistant on your Pi: **Settings → Devices & Services → Add Integration → Ollama** → enter `http://<desktop-lan-ip>:8765`.

*(Or from the desktop chat UI, enable **Developer bridge** + **Home Assistant (Ollama API)** when running locally on the same machine.)*

---

## Security Posture

- **Off by default:** Home Assistant / Ollama routes return `404` unless explicitly enabled via `--homeassistant` or the UI toggle (`ha_enabled = true` in `.usbuddy/runtime-prefs.toml`).
- **Loopback by default:** `--bind` defaults strictly to `127.0.0.1`. Only pass `--bind 0.0.0.0` on a trusted private LAN or inside an isolated HA OS add-on network.
- **Anti-swap RAM gate stays enforced:** Even in Home Assistant mode, USBuddy refuses to load a model that would spill to swap on a 4 GB / 8 GB Raspberry Pi.
- **No cloud, no telemetry:** Prompts, smart-home entity states, and voice transcripts never leave your home network.
