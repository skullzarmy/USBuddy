//! Portable local voice engines (STT & TTS), curated voice packs, and
//! installer setup profiles (`ChatOnTheGo`, `HomeAssistant`, `AllInOne`).
//!
//! Every voice engine is a standalone native binary that lives inside the
//! versioned shadow tree (`versions/<ver>/bin/<os>-<arch>/voice/<engine>/`),
//! and every voice model lives in the shared `models/voice/<model-id>/`
//! folder at the drive root. Zero Python, zero host installation, zero
//! runtime writes to the USB drive.
//!
//! Supported engines:
//! - **Whistle** (Cactus Compute `4.2.2`): 16.9 MB CPU-native STT with
//!   dynamic keyword biasing across 7 languages (Apache-2.0).
//! - **whisper.cpp** (`b5907`): classic GGML Whisper STT (`tiny.en`, `base.en`,
//!   `small.en`, `large-v3-turbo-q5_0`).
//! - **Piper** (`2023.11.14-2`): fast neural ONNX TTS, ideal for Raspberry Pi
//!   and Home Assistant voice replies.
//! - **sherpa-onnx** (`v2.0.3`): single native C++ ONNX runner that powers
//!   **Kokoro TTS** (11–53 voices), **Moonshine STT**, and **SenseVoice STT**
//!   across all 6 desktop/SBC targets.

use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    atomic::atomic_write_string,
    download::{DownloadProgress, download_verified_with_progress},
    engine::EngineTarget,
    error::{Result, UsbBuddyError},
    hash::sha256_file,
    layout::DriveLayout,
};

pub const CACTUS_TAG: &str = "4.2.2";
pub const WHISPER_CPP_TAG: &str = "b5907";
pub const PIPER_TAG: &str = "2023.11.14-2";
pub const SHERPA_ONNX_TAG: &str = "v2.0.3";

pub const DEFAULT_WYOMING_STT_PORT: u16 = 10300;
pub const DEFAULT_WYOMING_TTS_PORT: u16 = 10200;

/// Single toggle for marking Home Assistant appliance & Wyoming features as
/// experimental across CLI, TUI, and GUI until live hardware testing completes.
/// Flip to `false` to graduate Home Assistant out of experimental in one place.
pub const HA_EXPERIMENTAL: bool = true;
pub const HA_EXPERIMENTAL_BADGE: &str = "Experimental";

/// High-level installation intent chosen in the installer (CLI / TUI / GUI).
///
/// Persisted in `.usbuddy/drive-profile.toml` (plain text, auditable) so both
/// the installer and the runtime know what the stick was built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum DriveProfile {
    /// Portable desktop/laptop chat stick: launches browser chat UI, optional
    /// Whistle/Whisper microphone input in the chat box.
    #[default]
    ChatOnTheGo,
    /// Headless Home Assistant appliance stick (Raspberry Pi / Linux server):
    /// no browser UI, exposes Ollama API + Wyoming STT & TTS for Assist.
    HomeAssistant,
    /// Co-branded USBuddy × Mimir local meeting & call notes appliance
    /// (https://github.com/skullzarmy/Mimir) — 100% local Fathom alternative
    /// powered by Whistle AI (`whistle.cact`) + local LLM summarization.
    MimirMeetings,
    /// Desktop Chat + Mimir Meeting Notes + headless Home Assistant on one stick.
    AllInOne,
}

