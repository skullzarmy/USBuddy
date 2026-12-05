//! `usbuddy-installer-gui` — an eframe/egui shell over `usbuddy-core`.
//!
//! Designed as a three-step flow:
//!   1. Pick a drive (native folder picker).
//!   2. Refresh / load the catalog (with bundled fallback so it works offline).
//!   3. Browse the model list, click Download on a row.
//!
//! Long-running operations (downloads, network catalog fetch) run on a worker
//! thread and stream log lines back via an mpsc channel.

mod ui_kit;
mod views;
mod wizard;

use crate::wizard::{UiMode, WizardRecipe, WizardStep};

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Instant,
};

use clap::Parser;
use eframe::egui;
use semver::Version;
use usbuddy_core::{
    catalog::{Catalog, ModelEntry, load_catalog},
    compiled_version,
    diag::{MAX_DOWNLOAD_CONCURRENCY, StorageProfile, is_storage_mounted, probe_storage_profile},
    download::{
        DownloadControl, DownloadProgress, download_verified_with_progress,
        download_verified_with_progress_controlled,
    },
    eject::spawn_detached_eject,
    engine::{
        AssetProgress, DEFAULT_LLAMA_TAG, DEFAULT_RUNTIME_RELEASE_BASE, EngineSelection,
        EngineStatus, EngineTarget, install_engines_with_asset_progress,
        install_runtimes_from_release_with_asset_progress, report_status as engine_report_status,
    },
    layout::DriveLayout,
    license::{LicensePrefs, LicenseScope},
    platform::detect_platform,
    ram::{
        FitBand, MemorySnapshot, RamDecision, RamEstimateInput, assess_fit, detect_memory,
        estimate_kv_bytes_per_token_from_size,
    },
    voice::{DriveProfile, DriveProfileConfig, VoicePrefs, VoiceRole},
};

const DEFAULT_CATALOG_URL: &str =
    "https://github.com/skullzarmy/USBuddy/releases/latest/download/official.catalog.json";

/// Catalog bundled into the binary at build time. Used as a fallback when
/// the release URL 404s (which it does until a maintainer cuts a release)
/// or there's no network. The user can still browse + download models from
/// this exact snapshot.
const BUNDLED_CATALOG: &str = include_str!("../../../fixtures/catalog/official.catalog.json");

#[derive(Debug, Parser)]
#[command(
    name = "usbuddy-installer-gui",
    version = compiled_version(),
    about = "USBuddy installer GUI (eframe/egui)"
)]
struct Cli {
    /// Path to act as the USB drive root. May be supplied later via the UI.
    #[arg(long)]
    drive: Option<PathBuf>,
    /// Internal visual-verification hook: render each page, save PNGs to this
    /// directory, and exit cleanly.
    #[arg(long, hide = true)]
    debug_screenshots: Option<PathBuf>,
}

enum Job {
    Log(String),
    CatalogLoaded(Box<Catalog>, &'static str),
    EngineStatus(Vec<EngineStatus>),
}

// --------------------------------------------------------------------
// Download queue
// --------------------------------------------------------------------

/// Status of one item in the model-download queue.
#[derive(Debug, Clone, PartialEq, Eq)]
enum QueueStatus {
    Pending,
    Running,
    Done,
    Canceled,
    Failed(String),
}

/// One model queued for download. The queue is shared between the UI thread
/// (which reads it every frame to render bars) and the worker thread (which
/// mutates `status` / `bytes_done` / `started` / `finished` as it works
/// through items). All access goes through the parent `Mutex`, except the
/// `cancel` flag which the download loop polls lock-free.
#[derive(Debug, Clone)]
struct QueueItem {
    id: u64,
    label: String,
    file_name: String,
    url: String,
    expected_sha256: String,
    dest: PathBuf,
    bytes_total: Option<u64>,
    bytes_done: u64,
    status: QueueStatus,
    started: Option<Instant>,
    finished: Option<Instant>,
    cancel: Arc<AtomicBool>,
}

impl QueueItem {
    fn percent(&self) -> Option<f32> {
        match self.bytes_total {
            Some(total) if total > 0 => {
                Some((self.bytes_done as f32 / total as f32).clamp(0.0, 1.0))
            }
            _ => None,
        }
    }

    /// Bytes per second since the download started; `None` until enough time
    /// has elapsed to compute a meaningful rate.
    fn bytes_per_sec(&self) -> Option<f64> {
        let started = self.started?;
        let elapsed = started.elapsed().as_secs_f64();
        if elapsed < 0.25 {
            return None;
        }
        Some(self.bytes_done as f64 / elapsed)
    }

