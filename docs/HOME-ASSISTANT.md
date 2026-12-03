# Home Assistant Integration (Experimental)

> **Experimental:** Home Assistant headless appliance mode, the HAOS add-on, and pure-Rust Wyoming STT/TTS voice servers are currently marked **Experimental** (`HA_EXPERIMENTAL = true`) while undergoing live Raspberry Pi / HAOS hardware testing.

Plug your USBuddy stick into a **Raspberry Pi**, **Home Assistant Green/Yellow**, **Mini PC**, or **LAN desktop** and use it as a 100% local, offline **LLM + Voice (STT & TTS)** appliance for **Home Assistant Assist** — including smart-home **tool calling** (*"turn off the kitchen lights"*, *"what's the living room temperature?"*) with zero cloud accounts and zero HACS custom components required.

USBuddy speaks:
- **Home Assistant's native Ollama API** (`/api/tags`, `/api/show`, `/api/chat`, `/api/generate`, `/api/version`) + **OpenAI `/v1`** API on port **`8765`**
- **Home Assistant's native Wyoming Protocol (TCP)** for local voice:
  - **Wyoming STT** on port **`10300`**: **Whistle** (Cactus Compute, 16.9 MB CPU-native with keyword biasing), **whisper.cpp**, and **sherpa-onnx** (**Moonshine**, **SenseVoice**)
  - **Wyoming TTS** on port **`10200`**: **Piper** neural ONNX voices and **Kokoro** (via `sherpa-onnx`, 11–53 voices)

---

## Local Voice Stack (Wyoming STT & TTS)

Install voice engines & models onto your stick via the **Installer GUI → 3 · Voice**, **TUI**, or **CLI**:

```sh
# Recommended Raspberry Pi stack: Whistle STT (16.9 MB) + Piper TTS (63 MB)
usbuddy-installer-cli profile set /Volumes/USBUDDY home-assistant
usbuddy-installer-cli voice install-engine /Volumes/USBUDDY whistle --target linux-arm64
usbuddy-installer-cli voice install-engine /Volumes/USBUDDY piper --target linux-arm64
usbuddy-installer-cli voice download /Volumes/USBUDDY whistle-multilingual
usbuddy-installer-cli voice download /Volumes/USBUDDY piper-en-us-lessac-medium

# Optional: add whisper.cpp or sherpa-onnx (Kokoro TTS / Moonshine / SenseVoice)
usbuddy-installer-cli voice install-engine /Volumes/USBUDDY sherpa-onnx --target linux-arm64
usbuddy-installer-cli voice download /Volumes/USBUDDY kokoro-en-v0_19
```

In Home Assistant, go to **Settings → Devices & Services → Add Integration → Wyoming Protocol**:
- **Speech-to-Text (Whistle / Whisper / Moonshine):** `<usbuddy-host>` port **`10300`**
- **Text-to-Speech (Piper / Kokoro):** `<usbuddy-host>` port **`10200`**

Then select USBuddy for **Conversation agent**, **Speech-to-text**, and **Text-to-speech** under **Settings → Voice Assistants → Assist**!

---

## USBuddy × Mimir (100% Local Meeting Notes)

Pair USBuddy with **[Mimir](https://github.com/skullzarmy/Mimir)** (dual-channel mic + system audio meeting transcription powered by **Whistle AI**) for a 100% local, zero-telemetry Fathom alternative:
1. Choose **USBuddy × Mimir (Meeting Notes)** in the installer (or run `usbuddy-installer-cli profile set <drive> mimir-meetings`).
2. Record calls locally with Mimir (`mimir start --tail`).
3. Select the built-in **Mimir Meeting Notes** persona in USBuddy Chat, drop your Mimir transcript in (RAM-only), and generate summaries, key decisions, and action items offline.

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
| **Raspberry Pi 4 / 5 (4 GB)** | 4 GB | Drop-in **1.5B–3B Q4** (e.g. `Qwen2.5-3B-Instruct-Q4_K_M.gguf`, `Llama-3.2-3B-Instruct-Q4_K_M.gguf`) | 7B models will be refused by the anti-swap RAM gate on 4 GB. |
| **Raspberry Pi 5 (8 GB)** | 8 GB | **3B Q4** (snappy voice) or **7B Q4** with `kv_cache_type = "q8_0"` | Use a **USB 3.0 / USB-C NVMe** stick plugged into a blue USB 3.0 port. |
| **Mini PC / Server (16 GB+)** | 16–32 GB | **Qwen 2.5 7B Instruct Q4** (great tool calling) | Fast prompt eval and reliable smart-home control. |
| **LAN Mac / GPU Desktop** | 16–64 GB | **7B–32B** | Best voice latency (50+ tok/s) — HA on your Pi calls USBuddy over your local LAN. |

> **Tip for Raspberry Pi:** Set `kv_cache_type = "q8_0"` in `.usbuddy/runtime-prefs.toml` (or **Advanced tuning → Context memory → Balanced** in the chat UI) to cut context RAM usage nearly in half.

---

## Setup Path 1: Home Assistant OS (Raspberry Pi, HA Green/Yellow, Mini PC)

### Step 1 — Mount the USBuddy stick in Home Assistant
1. Plug your USBuddy stick into a **USB 3.0** port on your Home Assistant machine.
2. In Home Assistant, go to **Settings → System → Storage**.
3. Under **Local Disk Storage**, select your USBuddy drive and mount it as **Media** (this mounts it at `/media/<drive-name>`).

### Step 2 — Install the USBuddy Add-on
1. Copy `integrations/homeassistant/usbuddy/` into `/addons/local/usbuddy/` on your HA host (via Samba/SSH), **or** add this repository in **Settings → Add-ons → Add-on Store → ⋮ → Repositories**:
   `https://github.com/skullzarmy/USBuddy`
2. Open the **USBuddy Local AI** add-on and click **Install**.
3. (Optional) Under **Configuration**, leave `drive_path` blank for automatic USBuddy stick detection, keep `preload_model: "auto"` so your first voice command is instant, and keep `idle_timeout_secs: 0` so the model stays warm.
4. Click **Start** and check the **Log** tab — you should see:
   `USBuddy Home Assistant mode active (Ollama + OpenAI compatible)`

### Step 3 — Connect Home Assistant Assist (Zero HACS!)
1. Go to **Settings → Devices & Services → Add Integration**.
2. Search for **Ollama** (the official built-in integration) and select it.
3. Enter the URL:
   - **`http://local-usbuddy:8765`** (when using the local add-on)
   - *(or `http://127.0.0.1:8765` if running directly on the same host)*
4. Click **Submit** — Home Assistant automatically discovers every model on your USBuddy stick.
5. Go to **Settings → Voice Assistants**, open your Assist pipeline, set **Conversation agent** to **Ollama**, pick your model, and check **Control Home Assistant** to enable local tool calling.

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
sudo cp integrations/homeassistant/usbuddy/systemd/usbuddy-ha.service /etc/systemd/system/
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