impl DriveProfile {
    pub const ALL: [Self; 4] = [
        Self::ChatOnTheGo,
        Self::HomeAssistant,
        Self::MimirMeetings,
        Self::AllInOne,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::ChatOnTheGo => "chat-on-the-go",
            Self::HomeAssistant => "home-assistant",
            Self::MimirMeetings => "mimir-meetings",
            Self::AllInOne => "all-in-one",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ChatOnTheGo => "Chat on the Go",
            Self::HomeAssistant => {
                if HA_EXPERIMENTAL {
                    "Home Assistant Appliance (Experimental)"
                } else {
                    "Home Assistant Appliance"
                }
            }
            Self::MimirMeetings => "USBuddy × Mimir (Meeting Notes)",
            Self::AllInOne => {
                if HA_EXPERIMENTAL {
                    "All-in-One (Chat + Mimir + HA Experimental)"
                } else {
                    "All-in-One (Chat + Mimir + HA)"
                }
            }
        }
    }

    pub fn is_experimental(self) -> bool {
        HA_EXPERIMENTAL && matches!(self, Self::HomeAssistant | Self::AllInOne)
    }

    pub fn summary(self) -> &'static str {
        match self {
            Self::ChatOnTheGo => {
                "Portable desktop/laptop chat UI with optional local speech input (Whistle)."
            }
            Self::HomeAssistant => {
                "Headless Pi / server stick: Ollama LLM + Wyoming STT (Whistle/Whisper) + TTS (Piper/Kokoro)."
            }
            Self::MimirMeetings => {
                "100% local Fathom alternative: pairs with Mimir + Whistle AI for zero-telemetry meeting summaries & action items."
            }
            Self::AllInOne => {
                "Desktop browser chat + Mimir meeting notes + headless Home Assistant Ollama/Wyoming server."
            }
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "chat" | "chat-on-the-go" | "desktop" => Some(Self::ChatOnTheGo),
            "ha" | "homeassistant" | "home-assistant" | "headless" => Some(Self::HomeAssistant),
            "mimir" | "mimir-meetings" | "meetings" | "fathom" => Some(Self::MimirMeetings),
            "all" | "all-in-one" | "both" => Some(Self::AllInOne),
            _ => None,
        }
    }

    /// Recommended voice engines for this profile.
    pub fn recommended_voice_engines(self) -> &'static [VoiceEngineKind] {
        match self {
            Self::ChatOnTheGo | Self::MimirMeetings => &[VoiceEngineKind::Whistle],
            Self::HomeAssistant | Self::AllInOne => {
                &[VoiceEngineKind::Whistle, VoiceEngineKind::Piper]
            }
        }
    }

    /// Recommended voice & tool-router models for this profile.
    pub fn recommended_voice_models(self) -> &'static [&'static str] {
        match self {
            Self::ChatOnTheGo | Self::MimirMeetings => &["whistle-multilingual"],
            Self::HomeAssistant | Self::AllInOne => &[
                "whistle-multilingual",
                "needle3",
                "piper-en-us-lessac-medium",
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriveProfileConfig {
    pub profile: DriveProfile,
    #[serde(default)]
    pub headless_default: bool,
    #[serde(default)]
    pub enable_homeassistant: bool,
    #[serde(default)]
    pub enable_voice_input: bool,
    #[serde(default)]
    pub enable_mimir: bool,
}

impl DriveProfileConfig {
    pub fn for_profile(profile: DriveProfile) -> Self {
        match profile {
            DriveProfile::ChatOnTheGo => Self {
                profile,
                headless_default: false,
                enable_homeassistant: false,
                enable_voice_input: true,
                enable_mimir: false,
            },
            DriveProfile::HomeAssistant => Self {
                profile,
                headless_default: true,
                enable_homeassistant: true,
                enable_voice_input: true,
                enable_mimir: false,
            },
            DriveProfile::MimirMeetings => Self {
                profile,
                headless_default: false,
                enable_homeassistant: false,
                enable_voice_input: true,
                enable_mimir: true,
            },
            DriveProfile::AllInOne => Self {
                profile,
                headless_default: false,
                enable_homeassistant: true,
                enable_voice_input: true,
                enable_mimir: true,
            },
        }
    }

    pub fn load(layout: &DriveLayout) -> Self {
        let path = layout.drive_profile_path();
        if let Ok(raw) = fs::read_to_string(&path)
            && let Ok(parsed) = toml::from_str::<Self>(&raw)
        {
            return parsed;
        }
        Self::for_profile(DriveProfile::ChatOnTheGo)
    }

    pub fn save(&self, layout: &DriveLayout) -> Result<()> {
        let body = toml::to_string_pretty(self)
            .map_err(|e| UsbBuddyError::InvalidState(format!("serialize drive profile: {e}")))?;
        atomic_write_string(&layout.drive_profile_path(), &body)
    }
}

/// How USBuddy responds on Turn 2 of a Home Assistant Assist tool-call loop
/// after Needle 3 triggers a device action and HA returns the tool result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum NeedleReplyMode {
    /// Loop the tool result into `llama-server` for a natural spoken reply
    /// (falls back to fast confirmation when no LLM is installed).
    #[default]
    ChatLlm,
    /// Skip waking the LLM and return an instant crisp confirmation straight
    /// to Piper/Kokoro TTS (ideal for 2–4 GB Raspberry Pi setups).
    FastConfirm,
}

/// Persisted voice, Needle 3 router & Wyoming port preferences (`.usbuddy/voice-prefs.toml`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoicePrefs {
    #[serde(default)]
    pub active_stt_model: Option<String>,
    #[serde(default)]
    pub active_tts_model: Option<String>,
    #[serde(default)]
    pub tts_speaker_id: u32,
    #[serde(default = "default_stt_port")]
    pub wyoming_stt_port: u16,
    #[serde(default = "default_tts_port")]
    pub wyoming_tts_port: u16,
    /// Optional keyword biasing list passed to Whistle (e.g. Home Assistant
    /// entity/room names).
    #[serde(default)]
    pub whistle_keywords: Vec<String>,
    /// Opt-in experimental fast-path: when true and `needle3` is installed,
    /// Home Assistant `/api/chat` turns with `tools` try Needle 3 before
    /// falling back to `llama-server`. Defaults to `false` (HA's built-in
    /// "Prefer handling commands locally" matcher handles standard intents
    /// in ~50 ms without extra prefill overhead).
    #[serde(default)]
    pub needle_fast_path: bool,
    /// Minimum calibrated Needle 3 confidence (`0.0..=1.0`) required to short-circuit
    /// a Home Assistant tool call instead of escalating to `llama-server`.
    #[serde(default = "default_needle_confidence")]
    pub needle_min_confidence: f32,
    /// Backend reply behavior after Home Assistant executes a Needle 3 tool call.
    #[serde(default)]
    pub needle_reply_mode: NeedleReplyMode,
}

fn default_stt_port() -> u16 {
    DEFAULT_WYOMING_STT_PORT
}

fn default_tts_port() -> u16 {
    DEFAULT_WYOMING_TTS_PORT
}

fn default_needle_confidence() -> f32 {
    0.65
}

impl Default for VoicePrefs {
    fn default() -> Self {
        Self {
            active_stt_model: None,
            active_tts_model: None,
            tts_speaker_id: 0,
            wyoming_stt_port: DEFAULT_WYOMING_STT_PORT,
            wyoming_tts_port: DEFAULT_WYOMING_TTS_PORT,
            whistle_keywords: Vec::new(),
            needle_fast_path: false,
            needle_min_confidence: 0.65,
            needle_reply_mode: NeedleReplyMode::ChatLlm,
        }
    }
}

impl VoicePrefs {
    pub fn load(layout: &DriveLayout) -> Self {
        let path = layout.voice_prefs_path();
        if let Ok(raw) = fs::read_to_string(&path)
            && let Ok(parsed) = toml::from_str::<Self>(&raw)
        {
            return parsed;
        }
        Self::default()
    }

    pub fn save(&self, layout: &DriveLayout) -> Result<()> {
        let body = toml::to_string_pretty(self)
            .map_err(|e| UsbBuddyError::InvalidState(format!("serialize voice prefs: {e}")))?;
        atomic_write_string(&layout.voice_prefs_path(), &body)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VoiceRole {
    Stt,
    Tts,
    /// Specialized on-device tool-calling & intent router (Needle 3).
    ToolRouter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VoiceEngineKind {
    /// Cactus Compute `libcactus` shared library (`4.2.2`) for Whistle STT & Needle 3 tool calling.
    Whistle,
    /// ggml-org/whisper.cpp native runner (`whisper-cli` / `whisper-cli.exe`).
    WhisperCpp,
    /// rhasspy/piper native ONNX TTS runner (`piper` / `piper.exe`).
    Piper,
    /// k2-fsa/sherpa-onnx native C++ ONNX runner (Kokoro TTS + Moonshine/SenseVoice STT).
    SherpaOnnx,
}

impl VoiceEngineKind {
    pub const ALL: [Self; 4] = [
        Self::Whistle,
        Self::WhisperCpp,
        Self::Piper,
        Self::SherpaOnnx,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Whistle => "whistle",
            Self::WhisperCpp => "whisper",
            Self::Piper => "piper",
            Self::SherpaOnnx => "sherpa-onnx",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Whistle => "Cactus Engine (Whistle STT + Needle 3 Tool Router)",
            Self::WhisperCpp => "whisper.cpp (GGML STT)",
            Self::Piper => "Piper (Neural ONNX TTS)",
            Self::SherpaOnnx => "sherpa-onnx (Kokoro TTS + Moonshine/SenseVoice STT)",
        }
    }

    pub fn roles(self) -> &'static [VoiceRole] {
        match self {
            Self::Whistle => &[VoiceRole::Stt, VoiceRole::ToolRouter],
            Self::WhisperCpp => &[VoiceRole::Stt],
            Self::Piper => &[VoiceRole::Tts],
            Self::SherpaOnnx => &[VoiceRole::Stt, VoiceRole::Tts],
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "whistle" | "cactus" | "needle" | "needle3" => Some(Self::Whistle),
            "whisper" | "whisper.cpp" | "whisper-cpp" => Some(Self::WhisperCpp),
            "piper" => Some(Self::Piper),
            "sherpa" | "sherpa-onnx" | "kokoro" | "moonshine" | "sensevoice" => {
                Some(Self::SherpaOnnx)
            }
            _ => None,
        }
    }

    pub fn supports_target(self, target: EngineTarget) -> bool {
        self.asset_spec(target).is_some()
    }

    pub fn primary_binary_name(self, target: EngineTarget) -> &'static str {
        let win = target.os == "windows";
        match self {
            Self::Whistle => match target.os {
                "macos" => "libcactus.dylib",
                "windows" => "libcactus.dll",
                _ => "libcactus.so",
            },
            Self::WhisperCpp => {
                if win {
                    "whisper-cli.exe"
                } else {
                    "whisper-cli"
                }
            }
            Self::Piper => {
                if win {
                    "piper.exe"
                } else {
                    "piper"
                }
            }
            Self::SherpaOnnx => {
                if win {
                    "sherpa-onnx-offline-tts.exe"
                } else {
                    "sherpa-onnx-offline-tts"
                }
            }
        }
    }

    pub fn stt_binary_name(self, target: EngineTarget) -> Option<&'static str> {
        let win = target.os == "windows";
        match self {
            Self::Whistle => Some(self.primary_binary_name(target)),
            Self::WhisperCpp => Some(self.primary_binary_name(target)),
            Self::Piper => None,
            Self::SherpaOnnx => Some(if win {
                "sherpa-onnx-offline.exe"
            } else {
                "sherpa-onnx-offline"
            }),
        }
    }

    pub fn tts_binary_name(self, target: EngineTarget) -> Option<&'static str> {
        match self {
            Self::Whistle | Self::WhisperCpp => None,
            Self::Piper | Self::SherpaOnnx => Some(self.primary_binary_name(target)),
        }
    }

    pub fn tool_router_binary_name(self, target: EngineTarget) -> Option<&'static str> {
        match self {
            Self::Whistle => Some(self.primary_binary_name(target)),
            _ => None,
        }
    }

    fn asset_spec(self, target: EngineTarget) -> Option<VoiceEngineAsset> {
        match self {
            Self::Whistle => {
                // Official Cactus 4.2.2 shared-library wheels (plain zip containing
                // `cactus/libcactus.{dylib,so,dll}`) — covers all 6 OS/arch targets
                // and powers both Whistle STT and Needle 3 tool calling via C FFI.
                let (whl, sha) = match target {
                    EngineTarget::MACOS_ARM64 => (
                        "cactus_runtime-4.2.2-py3-none-macosx_11_0_arm64.whl",
                        "093fc9d88ca1794d10a6e8e50435d013e2e18c25be571bdbda3da822a886c5a2",
                    ),
                    EngineTarget::MACOS_X64 => (
                        "cactus_runtime-4.2.2-py3-none-macosx_11_0_x86_64.whl",
                        "add603876b4ece34ec82ddc03c08d6f3514f927345f7b29347548e2215b7e2ad",
                    ),
                    EngineTarget::LINUX_X64 => (
                        "cactus_runtime-4.2.2-py3-none-manylinux2014_x86_64.whl",
                        "b4dd0d35c755825046cb35590f340d55acdae2b1521dccc571349049446a5944",
                    ),
                    EngineTarget::LINUX_ARM64 => (
                        "cactus_runtime-4.2.2-py3-none-manylinux2014_aarch64.whl",
                        "835f97473f618e9c78d0453c71bada103aa67cdae5f7b12b425414cf8e8bed7d",
                    ),
                    EngineTarget::WINDOWS_X64 => (
                        "cactus_runtime-4.2.2-py3-none-win_amd64.whl",
                        "cedadc582783275ca081971b3d83881bb4636d6e22e6c6311d4f37172f5ff4e2",
                    ),
                    EngineTarget::WINDOWS_ARM64 => (
                        "cactus_runtime-4.2.2-py3-none-win_arm64.whl",
                        "5d5dbb545690ca4860c9c682ceb5c13b91172f0d004a9455db483d79a22f8e92",
                    ),
                    _ => return None,
                };
                Some(VoiceEngineAsset {
                    url: format!(
                        "https://huggingface.co/Cactus-Compute/cactus/resolve/main/releases/{CACTUS_TAG}/python/{whl}"
                    ),
                    format: ArchiveFormat::Zip,
                    sha256: Some(sha),
                })
            }
            Self::WhisperCpp => {
                let (asset, fmt, sha) = match target {
                    EngineTarget::LINUX_X64 => (
                        "whisper-bin-ubuntu-x64.tar.gz",
                        ArchiveFormat::TarGz,
                        "a6199027fe5b4239c84171d2bca4c0ff44ec86a515494d5a39b237b212d429bd",
                    ),
                    EngineTarget::LINUX_ARM64 => (
                        "whisper-bin-ubuntu-arm64.tar.gz",
                        ArchiveFormat::TarGz,
                        "da2e86ac058e1db0281167355428665b82c0d92e4506d186a3894bec55ceefef",
                    ),
                    EngineTarget::WINDOWS_X64 => (
                        "whisper-bin-x64.zip",
                        ArchiveFormat::Zip,
                        "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b",
                    ),
                    EngineTarget::WINDOWS_ARM64 => (
                        "whisper-bin-win-cpu-arm64.zip",
                        ArchiveFormat::Zip,
                        "4e522946827dcbc517d3cd7ee8d6cfe760e8143076924ac8513622694aa3ccfd",
                    ),
                    _ => return None,
                };
                Some(VoiceEngineAsset {
                    url: format!(
                        "https://github.com/ggml-org/whisper.cpp/releases/download/{WHISPER_CPP_TAG}/{asset}"
                    ),
                    format: fmt,
                    sha256: Some(sha),
                })
            }
            Self::Piper => {
                let (asset, fmt) = match target {
                    EngineTarget::LINUX_ARM64 => {
                        ("piper_linux_aarch64.tar.gz", ArchiveFormat::TarGz)
                    }
                    EngineTarget::LINUX_X64 => ("piper_linux_x86_64.tar.gz", ArchiveFormat::TarGz),
                    EngineTarget::MACOS_ARM64 => {
                        ("piper_macos_aarch64.tar.gz", ArchiveFormat::TarGz)
                    }
                    EngineTarget::MACOS_X64 => ("piper_macos_x64.tar.gz", ArchiveFormat::TarGz),
                    EngineTarget::WINDOWS_X64 => ("piper_windows_amd64.zip", ArchiveFormat::Zip),
                    _ => return None,
                };
                Some(VoiceEngineAsset {
                    url: format!(
                        "https://github.com/rhasspy/piper/releases/download/{PIPER_TAG}/{asset}"
                    ),
                    format: fmt,
                    sha256: None,
                })
            }
            Self::SherpaOnnx => {
                let (asset, sha) = match target {
                    EngineTarget::LINUX_ARM64 => (
                        "sherpa-onnx-v2.0.3-linux-aarch64-shared-cpu.tar.bz2",
                        "c42748225180235bdd4ba10f8c4575b54beb8d5b26a5303bb3051026a0fe4e53",
                    ),
                    EngineTarget::LINUX_X64 => (
                        "sherpa-onnx-v2.0.3-linux-x64-shared.tar.bz2",
                        "615b1bf0140bf09051c15fde6579e48543696352ebd477217d2e69b49d9aec13",
                    ),
                    EngineTarget::MACOS_ARM64 => (
                        "sherpa-onnx-v2.0.3-osx-arm64-shared.tar.bz2",
                        "14afb4ed15dc4f376c69be5a795039824e47f5ffcfc2488556f796ecaf420d07",
                    ),
                    EngineTarget::MACOS_X64 => (
                        "sherpa-onnx-v2.0.3-osx-x64-shared.tar.bz2",
                        "8fdd4f2c4dcda061437f68b292ebee9f3be1f3ab0f533cbbd20be9730dae68f0",
                    ),
                    EngineTarget::WINDOWS_X64 => (
                        "sherpa-onnx-v2.0.3-win-x64-shared-MD-Release.tar.bz2",
                        "dd1eea0b1f88733aefebd8397412b7f17d00fa1d44140f4c69d11f060c0156d5",
                    ),
                    EngineTarget::WINDOWS_ARM64 => (
                        "sherpa-onnx-v2.0.3-win-arm64-shared-MD-Release.tar.bz2",
                        "8ef2ef398704a254aa46c2118ce23cae155ca44f56d7e407cf8d98a659c6b749",
                    ),
                    _ => return None,
                };
                Some(VoiceEngineAsset {
                    url: format!(
                        "https://github.com/k2-fsa/sherpa-onnx/releases/download/{SHERPA_ONNX_TAG}/{asset}"
                    ),
                    format: ArchiveFormat::TarBz2,
                    sha256: Some(sha),
                })
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchiveFormat {
    TarGz,
    TarBz2,
    Zip,
}

struct VoiceEngineAsset {
    url: String,
    format: ArchiveFormat,
    sha256: Option<&'static str>,
}

/// Curated voice model definition with verified SHA256 digest.
#[derive(Debug, Clone, Serialize)]
pub struct VoiceModelSpec {
    pub id: &'static str,
    pub display_name: &'static str,
    pub engine: VoiceEngineKind,
    pub role: VoiceRole,
    pub languages: &'static [&'static str],
    pub license: &'static str,
    pub size_bytes: u64,
    pub summary: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    /// Filename stored under `models/voice/<id>/` (or `""` for extracted archive dirs).
    pub primary_file: &'static str,
    /// Optional companion config file (e.g. Piper's `.onnx.json`).
    pub config_url: Option<&'static str>,
    pub config_file: Option<&'static str>,
    pub is_tar_bz2: bool,
}

/// Built-in curated voice model catalog covering Whistle, whisper.cpp,
/// Moonshine, SenseVoice, Piper, and Kokoro.
pub fn curated_voice_models() -> &'static [VoiceModelSpec] {
    &[
        // --- Tool Router: Needle 3 (Cactus Compute, runs on same libcactus as Whistle) ---
        VoiceModelSpec {
            id: "needle3",
            display_name: "Needle 3 (Cactus Compute Tool-Calling Router)",
            engine: VoiceEngineKind::Whistle,
            role: VoiceRole::ToolRouter,
            languages: &["en", "de", "fr", "es", "it", "nl", "pl"],
            license: "Apache-2.0",
            size_bytes: 35_335_380,
            summary: "35 MB CPU-native grammar-constrained tool caller (~30 ms on Pi) with calibrated confidence + refusal for Home Assistant Assist.",
            url: "https://huggingface.co/Cactus-Compute/needle3/resolve/main/needle3.cact",
            sha256: "c9d915eca282ed42d1a09b143b592adb4cc6744ffe2d294adf5cfc5548170c38",
            primary_file: "needle3.cact",
            config_url: None,
            config_file: None,
            is_tar_bz2: false,
        },
        // --- STT: Whistle (Cactus Compute) ---
        VoiceModelSpec {
            id: "whistle-multilingual",
            display_name: "Whistle (Cactus Compute, 7 langs)",
            engine: VoiceEngineKind::Whistle,
            role: VoiceRole::Stt,
            languages: &["en", "de", "fr", "es", "it", "nl", "pl"],
            license: "Apache-2.0",
            size_bytes: 16_919_407,
            summary: "Ultra-compact 16.9 MB CPU-native STT with keyword biasing — ideal for Raspberry Pi & Home Assistant.",
            url: "https://huggingface.co/Cactus-Compute/whistle/resolve/main/whistle.cact",
            sha256: "b6e02f048568ac5d01a2042556c658061e699acbc0aa2a1439f52f3d461dffeb",
            primary_file: "whistle.cact",
            config_url: None,
            config_file: None,
            is_tar_bz2: false,
        },
        // --- STT: whisper.cpp ---
        VoiceModelSpec {
            id: "whisper-tiny-en",
            display_name: "Whisper Tiny (English, GGML)",
            engine: VoiceEngineKind::WhisperCpp,
            role: VoiceRole::Stt,
            languages: &["en"],
            license: "MIT",
            size_bytes: 77_704_715,
            summary: "Fastest whisper.cpp English model (78 MB).",
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.en.bin",
            sha256: "921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f",
            primary_file: "ggml-tiny.en.bin",
            config_url: None,
            config_file: None,
            is_tar_bz2: false,
        },
        VoiceModelSpec {
            id: "whisper-base-en",
            display_name: "Whisper Base (English, GGML)",
            engine: VoiceEngineKind::WhisperCpp,
            role: VoiceRole::Stt,
            languages: &["en"],
            license: "MIT",
            size_bytes: 147_964_211,
            summary: "Balanced accuracy & speed for English commands (148 MB).",
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en.bin",
            sha256: "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002",
            primary_file: "ggml-base.en.bin",
            config_url: None,
            config_file: None,
            is_tar_bz2: false,
        },
        VoiceModelSpec {
            id: "whisper-small-en",
            display_name: "Whisper Small (English, GGML)",
            engine: VoiceEngineKind::WhisperCpp,
            role: VoiceRole::Stt,
            languages: &["en"],
            license: "MIT",
            size_bytes: 487_614_201,
            summary: "High-accuracy English STT for desktops & mini-PCs (488 MB).",
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en.bin",
            sha256: "c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d",
            primary_file: "ggml-small.en.bin",
            config_url: None,
            config_file: None,
            is_tar_bz2: false,
        },
        VoiceModelSpec {
            id: "whisper-large-v3-turbo-q5_0",
            display_name: "Whisper Large-v3 Turbo Q5 (Multilingual)",
            engine: VoiceEngineKind::WhisperCpp,
            role: VoiceRole::Stt,
            languages: &["en", "es", "fr", "de", "it", "ja", "zh", "pt", "ru"],
            license: "MIT",
            size_bytes: 574_041_195,
            summary: "Top-tier multilingual Whisper quantized to Q5_0 (574 MB).",
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
            sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
            primary_file: "ggml-large-v3-turbo-q5_0.bin",
            config_url: None,
            config_file: None,
            is_tar_bz2: false,
        },
        // --- STT: sherpa-onnx (Moonshine & SenseVoice) ---
        VoiceModelSpec {
            id: "moonshine-tiny-en",
            display_name: "Moonshine Tiny (English, sherpa-onnx)",
            engine: VoiceEngineKind::SherpaOnnx,
            role: VoiceRole::Stt,
            languages: &["en"],
            license: "MIT",
            size_bytes: 29_858_559,
            summary: "Fast 30 MB edge English STT running via sherpa-onnx on all 6 OS/arch targets.",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27.tar.bz2",
            sha256: "9ec31b342d8fa3240c3b81b8f82e1cf7e3ac467c93ca5a999b741d5887164f8d",
            primary_file: "",
            config_url: None,
            config_file: None,
            is_tar_bz2: true,
        },
        VoiceModelSpec {
            id: "sensevoice-multilingual",
            display_name: "SenseVoice Int8 (EN/ZH/JA/KO/YUE, sherpa-onnx)",
            engine: VoiceEngineKind::SherpaOnnx,
            role: VoiceRole::Stt,
            languages: &["en", "zh", "ja", "ko", "yue"],
            license: "Apache-2.0",
            size_bytes: 165_783_878,
            summary: "Ultra-fast multilingual non-autoregressive STT via sherpa-onnx (166 MB).",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09.tar.bz2",
            sha256: "7305f7905bfcf77fa0b39388a313f3da35c68d971661a65475b56fb2162c8e63",
            primary_file: "",
            config_url: None,
            config_file: None,
            is_tar_bz2: true,
        },
        // --- TTS: Piper ---
        VoiceModelSpec {
            id: "piper-en-us-lessac-medium",
            display_name: "Piper — Lessac (US English, Medium)",
            engine: VoiceEngineKind::Piper,
            role: VoiceRole::Tts,
            languages: &["en-US"],
            license: "MIT",
            size_bytes: 63_201_294,
            summary: "Clear, fast neural US English voice for Home Assistant (63 MB).",
            url: "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/lessac/medium/en_US-lessac-medium.onnx",
            sha256: "5efe09e69902187827af646e1a6e9d269dee769f9877d17b16b1b46eeaaf019f",
            primary_file: "en_US-lessac-medium.onnx",
            config_url: Some(
                "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/lessac/medium/en_US-lessac-medium.onnx.json",
            ),
            config_file: Some("en_US-lessac-medium.onnx.json"),
            is_tar_bz2: false,
        },
        VoiceModelSpec {
            id: "piper-en-us-amy-medium",
            display_name: "Piper — Amy (US English, Medium)",
            engine: VoiceEngineKind::Piper,
            role: VoiceRole::Tts,
            languages: &["en-US"],
            license: "MIT",
            size_bytes: 63_221_984,
            summary: "Natural conversational US English female voice (63 MB).",
            url: "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/amy/medium/en_US-amy-medium.onnx",
            sha256: "cf9ccdec59f05adee47173f6fb4d89e8b0c5f30c178748d2572fe4efd1d2724c",
            primary_file: "en_US-amy-medium.onnx",
            config_url: Some(
                "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/amy/medium/en_US-amy-medium.onnx.json",
            ),
            config_file: Some("en_US-amy-medium.onnx.json"),
            is_tar_bz2: false,
        },
        VoiceModelSpec {
            id: "piper-en-gb-alba-medium",
            display_name: "Piper — Alba (UK English, Medium)",
            engine: VoiceEngineKind::Piper,
            role: VoiceRole::Tts,
            languages: &["en-GB"],
            license: "MIT",
            size_bytes: 63_221_984,
            summary: "Warm Scottish/British English voice (63 MB).",
            url: "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_GB/alba/medium/en_GB-alba-medium.onnx",
            sha256: "1f9da809b6da1ef4190bb5dd6cce4f4af803274539e9cf9e0693085150bac3d7",
            primary_file: "en_GB-alba-medium.onnx",
            config_url: Some(
                "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_GB/alba/medium/en_GB-alba-medium.onnx.json",
            ),
            config_file: Some("en_GB-alba-medium.onnx.json"),
            is_tar_bz2: false,
        },
        // --- TTS: Kokoro (via sherpa-onnx) ---
        VoiceModelSpec {
            id: "kokoro-en-v0_19",
            display_name: "Kokoro Int8 (11 English Voices, sherpa-onnx)",
            engine: VoiceEngineKind::SherpaOnnx,
            role: VoiceRole::Tts,
            languages: &["en"],
            license: "Apache-2.0",
            size_bytes: 103_248_205,
            summary: "Expressive 82M-param Kokoro TTS quantized to int8 (103 MB, 11 voices, bundled espeak-ng data).",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kokoro-int8-en-v0_19.tar.bz2",
            sha256: "c9f0dd393615805b0bab050c340834d5e684e732aec91c0e860cd30e982c08bd",
            primary_file: "",
            config_url: None,
            config_file: None,
            is_tar_bz2: true,
        },
        VoiceModelSpec {
            id: "kokoro-multi-lang-v1_0",
            display_name: "Kokoro v1.0 Int8 (53 Multilingual Voices)",
            engine: VoiceEngineKind::SherpaOnnx,
            role: VoiceRole::Tts,
            languages: &["en", "es", "fr", "hi", "it", "ja", "pt", "zh"],
            license: "Apache-2.0",
            size_bytes: 132_353_410,
            summary: "Kokoro v1.0 multi-language int8 pack (132 MB, 53 voices via sherpa-onnx).",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kokoro-int8-multi-lang-v1_0.tar.bz2",
            sha256: "72c347230107ef8a31098ec4d468a605244beef5f1ed00db97efa13518800653",
            primary_file: "",
            config_url: None,
            config_file: None,
            is_tar_bz2: true,
        },
    ]
}

pub fn find_voice_model(id: &str) -> Option<&'static VoiceModelSpec> {
    curated_voice_models()
        .iter()
        .find(|m| m.id.eq_ignore_ascii_case(id.trim()))
}

