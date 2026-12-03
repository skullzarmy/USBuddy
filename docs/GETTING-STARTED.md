# Getting Started

This guide walks through preparing your first USBuddy drive, choosing hardware that won't stall model loads, and launching the runtime on desktop or Raspberry Pi.

## 1. Build or download the installer

Until tagged release binaries are published on the [Releases page](https://github.com/skullzarmy/USBuddy/releases), build the workspace from source with Rust (stable toolchain):

```sh
git clone https://github.com/skullzarmy/USBuddy.git
cd USBuddy
cargo build --release --workspace
```

That produces five binaries in `target/release/`:

- `usbuddy-installer-gui`: desktop installer with a guided recipe wizard and an advanced tab view.
- `usbuddy-installer-tui`: terminal UI backed by the same core crate.
- `usbuddy-installer-cli`: scriptable CLI for headless or automated provisioning.
- `usbuddy-runtime`: the portable server binary that gets copied onto the USB stick.

Launch the graphical installer:

```sh
./target/release/usbuddy-installer-gui
```

## 2. Guided Wizard vs. Advanced Mode

The GUI opens in **Guided** mode by default. A toggle in the top-left sidebar switches between **Guided** and **Advanced** at any time, and both operate on the same underlying drive layout.

### Guided Mode (recommended for first-time setup)

1. **Goal & Drive:** Pick what the stick is for (Chat on the Go, Home Assistant, USBuddy x Mimir, or All-in-One), select the hardware that will run it (this computer, Raspberry Pi 4 4 GB, or Raspberry Pi 5 8 GB), and choose your target USB drive.
2. **Your Recipe:** Review the required parts (engine + runtime and a primary LLM filtered to models that actually fit your selected RAM budget) alongside optional add-ons like Needle 3 tool routing, speech-to-text, text-to-speech, System-1 decision models, or coding specialists. Every candidate lists its real size, computed fit band, pros, and trade-offs.
3. **Review & Install:** Inspect the itemized download list and click **Install Everything in Recipe**. The installer initializes the drive if needed, saves your profile and voice preferences, downloads LLMs in parallel (tuned automatically to your drive's measured write speed), and installs the matching engines.
4. **Launch:** Open the drive folder or click **Eject Drive** once everything verifies.

### Advanced Mode

Switch to **Advanced** whenever you want direct access to the full 28-model catalog, all 13 voice and tool packs, per-platform engine controls, custom catalog URLs, license policies, or manual download concurrency overrides (`1` to `4` parallel streams).

## 3. Choosing a USB drive

Format the stick as **exFAT** so macOS, Linux, and Windows can all read and write models larger than 4 GiB. FAT32 has a hard 4 GiB per-file limit, and the installer warns you if you queue a model that won't fit on a FAT32 volume.

Sequential read speed dictates how long you wait for a model to load into RAM:

| Drive type | Typical read speed | Time to load a 5 GiB model | Notes |
| --- | --- | --- | --- |
| USB 2.0 flash stick | 20 to 35 MB/s | 2.5 to 4 minutes | Avoid. The runtime warns when it detects a slow link. |
| USB 3.0 flash stick | 100 to 150 MB/s | 35 to 50 seconds | Workable for a single 4B to 9B model. |
| USB 3.2 Gen 2 / USB-C NVMe thumb drive (64 GB+) | 400 to 1,000+ MB/s | 5 to 12 seconds | Best experience. Dual USB-A/USB-C drives move easily across hosts. |

During installation, USBuddy runs a quick 2 MiB write probe on the selected drive and adjusts parallel download concurrency automatically: `1` stream on spinning HDDs or slow USB 2.0 flash (preventing write thrashing), up to `4` parallel streams on fast NVMe sticks and SSDs.

The installer also monitors mount presence every ~1.25 seconds. If the stick is ejected or physically pulled mid-download, active transfers abort cleanly and drive-writing controls disable until the volume returns or you pick another path.

## 4. Provisioning from the CLI

For headless Linux boxes or scripted builds, use `usbuddy-installer-cli`:

```sh
# Initialize the drive and install the engine for this host (or --all-platforms)
usbuddy-installer-cli init --drive /Volumes/USBUDDY --version 0.1.5
usbuddy-installer-cli engine install --drive /Volumes/USBUDDY

# Fetch the catalog and download a model (SHA256 verified automatically)
usbuddy-installer-cli catalog refresh --drive /Volumes/USBUDDY
usbuddy-installer-cli model download --drive /Volumes/USBUDDY qwen3.5-9b-q4_k_m
```

## 5. Launching from the stick

Once provisioned, the drive root holds native launcher scripts:

- **macOS:** double-click `USBuddy.command`
- **Windows:** double-click `USBuddy.bat`
- **Linux desktop:** run `./USBuddy.sh`
- **Headless Raspberry Pi / Home Assistant:** run `./USBuddy-HA.sh`

On macOS and Windows, unsigned binaries trigger Gatekeeper or SmartScreen on first run. Release artifacts are verified via `SHA256SUMS.txt`, CycloneDX SBOMs, and SLSA build provenance rather than paid commercial signing certificates. See [Verification](VERIFICATION.md) for the full verification procedure.
