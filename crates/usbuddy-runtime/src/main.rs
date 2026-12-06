use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::PathBuf,
    process::{Child, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Path as AxumPath, Request, State},
    http::{HeaderMap, Method, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, post},
};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use clap::{Parser, Subcommand};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use usbuddy_core::{
    bridge,
    catalog::{Advisory, Catalog, ModelEntry, load_catalog},
    compiled_version,
    diag::{DriveSpeedReport, GpuBackend, detect_backend_from_llama_log, probe_drive_read_speed},
    gguf::ArchMeta,
    hash::verify_file_hash,
    layout::{DriveLayout, DropInModel},
    platform::detect_platform,
    prompts::{PromptPreset, load_presets},
    ram::{
        FitBand, KvCacheType, RamDecision, RamEstimateInput, assess_combined_fit, assess_fit,
        detect_memory, estimate_kv_bytes_per_token_from_size,
    },
    session_docs::{SessionDocStore, SessionDocSummary},
    vault::{VaultKey, init_vault, read_secret_file, unlock_vault, write_secret_file},
    voice::{DriveProfileConfig, NeedleReplyMode, VoicePrefs},
    zim::{KnowledgeHit, KnowledgePack, discover_packs, format_knowledge_block, search_packs},
};

// The web UI is a React SPA built by Vite into ui/web/dist with fixed
// filenames (no content hashes) precisely so these embeds stay stable.
// The built dist/ is committed, so a plain `cargo build` needs no npm.
// After changing ui/web sources, run `npm --prefix ui/web run build`.
const INDEX_HTML: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../ui/web/dist/index.html"
));
const APP_JS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../ui/web/dist/assets/app.js"
));
const STYLES_CSS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../ui/web/dist/assets/styles.css"
));
/// Embedded JPG icon, decoded at runtime into RGBA for both the tray and
/// the in-browser favicon-ish PNG endpoint. Cross-platform: same bytes are
/// used on macOS, Linux, and Windows.
const ICON_PNG: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/usbuddy-icon.png"
));

mod anthropic;
mod cactus_ffi;
mod chats;
mod mcp;
mod mimir_client;
mod ollama;
mod tray;
mod voice_runtime;

const BRIDGE_TOKEN_AAD: &[u8] = b"usbuddy:secret:bridge-token";
/// Max JSON body size for `/api/session/files` (8 MiB raw file ≈ 10.7 MiB base64 + JSON envelope).
const SESSION_FILE_BODY_LIMIT_BYTES: usize = 12 * 1024 * 1024;

/// Port used internally by llama-server; separate from the runtime's own port.
const LLAMA_SERVER_PORT: u16 = 8766;

/// Default port for the runtime's own HTTP server (chat UI + `/api` + the
/// editor bridge's `/v1`).
const DEFAULT_PORT: u16 = 8765;

/// Request-body ceiling for the chat UI proxy.
const CHAT_BODY_LIMIT_BYTES: usize = 10 * 1024 * 1024;

/// Request-body ceiling for the editor bridge. Higher than the chat UI's:
/// agentic clients (Cline, Roo Code) attach whole files, and a hard failure
/// at the transport layer is far more confusing than a context-overflow
/// error from the model.
const BRIDGE_BODY_LIMIT_BYTES: usize = 32 * 1024 * 1024;

/// Base non-KV runtime overhead assumed on 8 GB+ desktops/servers.
const RUNTIME_OVERHEAD_BYTES: u64 = 512 * 1024 * 1024;
/// Smaller non-KV runtime overhead budget on < 8 GB SBCs (Raspberry Pi 4, HA Green).
const SBC_RUNTIME_OVERHEAD_BYTES: u64 = 256 * 1024 * 1024;

fn runtime_overhead_for_host(memory: usbuddy_core::ram::MemorySnapshot) -> u64 {
    if memory.total_bytes > 0 && memory.total_bytes < 8 * 1_073_741_824 {
        SBC_RUNTIME_OVERHEAD_BYTES
    } else {
        RUNTIME_OVERHEAD_BYTES
    }
}

fn parse_kv_cache_override(raw: Option<&str>) -> Option<KvCacheType> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "f16" => Some(KvCacheType::F16),
        "q8_0" | "q8" => Some(KvCacheType::Q8_0),
        "q4_0" | "q4" => Some(KvCacheType::Q4_0),
        _ => None, // "auto" or empty -> adaptive default
    }
}

/// Default idle-unload threshold in seconds. After this much inactivity the
/// runtime SIGTERMs llama-server to release mlocked weights. Set to 0 via
/// `--idle-timeout-secs 0` to disable.
const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 300;

/// How often the idle-watch task wakes up to check the last-activity stamp.
const IDLE_CHECK_INTERVAL_SECS: u64 = 15;

/// How long /api/launch will wait for llama-server to become healthy before
/// giving up and reporting the failure to the UI. A cold load of a 7-8B Q4
/// model off USB 3.0 is typically 5–30s; an 8B Q8 off a slow stick can push
/// past 60s. Five minutes is a deliberately generous ceiling — past that
/// something is genuinely wrong (corrupt weights, wrong-arch binary).
const LLAMA_READY_TIMEOUT_SECS: u64 = 300;

/// Poll interval against llama-server's /health endpoint while it's loading.
const LLAMA_READY_POLL_MS: u64 = 250;

#[derive(Debug, Parser)]
#[command(name = "usbuddy-runtime", version = compiled_version(), about = "USBuddy portable runtime wrapper")]
struct Cli {
    #[command(subcommand)]
    command: RuntimeCommand,
}

#[derive(Debug, Subcommand)]
enum RuntimeCommand {
    /// Serve the chat UI and runtime API on localhost (or an explicit bind address).
    Serve {
        #[arg(long)]
        drive: PathBuf,
        /// Interface to bind on. Defaults strictly to loopback (127.0.0.1).
        /// Pass `--bind 0.0.0.0` explicitly for Home Assistant LAN/container use.
        #[arg(long, default_value_t = IpAddr::V4(Ipv4Addr::LOCALHOST))]
        bind: IpAddr,
        #[arg(long, default_value_t = DEFAULT_PORT)]
        port: u16,
        #[arg(long, default_value_t = false)]
        open_browser: bool,
        /// Skip the desktop tray icon / GUI event loop (for Raspberry Pi, SSH,
        /// Docker, and headless Linux servers). Auto-enabled on Linux when
        /// neither DISPLAY nor WAYLAND_DISPLAY is set.
        #[arg(long, default_value_t = false)]
        headless: bool,
        /// Enable Home Assistant mode (Ollama-compatible `/api/tags`,
        /// `/api/show`, `/api/chat`, `/api/generate`, `/api/version` + `/v1`
        /// bridge) for this session and print HA setup instructions.
        #[arg(long, default_value_t = false)]
        homeassistant: bool,
        /// Optional model id (or `auto` for the first installed model) to warm
        /// up immediately at startup so the first Assist request is instant.
        #[arg(long)]
        preload: Option<String>,
        /// Idle-unload threshold in seconds. After this much inactivity the
        /// runtime stops llama-server so weights leave mlocked RAM. 0 disables.
        #[arg(long, default_value_t = DEFAULT_IDLE_TIMEOUT_SECS)]
        idle_timeout_secs: u64,
        /// Optional TCP port for the Home Assistant Wyoming STT server
        /// (defaults to voice-prefs.toml / 10300 when Home Assistant mode is active).
        #[arg(long)]
        wyoming_stt_port: Option<u16>,
        /// Optional TCP port for the Home Assistant Wyoming TTS server
        /// (defaults to voice-prefs.toml / 10200 when Home Assistant mode is active).
        #[arg(long)]
        wyoming_tts_port: Option<u16>,
        /// Optional context window length override (in tokens) for bridge /
        /// Home Assistant requests (clamped to fit available RAM).
        #[arg(long)]
        ctx_tokens: Option<u32>,
        /// Optional KV-cache quantization override (`auto`, `f16`, `q8_0`, `q4_0`).
        #[arg(long)]
        kv_cache_type: Option<String>,
    },
    /// Print drive and catalog state to stdout without starting the server.
    Inspect {
        #[arg(long)]
        drive: PathBuf,
    },
    /// Run a stdio MCP server exposing local privacy tools (`summarize_locally`,
    /// `redact_locally`, `classify_locally`) backed by the model on the drive.
    Mcp {
        #[arg(long)]
        drive: PathBuf,
        #[arg(long)]
        model: Option<String>,
    },
}

// ---------------------------------------------------------------------------
// Shared runtime state
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct RuntimeState {
    layout: DriveLayout,
    catalog: Option<Catalog>,
    llama_process: Arc<Mutex<Option<Child>>>,
    /// Unix-epoch seconds of the last activity that should keep llama-server
    /// alive (model launch or chat proxy hit). Read by the idle-watcher.
    last_activity: Arc<AtomicU64>,
    idle_timeout_secs: u64,
    /// Notified by `/api/shutdown` (and other shutdown paths) to ask the
    /// HTTP server to exit cleanly. Lets the chat UI quit the runtime
    /// without any external supervisor.
    shutdown: Arc<Notify>,
    /// Parameters of the most recent successful launch. Lets the chat proxy
    /// wake llama-server transparently after the idle-unload (or a crash)
    /// instead of failing with "unreachable".
    last_launch: Arc<Mutex<Option<LaunchParams>>>,
    /// Serializes spawn/health-wait so concurrent chat requests arriving
    /// after an idle-unload trigger exactly one relaunch.
    launch_lock: Arc<tokio::sync::Mutex<()>>,
    /// Port this runtime is listening on. Needed by the Origin allowlist and
    /// by the bridge panel, which shows the user the base URL to paste.
    port: u16,
    /// Loopback port used by the child `llama-server` process (8766 for `serve`,
    /// or an ephemeral free port for `mcp` so the two never collide).
    llama_port: u16,
    /// In-RAM cache of the bridge bearer token so authenticating a request
    /// doesn't hit the USB drive on every call. `None` until first read.
    bridge_token: Arc<Mutex<Option<String>>>,
    /// Unlocked on-drive vault key held strictly in RAM (zeroized on drop).
    vault_key: Arc<Mutex<Option<VaultKey>>>,
    /// Non-destructive sequential read benchmark sampled once at startup.
    drive_speed: DriveSpeedReport,
    /// Active compute backend detected from `llama-server` startup logs.
    gpu_backend: Arc<Mutex<GpuBackend>>,
    /// Ephemeral in-RAM document store for zero-footprint session RAG.
    session_docs: Arc<Mutex<SessionDocStore>>,
    /// Session-scoped cache of `(file_len, mtime_secs)` for files already
    /// SHA256-verified against `catalog.json` during this runtime process,
    /// avoiding a 30-second 5 GB USB re-hash on idle wake or context reload.
    verified_hashes: Arc<Mutex<HashMap<PathBuf, (u64, u64)>>>,
    /// In-RAM cache of parsed GGUF architecture headers so `/api/tags`,
    /// `/api/show`, and `/api/status` respond in <1 ms without re-reading USB.
    arch_meta_cache: Arc<Mutex<HashMap<PathBuf, Option<ArchMeta>>>>,
    /// True when `--homeassistant` was passed on the CLI, enabling the
    /// Ollama-compatible Home Assistant routes for this session without
    /// mutating `runtime-prefs.toml` on disk.
    ha_override: bool,
    ctx_override: Option<u32>,
    kv_override: Option<KvCacheType>,
    wyoming_stt_running: Arc<std::sync::atomic::AtomicBool>,
    wyoming_tts_running: Arc<std::sync::atomic::AtomicBool>,
}

/// Everything needed to (re)start llama-server for a given model.
#[derive(Clone)]
struct LaunchParams {
    model_id: String,
    model_path: PathBuf,
    model_bytes: u64,
    context_tokens: u32,
    kv_cache_type: KvCacheType,
    speculative_decoding: bool,
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn touch_activity(state: &RuntimeState) {
    state
        .last_activity
        .store(now_epoch_secs(), Ordering::Relaxed);
}

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        RuntimeCommand::Inspect { drive } => {
            let state = load_state(drive, DEFAULT_IDLE_TIMEOUT_SECS, DEFAULT_PORT)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&status_payload(&state, "Inspection only"))?
            );
            Ok(())
        }
        RuntimeCommand::Serve {
            drive,
            bind,
            port,
            open_browser,
            headless,
            homeassistant,
            preload,
            idle_timeout_secs,
            wyoming_stt_port,
            wyoming_tts_port,
            ctx_tokens,
            kv_cache_type,
        } => run_serve(ServeOptions {
            drive,
            bind,
            port,
            open_browser,
            headless,
            homeassistant,
            preload,
            idle_timeout_secs,
            wyoming_stt_port,
            wyoming_tts_port,
            ctx_tokens,
            kv_cache_type,
        }),
        RuntimeCommand::Mcp { drive, model } => mcp::run_mcp(drive, model),
    }
}

struct ServeOptions {
    drive: PathBuf,
    bind: IpAddr,
    port: u16,
    open_browser: bool,
    headless: bool,
    homeassistant: bool,
    preload: Option<String>,
    idle_timeout_secs: u64,
    wyoming_stt_port: Option<u16>,
    wyoming_tts_port: Option<u16>,
    ctx_tokens: Option<u32>,
    kv_cache_type: Option<String>,
}

/// Auto-detects headless Linux servers (Raspberry Pi, SSH, containers) where
/// no X11 or Wayland display exists so `tao::EventLoopBuilder` never panics.
fn is_headless_environment(explicit_headless: bool) -> bool {
    if explicit_headless {
        return true;
    }
    #[cfg(target_os = "linux")]
    {
        let has_display = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
        let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        !has_display && !has_wayland
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

fn print_homeassistant_banner(
    state: &RuntimeState,
    bind: IpAddr,
    port: u16,
    stt_port: u16,
    tts_port: u16,
) {
    let models = bridge_model_ids(state);
    let voice = voice_runtime::build_voice_status(&state.layout, false, false);
    let display_host = if bind.is_unspecified() {
        "<this-machine-ip>".to_string()
    } else {
        bind.to_string()
    };
    eprintln!("----------------------------------------------------------------");
    if models.is_empty() {
        eprintln!("USBuddy Home Assistant Voice-Only mode active (Wyoming STT/TTS)");
        eprintln!("  Listen:   http://{bind}:{port}");
        eprintln!("  Models:   (none — Voice-Only STT/TTS mode; pair with HA built-in Assist)");
    } else {
        eprintln!("USBuddy Home Assistant mode active (Ollama + Wyoming Voice)");
        eprintln!("  Listen:   http://{bind}:{port}");
        eprintln!("  Models:   {}", models.join(", "));
        eprintln!("  HA LLM:   Settings -> Devices & Services -> Add Integration -> Ollama");
        eprintln!(
            "            URL: http://localhost:{port}  (or http://127.0.0.1:{port}, or http://{display_host}:{port})"
        );
    }
    if let Some(stt) = voice.active_stt_model.as_deref() {
        eprintln!(
            "  HA STT:   Add Integration -> Wyoming Protocol -> localhost:{stt_port} ({stt})"
        );
    }
    if let Some(tts) = voice.active_tts_model.as_deref() {
        eprintln!(
            "  HA TTS:   Add Integration -> Wyoming Protocol -> localhost:{tts_port} ({tts})"
        );
    }
    eprintln!("----------------------------------------------------------------");
}

fn run_serve(opts: ServeOptions) -> anyhow::Result<()> {
    let mut state = load_state(opts.drive, opts.idle_timeout_secs, opts.port)?;
    let profile_cfg = DriveProfileConfig::load(&state.layout);
    let voice_prefs = VoicePrefs::load(&state.layout);
    let effective_ha = opts.homeassistant || profile_cfg.enable_homeassistant;
    state.ha_override = effective_ha;
    state.ctx_override = opts.ctx_tokens;
    state.kv_override = parse_kv_cache_override(opts.kv_cache_type.as_deref());
    let state = Arc::new(state);
    let url = format!("http://{}:{}", opts.bind, opts.port);
    let headless = is_headless_environment(opts.headless || profile_cfg.headless_default);
    let stt_port = opts
        .wyoming_stt_port
        .unwrap_or(voice_prefs.wyoming_stt_port);
    let tts_port = opts
        .wyoming_tts_port
        .unwrap_or(voice_prefs.wyoming_tts_port);

    if effective_ha {
        print_homeassistant_banner(&state, opts.bind, opts.port, stt_port, tts_port);
    }

    if headless {
        eprintln!("USBuddy runtime serving headless on {url}");
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        return rt.block_on(serve_http(
            state,
            opts.bind,
            opts.port,
            opts.idle_timeout_secs,
            opts.preload,
            stt_port,
            tts_port,
        ));
    }

    // HTTP server runs on a background tokio runtime so the OS main thread
    // is free for the tray-icon event loop (required by macOS Cocoa).
    let server_state = state.clone();
    let bind = opts.bind;
    let port = opts.port;
    let idle_timeout_secs = opts.idle_timeout_secs;
    let preload = opts.preload;
    let _server_thread = std::thread::Builder::new()
        .name("usbuddy-http".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    eprintln!("[fatal] failed to build tokio runtime: {e}");
                    std::process::exit(1);
                }
            };
            let code = match rt.block_on(serve_http(
                server_state,
                bind,
                port,
                idle_timeout_secs,
                preload,
                stt_port,
                tts_port,
            )) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("[fatal] HTTP server exited with error: {e}");
                    1
                }
            };
            // The main thread is parked in the tray event loop and never
            // returns on its own — once the HTTP server has shut down
            // (web Quit, Ctrl-C), the whole process must go with it. This
            // is also what frees the drive so a scheduled eject can succeed.
            std::process::exit(code);
        })?;

    eprintln!("USBuddy runtime serving on {url}");
    if opts.open_browser {
        let _ = open_browser_best_effort(&url);
    }

    // Tray event loop on the main thread. Returns / diverges only when
    // the user clicks Quit, at which point we signal shutdown and exit.
    crate::tray::run_tray(state, url)
}