#[derive(Debug, Clone, Serialize)]
pub struct VoiceEngineStatus {
    pub engine: VoiceEngineKind,
    pub display_name: &'static str,
    pub target: EngineTarget,
    pub supported: bool,
    pub installed: bool,
    pub binary_path: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstalledVoiceModel {
    pub id: String,
    pub display_name: String,
    pub engine: VoiceEngineKind,
    pub role: VoiceRole,
    pub languages: Vec<String>,
    pub size_bytes: u64,
    pub path: PathBuf,
}

/// Directory on the drive where a voice engine's binaries live for `(version, target)`.
pub fn voice_engine_dir(
    layout: &DriveLayout,
    version: &str,
    target: EngineTarget,
    engine: VoiceEngineKind,
) -> PathBuf {
    layout
        .version_dir(version)
        .join("bin")
        .join(target.dir_name())
        .join("voice")
        .join(engine.id())
}

/// Resolve the path to a voice engine's executable for a given role (`Stt` or `Tts`).
/// Searches the engine directory and one level of `bin/` subdirectory (for `sherpa-onnx`).
pub fn resolve_voice_binary(
    layout: &DriveLayout,
    version: &str,
    target: EngineTarget,
    engine: VoiceEngineKind,
    role: VoiceRole,
) -> Option<PathBuf> {
    let bin_name = match role {
        VoiceRole::Stt => engine.stt_binary_name(target)?,
        VoiceRole::Tts => engine.tts_binary_name(target)?,
        VoiceRole::ToolRouter => engine.tool_router_binary_name(target)?,
    };
    let dir = voice_engine_dir(layout, version, target, engine);
    let direct = dir.join(bin_name);
    if direct.is_file() {
        return Some(direct);
    }
    let nested = dir.join("bin").join(bin_name);
    if nested.is_file() {
        return Some(nested);
    }
    // Some archives unpack into a single top-level folder (e.g. `piper/piper`).
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let cand = p.join(bin_name);
                if cand.is_file() {
                    return Some(cand);
                }
                let cand_bin = p.join("bin").join(bin_name);
                if cand_bin.is_file() {
                    return Some(cand_bin);
                }
            }
        }
    }
    None
}

