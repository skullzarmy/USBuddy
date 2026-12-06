#!/usr/bin/env bash
# USBuddy Home Assistant LAN Service — Interactive CLI Wizard (Ubuntu / Debian / Linux)
#
# Installs USBuddy into a local folder (default: /opt/usbuddy — no USB stick
# required, or copies from an existing mounted USBuddy stick), inspects your
# RAM/GPU, lets you choose LLMs from the live SHA256-verified catalog, lets you
# pick STT/TTS/Needle 3/System-1 packs, and sets up systemd (`usbuddy-ha`).
#
# Interactive wizard (recommended):
#   curl -fsSL https://raw.githubusercontent.com/skullzarmy/USBuddy/main/contrib/linux-lan/install-ha-service.sh -o install-ha-service.sh
#   sudo bash install-ha-service.sh
#
# Non-interactive / scripted mode (pass --yes with any overrides):
#   sudo bash install-ha-service.sh --yes \
#     --dir /opt/usbuddy \
#     --gpu auto \
#     --models qwen2.5-7b-instruct-q4_k_m \
#     --stt whistle-multilingual \
#     --tts piper-en-us-lessac-medium \
#     --needle3 \
#     --ctx 24576
#
# Options:
#   --dir <path>           Install directory (default: /opt/usbuddy)
#   --from-stick <path>    Copy existing models/voice packs from a USBuddy stick
#   --models <id1,id2>     Comma-separated catalog LLM ids (or "none")
#   --model <id>           Alias for --models <id>
#   --preload <id|auto|none> Model to preload on boot (default: first chosen)
#   --gpu <backend>        auto | cuda | vulkan | rocm | cpu (default: auto)
#   --stt <id|none>        STT model id (e.g. whistle-multilingual, whisper-small-en, none)
#   --tts <id|none>        TTS model id (e.g. piper-en-us-lessac-medium, kokoro-en-v0_19, none)
#   --needle3 / --no-needle3 Enable or skip Needle 3 fast-path tool router
#   --systemone <ids|none> Comma-separated: laya-q8_0,liquid-d1-omni-600m-q8_0, or none
#   --ctx <tokens>         Context window tokens (default: 24576)
#   --kv <type>            KV cache type: q8_0 | f16 | q4_0 (default: q8_0)
#   --port <port>          Ollama/OpenAI HTTP port (default: 8765)
#   --no-voice             Skip all voice packs (STT, TTS, Needle 3)
#   --no-systemd           Install into folder only; skip systemd unit setup
#   --update               Fast in-place runtime update on an existing install dir
#   -y, --yes              Non-interactive mode (accept defaults / CLI flags)
#   -h, --help             Show this help
set -euo pipefail

REPO="${USBUDDY_RELEASE_REPO:-skullzarmy/USBuddy}"
LLAMA_TAG="b12939"

INSTALL_DIR="/opt/usbuddy"
FROM_STICK=""
GPU_BACKEND="auto"
MODELS_ARG=""
PRELOAD_MODEL=""
STT_MODEL="whistle-multilingual"
TTS_MODEL="piper-en-us-lessac-medium"
INSTALL_NEEDLE3="false"
SYSTEMONE_ARG="none"
CTX_TOKENS="24576"
KV_CACHE_TYPE="q8_0"
HTTP_PORT="8765"
SETUP_SYSTEMD="true"
UPDATE_ONLY="false"
NON_INTERACTIVE="false"
MODELS_EXPLICIT="false"
VOICE_EXPLICIT="false"

while [ $# -gt 0 ]; do
  case "$1" in
    --dir) INSTALL_DIR="$2"; shift 2 ;;
    --from-stick) FROM_STICK="$2"; shift 2 ;;
    --models|--model) MODELS_ARG="$2"; MODELS_EXPLICIT="true"; shift 2 ;;
    --preload) PRELOAD_MODEL="$2"; shift 2 ;;
    --gpu) GPU_BACKEND="$2"; shift 2 ;;
    --stt) STT_MODEL="$2"; VOICE_EXPLICIT="true"; shift 2 ;;
    --tts) TTS_MODEL="$2"; VOICE_EXPLICIT="true"; shift 2 ;;
    --needle3) INSTALL_NEEDLE3="true"; VOICE_EXPLICIT="true"; shift ;;
    --no-needle3) INSTALL_NEEDLE3="false"; VOICE_EXPLICIT="true"; shift ;;
    --systemone) SYSTEMONE_ARG="$2"; shift 2 ;;
    --ctx) CTX_TOKENS="$2"; shift 2 ;;
    --kv) KV_CACHE_TYPE="$2"; shift 2 ;;
    --port) HTTP_PORT="$2"; shift 2 ;;
    --no-voice)
      STT_MODEL="none"
      TTS_MODEL="none"
      INSTALL_NEEDLE3="false"
      VOICE_EXPLICIT="true"
      shift
      ;;
    --no-systemd) SETUP_SYSTEMD="false"; shift ;;
    --update) UPDATE_ONLY="true"; NON_INTERACTIVE="true"; shift ;;
    -y|--yes|--non-interactive) NON_INTERACTIVE="true"; shift ;;
    -h|--help)
      sed -n '2,36p' "$0"
      exit 0
      ;;
    *) echo "Unknown option: $1 (try --help)" >&2; exit 1 ;;
  esac
done

# ---------------------------------------------------------------------------
# Terminal & prompt helpers (works even when invoked via `curl | sudo bash`)
# ---------------------------------------------------------------------------
TTY_IN="/dev/stdin"
if [ "$NON_INTERACTIVE" != "true" ]; then
  if [ -t 0 ]; then
    TTY_IN="/dev/stdin"
  elif [ -r /dev/tty ]; then
    TTY_IN="/dev/tty"
  else
    NON_INTERACTIVE="true"
  fi
fi

if [ -t 1 ]; then
  C_BOLD=$'\033[1m'
  C_DIM=$'\033[2m'
  C_CYAN=$'\033[36m'
  C_GREEN=$'\033[32m'
  C_YELLOW=$'\033[33m'
  C_RED=$'\033[31m'
  C_RESET=$'\033[0m'
else
  C_BOLD="" C_DIM="" C_CYAN="" C_GREEN="" C_YELLOW="" C_RED="" C_RESET=""
fi

ask() {
  local prompt="$1" default="$2" reply=""
  if [ "$NON_INTERACTIVE" = "true" ]; then
    printf '%s' "$default"
    return 0
  fi
  if [ -n "$default" ]; then
    printf '%s [%s]: ' "$prompt" "$default" >/dev/tty 2>/dev/null || printf '%s [%s]: ' "$prompt" "$default" >&2
  else
    printf '%s: ' "$prompt" >/dev/tty 2>/dev/null || printf '%s: ' "$prompt" >&2
  fi
  IFS= read -r reply < "$TTY_IN" || reply=""
  if [ -z "$reply" ]; then
    printf '%s' "$default"
  else
    printf '%s' "$reply"
  fi
}

