# Host Footprint

What USBuddy writes in portable stick mode versus what the host OS records on its own.

## Portable stick mode (default)

When launched from a USB stick with default flags (`usbuddy-runtime serve --drive <path>`):

- Does not install system services, login items, or registry keys.
- Binds to `127.0.0.1:8765` (runtime) and `127.0.0.1:8766` (llama-server). Both processes exit on quit.
- Holds active sessions, attached documents, and BM25 chunks in RAM; chat history persistence defaults to off.
- Makes no background network requests (no telemetry, update polling, or automatic catalog refreshes).
- Writes only to the USB drive when you explicitly save settings, chats, or vault state.

*(Opt-in server setups like `contrib/linux-lan/install-ha-service.sh` install `/opt/usbuddy` and a `systemd` unit on the host by design.)*

## What the host OS still records

USBuddy cannot suppress normal OS auditing or caching:

- **macOS:** Gatekeeper first-run assessment on unsigned binaries, Unified Log process/socket entries, Spotlight removable-media metadata, LaunchServices binary cache, and default browser history.
- **Windows:** SmartScreen first-run lookup, Defender scans, Prefetch (`C:\Windows\Prefetch\`), AmCache/ShimCache, Event Log, and `pagefile.sys` if the OS swaps under memory pressure.
- **Linux:** `journald`/`syslog`, `auditd` (if enabled), shell history, desktop recent-files cache, and swap if the host ignores `mlock` under pressure.

## Runtime mitigations

- **GGUF RAM gate:** parses KV-cache geometry from the GGUF header and blocks Red-band loads before spawning `llama-server`.
- **Idle unload:** terminates `llama-server` after 5 minutes idle (`--idle-timeout-secs`) to release memory.
- **In-RAM attachments:** uploaded PDFs/files and BM25 indexes stay in memory and vanish on exit.
- **Encrypted vault:** optional Argon2id + XChaCha20-Poly1305 encryption for saved chats and tokens on the stick; keys zeroize on lock or exit.
- **Atomic drive writes:** all drive state updates use temp-file + rename via `usbuddy_core::atomic`.

## CI footprint check

[`.github/workflows/footprint.yml`](../.github/workflows/footprint.yml) boots `usbuddy-runtime` against a scratch drive inside a Linux container, snapshots `$HOME` and `/tmp` before and after, and uploads the diff as a build artifact.

## Out of scope

- Post-eject forensic countermeasures.
- Forcing private-browsing mode in the host's default browser.
- Evading corporate EDR or endpoint monitoring.