/// Report install status for every voice engine on the given `(version, target)`.
pub fn voice_engine_statuses(
    layout: &DriveLayout,
    version: &str,
    target: EngineTarget,
) -> Vec<VoiceEngineStatus> {
    VoiceEngineKind::ALL
        .iter()
        .copied()
        .map(|engine| {
            let role = engine.roles()[0];
            let found = resolve_voice_binary(layout, version, target, engine, role);
            let default_path = voice_engine_dir(layout, version, target, engine)
                .join(engine.primary_binary_name(target));
            VoiceEngineStatus {
                engine,
                display_name: engine.display_name(),
                target,
                supported: engine.supports_target(target),
                installed: found.is_some(),
                binary_path: found.unwrap_or(default_path),
            }
        })
        .collect()
}

/// Download, SHA256-verify, and install a voice engine binary into the
/// versioned shadow tree (`versions/<version>/bin/<target>/voice/<engine>/`).
pub fn install_voice_engine_with_progress(
    layout: &DriveLayout,
    version: &str,
    engine: VoiceEngineKind,
    target: EngineTarget,
    progress: impl FnMut(DownloadProgress),
) -> Result<PathBuf> {
    let asset = engine.asset_spec(target).ok_or_else(|| {
        UsbBuddyError::InvalidState(format!(
            "{} does not publish a prebuilt binary for {} (use sherpa-onnx or Whistle on this platform)",
            engine.display_name(),
            target.dir_name()
        ))
    })?;

    let dest_dir = voice_engine_dir(layout, version, target, engine);
    let parent = dest_dir
        .parent()
        .ok_or_else(|| UsbBuddyError::InvalidState("voice engine dir has no parent".into()))?;
    fs::create_dir_all(parent)?;

    let staging = parent.join(format!(".{}.tmp", engine.id()));
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    fs::create_dir_all(&staging)?;

    let tmp_archive = tempfile::NamedTempFile::new_in(parent)?;
    let _digest =
        download_verified_with_progress(&asset.url, tmp_archive.path(), asset.sha256, progress)?;

    match asset.format {
        ArchiveFormat::TarGz => {
            extract_tar_gz(tmp_archive.path(), &staging)?;
        }
        ArchiveFormat::TarBz2 => {
            extract_tar_bz2(tmp_archive.path(), &staging)?;
        }
        ArchiveFormat::Zip => {
            extract_zip(tmp_archive.path(), &staging)?;
        }
    }

    // Mark binaries executable across the extracted tree on Unix.
    mark_voice_binaries_executable(&staging);

    if dest_dir.exists() {
        fs::remove_dir_all(&dest_dir)?;
    }
    fs::rename(&staging, &dest_dir)?;

    let role = engine.roles()[0];
    resolve_voice_binary(layout, version, target, engine, role).ok_or_else(|| {
        UsbBuddyError::InvalidState(format!(
            "installed {} archive for {} but expected binary '{}' was not found",
            engine.id(),
            target.dir_name(),
            engine.primary_binary_name(target)
        ))
    })
}