/// Best-effort IPv6 companion listener (`IPV6_V6ONLY = true`) so `http://localhost:PORT`
/// works seamlessly over both IPv4 (`127.0.0.1`) and IPv6 (`[::1]`) on Linux/HAOS,
/// macOS, and Windows without colliding with the IPv4 listener.
pub(crate) fn bind_ipv6_companion(bind: IpAddr, port: u16) -> Option<TcpListener> {
    let v6_ip = match bind {
        IpAddr::V4(v4) if v4.is_unspecified() => Ipv6Addr::UNSPECIFIED,
        IpAddr::V4(v4) if v4.is_loopback() => Ipv6Addr::LOCALHOST,
        _ => return None,
    };
    let addr = SocketAddr::new(IpAddr::V6(v6_ip), port);
    let sock = socket2::Socket::new(
        socket2::Domain::IPV6,
        socket2::Type::STREAM,
        Some(socket2::Protocol::TCP),
    )
    .ok()?;
    let _ = sock.set_only_v6(true);
    let _ = sock.set_reuse_address(true);
    sock.set_nonblocking(true).ok()?;
    sock.bind(&addr.into()).ok()?;
    sock.listen(1024).ok()?;
    let std_listener: std::net::TcpListener = sock.into();
    TcpListener::from_std(std_listener).ok()
}

async fn serve_http(
    state: Arc<RuntimeState>,
    bind: IpAddr,
    port: u16,
    idle_timeout_secs: u64,
    preload: Option<String>,
    wyoming_stt_port: u16,
    wyoming_tts_port: u16,
) -> anyhow::Result<()> {
    // Kill llama-server on Ctrl-C and trigger graceful shutdown.
    let cleanup_state = state.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        kill_llama_server(&cleanup_state.llama_process);
        clear_ephemeral_ram_state(&cleanup_state);
        cleanup_state.shutdown.notify_waiters();
    });

    // Idle-unload watcher: if llama-server is running and there's been
    // no activity for `idle_timeout_secs`, stop it.
    if idle_timeout_secs > 0 {
        let watch_state = state.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(IDLE_CHECK_INTERVAL_SECS));
            ticker.tick().await;
            loop {
                ticker.tick().await;
                let running = watch_state
                    .llama_process
                    .lock()
                    .map(|g| g.is_some())
                    .unwrap_or(false);
                if !running {
                    continue;
                }
                let last = watch_state.last_activity.load(Ordering::Relaxed);
                let now = now_epoch_secs();
                if now.saturating_sub(last) >= watch_state.idle_timeout_secs {
                    eprintln!(
                        "USBuddy: stopping llama-server after {}s idle (footprint policy)",
                        watch_state.idle_timeout_secs
                    );
                    kill_llama_server(&watch_state.llama_process);
                    // Also auto-lock the vault key and drop ephemeral session docs
                    // when the session goes idle so nothing sensitive lingers in RAM.
                    clear_ephemeral_ram_state(&watch_state);
                }
            }
        });
    }

    let app = Router::new()
        .route("/", get(index))
        .route("/assets/app.js", get(app_js))
        .route("/assets/styles.css", get(styles_css))
        .route("/assets/icon.png", get(icon_png))
        .route("/api/status", get(api_status))
        .route("/api/diagnostics", get(api_diagnostics))
        .route("/api/launch", post(api_launch))
        .route("/api/stop", post(api_stop))
        .route("/api/shutdown", post(api_shutdown))
        .route("/api/shutdown-eject", post(api_shutdown_eject))
        // Home Assistant / Ollama-compatible API (off by default; enabled via
        // `--homeassistant` or `ha_enabled = true` in runtime-prefs.toml).
        .route("/api/version", get(ollama_version))
        .route("/api/tags", get(ollama_tags))
        .route("/api/ps", get(ollama_ps))
        .route("/api/show", post(ollama_show))
        .route("/api/chat", post(ollama_chat))
        .route("/api/generate", post(ollama_generate))
        // Open-weight System-1 Decision API (Laya / Liquid d1-omni via llama-server).
        .route("/api/systemone", post(api_systemone))
        // Chat UI reverse-proxy (`/api/chat/completions` -> `/v1/chat/completions`).
        .route("/api/chat/{*rest}", axum::routing::any(api_chat_proxy))
        .route("/api/prefs", get(api_get_prefs).put(api_put_prefs))
        .route("/api/prompts", get(api_list_prompts))
        .route("/api/chats", get(api_list_chats))
        .route(
            "/api/chats/{id}",
            get(api_get_chat).put(api_put_chat).delete(api_delete_chat),
        )
        .route("/api/vault", get(api_vault_status))
        .route("/api/vault/enable", post(api_vault_enable))
        .route("/api/vault/unlock", post(api_vault_unlock))
        .route("/api/vault/lock", post(api_vault_lock))
        .route(
            "/api/session/files",
            get(api_list_session_files)
                .post(api_add_session_file)
                .delete(api_clear_session_files)
                .layer(DefaultBodyLimit::max(SESSION_FILE_BODY_LIMIT_BYTES)),
        )
        .route("/api/session/files/{id}", delete(api_delete_session_file))
        .route("/api/knowledge", get(api_list_knowledge))
        .route("/api/knowledge/search", post(api_search_knowledge))
        .route("/api/bridge", get(api_get_bridge).put(api_put_bridge))
        .route("/api/bridge/rotate", post(api_rotate_bridge_token))
        // Local voice endpoints (Whistle, whisper.cpp, Piper, Kokoro/sherpa-onnx).
        .route(
            "/api/voice/status",
            get(api_voice_status).put(api_voice_update),
        )
        .route(
            "/api/voice/transcribe",
            post(api_voice_transcribe).layer(DefaultBodyLimit::max(24 * 1024 * 1024)),
        )
        .route("/api/voice/speak", post(api_voice_speak))
        // Native Mimir MCP integration (talks directly to local Mimir via
        // HTTP /mcp or stdio `mimir mcp` — zero manual file exports).
        .route("/api/mimir/status", get(api_mimir_status))
        .route("/api/mimir/sessions", get(api_mimir_sessions))
        .route(
            "/api/mimir/sessions/{id}/attach",
            post(api_mimir_attach_session),
        )
        .route(
            "/api/mimir/sessions/{id}/summary",
            get(api_mimir_get_summary).post(api_mimir_save_summary),
        )
        .route(
            "/api/mimir/sessions/{id}/rename",
            post(api_mimir_rename_session),
        )
        .route("/api/mimir/live/attach", post(api_mimir_attach_live))
        .route("/api/mimir/search", post(api_mimir_search))
        .route(
            "/api/mimir/recording/start",
            post(api_mimir_start_recording),
        )
        .route("/api/mimir/recording/stop", post(api_mimir_stop_recording))
        // OpenAI- & Anthropic-compatible editor bridge. Token-gated and
        // disabled by default — see docs/EDITOR-INTEGRATION.md.
        .route("/v1/models", get(v1_models))
        .route("/v1/chat/completions", post(v1_chat_completions))
        .route("/v1/completions", post(v1_completions))
        .route("/v1/messages", post(v1_messages))
        .route("/v1/systemone", post(v1_systemone))
        .route(
            "/v1/audio/transcriptions",
            post(v1_audio_transcriptions).layer(DefaultBodyLimit::max(24 * 1024 * 1024)),
        )
        .route("/v1/audio/speech", post(v1_audio_speech))
        .layer(middleware::from_fn_with_state(state.clone(), origin_guard))
        .with_state(state.clone());

    let addr = SocketAddr::new(bind, port);
    let listener = TcpListener::bind(addr).await?;
    let ipv6_listener = bind_ipv6_companion(bind, port);
    if let Some(ref l6) = ipv6_listener
        && let Ok(a6) = l6.local_addr()
    {
        eprintln!("USBuddy runtime also listening on http://{a6} (IPv6)");
    }

    // Start pure-Rust Home Assistant Wyoming TCP servers when Home Assistant
    // mode is active and matching STT / TTS engines+models are installed.
    let ha_active = state.ha_override
        || chats::RuntimePrefs::load(&state.layout.runtime_prefs_path()).ha_enabled;
    if ha_active {
        let voice_status = voice_runtime::build_voice_status(&state.layout, false, false);
        if voice_status.stt_ready && wyoming_stt_port > 0 {
            match voice_runtime::spawn_wyoming_stt(
                state.layout.clone(),
                bind,
                wyoming_stt_port,
                state.shutdown.clone(),
            )
            .await
            {
                Ok(bound) => {
                    state.wyoming_stt_running.store(true, Ordering::Relaxed);
                    eprintln!("USBuddy: Wyoming STT listening on tcp://{bound}");
                }
                Err(e) => eprintln!("USBuddy: Wyoming STT failed to bind :{wyoming_stt_port}: {e}"),
            }
        }
        if voice_status.tts_ready && wyoming_tts_port > 0 {
            match voice_runtime::spawn_wyoming_tts(
                state.layout.clone(),
                bind,
                wyoming_tts_port,
                state.shutdown.clone(),
            )
            .await
            {
                Ok(bound) => {
                    state.wyoming_tts_running.store(true, Ordering::Relaxed);
                    eprintln!("USBuddy: Wyoming TTS listening on tcp://{bound}");
                }
                Err(e) => eprintln!("USBuddy: Wyoming TTS failed to bind :{wyoming_tts_port}: {e}"),
            }
        }
    }

    // Optional `--preload <model|auto>` warms up llama-server in the background
    // so the first Home Assistant Assist voice command responds immediately.
    // Skip silently in Voice-Only mode when no `.gguf` models are installed.
    if let Some(target_model) = preload
        && !target_model.eq_ignore_ascii_case("none")
        && (!target_model.eq_ignore_ascii_case("auto") || !bridge_model_ids(&state).is_empty())
    {
        let preload_state = state.clone();
        tokio::spawn(async move {
            let prefs = chats::RuntimePrefs::load(&preload_state.layout.runtime_prefs_path());
            let req = if target_model.eq_ignore_ascii_case("auto") {
                None
            } else {
                Some(target_model.as_str())
            };
            let initial_ctx = preload_state
                .ctx_override
                .unwrap_or(if preload_state.ha_override {
                    24_576
                } else {
                    prefs.bridge_ctx_tokens
                });
            match ensure_bridge_model(&preload_state, req, initial_ctx).await {
                Ok(id) => eprintln!("USBuddy: preloaded model '{id}' — ready for requests"),
                Err(e) => eprintln!("USBuddy: preload failed ({}): {}", target_model, e.message),
            }
        });
    }

    let shutdown_signal = state.shutdown.clone();
    let kill_on_exit = state.llama_process.clone();
    if let Some(l6) = ipv6_listener {
        let app6 = app.clone();
        let shutdown6 = state.shutdown.clone();
        tokio::spawn(async move {
            let _ = axum::serve(l6, app6)
                .with_graceful_shutdown(async move {
                    shutdown6.notified().await;
                })
                .await;
        });
    }
    let serve_result = axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown_signal.notified().await;
        })
        .await;
    kill_llama_server(&kill_on_exit);
    serve_result.context("runtime HTTP server exited unexpectedly")
}

// ---------------------------------------------------------------------------
// State helpers
// ---------------------------------------------------------------------------

fn load_state(drive: PathBuf, idle_timeout_secs: u64, port: u16) -> anyhow::Result<RuntimeState> {
    load_state_with_llama_port(drive, idle_timeout_secs, port, LLAMA_SERVER_PORT)
}

fn load_state_with_llama_port(
    drive: PathBuf,
    idle_timeout_secs: u64,
    port: u16,
    llama_port: u16,
) -> anyhow::Result<RuntimeState> {
    let layout = DriveLayout::new(drive);
    let catalog = if layout.catalog_path().exists() {
        Some(load_catalog(&layout.catalog_path())?)
    } else {
        None
    };
    let drive_speed = probe_drive_read_speed(layout.root());
    Ok(RuntimeState {
        layout,
        catalog,
        llama_process: Arc::new(Mutex::new(None)),
        last_activity: Arc::new(AtomicU64::new(now_epoch_secs())),
        idle_timeout_secs,
        shutdown: Arc::new(Notify::new()),
        last_launch: Arc::new(Mutex::new(None)),
        launch_lock: Arc::new(tokio::sync::Mutex::new(())),
        port,
        llama_port,
        bridge_token: Arc::new(Mutex::new(None)),
        vault_key: Arc::new(Mutex::new(None)),
        drive_speed,
        gpu_backend: Arc::new(Mutex::new(GpuBackend::Unknown)),
        session_docs: Arc::new(Mutex::new(SessionDocStore::new())),
        verified_hashes: Arc::new(Mutex::new(HashMap::new())),
        arch_meta_cache: Arc::new(Mutex::new(HashMap::new())),
        ha_override: false,
        ctx_override: None,
        kv_override: None,
        wyoming_stt_running: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        wyoming_tts_running: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    })
}

/// Drops sensitive ephemeral RAM state (zeroizes the vault key, clears cached
/// bridge token if vault is enabled, and drops in-RAM session documents).
fn clear_ephemeral_ram_state(state: &RuntimeState) {
    if let Ok(mut key) = state.vault_key.lock() {
        key.take();
    }
    if state.layout.vault_path().exists()
        && let Ok(mut tok) = state.bridge_token.lock()
    {
        tok.take();
    }
    if let Ok(mut docs) = state.session_docs.lock() {
        docs.clear();
    }
}

