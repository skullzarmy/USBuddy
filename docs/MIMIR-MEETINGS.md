# Offline Meeting Notes with Mimir

Pairing USBuddy with [Mimir](https://github.com/skullzarmy/Mimir) gives you a completely offline meeting recorder and summarizer with no meeting bots joining your call and no audio leaving your machine.

## How the two tools fit together

- **Mimir** captures dual-channel audio locally (your microphone plus system audio) and transcribes calls on-device using **Whistle AI** with zero telemetry.
- **USBuddy** runs the local language model from your USB stick, includes the built-in **Mimir Meeting Notes** persona, and summarizes transcripts strictly in RAM.

## Setting up a Mimir stick

1. Open `usbuddy-installer-gui` in **Guided** mode.
2. Select **USBuddy x Mimir** as your goal and choose **This Computer** (or the laptop tier you travel with).
3. In **Your Recipe**, pick your summarizer model and local STT engine:
   - **Qwen 3.5 9B Q4_K_M** (default on 16 GB+ laptops): handles long transcripts well and produces clean structured action items.
   - **Gemma 4 12B Instruct Q4_K_M**: strong prose for executive recaps when you have 16 to 32 GB RAM and GPU offload.
   - **Qwen 3.5 4B Q4_K_M**: lighter footprint for 8 GB laptops when a browser, video call, and recorder are all open at once.
   - **Whistle (16.9 MB)** for speech-to-text, or **Whisper Small / Large-v3 Turbo** if you prefer higher accuracy on noisy audio and have spare CPU/GPU cycles.
4. Click **Install Everything in Recipe**.

## Recording and summarizing a call

Start Mimir before your meeting:

```sh
mimir start --tail
```

When the call wraps up:

1. Launch USBuddy from your stick (`USBuddy.command`, `USBuddy.bat`, or `./USBuddy.sh`).
2. Select the built-in **Mimir Meeting Notes** preset from the prompt selector.
3. Drop the transcript file into the chat composer (it loads into RAM via the in-memory document handler, never copied onto the host disk).
4. Ask for your summary, open questions, decisions, and owner-tagged action items.

If you want to keep meeting summaries on the stick across sessions, turn on the [encrypted vault](CHAT-ON-THE-GO.md#protecting-saved-chats-with-the-encrypted-vault) so transcripts and notes stay protected if the drive is misplaced.