/// Download and SHA256-verify a curated voice model into `models/voice/<id>/`.
pub fn download_voice_model_with_progress(
    layout: &DriveLayout,
    model_id: &str,
    progress: impl FnMut(DownloadProgress),
) -> Result<PathBuf> {
    let spec = find_voice_model(model_id).ok_or_else(|| {
        UsbBuddyError::InvalidState(format!(
            "unknown voice model '{model_id}'. Run `voice list` to see available models."
        ))
    })?;

    let voice_root = layout.voice_models_dir();
    fs::create_dir_all(&voice_root)?;

    let final_dir = voice_root.join(spec.id);
    let staging = voice_root.join(format!(".{}.tmp", spec.id));
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    fs::create_dir_all(&staging)?;

    if spec.is_tar_bz2 {
        let tmp_archive = tempfile::NamedTempFile::new_in(&voice_root)?;
        download_verified_with_progress(spec.url, tmp_archive.path(), Some(spec.sha256), progress)?;
        extract_tar_bz2(tmp_archive.path(), &staging)?;
    } else {
        let primary_dest = staging.join(spec.primary_file);
        download_verified_with_progress(spec.url, &primary_dest, Some(spec.sha256), progress)?;
        if let (Some(cfg_url), Some(cfg_file)) = (spec.config_url, spec.config_file) {
            let cfg_dest = staging.join(cfg_file);
            download_verified_with_progress(cfg_url, &cfg_dest, None, |_| {})?;
        }
    }

    if final_dir.exists() {
        fs::remove_dir_all(&final_dir)?;
    }
    fs::rename(&staging, &final_dir)?;
    Ok(final_dir)
}

