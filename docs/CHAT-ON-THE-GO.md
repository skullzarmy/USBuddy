# Portable Chat on the Go

Carry your own models, prompts, and optional reference libraries on a USB drive, then run them on any 64-bit Mac, Linux, or Windows machine without installing software onto the host.

## How a session works

Double-clicking the launcher on the stick starts `usbuddy-runtime` on `127.0.0.1:8765`, opens the embedded web UI in the host's default browser, and spawns `llama-server` on `127.0.0.1:8766` when you load a model.

During an active chat session, USBuddy does not write to the host disk or to the USB drive. Both processes exit when you quit. See [Host Footprint](FOOTPRINT.md) for the exact scope of what the runtime controls versus what the host OS logs on its own.

## RAM-fit gate and KV cache precision

Swapping model weights to host disk leaks conversation data onto the machine you're borrowing and crushes token speed. Before launching `llama-server`, USBuddy reads the target GGUF header directly to compute exact KV-cache bytes per token, adds runtime overhead, and checks free RAM:

- **Green (Fits):** loads normally with comfortable headroom.
- **Yellow (Tight):** loads with a visible warning.
- **Red (Too big):** refused outright so weights never spill to swap.

On 16 GB laptops, switching **KV cache precision** in the chat sidebar from `F16` to `Q8_0` or `Q4_0` cuts context memory roughly in half or to a quarter, unlocking 16k to 32k context windows without bypassing the anti-swap gate.

## Chat features built into the UI

- **Reasoning blocks:** models that emit `<think>` traces render collapsible reasoning sections above the final answer.
- **Live telemetry strip:** shows real-time tokens per second (`tok/s`) and the active compute backend (Metal, CUDA, Vulkan, ROCm, or CPU).
- **Message editing and regeneration:** edit any earlier prompt and resend, or regenerate a reply without starting a new thread.
- **Vision attachments:** catalog entries that include a SHA256-verified `mmproj` projector (such as Qwen 3.5 4B/9B and Gemma 4 12B/26B) accept image drops directly in chat.
- **Speculative decoding:** pair a compatible draft model (`-md`) gated by a combined RAM-fit check.
- **Plaintext prompt presets:** drop `.md` or `.toml` files into `.usbuddy/prompts/` on the stick to create reusable system personas.

## Working with private documents in RAM

Attach PDFs, Markdown files, CSVs, log dumps, or source files straight from the chat composer. Text extraction and BM25 chunk retrieval happen strictly in RAM. Nothing is written to `/tmp`, the host home folder, or the USB drive, and the index disappears when you close the session.

## Offline knowledge packs (`.zim`)

If you work off-grid or on flights, drop Kiwix `.zim` archives (such as Wikipedia Mini, WikiMed, or DevDocs) into the `knowledge/` directory at the root of your stick. Toggle **Offline Knowledge** in the chat bar to ground answers against local articles with no vector database or background indexing service.

## Local voice dictation in the browser

When any speech-to-text engine and model are installed on the stick (for example, Whistle at 16.9 MB), the chat composer automatically adds a microphone button. Audio is captured as 16 kHz WAV in the browser, sent to `POST /api/voice/transcribe` on loopback, and transcribed locally in `/dev/shm` or OS temp memory.

## Protecting saved chats with the encrypted vault

Saved chats, API bridge tokens, and history stay on the USB stick. If you want protection against losing the physical drive, enable the optional **on-drive vault** in the UI:

- Key derivation uses **Argon2id**.
- Encryption uses **XChaCha20-Poly1305** with per-file domain-separated AAD.
- Keys are zeroized in memory on manual lock, idle model unload, or process exit.
- Non-sensitive configuration (`runtime-prefs.toml`, `license-prefs.toml`) remains plaintext so you can inspect it directly.

## Bringing your own weights

You are not limited to the curated 28-model catalog. Copy any `.gguf` file into `models/` on the drive and USBuddy discovers it automatically as a community model. Uncensored weights, abliterated variants, domain-specific finetunes, or experimental quants all run under the same RAM-fit gate without extra guardrails.
