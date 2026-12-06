# Offline Meeting Notes with Mimir

Local call recording, live transcripts, and private summaries inside USBuddy Chat using [Mimir](https://github.com/skullzarmy/Mimir) over local MCP. No meeting bots, no cloud audio.

## Setup

1. Install Mimir and fetch Whistle (`whistle.cact`, 17 MB):
   ```sh
   mimir fetch
   mimir start --tail --serve
   ```
2. Launch USBuddy (`USBuddy.command`, `USBuddy.bat`, or `./USBuddy.sh`) and load a model (`Qwen 3.5 9B` or `Gemma 4 12B` on 16 GB+ laptops; `Qwen 3.5 4B` on 8 GB).

USBuddy connects automatically to Mimir's loopback HTTP MCP (`http://127.0.0.1:7331/mcp`) or falls back to stdio (`mimir mcp`).

## In USBuddy Chat

Open **Mimir Meetings** from the sidebar or composer toolbar:

- Start and stop dual-channel recording locally.
- Pull live utterances mid-call (`get_live_transcript`) and refresh in place.
- Search past calls (`search_transcripts`) or load any session (`get_transcript`) into RAM.
- Click **Summarize** to run the **Mimir Meeting Notes** preset, then **Save summary to Mimir** (`save_summary`) to write action items back to Mimir's local database.

## CLI and editor workflows

- Register `mimir mcp` with external editors (`mimir connect`) and turn on USBuddy's **Developer bridge** (`http://127.0.0.1:8765/v1`; see [Editor Integration](EDITOR-INTEGRATION.md)).
- Pipe `mimir latest --format md` directly into `http://127.0.0.1:8765/v1/chat/completions`.
- Enable the [encrypted vault](CHAT-ON-THE-GO.md#encrypted-vault) to protect saved meeting notes on the drive.