pub fn remove_voice_model(layout: &DriveLayout, model_id: &str) -> Result<bool> {
    let dir = layout.voice_models_dir().join(model_id);
    if !dir.exists() {
        return Ok(false);
    }
    fs::remove_dir_all(&dir)?;
    Ok(true)
}

/// Verify a curated single-file voice model's SHA256 before launching inference.
/// For extracted multi-file archive packs (Kokoro, Moonshine, SenseVoice), verifies
/// the directory is non-empty and contains expected `.onnx` weights.
pub fn verify_voice_model(layout: &DriveLayout, model_id: &str) -> Result<PathBuf> {
    let spec = find_voice_model(model_id)
        .ok_or_else(|| UsbBuddyError::InvalidState(format!("unknown voice model '{model_id}'")))?;
    let dir = layout.voice_models_dir().join(spec.id);
    if !dir.is_dir() {
        return Err(UsbBuddyError::MissingPath(dir));
    }
    if spec.is_tar_bz2 {
        // Confirm at least one `.onnx` weight exists inside the extracted tree.
        let has_onnx = walkdir::WalkDir::new(&dir)
            .max_depth(3)
            .into_iter()
            .flatten()
            .any(|e| e.path().extension().and_then(|x| x.to_str()) == Some("onnx"));
        if !has_onnx {
            return Err(UsbBuddyError::InvalidState(format!(
                "voice model pack '{}' is missing .onnx weights",
                spec.id
            )));
        }
        Ok(dir)
    } else {
        let file = dir.join(spec.primary_file);
        if !file.is_file() {
            return Err(UsbBuddyError::MissingPath(file));
        }
        let actual = sha256_file(&file)?;
        if !actual.eq_ignore_ascii_case(spec.sha256) {
            return Err(UsbBuddyError::HashMismatch {
                expected: spec.sha256.to_string(),
                actual,
            });
        }
        Ok(file)
    }
}

