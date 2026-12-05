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
AUTO_UPDATE_STICK="false"
RELEASE_REPO="${USBUDDY_RELEASE_REPO:-skullzarmy/USBuddy}"
UPDATE_POLL_SECS="${USBUDDY_UPDATE_POLL_SECS:-900}"
ADDON_VERSION=""
if [ -f "/opt/usbuddy-addon-config.yaml" ]; then
  ADDON_VERSION="$(awk -F: '/^[[:space:]]*version:/ { gsub(/["'\''[:space:]]/, "", $2); print $2; exit }' /opt/usbuddy-addon-config.yaml || true)"
fi

if [ -f "$OPTIONS_FILE" ]; then
  DRIVE_PATH="$(jq -r '.drive_path // empty' "$OPTIONS_FILE")"
  PRELOAD_MODEL="$(jq -r '.preload_model // "auto"' "$OPTIONS_FILE")"
  CONTEXT_LENGTH="$(jq -r '.context_length // 4096' "$OPTIONS_FILE")"
  KV_CACHE_TYPE="$(jq -r '.kv_cache_type // "q8_0"' "$OPTIONS_FILE")"
  IDLE_TIMEOUT="$(jq -r '.idle_timeout_secs // 0' "$OPTIONS_FILE")"
  WYOMING_STT_PORT="$(jq -r '.wyoming_stt_port // 10300' "$OPTIONS_FILE")"
  WYOMING_TTS_PORT="$(jq -r '.wyoming_tts_port // 10200' "$OPTIONS_FILE")"
  AUTO_INSTALL_INTEGRATION="$(jq -r 'if .auto_install_integration == null then "true" else (.auto_install_integration | tostring) end' "$OPTIONS_FILE")"
  AUTO_UPDATE_STICK="$(jq -r 'if .auto_update_stick == null then "false" else (.auto_update_stick | tostring) end' "$OPTIONS_FILE")"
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

# Returns 0 if semver $1 is strictly greater than $2 (using GNU sort -V).
version_gt() {
  [ "$1" != "$2" ] && [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -n1)" = "$1" ]
}