/// Catalog entries whose GGUF is actually present in `models/`.
///
/// The stick UI is a launcher, not a storefront: the full catalog lives in the
/// installer, and both the status payload and the bridge's `/v1/models` offer
/// only what can actually be loaded right now.
fn present_catalog_models(state: &RuntimeState) -> Vec<ModelEntry> {
    state
        .catalog
        .as_ref()
        .map(|c| {
            c.models
                .iter()
                .filter(|m| state.layout.models_dir().join(&m.file_name).exists())
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// Loose `.gguf` files in `models/` that have no catalog entry. A downloaded
/// catalog model or multimodal projector (`mmproj-*.gguf`) is never listed as
/// a standalone chat model.
fn present_drop_in_models(state: &RuntimeState, catalog_models: &[ModelEntry]) -> Vec<DropInModel> {
    let mut skip_files: std::collections::HashSet<String> =
        catalog_models.iter().map(|m| m.file_name.clone()).collect();
    if let Some(catalog) = &state.catalog {
        for m in &catalog.models {
            if let Some(mm) = &m.mmproj {
                skip_files.insert(mm.file_name.clone());
            }
        }
    }
    state
        .layout
        .discover_drop_in_models_filtered(&skip_files, |p| cached_arch_meta(state, p))
        .unwrap_or_default()
}

/// The id a drop-in model is addressed by: its filename without `.gguf`.
/// Matches what `resolve_model_path` accepts and what the web UI derives.
fn drop_in_id(model: &DropInModel) -> Option<String> {
    model
        .path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
}

fn status_payload(state: &RuntimeState, message: &str) -> RuntimeStatus {
    let current = state.layout.read_current().ok();
    let catalog_models = present_catalog_models(state);
    let advisories = state
        .catalog
        .as_ref()
        .map(|c| c.advisories.clone())
        .unwrap_or_default();
    let memory = detect_memory();
    let llama_running = state
        .llama_process
        .lock()
        .map(|g| g.is_some())
        .unwrap_or(false);

    // All listed models are on disk, so each gets a real arch_meta probe
    // (actual KV-per-token); non-GGUF parse failures return None and the UI
    // falls back to a conservative heuristic.
    let catalog_arch_meta: Vec<Option<ArchMeta>> = catalog_models
        .iter()
        .map(|m| cached_arch_meta(state, &state.layout.models_dir().join(&m.file_name)))
        .collect();

    let drop_in_models = present_drop_in_models(state, &catalog_models);
    let prefs = chats::RuntimePrefs::load(&state.layout.runtime_prefs_path());
    let vault_enabled = state.layout.vault_path().exists();
    let vault_unlocked = state.vault_key.lock().map(|g| g.is_some()).unwrap_or(false);
    let gpu_backend = state
        .gpu_backend
        .lock()
        .map(|g| *g)
        .unwrap_or(GpuBackend::Unknown);
    let knowledge_pack_count = discover_packs(&state.layout.knowledge_dir()).len();
    let active_model_vision = state
        .last_launch
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .and_then(|p| {
            state.catalog.as_ref().and_then(|c| {
                c.models
                    .iter()
                    .find(|m| m.id == p.model_id)
                    .map(|m| m.mmproj.is_some())
            })
        })
        .unwrap_or(false);

    RuntimeStatus {
        message: message.into(),
        version: compiled_version().into(),
        platform: detect_platform(),
        current,
        models: catalog_models.clone(),
        drop_in_models,
        advisories,
        ram: memory,
        ram_previews: catalog_models
            .iter()
            .zip(catalog_arch_meta.iter())
            .map(|(m, arch)| {
                let mmproj_bytes = m.mmproj.as_ref().map(|mm| mm.size_bytes).unwrap_or(0);
                let total_bytes = m.size_bytes.saturating_add(mmproj_bytes);
                let kv_f16 = arch
                    .as_ref()
                    .map(|a| a.kv_bytes_per_token_f16())
                    .unwrap_or_else(|| estimate_kv_bytes_per_token_from_size(total_bytes));
                let kv_bytes_per_token = prefs.kv_cache_type.scaled_kv_bytes_per_token(kv_f16);
                assess_fit(
                    memory,
                    RamEstimateInput {
                        model_bytes: total_bytes,
                        context_tokens: 4_096,
                        kv_bytes_per_token,
                        runtime_overhead_bytes: runtime_overhead_for_host(memory),
                    },
                )
            })
            .collect(),
        catalog_arch_meta,
        llama_running,
        llama_port: state.llama_port,
        idle_timeout_secs: state.idle_timeout_secs,
        last_activity_epoch_secs: state.last_activity.load(Ordering::Relaxed),
        drive_speed: state.drive_speed.clone(),
        gpu_backend,
        vault_enabled,
        vault_unlocked,
        knowledge_pack_count,
        active_model_vision,
        kv_cache_type: prefs.kv_cache_type,
        speculative_decoding: prefs.speculative_decoding,
    }
}

// ---------------------------------------------------------------------------
// Origin allowlist
// ---------------------------------------------------------------------------

/// Rejects cross-site browser requests to the whole HTTP surface.
///
/// The runtime listens on loopback, but loopback is not a security boundary
/// against a *browser*: any page the user happens to visit can issue requests
/// to `http://127.0.0.1:8765` from their tab. Without this, a random website
/// could drive the model, enumerate saved chats, or hit `/api/shutdown-eject`.
///
/// Non-browser clients (every editor, extension host, curl) send no `Origin`
/// and pass through untouched; that's what keeps the bridge usable. Browsers
/// attach `Origin` to cross-origin requests and to same-origin non-GET ones,
/// so the chat UI's own calls are matched by the allowlist rather than waved
/// through. `*` is never used.
async fn origin_guard(
    State(state): State<Arc<RuntimeState>>,
    req: Request,
    next: Next,
) -> Result<Response, AppError> {
    let origin = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let path = req.uri().path();
    let is_v1 = path.starts_with("/v1/");
    let is_ext_origin = is_v1 && extension_origin_allowed(origin.as_deref());

    if !origin_allowed(origin.as_deref(), state.port) && !is_ext_origin {
        return Err(AppError {
            status: StatusCode::FORBIDDEN,
            message: format!(
                "cross-origin request rejected (Origin: {}). The USBuddy runtime only \
                 accepts requests from its own UI, non-browser clients, or opt-in \
                 browser extensions on /v1/*.",
                origin.as_deref().unwrap_or("<none>")
            ),
            openai_type: None,
        });
    }

    // Handle CORS preflight strictly for opt-in browser extensions hitting the
    // token-gated /v1/* bridge. Never uses `*` and never opens /api/*.
    if is_ext_origin
        && req.method() == Method::OPTIONS
        && let Some(ext_origin) = origin.as_deref()
    {
        let mut resp = StatusCode::NO_CONTENT.into_response();
        attach_extension_cors_headers(resp.headers_mut(), ext_origin);
        return Ok(resp);
    }

    let method = req.method().clone();
    let path_str = path.to_string();
    let log_ha = state.ha_override
        && matches!(
            path_str.as_str(),
            "/api/version"
                | "/api/tags"
                | "/api/ps"
                | "/api/show"
                | "/api/chat"
                | "/api/generate"
                | "/api/systemone"
        );
    let started = Instant::now();
    let mut resp = next.run(req).await;
    if log_ha {
        eprintln!(
            "USBuddy HA: {method} {path_str} -> {} ({}ms)",
            resp.status().as_u16(),
            started.elapsed().as_millis()
        );
    }
    if is_ext_origin && let Some(ext_origin) = origin.as_deref() {
        attach_extension_cors_headers(resp.headers_mut(), ext_origin);
    }
    Ok(resp)
}

fn attach_extension_cors_headers(headers: &mut HeaderMap, ext_origin: &str) {
    if let Ok(val) = header::HeaderValue::from_str(ext_origin) {
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, val);
    }
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        header::HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        header::HeaderValue::from_static("authorization, content-type, x-api-key"),
    );
    headers.insert(header::VARY, header::HeaderValue::from_static("Origin"));
}

/// Allows `chrome-extension://<id>` and `moz-extension://<id>` strictly on the
/// bearer-token-gated `/v1/*` bridge so the opt-in USBuddy browser side panel
/// can talk to localhost without opening `/api/*` or arbitrary web origins.
fn extension_origin_allowed(origin: Option<&str>) -> bool {
    let Some(o) = origin.map(str::trim) else {
        return false;
    };
    let rest = o
        .strip_prefix("chrome-extension://")
        .or_else(|| o.strip_prefix("moz-extension://"));
    match rest {
        Some(id) if !id.is_empty() && id.len() <= 64 => {
            id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        }
        _ => false,
    }
}

/// `None` (no Origin header) means a non-browser client — allowed. Anything
/// else must be this server's own origin, spelled either way round.
fn origin_allowed(origin: Option<&str>, port: u16) -> bool {
    match origin {
        None => true,
        Some(o) => {
            let o = o.trim();
            o == format!("http://127.0.0.1:{port}")
                || o == format!("http://localhost:{port}")
                || o == format!("http://[::1]:{port}")
        }
    }
}

// ---------------------------------------------------------------------------
// Route handlers — static assets
// ---------------------------------------------------------------------------

async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn app_js() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        APP_JS,
    )
}

async fn styles_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        STYLES_CSS,
    )
}

async fn icon_png() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/png")],
        axum::body::Bytes::from_static(ICON_PNG),
    )
}

// ---------------------------------------------------------------------------
// Route handlers — API
// ---------------------------------------------------------------------------

async fn api_status(State(state): State<Arc<RuntimeState>>) -> Json<RuntimeStatus> {
    Json(status_payload(&state, "Runtime ready on localhost"))
}

async fn api_launch(
    State(state): State<Arc<RuntimeState>>,
    Json(req): Json<LaunchRequest>,
) -> Result<Json<LaunchResponse>, AppError> {
    touch_activity(&state);
    let model_path = resolve_model_path(&state, &req.model_id)?;

    let model_bytes = req.model_size_bytes.unwrap_or_else(|| {
        state
            .catalog
            .as_ref()
            .and_then(|c| {
                c.models
                    .iter()
                    .find(|m| m.id == req.model_id || m.aliases.iter().any(|a| a == &req.model_id))
                    .map(|m| m.size_bytes)
            })
            .or_else(|| std::fs::metadata(&model_path).ok().map(|m| m.len()))
            .unwrap_or(0)
    });
    let prefs = chats::RuntimePrefs::load(&state.layout.runtime_prefs_path());
    let params = LaunchParams {
        model_id: req.model_id.clone(),
        model_path,
        model_bytes,
        context_tokens: req.context_tokens.unwrap_or(4_096),
        kv_cache_type: prefs.kv_cache_type,
        speculative_decoding: prefs.speculative_decoding,
    };

    let _launching = state.launch_lock.lock().await;
    let decision = start_llama(&state, &params).await?;
    *state.last_launch.lock().unwrap() = Some(params);

    let band_label = match decision.band {
        FitBand::Green => "green",
        FitBand::Yellow => "yellow",
        FitBand::Red => "red",
    };

    Ok(Json(LaunchResponse {
        launched: true,
        model_id: req.model_id,
        llama_port: state.llama_port,
        ram_band: band_label.into(),
    }))
}

/// Verifies `path` against `expected_sha` once per `(len, mtime)` in this
/// runtime session so cold launches always verify integrity while wakes and
/// swaps don't stall for 30+ seconds re-hashing 5 GB over USB.
async fn verify_catalog_file_cached(
    state: &RuntimeState,
    path: &PathBuf,
    expected_sha: &str,
    label: &str,
) -> Result<(), AppError> {
    let meta = std::fs::metadata(path)
        .map_err(|e| AppError::bad_request(format!("cannot stat '{label}': {e}")))?;
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let fingerprint = (meta.len(), mtime_secs);

    if let Ok(cache) = state.verified_hashes.lock()
        && cache.get(path) == Some(&fingerprint)
    {
        return Ok(());
    }

    let check_path = path.clone();
    let sha = expected_sha.to_string();
    let valid = tokio::task::spawn_blocking(move || verify_file_hash(&check_path, &sha))
        .await
        .map_err(|e| AppError::internal(format!("hash verification task failed: {e}")))?
        .map_err(|e| AppError::bad_request(format!("integrity check failed for '{label}': {e}")))?;
    if !valid {
        return Err(AppError::bad_request(format!(
            "'{label}' failed SHA256 verification against catalog.json — refusing to load"
        )));
    }
    if let Ok(mut cache) = state.verified_hashes.lock() {
        cache.insert(path.clone(), fingerprint);
    }
    Ok(())
}
///
/// Re-runs the RAM-fit gate on every (re)start — available memory on the
/// host may have shifted since the original launch, and Red still refuses
/// (swap-to-disk is the #1 footprint leak). Callers must hold `launch_lock`.
async fn start_llama(state: &RuntimeState, params: &LaunchParams) -> Result<RamDecision, AppError> {
    let memory = detect_memory();
    let prefs = chats::RuntimePrefs::load(&state.layout.runtime_prefs_path());

    // Resolve optional catalog metadata (mmproj vision projector + draft model).
    let catalog_entry = state.catalog.as_ref().and_then(|c| {
        c.models
            .iter()
            .find(|m| m.id == params.model_id || m.aliases.iter().any(|a| a == &params.model_id))
    });

    // Verify catalog model SHA256 integrity (cached per (size, mtime) in this
    // runtime session so wakes/swaps don't stall re-hashing 5 GB over USB).
    if let Some(entry) = catalog_entry {
        verify_catalog_file_cached(
            state,
            &params.model_path,
            &entry.sha256,
            &entry.display_name,
        )
        .await?;
    }

    // Verify optional mmproj vision sidecar integrity on launch if present.
    let mut mmproj_path: Option<PathBuf> = None;
    let mut mmproj_bytes: u64 = 0;
    if let Some(entry) = catalog_entry
        && let Some(mm) = &entry.mmproj
    {
        let candidate = state.layout.models_dir().join(&mm.file_name);
        if candidate.exists() {
            verify_catalog_file_cached(state, &candidate, &mm.sha256, &mm.file_name).await?;
            mmproj_bytes = std::fs::metadata(&candidate)
                .map(|m| m.len())
                .unwrap_or(mm.size_bytes);
            mmproj_path = Some(candidate);
        }
    }

    // Price the KV cache from the model's own attention shape scaled by the
    // selected KV-cache precision (`f16`, `q8_0`, `q4_0`). Fall back to a
    // size-proportional heuristic when a GGUF header cannot be parsed rather
    // than assuming a 70B non-GQA KV footprint.
    let kv_f16 = cached_arch_meta(state, &params.model_path)
        .map(|a| a.kv_bytes_per_token_f16())
        .unwrap_or_else(|| estimate_kv_bytes_per_token_from_size(params.model_bytes));
    let kv_bytes_per_token = params.kv_cache_type.scaled_kv_bytes_per_token(kv_f16);
    let main_estimate = RamEstimateInput {
        model_bytes: params.model_bytes.saturating_add(mmproj_bytes),
        context_tokens: params.context_tokens,
        kv_bytes_per_token,
        runtime_overhead_bytes: runtime_overhead_for_host(memory),
    };
    let decision = assess_fit(memory, main_estimate);
    if decision.band == FitBand::Red {
        return Err(AppError::bad_request(format!(
            "RAM check failed (red band): model requires {} bytes but only {} bytes available. \
             Reduce model size, shorten context length, or enable Q8_0 KV-cache quantization.",
            decision.required_bytes, memory.available_bytes
        )));
    }

    // Optional speculative decoding draft model — gated by the combined RAM
    // advisor so enabling it can never push the host into swap.
    let mut draft_path: Option<PathBuf> = None;
    if prefs.speculative_decoding
        && let Some(entry) = catalog_entry
        && let Some(draft_id) = &entry.draft_model_id
        && let Ok(candidate) = resolve_model_path(state, draft_id)
    {
        let draft_bytes = std::fs::metadata(&candidate).map(|m| m.len()).unwrap_or(0);
        let draft_kv_f16 = cached_arch_meta(state, &candidate)
            .map(|a| a.kv_bytes_per_token_f16())
            .unwrap_or_else(|| estimate_kv_bytes_per_token_from_size(draft_bytes));
        let draft_estimate = RamEstimateInput {
            model_bytes: draft_bytes,
            context_tokens: params.context_tokens,
            kv_bytes_per_token: params.kv_cache_type.scaled_kv_bytes_per_token(draft_kv_f16),
            runtime_overhead_bytes: 128 * 1024 * 1024,
        };
        let combined = assess_combined_fit(memory, &[main_estimate, draft_estimate]);
        if combined.band != FitBand::Red {
            draft_path = Some(candidate);
        } else {
            eprintln!(
                "USBuddy: skipping speculative draft model '{draft_id}' (combined RAM check was red)"
            );
        }
    }

    let llama_bin = resolve_llama_server_bin(state)?;
    kill_llama_server(&state.llama_process);
    if let Ok(mut b) = state.gpu_backend.lock() {
        *b = GpuBackend::Unknown;
    }

    let mut cmd = std::process::Command::new(&llama_bin);
    // Ensure sibling GPU/runtime shared libraries (libggml-cuda.so,
    // libggml-vulkan.so, libcudart.so, libggml-hip.so) next to `llama-server`
    // resolve cleanly on Linux LAN hosts without system-wide installation.
    #[cfg(target_os = "linux")]
    if let Some(bin_dir) = llama_bin.parent() {
        let mut paths = vec![bin_dir.to_path_buf()];
        if let Some(existing) = std::env::var_os("LD_LIBRARY_PATH") {
            paths.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(paths) {
            cmd.env("LD_LIBRARY_PATH", joined);
        }
    }
    cmd.arg("--model")
        .arg(&params.model_path)
        .arg("--port")
        .arg(state.llama_port.to_string())
        .arg("--ctx-size")
        .arg(params.context_tokens.to_string())
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--no-webui")
        // Apply the model's own chat template. Without --jinja llama-server
        // never emits OpenAI-shaped `tool_calls`, which means agent mode in
        // Cline/Continue/Roo simply doesn't work — and templated models get
        // better-formed prompts in the chat UI too.
        .arg("--jinja");

    // In Home Assistant mode, pin a single KV slot (`--parallel 1`) so
    // llama-server doesn't split context across 4 slots and keeps HA's ~15k
    // system+tools prompt prefix cached warm in slot 0 across turns.
    if state.ha_override {
        cmd.arg("--parallel").arg("1");
    }

    // System-1 decision models (Laya, Liquid d1-omni) evaluate state + questions
    // in a single batch forward pass, requiring `-b` / `-ub` >= context batch.
    let is_systemone = state
        .catalog
        .as_ref()
        .and_then(|c| c.models.iter().find(|m| m.id == params.model_id))
        .is_some_and(|m| m.capabilities.iter().any(|cap| cap == "systemone"))
        || params.model_id.to_ascii_lowercase().contains("laya")
        || params.model_id.to_ascii_lowercase().contains("d1-");
    if is_systemone {
        let batch = params.context_tokens.min(4096).to_string();
        cmd.arg("-b").arg(&batch).arg("-ub").arg(&batch);
    }

    for arg in params.kv_cache_type.llama_server_args() {
        cmd.arg(arg);
    }
    // Home Assistant Assist is voice/text-only; skip loading multi-hundred-MB
    // vision projectors (`mmproj-*.gguf`) so 8 GB LAN hosts save RAM & startup time.
    if !state.ha_override
        && let Some(mm) = &mmproj_path
    {
        cmd.arg("--mmproj").arg(mm);
    }
    if let Some(draft) = &draft_path {
        cmd.arg("--model-draft").arg(draft);
    }

    let mut child = cmd
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AppError::internal(format!("failed to spawn llama-server: {e}")))?;

    // Tap llama-server stderr to detect the active compute backend (Metal /
    // CUDA / Vulkan / ROCm / CPU) while still echoing logs to our stderr.
    if let Some(stderr) = child.stderr.take() {
        let backend_slot = state.gpu_backend.clone();
        std::thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                if let Some(detected) = detect_backend_from_llama_log(&line)
                    && let Ok(mut slot) = backend_slot.lock()
                    && (*slot == GpuBackend::Unknown || *slot == GpuBackend::Cpu)
                {
                    *slot = detected;
                }
                eprintln!("{line}");
            }
        });
    }

    *state.llama_process.lock().unwrap() = Some(child);

    // Block until llama-server's /health reports OK. Without this, the UI
    // unlocks the chat input the instant the process spawns — but
    // llama-server binds its port ~3ms in and only finishes loading weights
    // 5–30s later. Any chat request in that window gets HTTP 503 with
    // {"error":{"message":"Loading model"}}, which the UI renders verbatim.
    // We hold the request open until the engine is actually serving.
    if let Err(reason) = wait_for_llama_ready(&state.llama_process, state.llama_port).await {
        kill_llama_server(&state.llama_process);
        return Err(AppError::bad_gateway(format!(
            "llama-server failed to become ready: {reason}"
        )));
    }
    Ok(decision)
}

/// Wake-on-request: if llama-server is gone (idle-unloaded after 5 min, or
/// crashed), relaunch it with the last launch parameters before proxying.
/// No-op while it's alive. Serialized via `launch_lock` so a burst of chat
/// requests after an idle stop triggers exactly one reload.
async fn ensure_llama_running(state: &RuntimeState) -> Result<(), AppError> {
    let _launching = state.launch_lock.lock().await;

    if llama_alive(state)? {
        return Ok(());
    }

    let params = state
        .last_launch
        .lock()
        .map_err(|_| AppError::internal("last-launch mutex poisoned"))?
        .clone()
        .ok_or_else(|| {
            AppError::bad_request("no model is loaded — launch a model before chatting")
        })?;

    eprintln!(
        "USBuddy: waking llama-server for model '{}' (was idle-unloaded or exited)",
        params.model_id
    );
    start_llama(state, &params).await?;
    touch_activity(state);
    Ok(())
}

