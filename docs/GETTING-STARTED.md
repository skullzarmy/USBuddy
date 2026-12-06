# Getting Started

Prepare a USBuddy drive (or local LAN folder) and launch on macOS, Linux, or Windows.

## 1. Install

Download a prebuilt archive from [GitHub Releases](https://github.com/skullzarmy/USBuddy/releases), or build from source with Rust:

```sh
git clone https://github.com/skullzarmy/USBuddy.git
cd USBuddy
cargo build --release --workspace
./target/release/usbuddy-installer-gui
```

The workspace builds four binaries:

- `usbuddy-installer-gui`: desktop installer (Guided and Advanced modes)
- `usbuddy-installer-tui`: terminal UI
- `usbuddy-installer-cli`: scriptable CLI
- `usbuddy-runtime`: portable server binary placed on the drive

## 2. Provision a drive

In `usbuddy-installer-gui`:

1. Pick a goal (Chat on the Go, Home Assistant, Mimir Meetings, or All-in-One), target hardware, and destination drive or folder.
2. Review the engine, model, and optional voice packs.
3. Click **Install Everything in Recipe**.
4. Eject when verification finishes.

Switch to **Advanced** in the top-left sidebar for direct access to all 28 models, 13 voice packs, per-platform engines, custom catalog URLs, and stream concurrency (`1` to `4`).

### CLI provisioning

```sh
usbuddy-installer-cli drive init /opt/usbuddy 0.1.15 --profile home-assistant
usbuddy-installer-cli engine install /opt/usbuddy host
usbuddy-installer-cli catalog refresh /opt/usbuddy
usbuddy-installer-cli license set-prefs /opt/usbuddy all
usbuddy-installer-cli model download /opt/usbuddy qwen2.5-7b-instruct-q4_k_m
```

## 3. Drive format and speed

Use **exFAT** so macOS, Linux, and Windows can read and write models larger than 4 GiB.

| Drive type | Read speed | 5 GiB model load |
| --- | --- | --- |
| USB 2.0 stick | 20-35 MB/s | 2.5-4 min |
| USB 3.0 stick | 100-150 MB/s | 35-50 s |
| USB 3.2 Gen 2 / USB-C NVMe stick (64 GB+) | 400-1,000+ MB/s | 5-12 s |

USBuddy probes write speed before downloading (1 stream on slow drives, up to 4 on NVMe sticks) and aborts transfers immediately if the drive is disconnected.

## 4. Launch

Run the launcher at the drive root:

- **macOS:** `USBuddy.command`
- **Windows:** `USBuddy.bat`
- **Linux desktop:** `./USBuddy.sh`
- **Linux LAN / Home Assistant:** `./USBuddy-HA.sh` or the `systemd` installer in [Home Assistant](HOME-ASSISTANT.md)

Release verification steps (`SHA256SUMS.txt`, SBOMs, SLSA provenance) live in [Verification](VERIFICATION.md).
