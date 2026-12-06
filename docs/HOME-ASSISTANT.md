# Home Assistant (Experimental)

Local Wyoming voice and Ollama LLM backend for Home Assistant from a single Rust binary (`usbuddy-runtime`).

## Two setups

| Setup | Services | Hardware | Expected latency |
| --- | --- | --- | --- |
| **Voice Host (STT + TTS)** | Wyoming STT (`:10300`) + TTS (`:10200`) + HA built-in Assist | HAOS (Pi 4/5, HA Green, Mini PC) or any LAN Linux PC | < 1s round-trip (~50 ms HA intents) |
| **LLM + Voice LAN Server** | Ollama (`:8765`) + Wyoming STT/TTS + System-1 (`/api/systemone`) | Discrete GPU Linux/Windows (8+ GB VRAM) or Apple Silicon Mac (16+ GB) | ~50 ms local commands, 1-3s LLM fallback (40-120+ tok/s) |

CPU-only LLM inference is typically 15-60s+ per Assist turn due to system RAM bandwidth; use Voice Host mode on CPU-only boxes and a discrete GPU or Apple Silicon Mac for local LLMs.

## Endpoints

| Service | Port | Home Assistant integration |
| --- | --- | --- |
| **STT** | `:10300` (Wyoming TCP) | Built-in **Wyoming Protocol** (Whistle 17 MB, Whisper, Moonshine, SenseVoice) |
| **TTS** | `:10200` (Wyoming TCP) | Built-in **Wyoming Protocol** (Piper, Kokoro) |
| **LLM** | `:8765` (Ollama HTTP + OpenAI `/v1`) | Built-in **Ollama** integration |
| **System-1** | `:8765` (`/api/systemone`) | Companion `custom_components/usbuddy` (`usbuddy.decide`, `usbuddy.sync_keywords`) |

---

## Linux LAN server (`/opt/usbuddy` + `systemd`)

Run the interactive wizard:

```sh
curl -fsSL https://raw.githubusercontent.com/skullzarmy/USBuddy/main/contrib/linux-lan/install-ha-service.sh -o install-ha-service.sh
sudo bash install-ha-service.sh
```

Unattended installs:

```sh
# Discrete GPU host (LLM + Voice)
sudo bash install-ha-service.sh --yes \
  --dir /opt/usbuddy \
  --gpu cuda \
  --models qwen3.5-9b-q4_k_m,qwen2.5-7b-instruct-q4_k_m \
  --preload qwen3.5-9b-q4_k_m \
  --stt whisper-small-en \
  --tts kokoro-en-v0_19 \
  --ctx 24576

# CPU-only host (Voice only: STT + TTS)
sudo bash install-ha-service.sh --yes \
  --dir /opt/usbuddy \
  --gpu cpu \
  --model none \
  --stt whistle-multilingual \
  --tts piper-en-us-lessac-medium

# In-place update
sudo bash install-ha-service.sh --update

# Live logs
journalctl -u usbuddy-ha -f
```

UFW firewall rule (if enabled):

```sh
sudo ufw allow from <ha-ip> to any port 8765,10200,10300 proto tcp
```

---

## Apple Silicon Mac or Windows GPU host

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

---

## Home Assistant OS add-on

Run directly on HAOS (Pi 4/5, HA Green, Mini PC) as a zero-Python Wyoming STT/TTS voice host off a mounted USBuddy drive:

1. Mount your exFAT drive as **Media** in **Settings -> System -> Storage -> Local Disk Storage**.
2. Add the repository:

[![Add USBuddy Add-on Repository to Home Assistant](https://my.home-assistant.io/badges/supervisor_add_addon_repository.svg)](https://my.home-assistant.io/redirect/supervisor_add_addon_repository/?repository_url=https%3A%2F%2Fgithub.com%2Fskullzarmy%2FUSBuddy)

3. Install and start **USBuddy Local AI** (`host_network: true`, dual-stack IPv4/IPv6).

See [usbuddy-addon/DOCS.md](../usbuddy-addon/DOCS.md) for add-on options.

---

## Connect Home Assistant

Replace `<host>` with your LAN IP (or `localhost` for the HAOS add-on).

### Wyoming Voice (STT + TTS)
1. **Settings -> Devices & Services -> Add Integration -> Wyoming Protocol**.
2. STT: Host `<host>` (bare IP, no `http://`), Port `10300`.
3. TTS: Host `<host>`, Port `10200`.

### Ollama LLM (GPU / Apple Silicon hosts)
1. **Settings -> Devices & Services -> Add Integration -> Ollama** -> `http://<host>:8765`.
2. Open the Ollama entry -> **Add Conversation agent** -> select your model -> enable **Control Home Assistant**.
3. Prompt:

```text
You are a fast, local Home Assistant voice assistant.
When asked to control a device, scene, timer, or check home state, call the provided Home Assistant tools immediately instead of saying you did it.
Only reference devices, areas, and states listed in the context. Never invent entities or guess results.
Reply in 1-2 short plain-text sentences meant to be spoken aloud. No markdown, asterisks, bullet lists, or emojis, and never narrate tool calls.
```

### Assist Pipeline
1. **Settings -> Voice Assistants** -> select your assistant.
2. Assign Wyoming STT (`:10300`) and TTS (`:10200`).
3. **Voice only:** keep **Home Assistant** as Conversation agent.
4. **With LLM:** select your Ollama agent and keep **Prefer handling commands locally** enabled.

---

## Companion integration (`usbuddy.decide`, `usbuddy.sync_keywords`)

Auto-installed by the HAOS add-on (`auto_install_integration: true`), or install via HACS for LAN setups:

[![Open repository in HACS](https://my.home-assistant.io/badges/hacs_repository.svg)](https://my.home-assistant.io/redirect/hacs_repository/?owner=skullzarmy&repository=USBuddy&category=integration)
[![Add USBuddy integration](https://my.home-assistant.io/badges/config_flow_start.svg)](https://my.home-assistant.io/redirect/config_flow_start/?domain=usbuddy)

- `usbuddy.sync_keywords`: pushes HA area and entity names to Whistle STT keyword biasing.
- `usbuddy.decide`: runs `Choice` / `Score` / `Noul` decisions on `Laya` or `Liquid d1-omni` (with optional `camera_entity` snapshots):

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