ask_yn() {
  local prompt="$1" default="$2" hint reply=""
  if [ "$NON_INTERACTIVE" = "true" ]; then
    [ "$default" = "y" ]
    return $?
  fi
  if [ "$default" = "y" ]; then hint="Y/n"; else hint="y/N"; fi
  printf '%s [%s]: ' "$prompt" "$hint" >/dev/tty 2>/dev/null || printf '%s [%s]: ' "$prompt" "$hint" >&2
  IFS= read -r reply < "$TTY_IN" || reply=""
  reply="${reply:-$default}"
  case "$reply" in
    y|Y|yes|YES) return 0 ;;
    *) return 1 ;;
  esac
}

# ---------------------------------------------------------------------------
# Prerequisites
# ---------------------------------------------------------------------------
MISSING_TOOLS=()
for cmd in curl tar jq sha256sum awk; do
  command -v "$cmd" >/dev/null 2>&1 || MISSING_TOOLS+=("$cmd")
done
if [ ${#MISSING_TOOLS[@]} -gt 0 ]; then
  if [ "$(id -u)" -eq 0 ] && command -v apt-get >/dev/null 2>&1; then
    echo "==> Installing required tools: ${MISSING_TOOLS[*]}..."
    DEBIAN_FRONTEND=noninteractive apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends curl jq ca-certificates
  else
    echo "Missing required tools: ${MISSING_TOOLS[*]}" >&2
    echo "On Ubuntu/Debian run: sudo apt-get update && sudo apt-get install -y curl jq ca-certificates" >&2
    exit 1
  fi
fi

ARCH="$(uname -m)"
case "$ARCH" in
  x86_64|amd64) ARCHDIR="x64" ;;
  aarch64|arm64) ARCHDIR="arm64" ;;
  *) echo "Unsupported Linux architecture: $ARCH" >&2; exit 1 ;;
esac

# ---------------------------------------------------------------------------
# Hardware detection (RAM, CPU, GPU + VRAM, mounted USBuddy sticks)
# ---------------------------------------------------------------------------
TOTAL_RAM_MB=0
AVAIL_RAM_MB=0
if [ -r /proc/meminfo ]; then
  TOTAL_RAM_MB="$(awk '/^MemTotal:/ { printf "%.0f", $2/1024 }' /proc/meminfo)"
  AVAIL_RAM_MB="$(awk '/^MemAvailable:/ { printf "%.0f", $2/1024 }' /proc/meminfo)"
fi
TOTAL_RAM_GB="$(awk -v m="$TOTAL_RAM_MB" 'BEGIN { printf "%.1f", m/1024 }')"
AVAIL_RAM_GB="$(awk -v m="$AVAIL_RAM_MB" 'BEGIN { printf "%.1f", m/1024 }')"
CPU_CORES="$(nproc 2>/dev/null || echo 1)"
CPU_MODEL="$(awk -F: '/^model name/ { gsub(/^[[:space:]]+/, "", $2); print $2; exit }' /proc/cpuinfo 2>/dev/null || uname -m)"

LDCONFIG_CACHE="$(ldconfig -p 2>/dev/null || /sbin/ldconfig -p 2>/dev/null || true)"
has_shared_lib() {
  printf '%s\n' "$LDCONFIG_CACHE" | grep -Fq "$1"
}

DETECTED_GPU_BACKEND="cpu"
HAS_DISCRETE_GPU="false"
GPU_DESC="None detected (CPU-only — Voice-only STT/TTS recommended)"
VRAM_MB=0
if [ "$ARCHDIR" = "x64" ] && command -v nvidia-smi >/dev/null 2>&1 && nvidia-smi -L >/dev/null 2>&1; then
  DETECTED_GPU_BACKEND="cuda"
  HAS_DISCRETE_GPU="true"
  GPU_NAME="$(nvidia-smi --query-gpu=name --format=csv,noheader 2>/dev/null | head -n1 || echo "NVIDIA GPU")"
  VRAM_MB="$(nvidia-smi --query-gpu=memory.total --format=csv,noheader,nounits 2>/dev/null | awk '{s+=$1} END {printf "%.0f", s+0}')"
  VRAM_GB="$(awk -v m="$VRAM_MB" 'BEGIN { printf "%.1f", m/1024 }')"
  GPU_DESC="${GPU_NAME} (${VRAM_GB} GiB VRAM — NVIDIA CUDA)"
elif [ -e /dev/kfd ] && [ "$ARCHDIR" = "x64" ] && has_shared_lib "libamdhip64"; then
  DETECTED_GPU_BACKEND="rocm"
  HAS_DISCRETE_GPU="true"
  GPU_DESC="AMD GPU (ROCm)"
elif [ -d /dev/dri ] && has_shared_lib "libvulkan.so.1"; then
  VK_SUMMARY="$(vulkaninfo --summary 2>/dev/null || true)"
  VK_DISCRETE_NAME="$(printf '%s\n' "$VK_SUMMARY" | awk '
    /deviceType.*DISCRETE_GPU/ { disc=1 }
    /deviceName/ {
      sub(/^[^=]*=[[:space:]]*/, "", $0)
      if (disc) { print $0; exit }
      last=$0
    }
    /^GPU[0-9]+:/ { disc=0 }
  ' || true)"
  VK_IGPU_NAME="$(printf '%s\n' "$VK_SUMMARY" | awk '
    /deviceType.*INTEGRATED_GPU/ { igpu=1 }
    /deviceName/ {
      sub(/^[^=]*=[[:space:]]*/, "", $0)
      if (igpu) { print $0; exit }
    }
    /^GPU[0-9]+:/ { igpu=0 }
  ' || true)"
  if [ -n "$VK_DISCRETE_NAME" ]; then
    DETECTED_GPU_BACKEND="vulkan"
    HAS_DISCRETE_GPU="true"
    GPU_DESC="${VK_DISCRETE_NAME} (Discrete Vulkan GPU)"
  elif [ -n "$VK_IGPU_NAME" ]; then
    # Integrated GPUs (especially older Intel i915/hasvk) often trip GPU hangcheck
    # resets on long LLM prefills; default safely to CPU + Voice-only unless user opts in.
    DETECTED_GPU_BACKEND="cpu"
    HAS_DISCRETE_GPU="false"
    GPU_DESC="${VK_IGPU_NAME} (integrated GPU — defaulting to CPU; discrete GPU recommended for LLMs)"
  else
    DETECTED_GPU_BACKEND="vulkan"
    GPU_DESC="GPU via Vulkan (/dev/dri + libvulkan1)"
  fi
fi

# Effective model memory budget for fit hints (VRAM if NVIDIA GPU, else 75% of available RAM).
if [ "$VRAM_MB" -gt 0 ]; then
  FIT_BUDGET_MB="$VRAM_MB"
  FIT_KIND="VRAM"
else
  FIT_BUDGET_MB="$((AVAIL_RAM_MB * 75 / 100))"
  FIT_KIND="RAM"
fi

