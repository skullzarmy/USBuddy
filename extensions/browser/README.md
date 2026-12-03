# USBuddy Browser Companion (Side Panel)

A lightweight, opt-in Manifest V3 browser extension for Chrome, Edge, Brave, and Arc that lets you chat privately about your active browser tab using the offline LLM on your USBuddy stick.

Like the planned VS Code extension, this lives **off the stick** (you install it once on your own browser) and talks strictly to your local USBuddy Developer Bridge (`http://127.0.0.1:8765/v1`).

## Features

- **Active-tab awareness (`activeTab` only):** Nothing is read in the background. Click **Read current tab** (or **Summarize** / **Key points**) to extract the page's clean text and any highlighted selection into RAM.
- **Human-in-the-loop drafting:** Draft an email, PR comment, or form reply in the side panel, then click **Insert into focused box** to place it where your cursor is — you still review and click Send yourself.
- **Collapsible `<think>` blocks** for reasoning models.
- **Zero cloud, zero telemetry, zero background tracking.** Fails cleanly when the stick is unplugged.

## Install (30 seconds — no build step)

1. Open `chrome://extensions` (or `edge://extensions` / `brave://extensions`).
2. Turn on **Developer mode** (top right).
3. Click **Load unpacked** and select this `extensions/browser/` folder.
4. Pin the **USBuddy** icon to your toolbar and click it to open the Side Panel.
5. In your USBuddy tab, turn on **Developer bridge** in the sidebar, copy the `usb-…` token, paste it into the extension's **Setup** panel, and click **Save & connect**.

## Security model

- Permissions are minimal: `sidePanel`, `activeTab`, `tabs`, `scripting`, `storage`, and `host_permissions` limited to `http://127.0.0.1/*` and `http://localhost/*`.
- Uses `optional_host_permissions` (`http://*/*`, `https://*/*`) so no blanket website access is requested at install — if you switch tabs while the side panel is open and click **Read current tab**, Chrome prompts once for that specific site's origin.
- USBuddy's runtime only allows extension CORS on the bearer-token-gated `/v1/*` bridge — `/api/*` remains strictly locked to USBuddy's own localhost origin.
