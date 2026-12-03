# Offline Meeting Notes with Mimir

Pairing USBuddy with [Mimir](https://github.com/skullzarmy/Mimir) gives you a fully local meeting recorder, live transcript MCP server, and private LLM summarizer built directly into USBuddy Chat, with no meeting bots joining your call and zero audio or transcript data leaving your machine.

## How USBuddy Chat talks directly to Mimir

USBuddy includes a built-in **Mimir MCP client** right inside `usbuddy-runtime` and the embedded chat UI:

- **Automatic local MCP discovery:** When you launch USBuddy, it checks for Mimir's local loopback HTTP MCP endpoint (`POST http://127.0.0.1:7331/mcp` using Mimir's `0600` bearer token at `<mimir_data_dir>/api.token`) and automatically falls back to stdio MCP (`mimir mcp`) if Mimir's HTTP server is not running.
- **No manual file exports:** Open **Mimir Meetings** from the USBuddy Chat sidebar or the **Mimir** button in the composer toolbar to start/stop recordings, search past calls (`search_transcripts`), pull live utterances (`get_live_transcript`), or load any session transcript (`get_transcript`) straight into RAM.
- **One-click summarize and save back to Mimir:** Click **Summarize** on any session to pull its transcript via MCP, switch to the **Mimir Meeting Notes** preset, and run your local LLM. Click **Save summary to Mimir** directly on USBuddy's reply to persist the summary and action items back into Mimir via `save_summary`.

## Step 1: Prepare your USBuddy stick

1. Open `usbuddy-installer-gui` in **Guided** mode.
2. Select **USBuddy x Mimir** as your goal and choose **This Computer** (or the laptop tier you travel with).
3. In **Your Recipe**, pick a model suited to your RAM:
   - **Qwen 3.5 9B Q4_K_M** (16 GB+ laptops): handles long transcripts and structured action items cleanly.
   - **Gemma 4 12B Instruct Q4_K_M** (16–32 GB RAM with GPU offload): strong prose for executive recaps.
   - **Qwen 3.5 4B Q4_K_M** (8 GB laptops): lighter footprint when a browser, video call, and recorder are open simultaneously.
4. Click **Install Everything in Recipe**.

## Step 2: Run Mimir and summarize directly in USBuddy Chat

1. Install Mimir and download Whistle AI (`whistle.cact`, 16.9 MB):
   ```sh
   mimir fetch
   mimir start --tail --serve
   ```
   *(Or launch `Mimir.app` / `mimir-desktop`; USBuddy Chat detects either the local HTTP MCP server on `127.0.0.1:7331` or the `mimir` binary on your `PATH`.)*
2. Launch USBuddy from your stick (`USBuddy.command`, `USBuddy.bat`, or `./USBuddy.sh`) and start your local model.
3. Click **Open Mimir sessions** in the sidebar (or **Mimir** above the chat input):
   - Start or stop local dual-channel recording right from USBuddy Chat (with optional room diarization).
   - Pull live utterances mid-call with **Pull live transcript** and refresh anytime with the refresh icon on the active Mimir pill.
   - Search across all past transcripts (FTS5) or pick any recent session and click **Load in chat** or **Summarize**.
4. When USBuddy finishes generating the summary, click **Save summary to Mimir** on the message to write it back into Mimir's local database via `save_summary`.

## Optional: Using external MCP clients or scripts

If you also use an editor or CLI agent alongside USBuddy Chat:
- Run `mimir connect` to register `mimir mcp` with Claude Code, Cursor, Continue, Cline, Windsurf, or Gemini CLI, and turn on USBuddy's **Developer bridge** (`http://127.0.0.1:8765/v1` or `/v1/messages`; see [Editor Integration](EDITOR-INTEGRATION.md)).
- Or pipe `mimir latest --format md` straight into `http://127.0.0.1:8765/v1/chat/completions` for automated shell workflows.

If you keep saved chats on the stick across sessions, enable the [encrypted vault](CHAT-ON-THE-GO.md#protecting-saved-chats-with-the-encrypted-vault) so notes stay protected if the drive is misplaced.
