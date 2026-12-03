# Offline Meeting Notes with Mimir

Pairing USBuddy with [Mimir](https://github.com/skullzarmy/Mimir) gives you a fully local meeting recorder, live transcript MCP server, and private LLM summarizer with no meeting bots joining your call and zero audio or transcript data leaving your machine.

## How the two tools connect

Mimir and USBuddy pair directly over local loopback protocols (no manual copy-pasting or file drops):

- **Mimir** captures dual-channel audio locally (`Host` mic + `System` audio with bleed suppression and optional `--diarize-mic`), transcribes on CPU via Whistle AI (`whistle.cact`, 16.9 MB via `libcactus`), and exposes your live and past sessions directly over **MCP** (`mimir mcp` / `POST /mcp`) and **loopback HTTP/SSE** (`/v1/sessions`, `/v1/live/stream`, `/v1/search`).
- **USBuddy** serves your local LLM from the USB stick over loopback (`http://127.0.0.1:8765`) using OpenAI (`/v1/*`) and Anthropic (`/v1/messages`) APIs via the **Developer bridge**.

Point any MCP-capable client (Claude Code, Continue, Cline, Roo Code, Cursor, Zed, Windsurf, or a local script) at **USBuddy** as the model provider and **Mimir** as the MCP tool server. Your local LLM reads transcripts directly through Mimir's MCP tools and writes structured summaries back into Mimir with `save_summary`.

## Step 1: Prepare your USBuddy stick

1. Open `usbuddy-installer-gui` in **Guided** mode.
2. Select **USBuddy x Mimir** as your goal and choose **This Computer** (or the laptop tier you travel with).
3. In **Your Recipe**, pick a model suited to your RAM:
   - **Qwen 3.5 9B Q4_K_M** (16 GB+ laptops): handles long transcripts and structured tool calls (`get_transcript` -> `save_summary`) cleanly.
   - **Gemma 4 12B Instruct Q4_K_M** (16–32 GB RAM with GPU offload): strong prose for executive recaps.
   - **Qwen 3.5 4B Q4_K_M** (8 GB laptops): lighter footprint when a browser, video call, and recorder are open simultaneously.
4. Click **Install Everything in Recipe**.

## Step 2: Pair Mimir MCP with USBuddy's local LLM bridge

1. **Register Mimir's MCP server** with your AI client:
   ```sh
   mimir fetch
   mimir connect
   ```
   `mimir connect` auto-registers `mimir mcp` (`stdio`) for Claude Desktop, Claude Code, Cursor, Gemini CLI, Antigravity, and Windsurf. For custom clients, configure `mimir mcp` over stdio or connect to Mimir's Streamable HTTP endpoint (`POST /mcp`) when running `mimir start --tail --serve`.

2. **Start USBuddy and enable the Developer bridge**:
   - Launch USBuddy from your stick (`USBuddy.command`, `USBuddy.bat`, or `./USBuddy.sh`).
   - Turn on **Developer bridge** in the sidebar and copy the bearer token.
   - Point your client's OpenAI base URL to `http://127.0.0.1:8765/v1` (or Anthropic base URL to `http://127.0.0.1:8765` for Claude Code; see [Editor Integration](EDITOR-INTEGRATION.md) for exact snippets).

3. **Capture and summarize directly through MCP**:
   Start recording from the CLI (`mimir start --tail --serve`), from `Mimir.app` / `mimir-desktop`, or by asking your assistant to call `start_session`. Then ask your local USBuddy-backed assistant to summarize the call. It calls Mimir's MCP tools directly:
   - `list_sessions` / `get_transcript` (`session_id: "latest"`, `view: "cleaned"`) to read the transcript
   - `get_live_transcript` to tail an active meeting in real time
   - `search_transcripts` to search across past calls via FTS5
   - `rename_session` / `rename_speaker` / `set_keywords` to tidy titles, speakers, and Whistle biasing terms
   - `save_summary` / `get_summary` to store and reuse summaries and action items directly on the Mimir session

## Scripted CLI / HTTP loopback workflow (no MCP client needed)

If you prefer a one-command terminal pipeline without an IDE or desktop client, pipe Mimir's latest transcript straight into USBuddy's loopback `/v1/chat/completions` endpoint (or query Mimir's local REST/SSE server at `/v1/sessions` and `/v1/live/stream`):

```sh
TOKEN="$(cat /Volumes/USBUDDY/.usbuddy/bridge-token)"
TRANSCRIPT="$(mimir latest --format md)"

curl -sS http://127.0.0.1:8765/v1/chat/completions \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d "$(jq -n --arg t "$TRANSCRIPT" '{
    model: "auto",
    messages: [
      {role: "system", content: "Summarize this meeting with key decisions, open questions, and owner-tagged action items."},
      {role: "user", content: $t}
    ]
  }')" | jq -r '.choices[0].message.content'
```

## Browser-only fallback (borrowed or locked-down laptop)

On a machine where no MCP client is installed, USBuddy's embedded chat UI still includes the **Mimir Meeting Notes** preset and an in-RAM document attachment handler if you want to inspect an exported transcript (`mimir export <uuid> --format md`) without touching the host disk. Turn on the [encrypted vault](CHAT-ON-THE-GO.md#protecting-saved-chats-with-the-encrypted-vault) if you keep saved notes on the stick across sessions.
