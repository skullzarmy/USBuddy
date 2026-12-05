#!/usr/bin/env bash
# USBuddy Home Assistant LAN Service Installer (Ubuntu / Debian / Linux)
#
# Installs USBuddy directly into a local folder (default: /opt/usbuddy — no USB
# stick required), auto-detects NVIDIA CUDA / Vulkan / ROCm / CPU for llama.cpp,
# downloads verified LLM + Wyoming voice packs, and sets up a systemd service
# exposing Ollama (:8765), Wyoming STT (:10300), and Wyoming TTS (:10200) on LAN.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/skullzarmy/USBuddy/main/contrib/linux-lan/install-ha-service.sh -o install-ha-service.sh
#   sudo bash install-ha-service.sh
#
# Options:
#   --dir <path>         Install directory (default: /opt/usbuddy)
#   --model <id>         Catalog LLM id (default: qwen2.5-7b-instruct-q4_k_m)
#   --gpu <backend>      auto | cuda | vulkan | rocm | cpu (default: auto)
#   --ctx <tokens>       Context window tokens (default: 24576)
#   --kv <type>          KV cache type: q8_0 | f16 | q4_0 (default: q8_0)
#   --port <port>        Ollama/OpenAI HTTP port (default: 8765)
#   --no-voice           Skip Whistle STT, Piper TTS, and Needle 3
#   --no-systemd         Install into folder only; skip systemd unit setup
set -euo pipefail

REPO="${USBUDDY_RELEASE_REPO:-skullzarmy/USBuddy}"
LLAMA_TAG="b12939"
INSTALL_DIR="/opt/usbuddy"
MODEL_ID="qwen2.5-7b-instruct-q4_k_m"
GPU_BACKEND="auto"
CTX_TOKENS="24576"
KV_CACHE_TYPE="q8_0"
HTTP_PORT="8765"
INSTALL_VOICE="true"
SETUP_SYSTEMD="true"

while [ $# -gt 0 ]; do
  case "$1" in
    --dir) INSTALL_DIR="$2"; shift 2 ;;
    --model) MODEL_ID="$2"; shift 2 ;;
    --gpu) GPU_BACKEND="$2"; shift 2 ;;
    --ctx) CTX_TOKENS="$2"; shift 2 ;;
    --kv) KV_CACHE_TYPE="$2"; shift 2 ;;
    --port) HTTP_PORT="$2"; shift 2 ;;
    --no-voice) INSTALL_VOICE="false"; shift ;;
    --no-systemd) SETUP_SYSTEMD="false"; shift ;;
    -h|--help)
      sed -n '2,22p' "$0"
      exit 0
      ;;
    *) echo "Unknown option: $1" >&2; exit 1 ;;
  esac
done

for cmd in curl tar jq sha256sum; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "Missing required tool '$cmd'. On Ubuntu/Debian run:" >&2
    echo "  sudo apt-get update && sudo apt-get install -y curl jq ca-certificates" >&2
    exit 1
  fi
done

ARCH="$(uname -m)"
case "$ARCH" in
  x86_64|amd64) ARCHDIR="x64" ;;
  aarch64|arm64) ARCHDIR="arm64" ;;
  *) echo "Unsupported Linux architecture: $ARCH" >&2; exit 1 ;;
esac

# Auto-detect GPU acceleration backend on Linux.
if [ "$GPU_BACKEND" = "auto" ]; then
  if [ "$ARCHDIR" = "x64" ] && command -v nvidia-smi >/dev/null 2>&1 && nvidia-smi -L >/dev/null 2>&1; then
    GPU_BACKEND="cuda"
  elif [ -e /dev/kfd ] && [ "$ARCHDIR" = "x64" ] && ldconfig -p 2>/dev/null | grep -q "libamdhip64"; then
    GPU_BACKEND="rocm"
  elif [ -d /dev/dri ] && ldconfig -p 2>/dev/null | grep -q "libvulkan.so.1"; then
    GPU_BACKEND="vulkan"
  else
    GPU_BACKEND="cpu"
  fi
fi

echo "==> USBuddy Home Assistant LAN Service Setup"
echo "    Directory: $INSTALL_DIR"
echo "    Arch:      linux-${ARCHDIR}"
echo "    GPU:       $GPU_BACKEND"
echo "    Model:     $MODEL_ID"
echo "    Context:   $CTX_TOKENS (kv=$KV_CACHE_TYPE)"

# Fetch latest release metadata.
RELEASE_JSON="$(curl -fsSL -H "Accept: application/vnd.github+json" \
  "https://api.github.com/repos/${REPO}/releases/latest")"
TAG="$(printf '%s' "$RELEASE_JSON" | jq -r '.tag_name // empty')"
VER="${TAG#v}"
if [ -z "$VER" ]; then
  echo "Failed to resolve latest release from GitHub (${REPO})." >&2
  exit 1
