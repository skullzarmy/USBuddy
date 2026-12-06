# Verification

USBuddy releases are unsigned binaries verified via `SHA256SUMS.txt`, CycloneDX SBOMs, and GitHub Actions SLSA build provenance attestations.

## Release assets

Each tagged release on [GitHub Releases](https://github.com/skullzarmy/USBuddy/releases) includes:

| Asset | Contents |
| --- | --- |
| `usbuddy-macos-arm64.tar.gz` / `usbuddy-macos-x64.tar.gz` | macOS installer GUI/TUI/CLI + runtime |
| `usbuddy-linux-x64.tar.gz` / `usbuddy-linux-arm64.tar.gz` | Linux installer GUI/TUI/CLI + runtime |
| `usbuddy-windows-x64.zip` | Windows x64 installer GUI/TUI/CLI + runtime |
| `usbuddy-runtime-<os>-<arch>` | Standalone runtime binary for all 6 targets (used for in-place updates) |
| `official.catalog.json` | Signed-commit snapshot of the curated model catalog |
| `SHA256SUMS.txt` | SHA256 digest of every release asset |
| `SBOM.cdx.tgz` | Per-crate CycloneDX JSON SBOMs |

`llama.cpp` binaries, voice engines, and model weights are fetched at install time and verified independently against pinned SHA256 hashes.

## Check SHA256

```sh
# macOS / Linux
shasum -a 256 -c SHA256SUMS.txt --ignore-missing
```

```powershell
# Windows
Get-FileHash usbuddy-windows-x64.zip -Algorithm SHA256
```

Do not execute any asset whose digest does not match.

## Verify SLSA build provenance

```sh
gh attestation verify usbuddy-linux-x64.tar.gz --owner skullzarmy
```

Confirm the predicate type is `https://slsa.dev/provenance/v1` and the workflow path is `.github/workflows/release.yml`.

## Inspect the SBOM

```sh
tar xzf SBOM.cdx.tgz -C sbom
jq '.components[] | {name, version, licenses}' sbom/usbuddy-runtime.cdx.json
```

## First-run OS prompts (unsigned binaries)

Release binaries are not signed with commercial Apple Developer ID or Authenticode certificates.

- **macOS:** strip quarantine (`xattr -dr com.apple.quarantine /path/to/usbuddy-*`) or approve in **System Settings -> Privacy & Security -> Open Anyway**. The installer strips `com.apple.quarantine` from runtime binaries staged onto a drive.
- **Windows:** run `Unblock-File usbuddy-windows-x64.zip` before extracting, or click **More info -> Run anyway** in SmartScreen.
- **Linux:** extract and `chmod +x` the binaries.