# Auto-detect any mounted USBuddy stick so user can optionally copy models offline.
DETECTED_STICK=""
if [ -z "$FROM_STICK" ]; then
  for base in /media /mnt /run/media; do
    [ -d "$base" ] || continue
    found="$(find "$base" -maxdepth 3 -name "current.json" -type f 2>/dev/null | head -n1 || true)"
    if [ -n "$found" ]; then
      DETECTED_STICK="$(dirname "$found")"
      break
    fi
  done
fi

echo ""
echo "${C_BOLD}${C_CYAN}================================================================${C_RESET}"
echo "${C_BOLD}  USBuddy Home Assistant LAN Service Wizard${C_RESET}"
echo "${C_BOLD}${C_CYAN}================================================================${C_RESET}"
echo "  Host arch:  linux-${ARCHDIR}"
echo "  CPU:        ${CPU_MODEL} (${CPU_CORES} cores)"
echo "  Memory:     ${TOTAL_RAM_GB} GiB total (${AVAIL_RAM_GB} GiB available)"
echo "  GPU:        ${GPU_DESC}"
if [ -n "$DETECTED_STICK" ]; then
  echo "  Stick:      Detected USBuddy drive at ${C_GREEN}${DETECTED_STICK}${C_RESET}"
fi
echo ""

# ---------------------------------------------------------------------------
# Fetch latest release metadata + catalog.json up front so the wizard shows
# the REAL live catalog, sizes, and hardware fit tags.
# ---------------------------------------------------------------------------
echo "==> Fetching latest USBuddy release & model catalog from GitHub (${REPO})..."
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

CATALOG_FILE="${TMP_DIR}/official.catalog.json"
curl -fsSL "${BASE_DL}/official.catalog.json" -o "$CATALOG_FILE"

# Helper to install a GPU-matched llama.cpp server + sibling shared libraries
# atomically into a target bin dir (unlinking previous files first so running
# binaries never hit ETXTBSY).
install_llama_archive() {
  local dest_bin_dir="$1"
  local asset="$2"
  local url="https://github.com/ggml-org/llama.cpp/releases/download/${LLAMA_TAG}/${asset}"
  local out="${TMP_DIR}/${asset}"
  local unpack="${TMP_DIR}/llama-${asset%.tar.gz}"
  echo "==> Downloading llama.cpp ${LLAMA_TAG} (${asset})..."
  curl -fsSL "$url" -o "$out"
  mkdir -p "$unpack"
  tar -xzf "$out" -C "$unpack"
  find "$unpack" -type f \( -name 'llama-server' -o -name '*.so*' \) -exec sh -c '
    dest_dir="$1"; shift
    for src in "$@"; do
      base="$(basename "$src")"
      rm -f "${dest_dir}/${base}"
      cp -P "$src" "${dest_dir}/${base}"
    done
  ' _ "$dest_bin_dir" {} +
  find "$unpack" -type l -name '*.so*' -exec sh -c '
    dest_dir="$1"; shift
    for src in "$@"; do
      base="$(basename "$src")"
      rm -f "${dest_dir}/${base}"
      cp -P "$src" "${dest_dir}/${base}"
    done
  ' _ "$dest_bin_dir" {} +
  chmod +x "${dest_bin_dir}/llama-server" 2>/dev/null || true
}

install_llama_backend() {
  local dest_bin_dir="$1"
  local backend="$2"
  mkdir -p "$dest_bin_dir"
  # Remove stale backend-specific ggml libs when switching backends (e.g. cpu -> vulkan).
  rm -f "${dest_bin_dir}"/libggml-*.so* "${dest_bin_dir}"/libcudart*.so* "${dest_bin_dir}"/libcublas*.so* 2>/dev/null || true
  case "${backend}:${ARCHDIR}" in
    cuda:x64)
      install_llama_archive "$dest_bin_dir" "llama-${LLAMA_TAG}-bin-ubuntu-cuda-12.8-x64.tar.gz"
      install_llama_archive "$dest_bin_dir" "cudart-llama-${LLAMA_TAG}-bin-ubuntu-cuda-12.8-x64.tar.gz"
      ;;
    rocm:x64)
      install_llama_archive "$dest_bin_dir" "llama-${LLAMA_TAG}-bin-ubuntu-rocm-10.0-x64.tar.gz"
      ;;
    vulkan:x64)
      install_llama_archive "$dest_bin_dir" "llama-${LLAMA_TAG}-bin-ubuntu-vulkan-x64.tar.gz"
      ;;
    vulkan:arm64)
      install_llama_archive "$dest_bin_dir" "llama-${LLAMA_TAG}-bin-ubuntu-vulkan-arm64.tar.gz"
      ;;
    *)
      install_llama_archive "$dest_bin_dir" "llama-${LLAMA_TAG}-bin-ubuntu-${ARCHDIR}.tar.gz"
      ;;
  esac
}

