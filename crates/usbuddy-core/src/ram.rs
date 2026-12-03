use serde::{Deserialize, Serialize};
use sysinfo::System;

/// KV-cache precision passed to `llama-server` (`-ctk` / `-ctv`).
/// Quantizing KV cache cuts context memory roughly in half (`q8_0`) or to a
/// quarter (`q4_0`), letting 16 GB hosts run 16k–32k coding contexts safely
/// without relaxing the anti-swap Red band gate.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum KvCacheType {
    #[default]
    F16,
    Q8_0,
    Q4_0,
}

impl KvCacheType {
    /// Multiplier applied to F16 `kv_bytes_per_token`.
    pub fn memory_scale(self) -> f64 {
        match self {
            Self::F16 => 1.0,
            Self::Q8_0 => 0.55,
            Self::Q4_0 => 0.30,
        }
    }

    pub fn scaled_kv_bytes_per_token(self, f16_bytes_per_token: u64) -> u64 {
        ((f16_bytes_per_token as f64) * self.memory_scale()).ceil() as u64
    }

    /// CLI arguments to pass to `llama-server` when non-default.
    pub fn llama_server_args(self) -> &'static [&'static str] {
        match self {
            Self::F16 => &[],
            Self::Q8_0 => &["--flash-attn", "on", "-ctk", "q8_0", "-ctv", "q8_0"],
            Self::Q4_0 => &["--flash-attn", "on", "-ctk", "q4_0", "-ctv", "q4_0"],
        }
    }
}

/// Estimated KV-cache memory cost per context token, in bytes.
/// Derived from llama.cpp defaults: 128 KiB per token at full precision.
pub const KV_BYTES_PER_TOKEN_DEFAULT: u64 = 131_072;

/// Heuristic pre-download KV-cache bytes/token estimate when the GGUF header
/// is not yet on disk (e.g. installer catalog preview). Once downloaded,
/// `usbuddy-runtime` reads the exact `kv_bytes_per_token_f16()` from GGUF.
pub fn estimate_kv_bytes_per_token_from_size(model_bytes: u64) -> u64 {
    if model_bytes <= 2_000_000_000 {
        32_768
    } else if model_bytes <= 6_000_000_000 {
        65_536
    } else {
        KV_BYTES_PER_TOKEN_DEFAULT
    }
}

/// Minimum host RAM headroom required to avoid the red band on 8 GB+ hosts (1 GiB).
/// On constrained 4 GB SBCs (e.g. Raspberry Pi 4), scales proportionally to 15%
/// of total RAM (~614 MiB on 4 GB) so sub-1.5 GB edge models fit safely without
/// risking swap, while 4B+ models are still refused.
const RED_BAND_HEADROOM_BYTES: i64 = 1_073_741_824;

/// Minimum host RAM headroom for a green band result on 8 GB+ hosts (3 GiB).
/// Scales to 30% of total RAM (~1.2 GiB) on < 8 GB SBCs.
const YELLOW_BAND_HEADROOM_BYTES: i64 = 3_221_225_472;

const SBC_TOTAL_RAM_THRESHOLD_BYTES: u64 = 8 * 1_073_741_824;

