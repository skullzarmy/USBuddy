# USBuddy Local AI (Experimental)

Runs `usbuddy-runtime` directly off your mounted USBuddy USB stick inside Home Assistant OS, exposing:

- **Ollama & OpenAI LLM API** on port `8765`
- **Wyoming STT** (Whistle / whisper.cpp / Moonshine / SenseVoice) on port `10300`
- **Wyoming TTS** (Piper / Kokoro) on port `10200`

## Setup

1. Mount your prepared USBuddy stick under **Settings -> System -> Storage -> Local Disk Storage** as **Media**.
2. Start this add-on. Leave `drive_path` empty to auto-detect the stick under `/media/`.
3. Add the built-in **Ollama** integration pointing at `http://localhost:8765` (or the add-on hostname).
4. Add the built-in **Wyoming Protocol** integration twice: port `10300` for STT and port `10200` for TTS.

Full guide: [docs/HOME-ASSISTANT.md](https://github.com/skullzarmy/USBuddy/blob/main/docs/HOME-ASSISTANT.md)