# ---------------------------------------------------------------------------
# Fast in-place runtime update mode (`--update`) — keeps existing models,
# voice engines, and systemd unit untouched; atomically stages versions/$VER
# (and swaps llama-server if `--gpu <backend>` was explicitly passed).
# ---------------------------------------------------------------------------
if [ "$UPDATE_ONLY" = "true" ]; then
  if [ ! -f "${INSTALL_DIR}/current.json" ]; then
    echo "No existing USBuddy install found at ${INSTALL_DIR} (missing current.json)." >&2
    exit 1
  fi
  PREV_VER="$(jq -r '.active // empty' "${INSTALL_DIR}/current.json")"
  echo "==> Updating ${INSTALL_DIR} (${PREV_VER:-unknown} -> ${VER})..."
  RUNTIME_ASSET="usbuddy-runtime-linux-${ARCHDIR}"
  curl -fsSL "${BASE_DL}/SHA256SUMS.txt" -o "${TMP_DIR}/SHA256SUMS.txt"
  curl -fsSL "${BASE_DL}/${RUNTIME_ASSET}" -o "${TMP_DIR}/${RUNTIME_ASSET}"
  EXPECTED_SHA="$(awk -v f="$RUNTIME_ASSET" '{
    p = $2; sub(/^\*/, "", p);
    n = split(p, parts, "/");
    if (parts[n] == f) { print $1; exit }
  }' "${TMP_DIR}/SHA256SUMS.txt")"
  if [ -z "$EXPECTED_SHA" ]; then
    echo "${RUNTIME_ASSET} not found in SHA256SUMS.txt for ${TAG}." >&2
    exit 1
  fi
  printf '%s  %s\n' "$EXPECTED_SHA" "${TMP_DIR}/${RUNTIME_ASSET}" | sha256sum -c -
  chmod +x "${TMP_DIR}/${RUNTIME_ASSET}"
  "${TMP_DIR}/${RUNTIME_ASSET}" --version

  if [ "$PREV_VER" = "$VER" ]; then
    DEST_BIN="${INSTALL_DIR}/versions/${VER}/bin/linux-${ARCHDIR}/usbuddy-runtime"
    mkdir -p "$(dirname "$DEST_BIN")"
    cp "${TMP_DIR}/${RUNTIME_ASSET}" "${DEST_BIN}.tmp"
    chmod +x "${DEST_BIN}.tmp"
    mv -f "${DEST_BIN}.tmp" "$DEST_BIN"
  else
    STAGE_DIR="${INSTALL_DIR}/versions/${VER}.tmp"
    FINAL_DIR="${INSTALL_DIR}/versions/${VER}"
    rm -rf "$STAGE_DIR"
    if [ -n "$PREV_VER" ] && [ -d "${INSTALL_DIR}/versions/${PREV_VER}" ]; then
      cp -a "${INSTALL_DIR}/versions/${PREV_VER}" "$STAGE_DIR"
    else
      mkdir -p "$STAGE_DIR"
    fi
    mkdir -p "${STAGE_DIR}/bin/linux-${ARCHDIR}"
    cp "${TMP_DIR}/${RUNTIME_ASSET}" "${STAGE_DIR}/bin/linux-${ARCHDIR}/usbuddy-runtime"
    chmod +x "${STAGE_DIR}/bin/linux-${ARCHDIR}/usbuddy-runtime"
    jq -n --arg ver "$VER" '{schema: 1, version: $ver}' > "${STAGE_DIR}/version.json"
    rm -rf "$FINAL_DIR"
    mv "$STAGE_DIR" "$FINAL_DIR"
    jq -n --arg active "$VER" --arg prev "$PREV_VER" \
      '{schema: 1, active: $active, previous: (if $prev == "" then null else $prev end)}' \
      > "${INSTALL_DIR}/current.json.tmp"
    mv -f "${INSTALL_DIR}/current.json.tmp" "${INSTALL_DIR}/current.json"
  fi
  cp "$CATALOG_FILE" "${INSTALL_DIR}/catalog.json"

  # If the caller also passed an explicit `--gpu <backend>`, swap llama-server
  # cleanly in the active version dir without touching models or voice prefs.
  if [ "$GPU_BACKEND" != "auto" ]; then
    echo "==> Switching llama-server backend to '${GPU_BACKEND}'..."
    install_llama_backend "${INSTALL_DIR}/versions/${VER}/bin/linux-${ARCHDIR}" "$GPU_BACKEND"
  fi

  if systemctl list-unit-files usbuddy-ha.service >/dev/null 2>&1; then
    echo "==> Restarting usbuddy-ha.service..."
    systemctl restart usbuddy-ha
    for _ in 1 2 3 4 5 6 7 8 9 10; do
      if VER_JSON="$(curl -fsS --max-time 2 "http://127.0.0.1:${HTTP_PORT}/api/version" 2>/dev/null)"; then
        echo "    Live: ${VER_JSON}"
        break
      fi
      sleep 1
    done
  fi
  echo "${C_GREEN}Updated ${INSTALL_DIR} to v${VER} (rollback preserved: previous=${PREV_VER}).${C_RESET}"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: Install directory, optional stick copy, and GPU backend
# ---------------------------------------------------------------------------
if [ "$NON_INTERACTIVE" != "true" ]; then
  echo ""
  echo "${C_BOLD}Step 1/4 — Install Location & GPU Acceleration${C_RESET}"
  INSTALL_DIR="$(ask "  Install folder (no USB stick needed)" "$INSTALL_DIR")"

  if [ -z "$FROM_STICK" ] && [ -n "$DETECTED_STICK" ] && [ "$DETECTED_STICK" != "$INSTALL_DIR" ]; then
    if ask_yn "  Copy already-downloaded models/voice packs from ${DETECTED_STICK}?" "y"; then
      FROM_STICK="$DETECTED_STICK"
    fi
  fi

  if [ "$GPU_BACKEND" = "auto" ]; then
    GPU_BACKEND="$DETECTED_GPU_BACKEND"
  fi
  echo "  Available llama.cpp backends for linux-${ARCHDIR}:"
  if [ "$ARCHDIR" = "x64" ]; then
    echo "    1) cuda   — NVIDIA GPU (CUDA 12.8 + bundled cudart)"
    echo "    2) vulkan — NVIDIA / AMD / Intel GPU via Vulkan"
    echo "    3) rocm   — AMD GPU via ROCm"
    echo "    4) cpu    — CPU only"
    case "$GPU_BACKEND" in
      cuda) def_gpu="1" ;;
      vulkan) def_gpu="2" ;;
      rocm) def_gpu="3" ;;
      *) def_gpu="4" ;;
    esac
    gpu_pick="$(ask "  Select GPU backend (auto-detected: ${DETECTED_GPU_BACKEND})" "$def_gpu")"
    case "$gpu_pick" in
      1|cuda) GPU_BACKEND="cuda" ;;
      2|vulkan) GPU_BACKEND="vulkan" ;;
      3|rocm) GPU_BACKEND="rocm" ;;
      4|cpu) GPU_BACKEND="cpu" ;;
      *) GPU_BACKEND="$DETECTED_GPU_BACKEND" ;;
    esac
  else
    echo "    1) vulkan — GPU via Vulkan"
    echo "    2) cpu    — CPU only"
    case "$GPU_BACKEND" in
      vulkan) def_gpu="1" ;;
      *) def_gpu="2" ;;
    esac
    gpu_pick="$(ask "  Select compute backend (auto-detected: ${DETECTED_GPU_BACKEND})" "$def_gpu")"
    case "$gpu_pick" in
      1|vulkan) GPU_BACKEND="vulkan" ;;
      *) GPU_BACKEND="cpu" ;;
    esac
  fi
else
  [ "$GPU_BACKEND" = "auto" ] && GPU_BACKEND="$DETECTED_GPU_BACKEND"
fi

# ---------------------------------------------------------------------------
# Step 2: Interactive LLM picker from live catalog.json
# ---------------------------------------------------------------------------
fit_tag() {
  local size_bytes="$1"
  local model_mb=$((size_bytes / 1048576))
  # Include ~1.5 GiB headroom for 24k q8_0 KV cache + runtime overhead.
  local need_mb=$((model_mb + 1536))
  if [ "$need_mb" -le "$FIT_BUDGET_MB" ]; then
    printf '%s[fits %s]%s' "$C_GREEN" "$FIT_KIND" "$C_RESET"
  elif [ "$model_mb" -le "$((AVAIL_RAM_MB * 85 / 100))" ]; then
    if [ "$FIT_KIND" = "VRAM" ]; then
      printf '%s[partial GPU / RAM]%s' "$C_YELLOW" "$C_RESET"
    else
      printf '%s[tight RAM]%s' "$C_YELLOW" "$C_RESET"
    fi
  else
    printf '%s[too large]%s' "$C_RED" "$C_RESET"
  fi
}

# Build default suggested model based on detected hardware + CPU vs GPU (used
# only as a hint in the prompt or when --yes is passed without --models).
suggested_model_for_host() {
  if [ "$GPU_BACKEND" = "cpu" ]; then
    # CPU-only hosts: favor fast hybrid 2B-4B models over heavy 7B+ weights.
    if [ "$FIT_BUDGET_MB" -ge 10000 ]; then
      echo "qwen3.5-4b-q4_k_m"
    else
      echo "qwen3.5-2b-q4_k_m"
    fi
  elif [ "$FIT_BUDGET_MB" -ge 20000 ]; then
    echo "gemma-4-26b-a4b-it-q4_k_m"
  elif [ "$FIT_BUDGET_MB" -ge 9000 ]; then
    echo "qwen3.5-9b-q4_k_m"
  elif [ "$FIT_BUDGET_MB" -ge 6000 ]; then
    echo "qwen2.5-7b-instruct-q4_k_m"
  else
    echo "qwen3.5-4b-q4_k_m"
  fi
}

