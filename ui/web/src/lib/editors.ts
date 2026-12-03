// Copy-paste setup for pointing a coding assistant at the USBuddy bridge.
//
// Pure functions over a BridgeConfig so they can be unit-tested without a
// running runtime. See docs/EDITOR-INTEGRATION.md for why the protocol is an
// OpenAI-compatible /v1 endpoint rather than MCP.

// Single toggle for Home Assistant experimental badge in the Web UI.
// Flip to `false` once live HA hardware testing is complete.
export const HA_EXPERIMENTAL = true;

export interface BridgeConfig {
    baseUrl: string;
    token: string;
    model: string;
    ctxTokens: number;
}

export interface EditorTarget {
    id: string;
    label: string;
    /// Where the snippet goes, or what the user is clicking through.
    where: string;
    /// Syntax hint for the code block; null when the target is steps-only.
    language: string | null;
    steps: string[];
    snippet: ((cfg: BridgeConfig) => string) | null;
    /// False when the target's config format has nowhere to put the API key —
    /// the editor prompts for it separately. Such targets must say so in
    /// `steps`, or the user pastes the config and wonders why they get a 401.
    tokenInSnippet: boolean;
    /// Set when the target cannot reach localhost at all. Rendered as a
    /// warning instead of instructions.
    blocked?: string;
}

