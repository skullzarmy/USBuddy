# Editor Bridge & Local Privacy MCP

Connect local coding editors over OpenAI/Anthropic loopback APIs, or keep sensitive files local while using a cloud agent via stdio MCP.

## Developer bridge (OpenAI `/v1` & Anthropic `/v1/messages`)

Off by default. Toggle **Developer bridge** on in the USBuddy Chat sidebar (no restart required).

### Endpoints (`127.0.0.1:8765`)

| Route | Protocol |
| --- | --- |
| `GET /v1/models` | OpenAI model list |
| `POST /v1/chat/completions` | OpenAI chat (streaming + tool calling) |
| `POST /v1/completions` | OpenAI raw completions |
| `POST /v1/messages` | Anthropic Messages API (Claude Code compatible) |

- **Auth:** `Authorization: Bearer <token>` or `x-api-key: <token>`. Token generates on first enable in `.usbuddy/bridge-token` and can be rotated from the sidebar.
- **Origin guard:** accepts requests with no `Origin` header (editors, CLI tools, extension hosts) or exact loopback origin (`http://127.0.0.1:8765` / `http://localhost:8765`).
- **Auto-load:** naming a model in the request starts or swaps `llama-server` under the GGUF RAM gate (`--jinja` enabled, default `bridge_ctx_tokens = 16384`).

### Client compatibility

| Client | Base URL / Setup | Notes |
| --- | --- | --- |
| **Continue** (VS Code / JetBrains) | `http://127.0.0.1:8765/v1` | Chat, edit, tool calling |
| **Cline / Roo Code** | `http://127.0.0.1:8765/v1` | Agentic tool calling; use 16k-32k context + `Q8_0` KV |
| **VS Code Copilot Chat BYOK** | `http://127.0.0.1:8765/v1` | Custom OpenAI-compatible provider |
| **Zed** | `http://127.0.0.1:8765/v1` | `openai_compatible` provider |
| **Claude Code** | `ANTHROPIC_BASE_URL=http://127.0.0.1:8765` | Uses `/v1/messages` + `ANTHROPIC_AUTH_TOKEN` |
| **Aider / curl / CLI tools** | `OPENAI_BASE_URL=http://127.0.0.1:8765/v1` | Standard OpenAI client |
| **Cursor / Windsurf** | Install Continue, Cline, or Roo Code extension | Cursor's built-in base-URL override routes through cloud servers and rejects `127.0.0.1` |

*(Tip: avoid abliterated models for agentic tool calling; several break `<tool_call>` formatting even when their template declares tools. Standard instruct/coding models like `Qwen 3 Coder 30B-A3B`, `Devstral Small 2 24B`, and `Qwen 2.5 Coder 7B` emit valid `tool_calls`.)*

## Local Privacy MCP (`usbuddy-runtime mcp`)

Keep private logs, customer data, or internal code on your machine while driving a cloud agent (Claude Code, Cline, Continue, Zed):

```sh
usbuddy-runtime mcp --drive /Volumes/USBUDDY
```

Exposes three stdio MCP tools backed by your local model:
- `summarize_locally`
- `redact_locally`
- `classify_locally`

Example MCP server entry:

```json
{
  "mcpServers": {
    "usbuddy": {
      "command": "/Volumes/USBUDDY/versions/0.1.15/bin/macos-arm64/usbuddy-runtime",
      "args": ["mcp", "--drive", "/Volumes/USBUDDY"]
    }
  }
}
```

## Browser side panel extension

An unpacked Manifest V3 extension (`activeTab` only, loopback `127.0.0.1:8765`) lives in [`extensions/browser/`](../extensions/browser/README.md).