SELECTED_MODELS=()
show_model_menu() {
  local show_all="$1"
  MENU_IDS=()
  local jq_filter
  if [ "$show_all" = "true" ]; then
    jq_filter='.models[] | select(.auth == null and ((.capabilities | index("systemone")) == null)) | [.id, .display_name, (.size_bytes | tostring), (.capabilities | join(","))] | @tsv'
  else
    # Curated tool-calling Assist models (sorted by size).
    jq_filter='[.models[] | select(.auth == null and (.capabilities | index("function_calling")) != null and ((.capabilities | index("systemone")) == null))] | sort_by(.size_bytes)[] | [.id, .display_name, (.size_bytes | tostring), (.capabilities | join(","))] | @tsv'
  fi

  local idx=0 id name size_b caps size_gb tag
  while IFS=$'\t' read -r id name size_b caps; do
    idx=$((idx + 1))
    MENU_IDS+=("$id")
    size_gb="$(awk -v b="$size_b" 'BEGIN { printf "%4.1f GB", b/1073741824 }')"
    tag="$(fit_tag "$size_b")"
    printf '  %2d) %-38s  %s  %-22s %s\n' "$idx" "$name" "$size_gb" "$tag" "${C_DIM}${id}${C_RESET}"
  done < <(jq -r "$jq_filter" "$CATALOG_FILE")
}

if [ "$MODELS_EXPLICIT" = "true" ]; then
  if [ "$MODELS_ARG" != "none" ] && [ -n "$MODELS_ARG" ]; then
    IFS=',' read -r -a SELECTED_MODELS <<< "$MODELS_ARG"
  fi
elif [ "$NON_INTERACTIVE" = "true" ]; then
  if [ "$GPU_BACKEND" != "cpu" ]; then
    SELECTED_MODELS=("$(suggested_model_for_host)")
  else
    # CPU-only non-interactive default: Voice-only (STT + TTS). Pass --models <id> to opt into CPU LLM.
    SELECTED_MODELS=()
  fi