# Opt-in, SHA256-verified, atomic shadow-tree in-place stick runtime updater.
# Never blocks startup if offline or if GitHub/verification fails.
maybe_update_stick() {
  local api_url="https://api.github.com/repos/${RELEASE_REPO}/releases/latest"
  local release_json tag latest asset_name base_dl tmp_dir sums_file bin_file expected_sha cur_bin cur_bin_ver

  echo "USBuddy Add-on: checking GitHub Releases (${RELEASE_REPO}) for stick runtime updates..."
  if ! release_json="$(curl -fsSL --connect-timeout 5 --max-time 15 \
      -H "Accept: application/vnd.github+json" \
      -H "User-Agent: usbuddy-ha-addon" \
      "$api_url" 2>&1)"; then
    echo "USBuddy Add-on: update check skipped (offline or GitHub unreachable): $release_json" >&2
    return 0
  fi

  tag="$(printf '%s' "$release_json" | jq -r '.tag_name // empty')"
  latest="${tag#v}"
  if [ -z "$latest" ]; then
    echo "USBuddy Add-on: update check skipped (no release tag_name found)." >&2
    return 0
  fi

  cur_bin="$DRIVE_PATH/versions/$ACTIVE/bin/linux-${ARCHDIR}/usbuddy-runtime"
  cur_bin_ver=""
  if [ -x "$cur_bin" ]; then
    cur_bin_ver="$("$cur_bin" --version 2>/dev/null | awk '{print $NF}' || true)"
  fi

  local need_new_tree="false"
  local need_heal_bin="false"
  if version_gt "$latest" "$ACTIVE"; then
    need_new_tree="true"
  elif [ "$latest" = "$ACTIVE" ] && { [ ! -x "$cur_bin" ] || [ -z "$cur_bin_ver" ] || version_gt "$latest" "$cur_bin_ver"; }; then
    need_heal_bin="true"
  else
    echo "USBuddy Add-on: stick runtime v${ACTIVE} (binary ${cur_bin_ver:-unknown}) is up to date (latest v${latest})."
    return 0
  fi

  asset_name="usbuddy-runtime-linux-${ARCHDIR}"
  base_dl="https://github.com/${RELEASE_REPO}/releases/download/${tag}"
  tmp_dir="$(mktemp -d /tmp/usbuddy-update.XXXXXX)"
  trap 'rm -rf "${tmp_dir:-}"' RETURN

  sums_file="${tmp_dir}/SHA256SUMS.txt"
  bin_file="${tmp_dir}/${asset_name}"

  echo "USBuddy Add-on: downloading ${asset_name} (${tag}) + SHA256SUMS.txt..."
  if ! curl -fsSL --connect-timeout 10 --max-time 30 "${base_dl}/SHA256SUMS.txt" -o "$sums_file"; then
    echo "USBuddy Add-on: failed to download SHA256SUMS.txt for ${tag}; keeping v${ACTIVE}." >&2
    return 0
  fi

  expected_sha="$(awk -v f="$asset_name" '{
    p = $2;
    sub(/^\*/, "", p);
    n = split(p, parts, "/");
    if (parts[n] == f) { print $1; exit }
  }' "$sums_file")"
  if [ -z "$expected_sha" ]; then
    echo "USBuddy Add-on: ${asset_name} not listed in SHA256SUMS.txt for ${tag}; keeping v${ACTIVE}." >&2
    return 0
  fi

  if ! curl -fsSL --connect-timeout 10 --max-time 180 "${base_dl}/${asset_name}" -o "$bin_file"; then
    echo "USBuddy Add-on: failed to download ${asset_name} for ${tag}; keeping v${ACTIVE}." >&2
    return 0
  fi

  if ! printf '%s  %s\n' "$expected_sha" "$bin_file" | sha256sum -c - >/dev/null 2>&1; then
    echo "USBuddy Add-on: SHA256 verification FAILED for ${asset_name} (${tag}); aborting update." >&2
    return 0
  fi

  chmod +x "$bin_file"
  if ! "$bin_file" --version >/dev/null 2>&1; then
    echo "USBuddy Add-on: downloaded binary failed --version sanity check; aborting update." >&2
    return 0
  fi
  echo "USBuddy Add-on: SHA256 verified (${expected_sha:0:12}...) and binary check passed."

  if [ "$need_new_tree" = "true" ]; then
    local stage_dir="$DRIVE_PATH/versions/${latest}.tmp"
    local final_dir="$DRIVE_PATH/versions/${latest}"
    local cur_tmp="$DRIVE_PATH/current.json.tmp"

    rm -rf "$stage_dir"
    if [ -d "$DRIVE_PATH/versions/$ACTIVE" ]; then
      cp -R "$DRIVE_PATH/versions/$ACTIVE" "$stage_dir"
    else
      mkdir -p "$stage_dir"
    fi
    mkdir -p "$stage_dir/bin/linux-${ARCHDIR}"
    cp "$bin_file" "$stage_dir/bin/linux-${ARCHDIR}/usbuddy-runtime"
    chmod +x "$stage_dir/bin/linux-${ARCHDIR}/usbuddy-runtime"
    jq -n --arg ver "$latest" '{schema: 1, version: $ver}' > "$stage_dir/version.json"
    sync

    rm -rf "$final_dir"
    mv "$stage_dir" "$final_dir"
    jq -n --arg active "$latest" --arg prev "$ACTIVE" '{schema: 1, active: $active, previous: $prev}' > "$cur_tmp"
    sync
    mv -f "$cur_tmp" "$DRIVE_PATH/current.json"
    sync

    echo "USBuddy Add-on: atomically updated stick ${ACTIVE} -> ${latest} (rollback preserved: previous=${ACTIVE})."
    ACTIVE="$latest"
  elif [ "$need_heal_bin" = "true" ]; then
    mkdir -p "$(dirname "$cur_bin")"
    cp "$bin_file" "${cur_bin}.tmp"
    chmod +x "${cur_bin}.tmp"
    sync
    mv -f "${cur_bin}.tmp" "$cur_bin"
    sync
    echo "USBuddy Add-on: repaired linux-${ARCHDIR} runtime binary in place to v${latest}."
  fi
}

if [ "$AUTO_UPDATE_STICK" = "true" ]; then
  maybe_update_stick || echo "USBuddy Add-on: in-place stick update failed; continuing with v${ACTIVE}." >&2
elif [ -n "$ADDON_VERSION" ] && [ "$ACTIVE" != "$ADDON_VERSION" ]; then
  echo "USBuddy Add-on: WARNING — add-on is v${ADDON_VERSION} but stick is still running v${ACTIVE}." >&2
  echo "  Enable 'auto_update_stick: true' in Configuration (and restart) to keep the stick runtime in sync." >&2