/// Scan `models/voice/` and return all installed curated voice models.
pub fn installed_voice_models(layout: &DriveLayout) -> Vec<InstalledVoiceModel> {
    let root = layout.voice_models_dir();
    let mut out = Vec::new();
    for spec in curated_voice_models() {
        let dir = root.join(spec.id);
        if !dir.is_dir() {
            continue;
        }
        let present = if spec.is_tar_bz2 {
            walkdir::WalkDir::new(&dir)
                .max_depth(3)
                .into_iter()
                .flatten()
                .any(|e| e.path().extension().and_then(|x| x.to_str()) == Some("onnx"))
        } else {
            dir.join(spec.primary_file).is_file()
        };
        if present {
            let path = if spec.is_tar_bz2 {
                dir
            } else {
                dir.join(spec.primary_file)
            };
            out.push(InstalledVoiceModel {
                id: spec.id.to_string(),
                display_name: spec.display_name.to_string(),
                engine: spec.engine,
                role: spec.role,
                languages: spec.languages.iter().map(|s| (*s).to_string()).collect(),
                size_bytes: spec.size_bytes,
                path,
            });
        }
    }
    out
}

fn extract_tar_gz(archive: &Path, dest: &Path) -> Result<()> {
    let file = fs::File::open(archive)?;
    let gz = flate2::read::GzDecoder::new(file);
    let mut tar = tar::Archive::new(gz);
    safe_unpack_tar(&mut tar, dest)
}