/// Is llama-server still up? Reaps the handle if the child has exited so the
/// caller can relaunch. Callers must hold `launch_lock`.
fn llama_alive(state: &RuntimeState) -> Result<bool, AppError> {
    let mut guard = state
        .llama_process
        .lock()
        .map_err(|_| AppError::internal("llama-server process mutex poisoned"))?;
    match guard.as_mut() {
        Some(child) => match child.try_wait() {
            Ok(None) => Ok(true),
            // Exited (crash) — drop the dead handle so the caller relaunches.
            Ok(Some(_)) => {
                guard.take();
                Ok(false)
            }
            Err(e) => Err(AppError::internal(format!("inspecting llama-server: {e}"))),
        },
        None => Ok(false),
    }
}

/// Polls `/health` on the spawned llama-server until it returns 200, the
/// process exits (load failure), or [`LLAMA_READY_TIMEOUT_SECS`] elapses.
///
/// llama.cpp's /health contract:
/// - 503 + `{"status":"loading model"}` while loading weights
/// - 200 + `{"status":"ok"}` once serving
/// - 500 on internal failure
///
/// A connect-refused before the port binds is also treated as "still
/// starting." Any exit by the child process is fatal — we report it.
async fn wait_for_llama_ready(
    process: &Mutex<Option<Child>>,
    llama_port: u16,
) -> Result<(), String> {
    let health_url = format!("http://127.0.0.1:{llama_port}/health");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .map_err(|e| format!("build health client: {e}"))?;
    let deadline = std::time::Instant::now() + Duration::from_secs(LLAMA_READY_TIMEOUT_SECS);

    loop {
        // Did the child die? If so, no point polling — surface the real cause.
        {
            let mut guard = process
                .lock()
                .map_err(|_| "process mutex poisoned".to_string())?;
            match guard.as_mut() {
                Some(child) => match child.try_wait() {
                    Ok(Some(status)) => {
                        return Err(format!(
                            "llama-server exited before becoming ready (status: {status}). \
                             Check the runtime terminal for its error output."
                        ));
                    }
                    Ok(None) => { /* still running, fall through to health probe */ }
                    Err(e) => return Err(format!("inspecting llama-server: {e}")),
                },
                None => {
                    return Err("llama-server was killed before becoming ready".into());
                }
            }
        }

        match client.get(&health_url).send().await {
            Ok(resp) if resp.status().is_success() => return Ok(()),
            // 503 = still loading; anything else non-fatal we just retry.
            Ok(_) => {}
            Err(_) => { /* connect refused / timeout — port not bound yet */ }
        }

        if std::time::Instant::now() >= deadline {
            return Err(format!(
                "timed out after {}s waiting for /health. The model may be too large \
                 for available RAM, the GGUF may be corrupt, or USB I/O is unusually slow.",
                LLAMA_READY_TIMEOUT_SECS
            ));
        }
        tokio::time::sleep(Duration::from_millis(LLAMA_READY_POLL_MS)).await;
    }
}

async fn api_stop(State(state): State<Arc<RuntimeState>>) -> Json<serde_json::Value> {
    // Forget the launch params too: an explicit stop must stay stopped —
    // wake-on-request is only for idle unloads and crashes.
    if let Ok(mut guard) = state.last_launch.lock() {
        guard.take();
    }
    kill_llama_server(&state.llama_process);
    Json(serde_json::json!({ "stopped": true }))
}

/// Initiates a clean shutdown of the whole runtime (kills llama-server,
/// signals the axum graceful-shutdown future, then exits the process so
/// the tray thread also unwinds). Called from the web UI Quit button or
/// from external tooling.
async fn api_shutdown(State(state): State<Arc<RuntimeState>>) -> Json<serde_json::Value> {
    kill_llama_server(&state.llama_process);
    clear_ephemeral_ram_state(&state);
    state.shutdown.notify_waiters();
    spawn_exit_backstop();
    Json(serde_json::json!({ "shutting_down": true }))
}

/// Hard-exit fallback for the web shutdown paths. The normal exit happens
/// when graceful shutdown completes and the HTTP thread calls
/// `process::exit` — but a wedged in-flight connection (e.g. an SSE stream
/// in another tab) can stall graceful shutdown indefinitely. An OS thread
/// (not a tokio task — those die with the runtime) guarantees we still go.
fn spawn_exit_backstop() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(750));
        std::process::exit(0);
    });
}

/// Like `/api/shutdown`, but also asks the OS to eject the drive. The eject
/// runs in a detached host-resident helper that retries until the runtime
/// (which lives on the drive) has fully exited and the volume can let go.
async fn api_shutdown_eject(State(state): State<Arc<RuntimeState>>) -> Json<serde_json::Value> {
    kill_llama_server(&state.llama_process);
    clear_ephemeral_ram_state(&state);
    let eject_scheduled = match usbuddy_core::eject::spawn_detached_eject(state.layout.root()) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("USBuddy: failed to schedule drive eject: {e}");
            false
        }
    };
    state.shutdown.notify_waiters();
    spawn_exit_backstop();
    Json(serde_json::json!({ "shutting_down": true, "eject_scheduled": eject_scheduled }))
}