fi

build_runtime_args() {
  local bin="$1"
  RUNTIME_ARGS=(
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
  if "$bin" serve --help 2>&1 | grep -q -- "--ctx-tokens"; then
    RUNTIME_ARGS+=(--ctx-tokens "$CONTEXT_LENGTH" --kv-cache-type "$KV_CACHE_TYPE")
  fi
  if [ -n "$PRELOAD_MODEL" ] && [ "$PRELOAD_MODEL" != "none" ]; then
    RUNTIME_ARGS+=(--preload "$PRELOAD_MODEL")
  fi
}

verify_local_api() {
  local i ver
  for i in 1 2 3 4 5 6 7 8 9 10; do
    if ver="$(curl -fsS --max-time 2 http://127.0.0.1:8765/api/version 2>/dev/null)"; then
      echo "USBuddy Add-on: Ollama API live on http://localhost:8765 and http://127.0.0.1:8765 (${ver})"
      return 0
    fi
    sleep 1
  done
  echo "USBuddy Add-on: WARNING — local health check on http://127.0.0.1:8765/api/version did not reply within 10s." >&2
}

CHILD_PID=""
STOPPING="false"

handle_stop() {
  STOPPING="true"
  if [ -n "$CHILD_PID" ] && kill -0 "$CHILD_PID" 2>/dev/null; then
    kill -TERM "$CHILD_PID" 2>/dev/null || true
    wait "$CHILD_PID" 2>/dev/null || true
  fi
  exit 0
}

trap handle_stop TERM INT

while true; do
  BIN="$DRIVE_PATH/versions/$ACTIVE/bin/linux-${ARCHDIR}/usbuddy-runtime"
  if [ ! -x "$BIN" ]; then
    echo "USBuddy Add-on: linux-${ARCHDIR} runtime not installed on the stick." >&2
    echo "  Expected: $BIN" >&2
    echo "  Fix: enable 'auto_update_stick: true' in the add-on Configuration tab and restart," >&2
    echo "  or run on your computer:" >&2
    echo "    usbuddy-installer-cli engine install <drive> --target linux-${ARCHDIR}" >&2
    echo "    usbuddy-installer-cli install-runtime <drive> --from-release --target linux-${ARCHDIR}" >&2
    exit 1
  fi

  build_runtime_args "$BIN"
  echo "USBuddy Add-on: starting runtime $ACTIVE from $DRIVE_PATH (linux-${ARCHDIR}, ctx=${CONTEXT_LENGTH}, kv=${KV_CACHE_TYPE}, host_network=true)"

  if [ "$AUTO_UPDATE_STICK" != "true" ]; then
    ( verify_local_api ) &
    exec "$BIN" "${RUNTIME_ARGS[@]}"
  fi

  # Supervised loop when auto_update_stick is enabled: periodically check
  # GitHub Releases and hot-restart into the newly staged version so the
  # running stick runtime never drifts behind a published release.
  "$BIN" "${RUNTIME_ARGS[@]}" &
  CHILD_PID=$!
  ( verify_local_api ) &

  LAST_CHECK="$(date +%s)"
  RESTART_FOR_UPDATE="false"
  while kill -0 "$CHILD_PID" 2>/dev/null; do
    sleep 5
    [ "$STOPPING" = "true" ] && break
    NOW="$(date +%s)"
    if [ $((NOW - LAST_CHECK)) -ge "$UPDATE_POLL_SECS" ]; then
      LAST_CHECK="$NOW"
      PREV_ACTIVE="$ACTIVE"
      maybe_update_stick || true
      if [ "$ACTIVE" != "$PREV_ACTIVE" ]; then
        echo "USBuddy Add-on: restarting runtime in place (${PREV_ACTIVE} -> ${ACTIVE})..."
        RESTART_FOR_UPDATE="true"
        kill -TERM "$CHILD_PID" 2>/dev/null || true
        wait "$CHILD_PID" 2>/dev/null || true
        break
      fi
    fi
  done

  [ "$STOPPING" = "true" ] && exit 0
  if [ "$RESTART_FOR_UPDATE" = "true" ]; then
    continue
  fi
  wait "$CHILD_PID"
  exit $?
done