else
  echo ""
  echo "${C_BOLD}Step 2/4 — Choose LLM(s) for Home Assistant Assist${C_RESET}"
  if [ "$GPU_BACKEND" = "cpu" ]; then
    echo "${C_YELLOW}  WARNING: No discrete GPU selected (CPU-only mode).${C_RESET}"
    echo "${C_YELLOW}  Home Assistant Assist tool-calling on CPU typically takes 15-60s+ per turn${C_RESET}"
    echo "${C_YELLOW}  (HA's built-in intent engine handles normal commands in ~50 ms with no LLM).${C_RESET}"
    echo "${C_DIM}  Recommended on CPU-only boxes: press 's' for Voice-Only mode (Wyoming STT + TTS),${C_RESET}"
    echo "${C_DIM}  and run local LLMs on an NVIDIA/AMD GPU box (8+ GB VRAM) or Apple Silicon Mac.${C_RESET}"
    echo "${C_DIM}  It's FOSS — if you still want to test CPU inference, pick any model number below.${C_RESET}"
  else
    echo "${C_DIM}  Models below support Home Assistant tool calling (detected budget: $((FIT_BUDGET_MB / 1024)) GiB ${FIT_KIND}).${C_RESET}"
    echo "${C_DIM}  Pick one or more numbers (comma-separated, e.g. 8 or 8,11), 'a' for all catalog models, or 's' for Voice-Only.${C_RESET}"
  fi
  echo ""
  SHOW_ALL="false"
  SUGGESTED_ID="$(suggested_model_for_host)"
  while true; do
    show_model_menu "$SHOW_ALL"
    # Find menu index of suggested model for a helpful default on GPU hosts.
    DEFAULT_IDX=""
    for i in "${!MENU_IDS[@]}"; do
      if [ "${MENU_IDS[$i]}" = "$SUGGESTED_ID" ]; then
        DEFAULT_IDX="$((i + 1))"
        break
      fi
    done
    echo ""
    if [ "$SHOW_ALL" = "false" ]; then
      echo "   a) Show ALL catalog models (including coding & abliterated)"
    fi
    echo "   s) Voice-Only mode / Skip LLM download (Wyoming STT + TTS only, or keep existing .gguf)"
    if [ "$GPU_BACKEND" = "cpu" ]; then
      pick="$(ask "  Select model(s) [recommended on CPU: s = Voice-Only STT/TTS]" "s")"
    else
      pick="$(ask "  Select model(s) [suggested: ${DEFAULT_IDX} = ${SUGGESTED_ID}]" "$DEFAULT_IDX")"
    fi
    case "$pick" in
      a|A)
        SHOW_ALL="true"
        echo ""
        continue
        ;;
      s|S|none|NONE)
        SELECTED_MODELS=()
        break
        ;;
      *)
        SELECTED_MODELS=()
        VALID="true"
        IFS=',' read -r -a raw_picks <<< "$pick"
        for item in "${raw_picks[@]}"; do
          item="$(printf '%s' "$item" | tr -d '[:space:]')"
          [ -z "$item" ] && continue
          if [[ "$item" =~ ^[0-9]+$ ]] && [ "$item" -ge 1 ] && [ "$item" -le "${#MENU_IDS[@]}" ]; then
            SELECTED_MODELS+=("${MENU_IDS[$((item - 1))]}")
          elif jq -e --arg id "$item" '.models[] | select(.id == $id)' "$CATALOG_FILE" >/dev/null 2>&1; then
            SELECTED_MODELS+=("$item")
          else
            echo "  ${C_RED}Unrecognized choice '${item}'. Enter number(s) 1-${#MENU_IDS[@]}, a catalog id, 'a', or 's'.${C_RESET}"
            VALID="false"
            break
          fi
        done
        [ "$VALID" = "true" ] && break
        ;;
    esac
  done

  if [ ${#SELECTED_MODELS[@]} -gt 1 ] && [ -z "$PRELOAD_MODEL" ]; then
    echo ""
    echo "  Which model should preload into memory when the service boots?"
    for i in "${!SELECTED_MODELS[@]}"; do
      printf '    %d) %s\n' "$((i + 1))" "${SELECTED_MODELS[$i]}"
    done
    echo "    0) none (load lazily on first HA request)"
    p_pick="$(ask "  Preload choice" "1")"
    if [ "$p_pick" = "0" ] || [ "$p_pick" = "none" ]; then
      PRELOAD_MODEL="none"
    elif [[ "$p_pick" =~ ^[0-9]+$ ]] && [ "$p_pick" -ge 1 ] && [ "$p_pick" -le "${#SELECTED_MODELS[@]}" ]; then
      PRELOAD_MODEL="${SELECTED_MODELS[$((p_pick - 1))]}"
    else
      PRELOAD_MODEL="${SELECTED_MODELS[0]}"
    fi
  fi
fi

if [ -z "$PRELOAD_MODEL" ]; then
  if [ ${#SELECTED_MODELS[@]} -ge 1 ]; then
    PRELOAD_MODEL="${SELECTED_MODELS[0]}"
  elif [ -d "${INSTALL_DIR}/models" ] && [ -n "$(find "${INSTALL_DIR}/models" -maxdepth 1 -name '*.gguf' ! -name 'mmproj*' -print -quit 2>/dev/null || true)" ]; then
    PRELOAD_MODEL="auto"
  else
    PRELOAD_MODEL="none"
  fi
fi

# ---------------------------------------------------------------------------
# Step 3: Voice (Wyoming STT & TTS), Needle 3, and System-1 decision models
# ---------------------------------------------------------------------------
SELECTED_SYSTEMONE=()
if [ "$NON_INTERACTIVE" != "true" ] && [ "$VOICE_EXPLICIT" != "true" ]; then
  echo ""
  echo "${C_BOLD}Step 3/4 — Local Voice (Wyoming) & Smart-Home Add-ons${C_RESET}"
  echo ""
  echo "  Speech-to-Text (Wyoming STT on :10300):"
  echo "    1) whistle-multilingual         (17 MB  — fastest, supports HA room/device keyword biasing)"
  echo "    2) whisper-small-en             (465 MB — high accuracy English on LAN CPU/server)"
  echo "    3) whisper-large-v3-turbo-q5_0  (547 MB — best multilingual Whisper accuracy)"
  echo "    4) whisper-base-en              (141 MB — lightweight English Whisper)"
  echo "    5) moonshine-tiny-en            (96 MB  — fast ONNX English via sherpa-onnx)"
  echo "    6) sensevoice-multilingual      (156 MB — fast multilingual ONNX via sherpa-onnx)"
  echo "    7) None (skip STT)"
  stt_pick="$(ask "  Select STT engine/model" "1")"
  case "$stt_pick" in
    1) STT_MODEL="whistle-multilingual" ;;
    2) STT_MODEL="whisper-small-en" ;;
    3) STT_MODEL="whisper-large-v3-turbo-q5_0" ;;
    4) STT_MODEL="whisper-base-en" ;;
    5) STT_MODEL="moonshine-tiny-en" ;;
    6) STT_MODEL="sensevoice-multilingual" ;;
    7|none|s) STT_MODEL="none" ;;
    *) STT_MODEL="whistle-multilingual" ;;
  esac

  echo ""
  echo "  Text-to-Speech (Wyoming TTS on :10200):"
  echo "    1) piper-en-us-lessac-medium    (60 MB  — fast, crisp US English)"
  echo "    2) piper-en-us-amy-medium       (60 MB  — fast US English, Amy)"
  echo "    3) piper-en-gb-alba-medium      (60 MB  — fast UK English, Alba)"
  echo "    4) kokoro-en-v0_19              (106 MB — 11 studio-grade English voices, sherpa-onnx)"
  echo "    5) kokoro-multi-lang-v1_0       (106 MB — multilingual Kokoro voices, sherpa-onnx)"
  echo "    6) None (skip TTS)"
  tts_pick="$(ask "  Select TTS voice" "1")"
  case "$tts_pick" in
    1) TTS_MODEL="piper-en-us-lessac-medium" ;;
    2) TTS_MODEL="piper-en-us-amy-medium" ;;
    3) TTS_MODEL="piper-en-gb-alba-medium" ;;
    4) TTS_MODEL="kokoro-en-v0_19" ;;
    5) TTS_MODEL="kokoro-multi-lang-v1_0" ;;
    6|none|s) TTS_MODEL="none" ;;
    *) TTS_MODEL="piper-en-us-lessac-medium" ;;
  esac

  echo ""
  if ask_yn "  Install experimental Needle 3 tool router (35 MB, opt-in — off by default; HA's local matcher is faster)?" "n"; then
    INSTALL_NEEDLE3="true"
  else
    INSTALL_NEEDLE3="false"
  fi

  echo ""
  echo "  Optional System-1 Decision Models for HA Automations (usbuddy.decide):"
  echo "    1) None (skip)"
  echo "    2) laya-q8_0                    (400 MB — zero-token text Yes/No & scoring)"
  echo "    3) liquid-d1-omni-600m-q8_0     (970 MB — live HA camera snapshot + audio decisions)"
  echo "    4) Both Laya + Liquid d1-omni"
  s1_pick="$(ask "  Select System-1 models" "1")"
  case "$s1_pick" in
    2) SELECTED_SYSTEMONE=("laya-q8_0") ;;
    3) SELECTED_SYSTEMONE=("liquid-d1-omni-600m-q8_0") ;;
    4) SELECTED_SYSTEMONE=("laya-q8_0" "liquid-d1-omni-600m-q8_0") ;;
    *) SELECTED_SYSTEMONE=() ;;
  esac
else
  if [ "$SYSTEMONE_ARG" != "none" ] && [ -n "$SYSTEMONE_ARG" ]; then
    IFS=',' read -r -a SELECTED_SYSTEMONE <<< "$SYSTEMONE_ARG"
  fi
fi

# ---------------------------------------------------------------------------
# Step 4: Context window, KV cache, port & systemd service
# ---------------------------------------------------------------------------
OPEN_UFW="false"
if [ "$NON_INTERACTIVE" != "true" ]; then
  echo ""
  echo "${C_BOLD}Step 4/4 — Runtime & Service Settings${C_RESET}"
  CTX_TOKENS="$(ask "  Context window in tokens (HA Assist tools need >= 16384)" "$CTX_TOKENS")"
  KV_CACHE_TYPE="$(ask "  KV-cache quantization (q8_0 / f16 / q4_0)" "$KV_CACHE_TYPE")"
  HTTP_PORT="$(ask "  Ollama/OpenAI HTTP port" "$HTTP_PORT")"
  if ask_yn "  Install and start systemd service (usbuddy-ha.service)?" "y"; then
    SETUP_SYSTEMD="true"
  else
    SETUP_SYSTEMD="false"
  fi
  if [ "$(id -u)" -eq 0 ] && command -v ufw >/dev/null 2>&1 && ufw status 2>/dev/null | grep -qi "Status: active"; then
    if ask_yn "  UFW firewall is active — allow LAN access on ports ${HTTP_PORT}, 10300, 10200?" "y"; then
      OPEN_UFW="true"
    fi
  fi
fi