/// Transparent reverse-proxy: `/api/chat/**` → llama-server `/v1/chat/**`.
///
/// When ephemeral in-RAM session documents are attached or offline `.zim`
/// knowledge grounding is requested via `x-usbuddy-knowledge: 1`, injects
/// relevant BM25 / ZIM excerpts as a system message strictly in RAM before
/// forwarding to `llama-server`.
async fn api_chat_proxy(
    State(state): State<Arc<RuntimeState>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, AppError> {
    touch_activity(&state);
    ensure_llama_running(&state).await?;
    let path = uri.path().replacen("/api/chat", "/v1/chat", 1);
    let query = uri.query().map(|q| format!("?{q}")).unwrap_or_default();
    let mut body_bytes = axum::body::to_bytes(body, CHAT_BODY_LIMIT_BYTES)
        .await
        .map_err(|e| AppError::internal(e.to_string()))?;

    let use_knowledge = headers
        .get("x-usbuddy-knowledge")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let has_docs = state
        .session_docs
        .lock()
        .map(|d| !d.is_empty())
        .unwrap_or(false);

    if method == Method::POST
        && path.ends_with("/completions")
        && (has_docs || use_knowledge)
        && let Ok(mut json_body) = serde_json::from_slice::<serde_json::Value>(&body_bytes)
        && let Some(query_text) = extract_last_user_text(&json_body)
    {
        let mut context_blocks = Vec::new();
        if has_docs
            && let Ok(docs) = state.session_docs.lock()
            && let Some(block) = docs.format_context_block(&query_text, 4, 6_000)
        {
            context_blocks.push(block);
        }
        if use_knowledge {
            let knowledge_dir = state.layout.knowledge_dir();
            let q = query_text.clone();
            if let Ok(Some(block)) = tokio::task::spawn_blocking(move || {
                format_knowledge_block(&knowledge_dir, &q, 3, 1_500)
            })
            .await
            {
                context_blocks.push(block);
            }
        }
        if !context_blocks.is_empty()
            && let Some(msgs) = json_body.get_mut("messages").and_then(|m| m.as_array_mut())
        {
            let combined = context_blocks.join("\n");
            // Merge into an existing leading system message rather than
            // inserting a second consecutive system turn (which strict Jinja
            // templates like Llama 3 / Gemma reject).
            let merged_into_existing = msgs.first_mut().is_some_and(|first| {
                if first.get("role").and_then(|r| r.as_str()) == Some("system")
                    && let Some(existing) = first.get("content").and_then(|c| c.as_str())
                {
                    let updated = format!("{existing}\n\n{combined}");
                    first["content"] = serde_json::Value::String(updated);
                    true
                } else {
                    false
                }
            });
            if !merged_into_existing {
                msgs.insert(
                    0,
                    serde_json::json!({
                        "role": "system",
                        "content": combined,
                    }),
                );
            }
            if let Ok(encoded) = serde_json::to_vec(&json_body) {
                body_bytes = axum::body::Bytes::from(encoded);
            }
        }
    }

    proxy_to_llama(
        state.llama_port,
        method,
        &path,
        &query,
        &headers,
        body_bytes,
    )
    .await
}

fn extract_last_user_text(body: &serde_json::Value) -> Option<String> {
    let msgs = body.get("messages")?.as_array()?;
    for msg in msgs.iter().rev() {
        if msg.get("role").and_then(|r| r.as_str()) != Some("user") {
            continue;
        }
        match msg.get("content") {
            Some(serde_json::Value::String(s)) if !s.trim().is_empty() => return Some(s.clone()),
            Some(serde_json::Value::Array(parts)) => {
                let joined: String = parts
                    .iter()
                    .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                    .collect::<Vec<_>>()
                    .join(" ");
                if !joined.trim().is_empty() {
                    return Some(joined);
                }
            }
            _ => {}
        }
    }
    None
}

/// Forwards an already-buffered request to llama-server and streams the
/// response straight back. Shared by the chat UI proxy and the editor bridge.
///
/// `path` is the upstream path (`/v1/chat/completions`), `query` the raw
/// query string including its leading `?`, or empty.
async fn proxy_to_llama(
    llama_port: u16,
    method: Method,
    path: &str,
    query: &str,
    headers: &HeaderMap,
    body_bytes: axum::body::Bytes,
) -> Result<Response, AppError> {
    let client = reqwest::Client::new();
    let upstream = format!("http://127.0.0.1:{llama_port}{path}{query}");

    let mut upstream_req = client.request(method, &upstream).body(body_bytes);
    for (name, value) in headers {
        // HOST belongs to us, not upstream. The credentials are ours too:
        // the bridge token authenticates the client to USBuddy and has no
        // meaning to llama-server, so it stops here rather than leaking into
        // a subprocess's logs. CONTENT_LENGTH is recomputed by reqwest.
        if name == header::HOST
            || name == header::AUTHORIZATION
            || name == header::CONTENT_LENGTH
            || name.as_str().eq_ignore_ascii_case("x-api-key")
        {
            continue;
        }
        if let Ok(v) = value.to_str() {
            upstream_req = upstream_req.header(name.as_str(), v);
        }
    }

    let upstream_resp = upstream_req
        .send()
        .await
        .map_err(|e| AppError::bad_gateway(format!("llama-server unreachable: {e}")))?;

    let status = StatusCode::from_u16(upstream_resp.status().as_u16())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut resp_headers = HeaderMap::new();
    for (name, value) in upstream_resp.headers() {
        resp_headers.insert(name, value.clone());
    }
    // Stream the response body through instead of buffering it. This is what
    // makes server-sent-events / token-by-token streaming work end-to-end.
    let stream = upstream_resp.bytes_stream();
    let body = Body::from_stream(stream);
    let mut response = Response::new(body);
    *response.status_mut() = status;
    *response.headers_mut() = resp_headers;
    Ok(response)
}

// ---------------------------------------------------------------------------
// Route handlers — prefs & chats
// ---------------------------------------------------------------------------

async fn api_get_prefs(State(state): State<Arc<RuntimeState>>) -> Json<chats::RuntimePrefs> {
    Json(chats::RuntimePrefs::load(
        &state.layout.runtime_prefs_path(),
    ))
}

/// Accepts a partial update. The chat header (incognito) and the bridge panel
/// both write prefs and each knows only its own fields — a full-object PUT
/// from either would silently clobber the other's settings.
async fn api_put_prefs(
    State(state): State<Arc<RuntimeState>>,
    Json(patch): Json<chats::RuntimePrefsPatch>,
) -> Result<Json<chats::RuntimePrefs>, AppError> {
    let path = state.layout.runtime_prefs_path();
    let mut prefs = chats::RuntimePrefs::load(&path);
    prefs.apply(&patch);
    prefs
        .save(&path)
        .map_err(|e| AppError::internal(e.to_string()))?;
    Ok(Json(prefs))
}

fn active_vault_key(state: &RuntimeState) -> Option<VaultKey> {
    state.vault_key.lock().ok().and_then(|g| g.clone())
}

async fn api_list_chats(
    State(state): State<Arc<RuntimeState>>,
) -> Result<Json<Vec<chats::ChatSummary>>, AppError> {
    let key = active_vault_key(&state);
    chats::list(&state.layout.chats_dir(), key.as_ref())
        .map(Json)
        .map_err(|e| AppError::internal(e.to_string()))
}

async fn api_get_chat(
    State(state): State<Arc<RuntimeState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<chats::Chat>, AppError> {
    let key = active_vault_key(&state);
    match chats::read(&state.layout.chats_dir(), &id, key.as_ref()) {
        Ok(c) => Ok(Json(c)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(AppError::bad_request("chat not found"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {
            Err(AppError::bad_request(e.to_string()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Err(AppError {
            status: StatusCode::LOCKED,
            message: e.to_string(),
            openai_type: None,
        }),
        Err(e) => Err(AppError::internal(e.to_string())),
    }
}

async fn api_put_chat(
    State(state): State<Arc<RuntimeState>>,
    AxumPath(id): AxumPath<String>,
    Json(mut chat): Json<chats::Chat>,
) -> Result<Json<chats::Chat>, AppError> {
    let vault_enabled = state.layout.vault_path().exists();
    let key = active_vault_key(&state);
    if vault_enabled && key.is_none() {
        return Err(AppError {
            status: StatusCode::LOCKED,
            message: "vault is locked; unlock the vault before saving chats".into(),
            openai_type: None,
        });
    }
    // Don't let a mismatched body silently save under the URL id.
    chat.id = id;
    chats::write(&state.layout.chats_dir(), &chat, key.as_ref())
        .map_err(|e| AppError::internal(e.to_string()))?;
    Ok(Json(chat))
}

async fn api_delete_chat(
    State(state): State<Arc<RuntimeState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    chats::delete(&state.layout.chats_dir(), &id).map_err(|e| AppError::internal(e.to_string()))?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

// ---------------------------------------------------------------------------
// Route handlers — diagnostics, vault, prompts, session docs, offline ZIM
// ---------------------------------------------------------------------------

async fn api_diagnostics(State(state): State<Arc<RuntimeState>>) -> Json<DiagnosticsResponse> {
    let gpu_backend = state
        .gpu_backend
        .lock()
        .map(|g| *g)
        .unwrap_or(GpuBackend::Unknown);
    Json(DiagnosticsResponse {
        drive_speed: state.drive_speed.clone(),
        gpu_backend,
        gpu_backend_label: gpu_backend.label().into(),
    })
}

async fn api_vault_status(State(state): State<Arc<RuntimeState>>) -> Json<VaultStatusResponse> {
    let enabled = state.layout.vault_path().exists();
    let unlocked = state.vault_key.lock().map(|g| g.is_some()).unwrap_or(false);
    Json(VaultStatusResponse { enabled, unlocked })
}

async fn api_vault_enable(
    State(state): State<Arc<RuntimeState>>,
    Json(req): Json<VaultPassphraseRequest>,
) -> Result<Json<VaultEnableResponse>, AppError> {
    let vault_path = state.layout.vault_path();
    if vault_path.exists() {
        return Err(AppError::bad_request(
            "vault is already enabled on this drive; unlock it instead",
        ));
    }
    let chats_dir = state.layout.chats_dir();
    let passphrase = req.passphrase;

    // Argon2id (64 MiB) + atomic chat migration run on a blocking thread so
    // Tokio workers stay responsive. `.usbuddy/bridge-token` stays plaintext
    // per docs/EDITOR-INTEGRATION.md so configured editors keep working across
    // sessions without requiring a vault unlock first.
    let (key, migrated_chats) = tokio::task::spawn_blocking(move || {
        let key = init_vault(&vault_path, &passphrase)
            .map_err(|e| AppError::bad_request(e.to_string()))?;
        let migrated_chats = chats::migrate_plaintext_to_vault(&chats_dir, &key)
            .map_err(|e| AppError::internal(format!("migrating chats to vault: {e}")))?;
        Ok::<_, AppError>((key, migrated_chats))
    })
    .await
    .map_err(|e| AppError::internal(format!("vault init task failed: {e}")))??;

    *state
        .vault_key
        .lock()
        .map_err(|_| AppError::internal("vault mutex poisoned"))? = Some(key);

    Ok(Json(VaultEnableResponse {
        enabled: true,
        unlocked: true,
        migrated_chats,
    }))
}

async fn api_vault_unlock(
    State(state): State<Arc<RuntimeState>>,
    Json(req): Json<VaultPassphraseRequest>,
) -> Result<Json<VaultStatusResponse>, AppError> {
    let vault_path = state.layout.vault_path();
    if !vault_path.exists() {
        return Err(AppError::bad_request("vault is not enabled on this drive"));
    }
    let passphrase = req.passphrase;
    let key = tokio::task::spawn_blocking(move || unlock_vault(&vault_path, &passphrase))
        .await
        .map_err(|e| AppError::internal(format!("vault unlock task failed: {e}")))?
        .map_err(|_| AppError {
            status: StatusCode::UNAUTHORIZED,
            message: "incorrect vault passphrase".into(),
            openai_type: None,
        })?;

    // Self-heal sticks whose `bridge-token` was sealed by an earlier build:
    // unwrap it back to plaintext atomically so editors never break on lock.
    let bridge_path = state.layout.bridge_token_path();
    if let Ok(raw) = std::fs::read_to_string(&bridge_path)
        && usbuddy_core::vault::try_parse_sealed(&raw).is_some()
        && let Ok(Some(plain)) = read_secret_file(&bridge_path, BRIDGE_TOKEN_AAD, Some(&key))
    {
        let _ = write_secret_file(&bridge_path, &plain, BRIDGE_TOKEN_AAD, None);
        if let Ok(mut cached) = state.bridge_token.lock() {
            *cached = Some(plain);
        }
    }

    *state
        .vault_key
        .lock()
        .map_err(|_| AppError::internal("vault mutex poisoned"))? = Some(key);
    Ok(Json(VaultStatusResponse {
        enabled: true,
        unlocked: true,
    }))
}

async fn api_vault_lock(State(state): State<Arc<RuntimeState>>) -> Json<VaultStatusResponse> {
    if let Ok(mut key) = state.vault_key.lock() {
        key.take();
    }
    if state.layout.vault_path().exists()
        && let Ok(mut tok) = state.bridge_token.lock()
    {
        tok.take();
    }
    Json(VaultStatusResponse {
        enabled: state.layout.vault_path().exists(),
        unlocked: false,
    })
}

async fn api_list_prompts(State(state): State<Arc<RuntimeState>>) -> Json<Vec<PromptPreset>> {
    Json(load_presets(&state.layout.prompts_dir()))
}

async fn api_list_session_files(
    State(state): State<Arc<RuntimeState>>,
) -> Result<Json<Vec<SessionDocSummary>>, AppError> {
    let docs = state
        .session_docs
        .lock()
        .map_err(|_| AppError::internal("session docs mutex poisoned"))?;
    Ok(Json(docs.list()))
}

async fn api_add_session_file(
    State(state): State<Arc<RuntimeState>>,
    Json(req): Json<SessionFileUpload>,
) -> Result<Json<SessionDocSummary>, AppError> {
    let docs_slot = state.session_docs.clone();
    let summary = tokio::task::spawn_blocking(move || {
        let raw = if let Some(b64) = req.content_base64 {
            B64.decode(b64.trim())
                .map_err(|e| AppError::bad_request(format!("invalid base64 payload: {e}")))?
        } else if let Some(text) = req.content_text {
            text.into_bytes()
        } else {
            return Err(AppError::bad_request(
                "expected 'content_text' or 'content_base64'",
            ));
        };
        let mut docs = docs_slot
            .lock()
            .map_err(|_| AppError::internal("session docs mutex poisoned"))?;
        docs.add_file(&req.name, &raw)
            .map_err(|e| AppError::bad_request(e.to_string()))
    })
    .await
    .map_err(|e| AppError::internal(format!("session doc parse task failed: {e}")))??;
    Ok(Json(summary))
}

async fn api_delete_session_file(
    State(state): State<Arc<RuntimeState>>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    let mut docs = state
        .session_docs
        .lock()
        .map_err(|_| AppError::internal("session docs mutex poisoned"))?;
    let removed = docs.remove(&id);
    Ok(Json(serde_json::json!({ "removed": removed })))
}

async fn api_clear_session_files(
    State(state): State<Arc<RuntimeState>>,
) -> Result<Json<serde_json::Value>, AppError> {
    let mut docs = state
        .session_docs
        .lock()
        .map_err(|_| AppError::internal("session docs mutex poisoned"))?;
    docs.clear();
    Ok(Json(serde_json::json!({ "cleared": true })))
}

async fn api_list_knowledge(State(state): State<Arc<RuntimeState>>) -> Json<Vec<KnowledgePack>> {
    Json(discover_packs(&state.layout.knowledge_dir()))
}

async fn api_search_knowledge(
    State(state): State<Arc<RuntimeState>>,
    Json(req): Json<KnowledgeSearchRequest>,
) -> Json<Vec<KnowledgeHit>> {
    let limit = req.limit.unwrap_or(5).clamp(1, 10);
    let knowledge_dir = state.layout.knowledge_dir();
    let query = req.query;
    let hits =
        tokio::task::spawn_blocking(move || search_packs(&knowledge_dir, &query, limit, 1_200))
            .await
            .unwrap_or_default();
    Json(hits)
}

// ---------------------------------------------------------------------------
// Route handlers — editor bridge (OpenAI-compatible /v1)
// ---------------------------------------------------------------------------

/// Reads the bridge bearer token, caching it in RAM so authenticating a
/// request never touches the USB drive twice.
///
/// `create` materializes a token when none exists. That's reserved for paths
/// the user explicitly drove — enabling the bridge, rotating the token, or
/// serving a request while the bridge is already enabled. Merely *reading*
/// the bridge panel must not write to the drive.
fn bridge_token_is_sealed_and_locked(state: &RuntimeState) -> bool {
    let path = state.layout.bridge_token_path();
    if active_vault_key(state).is_some() {
        return false;
    }
    std::fs::read_to_string(&path)
        .ok()
        .is_some_and(|raw| usbuddy_core::vault::try_parse_sealed(&raw).is_some())
}

fn bridge_token(state: &RuntimeState, create: bool) -> Result<Option<String>, AppError> {
    {
        let cached = state
            .bridge_token
            .lock()
            .map_err(|_| AppError::internal("bridge token mutex poisoned"))?;
        if let Some(token) = cached.as_ref() {
            return Ok(Some(token.clone()));
        }
    }

    let path = state.layout.bridge_token_path();
    let key = active_vault_key(state);
    let existing = match read_secret_file(&path, BRIDGE_TOKEN_AAD, key.as_ref()) {
        Ok(v) => v,
        Err(_) => {
            // Legacy sealed bridge-token while vault is locked — return None
            // so the bridge panel can render a clear unlock prompt instead of
            // failing PUT /api/bridge with 423.
            return Ok(None);
        }
    };

    let token = if let Some(tok) = existing {
        Some(tok)
    } else if create {
        let fresh = bridge::generate_token()
            .map_err(|e| AppError::internal(format!("generating bridge token: {e}")))?;
        write_secret_file(&path, &fresh, BRIDGE_TOKEN_AAD, None)
            .map_err(|e| AppError::internal(format!("saving bridge token: {e}")))?;
        Some(fresh)
    } else {
        None
    };

    if let Some(token) = &token {
        *state
            .bridge_token
            .lock()
            .map_err(|_| AppError::internal("bridge token mutex poisoned"))? = Some(token.clone());
    }
    Ok(token)
}

/// Gate for every `/v1` route: the bridge must be enabled and the caller must
/// present the token. Returns the prefs so callers get `bridge_ctx_tokens`
/// without reading the file twice.
///
/// Prefs are read per request rather than cached so the UI toggle takes effect
/// immediately and a hand-edited `runtime-prefs.toml` is honored.
fn bridge_guard(
    state: &RuntimeState,
    headers: &HeaderMap,
) -> Result<chats::RuntimePrefs, AppError> {
    let prefs = chats::RuntimePrefs::load(&state.layout.runtime_prefs_path());
    if !prefs.bridge_enabled {
        return Err(AppError {
            status: StatusCode::NOT_FOUND,
            message: "the USBuddy editor bridge is disabled. Turn on \"Developer bridge\" \
                      in the USBuddy chat UI sidebar to enable it."
                .into(),
            openai_type: Some("invalid_request_error"),
        });
    }

    let presented = headers
        .get(header::AUTHORIZATION)
        .or_else(|| headers.get("x-api-key"))
        .and_then(|v| v.to_str().ok())
        .and_then(bridge::parse_bearer);

    // The bridge is on, so the user has opted in — materialize the token if
    // the file went missing rather than wedging every request.
    let stored = bridge_token(state, true)?.unwrap_or_default();

    match presented {
        Some(token) if bridge::token_matches(token, &stored) => Ok(prefs),
        _ => Err(AppError {
            status: StatusCode::UNAUTHORIZED,
            message: "invalid or missing API key. Copy the token from the USBuddy \
                      chat UI (sidebar → Developer bridge) into your editor's \
                      API-key field."
                .into(),
            openai_type: Some("invalid_request_error"),
        }),
    }
}

/// Every id the drive can serve — catalog ids first, then drop-in file stems.
fn bridge_model_ids(state: &RuntimeState) -> Vec<String> {
    let catalog_models = present_catalog_models(state);
    let drop_ins = present_drop_in_models(state, &catalog_models);
    catalog_models
        .iter()
        .map(|m| m.id.clone())
        .chain(drop_ins.iter().filter_map(drop_in_id))
        .collect()
}

/// Turns a client-supplied model name into launch parameters, or `None` when
/// the drive can't serve it. Accepts catalog ids, catalog aliases, and
/// drop-in file stems — the same vocabulary `resolve_model_path` accepts.
fn resolve_bridge_model(state: &RuntimeState, name: &str, ctx_tokens: u32) -> Option<LaunchParams> {
    let catalog_models = present_catalog_models(state);
    let (model_id, model_path, model_bytes) = if let Some(entry) = catalog_models
        .iter()
        .find(|m| m.id == name || m.aliases.iter().any(|a| a == name))
    {
        let path = state.layout.models_dir().join(&entry.file_name);
        (entry.id.clone(), path, entry.size_bytes)
    } else {
        let drop_in = present_drop_in_models(state, &catalog_models)
            .into_iter()
            .find(|d| drop_in_id(d).as_deref() == Some(name))?;
        let bytes = if drop_in.size_bytes > 0 {
            drop_in.size_bytes
        } else {
            std::fs::metadata(&drop_in.path)
                .map(|m| m.len())
                .unwrap_or(0)
        };
        (name.to_string(), drop_in.path, bytes)
    };

    // Never ask llama-server for more context than the model was trained for,
    // and adapt context + KV cache cleanly on constrained (< 8 GiB) SBC hosts
    // so Home Assistant appliances never hit Red band just because a desktop
    // default requested 16,384 F16 context tokens.
    let arch = cached_arch_meta(state, &model_path);
    let trained_cap = arch.as_ref().map(|a| a.context_length);
    let prefs = chats::RuntimePrefs::load(&state.layout.runtime_prefs_path());
    let memory = detect_memory();
    let is_sbc = memory.total_bytes > 0 && memory.total_bytes < 8 * 1_073_741_824;

    let kv_cache_type = state.kv_override.unwrap_or_else(|| {
        if is_sbc && state.ha_override && prefs.kv_cache_type == KvCacheType::F16 {
            KvCacheType::Q8_0
        } else {
            prefs.kv_cache_type
        }
    });

    let requested_ctx = if ctx_tokens > 0 {
        ctx_tokens
    } else if let Some(ov) = state.ctx_override {
        ov
    } else if state.ha_override && !is_sbc {
        // Home Assistant's Control Home Assistant (Assist) tool schemas are
        // ~12k–15k tokens out of the box; default to 24k on 8 GB+ hosts.
        24_576
    } else if is_sbc && state.ha_override {
        16_384
    } else {
        prefs.bridge_ctx_tokens
    };
    let mut chosen_ctx = bridge::clamp_ctx_tokens(requested_ctx, trained_cap);

    let kv_f16 = arch
        .as_ref()
        .map(|a| a.kv_bytes_per_token_f16())
        .unwrap_or_else(|| estimate_kv_bytes_per_token_from_size(model_bytes));
    let kv_bytes_per_token = kv_cache_type.scaled_kv_bytes_per_token(kv_f16);
    let overhead = runtime_overhead_for_host(memory);

    // Step context down cleanly if the requested context would spill into Red
    // band on this host.
    let mut candidates = vec![chosen_ctx];
    for step in [24_576u32, 16_384, 8_192, 4_096, 2_048, 1_024] {
        if step < chosen_ctx {
            candidates.push(step);
        }
    }
    for cand in candidates {
        let fit = assess_fit(
            memory,
            RamEstimateInput {
                model_bytes,
                context_tokens: cand,
                kv_bytes_per_token,
                runtime_overhead_bytes: overhead,
            },
        );
        if fit.band != FitBand::Red {
            chosen_ctx = cand;
            break;
        }
    }

    Some(LaunchParams {
        model_id,
        model_path,
        model_bytes,
        context_tokens: chosen_ctx,
        kv_cache_type,
        speculative_decoding: prefs.speculative_decoding,
    })
}

/// Makes llama-server ready to serve `requested`, starting it cold, waking it
/// after an idle-unload, or swapping models as needed. Returns the id actually
/// being served.
///
/// The chat UI's launch flow can't be a prerequisite here: an editor connects
/// whenever it likes and names its model in the request body.
async fn ensure_bridge_model(
    state: &RuntimeState,
    requested: Option<&str>,
    ctx_tokens: u32,
) -> Result<String, AppError> {
    let _launching = state.launch_lock.lock().await;
    let running = llama_alive(state)?;
    let loaded = state
        .last_launch
        .lock()
        .map_err(|_| AppError::internal("last-launch mutex poisoned"))?
        .clone();

    let normalized_req = requested
        .map(str::trim)
        .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("auto"));

    // Fast path: caller asked for "auto" / omitted model and a model is
    // already alive (e.g. launched from the chat UI) — reuse it immediately
    // with zero reload or re-hash latency.
    if normalized_req.is_none()
        && running
        && let Some(prev) = loaded.as_ref()
    {
        return Ok(prev.model_id.clone());
    }

    let resolved = normalized_req.and_then(|m| resolve_bridge_model(state, m, ctx_tokens));

    let params = match resolved {
        Some(p) => p,
        // Unrecognized or absent model name. If we already have something
        // loaded (or idle-unloaded but remembered), serve that instead of
        // failing a request we can obviously satisfy. If nothing has ever been
        // launched yet and caller asked for "auto"/empty, start the first
        // installed model on the stick automatically.
        None => match loaded.clone() {
            Some(prev) => prev,
            None => {
                let ids = bridge_model_ids(state);
                if normalized_req.is_none()
                    && let Some(first_id) = ids.first()
                    && let Some(auto_params) = resolve_bridge_model(state, first_id, ctx_tokens)
                {
                    auto_params
                } else {
                    let available = if ids.is_empty() {
                        "none — this drive has no models installed".to_string()
                    } else {
                        ids.join(", ")
                    };
                    return Err(AppError::bad_request(format!(
                        "model '{}' is not on this drive. Available: {available}",
                        requested.unwrap_or("").trim()
                    ))
                    .with_openai_type("invalid_request_error"));
                }
            }
        },
    };

    // Already serving exactly this? Then nothing to do. The context is part
    // of the comparison: raising the slider in the bridge panel has to take
    // effect on the next request, and both sides are post-clamp so a model
    // whose trained cap is below the pref doesn't reload forever.
    let already_serving = running
        && loaded.as_ref().is_some_and(|p| {
            p.model_id == params.model_id
                && p.context_tokens == params.context_tokens
                && p.kv_cache_type == params.kv_cache_type
                && p.speculative_decoding == params.speculative_decoding
        });
    if already_serving {
        return Ok(params.model_id);
    }

    // Cold start, wake-after-idle, crash recovery, a model swap, or a context
    // change. The chat UI and the bridge share one llama-server, so naming a
    // different model here swaps it out from under an open chat tab — same as
    // Ollama.
    eprintln!(
        "USBuddy bridge: starting model '{}' ({} ctx)",
        params.model_id, params.context_tokens
    );
    let model_id = params.model_id.clone();
    start_llama(state, &params)
        .await
        .map_err(AppError::into_openai)?;
    *state
        .last_launch
        .lock()
        .map_err(|_| AppError::internal("last-launch mutex poisoned"))? = Some(params);
    Ok(model_id)
}

async fn v1_models(
    State(state): State<Arc<RuntimeState>>,
    headers: HeaderMap,
) -> Result<Json<OpenAiModelList>, AppError> {
    bridge_guard(&state, &headers)?;
    let created = now_epoch_secs();
    let running = state
        .llama_process
        .lock()
        .map(|g| g.is_some())
        .unwrap_or(false);
    let active_id = if running {
        state
            .last_launch
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|p| p.model_id.clone()))
    } else {
        None
    };

    let mut data: Vec<OpenAiModel> = bridge_model_ids(&state)
        .into_iter()
        .map(|id| {
            let is_active = active_id.as_deref() == Some(id.as_str());
            OpenAiModel {
                id,
                object: "model",
                created,
                owned_by: "usbuddy",
                active: if is_active { Some(true) } else { None },
            }
        })
        .collect();
    data.sort_by_key(|m| !m.active.unwrap_or(false));

    Ok(Json(OpenAiModelList {
        object: "list",
        data,
    }))
}

async fn v1_chat_completions(
    State(state): State<Arc<RuntimeState>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, AppError> {
    bridge_completion(state, headers, body, "/v1/chat/completions").await
}

async fn v1_completions(
    State(state): State<Arc<RuntimeState>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, AppError> {
    bridge_completion(state, headers, body, "/v1/completions").await
}

/// Anthropic Messages API (`POST /v1/messages`) over the same token-gated,
/// origin-checked Developer Bridge. Unlocks Claude Code and Anthropic-SDK
/// tools against the local model on the USB stick.
async fn v1_messages(
    State(state): State<Arc<RuntimeState>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, AppError> {
    let prefs = bridge_guard(&state, &headers)?;
    touch_activity(&state);

    let body_bytes = axum::body::to_bytes(body, BRIDGE_BODY_LIMIT_BYTES)
        .await
        .map_err(|e| {
            AppError::bad_request(format!("request body too large or unreadable: {e}"))
                .with_openai_type("invalid_request_error")
        })?;
    let anth_req: serde_json::Value = serde_json::from_slice(&body_bytes).map_err(|e| {
        AppError::bad_request(format!("invalid JSON body: {e}"))
            .with_openai_type("invalid_request_error")
    })?;

    let requested = anth_req
        .get("model")
        .and_then(|m| m.as_str())
        .map(str::to_string);
    let served_model =
        ensure_bridge_model(&state, requested.as_deref(), prefs.bridge_ctx_tokens).await?;
    touch_activity(&state);

    let (openai_req, stream) = anthropic::anthropic_to_openai_request(&anth_req)
        .map_err(|e| AppError::bad_request(e).with_openai_type("invalid_request_error"))?;

    let client = reqwest::Client::new();
    let upstream = format!("http://127.0.0.1:{}/v1/chat/completions", state.llama_port);
    let resp = client
        .post(&upstream)
        .json(&openai_req)
        .send()
        .await
        .map_err(|e| {
            AppError::bad_gateway(format!("llama-server unreachable: {e}")).into_openai()
        })?;

    if !resp.status().is_success() {
        let status =
            StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
        let text = resp.text().await.unwrap_or_default();
        return Err(AppError {
            status,
            message: text,
            openai_type: Some("api_error"),
        });
    }

    if !stream {
        let oai_json: serde_json::Value = resp.json().await.map_err(|e| {
            AppError::bad_gateway(format!("invalid upstream JSON: {e}")).into_openai()
        })?;
        let anth_json = anthropic::openai_to_anthropic_response(&oai_json, &served_model);
        return Ok(Json(anth_json).into_response());
    }

    // True incremental SSE streaming: translate each upstream chunk on the fly
    // and flush Anthropic SSE frames immediately to the client.
    let mut byte_stream = resp.bytes_stream();
    let mut translator = anthropic::AnthropicSseTranslator::new(served_model);
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<axum::body::Bytes, std::io::Error>>(32);

    tokio::spawn(async move {
        while let Some(item) = byte_stream.next().await {
            match item {
                Ok(chunk) => {
                    let events = translator.push_bytes(&chunk);
                    if !events.is_empty()
                        && tx.send(Ok(axum::body::Bytes::from(events))).await.is_err()
                    {
                        return;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(std::io::Error::other(e.to_string()))).await;
                    return;
                }
            }
        }
        let tail = translator.finish();
        if !tail.is_empty() {
            let _ = tx.send(Ok(axum::body::Bytes::from(tail))).await;
        }
    });

    let stream_body = Body::from_stream(futures_util::stream::poll_fn(move |cx| rx.poll_recv(cx)));

    Ok((
        [
            (header::CONTENT_TYPE, "text/event-stream; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        stream_body,
    )
        .into_response())
}

/// Shared body of both bridge completion routes: authenticate, buffer the
/// request (we need to read `model` out of it), make that model ready, then
/// hand the original bytes to llama-server unmodified.
async fn bridge_completion(
    state: Arc<RuntimeState>,
    headers: HeaderMap,
    body: Body,
    upstream_path: &str,
) -> Result<Response, AppError> {
    let prefs = bridge_guard(&state, &headers)?;
    touch_activity(&state);

    let body_bytes = axum::body::to_bytes(body, BRIDGE_BODY_LIMIT_BYTES)
        .await
        .map_err(|e| {
            AppError::bad_request(format!("request body too large or unreadable: {e}"))
                .with_openai_type("invalid_request_error")
        })?;

    let requested = serde_json::from_slice::<serde_json::Value>(&body_bytes)
        .ok()
        .and_then(|v| {
            v.get("model")
                .and_then(|m| m.as_str())
                .map(|s| s.to_string())
        });

    ensure_bridge_model(&state, requested.as_deref(), prefs.bridge_ctx_tokens).await?;
    touch_activity(&state);

    // llama-server ignores the `model` field, so the body goes through as-is.
    proxy_to_llama(
        state.llama_port,
        Method::POST,
        upstream_path,
        "",
        &headers,
        body_bytes,
    )
    .await
    .map_err(AppError::into_openai)
}

// ---------------------------------------------------------------------------
// Route handlers — Home Assistant / Ollama-compatible API
// ---------------------------------------------------------------------------

fn ha_guard(state: &RuntimeState) -> Result<chats::RuntimePrefs, AppError> {
    let prefs = chats::RuntimePrefs::load(&state.layout.runtime_prefs_path());
    if state.ha_override || prefs.ha_enabled {
        Ok(prefs)
    } else {
        Err(AppError {
            status: StatusCode::NOT_FOUND,
            message: "Home Assistant (Ollama-compatible) mode is disabled. Enable it in \
                      USBuddy Developer bridge or pass `--homeassistant` when launching."
                .into(),
            openai_type: None,
        })
    }
}

async fn ollama_version(
    State(state): State<Arc<RuntimeState>>,
) -> Result<Json<serde_json::Value>, AppError> {
    ha_guard(&state)?;
    Ok(Json(serde_json::json!({
        "version": format!("{}-usbuddy", compiled_version())
    })))
}

fn cached_arch_meta(state: &RuntimeState, path: &std::path::Path) -> Option<ArchMeta> {
    if let Ok(cache) = state.arch_meta_cache.lock()
        && let Some(hit) = cache.get(path)
    {
        return hit.clone();
    }
    let parsed = usbuddy_core::gguf::read_arch_meta(path);
    if let Ok(mut cache) = state.arch_meta_cache.lock() {
        cache.insert(path.to_path_buf(), parsed.clone());
    }
    parsed
}

async fn ollama_tags(
    State(state): State<Arc<RuntimeState>>,
) -> Result<Json<serde_json::Value>, AppError> {
    ha_guard(&state)?;
    let catalog_models = present_catalog_models(&state);
    let drop_ins = present_drop_in_models(&state, &catalog_models);
    let mut models: Vec<serde_json::Value> = Vec::new();

    for m in &catalog_models {
        let path = state.layout.models_dir().join(&m.file_name);
        let family = cached_arch_meta(&state, &path)
            .map(|a| a.architecture)
            .unwrap_or_else(|| m.family_id.clone());
        models.push(serde_json::json!({
            "name": m.id,
            "model": m.id,
            "modified_at": "2026-01-01T00:00:00Z",
            "size": m.size_bytes,
            "digest": m.sha256,
            "details": {
                "parent_model": "",
                "format": "gguf",
                "family": family,
                "families": [family],
                "parameter_size": "",
                "quantization_level": "",
            }
        }));
    }

    for d in &drop_ins {
        let Some(id) = drop_in_id(d) else {
            continue;
        };
        let family = d
            .arch_meta
            .as_ref()
            .map(|a| a.architecture.clone())
            .unwrap_or_else(|| "gguf".into());
        models.push(serde_json::json!({
            "name": id,
            "model": id,
            "modified_at": "2026-01-01T00:00:00Z",
            "size": d.size_bytes,
            "digest": "",
            "details": {
                "parent_model": "",
                "format": "gguf",
                "family": family,
                "families": [family],
                "parameter_size": "",
                "quantization_level": "",
            }
        }));
    }

    // Advertise Needle 3 (35 MB Cactus Compute tool-calling router) whenever
    // libcactus + needle3.cact are installed — lets even a 2–4 GB Raspberry Pi
    // run Home Assistant Assist tool calling with zero gigabyte LLM loaded.
    if voice_runtime::is_needle3_installed(&state.layout) {
        models.push(serde_json::json!({
            "name": "needle3",
            "model": "needle3",
            "modified_at": "2026-01-01T00:00:00Z",
            "size": 35_335_380u64,
            "digest": "c9d915eca282ed42d1a09b143b592adb4cc6744ffe2d294adf5cfc5548170c38",
            "details": {
                "parent_model": "",
                "format": "cact",
                "family": "needle3",
                "families": ["needle3"],
                "parameter_size": "121M",
                "quantization_level": "CACTUS_2BIT",
            }
        }));
    }

    Ok(Json(serde_json::json!({ "models": models })))
}

async fn ollama_ps(
    State(state): State<Arc<RuntimeState>>,
) -> Result<Json<serde_json::Value>, AppError> {
    ha_guard(&state)?;
    let running = llama_alive(&state).unwrap_or(false);
    let loaded = state.last_launch.lock().ok().and_then(|g| g.clone());
    let mut models = Vec::new();
    if running && let Some(p) = loaded {
        let family = cached_arch_meta(&state, &p.model_path)
            .map(|a| a.architecture)
            .unwrap_or_else(|| "gguf".into());
        models.push(serde_json::json!({
            "name": p.model_id,
            "model": p.model_id,
            "size": p.model_bytes,
            "size_vram": 0,
            "digest": "",
            "context_length": p.context_tokens,
            "details": {
                "parent_model": "",
                "format": "gguf",
                "family": family,
                "families": [family],
                "parameter_size": "",
                "quantization_level": "",
            }
        }));
    }
    Ok(Json(serde_json::json!({ "models": models })))
}

async fn ollama_show(
    State(state): State<Arc<RuntimeState>>,
    Json(req): Json<serde_json::Value>,
) -> Result<Json<serde_json::Value>, AppError> {
    ha_guard(&state)?;
    let name = req
        .get("name")
        .or_else(|| req.get("model"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if name.eq_ignore_ascii_case("needle3") {
        return Ok(Json(serde_json::json!({
            "modelfile": "",
            "parameters": "",
            "template": "",
            "details": {
                "parent_model": "",
                "format": "cact",
                "family": "needle3",
                "families": ["needle3"],
                "parameter_size": "121M",
                "quantization_level": "CACTUS_2BIT",
            },
            "model_info": {
                "general.architecture": "needle3",
                "needle3.context_length": 4096,
            },
            "capabilities": ["completion", "tools"],
        })));
    }
    let arch = resolve_model_path(&state, name)
        .ok()
        .and_then(|p| cached_arch_meta(&state, &p));
    let family = arch
        .as_ref()
        .map(|a| a.architecture.clone())
        .unwrap_or_else(|| "llama".into());
    let ctx_len = arch.as_ref().map(|a| a.context_length).unwrap_or(8_192);
    let mut model_info = serde_json::Map::new();
    model_info.insert(
        "general.architecture".into(),
        serde_json::Value::String(family.clone()),
    );
    model_info.insert(
        format!("{family}.context_length"),
        serde_json::json!(ctx_len),
    );
    Ok(Json(serde_json::json!({
        "modelfile": "",
        "parameters": "",
        "template": "",
        "details": {
            "parent_model": "",
            "format": "gguf",
            "family": family,
            "families": [family],
            "parameter_size": "",
            "quantization_level": "",
        },
        "model_info": model_info,
        "capabilities": ["completion", "tools"],
    })))
}

async fn ollama_chat(
    State(state): State<Arc<RuntimeState>>,
    body: Body,
) -> Result<Response, AppError> {
    ollama_inference(state, body, false).await
}

async fn ollama_generate(
    State(state): State<Arc<RuntimeState>>,
    body: Body,
) -> Result<Response, AppError> {
    ollama_inference(state, body, true).await
}

async fn ollama_inference(
    state: Arc<RuntimeState>,
    body: Body,
    is_generate: bool,
) -> Result<Response, AppError> {
    let prefs = ha_guard(&state)?;
    touch_activity(&state);

    let body_bytes = axum::body::to_bytes(body, BRIDGE_BODY_LIMIT_BYTES)
        .await
        .map_err(|e| AppError::bad_request(format!("request body too large or unreadable: {e}")))?;
    let mut req_json: serde_json::Value = serde_json::from_slice(&body_bytes)
        .map_err(|e| AppError::bad_request(format!("invalid JSON body: {e}")))?;

    if !is_generate && let Some(stats) = ollama::compact_ha_request_tools(&mut req_json) {
        eprintln!(
            "USBuddy HA: prompt sys={:.1} KB, tools {} -> {} ({:.1} KB -> {:.1} KB, {} active domains) [kept: {}]",
            stats.system_bytes as f64 / 1024.0,
            stats.before_count,
            stats.after_count,
            stats.before_bytes as f64 / 1024.0,
            stats.after_bytes as f64 / 1024.0,
            stats.active_domain_count,
            stats.kept_names.join(", "),
        );
    }

    let (openai_req, stream, requested_ctx) = if is_generate {
        ollama::ollama_generate_to_openai_request(&req_json).map_err(AppError::bad_request)?
    } else {
        ollama::ollama_chat_to_openai_request(&req_json).map_err(AppError::bad_request)?
    };

    let requested_model = req_json
        .get("model")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);

    // Hybrid Needle 3 Fast-Path + Chat LLM Backend Loop (for Home Assistant Assist):
    //   • Turn 1 (user utterance + HA `tools`): run Needle 3 (~30 ms on CPU).
    //     High-confidence tool call -> return immediately without waking llama-server.
    //     Off-topic / low confidence -> fall through cleanly to llama-server!
    //   • Turn 2 (HA returned `role: "tool"` result):
    //     - `FastConfirm` or standalone `needle3` -> instant concise confirmation to TTS.
    //     - `ChatLlm` -> loops straight into llama-server for a natural spoken reply!
    if !is_generate {
        let voice_prefs = VoicePrefs::load(&state.layout);
        let is_explicit_needle = requested_model
            .as_deref()
            .is_some_and(|m| m.eq_ignore_ascii_case("needle3"));
        if let Some(short_circuit) =
            maybe_handle_with_needle3(&state, &req_json, &voice_prefs, is_explicit_needle, stream)
                .await?
        {
            return Ok(short_circuit);
        }
    }

    let default_ha_ctx = state.ctx_override.unwrap_or(if state.ha_override {
        24_576
    } else {
        prefs.bridge_ctx_tokens
    });
    // Honor an explicit `options.num_ctx` from Home Assistant when it is larger
    // than our default, while keeping the preloaded context when HA sends a
    // smaller default (like 8192) so llama-server doesn't thrash-reload.
    let ctx_tokens = match requested_ctx {
        Some(n) if n > default_ha_ctx => n,
        _ => default_ha_ctx,
    };
    let served_model = ensure_bridge_model(&state, requested_model.as_deref(), ctx_tokens).await?;
    touch_activity(&state);

    let client = reqwest::Client::new();
    let upstream = format!("http://127.0.0.1:{}/v1/chat/completions", state.llama_port);
    let resp = client
        .post(&upstream)
        .json(&openai_req)
        .send()
        .await
        .map_err(|e| AppError::bad_gateway(format!("llama-server unreachable: {e}")))?;

    if !resp.status().is_success() {
        let status =
            StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
        let text = resp.text().await.unwrap_or_default();
        return Err(AppError {
            status,
            message: text,
            openai_type: None,
        });
    }

    if !stream {
        let oai_json: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| AppError::bad_gateway(format!("invalid upstream JSON: {e}")))?;
        let mut out = ollama::openai_to_ollama_chat_response(&oai_json, &served_model);
        if is_generate {
            let text = out["message"]["content"].as_str().unwrap_or("").to_string();
            out = serde_json::json!({
                "model": served_model,
                "created_at": "2026-01-01T00:00:00Z",
                "response": text,
                "done": true,
                "done_reason": "stop",
                "prompt_eval_count": out["prompt_eval_count"],
                "eval_count": out["eval_count"],
            });
        }
        return Ok(Json(out).into_response());
    }

    let mut byte_stream = resp.bytes_stream();
    let mut translator = ollama::OllamaNdjsonTranslator::new(served_model, is_generate);
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<axum::body::Bytes, std::io::Error>>(32);

    tokio::spawn(async move {
        while let Some(item) = byte_stream.next().await {
            match item {
                Ok(chunk) => {
                    let lines = translator.push_bytes(&chunk);
                    if !lines.is_empty()
                        && tx.send(Ok(axum::body::Bytes::from(lines))).await.is_err()
                    {
                        return;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(std::io::Error::other(e.to_string()))).await;
                    return;
                }
            }
        }
        let tail = translator.finish();
        if !tail.is_empty() {
            let _ = tx.send(Ok(axum::body::Bytes::from(tail))).await;
        }
    });

    let stream_body = Body::from_stream(futures_util::stream::poll_fn(move |cx| rx.poll_recv(cx)));
    Ok((
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        stream_body,
    )
        .into_response())
}

// ---------------------------------------------------------------------------
// Route handlers — bridge control (used by the chat UI's settings panel)
// ---------------------------------------------------------------------------

fn bridge_info(state: &RuntimeState, create_token: bool) -> Result<BridgeInfo, AppError> {
    let prefs = chats::RuntimePrefs::load(&state.layout.runtime_prefs_path());
    let token_locked = bridge_token_is_sealed_and_locked(state);
    Ok(BridgeInfo {
        enabled: prefs.bridge_enabled,
        ha_enabled: state.ha_override || prefs.ha_enabled,
        ctx_tokens: prefs.bridge_ctx_tokens,
        base_url: format!("http://127.0.0.1:{}/v1", state.port),
        token: bridge_token(state, create_token)?,
        token_locked,
        models: bridge_model_ids(state),
        min_ctx_tokens: bridge::MIN_BRIDGE_CTX_TOKENS,
    })
}

async fn api_get_bridge(
    State(state): State<Arc<RuntimeState>>,
) -> Result<Json<BridgeInfo>, AppError> {
    // Read-only: never mints a token just because the panel was opened.
    bridge_info(&state, false).map(Json)
}

async fn api_put_bridge(
    State(state): State<Arc<RuntimeState>>,
    Json(patch): Json<chats::RuntimePrefsPatch>,
) -> Result<Json<BridgeInfo>, AppError> {
    let prefs_path = state.layout.runtime_prefs_path();
    let mut prefs = chats::RuntimePrefs::load(&prefs_path);
    prefs.apply(&patch);
    prefs
        .save(&prefs_path)
        .map_err(|e| AppError::internal(format!("saving prefs: {e}")))?;
    // Turning the bridge on is the user action that mints the token.
    bridge_info(&state, prefs.bridge_enabled).map(Json)
}

async fn api_rotate_bridge_token(
    State(state): State<Arc<RuntimeState>>,
) -> Result<Json<BridgeInfo>, AppError> {
    let token = bridge::rotate_token(&state.layout.bridge_token_path())
        .map_err(|e| AppError::internal(format!("rotating bridge token: {e}")))?;
    *state
        .bridge_token
        .lock()
        .map_err(|_| AppError::internal("bridge token mutex poisoned"))? = Some(token);
    bridge_info(&state, false).map(Json)
}

// ---------------------------------------------------------------------------
// llama-server helpers
// ---------------------------------------------------------------------------

fn resolve_model_path(state: &RuntimeState, model_id: &str) -> Result<PathBuf, AppError> {
    if let Some(catalog) = &state.catalog
        && let Some(entry) = catalog
            .models
            .iter()
            .find(|m| m.id == model_id || m.aliases.contains(&model_id.to_string()))
    {
        let path = state.layout.models_dir().join(&entry.file_name);
        if path.exists() {
            return Ok(path);
        }
    }
    let catalog_models = present_catalog_models(state);
    let drops = present_drop_in_models(state, &catalog_models);
    if let Some(drop) = drops.iter().find(|d| {
        d.path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s == model_id)
            .unwrap_or(false)
    }) {
        return Ok(drop.path.clone());
    }
    Err(AppError::bad_request(format!(
        "model '{model_id}' not found on drive"
    )))
}

fn resolve_llama_server_bin(state: &RuntimeState) -> Result<PathBuf, AppError> {
    let current = state
        .layout
        .read_current()
        .map_err(|e| AppError::internal(format!("cannot read current.json: {e}")))?;
    let platform = detect_platform();
    let arch = match platform.arch.as_str() {
        "x86_64" => "x64".to_string(),
        "aarch64" => "arm64".to_string(),
        other => other.to_string(),
    };
    let bin_name = if cfg!(target_os = "windows") {
        "llama-server.exe"
    } else {
        "llama-server"
    };
    let candidates = [
        state
            .layout
            .version_dir(&current.active)
            .join("bin")
            .join(format!("{}-{arch}", platform.os))
            .join(bin_name),
        state
            .layout
            .version_dir(&current.active)
            .join("bin")
            .join(format!("{}-{}", platform.os, platform.arch))
            .join(bin_name),
        state
            .layout
            .version_dir(&current.active)
            .join("bin")
            .join(&platform.os)
            .join(bin_name),
        state
            .layout
            .version_dir(&current.active)
            .join("bin")
            .join(bin_name),
    ];
    candidates.into_iter().find(|p| p.exists()).ok_or_else(|| {
        AppError::internal(format!(
            "llama-server not found on drive for version {} ({}-{arch}). \
                 Provision it with `usbuddy-installer-cli engine install <drive>`.",
            current.active, platform.os
        ))
    })
}

fn kill_llama_server(process: &Mutex<Option<Child>>) {
    if let Ok(mut guard) = process.lock()
        && let Some(mut child) = guard.take()
    {
        let _ = child.kill();
        let _ = child.wait();
    }
}

// ---------------------------------------------------------------------------
// Native Mimir MCP API (`/api/mimir/*`)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct MimirAttachRequest {
    #[serde(default = "default_mimir_view")]
    view: String,
    #[serde(default)]
    title: Option<String>,
}

fn default_mimir_view() -> String {
    "cleaned".to_string()
}

#[derive(Debug, Deserialize)]
struct MimirLiveAttachRequest {
    #[serde(default = "default_mimir_live_last_n")]
    last_n: u64,
}

fn default_mimir_live_last_n() -> u64 {
    80
}

#[derive(Debug, Deserialize)]
struct MimirSearchRequest {
    query: String,
    #[serde(default = "default_mimir_search_limit")]
    limit: u64,
}

fn default_mimir_search_limit() -> u64 {
    15
}

#[derive(Debug, Deserialize)]
struct MimirStartRecordingRequest {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    diarize_mic: bool,
}

#[derive(Debug, Deserialize)]
struct MimirSaveSummaryRequest {
    summary_markdown: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    template: Option<String>,
    #[serde(default)]
    action_items: Option<Vec<mimir_client::MimirActionItemInput>>,
}

#[derive(Debug, Deserialize)]
struct MimirRenameRequest {
    title: String,
}

async fn api_mimir_status() -> Result<Json<mimir_client::MimirStatus>, AppError> {
    Ok(Json(
        mimir_client::probe_status(mimir_client::shared_http_client()).await,
    ))
}

async fn api_mimir_sessions() -> Result<Json<serde_json::Value>, AppError> {
    let (transport, raw) = mimir_client::call_tool(
        mimir_client::shared_http_client(),
        "list_sessions",
        serde_json::json!({ "limit": 30 }),
    )
    .await
    .map_err(|e| AppError::bad_gateway(e.to_string()))?;

    let sessions: serde_json::Value =
        serde_json::from_str(&raw).unwrap_or_else(|_| serde_json::json!([]));
    Ok(Json(serde_json::json!({
        "transport": transport,
        "sessions": sessions,
    })))
}

async fn api_mimir_attach_session(
    State(state): State<Arc<RuntimeState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<MimirAttachRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let sid = id.trim();
    if sid.is_empty()
        || sid.len() > 80
        || !sid
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(AppError::bad_request("invalid Mimir session id"));
    }
    let view = match req.view.as_str() {
        "raw" | "diff" => req.view.as_str(),
        _ => "cleaned",
    };

    let (transport, raw) = mimir_client::call_tool(
        mimir_client::shared_http_client(),
        "get_transcript",
        serde_json::json!({
            "session_id": sid,
            "format": "markdown",
            "view": view,
        }),
    )
    .await
    .map_err(|e| AppError::bad_gateway(e.to_string()))?;

    let cleaned = mimir_client::strip_untrusted_wrapper(&raw);
    if cleaned.is_empty() || cleaned == "No transcription sessions found." {
        return Err(AppError::bad_request(
            "Mimir returned an empty transcript for this session",
        ));
    }

    let short_id = &sid[..sid.len().min(8)];
    let label = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|t| format!("Mimir: {t}.md"))
        .unwrap_or_else(|| format!("Mimir: session-{short_id}.md"));

    let doc = {
        let mut docs = state
            .session_docs
            .lock()
            .map_err(|_| AppError::internal("session docs mutex poisoned"))?;
        let existing_ids: Vec<String> = docs
            .list()
            .into_iter()
            .filter(|d| d.name == label)
            .map(|d| d.id)
            .collect();
        for old_id in existing_ids {
            docs.remove(&old_id);
        }
        docs.add_file(&label, cleaned.as_bytes())
            .map_err(|e| AppError::bad_request(e.to_string()))?
    };

    let preview: String = cleaned.chars().take(400).collect();
    Ok(Json(serde_json::json!({
        "transport": transport,
        "session_id": sid,
        "doc": doc,
        "transcript_chars": cleaned.len(),
        "preview": preview,
    })))
}

async fn api_mimir_attach_live(
    State(state): State<Arc<RuntimeState>>,
    Json(req): Json<MimirLiveAttachRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let last_n = req.last_n.clamp(5, 200);
    let (transport, raw) = mimir_client::call_tool(
        mimir_client::shared_http_client(),
        "get_live_transcript",
        serde_json::json!({ "last_n": last_n }),
    )
    .await
    .map_err(|e| AppError::bad_gateway(e.to_string()))?;

    let cleaned = mimir_client::strip_untrusted_wrapper(&raw);
    if cleaned.is_empty() || cleaned.starts_with("No active or recent") {
        return Err(AppError::bad_request(
            "No active or recent Mimir transcript utterances found yet",
        ));
    }

    let label = "Mimir: Live transcript.md";
    let doc = {
        let mut docs = state
            .session_docs
            .lock()
            .map_err(|_| AppError::internal("session docs mutex poisoned"))?;
        let existing_ids: Vec<String> = docs
            .list()
            .into_iter()
            .filter(|d| d.name == label)
            .map(|d| d.id)
            .collect();
        for old_id in existing_ids {
            docs.remove(&old_id);
        }
        docs.add_file(label, cleaned.as_bytes())
            .map_err(|e| AppError::bad_request(e.to_string()))?
    };

    Ok(Json(serde_json::json!({
        "transport": transport,
        "doc": doc,
        "transcript_chars": cleaned.len(),
    })))
}

async fn api_mimir_search(
    Json(req): Json<MimirSearchRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let query = req.query.trim();
    if query.is_empty() {
        return Err(AppError::bad_request("query cannot be empty"));
    }
    let limit = req.limit.clamp(1, 50);
    let (transport, raw) = mimir_client::call_tool(
        mimir_client::shared_http_client(),
        "search_transcripts",
        serde_json::json!({ "query": query, "limit": limit }),
    )
    .await
    .map_err(|e| AppError::bad_gateway(e.to_string()))?;

    let cleaned = mimir_client::strip_untrusted_wrapper(&raw);
    let hits: serde_json::Value =
        serde_json::from_str(&cleaned).unwrap_or_else(|_| serde_json::json!([]));
    Ok(Json(serde_json::json!({
        "transport": transport,
        "hits": hits,
    })))
}

async fn api_mimir_start_recording(
    Json(req): Json<MimirStartRecordingRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let mut args = serde_json::Map::new();
    if let Some(title) = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        args.insert("title".into(), serde_json::json!(title));
    }
    if req.diarize_mic {
        args.insert("diarize_mic".into(), serde_json::json!(true));
    }
    let (transport, raw) = mimir_client::call_tool(
        mimir_client::shared_http_client(),
        "start_session",
        serde_json::Value::Object(args),
    )
    .await
    .map_err(|e| AppError::bad_gateway(e.to_string()))?;

    Ok(Json(serde_json::json!({
        "transport": transport,
        "result": raw,
    })))
}

async fn api_mimir_stop_recording() -> Result<Json<serde_json::Value>, AppError> {
    let (transport, raw) = mimir_client::call_tool(
        mimir_client::shared_http_client(),
        "stop_session",
        serde_json::json!({}),
    )
    .await
    .map_err(|e| AppError::bad_gateway(e.to_string()))?;

    Ok(Json(serde_json::json!({
        "transport": transport,
        "result": raw,
    })))
}

async fn api_mimir_get_summary(
    AxumPath(id): AxumPath<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    let (transport, raw) = mimir_client::call_tool(
        mimir_client::shared_http_client(),
        "get_summary",
        serde_json::json!({ "session_id": id.trim() }),
    )
    .await
    .map_err(|e| AppError::bad_gateway(e.to_string()))?;

    Ok(Json(serde_json::json!({
        "transport": transport,
        "summary": raw,
    })))
}

async fn api_mimir_save_summary(
    AxumPath(id): AxumPath<String>,
    Json(req): Json<MimirSaveSummaryRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let summary = req.summary_markdown.trim();
    if summary.is_empty() {
        return Err(AppError::bad_request("summary_markdown cannot be empty"));
    }
    let mut args = serde_json::Map::new();
    args.insert("session_id".into(), serde_json::json!(id.trim()));
    args.insert("summary_markdown".into(), serde_json::json!(summary));
    if let Some(title) = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        args.insert("title".into(), serde_json::json!(title));
    }
    if let Some(template) = req
        .template
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        args.insert("template".into(), serde_json::json!(template));
    }
    if let Some(items) = req.action_items {
        let arr: Vec<serde_json::Value> = items
            .into_iter()
            .map(|i| {
                serde_json::json!({
                    "owner": i.owner,
                    "task": i.task,
                    "due_hint": i.due_hint,
                    "timestamp": i.timestamp,
                })
            })
            .collect();
        args.insert("action_items".into(), serde_json::Value::Array(arr));
    }

    let (transport, raw) = mimir_client::call_tool(
        mimir_client::shared_http_client(),
        "save_summary",
        serde_json::Value::Object(args),
    )
    .await
    .map_err(|e| AppError::bad_gateway(e.to_string()))?;

    Ok(Json(serde_json::json!({
        "transport": transport,
        "result": raw,
    })))
}

async fn api_mimir_rename_session(
    AxumPath(id): AxumPath<String>,
    Json(req): Json<MimirRenameRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let title = req.title.trim();
    if title.is_empty() {
        return Err(AppError::bad_request("title cannot be empty"));
    }
    let (transport, raw) = mimir_client::call_tool(
        mimir_client::shared_http_client(),
        "rename_session",
        serde_json::json!({ "session_id": id.trim(), "title": title }),
    )
    .await
    .map_err(|e| AppError::bad_gateway(e.to_string()))?;

    Ok(Json(serde_json::json!({
        "transport": transport,
        "result": raw,
    })))
}

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct AppError {
    status: StatusCode,
    message: String,
    /// When set, the body is rendered in OpenAI's `{"error":{"message",…}}`
    /// envelope instead of USBuddy's flat `{"error": "…"}`. Editor clients
    /// parse the former and will show a raw status code for anything else.
    openai_type: Option<&'static str>,
}

impl AppError {
    fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: msg.into(),
            openai_type: None,
        }
    }
    fn internal(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: msg.into(),
            openai_type: None,
        }
    }
    fn bad_gateway(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            message: msg.into(),
            openai_type: None,
        }
    }

    /// Marks this error for OpenAI-envelope rendering with an explicit type.
    fn with_openai_type(mut self, error_type: &'static str) -> Self {
        self.openai_type = Some(error_type);
        self
    }

    /// Re-labels an error raised by shared (non-bridge) code so it reaches an
    /// editor in the shape that editor understands. 4xx are the caller's
    /// fault, 5xx are ours.
    fn into_openai(self) -> Self {
        if self.openai_type.is_some() {
            return self;
        }
        let kind = if self.status.is_client_error() {
            "invalid_request_error"
        } else {
            "api_error"
        };
        self.with_openai_type(kind)
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let body = match self.openai_type {
            Some(error_type) => serde_json::json!({
                "error": { "message": self.message, "type": error_type }
            }),
            None => serde_json::json!({ "error": self.message }),
        };
        (self.status, Json(body)).into_response()
    }
}