fi
BASE_DL="https://github.com/${REPO}/releases/download/${TAG}"
ARCHIVE="usbuddy-linux-${ARCHDIR}.tar.gz"

TMP_DIR="$(mktemp -d /tmp/usbuddy-lan-install.XXXXXX)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "==> Downloading USBuddy ${TAG} (${ARCHIVE}) + SHA256SUMS.txt..."
curl -fsSL "${BASE_DL}/SHA256SUMS.txt" -o "${TMP_DIR}/SHA256SUMS.txt"
curl -fsSL "${BASE_DL}/${ARCHIVE}" -o "${TMP_DIR}/${ARCHIVE}"

EXPECTED_SHA="$(awk -v f="$ARCHIVE" '{
  p = $2; sub(/^\*/, "", p);
  n = split(p, parts, "/");
  if (parts[n] == f) { print $1; exit }
}' "${TMP_DIR}/SHA256SUMS.txt")"
if [ -z "$EXPECTED_SHA" ]; then
  echo "${ARCHIVE} not found in SHA256SUMS.txt for ${TAG}." >&2
  exit 1
fi
printf '%s  %s\n' "$EXPECTED_SHA" "${TMP_DIR}/${ARCHIVE}" | sha256sum -c -

mkdir -p "${TMP_DIR}/extract"
tar -xzf "${TMP_DIR}/${ARCHIVE}" -C "${TMP_DIR}/extract"
CLI="${TMP_DIR}/extract/bin/usbuddy-installer-cli"
RUNTIME="${TMP_DIR}/extract/bin/usbuddy-runtime"
chmod +x "$CLI" "$RUNTIME"

# Initialize local folder layout (identical to a USBuddy drive, no USB required).
mkdir -p "$INSTALL_DIR"
if [ ! -f "${INSTALL_DIR}/current.json" ]; then
  "$CLI" drive init "$INSTALL_DIR" "$VER" --catalog "${TMP_DIR}/extract/catalog.json" --profile home-assistant
fi

# Install runtime binary + update current.json to $VER cleanly.
BIN_DIR="${INSTALL_DIR}/versions/${VER}/bin/linux-${ARCHDIR}"
mkdir -p "$BIN_DIR"
cp "$RUNTIME" "${BIN_DIR}/usbuddy-runtime"
cp "$CLI" "${BIN_DIR}/usbuddy-installer-cli"
chmod +x "${BIN_DIR}/usbuddy-runtime" "${BIN_DIR}/usbuddy-installer-cli"
jq -n --arg ver "$VER" '{schema: 1, version: $ver}' > "${INSTALL_DIR}/versions/${VER}/version.json"

PREV_VER="$(jq -r '.active // empty' "${INSTALL_DIR}/current.json" 2>/dev/null || true)"
if [ "$PREV_VER" != "$VER" ]; then
  jq -n --arg active "$VER" --arg prev "$PREV_VER" \
    '{schema: 1, active: $active, previous: (if $prev == "" then null else $prev end)}' \
    > "${INSTALL_DIR}/current.json.tmp"
  mv -f "${INSTALL_DIR}/current.json.tmp" "${INSTALL_DIR}/current.json"
fi

# Install GPU-matched llama.cpp server binary + sibling shared libraries.
install_llama_archive() {
  local asset="$1"
  local url="https://github.com/ggml-org/llama.cpp/releases/download/${LLAMA_TAG}/${asset}"
  local out="${TMP_DIR}/${asset}"
  local unpack="${TMP_DIR}/llama-${asset%.tar.gz}"
  echo "==> Downloading llama.cpp ${LLAMA_TAG} (${asset})..."
  curl -fsSL "$url" -o "$out"
  mkdir -p "$unpack"
  tar -xzf "$out" -C "$unpack"
  find "$unpack" -type f \( -name 'llama-server' -o -name '*.so*' \) -exec cp -P {} "$BIN_DIR/" \;
  find "$unpack" -type l -name '*.so*' -exec cp -P {} "$BIN_DIR/" \;
  chmod +x "${BIN_DIR}/llama-server" 2>/dev/null || true
}

case "${GPU_BACKEND}:${ARCHDIR}" in
  cuda:x64)
    install_llama_archive "llama-${LLAMA_TAG}-bin-ubuntu-cuda-12.8-x64.tar.gz"
    install_llama_archive "cudart-llama-${LLAMA_TAG}-bin-ubuntu-cuda-12.8-x64.tar.gz"
    ;;
  rocm:x64)
    install_llama_archive "llama-${LLAMA_TAG}-bin-ubuntu-rocm-10.0-x64.tar.gz"
    ;;
  vulkan:x64)
    install_llama_archive "llama-${LLAMA_TAG}-bin-ubuntu-vulkan-x64.tar.gz"
    ;;
  vulkan:arm64)
    install_llama_archive "llama-${LLAMA_TAG}-bin-ubuntu-vulkan-arm64.tar.gz"
    ;;
  *)
    install_llama_archive "llama-${LLAMA_TAG}-bin-ubuntu-${ARCHDIR}.tar.gz"
    ;;