# ---------------------------------------------------------------------------
# Confirmation summary before downloading
# ---------------------------------------------------------------------------
echo ""
echo "${C_BOLD}==================== Install Plan ====================${C_RESET}"
echo "  Release:      USBuddy v${VER} (linux-${ARCHDIR})"
echo "  Install dir:  ${INSTALL_DIR}"
[ -n "$FROM_STICK" ] && echo "  Copy from:    ${FROM_STICK}"
echo "  GPU backend:  ${GPU_BACKEND} (llama.cpp ${LLAMA_TAG})"
echo "  LLMs:         ${SELECTED_MODELS[*]:-(none — keep existing / drop-in)}"
echo "  Preload:      ${PRELOAD_MODEL}"
echo "  STT (:10300): ${STT_MODEL}"
echo "  TTS (:10200): ${TTS_MODEL}"
echo "  Needle 3:     ${INSTALL_NEEDLE3}"
echo "  System-1:     ${SELECTED_SYSTEMONE[*]:-(none)}"
echo "  Context/KV:   ${CTX_TOKENS} tokens (${KV_CACHE_TYPE})"
echo "  HTTP port:    ${HTTP_PORT}"
echo "  systemd:      ${SETUP_SYSTEMD}"
echo "======================================================"
echo ""

if [ "$NON_INTERACTIVE" != "true" ]; then
  if ! ask_yn "Proceed with installation?" "y"; then
    echo "Aborted."
    exit 0
  fi
fi

# ---------------------------------------------------------------------------
# Download & verify USBuddy release archive
# ---------------------------------------------------------------------------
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

# Optional offline seed from an existing USBuddy stick
mkdir -p "$INSTALL_DIR"
if [ -n "$FROM_STICK" ] && [ -d "$FROM_STICK" ]; then
  echo "==> Copying models and voice packs from ${FROM_STICK} into ${INSTALL_DIR}..."
  if [ -d "${FROM_STICK}/models" ]; then
    mkdir -p "${INSTALL_DIR}/models"
    cp -Rn "${FROM_STICK}/models/." "${INSTALL_DIR}/models/" || true
  fi
fi

# Initialize folder layout if fresh
if [ ! -f "${INSTALL_DIR}/current.json" ]; then
  "$CLI" drive init "$INSTALL_DIR" "$VER" --catalog "$CATALOG_FILE" --profile home-assistant
fi

# Stage runtime + CLI into versions/$VER/bin/linux-$ARCHDIR/ atomically so
# overwriting a currently running binary never hits ETXTBSY ("Text file busy").
BIN_DIR="${INSTALL_DIR}/versions/${VER}/bin/linux-${ARCHDIR}"
mkdir -p "$BIN_DIR"
cp "$RUNTIME" "${BIN_DIR}/usbuddy-runtime.tmp"
chmod +x "${BIN_DIR}/usbuddy-runtime.tmp"
mv -f "${BIN_DIR}/usbuddy-runtime.tmp" "${BIN_DIR}/usbuddy-runtime"
cp "$CLI" "${BIN_DIR}/usbuddy-installer-cli.tmp"
chmod +x "${BIN_DIR}/usbuddy-installer-cli.tmp"
mv -f "${BIN_DIR}/usbuddy-installer-cli.tmp" "${BIN_DIR}/usbuddy-installer-cli"
jq -n --arg ver "$VER" '{schema: 1, version: $ver}' > "${INSTALL_DIR}/versions/${VER}/version.json"

PREV_VER="$(jq -r '.active // empty' "${INSTALL_DIR}/current.json" 2>/dev/null || true)"
if [ "$PREV_VER" != "$VER" ]; then
  jq -n --arg active "$VER" --arg prev "$PREV_VER" \
    '{schema: 1, active: $active, previous: (if $prev == "" then null else $prev end)}' \
    > "${INSTALL_DIR}/current.json.tmp"
  mv -f "${INSTALL_DIR}/current.json.tmp" "${INSTALL_DIR}/current.json"
fi

# Install GPU-matched llama.cpp server + sibling shared libraries
install_llama_backend "$BIN_DIR" "$GPU_BACKEND"

if [ ! -x "${BIN_DIR}/llama-server" ]; then
  echo "llama-server failed to install into ${BIN_DIR}." >&2
  exit 1
fi

# Sync catalog, license prefs, and profile
cp "$CATALOG_FILE" "${INSTALL_DIR}/catalog.json"
"$CLI" license set-prefs "$INSTALL_DIR" all
"$CLI" profile set "$INSTALL_DIR" home-assistant

# Download selected LLMs + System-1 models
if [ ${#SELECTED_MODELS[@]} -gt 0 ]; then
  for mid in "${SELECTED_MODELS[@]}"; do
    [ -z "$mid" ] && continue
    echo "==> Downloading model '${mid}' (SHA256 verified)..."
    "$CLI" model download "$INSTALL_DIR" "$mid"
  done
fi
if [ ${#SELECTED_SYSTEMONE[@]} -gt 0 ]; then
  for mid in "${SELECTED_SYSTEMONE[@]}"; do
    [ -z "$mid" ] && continue
    echo "==> Downloading System-1 model '${mid}' (SHA256 verified)..."
    "$CLI" model download "$INSTALL_DIR" "$mid"
  done
fi

# Helper to map voice model id -> engine name
voice_engine_for() {
  case "$1" in
    whistle-*|needle3) echo "whistle" ;;
    whisper-*) echo "whisper" ;;
    piper-*) echo "piper" ;;
    moonshine-*|sensevoice-*|kokoro-*) echo "sherpa-onnx" ;;
    *) echo "" ;;
  esac
}

NEEDED_VOICE_ENGINES=()
add_voice_engine() {
  local eng="$1" e
  [ -z "$eng" ] && return 0
  for e in "${NEEDED_VOICE_ENGINES[@]:-}"; do
    [ "$e" = "$eng" ] && return 0
  done
  NEEDED_VOICE_ENGINES+=("$eng")
}

[ "$STT_MODEL" != "none" ] && add_voice_engine "$(voice_engine_for "$STT_MODEL")"
[ "$TTS_MODEL" != "none" ] && add_voice_engine "$(voice_engine_for "$TTS_MODEL")"
[ "$INSTALL_NEEDLE3" = "true" ] && add_voice_engine "whistle"

for eng in "${NEEDED_VOICE_ENGINES[@]:-}"; do
  [ -z "$eng" ] && continue
  echo "==> Installing voice engine '${eng}' (linux-${ARCHDIR})..."
  "$CLI" voice install-engine "$INSTALL_DIR" "$eng" --target "linux-${ARCHDIR}"
done

if [ "$STT_MODEL" != "none" ]; then
  echo "==> Downloading STT model '${STT_MODEL}'..."
  "$CLI" voice download "$INSTALL_DIR" "$STT_MODEL"
fi
if [ "$TTS_MODEL" != "none" ]; then
  echo "==> Downloading TTS voice '${TTS_MODEL}'..."
  "$CLI" voice download "$INSTALL_DIR" "$TTS_MODEL"
fi
if [ "$INSTALL_NEEDLE3" = "true" ]; then
  echo "==> Downloading Needle 3 tool router..."
  "$CLI" voice download "$INSTALL_DIR" needle3
fi