// ---------------------------------------------------------------------------
// Browser open helper
// ---------------------------------------------------------------------------

fn open_browser_best_effort(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .status()
            .map(|_| ())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", url])
            .status()
            .map(|_| ())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .status()
            .map(|_| ())
    }
}

// ---------------------------------------------------------------------------
// API data types
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct RuntimeStatus {
    message: String,
    version: String,
    platform: usbuddy_core::platform::PlatformInfo,
    current: Option<usbuddy_core::layout::CurrentVersionPointer>,
    models: Vec<ModelEntry>,
    drop_in_models: Vec<DropInModel>,
    advisories: Vec<Advisory>,
    ram: usbuddy_core::ram::MemorySnapshot,
    ram_previews: Vec<RamDecision>,
    /// Parallel to `models` — Some(meta) when we could parse the GGUF
    /// header, None on parse failure (UI falls back to a conservative
    /// KV heuristic). All listed models are present on disk.
    catalog_arch_meta: Vec<Option<ArchMeta>>,
    llama_running: bool,
    llama_port: u16,
    idle_timeout_secs: u64,
    last_activity_epoch_secs: u64,
    drive_speed: DriveSpeedReport,
    gpu_backend: GpuBackend,
    vault_enabled: bool,
    vault_unlocked: bool,
    knowledge_pack_count: usize,
    active_model_vision: bool,
    kv_cache_type: KvCacheType,
    speculative_decoding: bool,
}