esac

if [ ! -x "${BIN_DIR}/llama-server" ]; then
  echo "llama-server failed to install into ${BIN_DIR}." >&2
  exit 1
fi

# Refresh catalog, accept open-weight model licenses, set HA profile, and download models.
"$CLI" catalog refresh "$INSTALL_DIR" || cp "${TMP_DIR}/extract/catalog.json" "${INSTALL_DIR}/catalog.json"
"$CLI" license set-prefs "$INSTALL_DIR" all
"$CLI" profile set "$INSTALL_DIR" home-assistant

echo "==> Downloading LLM: ${MODEL_ID} (SHA256 verified)..."
"$CLI" model download "$INSTALL_DIR" "$MODEL_ID"

if [ "$INSTALL_VOICE" = "true" ]; then
  echo "==> Installing local voice stack (Whistle STT + Piper TTS + Needle 3)..."
  "$CLI" voice install-engine "$INSTALL_DIR" whistle --target "linux-${ARCHDIR}"
  "$CLI" voice install-engine "$INSTALL_DIR" piper --target "linux-${ARCHDIR}"
  "$CLI" voice download "$INSTALL_DIR" whistle-multilingual
  "$CLI" voice download "$INSTALL_DIR" piper-en-us-lessac-medium
  "$CLI" voice download "$INSTALL_DIR" needle3
fi

# Install runtime deps required by usbuddy-runtime if running as root on apt systems.
if [ "$(id -u)" -eq 0 ] && command -v apt-get >/dev/null 2>&1; then
  MISSING_PKGS=()
  ldconfig -p 2>/dev/null | grep -q "libgtk-3.so.0" || MISSING_PKGS+=(libgtk-3-0)
  ldconfig -p 2>/dev/null | grep -q "libxdo.so.3" || MISSING_PKGS+=(libxdo3)
  ldconfig -p 2>/dev/null | grep -q "libayatana-appindicator3.so.1" || MISSING_PKGS+=(libayatana-appindicator3-1)
  if [ ${#MISSING_PKGS[@]} -gt 0 ]; then
    echo "==> Installing Linux shared libraries: ${MISSING_PKGS[*]}..."
    DEBIAN_FRONTEND=noninteractive apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends "${MISSING_PKGS[@]}"
  fi
fi

LAN_IP="$(hostname -I 2>/dev/null | awk '{print $1}' || echo "<this-server-ip>")"

if [ "$SETUP_SYSTEMD" = "true" ]; then
  if [ "$(id -u)" -ne 0 ]; then
    echo "Skipping systemd install (run with sudo to install /etc/systemd/system/usbuddy-ha.service)." >&2
  else
    UNIT="/etc/systemd/system/usbuddy-ha.service"
    cat > "$UNIT" <<EOF
[Unit]
Description=USBuddy Local AI LAN Service for Home Assistant
After=network-online.target local-fs.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=/bin/bash -c 'ACTIVE=\$(jq -r ".active" "${INSTALL_DIR}/current.json"); exec "${INSTALL_DIR}/versions/\$ACTIVE/bin/linux-${ARCHDIR}/usbuddy-runtime" serve --drive "${INSTALL_DIR}" --bind 0.0.0.0 --port ${HTTP_PORT} --headless --homeassistant --preload ${MODEL_ID} --ctx-tokens ${CTX_TOKENS} --kv-cache-type ${KV_CACHE_TYPE} --idle-timeout-secs 0'
Restart=on-failure
RestartSec=5

[Install]
WantedBy=multi-user.target
EOF
    systemctl daemon-reload
    systemctl enable --now usbuddy-ha
    echo "==> Waiting for USBuddy API on http://127.0.0.1:${HTTP_PORT}/api/version..."
    for _ in 1 2 3 4 5 6 7 8 9 10; do
      if curl -fsS --max-time 2 "http://127.0.0.1:${HTTP_PORT}/api/version" >/dev/null 2>&1; then
        break
      fi
      sleep 1
    done
  fi
fi

echo ""
echo "================================================================"
echo "USBuddy Home Assistant LAN Service Ready (v${VER}, GPU=${GPU_BACKEND})"
echo "  Install folder: ${INSTALL_DIR}"
echo "  Logs:           journalctl -u usbuddy-ha -f"
echo ""
echo "Connect from Home Assistant:"
echo "  1. Ollama:  Settings -> Devices & Services -> Add Integration -> Ollama"
echo "              URL: http://${LAN_IP}:${HTTP_PORT}"
echo "              Then open Ollama -> Add Conversation agent -> pick ${MODEL_ID}"
echo "  2. STT:     Add Integration -> Wyoming Protocol -> ${LAN_IP} port 10300"
echo "  3. TTS:     Add Integration -> Wyoming Protocol -> ${LAN_IP} port 10200"
echo "================================================================"