# Persist chosen active STT / TTS / Needle 3 preferences
VOICE_PREF_ARGS=()
[ "$STT_MODEL" != "none" ] && VOICE_PREF_ARGS+=(--stt "$STT_MODEL")
[ "$TTS_MODEL" != "none" ] && VOICE_PREF_ARGS+=(--tts "$TTS_MODEL")
VOICE_PREF_ARGS+=(--needle-fast-path "$INSTALL_NEEDLE3")
"$CLI" voice set-active "$INSTALL_DIR" "${VOICE_PREF_ARGS[@]}"

# Ensure Linux shared libs required by usbuddy-runtime are installed
if [ "$(id -u)" -eq 0 ] && command -v apt-get >/dev/null 2>&1; then
  MISSING_PKGS=()
  has_shared_lib "libgtk-3.so.0" || MISSING_PKGS+=(libgtk-3-0)
  has_shared_lib "libxdo.so.3" || MISSING_PKGS+=(libxdo3)
  has_shared_lib "libayatana-appindicator3.so.1" || MISSING_PKGS+=(libayatana-appindicator3-1)
  if [ "$GPU_BACKEND" = "vulkan" ] && ! has_shared_lib "libvulkan.so.1"; then
    MISSING_PKGS+=(libvulkan1)
  fi
  if [ ${#MISSING_PKGS[@]} -gt 0 ]; then
    echo "==> Installing Linux shared libraries: ${MISSING_PKGS[*]}..."
    DEBIAN_FRONTEND=noninteractive apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends "${MISSING_PKGS[@]}"
  fi
fi

if [ "$OPEN_UFW" = "true" ]; then
  echo "==> Opening UFW ports ${HTTP_PORT}, 10300, 10200..."
  ufw allow "${HTTP_PORT}/tcp" comment "USBuddy Ollama API" >/dev/null
  ufw allow "10300/tcp" comment "USBuddy Wyoming STT" >/dev/null
  ufw allow "10200/tcp" comment "USBuddy Wyoming TTS" >/dev/null
fi

LAN_IP="$(hostname -I 2>/dev/null | awk '{print $1}' || echo "<this-server-ip>")"
PRELOAD_FLAG=""
if [ -n "$PRELOAD_MODEL" ] && [ "$PRELOAD_MODEL" != "none" ]; then
  PRELOAD_FLAG="--preload ${PRELOAD_MODEL}"
fi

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
ExecStart=/bin/bash -c 'ACTIVE=\$(jq -r ".active" "${INSTALL_DIR}/current.json"); exec "${INSTALL_DIR}/versions/\$ACTIVE/bin/linux-${ARCHDIR}/usbuddy-runtime" serve --drive "${INSTALL_DIR}" --bind 0.0.0.0 --port ${HTTP_PORT} --headless --homeassistant ${PRELOAD_FLAG} --ctx-tokens ${CTX_TOKENS} --kv-cache-type ${KV_CACHE_TYPE} --idle-timeout-secs 0'
Restart=on-failure
RestartSec=5

[Install]
WantedBy=multi-user.target
EOF
    systemctl daemon-reload
    systemctl enable --now usbuddy-ha
    systemctl restart usbuddy-ha
    echo "==> Verifying live API on http://127.0.0.1:${HTTP_PORT}..."
    API_OK="false"
    for _ in 1 2 3 4 5 6 7 8 9 10; do
      if VER_JSON="$(curl -fsS --max-time 2 "http://127.0.0.1:${HTTP_PORT}/api/version" 2>/dev/null)"; then
        echo "    /api/version -> ${VER_JSON}"
        TAGS_COUNT="$(curl -fsS --max-time 3 "http://127.0.0.1:${HTTP_PORT}/api/tags" 2>/dev/null | jq -r '.models | length' 2>/dev/null || echo "?")"
        echo "    /api/tags    -> ${TAGS_COUNT} model(s) ready"
        API_OK="true"
        break
      fi
      sleep 1
    done
    if [ "$API_OK" != "true" ]; then
      echo "${C_YELLOW}Warning: service did not respond within 10s. Check: journalctl -u usbuddy-ha -n 50${C_RESET}" >&2
    fi
  fi
fi

HAS_LOCAL_LLM="false"
if [ ${#SELECTED_MODELS[@]} -ge 1 ] || ( [ -d "${INSTALL_DIR}/models" ] && [ -n "$(find "${INSTALL_DIR}/models" -maxdepth 1 -name '*.gguf' ! -name 'mmproj*' -print -quit 2>/dev/null || true)" ] ); then
  HAS_LOCAL_LLM="true"
fi

echo ""
echo "${C_BOLD}${C_GREEN}================================================================${C_RESET}"
if [ "$HAS_LOCAL_LLM" = "true" ]; then
  echo "${C_BOLD}USBuddy Home Assistant LAN Service Ready (v${VER}, GPU=${GPU_BACKEND})${C_RESET}"
else
  echo "${C_BOLD}USBuddy Home Assistant Voice Host Ready (v${VER}, Voice-Only STT/TTS)${C_RESET}"
fi
echo "  Install folder: ${INSTALL_DIR}"
echo "  Live logs:      journalctl -u usbuddy-ha -f"
echo ""
echo "Connect from Home Assistant:"
STEP_NUM=1
if [ "$HAS_LOCAL_LLM" = "true" ]; then
  echo "  ${STEP_NUM}. Ollama:  Settings -> Devices & Services -> Add Integration -> Ollama"
  echo "              URL: http://${LAN_IP}:${HTTP_PORT}"
  echo "              Open Ollama -> Add Conversation agent -> pick your model"
  echo "              Enable 'Control Home Assistant' (Assist)"
  echo "              Keep 'Prefer handling commands locally' ON in Voice Assistants (~50 ms standard commands)"
  STEP_NUM=$((STEP_NUM + 1))
fi
if [ "$STT_MODEL" != "none" ]; then
  echo "  ${STEP_NUM}. STT:     Add Integration -> Wyoming Protocol -> ${LAN_IP} port 10300 (${STT_MODEL})"
  STEP_NUM=$((STEP_NUM + 1))
fi
if [ "$TTS_MODEL" != "none" ]; then
  echo "  ${STEP_NUM}. TTS:     Add Integration -> Wyoming Protocol -> ${LAN_IP} port 10200 (${TTS_MODEL})"
fi
if [ "$HAS_LOCAL_LLM" = "true" ]; then
  echo ""
  echo "Recommended Assist system prompt (paste into your Ollama Conversation agent):"
  echo "  You are a fast, local Home Assistant voice assistant."
  echo "  When asked to control a device, scene, timer, or check home state, call the provided Home Assistant tools immediately instead of saying you did it."
  echo "  Only reference devices, areas, and states listed in the context. Never invent entities or guess results."
  echo "  Reply in 1-2 short plain-text sentences meant to be spoken aloud. No markdown, asterisks, bullet lists, or emojis, and never narrate tool calls."
else
  echo ""
  echo "Voice-Only tip: Keep 'Home Assistant' as your Conversation agent in Settings -> Voice Assistants"
  echo "for ~50 ms local intent handling paired with USBuddy's local Wyoming STT/TTS."
fi
echo "${C_BOLD}${C_GREEN}================================================================${C_RESET}"
