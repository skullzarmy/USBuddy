# Security Policy

USBuddy is designed to run local AI models from removable media with a minimal host footprint and verifiable supply-chain provenance. If you discover a security bug, please report it privately so we can investigate and ship a fix before public disclosure.

## Supported versions

| Version | Supported |
| --- | --- |
| `0.1.x` (latest release and `main`) | Yes |
| Older pre-release commits | No |

## Reporting a vulnerability

**Do not open a public GitHub issue for security vulnerabilities.**

Use GitHub's private vulnerability reporting flow on this repository:

1. Open the **Security** tab of `https://github.com/skullzarmy/USBuddy`.
2. Click **Advisories**, then **Report a vulnerability**.
3. Include:
   - Affected component (`usbuddy-core`, `usbuddy-runtime`, installer CLI/TUI/GUI, `ui/web`, `usbuddy-addon`, or browser extension).
   - Steps to reproduce, proof-of-concept payload, or test case.
   - Expected security invariant versus observed behavior.
   - OS, architecture, and commit SHA or release version.

We aim to acknowledge reports within 72 hours and coordinate a fix and disclosure timeline with you.

## Security areas in scope

Reports in the following areas are especially valuable:

- **Host footprint and data leakage:** unintended writes to host disk, swap-to-disk bypasses of the RAM-fit gate, or persistence left after ejecting the stick.
- **Loopback and bridge boundary flaws:** Origin/CSRF bypasses, Bearer token validation issues, or unintended exposure of OpenAI, Anthropic, Ollama, System-1, or Wyoming endpoints beyond the configured bind address.
- **Supply-chain and integrity bypasses:** catalog schema validation bugs, SHA256 verification skips on download or launch, or path traversal during extraction, chat loading, or `.zim` reading.
- **Encrypted vault cryptography:** flaws in `Argon2id` key derivation, `XChaCha20-Poly1305` sealing/opening, AAD binding, or plaintext leakage of vault secrets.
- **Prompt/tool boundary escapes:** path traversal or command injection in MCP tools, Needle 3 tool routing, or `usbuddy-addon` mount scripts.

## Out of scope

- Physical theft of an unencrypted USB stick when the user did not enable the optional on-drive vault.
- Host OS metadata artifacts documented explicitly in [docs/FOOTPRINT.md](docs/FOOTPRINT.md) (such as USB insertion logs, shell history, or browser history).
- Compromised host kernels, rootkits, or memory scrapers running with full privileges on the host machine.

## Verifying release artifacts

Release verification steps (SHA256SUMS, CycloneDX SBOMs, and SLSA build provenance attestations) are documented in [docs/VERIFICATION.md](docs/VERIFICATION.md).
