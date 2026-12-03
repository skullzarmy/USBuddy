//! Non-destructive drive read-speed diagnostics and compute backend detection.
//!
//! Zero-footprint invariant: `probe_drive_read_speed` ONLY reads existing files
//! on the drive and never creates or modifies files during a runtime session.

use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};

use serde::{Deserialize, Serialize};
use sysinfo::{DiskKind, Disks};
use walkdir::WalkDir;

use crate::ram::MemorySnapshot;

/// Maximum bytes sampled during a sequential read probe (8 MiB).
const MAX_PROBE_BYTES: usize = 8 * 1024 * 1024;
/// Minimum bytes needed for a meaningful throughput sample (256 KiB).
const MIN_PROBE_BYTES: usize = 256 * 1024;
const CHUNK_SIZE: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DriveSpeedTier {
    /// Under 45 MB/s — typical of USB 2.0 ports or very slow flash sticks.
    /// Loading a 5 GB model takes 2+ minutes.
    Usb2Slow,
    /// 45–250 MB/s — typical of USB 3.0 flash drives.
    Usb3Standard,
    /// 250+ MB/s — USB 3.2 Gen 2 / USB-C NVMe thumb drives or local SSDs.
    FastSsd,
    /// Drive didn't have a large enough file yet to sample accurately.
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveSpeedReport {
    pub mb_per_sec: Option<f64>,
    pub bytes_sampled: u64,
    pub tier: DriveSpeedTier,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

impl DriveSpeedReport {
    pub fn classify(mb_per_sec: f64, bytes_sampled: u64) -> Self {
        let (tier, warning) = if mb_per_sec < 45.0 {
            (
                DriveSpeedTier::Usb2Slow,
                Some(format!(
                    "Slow drive link ({mb_per_sec:.0} MB/s — looks like USB 2.0). A 5 GB model will take ~{:.0}s to load. Use a USB 3.0+ / USB-C port for faster startup.",
                    5120.0 / mb_per_sec.max(1.0)
                )),
            )
        } else if mb_per_sec < 250.0 {
            (DriveSpeedTier::Usb3Standard, None)
        } else {
            (DriveSpeedTier::FastSsd, None)
        };
        Self {
            mb_per_sec: Some((mb_per_sec * 10.0).round() / 10.0),
            bytes_sampled,
            tier,
            warning,
        }
    }

    pub fn unknown() -> Self {
        Self {
            mb_per_sec: None,
            bytes_sampled: 0,
            tier: DriveSpeedTier::Unknown,
            warning: None,
        }
    }

    pub fn estimated_load_secs(&self, model_bytes: u64) -> Option<f64> {
        let mbps = self.mb_per_sec?;
        if mbps <= 0.0 {
            return None;
        }
        let mb = model_bytes as f64 / (1024.0 * 1024.0);
        Some((mb / mbps * 10.0).round() / 10.0)
    }
}

/// Samples sequential read speed from the largest readable file under
/// `drive_root` (preferring `models/` so we measure real model-load speed).
/// Never writes to disk.
pub fn probe_drive_read_speed(drive_root: &Path) -> DriveSpeedReport {
    let Some(sample_path) = pick_probe_file(drive_root) else {
        return DriveSpeedReport::unknown();
    };
    let Ok(mut file) = File::open(&sample_path) else {
        return DriveSpeedReport::unknown();
    };
    disable_os_read_cache(&file);

    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut total = 0usize;
    let start = Instant::now();
    while total < MAX_PROBE_BYTES {
        let want = (MAX_PROBE_BYTES - total).min(CHUNK_SIZE);
        match file.read(&mut buf[..want]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(_) => return DriveSpeedReport::unknown(),
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    if total < MIN_PROBE_BYTES || elapsed <= 0.0 {
        return DriveSpeedReport::unknown();
    }
    let mb_per_sec = (total as f64 / (1024.0 * 1024.0)) / elapsed;
    DriveSpeedReport::classify(mb_per_sec, total as u64)
}

/// Best-effort bypass of the OS page cache so sequential read probes measure
/// actual USB link throughput rather than warm RAM cache.
#[cfg(target_os = "macos")]
fn disable_os_read_cache(file: &File) {
    use std::os::fd::AsRawFd;
    const F_NOCACHE: i32 = 48;
    unsafe extern "C" {
        fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    }
    unsafe {
        let _ = fcntl(file.as_raw_fd(), F_NOCACHE, 1i32);
    }
}

#[cfg(not(target_os = "macos"))]
fn disable_os_read_cache(_file: &File) {}

fn pick_probe_file(drive_root: &Path) -> Option<PathBuf> {
    let mut best: Option<(u64, PathBuf)> = None;
    for subdir in ["models", "versions"] {
        let dir = drive_root.join(subdir);
        if !dir.exists() {
            continue;
        }
        for entry in WalkDir::new(dir).max_depth(4).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if name.starts_with("._") || name == ".DS_Store" {
                continue;
            }
            let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if len >= MIN_PROBE_BYTES as u64
                && best.as_ref().is_none_or(|(best_len, _)| len > *best_len)
            {
                best = Some((len, entry.path().to_path_buf()));
            }
        }
        if best.is_some() {
            break;
        }
    }
    best.map(|(_, p)| p)
}

/// Maximum concurrent downloads we ever run, even on fast NVMe + fast hosts.
/// Beyond 4 concurrent streams, CDN per-host throttling and dirty-page
/// writeback contention typically reduce aggregate throughput.
pub const MAX_DOWNLOAD_CONCURRENCY: usize = 4;

/// Size of the installer-only synchronous write probe (2 MiB).
const WRITE_PROBE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StorageKind {
    Hdd,
    RemovableSlow,
    RemovableUsb3,
    FastSsd,
    Unknown,
}

impl StorageKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hdd => "HDD",
            Self::RemovableSlow => "Slow USB / SD flash",
            Self::RemovableUsb3 => "USB 3.0 removable",
            Self::FastSsd => "Fast SSD / NVMe",
            Self::Unknown => "Unknown storage",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageProfile {
    pub kind: StorageKind,
    pub is_removable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mount_point: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_system: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub write_mb_per_sec: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_mb_per_sec: Option<f64>,
    pub recommended_concurrency: usize,
    pub reason: String,
    /// True when the filesystem has a 4 GiB per-file limit (FAT32 / MS-DOS).
    pub has_4gb_file_limit: bool,
}

impl StorageProfile {
    pub fn summary_badge(&self) -> String {
        let speed = match (self.write_mb_per_sec, self.read_mb_per_sec) {
            (Some(w), _) => format!(" · {w:.0} MB/s write"),
            (None, Some(r)) => format!(" · {r:.0} MB/s read"),
            (None, None) => String::new(),
        };
        let fs = self
            .file_system
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| format!(" · {s}"))
            .unwrap_or_default();
        format!("{}{speed}{fs}", self.kind.label())
    }
}

/// Pure policy function computing safe parallel download concurrency from
/// storage hardware kind, measured write/read throughput, host RAM, and CPU
/// thread count.
#[allow(clippy::too_many_arguments)]
pub fn compute_download_concurrency(
    disk_kind: DiskKind,
    is_removable: bool,
    write_mb_per_sec: Option<f64>,
    read_mb_per_sec: Option<f64>,
    file_system: Option<&str>,
    host_mem: MemorySnapshot,
    cpu_threads: usize,
) -> (StorageKind, usize, String) {
    const GIB: u64 = 1_073_741_824;

    let (kind, mut streams, mut reason) = if disk_kind == DiskKind::HDD {
        (
            StorageKind::Hdd,
            1,
            "Spinning HDD detected — 1 stream avoids head-seek thrashing".to_string(),
        )
    } else if let Some(w) = write_mb_per_sec {
        if w < 25.0 {
            let k = if is_removable {
                StorageKind::RemovableSlow
            } else {
                StorageKind::Unknown
            };
            (
                k,
                1,
                format!(
                    "Slow sustained write ({w:.0} MB/s) — 1 stream avoids flash write thrashing"
                ),
            )
        } else if w < 120.0 {
            let k = if is_removable {
                StorageKind::RemovableUsb3
            } else {
                StorageKind::FastSsd
            };
            (
                k,
                2,
                format!("Moderate write speed ({w:.0} MB/s) — 2 parallel streams"),
            )
        } else if w < 300.0 {
            (
                StorageKind::FastSsd,
                3,
                format!("Fast write speed ({w:.0} MB/s) — 3 parallel streams"),
            )
        } else {
            (
                StorageKind::FastSsd,
                4,
                format!("High-speed SSD/NVMe ({w:.0} MB/s write) — 4 parallel streams"),
            )
        }
    } else if let Some(r) = read_mb_per_sec {
        if r < 45.0 {
            (
                if is_removable {
                    StorageKind::RemovableSlow
                } else {
                    StorageKind::Unknown
                },
                1,
                format!("Slow drive link ({r:.0} MB/s read) — 1 stream"),
            )
        } else if r < 250.0 {
            (
                if is_removable {
                    StorageKind::RemovableUsb3
                } else {
                    StorageKind::FastSsd
                },
                2,
                format!("USB 3.0-class link ({r:.0} MB/s read) — 2 parallel streams"),
            )
        } else {
            (
                StorageKind::FastSsd,
                3,
                format!("Fast link ({r:.0} MB/s read) — 3 parallel streams"),
            )
        }
    } else if disk_kind == DiskKind::SSD && !is_removable {
        (
            StorageKind::FastSsd,
            3,
            "Internal SSD detected — 3 parallel streams".to_string(),
        )
    } else if is_removable {
        (
            StorageKind::RemovableSlow,
            1,
            "Removable drive with unmeasured write speed — defaulting safely to 1 stream"
                .to_string(),
        )
    } else {
        (
            StorageKind::Unknown,
            2,
            "Storage speed unmeasured — defaulting to 2 parallel streams".to_string(),
        )
    };

    // Host capability caps: don't starve low-RAM SBCs or 1–2 core hosts with
    // concurrent TLS + SHA256 + dirty writeback buffers.
    let mut host_cap = MAX_DOWNLOAD_CONCURRENCY;
    let mut cap_note: Option<&str> = None;
    if cpu_threads <= 2 || (host_mem.total_bytes > 0 && host_mem.total_bytes < 4 * GIB) {
        host_cap = 1;
        cap_note = Some("capped by host CPU/RAM");
    } else if host_mem.total_bytes > 0 && host_mem.total_bytes < 8 * GIB {
        host_cap = 2;
        cap_note = Some("capped for <8 GiB host RAM");
    }

    if streams > host_cap {
        streams = host_cap;
        if let Some(note) = cap_note {
            reason.push_str(&format!(" ({note})"));
        }
    }

    if let Some(fs) = file_system
        && is_fat32_fs(fs)
    {
        reason.push_str(" · FAT32 has a 4 GiB per-file limit");
    }

    (kind, streams.clamp(1, MAX_DOWNLOAD_CONCURRENCY), reason)
}

fn is_fat32_fs(fs: &str) -> bool {
    let lower = fs.to_ascii_lowercase();
    matches!(lower.as_str(), "msdos" | "vfat" | "fat32" | "fat")
}

/// Installer-only storage probe: inspects OS mount metadata (`DiskKind`,
/// removable flag, filesystem, free space) and runs a tiny 2 MiB synchronous
/// `NamedTempFile` write+fsync probe (cleaned up immediately) to measure real
/// sustained write speed on the target drive and choose safe download
/// concurrency.
///
/// NOTE: Never call this from `usbuddy-runtime` (which enforces zero-footprint
/// read-only probing via [`probe_drive_read_speed`]).
pub fn probe_storage_profile(drive_root: &Path, host_mem: MemorySnapshot) -> StorageProfile {
    let canonical = drive_root
        .canonicalize()
        .unwrap_or_else(|_| drive_root.to_path_buf());

    let disks = Disks::new_with_refreshed_list();
    let matched_disk = disks
        .list()
        .iter()
        .filter(|d| canonical.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len());

    let (disk_kind, is_removable, mount_point, file_system, available_bytes) = match matched_disk {
        Some(d) => (
            d.kind(),
            d.is_removable(),
            Some(d.mount_point().to_path_buf()),
            Some(d.file_system().to_string_lossy().to_string()),
            Some(d.available_space()),
        ),
        None => (DiskKind::Unknown(-1), false, None, None, None),
    };

    let write_mb_per_sec = probe_drive_write_speed(&canonical);
    let read_mb_per_sec = if write_mb_per_sec.is_none() {
        probe_drive_read_speed(&canonical).mb_per_sec
    } else {
        None
    };

    let cpu_threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let (kind, recommended_concurrency, reason) = compute_download_concurrency(
        disk_kind,
        is_removable,
        write_mb_per_sec,
        read_mb_per_sec,
        file_system.as_deref(),
        host_mem,
        cpu_threads,
    );
    let has_4gb_file_limit = file_system.as_deref().is_some_and(is_fat32_fs);

    StorageProfile {
        kind,
        is_removable,
        mount_point,
        file_system,
        available_bytes,
        write_mb_per_sec,
        read_mb_per_sec,
        recommended_concurrency,
        reason,
        has_4gb_file_limit,
    }
}

/// Checks whether `drive_root` is currently mounted and accessible.
///
/// On macOS/Windows, unmounting or pulling a USB drive removes `/Volumes/<name>`
/// or the drive letter immediately (`!drive_root.is_dir()`). On Linux, `umount`
/// can leave an empty mountpoint directory behind; when `expected_mount` is a
/// known non-root removable mountpoint (or under `/Volumes`, `/media`, `/run/media`,
/// `/mnt`), we also verify the mountpoint is still present in the OS mount table.
pub fn is_storage_mounted(
    drive_root: &Path,
    expected_mount: Option<&Path>,
    is_removable: bool,
) -> bool {
    if !drive_root.is_dir() {
        return false;
    }
    // Verify the directory can still be opened (catches stale/hung mount FDs on pull).
    if std::fs::read_dir(drive_root).is_err() {
        return false;
    }

    let check_mount = if let Some(mp) = expected_mount {
        let is_root = mp == Path::new("/") || mp.as_os_str().is_empty();
        (is_removable || looks_like_removable_mount(mp)) && !is_root
    } else {
        looks_like_removable_mount(drive_root)
    };

    if check_mount {
        let disks = Disks::new_with_refreshed_list();
        if let Some(mp) = expected_mount {
            return disks.list().iter().any(|d| d.mount_point() == mp);
        }
        let canonical = drive_root
            .canonicalize()
            .unwrap_or_else(|_| drive_root.to_path_buf());
        // If under /Volumes/<x> or /media/... check that a non-root disk owns it.
        return disks.list().iter().any(|d| {
            let mp = d.mount_point();
            mp != Path::new("/") && canonical.starts_with(mp)
        });
    }

    true
}

fn looks_like_removable_mount(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.starts_with("/Volumes/")
        || s.starts_with("/media/")
        || s.starts_with("/run/media/")
        || s.starts_with("/mnt/")
}

/// Writes 2 MiB to a temporary file inside `drive_root`, flushes to physical
/// media (`sync_all`), measures sustained MB/s, and deletes the temp file.
fn probe_drive_write_speed(drive_root: &Path) -> Option<f64> {
    if !drive_root.is_dir() {
        return None;
    }
    let mut tmp = tempfile::NamedTempFile::new_in(drive_root).ok()?;
    disable_os_read_cache(tmp.as_file());
    let chunk = vec![0xA5u8; CHUNK_SIZE];
    let start = Instant::now();
    let mut written = 0usize;
    while written < WRITE_PROBE_BYTES {
        tmp.write_all(&chunk).ok()?;
        written += chunk.len();
    }
    tmp.as_file().sync_all().ok()?;
    let elapsed = start.elapsed().as_secs_f64();
    drop(tmp);
    if elapsed <= 0.0 {
        return None;
    }
    let mb_per_sec = (written as f64 / (1024.0 * 1024.0)) / elapsed;
    Some((mb_per_sec * 10.0).round() / 10.0)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GpuBackend {
    Metal,
    Cuda,
    Vulkan,
    Rocm,
    Cpu,
    Unknown,
}

impl GpuBackend {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Metal => "Metal",
            Self::Cuda => "CUDA",
            Self::Vulkan => "Vulkan",
            Self::Rocm => "ROCm",
            Self::Cpu => "CPU",
            Self::Unknown => "Unknown",
        }
    }
}

/// Inspects a single `llama-server` stderr log line and returns the hardware
/// backend if the line announces a GPU/accelerator device or CPU-only offload.
pub fn detect_backend_from_llama_log(line: &str) -> Option<GpuBackend> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("ggml_metal_init")
        || lower.contains("load_backend: loaded metal")
        || (lower.contains("offloaded") && lower.contains("metal"))
    {
        return Some(GpuBackend::Metal);
    }
    if lower.contains("ggml_cuda_init")
        || lower.contains("load_backend: loaded cuda")
        || lower.contains("using cuda")
    {
        return Some(GpuBackend::Cuda);
    }
    if lower.contains("ggml_vulkan")
        || lower.contains("load_backend: loaded vulkan")
        || lower.contains("using vulkan")
    {
        return Some(GpuBackend::Vulkan);
    }
    if lower.contains("ggml_hip")
        || lower.contains("rocm")
        || lower.contains("load_backend: loaded rocm")
    {
        return Some(GpuBackend::Rocm);
    }
    if lower.contains("offloaded 0/") || lower.contains("load_backend: loaded cpu") {
        return Some(GpuBackend::Cpu);
    }
    None
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn classifies_speed_tiers() {
        let slow = DriveSpeedReport::classify(25.0, 1_000_000);
        assert_eq!(slow.tier, DriveSpeedTier::Usb2Slow);
        assert!(slow.warning.is_some());

        let usb3 = DriveSpeedReport::classify(120.0, 1_000_000);
        assert_eq!(usb3.tier, DriveSpeedTier::Usb3Standard);
        assert!(usb3.warning.is_none());

        let nvme = DriveSpeedReport::classify(850.0, 1_000_000);
        assert_eq!(nvme.tier, DriveSpeedTier::FastSsd);
    }

    #[test]
    fn probes_drive_without_writing() {
        let dir = tempdir().unwrap();
        let models = dir.path().join("models");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::write(models.join("sample.gguf"), vec![0x42u8; 512 * 1024]).unwrap();

        let report = probe_drive_read_speed(dir.path());
        assert!(report.mb_per_sec.is_some());
        assert_eq!(report.bytes_sampled, 512 * 1024);
    }

    #[test]
    fn detects_gpu_backends_from_llama_logs() {
        assert_eq!(
            detect_backend_from_llama_log("ggml_metal_init: found device Apple M3 Max"),
            Some(GpuBackend::Metal)
        );
        assert_eq!(
            detect_backend_from_llama_log("ggml_cuda_init: found 1 CUDA devices"),
            Some(GpuBackend::Cuda)
        );
        assert_eq!(
            detect_backend_from_llama_log("load_backend: loaded Vulkan backend"),
            Some(GpuBackend::Vulkan)
        );
        assert_eq!(
            detect_backend_from_llama_log("llm_load_tensors: offloaded 0/33 layers to GPU"),
            Some(GpuBackend::Cpu)
        );
    }

    #[test]
    fn computes_safe_download_concurrency_from_storage_and_host() {
        const GIB: u64 = 1_073_741_824;
        let laptop = MemorySnapshot {
            total_bytes: 16 * GIB,
            available_bytes: 12 * GIB,
        };
        let pi4 = MemorySnapshot {
            total_bytes: 4 * GIB,
            available_bytes: 3 * GIB,
        };

        let (kind, n, _) = compute_download_concurrency(
            DiskKind::HDD,
            false,
            Some(140.0),
            None,
            Some("ext4"),
            laptop,
            8,
        );
        assert_eq!(kind, StorageKind::Hdd);
        assert_eq!(n, 1);

        let (kind, n, _) = compute_download_concurrency(
            DiskKind::Unknown(-1),
            true,
            Some(14.0),
            None,
            Some("exfat"),
            laptop,
            8,
        );
        assert_eq!(kind, StorageKind::RemovableSlow);
        assert_eq!(n, 1);

        let (kind, n, _) = compute_download_concurrency(
            DiskKind::Unknown(-1),
            true,
            Some(75.0),
            None,
            Some("exfat"),
            laptop,
            8,
        );
        assert_eq!(kind, StorageKind::RemovableUsb3);
        assert_eq!(n, 2);

        let (kind, n, _) = compute_download_concurrency(
            DiskKind::SSD,
            true,
            Some(650.0),
            None,
            Some("apfs"),
            laptop,
            8,
        );
        assert_eq!(kind, StorageKind::FastSsd);
        assert_eq!(n, 4);

        let (_, n_pi4, _) = compute_download_concurrency(
            DiskKind::SSD,
            true,
            Some(650.0),
            None,
            Some("ext4"),
            pi4,
            4,
        );
        assert_eq!(n_pi4, 2);

        let (_, n_dual, _) = compute_download_concurrency(
            DiskKind::SSD,
            false,
            Some(650.0),
            None,
            Some("ext4"),
            laptop,
            2,
        );
        assert_eq!(n_dual, 1);
    }

    #[test]
    fn probes_storage_profile_on_tempdir() {
        let dir = tempdir().unwrap();
        let mem = MemorySnapshot {
            total_bytes: 16 * 1_073_741_824,
            available_bytes: 12 * 1_073_741_824,
        };
        let profile = probe_storage_profile(dir.path(), mem);
        assert!(profile.write_mb_per_sec.is_some());
        assert!((1..=MAX_DOWNLOAD_CONCURRENCY).contains(&profile.recommended_concurrency));
    }

    #[test]
    fn detects_missing_or_unmounted_drive_root() {
        let dir = tempdir().unwrap();
        let path = dir.path().to_path_buf();
        assert!(is_storage_mounted(&path, None, false));
        // Simulating an unmounted removable mountpoint that no longer exists in OS mount table.
        assert!(!is_storage_mounted(
            &path,
            Some(Path::new("/Volumes/USBUDDY_GHOST_NOT_MOUNTED")),
            true
        ));
        drop(dir);
        // Once the directory disappears (macOS/Windows unmount or pull), returns false.
        assert!(!is_storage_mounted(&path, None, false));
    }
}