    fn eta_seconds(&self) -> Option<f64> {
        let total = self.bytes_total?;
        let rate = self.bytes_per_sec()?;
        if rate < 1.0 {
            return None;
        }
        let remaining = total.saturating_sub(self.bytes_done);
        Some(remaining as f64 / rate)
    }
}

/// Shared queue state. A pool of `MAX_DOWNLOAD_CONCURRENCY` workers waits on
/// `cv` for new items; at most `max_concurrent` items run simultaneously
/// (automatically tuned to the target drive's measured write capability and
/// host RAM/CPU, or manually overridden in Settings).
struct QueueState {
    items: Mutex<VecDeque<QueueItem>>,
    cv: Condvar,
    shutdown: Mutex<bool>,
    max_concurrent: AtomicUsize,
}

impl QueueState {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            items: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            shutdown: Mutex::new(false),
            max_concurrent: AtomicUsize::new(1),
        })
    }

    fn max_concurrent(&self) -> usize {
        self.max_concurrent
            .load(Ordering::Relaxed)
            .clamp(1, MAX_DOWNLOAD_CONCURRENCY)
    }

    fn set_max_concurrent(&self, n: usize) {
        self.max_concurrent
            .store(n.clamp(1, MAX_DOWNLOAD_CONCURRENCY), Ordering::Relaxed);
        self.cv.notify_all();
    }

    fn snapshot(&self) -> Vec<QueueItem> {
        self.items.lock().unwrap().iter().cloned().collect()
    }

    /// True while any item is pending or downloading — the UI must keep
    /// repainting to show progress even without user input.
    fn has_active_work(&self) -> bool {
        self.items
            .lock()
            .unwrap()
            .iter()
            .any(|i| matches!(i.status, QueueStatus::Pending | QueueStatus::Running))
    }

    fn push(&self, item: QueueItem) {
        self.items.lock().unwrap().push_back(item);
        self.cv.notify_all();
    }

    fn remove_pending(&self, id: u64) -> bool {
        let mut items = self.items.lock().unwrap();
        if let Some(pos) = items
            .iter()
            .position(|i| i.id == id && matches!(i.status, QueueStatus::Pending))
        {
            items.remove(pos);
            true
        } else {
            false
        }
    }

    /// Ask a running item's download loop to abort at the next chunk.
    fn request_cancel(&self, id: u64) {
        let items = self.items.lock().unwrap();
        if let Some(it) = items
            .iter()
            .find(|i| i.id == id && matches!(i.status, QueueStatus::Running))
        {
            it.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Immediately cancels every `Pending` and `Running` item (used when the
    /// target USB drive is unmounted or physically pulled mid-download).
    fn cancel_all_active(&self) -> usize {
        let count = {
            let mut items = self.items.lock().unwrap();
            let mut n = 0usize;
            for it in items.iter_mut() {
                match it.status {
                    QueueStatus::Pending => {
                        it.status = QueueStatus::Canceled;
                        it.finished = Some(Instant::now());
                        n += 1;
                    }
                    QueueStatus::Running => {
                        it.cancel.store(true, Ordering::Relaxed);
                        n += 1;
                    }
                    _ => {}
                }
            }
            n
        };
        if count > 0 {
            self.cv.notify_all();
        }
        count
    }

    fn clear_finished(&self) {
        self.items.lock().unwrap().retain(|i| {
            !matches!(
                i.status,
                QueueStatus::Done | QueueStatus::Failed(_) | QueueStatus::Canceled
            )
        });
    }

    /// Take the next `Pending` item if fewer than `max_concurrent` items are
    /// already running, marking it `Running` and stamping `started`. Returns
    /// `None` when the queue has no work or concurrency is saturated.
    fn take_next(&self) -> Option<QueueItem> {
        let mut items = self.items.lock().unwrap();
        let limit = self.max_concurrent();
        let running = items
            .iter()
            .filter(|i| matches!(i.status, QueueStatus::Running))
            .count();
        if running >= limit {
            return None;
        }
        let pos = items
            .iter()
            .position(|i| matches!(i.status, QueueStatus::Pending))?;
        let item = items.get_mut(pos)?;
        item.status = QueueStatus::Running;
        item.started = Some(Instant::now());
        Some(item.clone())
    }

    fn update_progress(&self, id: u64, bytes_done: u64, bytes_total: Option<u64>) {
        let mut items = self.items.lock().unwrap();
        if let Some(it) = items.iter_mut().find(|i| i.id == id) {
            it.bytes_done = bytes_done;
            if bytes_total.is_some() {
                it.bytes_total = bytes_total;
            }
        }
    }

    fn finish(&self, id: u64, result: std::result::Result<(), String>) {
        {
            let mut items = self.items.lock().unwrap();
            if let Some(it) = items.iter_mut().find(|i| i.id == id) {
                it.finished = Some(Instant::now());
                it.status = match result {
                    Ok(()) => {
                        if let Some(total) = it.bytes_total {
                            it.bytes_done = total;
                        }
                        QueueStatus::Done
                    }
                    Err(e) => QueueStatus::Failed(e),
                };
            }
        }
        self.cv.notify_all();
    }

    fn set_canceled(&self, id: u64) {
        {
            let mut items = self.items.lock().unwrap();
            if let Some(it) = items.iter_mut().find(|i| i.id == id) {
                it.finished = Some(Instant::now());
                it.status = QueueStatus::Canceled;
            }
        }
        self.cv.notify_all();
    }
}

/// Worker thread body: pulls queued downloads up to `state.max_concurrent()`,
/// sleeps on the condvar when idle or saturated, and exits on `shutdown`.
fn queue_worker(state: Arc<QueueState>, log_tx: mpsc::Sender<Job>) {
    loop {
        if *state.shutdown.lock().unwrap() {
            return;
        }
        let next = state.take_next();
        let Some(item) = next else {
            // Wait for new work or shutdown.
            let items = state.items.lock().unwrap();
            let _guard = state
                .cv
                .wait_timeout(items, std::time::Duration::from_millis(500))
                .unwrap();
            continue;
        };
        let _ = log_tx.send(Job::Log(format!("⏬ start: {}", item.label)));
        let state_for_cb = state.clone();
        let id = item.id;
        let cancel = item.cancel.clone();
        let result = download_verified_with_progress_controlled(
            &item.url,
            &item.dest,
            Some(&item.expected_sha256),
            move |DownloadProgress {
                      bytes_done,
                      bytes_total,
                  }| {
                state_for_cb.update_progress(id, bytes_done, bytes_total);
            },
            move || {
                if cancel.load(Ordering::Relaxed) {
                    DownloadControl::Cancel
                } else {
                    DownloadControl::Continue
                }
            },
        );
        match result {
            Ok(sha) => {
                state.finish(item.id, Ok(()));
                let _ = log_tx.send(Job::Log(format!("✓ {} (sha256={sha})", item.label)));
            }
            Err(usbuddy_core::error::UsbBuddyError::Canceled) => {
                state.set_canceled(item.id);
                let _ = log_tx.send(Job::Log(format!("✕ canceled: {}", item.label)));
            }
            Err(e) => {
                let msg = e.to_string();
                state.finish(item.id, Err(msg.clone()));
                let _ = log_tx.send(Job::Log(format!("[error] {}: {msg}", item.label)));
            }
        }
    }
}

// --------------------------------------------------------------------
// Engine install progress (single multi-asset job)
// --------------------------------------------------------------------

/// Snapshot of an in-flight engine/runtime install, rendered as a
/// determinate progress bar on the Setup page.
#[derive(Debug, Clone, Default)]
struct EngineJobProgress {
    /// Human-readable job description (e.g. "Installing engines for ALL platforms").
    label: String,
    /// Current asset name (e.g. "llama-b9570-bin-macos-arm64.tar.gz") or
    /// empty when no asset has reported progress yet.
    current_asset: String,
    /// 1-based index of the current asset.
    asset_idx: usize,
    /// Total assets in this job.
    asset_total: usize,
    bytes_done: u64,
    bytes_total: Option<u64>,
}

impl EngineJobProgress {
    fn percent(&self) -> Option<f32> {
        match self.bytes_total {
            Some(total) if total > 0 => {
                Some((self.bytes_done as f32 / total as f32).clamp(0.0, 1.0))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CatalogSource {
    None,
    Drive,
    Bundled,
    Network,
}

impl CatalogSource {
    fn label(self) -> &'static str {
        match self {
            Self::None => "no catalog loaded",
            Self::Drive => "loaded from drive",
            Self::Bundled => "bundled snapshot",
            Self::Network => "fresh from network",
        }
    }
}

#[derive(Default)]
struct Readiness {
    drive_ok: bool,
    engine_ok: bool,
    runtime_ok: bool,
    models_ok: bool,
    model_count: usize,
    missing: Vec<String>,
    drive_root: Option<PathBuf>,
}

/// Top-level navigation page. The whole UI is one page at a time,
/// ordered as wizard steps: Setup → Models → Launch. Later steps stay
/// locked until their prerequisites are met.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,   // step 4: launch + readiness summary
    Setup,  // step 1: drive picker + installation mode + engine provisioning
    Models, // step 2: catalog + downloads
    Voice,  // step 3: local STT & TTS voice engines + models
    Settings,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Setup => "Setup",
            Self::Models => "Models",
            Self::Voice => "Voice",
            Self::Home => "Launch",
            Self::Settings => "Settings",
        }
    }

    fn nav_subtitle(self) -> &'static str {
        match self {
            Self::Setup => "Drive, mode & engine",
            Self::Models => "Download AI models",
            Self::Voice => "Optional · speech",
            Self::Home => "Eject & use stick",
            Self::Settings => "Concurrency & prefs",
        }
    }

    fn step_number(self) -> Option<&'static str> {
        match self {
            Self::Setup => Some("1"),
            Self::Models => Some("2"),
            Self::Voice => Some("3"),
            Self::Home => Some("4"),
            Self::Settings => None,
        }
    }
}