export const EDITOR_TARGETS: EditorTarget[] = [
    {
        id: "continue",
        tokenInSnippet: true,
        label: "Continue",
        where: "~/.continue/config.yaml",
        language: "yaml",
        steps: ["Add USBuddy under `models:`, then pick it in the Continue model dropdown."],
        snippet: (c) =>
            [
                "models:",
                "  - name: USBuddy",
                "    provider: openai",
                `    model: ${c.model}`,
                `    apiBase: ${c.baseUrl}`,
                `    apiKey: ${c.token}`,
                "    roles: [chat, edit, apply]",
                "    defaultCompletionOptions:",
                `      contextLength: ${c.ctxTokens}`,
            ].join("\n"),
    },
    {
        id: "cline",
        tokenInSnippet: false,
        label: "Cline / Roo Code",
        where: "Extension settings → API Provider",
        language: null,
        steps: [
            'Set API Provider to "OpenAI Compatible".',
            "Base URL: paste the endpoint above.",
            "API Key: paste the token above.",
            "Model ID: type the model name exactly as shown.",
            "Works the same inside Cursor, Windsurf, and other VS Code forks.",
        ],
        snippet: null,
    },
    {
        id: "vscode",
        tokenInSnippet: true,
        label: "VS Code (Copilot Chat)",
        where: "chatLanguageModels.json",
        language: "json",
        steps: [
            'Run "Chat: Manage Language Models" from the Command Palette.',
            "Add Models → Custom Endpoint → API type: Chat Completions.",
            "VS Code opens chatLanguageModels.json — paste this in.",
            "Pick USBuddy in the chat model dropdown.",
        ],
        // `url` is the full chat-completions path, not the base URL — VS Code
        // does not append it. maxInputTokens tracks the bridge's context
        // setting; leaving it higher lets VS Code overrun the loaded model.
        snippet: (c) =>
            JSON.stringify(
                [
                    {
                        name: "USBuddy",
                        vendor: "customendpoint",
                        apiKey: c.token,
                        apiType: "chat-completions",
                        models: [
                            {
                                id: c.model,
                                name: `USBuddy ${c.model}`,
                                url: `${c.baseUrl}/chat/completions`,
                                toolCalling: true,
                                vision: false,
                                maxInputTokens: c.ctxTokens,
                                maxOutputTokens: 4096,
                            },
                        ],
                    },
                ],
                null,
                2,
            ),
    },
    {
        id: "zed",
        tokenInSnippet: false,
        label: "Zed",
        where: "settings.json",
        language: "json",
        steps: [
            "Add the provider, then select USBuddy in the agent panel's model picker.",
            "Zed keeps API keys out of settings.json — paste the token when the agent panel asks for it.",
        ],
        snippet: (c) =>
            JSON.stringify(
                {
                    language_models: {
                        openai_compatible: {
                            USBuddy: {
                                api_url: c.baseUrl,
                                available_models: [
                                    {
                                        name: c.model,
                                        display_name: `USBuddy ${c.model}`,
                                        max_tokens: c.ctxTokens,
                                    },
                                ],
                            },
                        },
                    },
                },
                null,
                2,
            ),
    },
    {
        id: "claude-code",
        tokenInSnippet: true,
        label: "Claude Code",
        where: "Your shell (Anthropic /v1/messages)",
        language: "bash",
        steps: [
            "USBuddy's bridge also speaks Anthropic's /v1/messages API.",
            "Export these env vars and run `claude` — prompts stay 100% local on the stick.",
        ],
        snippet: (c) => {
            const origin = c.baseUrl.replace(/\/v1\/?$/, "");
            return [
                `# Serves Anthropic Messages API at ${c.baseUrl}/messages`,
                `export ANTHROPIC_BASE_URL=${origin}`,
                `export ANTHROPIC_API_KEY=${c.token}`,
                `export ANTHROPIC_MODEL=${c.model}`,
                "",
                "claude",
            ].join("\n");
        },
    },
    {
        id: "home-assistant",
        tokenInSnippet: false,
        label: HA_EXPERIMENTAL ? "Home Assistant (Experimental)" : "Home Assistant",
        where: "Settings → Devices & Services → Add Integration → Ollama & Wyoming Protocol",
        language: "bash",
        steps: [
            "Turn on Home Assistant (Ollama API) above — or launch headless with `./USBuddy-HA.sh` (or `--homeassistant --bind 0.0.0.0`) on a Raspberry Pi / server.",
            "In Home Assistant, add the built-in Ollama integration with the host URL below (no token, no HACS required).",
            "For local voice (STT + TTS), add the built-in Wyoming Protocol integration on port 10300 (Whistle / whisper.cpp / sherpa-onnx STT) and port 10200 (Piper / Kokoro TTS).",
        ],
        snippet: (c) => {
            const origin = c.baseUrl.replace(/\/v1\/?$/, "");
            return [
                `# Home Assistant Ollama URL: ${origin} (OpenAI: ${c.baseUrl})`,
                `# Home Assistant Wyoming STT (Whistle / Whisper / Moonshine): <host>:10300`,
                `# Home Assistant Wyoming TTS (Piper / Kokoro):                <host>:10200`,
                `# Headless Raspberry Pi / server launch (preloads ${c.model}):`,
                `usbuddy-runtime serve --drive /mnt/usbuddy --bind 0.0.0.0 --headless --homeassistant --preload ${c.model} --idle-timeout-secs 0`,
            ].join("\n");
        },
    },
    {
        id: "mimir",
        tokenInSnippet: true,
        label: "Mimir (Meetings)",
        where: "USBuddy × Mimir — 100% local Fathom alternative (github.com/skullzarmy/Mimir)",
        language: "bash",
        steps: [
            "Record calls & meetings locally with Mimir (dual-channel Host + System audio powered by Whistle AI, zero telemetry).",
            "Select the built-in 'Mimir Meeting Notes' persona in USBuddy Chat, attach or pipe your Mimir transcript, and generate summaries + action items 100% offline.",
            "Or pipe Mimir's latest transcript straight into USBuddy's OpenAI-compatible bridge:",
        ],
        snippet: (c) =>
            [
                `# USBuddy × Mimir — 100% Local Meeting Notes (https://github.com/skullzarmy/Mimir)`,
                `export OPENAI_BASE_URL=${c.baseUrl}`,
                `export OPENAI_API_KEY=${c.token}`,
                `export USBUDDY_MODEL=${c.model}`,
                ``,
                `# Export your latest Mimir call transcript and summarize locally:`,
                `mimir latest --format md > /tmp/meeting.md`,
                `# Drop /tmp/meeting.md into USBuddy Chat (RAM-only) with the "Mimir Meeting Notes" persona!`,
            ].join("\n"),
    },
    {
        id: "shell",
        tokenInSnippet: true,
        label: "Shell / Aider",
        where: "Your shell, or any OpenAI SDK",
        language: "bash",
        steps: ["Any tool that reads the standard OpenAI env vars will pick USBuddy up."],
        snippet: (c) =>
            [
                `export OPENAI_BASE_URL=${c.baseUrl}`,
                `export OPENAI_API_BASE=${c.baseUrl}`,
                `export OPENAI_API_KEY=${c.token}`,
                "",
                `aider --model openai/${c.model}`,
            ].join("\n"),
    },
    {
        id: "cursor",
        tokenInSnippet: false,
        label: "Cursor (base URL)",
        where: "Settings → Models → Override OpenAI Base URL",
        language: null,
        steps: [
            "Use Cline, Roo Code, or Continue inside Cursor instead — those run on your machine and reach USBuddy directly.",
        ],
        snippet: null,
        blocked:
            "Cursor's base-URL override does not call your machine — requests route through Cursor's " +
            "servers, which reject localhost and plain HTTP. Making it work needs a public HTTPS tunnel, " +
            "which would send your code off the machine and defeat the point of USBuddy.",
    },
];

/// Renders the snippet for a target, or null when the target is steps-only.
export function renderSnippet(target: EditorTarget, cfg: BridgeConfig): string | null {
    return target.snippet ? target.snippet(cfg) : null;
}

/// Shows enough of a token to recognize it without putting the whole secret
/// on screen (or in a screenshot, or a screen share).
export function maskToken(token: string): string {
    if (!token) return "";
    if (token.length <= 12) return "•".repeat(token.length);
    return `${token.slice(0, 8)}${"•".repeat(16)}${token.slice(-4)}`;
}
