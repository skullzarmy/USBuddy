#!/usr/bin/env bash
set -euo pipefail

OPTIONS_FILE="/data/options.json"
DRIVE_PATH=""
PRELOAD_MODEL="auto"
CONTEXT_LENGTH="4096"
KV_CACHE_TYPE="q8_0"
IDLE_TIMEOUT="0"
WYOMING_STT_PORT="10300"
WYOMING_TTS_PORT="10200"
AUTO_INSTALL_INTEGRATION="true"

if [ -f "$OPTIONS_FILE" ]; then
  DRIVE_PATH="$(jq -r '.drive_path // empty' "$OPTIONS_FILE")"
  PRELOAD_MODEL="$(jq -r '.preload_model // "auto"' "$OPTIONS_FILE")"
  CONTEXT_LENGTH="$(jq -r '.context_length // 4096' "$OPTIONS_FILE")"
  KV_CACHE_TYPE="$(jq -r '.kv_cache_type // "q8_0"' "$OPTIONS_FILE")"
  IDLE_TIMEOUT="$(jq -r '.idle_timeout_secs // 0' "$OPTIONS_FILE")"
  WYOMING_STT_PORT="$(jq -r '.wyoming_stt_port // 10300' "$OPTIONS_FILE")"
  WYOMING_TTS_PORT="$(jq -r '.wyoming_tts_port // 10200' "$OPTIONS_FILE")"
  AUTO_INSTALL_INTEGRATION="$(jq -r 'if .auto_install_integration == null then "true" else (.auto_install_integration | tostring) end' "$OPTIONS_FILE")"
fi

# Automatically install/update the optional companion HA custom integration
# into Home Assistant's config directory (zero manual file copying or HACS).
if [ "$AUTO_INSTALL_INTEGRATION" = "true" ] && [ -d "/opt/usbuddy-integration/usbuddy" ]; then
  HA_CFG_DIR=""
  if [ -d "/homeassistant" ]; then
    HA_CFG_DIR="/homeassistant"
  elif [ -d "/config" ]; then
    HA_CFG_DIR="/config"
  fi
  if [ -n "$HA_CFG_DIR" ]; then
    DEST="$HA_CFG_DIR/custom_components/usbuddy"
    SRC_VER="$(jq -r '.version // "0"' /opt/usbuddy-integration/usbuddy/manifest.json 2>/dev/null || echo "0")"
    CUR_VER="$(jq -r '.version // ""' "$DEST/manifest.json" 2>/dev/null || echo "")"
    if [ ! -d "$DEST" ] || [ "$CUR_VER" != "$SRC_VER" ]; then
      mkdir -p "$HA_CFG_DIR/custom_components"
      rm -rf "$DEST"
      cp -R /opt/usbuddy-integration/usbuddy "$DEST"
      echo "USBuddy Add-on: installed companion integration custom_components/usbuddy v${SRC_VER} in ${HA_CFG_DIR}."
      echo "  Restart Home Assistant once to activate usbuddy.decide and usbuddy.sync_keywords."
    fi
  fi
fi

# Auto-discover the mounted USBuddy stick under /media, /share, or /mnt when
# drive_path is left blank.
if [ -z "$DRIVE_PATH" ]; then
  for base in /media /share /mnt; do
    if [ -f "$base/current.json" ]; then
      DRIVE_PATH="$base"
      break
    fi
    if [ -d "$base" ]; then
      for sub in "$base"/*; do
        if [ -f "$sub/current.json" ]; then
          DRIVE_PATH="$sub"
          break 2
        fi
      done
    fi
  done
fi

if [ -z "$DRIVE_PATH" ] || [ ! -f "$DRIVE_PATH/current.json" ]; then
  echo "USBuddy Add-on: could not find a mounted USBuddy drive (missing current.json)." >&2
  echo "  1. Plug your USBuddy stick into the Home Assistant host." >&2
  echo "  2. In Home Assistant: Settings -> System -> Storage -> Local Disk Storage -> mount as Media." >&2
  echo "  3. Or set 'drive_path' explicitly in the add-on Configuration tab and restart." >&2
  exit 1
fi

ACTIVE="$(jq -r '.active // empty' "$DRIVE_PATH/current.json")"
if [ -z "$ACTIVE" ]; then
  echo "USBuddy Add-on: could not read active version from $DRIVE_PATH/current.json" >&2
  exit 1
fi

ARCH="$(uname -m)"
case "$ARCH" in
  x86_64|amd64) ARCHDIR=x64 ;;
  aarch64|arm64) ARCHDIR=arm64 ;;
  *) echo "USBuddy Add-on: unsupported architecture '$ARCH'" >&2; exit 1 ;;
esac

BIN="$DRIVE_PATH/versions/$ACTIVE/bin/linux-${ARCHDIR}/usbuddy-runtime"
if [ ! -x "$BIN" ]; then
  echo "USBuddy Add-on: linux-${ARCHDIR} runtime not installed on the stick." >&2
  echo "  Expected: $BIN" >&2
  echo "  Fix on your computer with:" >&2
  echo "    usbuddy-installer-cli engine install <drive> --target linux-${ARCHDIR}" >&2
  echo "    usbuddy-installer-cli install-runtime <drive> --from-release --target linux-${ARCHDIR}" >&2
  exit 1
fi

echo "USBuddy Add-on: starting runtime $ACTIVE from $DRIVE_PATH (linux-${ARCHDIR}, ctx=${CONTEXT_LENGTH}, kv=${KV_CACHE_TYPE})"
ARGS=(
  serve
  --drive "$DRIVE_PATH"
  --bind 0.0.0.0
  --port 8765
  --headless
  --homeassistant
  --idle-timeout-secs "$IDLE_TIMEOUT"
  --wyoming-stt-port "$WYOMING_STT_PORT"
  --wyoming-tts-port "$WYOMING_TTS_PORT"
)

# Pass --ctx-tokens / --kv-cache-type when supported by the runtime binary (v0.1.7+).
if "$BIN" serve --help 2>&1 | grep -q -- "--ctx-tokens"; then
  ARGS+=(--ctx-tokens "$CONTEXT_LENGTH" --kv-cache-type "$KV_CACHE_TYPE")
fi

if [ -n "$PRELOAD_MODEL" ] && [ "$PRELOAD_MODEL" != "none" ]; then
  ARGS+=(--preload "$PRELOAD_MODEL")
fi

exec "$BIN" "${ARGS[@]}"