fn headroom_thresholds(snapshot: MemorySnapshot) -> (i64, i64) {
    if snapshot.total_bytes > 0 && snapshot.total_bytes < SBC_TOTAL_RAM_THRESHOLD_BYTES {
        let total = snapshot.total_bytes as f64;
        let red = ((total * 0.15) as i64).min(RED_BAND_HEADROOM_BYTES);
        let yellow = ((total * 0.30) as i64).min(YELLOW_BAND_HEADROOM_BYTES);
        (red, yellow)
    } else {
        (RED_BAND_HEADROOM_BYTES, YELLOW_BAND_HEADROOM_BYTES)
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct MemorySnapshot {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct RamEstimateInput {
    pub model_bytes: u64,
    pub context_tokens: u32,
    pub kv_bytes_per_token: u64,
    pub runtime_overhead_bytes: u64,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FitBand {
    Green,
    Yellow,
    Red,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct RamDecision {
    pub band: FitBand,
    pub required_bytes: u64,
    pub remaining_bytes: i64,
    pub host_headroom_bytes: i64,
    pub margin_ratio: f64,
}

pub fn detect_memory() -> MemorySnapshot {
    let mut system = System::new();
    system.refresh_memory();
    MemorySnapshot {
        total_bytes: system.total_memory(),
        available_bytes: system.available_memory(),
    }
}

pub fn assess_fit(snapshot: MemorySnapshot, input: RamEstimateInput) -> RamDecision {
    let required_bytes = input
        .model_bytes
        .saturating_add(u64::from(input.context_tokens) * input.kv_bytes_per_token)
        .saturating_add(input.runtime_overhead_bytes);
    let remaining_bytes = snapshot.available_bytes as i64 - required_bytes as i64;
    let margin_ratio = if required_bytes == 0 {
        1.0
    } else {
        remaining_bytes.max(0) as f64 / required_bytes as f64
    };
    let host_headroom_bytes = remaining_bytes;
    let (red_floor, yellow_floor) = headroom_thresholds(snapshot);
    let band = if remaining_bytes < 0 || host_headroom_bytes < red_floor {
        FitBand::Red
    } else if margin_ratio < 0.2 || host_headroom_bytes < yellow_floor {
        FitBand::Yellow
    } else {
        FitBand::Green
    };

    RamDecision {
        band,
        required_bytes,
        remaining_bytes,
        host_headroom_bytes,
        margin_ratio,
    }
}

/// Evaluates whether multiple resident models (for example, a main chat model
/// paired with a speculative-decoding draft model or a FIM autocomplete slot)
/// fit simultaneously without risking swap-to-disk leaks.
pub fn assess_combined_fit(snapshot: MemorySnapshot, inputs: &[RamEstimateInput]) -> RamDecision {
    let required_bytes = inputs.iter().fold(0u64, |acc, input| {
        acc.saturating_add(input.model_bytes)
            .saturating_add(u64::from(input.context_tokens) * input.kv_bytes_per_token)
            .saturating_add(input.runtime_overhead_bytes)
    });
    let remaining_bytes = snapshot.available_bytes as i64 - required_bytes as i64;
    let margin_ratio = if required_bytes == 0 {
        1.0
    } else {
        remaining_bytes.max(0) as f64 / required_bytes as f64
    };
    let host_headroom_bytes = remaining_bytes;
    let (red_floor, yellow_floor) = headroom_thresholds(snapshot);
    let band = if remaining_bytes < 0 || host_headroom_bytes < red_floor {
        FitBand::Red
    } else if margin_ratio < 0.2 || host_headroom_bytes < yellow_floor {
        FitBand::Yellow
    } else {
        FitBand::Green
    };

    RamDecision {
        band,
        required_bytes,
        remaining_bytes,
        host_headroom_bytes,
        margin_ratio,
    }
}

#[cfg(test)]
mod tests {
    use super::{FitBand, MemorySnapshot, RamEstimateInput, assess_fit};

    #[test]
    fn assigns_green_yellow_red_bands() {
        let input = RamEstimateInput {
            model_bytes: 4_000_000_000,
            context_tokens: 4_096,
            kv_bytes_per_token: 131_072,
            runtime_overhead_bytes: 500_000_000,
        };
        let green = assess_fit(
            MemorySnapshot {
                total_bytes: 16_000_000_000,
                available_bytes: 10_000_000_000,
            },
            input,
        );
        assert_eq!(green.band, FitBand::Green);

        let yellow = assess_fit(
            MemorySnapshot {
                total_bytes: 8_000_000_000,
                available_bytes: 6_200_000_000,
            },
            input,
        );
        assert_eq!(yellow.band, FitBand::Yellow);

        let red = assess_fit(
            MemorySnapshot {
                total_bytes: 8_000_000_000,
                available_bytes: 4_000_000_000,
            },
            input,
        );
        assert_eq!(red.band, FitBand::Red);
    }

    #[test]
    fn raspberry_pi_4_4gb_allows_sub_2b_and_refuses_4b_plus() {
        const GIB: u64 = 1_073_741_824;
        let pi4 = MemorySnapshot {
            total_bytes: 4 * GIB,
            available_bytes: (2.9 * GIB as f64) as u64,
        };
        // Qwen 3.5 0.8B (532 MB) -> Green
        let tiny = assess_fit(
            pi4,
            RamEstimateInput {
                model_bytes: 532_517_120,
                context_tokens: 4_096,
                kv_bytes_per_token: 32_768,
                runtime_overhead_bytes: 512 * 1024 * 1024,
            },
        );
        assert_eq!(tiny.band, FitBand::Green);

        // Qwen 3.5 2B (1.28 GB) -> Yellow (or Green), never Red!
        let two_b = assess_fit(
            pi4,
            RamEstimateInput {
                model_bytes: 1_280_835_840,
                context_tokens: 4_096,
                kv_bytes_per_token: 32_768,
                runtime_overhead_bytes: 512 * 1024 * 1024,
            },
        );
        assert_ne!(two_b.band, FitBand::Red);

        // Qwen 3.5 4B (2.74 GB) -> Red (must refuse on 4 GB Pi 4!)
        let four_b = assess_fit(
            pi4,
            RamEstimateInput {
                model_bytes: 2_740_937_888,
                context_tokens: 4_096,
                kv_bytes_per_token: 65_536,
                runtime_overhead_bytes: 512 * 1024 * 1024,
            },
        );
        assert_eq!(four_b.band, FitBand::Red);
    }
}