fn preview_model_fit(model: &ModelEntry, mem: MemorySnapshot) -> RamDecision {
    let total_size = model.size_bytes + model.mmproj.as_ref().map_or(0, |mp| mp.size_bytes);
    assess_fit(
        mem,
        RamEstimateInput {
            model_bytes: total_size,
            context_tokens: 4_096,
            kv_bytes_per_token: estimate_kv_bytes_per_token_from_size(total_size),
            runtime_overhead_bytes: 512 * 1024 * 1024,
        },
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ModelCategoryFilter {
    All,
    FitsTarget,
    Chat,
    Coding,
    Vision,
    Moe,
    Uncensored,
    SystemOne,
}

impl ModelCategoryFilter {
    const ALL: [Self; 8] = [
        Self::All,
        Self::FitsTarget,
        Self::Chat,
        Self::Coding,
        Self::Vision,
        Self::Moe,
        Self::Uncensored,
        Self::SystemOne,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::FitsTarget => "Fits target",
            Self::Chat => "Chat",
            Self::Coding => "Coding",
            Self::Vision => "Vision",
            Self::Moe => "MoE",
            Self::Uncensored => "Uncensored",
            Self::SystemOne => "System-1",
        }
    }

    fn matches(self, m: &ModelEntry, target_mem: MemorySnapshot) -> bool {
        match self {
            Self::All => true,
            Self::FitsTarget => preview_model_fit(m, target_mem).band != FitBand::Red,
            Self::Chat => {
                m.profile == "aligned" && !m.capabilities.iter().any(|c| c == "systemone")
            }
            Self::Coding => m.profile == "code" || m.capabilities.iter().any(|c| c == "code"),
            Self::Vision => m.mmproj.is_some() || m.capabilities.iter().any(|c| c == "vision"),
            Self::Moe => m.id.contains("a2b") || m.id.contains("a3b") || m.id.contains("a4b"),
            Self::Uncensored => m.profile == "uncensored" || m.profile == "minimally-aligned",
            Self::SystemOne => m.capabilities.iter().any(|c| c == "systemone"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RamPreviewTarget {
    ThisHost,
    LinuxGpu16Gb,
    Pi5_8Gb,
}

impl RamPreviewTarget {
    const ALL: [Self; 3] = [Self::ThisHost, Self::LinuxGpu16Gb, Self::Pi5_8Gb];

    fn label(self) -> &'static str {
        match self {
            Self::ThisHost => "This Host",
            Self::LinuxGpu16Gb => "Linux / GPU LAN Host (16 GB+)",
            Self::Pi5_8Gb => "Raspberry Pi 5 (8 GB)",
        }
    }

    fn effective_memory(self, host: MemorySnapshot) -> MemorySnapshot {
        const GIB: u64 = 1_073_741_824;
        match self {
            Self::ThisHost => host,
            // Dedicated Ubuntu/Linux LAN server (16 GB RAM, GPU recommended).
            Self::LinuxGpu16Gb => MemorySnapshot {
                total_bytes: 16 * GIB,
                available_bytes: 12 * GIB,
            },
            // 8 GB Pi 5 running HAOS (~1.3 GB OS/HA leaves ~6.7 GB free).
            Self::Pi5_8Gb => MemorySnapshot {
                total_bytes: 8 * GIB,
                available_bytes: (6.7 * GIB as f64) as u64,
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VoiceTargetChoice {
    Single(EngineTarget),
    AllPlatforms,
}

impl VoiceTargetChoice {
    fn resolve(self) -> Vec<EngineTarget> {
        match self {
            Self::Single(t) => vec![t],
            Self::AllPlatforms => EngineTarget::ALL.to_vec(),
        }
    }

    fn status_target(self) -> EngineTarget {
        match self {
            Self::Single(t) => t,
            Self::AllPlatforms => EngineTarget::current_host().unwrap_or(EngineTarget::LINUX_ARM64),
        }
    }

    fn label(self) -> String {
        match self {
            Self::Single(EngineTarget::LINUX_ARM64) => "linux-arm64 (Raspberry Pi)".into(),
            Self::Single(t) => t.dir_name(),
            Self::AllPlatforms => "ALL 6 platforms".into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VoiceRoleFilter {
    All,
    Stt,
    ToolRouter,
    Tts,
}

impl VoiceRoleFilter {
    const ALL: [Self; 4] = [Self::All, Self::Stt, Self::ToolRouter, Self::Tts];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Stt => "Speech-to-Text (STT)",
            Self::ToolRouter => "Tool Router (Needle 3)",
            Self::Tts => "Text-to-Speech (TTS)",
        }
    }

    fn matches(self, role: VoiceRole) -> bool {
        match self {
            Self::All => true,
            Self::Stt => role == VoiceRole::Stt,
            Self::ToolRouter => role == VoiceRole::ToolRouter,
            Self::Tts => role == VoiceRole::Tts,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConcurrencyMode {
    Auto,
    Manual(usize),
}

struct App {
    // Inputs
    drive: String,
    init_version: String,
    catalog_url: String,
    license_scope: LicenseScope,
    concurrency_mode: ConcurrencyMode,

    // State
    layout_cache: Option<DriveLayout>,
    drive_present: bool,
    drive_was_connected: bool,
    drive_ejected_by_user: bool,
    expected_mount_point: Option<PathBuf>,
    expected_removable: bool,
    last_drive_check: Instant,
    storage_profile: Option<StorageProfile>,
    probed_drive_root: Option<PathBuf>,
    storage_probe_rx: Option<mpsc::Receiver<(PathBuf, StorageProfile)>>,
    catalog: Option<Catalog>,
    catalog_source: CatalogSource,
    engines: Vec<EngineStatus>,
    memory: MemorySnapshot,
    current_page: Page,
    ui_mode: UiMode,
    wizard_step: WizardStep,
    wizard_recipe: WizardRecipe,
    log_open: bool,
    selected_preset_id: Option<String>,
    // Optional headless-style visual capture stepper (`--debug-screenshots`).
    screenshot_dir: Option<PathBuf>,
    screenshot_step: usize,
    screenshot_wait: u8,
    screenshot_pending: bool,

    // Log + worker
    output: Vec<String>,
    job_rx: Option<mpsc::Receiver<Job>>,
    job_running: bool,

    // Long-lived download queue (model downloads). Workers stream progress
    // into `queue`; engine/runtime install reports its own determinate
    // progress via `engine_progress`. Both are read each frame to render.
    queue: Arc<QueueState>,
    queue_log_rx: Option<mpsc::Receiver<Job>>,
    next_queue_id: u64,
    engine_progress: Arc<Mutex<Option<EngineJobProgress>>>,

    // Decoded once at startup, used to render the mascot in the header.
    mascot: Option<egui::TextureHandle>,
    // Setup mode (`ChatOnTheGo`, `HomeAssistant`, `MimirMeetings`, `AllInOne`).
    drive_profile: DriveProfile,
    // Models page filters & RAM preview target.
    model_category: ModelCategoryFilter,
    model_search: String,
    ram_preview: RamPreviewTarget,
    // Voice page target, filters & editable prefs.
    voice_target: VoiceTargetChoice,
    voice_role_filter: VoiceRoleFilter,
    voice_prefs: VoicePrefs,
    voice_keywords_input: String,
}

impl App {
    fn new(initial_drive: Option<PathBuf>) -> Self {
        let platform = detect_platform();
        let memory = detect_memory();
        let queue = QueueState::new();
        let (queue_log_tx, queue_log_rx) = mpsc::channel();
        // Spawn a bounded pool of download workers; `queue.max_concurrent()`
        // dynamically governs how many run simultaneously based on the target
        // drive's detected write speed and host capability.
        for _ in 0..MAX_DOWNLOAD_CONCURRENCY {
            let state = queue.clone();
            let tx = queue_log_tx.clone();
            thread::spawn(move || queue_worker(state, tx));
        }
        drop(queue_log_tx);
        let mut me = Self {
            drive: initial_drive
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            init_version: compiled_version().into(),
            catalog_url: DEFAULT_CATALOG_URL.into(),
            license_scope: LicenseScope::PermissiveOnly,
            concurrency_mode: ConcurrencyMode::Auto,
            layout_cache: None,
            drive_present: false,
            drive_was_connected: false,
            drive_ejected_by_user: false,
            expected_mount_point: None,
            expected_removable: false,
            last_drive_check: Instant::now(),
            storage_profile: None,
            probed_drive_root: None,
            storage_probe_rx: None,
            catalog: None,
            catalog_source: CatalogSource::None,
            engines: Vec::new(),
            memory,
            current_page: Page::Home,
            ui_mode: UiMode::Guided,
            wizard_step: WizardStep::Start,
            wizard_recipe: WizardRecipe::default(),
            log_open: false,
            selected_preset_id: None,
            screenshot_dir: None,
            screenshot_step: 0,
            screenshot_wait: 0,
            screenshot_pending: false,
            output: vec![format!(
                "USBuddy installer (GUI) {} — {}/{} • {:.1} GiB RAM available",
                compiled_version(),
                platform.os,
                platform.arch,
                memory.available_bytes as f64 / 1_073_741_824.0
            )],
            job_rx: None,
            job_running: false,
            queue,
            queue_log_rx: Some(queue_log_rx),
            next_queue_id: 1,
            engine_progress: Arc::new(Mutex::new(None)),
            mascot: None,
            drive_profile: DriveProfile::ChatOnTheGo,
            model_category: ModelCategoryFilter::All,
            model_search: String::new(),
            ram_preview: RamPreviewTarget::ThisHost,
            voice_target: VoiceTargetChoice::Single(
                EngineTarget::current_host().unwrap_or(EngineTarget::LINUX_ARM64),
            ),
            voice_role_filter: VoiceRoleFilter::All,
            voice_prefs: VoicePrefs::default(),
            voice_keywords_input: String::new(),
        };
        me.refresh_layout();
        me.refresh_engine_status();
        me.try_load_drive_catalog_silent();
        if me.catalog.is_none() {
            me.load_bundled_catalog_in_memory();
        }
        me.sync_wizard_recipe_defaults();
        // Start on the first incomplete wizard step.
        let r = me.readiness();
        me.current_page = if !(r.drive_ok && r.engine_ok && r.runtime_ok) {
            Page::Setup
        } else if !r.models_ok {
            Page::Models
        } else {
            Page::Home
        };
        me
    }

    fn refresh_layout(&mut self) {
        let trimmed = self.drive.trim();
        let prev_root = self.layout_cache.as_ref().map(|l| l.root().to_path_buf());
        if trimmed.is_empty() {
            self.layout_cache = None;
            self.drive_present = false;
            self.drive_was_connected = false;
            self.drive_ejected_by_user = false;
            self.expected_mount_point = None;
            self.expected_removable = false;
            self.storage_profile = None;
            self.probed_drive_root = None;
            self.engines.clear();
            self.apply_concurrency_mode();
            return;
        }
        let new_root = PathBuf::from(trimmed);
        if prev_root.as_ref() != Some(&new_root) {
            self.drive_was_connected = false;
            self.drive_ejected_by_user = false;
            self.expected_mount_point = None;
            self.expected_removable = false;
        }
        let mounted = is_storage_mounted(
            &new_root,
            self.expected_mount_point.as_deref(),
            self.expected_removable,
        );
        self.drive_present = mounted;
        if mounted {
            self.drive_was_connected = true;
            self.drive_ejected_by_user = false;
        }
        self.layout_cache = Some(DriveLayout::new(new_root));
        if mounted && let Some(layout) = self.layout_cache.as_ref() {
            let prof = DriveProfileConfig::load(layout).profile;
            self.drive_profile = prof;
            if prof == DriveProfile::HomeAssistant {
                self.ram_preview = RamPreviewTarget::LinuxGpu16Gb;
                self.voice_target = VoiceTargetChoice::Single(EngineTarget::LINUX_X64);
            }
            let vp = VoicePrefs::load(layout);
            self.voice_keywords_input = vp.whistle_keywords.join(", ");
            self.voice_prefs = vp;
        }
        self.maybe_probe_storage(false);
    }

    /// Periodically checks whether the selected target drive is still mounted
    /// and accessible (detecting USB unmount, physical pull, or hot-replug).
    pub(crate) fn poll_drive_presence(&mut self) {
        let trimmed = self.drive.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.last_drive_check.elapsed() < std::time::Duration::from_millis(1250) {
            return;
        }
        self.last_drive_check = Instant::now();
        let root = PathBuf::from(trimmed);
        let mounted = is_storage_mounted(
            &root,
            self.expected_mount_point.as_deref(),
            self.expected_removable,
        );

        if self.drive_present && !mounted {
            self.drive_present = false;
            let canceled = self.queue.cancel_all_active();
            self.engines.clear();
            self.storage_profile = None;
            self.probed_drive_root = None;
            self.storage_probe_rx = None;
            if self.drive_ejected_by_user {
                self.log(format!("✓ Drive safely ejected: {}", root.display()));
            } else if canceled > 0 {
                self.log(format!(
                    "[warn] Drive disconnected: {} — canceled {canceled} active download(s)",
                    root.display()
                ));
            } else {
                self.log(format!("[warn] Drive disconnected: {}", root.display()));
            }
        } else if !self.drive_present && mounted {
            self.drive_present = true;
            self.drive_was_connected = true;
            self.drive_ejected_by_user = false;
            self.log(format!("✓ Drive connected: {}", root.display()));
            self.refresh_layout();
            self.refresh_engine_status();
            self.try_load_drive_catalog_silent();
            if self.catalog.is_none() {
                self.load_bundled_catalog_in_memory();
            }
            if self.wizard_recipe.primary_llm_id.is_none() {
                self.sync_wizard_recipe_defaults();
            }
        }
    }

    pub(crate) fn is_drive_disconnected(&self) -> bool {
        !self.drive.trim().is_empty() && !self.drive_present && self.drive_was_connected
    }

    pub(crate) fn action_eject_drive(&mut self) {
        let Some(mount) = self
            .storage_profile
            .as_ref()
            .and_then(|p| p.mount_point.clone())
            .or_else(|| self.layout().map(|l| l.root().to_path_buf()))
        else {
            return;
        };
        if self.job_running || self.queue.has_active_work() {
            self.log("[warn] Finish or cancel active downloads before ejecting");
            return;
        }
        match spawn_detached_eject(&mount) {
            Ok(()) => {
                self.drive_ejected_by_user = true;
                self.log(format!("Ejecting {}…", mount.display()));
            }
            Err(e) => {
                self.log(format!("[error] eject failed: {e}"));
            }
        }
    }

    fn apply_concurrency_mode(&self) {
        let streams = match self.concurrency_mode {
            ConcurrencyMode::Auto => self
                .storage_profile
                .as_ref()
                .map(|p| p.recommended_concurrency)
                .unwrap_or(1),
            ConcurrencyMode::Manual(n) => n.clamp(1, MAX_DOWNLOAD_CONCURRENCY),
        };
        self.queue.set_max_concurrent(streams);
    }

    fn maybe_probe_storage(&mut self, force: bool) {
        let Some(root) = self.layout().map(|l| l.root().to_path_buf()) else {
            self.storage_profile = None;
            self.probed_drive_root = None;
            self.apply_concurrency_mode();
            return;
        };
        if !root.is_dir() {
            return;
        }
        if !force && self.probed_drive_root.as_ref() == Some(&root) {
            return;
        }
        self.probed_drive_root = Some(root.clone());
        let mem = self.memory;
        let (tx, rx) = mpsc::channel();
        self.storage_probe_rx = Some(rx);
        thread::spawn(move || {
            let profile = probe_storage_profile(&root, mem);
            let _ = tx.send((root, profile));
        });
    }

    fn layout(&self) -> Option<&DriveLayout> {
        if self.drive_present {
            self.layout_cache.as_ref()
        } else {
            None
        }
    }

    fn log(&mut self, line: impl Into<String>) {
        for piece in line.into().split('\n') {
            self.output.push(piece.to_string());
        }
        if self.output.len() > 500 {
            let drop = self.output.len() - 500;
            self.output.drain(0..drop);
        }
    }

    fn try_load_drive_catalog_silent(&mut self) {
        let Some(layout) = self.layout() else { return };
        let path = layout.catalog_path();
        if !path.exists() {
            return;
        }
        match load_catalog(&path) {
            Ok(c) if !c.models.is_empty() => {
                self.catalog = Some(c);
                self.catalog_source = CatalogSource::Drive;
            }
            Ok(_) => {}
            Err(error) => {
                self.log(format!("[warn] drive catalog parse: {error}"));
            }
        }
    }

    fn load_bundled_catalog_in_memory(&mut self) {
        if let Ok(parsed) = serde_json::from_str::<Catalog>(BUNDLED_CATALOG) {
            self.catalog = Some(parsed);
            self.catalog_source = CatalogSource::Bundled;
        }
    }

    fn spawn_blocking<F>(&mut self, label: &str, work: F)
    where
        F: FnOnce(mpsc::Sender<Job>) + Send + 'static,
    {
        if self.job_running {
            self.log("[busy] previous job still running");
            return;
        }
        self.log(format!("→ {label}"));
        let (tx, rx) = mpsc::channel();
        self.job_rx = Some(rx);
        self.job_running = true;
        thread::spawn(move || work(tx));
    }

    fn drain_jobs(&mut self) {
        // Drain the one-shot job channel (catalog refresh, engine install, etc.)
        if let Some(rx) = self.job_rx.as_ref() {
            let mut messages: Vec<Job> = Vec::new();
            let mut done = false;
            loop {
                match rx.try_recv() {
                    Ok(job) => messages.push(job),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        done = true;
                        break;
                    }
                }
            }
            for job in messages {
                self.dispatch_job(job);
            }
            if done {
                self.job_running = false;
                self.job_rx = None;
            }
        }
        // Drain the long-lived queue worker's log channel — it only ever
        // emits Job::Log lines (progress lives on QueueState directly).
        if self.queue_log_rx.is_some() {
            let mut messages: Vec<Job> = Vec::new();
            let mut disconnected = false;
            if let Some(rx) = self.queue_log_rx.as_ref() {
                loop {
                    match rx.try_recv() {
                        Ok(job) => messages.push(job),
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
            }
            if disconnected {
                self.queue_log_rx = None;
            }
            for job in messages {
                self.dispatch_job(job);
            }
        }
        if let Some(rx) = self.storage_probe_rx.as_ref() {
            match rx.try_recv() {
                Ok((root, profile)) => {
                    self.storage_probe_rx = None;
                    if self.probed_drive_root.as_ref() == Some(&root) && self.drive_present {
                        self.log(format!(
                            "• Storage: {} — {}",
                            profile.summary_badge(),
                            profile.reason
                        ));
                        self.expected_mount_point = profile.mount_point.clone();
                        self.expected_removable = profile.is_removable;
                        self.storage_profile = Some(profile);
                        self.apply_concurrency_mode();
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.storage_probe_rx = None;
                }
            }
        }
    }

    fn dispatch_job(&mut self, job: Job) {
        match job {
            Job::Log(line) => self.log(line),
            Job::CatalogLoaded(catalog, source) => {
                self.log(format!(
                    "✓ Catalog loaded ({}) — {} models, {} advisories",
                    source,
                    catalog.models.len(),
                    catalog.advisories.len()
                ));
                self.catalog = Some(*catalog);
                self.catalog_source = match source {
                    "bundled" => CatalogSource::Bundled,
                    "network" => CatalogSource::Network,
                    _ => CatalogSource::Drive,
                };
            }
            Job::EngineStatus(status) => {
                self.engines = status;
            }
        }
    }
}

// --------------------------------------------------------------------
// Actions
// --------------------------------------------------------------------

impl App {
    fn pick_drive(&mut self) {
        let mut dialog = rfd::FileDialog::new().set_title("Select USB drive folder");
        if let Some(layout) = self.layout() {
            dialog = dialog.set_directory(layout.root());
        }
        if let Some(picked) = dialog.pick_folder() {
            self.drive = picked.display().to_string();
            self.log(format!("• Drive set to {}", picked.display()));
            self.refresh_layout();
            self.catalog = None;
            self.catalog_source = CatalogSource::None;
            self.try_load_drive_catalog_silent();
            if self.catalog.is_none() {
                self.load_bundled_catalog_in_memory();
            }
            self.refresh_engine_status();
        }
    }

    fn action_init(&mut self) {
        let Some(layout) = self.layout().cloned() else {
            self.log("[error] pick a drive first");
            return;
        };
        // If the drive is already initialised, never clobber current.json with
        // an empty version directory — perform a safe shadow-tree runtime update
        // (cloning existing engines, copying the new runtime, and keeping the
        // previous version for rollback).
        if layout.is_initialized() {
            self.action_install_runtime_host();
            self.refresh_engine_status();
            return;
        }
        let version = self.init_version.trim().to_string();
        if Version::parse(&version).is_err() {
            self.log(format!("[error] init: '{version}' is not valid semver"));
            return;
        }
        match layout.initialize_structure(&version) {
            Ok(()) => {
                self.log(format!("✓ Drive initialised at version {version}"));
                self.action_install_runtime_host();
                self.action_use_bundled_catalog();
                self.refresh_engine_status();
            }
            Err(error) => self.log(format!("[error] init: {error}")),
        }
    }

    fn action_rollback(&mut self) {
        let Some(layout) = self.layout().cloned() else {
            self.log("[error] pick a drive first");
            return;
        };
        match layout.rollback() {
            Ok(next) => self.log(format!(
                "✓ Rolled back. Active: {} (previous: {})",
                next.active,
                next.previous.as_deref().unwrap_or("(none)")
            )),
            Err(error) => self.log(format!("[error] rollback: {error}")),
        }
    }

    fn action_use_bundled_catalog(&mut self) {
        match serde_json::from_str::<Catalog>(BUNDLED_CATALOG) {
            Ok(catalog) => {
                if let Some(layout) = self.layout()
                    && let Err(error) = std::fs::write(layout.catalog_path(), BUNDLED_CATALOG)
                {
                    self.log(format!("[warn] could not write catalog to drive: {error}"));
                }
                self.log(format!(
                    "✓ Loaded bundled catalog: {} models",
                    catalog.models.len()
                ));
                self.catalog = Some(catalog);
                self.catalog_source = CatalogSource::Bundled;
            }
            Err(error) => self.log(format!("[error] bundled catalog parse: {error}")),
        }
    }

    fn action_refresh_catalog_network(&mut self) {
        let Some(layout) = self.layout().cloned() else {
            self.log("[error] pick a drive first");
            return;
        };
        let url = self.catalog_url.trim().to_string();
        if url.is_empty() {
            self.log("[error] catalog URL is empty");
            return;
        }
        let dest = layout.catalog_path();
        let label = format!("Fetching catalog from {url}");
        self.spawn_blocking(&label, move |tx| {
            match download_verified_with_progress(&url, &dest, None, |_| {}) {
                Ok(sha) => {
                    let _ = tx.send(Job::Log(format!("  sha256={sha}")));
                    match load_catalog(&dest) {
                        Ok(c) => {
                            let _ = tx.send(Job::CatalogLoaded(Box::new(c), "network"));
                        }
                        Err(error) => {
                            let _ = tx.send(Job::Log(format!(
                                "[error] catalog validate: {error} (using bundled instead)"
                            )));
                            if let Ok(c) = serde_json::from_str::<Catalog>(BUNDLED_CATALOG) {
                                let _ = tx.send(Job::CatalogLoaded(Box::new(c), "bundled"));
                            }
                        }
                    }
                }
                Err(error) => {
                    let _ = tx.send(Job::Log(format!(
                        "[warn] network fetch failed ({error}) — falling back to bundled catalog"
                    )));
                    if let Ok(c) = serde_json::from_str::<Catalog>(BUNDLED_CATALOG) {
                        let _ = tx.send(Job::CatalogLoaded(Box::new(c), "bundled"));
                    }
                }
            }
        });
    }

    /// Add a model to the download queue. Returns immediately; the background
    /// worker pool downloads up to `queue.max_concurrent()` items in parallel
    /// (automatically sized to the target drive's write speed and host RAM/CPU).
    fn action_download(&mut self, entry: ModelEntry) {
        let Some(layout) = self.layout().cloned() else {
            self.log("[error] pick a drive first");
            return;
        };
        if let Some(profile) = &self.storage_profile
            && profile.has_4gb_file_limit
            && entry.size_bytes >= 4_294_967_295
        {
            self.log(format!(
                "[warn] {} is {} — FAT32 drives cannot store files >= 4 GiB. Reformat as exFAT/APFS/ext4 or choose a smaller model.",
                entry.display_name,
                format_bytes(entry.size_bytes)
            ));
        }
        // Reject duplicate enqueues: if this file is already pending or
        // running we don't want to start a second download for the same
        // bytes.
        let already_queued = self.queue.snapshot().into_iter().any(|i| {
            i.file_name == entry.file_name
                && matches!(i.status, QueueStatus::Pending | QueueStatus::Running)
        });
        if already_queued {
            self.log(format!("• {} already in queue", entry.display_name));
            return;
        }
        let dest = layout.models_dir().join(&entry.file_name);
        let id = self.next_queue_id;
        self.next_queue_id += 1;
        let item = QueueItem {
            id,
            label: format!(
                "{} ({})",
                entry.display_name,
                format_bytes(entry.size_bytes)
            ),
            file_name: entry.file_name.clone(),
            url: entry.source.url.clone(),
            expected_sha256: entry.sha256.clone(),
            dest,
            bytes_total: Some(entry.size_bytes),
            bytes_done: 0,
            status: QueueStatus::Pending,
            started: None,
            finished: None,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        self.log(format!("➕ queued: {}", item.label));
        self.queue.push(item);

        // If this model ships a vision/audio multimodal projector (`mmproj`),
        // queue it automatically right after the main weights so vision works out of the box.
        if let Some(mp) = &entry.mmproj {
            let mp_dest = layout.models_dir().join(&mp.file_name);
            let mp_queued = self.queue.snapshot().into_iter().any(|i| {
                i.file_name == mp.file_name
                    && matches!(i.status, QueueStatus::Pending | QueueStatus::Running)
            });
            if !mp_dest.is_file() && !mp_queued {
                let mp_id = self.next_queue_id;
                self.next_queue_id += 1;
                let mp_item = QueueItem {
                    id: mp_id,
                    label: format!(
                        "{} — Vision/Audio projector ({})",
                        entry.display_name,
                        format_bytes(mp.size_bytes)
                    ),
                    file_name: mp.file_name.clone(),
                    url: mp.source.url.clone(),
                    expected_sha256: mp.sha256.clone(),
                    dest: mp_dest,
                    bytes_total: Some(mp.size_bytes),
                    bytes_done: 0,
                    status: QueueStatus::Pending,
                    started: None,
                    finished: None,
                    cancel: Arc::new(AtomicBool::new(false)),
                };
                self.log(format!("➕ queued sidecar: {}", mp_item.label));
                self.queue.push(mp_item);
            }
        }
    }

    fn action_cancel_queue_item(&mut self, id: u64) {
        if self.queue.remove_pending(id) {
            self.log(format!("✕ removed pending queue item #{id}"));
        } else {
            // Running: ask the download loop to abort at the next chunk.
            self.queue.request_cancel(id);
            self.log(format!("✕ canceling download #{id}…"));
        }
    }

    fn action_clear_finished_queue(&mut self) {
        self.queue.clear_finished();
    }

    fn action_remove(&mut self, file_name: &str) {
        let Some(layout) = self.layout().cloned() else {
            return;
        };
        let target = layout.models_dir().join(file_name);
        if target.exists() {
            match std::fs::remove_file(&target) {
                Ok(()) => self.log(format!("✓ Removed {}", target.display())),
                Err(error) => self.log(format!("[error] remove: {error}")),
            }
        } else {
            self.log(format!("[error] not on drive: {}", target.display()));
        }
    }

    fn action_write_license(&mut self) {
        let Some(layout) = self.layout().cloned() else {
            return;
        };
        let prefs = LicensePrefs {
            scope: self.license_scope,
        };
        match prefs.write_to(&layout.license_prefs_path()) {
            Ok(()) => self.log(format!("✓ License prefs: scope={:?}", prefs.scope)),
            Err(error) => self.log(format!("[error] license: {error}")),
        }
    }

    fn refresh_engine_status(&mut self) {
        let Some(layout) = self.layout() else {
            self.engines = Vec::new();
            return;
        };
        let Ok(current) = layout.read_current() else {
            self.engines = Vec::new();
            return;
        };
        self.engines = engine_report_status(layout, &current.active);
    }

    fn action_install_engine(&mut self, selection: EngineSelection) {
        let Some(layout) = self.layout().cloned() else {
            self.log("[error] pick a drive first");
            return;
        };
        let Ok(current) = layout.read_current() else {
            self.log("[error] drive is not initialised — click \"Initialise drive\" first");
            return;
        };
        let tag = DEFAULT_LLAMA_TAG.to_string();
        let label = match &selection {
            EngineSelection::AllPlatforms => "Installing engines for ALL platforms".to_string(),
            EngineSelection::CurrentHost => "Installing engine for current host".to_string(),
            EngineSelection::Named(t) => format!("Installing engine for {}", t.dir_name()),
        };
        let drive_root = layout.root().to_path_buf();
        let active = current.active.clone();
        let prog = self.engine_progress.clone();
        *prog.lock().unwrap() = Some(EngineJobProgress {
            label: label.clone(),
            ..Default::default()
        });
        let prog_for_cb = prog.clone();
        self.spawn_blocking(&label, move |tx| {
            let layout = DriveLayout::new(drive_root);
            let log_tx = tx.clone();
            let result = install_engines_with_asset_progress(
                &layout,
                &active,
                &selection,
                &tag,
                move |line| {
                    let _ = log_tx.send(Job::Log(line));
                },
                move |AssetProgress {
                          name,
                          idx,
                          total,
                          bytes_done,
                          bytes_total,
                      }| {
                    let mut guard = prog_for_cb.lock().unwrap();
                    if let Some(ep) = guard.as_mut() {
                        ep.current_asset = name;
                        ep.asset_idx = idx;
                        ep.asset_total = total;
                        ep.bytes_done = bytes_done;
                        ep.bytes_total = bytes_total;
                    }
                },
            );
            *prog.lock().unwrap() = None;
            match result {
                Ok(_installed) => {
                    let _ = tx.send(Job::EngineStatus(engine_report_status(&layout, &active)));
                    let _ = tx.send(Job::Log("✓ Engine install complete".into()));
                }
                Err(error) => {
                    let _ = tx.send(Job::Log(format!("[error] engine install: {error}")));
                }
            }
        });
    }

    fn action_install_runtime_host(&mut self) {
        let Some(layout) = self.layout().cloned() else {
            self.log("[error] pick a drive first");
            return;
        };
        let Ok(current) = layout.read_current() else {
            self.log("[error] drive is not initialised");
            return;
        };
        let platform = detect_platform();
        let arch = match platform.arch.as_str() {
            "x86_64" => "x64".to_string(),
            "aarch64" => "arm64".to_string(),
            other => other.to_string(),
        };
        let host_bin_dir = format!("{}-{arch}", platform.os);
        let bin_name = if platform.os == "windows" {
            "usbuddy-runtime.exe"
        } else {
            "usbuddy-runtime"
        };
        let source = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join(bin_name)));
        let Some(source) = source else {
            self.log("[error] cannot locate sibling usbuddy-runtime binary");
            return;
        };
        if !source.exists() {
            self.log(format!(
                "[error] runtime not found at {} — build it with `cargo build --release -p usbuddy-runtime` and relaunch this GUI",
                source.display()
            ));
            return;
        }

        // Version-aware install: a newer installer stages a NEW shadow-tree
        // version (cloning engines from the active one) and atomically flips
        // current.json — never mutating the running version in place.
        let new_version = compiled_version();
        if current.active != new_version {
            match layout.update_to_local_runtime(new_version, &source, &host_bin_dir) {
                Ok(next) => {
                    self.log(format!(
                        "⬆ Updated drive {} → {} (previous kept for rollback)",
                        next.previous.as_deref().unwrap_or("?"),
                        next.active
                    ));
                    self.refresh_engine_status();
                }
                Err(error) => self.log(format!("[error] version update: {error}")),
            }
            return;
        }

        // Same version — dev-loop refresh of the active tree in place.
        let dest_dir = layout
            .version_dir(&current.active)
            .join("bin")
            .join(&host_bin_dir);
        if let Err(error) = std::fs::create_dir_all(&dest_dir) {
            self.log(format!("[error] create {}: {error}", dest_dir.display()));
            return;
        }
        let dest = dest_dir.join(bin_name);
        if let Err(error) = std::fs::copy(&source, &dest) {
            self.log(format!("[error] copy runtime: {error}"));
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = std::fs::metadata(&dest) {
                let mut perms = meta.permissions();
                perms.set_mode(0o755);
                let _ = std::fs::set_permissions(&dest, perms);
            }
        }
        if let Err(error) = layout.write_launchers() {
            self.log(format!(
                "[warn] runtime installed, but writing launchers failed: {error}"
            ));
        }
        self.log(format!("✓ Installed runtime: {}", dest.display()));
    }

    fn action_install_runtimes_from_release(&mut self, selection: EngineSelection) {
        let Some(layout) = self.layout().cloned() else {
            self.log("[error] pick a drive first");
            return;
        };
        let Ok(current) = layout.read_current() else {
            self.log("[error] drive is not initialised — click \"Initialise drive\" first");
            return;
        };
        let base = DEFAULT_RUNTIME_RELEASE_BASE.to_string();
        let label = match &selection {
            EngineSelection::AllPlatforms => {
                "Fetching runtimes for ALL platforms from latest release".to_string()
            }
            EngineSelection::CurrentHost => {
                "Fetching runtime for current host from latest release".to_string()
            }
            EngineSelection::Named(t) => {
                format!("Fetching runtime for {} from latest release", t.dir_name())
            }
        };
        let drive_root = layout.root().to_path_buf();
        let active = current.active.clone();
        let prog = self.engine_progress.clone();
        *prog.lock().unwrap() = Some(EngineJobProgress {
            label: label.clone(),
            ..Default::default()
        });
        let prog_for_cb = prog.clone();
        self.spawn_blocking(&label, move |tx| {
            let layout = DriveLayout::new(drive_root);
            let log_tx = tx.clone();
            let result = install_runtimes_from_release_with_asset_progress(
                &layout,
                &active,
                &selection,
                &base,
                move |line| {
                    let _ = log_tx.send(Job::Log(line));
                },
                move |AssetProgress {
                          name,
                          idx,
                          total,
                          bytes_done,
                          bytes_total,
                      }| {
                    let mut guard = prog_for_cb.lock().unwrap();
                    if let Some(ep) = guard.as_mut() {
                        ep.current_asset = name;
                        ep.asset_idx = idx;
                        ep.asset_total = total;
                        ep.bytes_done = bytes_done;
                        ep.bytes_total = bytes_total;
                    }
                },
            );
            *prog.lock().unwrap() = None;
            match result {
                Ok(_) => {
                    if let Err(error) = layout.write_launchers() {
                        let _ = tx.send(Job::Log(format!(
                            "[warn] runtimes installed, but writing launchers failed: {error}"
                        )));
                    }
                    let _ = tx.send(Job::EngineStatus(engine_report_status(&layout, &active)));
                    let _ = tx.send(Job::Log("✓ Runtime install (from release) complete".into()));
                }
                Err(error) => {
                    let _ = tx.send(Job::Log(format!(
                        "[error] runtime install from release: {error}"
                    )));
                }
            }
        });
    }

    /// One-click portable setup: copies this host's local runtime first, then
    /// runs a single chained background job that installs `llama.cpp` engines
    /// for all 6 platforms and fetches cross-platform runtimes from GitHub
    /// releases (so there is never a `[busy]` collision between two jobs).
    fn action_setup_portable(&mut self) {
        let Some(layout) = self.layout().cloned() else {
            self.log("[error] pick a drive first");
            return;
        };
        let Ok(current) = layout.read_current() else {
            self.log("[error] drive is not initialised — initialise the drive first");
            return;
        };
        self.action_install_runtime_host();
        let drive_root = layout.root().to_path_buf();
        let active = current.active.clone();
        let tag = DEFAULT_LLAMA_TAG.to_string();
        let base = DEFAULT_RUNTIME_RELEASE_BASE.to_string();
        let label = "Installing portable engines & runtimes (all 6 platforms)".to_string();
        let prog = self.engine_progress.clone();
        *prog.lock().unwrap() = Some(EngineJobProgress {
            label: label.clone(),
            ..Default::default()
        });
        let prog_for_cb = prog.clone();
        self.spawn_blocking(&label, move |tx| {
            let layout = DriveLayout::new(drive_root);
            let log_tx = tx.clone();
            let prog_eng = prog_for_cb.clone();
            let eng_res = install_engines_with_asset_progress(
                &layout,
                &active,
                &EngineSelection::AllPlatforms,
                &tag,
                move |line| {
                    let _ = log_tx.send(Job::Log(line));
                },
                move |AssetProgress {
                          name,
                          idx,
                          total,
                          bytes_done,
                          bytes_total,
                      }| {
                    if let Some(ep) = prog_eng.lock().unwrap().as_mut() {
                        ep.current_asset = format!("Engine: {name}");
                        ep.asset_idx = idx;
                        ep.asset_total = total;
                        ep.bytes_done = bytes_done;
                        ep.bytes_total = bytes_total;
                    }
                },
            );
            match eng_res {
                Ok(_) => {
                    let _ = tx.send(Job::EngineStatus(engine_report_status(&layout, &active)));
                    let _ = tx.send(Job::Log("✓ All 6 llama.cpp engines installed".into()));
                }
                Err(error) => {
                    let _ = tx.send(Job::Log(format!("[error] engine install: {error}")));
                }
            }

            let log_tx2 = tx.clone();
            let prog_rt = prog_for_cb.clone();
            let rt_res = install_runtimes_from_release_with_asset_progress(
                &layout,
                &active,
                &EngineSelection::AllPlatforms,
                &base,
                move |line| {
                    let _ = log_tx2.send(Job::Log(line));
                },
                move |AssetProgress {
                          name,
                          idx,
                          total,
                          bytes_done,
                          bytes_total,
                      }| {
                    if let Some(ep) = prog_rt.lock().unwrap().as_mut() {
                        ep.current_asset = format!("Runtime: {name}");
                        ep.asset_idx = idx;
                        ep.asset_total = total;
                        ep.bytes_done = bytes_done;
                        ep.bytes_total = bytes_total;
                    }
                },
            );
            *prog.lock().unwrap() = None;
            match rt_res {
                Ok(_) => {
                    let _ = layout.write_launchers();
                    let _ = tx.send(Job::EngineStatus(engine_report_status(&layout, &active)));
                    let _ = tx.send(Job::Log("✓ Portable setup complete".into()));
                }
                Err(error) => {
                    let _ = tx.send(Job::Log(format!(
                        "[warn] cross-platform runtime fetch skipped: {error} (local host runtime is ready)"
                    )));
                }
            }
        });
    }
}

// --------------------------------------------------------------------
// Formatting & app lifecycle helpers
// --------------------------------------------------------------------

pub(crate) fn format_path(p: &Path) -> String {
    p.display().to_string()
}

pub(crate) fn launcher_filename_for_host() -> &'static str {
    if cfg!(target_os = "macos") {
        "USBuddy.command"
    } else if cfg!(target_os = "windows") {
        "USBuddy.bat"
    } else {
        "USBuddy.sh"
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

pub(crate) fn format_duration_secs(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}h {m:02}m {s:02}s")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}

impl Drop for App {
    fn drop(&mut self) {
        *self.queue.shutdown.lock().unwrap() = true;
        self.queue.cv.notify_all();
    }
}

const APP_ICON_PNG: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../usbuddy-runtime/assets/usbuddy-icon.png"
));

fn load_window_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory(APP_ICON_PNG).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn main() -> eframe::Result<()> {
    let cli = Cli::parse();
    let mut app = App::new(cli.drive);
    if let Some(dir) = cli.debug_screenshots {
        let _ = std::fs::create_dir_all(&dir);
        app.screenshot_dir = Some(dir);
        app.current_page = Page::Setup;
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1120.0, 760.0])
        .with_min_inner_size([860.0, 560.0])
        .with_title("USBuddy Installer");
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "USBuddy Installer",
        native_options,
        Box::new(|cc| {
            ui_kit::install_fonts(&cc.egui_ctx);
            ui_kit::apply_theme(&cc.egui_ctx);
            if let Ok(img) = image::load_from_memory(APP_ICON_PNG) {
                let img = img.into_rgba8();
                let (w, h) = img.dimensions();
                let tex = cc.egui_ctx.load_texture(
                    "usbuddy-mascot",
                    egui::ColorImage::from_rgba_unmultiplied(
                        [w as usize, h as usize],
                        &img.into_raw(),
                    ),
                    egui::TextureOptions::LINEAR,
                );
                let mut a = app;
                a.mascot = Some(tex);
                return Ok(Box::new(a));
            }
            Ok(Box::new(app))
        }),
    )
}