fn extract_tar_bz2(archive: &Path, dest: &Path) -> Result<()> {
    let file = fs::File::open(archive)?;
    let bz = bzip2_rs::DecoderReader::new(file);
    let mut tar = tar::Archive::new(bz);
    safe_unpack_tar(&mut tar, dest)
}

fn safe_unpack_tar<R: Read>(tar: &mut tar::Archive<R>, dest: &Path) -> Result<()> {
    for entry in tar.entries()? {
        let mut entry = entry?;
        let rel = entry.path()?.into_owned();
        if rel.is_absolute()
            || rel
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            continue;
        }
        let out_path = dest.join(&rel);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let etype = entry.header().entry_type();
        if etype.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else if etype.is_file() {
            let mut out = fs::File::create(&out_path)?;
            io::copy(&mut entry, &mut out)?;
        }
    }
    Ok(())
}

fn extract_zip(archive: &Path, dest: &Path) -> Result<()> {
    let file = fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|e| UsbBuddyError::InvalidState(format!("invalid zip archive: {e}")))?;
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| UsbBuddyError::InvalidState(format!("zip entry {i}: {e}")))?;
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let out_path = dest.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = fs::File::create(&out_path)?;
            io::copy(&mut entry, &mut out)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn mark_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(0o755);
        let _ = fs::set_permissions(path, perms);
    }
}

#[cfg(not(unix))]
fn mark_executable(_path: &Path) {}

fn mark_voice_binaries_executable(root: &Path) {
    let names = [
        "cactus",
        "whisper-cli",
        "piper",
        "sherpa-onnx-offline",
        "sherpa-onnx-offline-tts",
    ];
    for entry in walkdir::WalkDir::new(root)
        .max_depth(4)
        .into_iter()
        .flatten()
    {
        if entry.file_type().is_file()
            && let Some(name) = entry.file_name().to_str()
            && names.contains(&name)
        {
            mark_executable(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curated_models_have_valid_sha256_and_unique_ids() {
        let mut seen = std::collections::BTreeSet::new();
        for m in curated_voice_models() {
            assert!(seen.insert(m.id), "duplicate voice model id {}", m.id);
            assert_eq!(m.sha256.len(), 64, "bad sha256 len for {}", m.id);
            assert!(
                m.sha256.chars().all(|c| c.is_ascii_hexdigit()),
                "non-hex sha256 for {}",
                m.id
            );
        }
        assert!(find_voice_model("whistle-multilingual").is_some());
        assert!(find_voice_model("needle3").is_some());
        assert!(find_voice_model("whisper-base-en").is_some());
        assert!(find_voice_model("piper-en-us-lessac-medium").is_some());
        assert!(find_voice_model("kokoro-en-v0_19").is_some());
        assert!(find_voice_model("moonshine-tiny-en").is_some());
    }

    #[test]
    fn drive_profile_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let layout = DriveLayout::new(dir.path());
        layout.initialize_structure("0.1.5").unwrap();

        let ha = DriveProfileConfig::for_profile(DriveProfile::HomeAssistant);
        assert!(ha.headless_default);
        assert!(ha.enable_homeassistant);
        ha.save(&layout).unwrap();

        let loaded = DriveProfileConfig::load(&layout);
        assert_eq!(loaded.profile, DriveProfile::HomeAssistant);
        assert!(loaded.headless_default);
    }

    #[test]
    fn voice_prefs_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let layout = DriveLayout::new(dir.path());
        layout.initialize_structure("0.1.5").unwrap();

        let prefs = VoicePrefs {
            active_stt_model: Some("whistle-multilingual".into()),
            active_tts_model: Some("piper-en-us-lessac-medium".into()),
            tts_speaker_id: 2,
            wyoming_stt_port: 10300,
            wyoming_tts_port: 10200,
            whistle_keywords: vec!["living room lamp".into(), "office fan".into()],
            ..Default::default()
        };
        prefs.save(&layout).unwrap();

        let loaded = VoicePrefs::load(&layout);
        assert_eq!(
            loaded.active_stt_model.as_deref(),
            Some("whistle-multilingual")
        );
        assert_eq!(
            loaded.active_tts_model.as_deref(),
            Some("piper-en-us-lessac-medium")
        );
        assert_eq!(loaded.whistle_keywords.len(), 2);
    }
}
