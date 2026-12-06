# Chat on the Go

Run your own models, prompts, and reference libraries on any 64-bit Mac, Linux, or Windows machine with zero host installation.

## Session lifecycle

Launching from the drive starts `usbuddy-runtime` on `127.0.0.1:8765`, opens the embedded web UI in the default browser, and spawns `llama-server` on `127.0.0.1:8766` when you load a model. Both processes exit when you quit. See [Host Footprint](FOOTPRINT.md) for persistence boundaries.

## RAM gate and KV cache

Before starting `llama-server`, USBuddy parses exact KV-cache geometry from the GGUF header and checks available RAM:

- **Green:** loads with headroom.
- **Yellow:** loads with a tight-RAM warning.
- **Red:** blocked so model weights do not spill into swap.

Switching **KV cache precision** in the sidebar from `F16` to `Q8_0` or `Q4_0` cuts context RAM roughly in half or to a quarter, opening 16k-32k context windows on 16 GB laptops.

## Built-in tools

- **Reasoning blocks:** `<think>` traces collapse above the reply.
- **Live telemetry:** real-time `tok/s` and active compute backend (Metal, CUDA, Vulkan, ROCm, CPU).
- **Edit and regenerate:** revise any earlier prompt or re-run a reply in place.
- **Vision:** drag images directly into chat on models with an `mmproj` projector (Qwen 3.5 4B/9B, Gemma 4 12B/26B).
- **Speculative decoding:** pair a draft model (`-md`) under a combined RAM check.
- **Prompt presets:** drop `.md` or `.toml` files into `.usbuddy/prompts/`.

## In-RAM documents

Attach PDFs, Markdown, CSVs, logs, or source files in the composer. Extraction and BM25 chunk retrieval stay in RAM and clear when the session closes.

## Offline knowledge (`.zim`)

Drop Kiwix `.zim` archives (Wikipedia Mini, WikiMed, DevDocs) into `knowledge/` on the stick and toggle **Offline Knowledge** in the composer.

## Local dictation

Install any STT pack (such as Whistle, 17 MB) to add a microphone button to the composer. Audio captures as 16 kHz WAV and transcribes locally via `POST /api/voice/transcribe`.

## Encrypted vault

Enable the on-drive vault in settings to encrypt saved chats and bridge tokens with **Argon2id** + **XChaCha20-Poly1305**. Keys zeroize on lock, idle unload, or exit.

## Custom `.gguf` weights

Drop any `.gguf` file into `models/` on the drive. USBuddy discovers it automatically and runs it under the same RAM gate.