#[derive(Debug, Serialize)]
struct DiagnosticsResponse {
    drive_speed: DriveSpeedReport,
    gpu_backend: GpuBackend,
    gpu_backend_label: String,
}

#[derive(Debug, Serialize)]
struct VaultStatusResponse {
    enabled: bool,
    unlocked: bool,
}

#[derive(Debug, Serialize)]
struct VaultEnableResponse {
    enabled: bool,
    unlocked: bool,
    migrated_chats: usize,
}

#[derive(Debug, Deserialize)]
struct VaultPassphraseRequest {
    passphrase: String,
}

#[derive(Debug, Deserialize)]
struct SessionFileUpload {
    name: String,
    #[serde(default)]
    content_text: Option<String>,
    #[serde(default)]
    content_base64: Option<String>,
}

#[derive(Debug, Deserialize)]
struct KnowledgeSearchRequest {
    query: String,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct LaunchRequest {
    model_id: String,
    model_size_bytes: Option<u64>,
    context_tokens: Option<u32>,
}

#[derive(Debug, Serialize)]
struct LaunchResponse {
    launched: bool,
    model_id: String,
    llama_port: u16,
    ram_band: String,
}

/// State of the editor bridge, for the chat UI's settings panel.
#[derive(Debug, Serialize)]
struct BridgeInfo {
    enabled: bool,
    ha_enabled: bool,
    ctx_tokens: u32,
    /// What the user pastes into their editor's "base URL" field.
    base_url: String,
    /// `None` until the bridge has been enabled at least once — reading the
    /// panel must not mint a token.
    token: Option<String>,
    /// True when a legacy sealed `bridge-token` is on disk and the vault is locked.
    token_locked: bool,
    models: Vec<String>,
    min_ctx_tokens: u32,
}

#[derive(Debug, Serialize)]
struct OpenAiModel {
    id: String,
    object: &'static str,
    created: u64,
    owned_by: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    active: Option<bool>,
}

#[derive(Debug, Serialize)]
struct OpenAiModelList {
    object: &'static str,
    data: Vec<OpenAiModel>,
}

// ---------------------------------------------------------------------------
// Voice HTTP endpoints (Chat UI mic input + OpenAI-compatible audio bridge)
// ---------------------------------------------------------------------------

async fn api_voice_status(
    State(state): State<Arc<RuntimeState>>,
) -> Json<voice_runtime::VoiceStatusResponse> {
    let stt_up = state.wyoming_stt_running.load(Ordering::Relaxed);
    let tts_up = state.wyoming_tts_running.load(Ordering::Relaxed);
    Json(voice_runtime::build_voice_status(
        &state.layout,
        stt_up,
        tts_up,
    ))
}

async fn api_voice_update(
    State(state): State<Arc<RuntimeState>>,
    Json(req): Json<voice_runtime::UpdateVoicePrefsRequest>,
) -> Result<Json<voice_runtime::VoiceStatusResponse>, AppError> {
    let mut prefs = VoicePrefs::load(&state.layout);
    if let Some(stt) = req.active_stt_model {
        prefs.active_stt_model = if stt.trim().is_empty() {
            None
        } else {
            Some(stt.trim().to_string())
        };
    }
    if let Some(tts) = req.active_tts_model {
        prefs.active_tts_model = if tts.trim().is_empty() {
            None
        } else {
            Some(tts.trim().to_string())
        };
    }
    if let Some(sid) = req.tts_speaker_id {
        prefs.tts_speaker_id = sid;
    }
    if let Some(kw) = req.whistle_keywords {
        prefs.whistle_keywords = kw;
    }
    if let Some(fp) = req.needle_fast_path {
        prefs.needle_fast_path = fp;
    }
    if let Some(conf) = req.needle_min_confidence {
        prefs.needle_min_confidence = conf.clamp(0.0, 1.0);
    }
    if let Some(mode) = req.needle_reply_mode {
        prefs.needle_reply_mode = mode;
    }
    prefs
        .save(&state.layout)
        .map_err(|e| AppError::internal(format!("save voice prefs: {e}")))?;
    let stt_up = state.wyoming_stt_running.load(Ordering::Relaxed);
    let tts_up = state.wyoming_tts_running.load(Ordering::Relaxed);
    Ok(Json(voice_runtime::build_voice_status(
        &state.layout,
        stt_up,
        tts_up,
    )))
}

async fn api_voice_transcribe(
    State(state): State<Arc<RuntimeState>>,
    body: axum::body::Bytes,
) -> Result<Json<voice_runtime::TranscribeResponse>, AppError> {
    if body.is_empty() {
        return Err(AppError::bad_request("empty audio payload"));
    }
    let layout = state.layout.clone();
    let wav = body.to_vec();
    let res = tokio::task::spawn_blocking(move || {
        voice_runtime::transcribe_wav(&layout, None, &wav, &[])
    })
    .await
    .map_err(|e| AppError::internal(format!("stt worker failed: {e}")))?
    .map_err(AppError::bad_request)?;
    Ok(Json(res))
}

async fn api_voice_speak(
    State(state): State<Arc<RuntimeState>>,
    Json(req): Json<voice_runtime::SpeakRequest>,
) -> Result<Response, AppError> {
    let layout = state.layout.clone();
    let wav = tokio::task::spawn_blocking(move || {
        voice_runtime::synthesize_wav(&layout, req.model.as_deref(), &req.text, req.speaker_id)
    })
    .await
    .map_err(|e| AppError::internal(format!("tts worker failed: {e}")))?
    .map_err(AppError::bad_request)?;
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "audio/wav")
        .body(Body::from(wav))
        .map_err(|e| AppError::internal(format!("build wav response: {e}")))
}

