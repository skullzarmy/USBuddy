//! Non-destructive drive read-speed diagnostics and compute backend detection.
//!
//! Zero-footprint invariant: `probe_drive_read_speed` ONLY reads existing files
//! on the drive and never creates or modifies files during a runtime session.

use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    time::Instant,
};

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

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
}