async fn v1_audio_transcriptions(
    State(state): State<Arc<RuntimeState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<voice_runtime::TranscribeResponse>, AppError> {
    bridge_guard(&state, &headers)?;
    if body.is_empty() {
        return Err(AppError::bad_request("empty audio payload").into_openai());
    }
    let layout = state.layout.clone();
    let wav = body.to_vec();
    let res = tokio::task::spawn_blocking(move || {
        voice_runtime::transcribe_wav(&layout, None, &wav, &[])
    })
    .await
    .map_err(|e| AppError::internal(format!("stt worker failed: {e}")).into_openai())?
    .map_err(|e| AppError::bad_request(e).into_openai())?;
    Ok(Json(res))
}

async fn v1_audio_speech(
    State(state): State<Arc<RuntimeState>>,
    headers: HeaderMap,
    Json(req): Json<voice_runtime::OpenAiSpeechRequest>,
) -> Result<Response, AppError> {
    bridge_guard(&state, &headers)?;
    let layout = state.layout.clone();
    let model = req.voice.or(req.model);
    let wav = tokio::task::spawn_blocking(move || {
        voice_runtime::synthesize_wav(&layout, model.as_deref(), &req.input, None)
    })
    .await
    .map_err(|e| AppError::internal(format!("tts worker failed: {e}")).into_openai())?
    .map_err(|e| AppError::bad_request(e).into_openai())?;
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "audio/wav")
        .body(Body::from(wav))
        .map_err(|e| AppError::internal(format!("build wav response: {e}")).into_openai())
}

// ---------------------------------------------------------------------------
// Needle 3 Hybrid Fast-Path + System-1 Decision Proxy (Laya / Liquid d1-omni)
// ---------------------------------------------------------------------------

async fn maybe_handle_with_needle3(
    state: &Arc<RuntimeState>,
    req_json: &serde_json::Value,
    voice_prefs: &VoicePrefs,
    is_explicit_needle: bool,
    stream: bool,
) -> Result<Option<Response>, AppError> {
    if !is_explicit_needle && !voice_prefs.needle_fast_path {
        return Ok(None);
    }
    if !voice_runtime::is_needle3_installed(&state.layout) {
        if is_explicit_needle {
            return Err(AppError::bad_request(
                "needle3 is not installed on this drive (install Cactus engine + needle3 in Voice setup)",
            ));
        }
        return Ok(None);
    }

    let messages = req_json
        .get("messages")
        .and_then(|m| m.as_array())
        .cloned()
        .unwrap_or_default();
    let Some(last) = messages.last() else {
        return Ok(None);
    };
    let last_role = last.get("role").and_then(|r| r.as_str()).unwrap_or("");
    let model_label = req_json
        .get("model")
        .and_then(|m| m.as_str())
        .unwrap_or("needle3");

    // Turn 2: Home Assistant sent tool execution result(s) back.
    if last_role == "tool" {
        let should_fast_confirm =
            is_explicit_needle || voice_prefs.needle_reply_mode == NeedleReplyMode::FastConfirm;
        if !should_fast_confirm {
            // `ChatLlm` mode: let the request continue into llama-server so
            // the chat model turns the tool result into a natural spoken reply.
            return Ok(None);
        }
        let tool_outputs: Vec<String> = messages
            .iter()
            .rev()
            .take_while(|m| m.get("role").and_then(|r| r.as_str()) == Some("tool"))
            .filter_map(|m| m.get("content").and_then(|c| c.as_str()).map(String::from))
            .collect();
        let reply = cactus_ffi::format_fast_tool_confirmation(&tool_outputs);
        return Ok(Some(build_ollama_chat_reply(
            model_label,
            &reply,
            None,
            stream,
        )?));
    }

    // Turn 1: user utterance with tool definitions.
    let tools = req_json
        .get("tools")
        .and_then(|t| t.as_array())
        .cloned()
        .unwrap_or_default();
    if last_role != "user" || tools.is_empty() {
        if is_explicit_needle {
            return Ok(Some(build_ollama_chat_reply(
                "needle3",
                "Needle 3 is a smart-home tool router and requires tool schemas.",
                None,
                stream,
            )?));
        }
        return Ok(None);
    }

    let system_prompt: String = messages
        .iter()
        .filter(|m| m.get("role").and_then(|r| r.as_str()) == Some("system"))
        .filter_map(|m| m.get("content").and_then(|c| c.as_str()))
        .collect::<Vec<_>>()
        .join("\n");
    let user_input = last
        .get("content")
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_string();
    if user_input.trim().is_empty() {
        return Ok(None);
    }

    let needle_start = std::time::Instant::now();
    let layout = state.layout.clone();
    let needle_res = tokio::task::spawn_blocking(move || {
        voice_runtime::try_needle3_route(&layout, &system_prompt, &tools, &user_input)
    })
    .await
    .map_err(|e| AppError::internal(format!("needle3 worker panicked: {e}")))?;

    let Some(decision_res) = needle_res else {
        return Ok(None);
    };
    let decision = match decision_res {
        Ok(d) => d,
        Err(e) => {
            if is_explicit_needle {
                return Err(AppError::internal(e));
            }
            eprintln!("USBuddy: needle3 fast-path skipped ({e}); falling back to llama-server");
            return Ok(None);
        }
    };

    let elapsed_ms = needle_start.elapsed().as_millis();
    let meets_conf = is_explicit_needle || decision.confidence >= voice_prefs.needle_min_confidence;
    if !decision.function_calls.is_empty() && meets_conf {
        let names: Vec<&str> = decision
            .function_calls
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        eprintln!(
            "USBuddy: needle3 routed -> [{}] (conf={:.2}, {}ms)",
            names.join(", "),
            decision.confidence,
            elapsed_ms
        );
        let tool_calls: Vec<serde_json::Value> = decision
            .function_calls
            .into_iter()
            .map(|c| {
                serde_json::json!({
                    "function": {
                        "name": c.name,
                        "arguments": c.arguments,
                    }
                })
            })
            .collect();
        return Ok(Some(build_ollama_chat_reply(
            model_label,
            "",
            Some(tool_calls),
            stream,
        )?));
    }

    if is_explicit_needle {
        return Ok(Some(build_ollama_chat_reply(
            "needle3",
            "I didn't find a matching smart-home action for that request.",
            None,
            stream,
        )?));
    }
    eprintln!(
        "USBuddy: needle3 no-call/low-conf (calls={}, conf={:.2}, min={:.2}, {}ms); falling back to llama-server",
        decision.function_calls.len(),
        decision.confidence,
        voice_prefs.needle_min_confidence,
        elapsed_ms
    );
    // Low confidence or off-topic refusal -> escalate seamlessly to llama-server!
    Ok(None)
}

fn build_ollama_chat_reply(
    model: &str,
    content: &str,
    tool_calls: Option<Vec<serde_json::Value>>,
    stream: bool,
) -> Result<Response, AppError> {
    let mut msg = serde_json::json!({
        "role": "assistant",
        "content": content,
    });
    if let Some(calls) = tool_calls {
        msg["tool_calls"] = serde_json::Value::Array(calls);
    }
    let payload = serde_json::json!({
        "model": model,
        "created_at": "2026-01-01T00:00:00Z",
        "message": msg,
        "done": true,
        "done_reason": "stop",
    });
    if stream {
        let mut line = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
        line.push('\n');
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/x-ndjson")
            .body(Body::from(line))
            .map_err(|e| AppError::internal(format!("build ndjson reply: {e}")))
    } else {
        Ok(Json(payload).into_response())
    }
}

/// Home Assistant / local app System-1 Decision endpoint (`POST /api/systemone`),
/// backed by `llama-server`'s native `/v1/systemone` for Laya and Liquid d1-omni.
async fn api_systemone(
    State(state): State<Arc<RuntimeState>>,
    body: Body,
) -> Result<Response, AppError> {
    let prefs = ha_guard(&state)?;
    proxy_systemone(&state, body, prefs.bridge_ctx_tokens, false).await
}

/// Authenticated bridge System-1 Decision endpoint (`POST /v1/systemone`).
async fn v1_systemone(
    State(state): State<Arc<RuntimeState>>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, AppError> {
    let prefs = bridge_guard(&state, &headers)?;
    proxy_systemone(&state, body, prefs.bridge_ctx_tokens, true).await
}

async fn proxy_systemone(
    state: &Arc<RuntimeState>,
    body: Body,
    ctx_tokens: u32,
    openai_errors: bool,
) -> Result<Response, AppError> {
    touch_activity(state);
    let body_bytes = axum::body::to_bytes(body, BRIDGE_BODY_LIMIT_BYTES)
        .await
        .map_err(|e| {
            let err = AppError::bad_request(format!("request body too large or unreadable: {e}"));
            if openai_errors {
                err.into_openai()
            } else {
                err
            }
        })?;
    let req_json: serde_json::Value = serde_json::from_slice(&body_bytes).map_err(|e| {
        let err = AppError::bad_request(format!("invalid JSON body: {e}"));
        if openai_errors {
            err.into_openai()
        } else {
            err
        }
    })?;

    // If caller didn't name a model, automatically pick the first installed
    // System-1 model (Laya / Liquid d1-omni) on the stick!
    let explicit_model = req_json
        .get("model")
        .and_then(|m| m.as_str())
        .map(str::to_string);
    let preferred_systemone = explicit_model.or_else(|| {
        present_catalog_models(state)
            .into_iter()
            .find(|m| m.capabilities.iter().any(|c| c == "systemone"))
            .map(|m| m.id)
    });

    ensure_bridge_model(state, preferred_systemone.as_deref(), ctx_tokens)
        .await
        .map_err(|e| if openai_errors { e.into_openai() } else { e })?;
    touch_activity(state);

    let client = reqwest::Client::new();
    let upstream = format!("http://127.0.0.1:{}/v1/systemone", state.llama_port);
    let resp = client
        .post(&upstream)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body_bytes.to_vec())
        .send()
        .await
        .map_err(|e| {
            let err = AppError::bad_gateway(format!("llama-server unreachable: {e}"));
            if openai_errors {
                err.into_openai()
            } else {
                err
            }
        })?;

    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let bytes = resp.bytes().await.unwrap_or_default();
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(bytes))
        .map_err(|e| AppError::internal(format!("build systemone response: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_browser_clients_pass_the_origin_guard() {
        // Editors, extension hosts, and curl send no Origin at all.
        assert!(origin_allowed(None, 8765));
    }

    #[test]
    fn own_origin_is_allowed_either_spelling() {
        assert!(origin_allowed(Some("http://127.0.0.1:8765"), 8765));
        assert!(origin_allowed(Some("http://localhost:8765"), 8765));
        assert!(origin_allowed(Some("http://[::1]:8765"), 8765));
    }

    #[test]
    fn foreign_origins_are_rejected() {
        assert!(!origin_allowed(Some("https://evil.example"), 8765));
        assert!(!origin_allowed(Some("null"), 8765));
        // Right host, wrong port — another local service, not us.
        assert!(!origin_allowed(Some("http://127.0.0.1:3000"), 8765));
        // https:// to our own port is still not an origin we serve.
        assert!(!origin_allowed(Some("https://127.0.0.1:8765"), 8765));
        // Prefix tricks must not match.
        assert!(!origin_allowed(
            Some("http://127.0.0.1:8765.evil.com"),
            8765
        ));
    }

    #[test]
    fn extension_origins_are_validated_strictly() {
        assert!(extension_origin_allowed(Some(
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop"
        )));
        assert!(extension_origin_allowed(Some(
            "moz-extension://12345678-1234-4321-8765-123456789abc"
        )));
        assert!(!extension_origin_allowed(Some("https://evil.example")));
        assert!(!extension_origin_allowed(Some("chrome-extension://")));
        assert!(!extension_origin_allowed(Some(
            "chrome-extension://abc/path"
        )));
        // Extension origins must NOT pass the general /api/* origin_allowed check.
        assert!(!origin_allowed(
            Some("chrome-extension://abcdefghijklmnopabcdefghijklmnop"),
            8765
        ));
    }

    #[test]
    fn errors_render_in_the_shape_the_caller_expects() {
        // Flat shape for the chat UI.
        let plain = AppError::bad_request("nope");
        assert!(plain.openai_type.is_none());

        // OpenAI envelope for editor clients, with severity-appropriate type.
        assert_eq!(
            AppError::bad_request("nope").into_openai().openai_type,
            Some("invalid_request_error")
        );
        assert_eq!(
            AppError::internal("boom").into_openai().openai_type,
            Some("api_error")
        );
        // An explicit label is never overwritten.
        assert_eq!(
            AppError::internal("boom")
                .with_openai_type("invalid_request_error")
                .into_openai()
                .openai_type,
            Some("invalid_request_error")
        );
    }

    #[tokio::test]
    async fn ollama_endpoints_return_valid_schema_and_skip_mmproj() {
        let dir = tempfile::tempdir().unwrap();
        let layout = DriveLayout::new(dir.path());
        layout.initialize_structure("0.1.8").unwrap();
        std::fs::write(layout.models_dir().join("tiny-model.gguf"), b"not-gguf").unwrap();
        std::fs::write(layout.models_dir().join("mmproj-vision.gguf"), b"not-gguf").unwrap();

        let mut state = load_state(dir.path().to_path_buf(), 0, 8765).unwrap();
        state.ha_override = true;
        let state = Arc::new(state);

        let Json(ver) = ollama_version(State(state.clone())).await.unwrap();
        assert!(ver["version"].as_str().unwrap().ends_with("-usbuddy"));

        let Json(tags) = ollama_tags(State(state.clone())).await.unwrap();
        let models = tags["models"].as_array().unwrap();
        assert_eq!(models.len(), 1, "mmproj sidecar must not be advertised");
        assert_eq!(models[0]["name"], "tiny-model");
        assert_eq!(models[0]["model"], "tiny-model");
        assert_eq!(models[0]["details"]["parent_model"], "");
        assert_eq!(models[0]["details"]["format"], "gguf");

        let Json(ps) = ollama_ps(State(state.clone())).await.unwrap();
        assert_eq!(ps["models"].as_array().unwrap().len(), 0);

        let Json(show) = ollama_show(
            State(state.clone()),
            Json(serde_json::json!({ "name": "tiny-model" })),
        )
        .await
        .unwrap();
        assert_eq!(show["details"]["parent_model"], "");
        assert!(
            show["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c == "tools")
        );
    }

    #[tokio::test]
    async fn ipv6_companion_binds_alongside_ipv4_without_conflict() {
        let v4 = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .unwrap();
        let port = v4.local_addr().unwrap().port();
        // On IPv6-capable hosts this binds [::1]:port with IPV6_V6ONLY=true
        // right alongside 127.0.0.1:port without EADDRINUSE.
        if let Some(v6) = bind_ipv6_companion(IpAddr::V4(Ipv4Addr::LOCALHOST), port) {
            assert_eq!(v6.local_addr().unwrap().port(), port);
            assert!(v6.local_addr().unwrap().ip().is_ipv6());
        }
    }
}
