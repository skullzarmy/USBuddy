//! Recipe-driven Guided Installer Wizard for USBuddy.
//!
//! Instead of dumping users into a 28-model catalog, Guided Mode walks them
//! through four clear steps:
//!   1. Drive, Goal & Target Hardware
//!   2. Your Recipe — explicit Required vs Optional parts with curated choices,
//!      live hardware RAM fit computation, and plain-English pros & trade-offs
//!   3. Review & Install — itemized checklist + one-click install of everything
//!   4. Launch — ready-to-use stick instructions
//!
//! Users can switch freely between Guided Mode and Advanced Mode at any time
//! from the top of the left sidebar; both operate on the exact same drive state.

use std::collections::BTreeSet;

use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Stroke, Ui,
};
use usbuddy_core::{
    catalog::{Catalog, ModelEntry},
    compiled_version,
    engine::{
        AssetProgress, DEFAULT_LLAMA_TAG, DEFAULT_RUNTIME_RELEASE_BASE, EngineSelection,
        EngineTarget, install_engines_with_asset_progress,
        install_runtimes_from_release_with_asset_progress, report_status as engine_report_status,
    },
    layout::DriveLayout,
    ram::{FitBand, MemorySnapshot},
    voice::{
        DriveProfile, DriveProfileConfig, VoiceEngineKind, curated_voice_models,
        download_voice_model_with_progress, install_voice_engine_with_progress,
        installed_voice_models, voice_engine_statuses,
    },
};

use crate::{
    App, Job, Page, QueueStatus, RamPreviewTarget, VoiceTargetChoice, format_bytes,
    preview_model_fit,
    ui_kit::{
        ACCENT, ACCENT_BG, ACCENT_LIGHT, BG_CARD, BG_ROW, BG_ROW_SELECTED, BORDER, DANGER,
        DANGER_BG, PURPLE, PURPLE_BG, SUCCESS, SUCCESS_BG, TEXT_MUTED, TEXT_PRIMARY,
        TEXT_SECONDARY, WARNING, WARNING_BG, list_row, pill, primary_button, secondary_button,
        section_card, selectable_tile, wizard_footer,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UiMode {
    Guided,
    Advanced,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WizardStep {
    Start,   // 1. Drive, Goal & Target Hardware
    Recipe,  // 2. Required & Optional ingredients with pros/trade-offs
    Install, // 3. Itemized summary & one-click install
    Launch,  // 4. Ready to use
}

impl WizardStep {
    pub(crate) const ALL: [Self; 4] = [Self::Start, Self::Recipe, Self::Install, Self::Launch];

    pub(crate) fn number(self) -> &'static str {
        match self {
            Self::Start => "1",
            Self::Recipe => "2",
            Self::Install => "3",
            Self::Launch => "4",
        }
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Start => "Goal & Drive",
            Self::Recipe => "Your Recipe",
            Self::Install => "Review & Install",
            Self::Launch => "Launch",
        }
    }

    pub(crate) fn subtitle(self) -> &'static str {
        match self {
            Self::Start => "Stick, goal & hardware",
            Self::Recipe => "Pick models & options",
            Self::Install => "One-click install",
            Self::Launch => "Eject & run",
        }
    }
}

/// Live user selections for the Guided Mode recipe.
#[derive(Clone)]
pub(crate) struct WizardRecipe {
    pub(crate) portable_all_platforms: bool,
    pub(crate) primary_llm_id: Option<String>,
    pub(crate) include_coding: bool,
    pub(crate) coding_llm_id: Option<String>,
    pub(crate) include_unfiltered: bool,
    pub(crate) unfiltered_llm_id: Option<String>,
    pub(crate) include_compact_backup: bool,
    pub(crate) compact_backup_id: Option<String>,
    pub(crate) include_systemone: bool,
    pub(crate) systemone_id: String,
    pub(crate) include_needle: bool,
    pub(crate) include_stt: bool,
    pub(crate) stt_id: String,
    pub(crate) include_tts: bool,
    pub(crate) tts_id: String,
}

impl Default for WizardRecipe {
    fn default() -> Self {
        Self {
            portable_all_platforms: false,
            primary_llm_id: None,
            include_coding: false,
            coding_llm_id: None,
            include_unfiltered: false,
            unfiltered_llm_id: None,
            include_compact_backup: false,
            compact_backup_id: None,
            include_systemone: false,
            systemone_id: "laya-q8_0".into(),
            include_needle: false,
            include_stt: false,
            stt_id: "whistle-multilingual".into(),
            include_tts: false,
            tts_id: "piper-en-us-lessac-medium".into(),
        }
    }
}

impl WizardRecipe {
    /// Builds smart, hardware-appropriate defaults for a given goal + target
    /// hardware memory snapshot. Never recommends a model that fails `assess_fit`.
    pub(crate) fn defaults_for(
        profile: DriveProfile,
        target_mem: MemorySnapshot,
        catalog: Option<&Catalog>,
    ) -> Self {
        let primary = catalog.and_then(|cat| {
            primary_llm_candidates(profile, target_mem, cat)
                .into_iter()
                .find(|c| c.recommended)
                .or_else(|| {
                    primary_llm_candidates(profile, target_mem, cat)
                        .into_iter()
                        .next()
                })
                .map(|c| c.id)
        });
        let coding = catalog.and_then(|cat| {
            coding_llm_candidates(target_mem, cat)
                .into_iter()
                .next()
                .map(|c| c.id)
        });
        let unfiltered = catalog.and_then(|cat| {
            unfiltered_llm_candidates(target_mem, cat)
                .into_iter()
                .next()
                .map(|c| c.id)
        });
        let compact = catalog.and_then(|cat| {
            cat.models
                .iter()
                .find(|m| m.id == "qwen3.5-2b-q4_k_m" || m.id == "lfm2.5-1.2b-instruct-q4_k_m")
                .map(|m| m.id.clone())
        });

        let is_low_ram = target_mem.total_bytes > 0 && target_mem.total_bytes <= 5 * 1_073_741_824;

        match profile {
            DriveProfile::HomeAssistant => Self {
                portable_all_platforms: false,
                primary_llm_id: primary,
                include_coding: false,
                coding_llm_id: coding,
                include_unfiltered: false,
                unfiltered_llm_id: unfiltered,
                include_compact_backup: false,
                compact_backup_id: compact,
                include_systemone: true,
                systemone_id: "laya-q8_0".into(),
                include_needle: false,
                include_stt: true,
                stt_id: "whistle-multilingual".into(),
                include_tts: true,
                tts_id: if is_low_ram {
                    "piper-en-us-lessac-medium".into()
                } else {
                    "kokoro-en-v0_19".into()
                },
            },
            DriveProfile::ChatOnTheGo => Self {
                portable_all_platforms: false,
                primary_llm_id: primary,
                include_coding: false,
                coding_llm_id: coding,
                include_unfiltered: false,
                unfiltered_llm_id: unfiltered,
                include_compact_backup: false,
                compact_backup_id: compact,
                include_systemone: false,
                systemone_id: "laya-q8_0".into(),
                include_needle: false,
                include_stt: true,
                stt_id: "whistle-multilingual".into(),
                include_tts: false,
                tts_id: "piper-en-us-lessac-medium".into(),
            },
            DriveProfile::MimirMeetings => Self {
                portable_all_platforms: false,
                primary_llm_id: primary,
                include_coding: false,
                coding_llm_id: coding,
                include_unfiltered: false,
                unfiltered_llm_id: unfiltered,
                include_compact_backup: false,
                compact_backup_id: compact,
                include_systemone: false,
                systemone_id: "laya-q8_0".into(),
                include_needle: false,
                include_stt: true,
                stt_id: "whistle-multilingual".into(),
                include_tts: false,
                tts_id: "piper-en-us-lessac-medium".into(),
            },
            DriveProfile::AllInOne => Self {
                portable_all_platforms: true,
                primary_llm_id: primary,
                include_coding: true,
                coding_llm_id: coding,
                include_unfiltered: false,
                unfiltered_llm_id: unfiltered,
                include_compact_backup: true,
                compact_backup_id: compact,
                include_systemone: true,
                systemone_id: "laya-q8_0".into(),
                include_needle: false,
                include_stt: true,
                stt_id: "whistle-multilingual".into(),
                include_tts: true,
                tts_id: "piper-en-us-lessac-medium".into(),
            },
        }
    }

    /// Returns deduplicated LLM catalog IDs selected in this recipe.
    pub(crate) fn selected_llm_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut push_unique = |id: &str| {
            if !out.iter().any(|x| x == id) {
                out.push(id.to_string());
            }
        };
        if let Some(id) = &self.primary_llm_id {
            push_unique(id);
        }
        if self.include_compact_backup
            && let Some(id) = &self.compact_backup_id
        {
            push_unique(id);
        }
        if self.include_coding
            && let Some(id) = &self.coding_llm_id
        {
            push_unique(id);
        }
        if self.include_unfiltered
            && let Some(id) = &self.unfiltered_llm_id
        {
            push_unique(id);
        }
        if self.include_systemone {
            push_unique(&self.systemone_id);
        }
        out
    }

    /// Returns deduplicated voice/tool model IDs selected in this recipe.
    pub(crate) fn selected_voice_ids(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.include_needle {
            out.push("needle3".into());
        }
        if self.include_stt {
            out.push(self.stt_id.clone());
        }
        if self.include_tts {
            out.push(self.tts_id.clone());
        }
        out
    }
}

struct RecipeCandidate {
    id: String,
    name: String,
    size_bytes: u64,
    fit_band: FitBand,
    fit_hover: String,
    pros: &'static str,
    tradeoff: &'static str,
    recommended: bool,
}

fn make_candidate(
    model: &ModelEntry,
    target_mem: MemorySnapshot,
    target_label: &str,
    pros: &'static str,
    tradeoff: &'static str,
    recommended: bool,
) -> RecipeCandidate {
    let total = model.size_bytes + model.mmproj.as_ref().map_or(0, |mp| mp.size_bytes);
    let decision = preview_model_fit(model, target_mem);
    let headroom = if decision.remaining_bytes >= 0 {
        format!("{} headroom", format_bytes(decision.remaining_bytes as u64))
    } else {
        format!(
            "{} over available RAM",
            format_bytes((-decision.remaining_bytes) as u64)
        )
    };
    RecipeCandidate {
        id: model.id.clone(),
        name: model.display_name.clone(),
        size_bytes: total,
        fit_band: decision.band,
        fit_hover: format!(
            "Est. {} required / {} available ({headroom}) on {target_label}",
            format_bytes(decision.required_bytes),
            format_bytes(target_mem.available_bytes),
        ),
        pros,
        tradeoff,
        recommended,
    }
}

/// Curated primary LLM options whose shortlist adapts to the target hardware's
/// ACTUAL computed `assess_fit()` capacity — never suggesting a model that
/// fails the anti-swap Red band.
fn primary_llm_candidates(
    profile: DriveProfile,
    target_mem: MemorySnapshot,
    catalog: &Catalog,
) -> Vec<RecipeCandidate> {
    // Ordered preference table per tier: (id, pros, tradeoff)
    let pool: &[(&str, &str, &str)] = match profile {
        DriveProfile::MimirMeetings => &[
            (
                "qwen3.5-9b-q4_k_m",
                "Long context & structured action-item extraction for 60+ min meetings; includes vision.",
                "Needs ~6.5 GiB RAM; slower on thin-and-light CPU-only laptops.",
            ),
            (
                "gemma-4-12b-it-q4_k_m",
                "Richest prose & cleanest executive meeting summaries; includes vision.",
                "Heavier (~8.2 GiB on disk, ~9.5 GiB RAM); slower on 16 GB machines.",
            ),
            (
                "qwen3.5-4b-q4_k_m",
                "Fast summaries on 8 GB laptops with plenty of headroom while calls run.",
                "Less nuanced on dense multi-speaker transcripts than 9B–12B.",
            ),
            (
                "qwen3.5-2b-q4_k_m",
                "Best reasoning & JSON structure that fits constrained 4 GB hardware.",
                "Short meeting chunks only; slower on Pi-class CPUs.",
            ),
            (
                "lfm2.5-1.2b-instruct-q4_k_m",
                "Fast ARM CPU speed with wide RAM headroom.",
                "Basic summaries compared to 4B+ models.",
            ),
        ],
        _ => &[
            (
                "qwen3.5-9b-q4_k_m",
                "Best all-around daily assistant: strong reasoning, tool calling, and vision.",
                "Needs ~6.5 GiB RAM; overkill if you only want instant 4 GB SBC responses.",
            ),
            (
                "gemma-4-12b-it-q4_k_m",
                "Strongest writing quality & general knowledge in the 12B class; includes vision.",
                "Larger download (~8.2 GiB) and slower on laptops without GPU acceleration.",
            ),
            (
                "qwen3.5-4b-q4_k_m",
                "Fast responses on 8 GB laptops & Pi 5; still supports vision & tool calling.",
                "Less depth on hard reasoning tasks than 9B–12B.",
            ),
            (
                "phi-4-mini-instruct-q4_k_m",
                "Crisp instruction following & fast CPU tokens on 8 GB machines.",
                "Text-only (no image/camera vision support).",
            ),
            (
                "qwen3.5-2b-q4_k_m",
                "Compact reasoning & JSON tool accuracy for tight 8 GB hosts.",
                "Simpler conversation quality than 7B–9B models on a LAN GPU box.",
            ),
            (
                "lfm2.5-1.2b-instruct-q4_k_m",
                "Fastest ARM CPU token speed & generous free RAM alongside Home Assistant OS.",
                "Simpler general conversation quality than 2B+ models.",
            ),
            (
                "qwen3.5-0.8b-q4_k_m",
                "Ultra-small (508 MiB), loads almost instantly with maximum OS headroom.",
                "Basic chat quality — best paired with Needle 3 for smart-home commands.",
            ),
        ],
    };

    let mut fitting: Vec<RecipeCandidate> = Vec::new();
    for &(id, pros, tradeoff) in pool {
        if let Some(m) = catalog.models.iter().find(|m| m.id == id) {
            let cand = make_candidate(m, target_mem, "target", pros, tradeoff, false);
            if cand.fit_band != FitBand::Red {
                fitting.push(cand);
                if fitting.len() >= 3 {
                    break;
                }
            }
        }
    }
    if let Some(first) = fitting.first_mut() {
        first.recommended = true;
    }
    fitting
}

fn coding_llm_candidates(target_mem: MemorySnapshot, catalog: &Catalog) -> Vec<RecipeCandidate> {
    let pool: &[(&str, &str, &str)] = &[
        (
            "qwen3-coder-30b-a3b-instruct-q4_k_m",
            "30B MoE (only 3B active/token) — flagship local agentic coding speed & quality.",
            "Large 17.3 GiB download; needs 24–32+ GiB RAM.",
        ),
        (
            "devstral-small-2-24b-instruct-q4_k_m",
            "Mistral's dedicated multi-file agentic coder tuned for Continue / Cline / Roo Code.",
            "14.2 GiB download; needs 24+ GiB RAM.",
        ),
        (
            "qwen2.5-coder-7b-instruct-q4_k_m",
            "Battle-tested 7B code specialist that fits comfortably on 8–16 GB laptops.",
            "Smaller context & weaker multi-file planning than 24B–30B coders.",
        ),
    ];
    let mut out = Vec::new();
    for &(id, pros, tradeoff) in pool {
        if let Some(m) = catalog.models.iter().find(|m| m.id == id) {
            let c = make_candidate(m, target_mem, "target", pros, tradeoff, false);
            if c.fit_band != FitBand::Red {
                out.push(c);
            }
        }
    }
    if let Some(first) = out.first_mut() {
        first.recommended = true;
    }
    out
}

fn unfiltered_llm_candidates(
    target_mem: MemorySnapshot,
    catalog: &Catalog,
) -> Vec<RecipeCandidate> {
    let pool: &[(&str, &str, &str)] = &[
        (
            "dolphin-3.0-llama3.1-8b-q4_k_m",
            "Minimally-aligned 8B general model — strong quality with minimal refusals.",
            "4.6 GiB download; needs 8–16 GB RAM.",
        ),
        (
            "qwen3-30b-a3b-abliterated-q4_k_m",
            "Fast 30B-A3B MoE with refusal direction removed.",
            "17.3 GiB download; needs 24–32+ GiB RAM.",
        ),
        (
            "gemma-2-2b-it-abliterated-q4_k_m",
            "Compact 1.6 GiB abliterated model that fits 4–8 GB devices.",
            "Smaller 2B knowledge base than 8B+ models.",
        ),
    ];
    let mut out = Vec::new();
    for &(id, pros, tradeoff) in pool {
        if let Some(m) = catalog.models.iter().find(|m| m.id == id) {
            let c = make_candidate(m, target_mem, "target", pros, tradeoff, false);
            if c.fit_band != FitBand::Red {
                out.push(c);
                if out.len() >= 2 {
                    break;
                }
            }
        }
    }
    if let Some(first) = out.first_mut() {
        first.recommended = true;
    }
    out
}

struct VoiceChoiceInfo {
    id: &'static str,
    title: &'static str,
    size_label: &'static str,
    pros: &'static str,
    tradeoff: &'static str,
}

const STT_CHOICES: &[VoiceChoiceInfo] = &[
    VoiceChoiceInfo {
        id: "whistle-multilingual",
        title: "Whistle (7 languages)",
        size_label: "16 MiB",
        pros: "Fastest CPU transcription, tiny footprint, supports custom room/device keyword biasing.",
        tradeoff: "Slightly lower accuracy on noisy audio than larger Whisper models.",
    },
    VoiceChoiceInfo {
        id: "whisper-base-en",
        title: "Whisper Base (English)",
        size_label: "141 MiB",
        pros: "Higher English accuracy on varied accents and background noise.",
        tradeoff: "9× larger & heavier on CPU; no keyword biasing.",
    },
    VoiceChoiceInfo {
        id: "moonshine-tiny-en",
        title: "Moonshine Tiny (English)",
        size_label: "96 MiB",
        pros: "Fast ONNX English recognition designed for low-latency commands.",
        tradeoff: "English only; uses sherpa-onnx runtime.",
    },
];

const TTS_CHOICES: &[VoiceChoiceInfo] = &[
    VoiceChoiceInfo {
        id: "piper-en-us-lessac-medium",
        title: "Piper — Lessac (US English)",
        size_label: "60 MiB",
        pros: "Fast, reliable real-time CPU speech synthesis.",
        tradeoff: "Single voice; slightly more synthetic than Kokoro.",
    },
    VoiceChoiceInfo {
        id: "piper-en-gb-alba-medium",
        title: "Piper — Alba (UK English)",
        size_label: "60 MiB",
        pros: "Fast real-time British English voice.",
        tradeoff: "Single voice.",
    },
    VoiceChoiceInfo {
        id: "kokoro-en-v0_19",
        title: "Kokoro Int8 (11 English voices)",
        size_label: "106 MiB",
        pros: "Much more natural studio-grade voices with 11 speaker options.",
        tradeoff: "Heavier CPU cost — best on a Linux LAN host, Pi 5, or desktop.",
    },
];

const SYSTEMONE_CHOICES: &[VoiceChoiceInfo] = &[
    VoiceChoiceInfo {
        id: "laya-q8_0",
        title: "Laya Q8_0 (Text decisions)",
        size_label: "580 MiB",
        pros: "Zero-token Yes/No & scoring decisions for HA automations; tiny & fast.",
        tradeoff: "Text-only (cannot inspect camera snapshots).",
    },
    VoiceChoiceInfo {
        id: "liquid-d1-omni-600m-q8_0",
        title: "Liquid d1-omni 600M (Camera + Audio)",
        size_label: "970 MiB",
        pros: "Inspects live Home Assistant camera frames & audio clips (e.g. 'is a package on the porch?').",
        tradeoff: "Larger download (~970 MiB with multimodal projector).",
    },
];

impl App {
    pub(crate) fn sync_wizard_recipe_defaults(&mut self) {
        let effective = self.ram_preview.effective_memory(self.memory);
        self.wizard_recipe =
            WizardRecipe::defaults_for(self.drive_profile, effective, self.catalog.as_ref());
    }

    // ----------------------------------------------------------------
    // Guided Mode — Step 1: Goal, Hardware & Drive
    // ----------------------------------------------------------------

    pub(crate) fn render_wizard_start(&mut self, ui: &mut Ui) {
        self.render_update_banner(ui);

        // Card 1: What are you building?
        section_card(
            ui,
            "1. What are you building?",
            Some("We'll assemble a tailored recipe of required and optional parts for your goal."),
            |_| {},
            |ui| {
                let avail = ui.available_width();
                let cols = if avail >= 520.0 { 2 } else { 1 };
                let gap = 12.0;
                let tile_w = if cols == 2 {
                    ((avail - gap) / 2.0 - 30.0).max(180.0)
                } else {
                    (avail - 30.0).max(180.0)
                };

                let mut picked_prof: Option<DriveProfile> = None;
                for (row_idx, row) in DriveProfile::ALL.chunks(cols).enumerate() {
                    if row_idx > 0 {
                        ui.add_space(10.0);
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for &prof in row {
                            let selected = self.drive_profile == prof;
                            let exp_badge = prof.is_experimental().then_some("Experimental");
                            let tile_title = match prof {
                                DriveProfile::ChatOnTheGo => "Chat on the Go",
                                DriveProfile::HomeAssistant => "Home Assistant",
                                DriveProfile::MimirMeetings => "USBuddy × Mimir",
                                DriveProfile::AllInOne => "All-in-One",
                            };
                            let resp = selectable_tile(
                                ui,
                                ("wiz-mode", prof.id()),
                                tile_w,
                                selected,
                                tile_title,
                                exp_badge,
                                prof.summary(),
                            );
                            if resp.clicked() {
                                picked_prof = Some(prof);
                            }
                        }
                    });
                }

                if let Some(prof) = picked_prof {
                    self.drive_profile = prof;
                    self.selected_preset_id = None;
                    match prof {
                        DriveProfile::HomeAssistant => {
                            self.ram_preview = RamPreviewTarget::LinuxGpu16Gb;
                            self.voice_target = VoiceTargetChoice::Single(EngineTarget::LINUX_X64);
                        }
                        DriveProfile::ChatOnTheGo | DriveProfile::MimirMeetings => {
                            self.ram_preview = RamPreviewTarget::ThisHost;
                            self.voice_target = VoiceTargetChoice::Single(
                                EngineTarget::current_host().unwrap_or(EngineTarget::MACOS_ARM64),
                            );
                        }
                        DriveProfile::AllInOne => {
                            self.ram_preview = RamPreviewTarget::ThisHost;
                            self.voice_target = VoiceTargetChoice::AllPlatforms;
                        }
                    }
                    self.sync_wizard_recipe_defaults();
                    if let Some(layout) = self.layout().cloned() {
                        let _ = DriveProfileConfig::for_profile(prof).save(&layout);
                    }
                }
            },
        );

        ui.add_space(16.0);

        // Card 2: Where will this stick run?
        section_card(
            ui,
            "2. What hardware will run it?",
            Some(
                "Used to calculate RAM fit and only suggest models that actually run smoothly on your device.",
            ),
            |_| {},
            |ui| {
                let avail = ui.available_width();
                let gap = 10.0;
                let tile_w = ((avail - gap * 2.0) / 3.0 - 30.0).max(160.0);
                let host_gb = self.memory.available_bytes as f64 / 1_073_741_824.0;
                let host_summary = format!("~{host_gb:.1} GiB RAM free right now.");

                let targets: [(RamPreviewTarget, &str, String); 3] = [
                    (RamPreviewTarget::ThisHost, "This Computer", host_summary),
                    (
                        RamPreviewTarget::LinuxGpu16Gb,
                        "GPU / Apple Silicon LAN Host (16 GB+)",
                        "Recommended for HA Assist LLM + voice · discrete GPU (8+ GB VRAM) or Apple Silicon.".into(),
                    ),
                    (
                        RamPreviewTarget::Pi5_8Gb,
                        "HAOS / Pi / CPU-Only (Voice-Only)",
                        "Wyoming STT + TTS with HA's 50 ms built-in Assist · CPU LLMs are slow (optional).".into(),
                    ),
                ];

                let mut picked_hw: Option<RamPreviewTarget> = None;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (rt, title, summary) in &targets {
                        let selected = self.ram_preview == *rt;
                        if selectable_tile(
                            ui,
                            ("wiz-hw", title),
                            tile_w,
                            selected,
                            title,
                            None,
                            summary,
                        )
                        .clicked()
                        {
                            picked_hw = Some(*rt);
                        }
                    }
                });
                if let Some(rt) = picked_hw {
                    self.ram_preview = rt;
                    match rt {
                        RamPreviewTarget::LinuxGpu16Gb => {
                            self.voice_target = VoiceTargetChoice::Single(EngineTarget::LINUX_X64);
                        }
                        RamPreviewTarget::Pi5_8Gb => {
                            self.voice_target =
                                VoiceTargetChoice::Single(EngineTarget::LINUX_ARM64);
                        }
                        RamPreviewTarget::ThisHost => {
                            if self.drive_profile != DriveProfile::AllInOne {
                                self.voice_target = VoiceTargetChoice::Single(
                                    EngineTarget::current_host()
                                        .unwrap_or(EngineTarget::MACOS_ARM64),
                                );
                            }
                        }
                    }
                    self.sync_wizard_recipe_defaults();
                }
            },
        );

        ui.add_space(16.0);

        // Card 3: Target USB Drive
        self.render_drive_card(ui);

        let can_continue = self.layout().is_some();
        let (_, next) = wizard_footer(ui, None, Some(("Next: Build Your Recipe →", can_continue)));
        if next {
            // Ensure recipe has a valid primary pick for the current catalog/hardware.
            if self.wizard_recipe.primary_llm_id.is_none() {
                self.sync_wizard_recipe_defaults();
            }
            self.wizard_step = WizardStep::Recipe;
        }
    }

    // ----------------------------------------------------------------
    // Guided Mode — Step 2: Your Recipe (Required vs Optional + Trade-offs)
    // ----------------------------------------------------------------

    pub(crate) fn render_wizard_recipe(&mut self, ui: &mut Ui) {
        let Some(catalog) = self.catalog.clone() else {
            section_card(
                ui,
                "Your Recipe",
                Some("Loading model catalog…"),
                |_| {},
                |ui| {
                    if primary_button(ui, true, "Load Bundled Catalog").clicked() {
                        self.load_bundled_catalog_in_memory();
                        self.sync_wizard_recipe_defaults();
                    }
                },
            );
            return;
        };

        let effective_mem = self.ram_preview.effective_memory(self.memory);
        let profile = self.drive_profile;

        // Top context strip explaining the recipe
        let summary_title = format!(
            "Recipe for {} on {}",
            match profile {
                DriveProfile::ChatOnTheGo => "Chat on the Go",
                DriveProfile::HomeAssistant => "Home Assistant",
                DriveProfile::MimirMeetings => "USBuddy × Mimir",
                DriveProfile::AllInOne => "All-in-One",
            },
            self.ram_preview.label()
        );
        section_card(
            ui,
            &summary_title,
            Some(
                "Required parts make your stick work out of the box. Optional add-ons unlock extra capabilities — each shows its pros and trade-offs.",
            ),
            |ui| {
                if secondary_button(ui, true, "Browse all 28 models (Advanced)").clicked() {
                    self.ui_mode = UiMode::Advanced;
                    self.current_page = Page::Models;
                }
            },
            |ui| {
                // ---- REQUIRED PART 1: Core Engine & Runtime ----
                ui.horizontal(|ui| {
                    pill(ui, "Required", ACCENT_LIGHT, ACCENT_BG);
                    ui.label(
                        RichText::new("1. Engine & Portable Runtime")
                            .size(14.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                });
                ui.add_space(6.0);
                list_row(ui, false, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(if self.wizard_recipe.portable_all_platforms {
                                "Will install llama.cpp + USBuddy runtime for all 6 platforms (macOS, Linux, Raspberry Pi ARM64, Windows)."
                            } else {
                                match self.ram_preview {
                                    RamPreviewTarget::LinuxGpu16Gb => {
                                        "Will install llama.cpp + USBuddy runtime for Linux x64 LAN host + this machine."
                                    }
                                    RamPreviewTarget::Pi5_8Gb => {
                                        "Will install llama.cpp + USBuddy runtime for Raspberry Pi 5 (linux-arm64) + this machine."
                                    }
                                    RamPreviewTarget::ThisHost => {
                                        "Will install llama.cpp + USBuddy runtime for this computer."
                                    }
                                }
                            })
                            .size(12.5)
                            .color(TEXT_SECONDARY),
                        );
                    });
                    ui.add_space(4.0);
                    ui.checkbox(
                        &mut self.wizard_recipe.portable_all_platforms,
                        "Make stick portable across all 6 platforms (adds ~80 MiB so you can plug it into any Mac, PC, or Pi)",
                    );
                });

                ui.add_space(16.0);

                // ---- REQUIRED PART 2: Primary AI Model ----
                let llm_role_title = match profile {
                    DriveProfile::HomeAssistant => {
                        "2. Conversational LLM (answers questions & complex requests)"
                    }
                    DriveProfile::MimirMeetings => {
                        "2. Meeting Summarizer LLM (long-context notes & action items)"
                    }
                    _ => "2. Primary Chat Model",
                };
                ui.horizontal(|ui| {
                    pill(ui, "Required", ACCENT_LIGHT, ACCENT_BG);
                    ui.label(
                        RichText::new(llm_role_title)
                            .size(14.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                });
                ui.add_space(6.0);

                let primary_opts = primary_llm_candidates(profile, effective_mem, &catalog);
                let primary_missing_or_invalid = self.wizard_recipe.primary_llm_id.is_none()
                    || !primary_opts
                        .iter()
                        .any(|c| Some(&c.id) == self.wizard_recipe.primary_llm_id.as_ref());
                if primary_missing_or_invalid && let Some(first) = primary_opts.first() {
                    self.wizard_recipe.primary_llm_id = Some(first.id.clone());
                }

                for (idx, opt) in primary_opts.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(6.0);
                    }
                    let selected = self.wizard_recipe.primary_llm_id.as_deref() == Some(&opt.id);
                    if render_choice_row(
                        ui,
                        ("wiz-primary", &opt.id),
                        selected,
                        &opt.name,
                        &format_bytes(opt.size_bytes),
                        Some((opt.fit_band, &opt.fit_hover)),
                        opt.recommended,
                        opt.pros,
                        opt.tradeoff,
                    ) {
                        self.wizard_recipe.primary_llm_id = Some(opt.id.clone());
                    }
                }
            },
        );

        ui.add_space(16.0);

        // ---- OPTIONAL / VOICE / SPECIALIST ADD-ONS ----
        section_card(
            ui,
            "Optional Add-ons & Voice",
            Some(
                "Turn on only what you want. Each option explains what it unlocks and its resource trade-off.",
            ),
            |_| {},
            |ui| {
                // 1. Needle 3 Fast-Path Tool Router (featured for HA & AllInOne)
                if matches!(
                    profile,
                    DriveProfile::HomeAssistant | DriveProfile::AllInOne
                ) {
                    render_optional_toggle_row(
                        ui,
                        &mut self.wizard_recipe.include_needle,
                        "Fast Smart-Home Tool Router (Needle 3 · 34 MiB)",
                        Some("Recommended"),
                        "Handles 'turn off kitchen lights' in ~30 ms on CPU without waking the larger LLM.",
                        "Adds 34 MiB on disk and ~60 MiB RAM while running.",
                    );
                    ui.add_space(10.0);
                }

                // 2. Speech-to-Text (Voice Input)
                let stt_title = match profile {
                    DriveProfile::HomeAssistant => "Voice Input — Speech-to-Text (Wyoming STT)",
                    DriveProfile::MimirMeetings => "Meeting Transcription — Speech-to-Text",
                    _ => "Browser Microphone Dictation (Speech-to-Text)",
                };
                render_optional_toggle_row(
                    ui,
                    &mut self.wizard_recipe.include_stt,
                    stt_title,
                    matches!(
                        profile,
                        DriveProfile::HomeAssistant
                            | DriveProfile::MimirMeetings
                            | DriveProfile::AllInOne
                    )
                    .then_some("Recommended"),
                    "Speak to USBuddy or Home Assistant Assist completely offline (zero cloud audio).",
                    "Adds 16–141 MiB depending on model below.",
                );
                if self.wizard_recipe.include_stt {
                    ui.add_space(6.0);
                    ui.indent("stt-choices", |ui| {
                        for (i, ch) in STT_CHOICES.iter().enumerate() {
                            if i > 0 {
                                ui.add_space(5.0);
                            }
                            let sel = self.wizard_recipe.stt_id == ch.id;
                            if render_choice_row(
                                ui,
                                ("wiz-stt", ch.id),
                                sel,
                                ch.title,
                                ch.size_label,
                                None,
                                i == 0,
                                ch.pros,
                                ch.tradeoff,
                            ) {
                                self.wizard_recipe.stt_id = ch.id.to_string();
                            }
                        }
                    });
                }

                ui.add_space(10.0);

                // 3. Text-to-Speech (Voice Output — primarily HA & AllInOne)
                if matches!(
                    profile,
                    DriveProfile::HomeAssistant | DriveProfile::AllInOne
                ) {
                    render_optional_toggle_row(
                        ui,
                        &mut self.wizard_recipe.include_tts,
                        "Voice Output — Spoken Replies (Wyoming TTS)",
                        Some("Recommended"),
                        "Lets Home Assistant voice satellites speak responses back aloud locally.",
                        "Adds 60–106 MiB on disk; Piper is fastest on CPU, Kokoro sounds most natural.",
                    );
                    if self.wizard_recipe.include_tts {
                        ui.add_space(6.0);
                        ui.indent("tts-choices", |ui| {
                            for (i, ch) in TTS_CHOICES.iter().enumerate() {
                                if i > 0 {
                                    ui.add_space(5.0);
                                }
                                let sel = self.wizard_recipe.tts_id == ch.id;
                                if render_choice_row(
                                    ui,
                                    ("wiz-tts", ch.id),
                                    sel,
                                    ch.title,
                                    ch.size_label,
                                    None,
                                    i == 0,
                                    ch.pros,
                                    ch.tradeoff,
                                ) {
                                    self.wizard_recipe.tts_id = ch.id.to_string();
                                }
                            }
                        });
                    }
                    ui.add_space(10.0);

                    // 4. System-1 Decision Models (Laya / d1-omni)
                    render_optional_toggle_row(
                        ui,
                        &mut self.wizard_recipe.include_systemone,
                        "Automation Decision Engine (System-1 · Laya / d1-omni)",
                        None,
                        "Unlocks instant zero-token Yes/No & scoring for Home Assistant automations (e.g. camera package alerts).",
                        "Adds 580–970 MiB on disk; only loaded when automations call usbuddy.decide.",
                    );
                    if self.wizard_recipe.include_systemone {
                        ui.add_space(6.0);
                        ui.indent("sys1-choices", |ui| {
                            for (i, ch) in SYSTEMONE_CHOICES.iter().enumerate() {
                                if i > 0 {
                                    ui.add_space(5.0);
                                }
                                let sel = self.wizard_recipe.systemone_id == ch.id;
                                if render_choice_row(
                                    ui,
                                    ("wiz-sys1", ch.id),
                                    sel,
                                    ch.title,
                                    ch.size_label,
                                    None,
                                    i == 0,
                                    ch.pros,
                                    ch.tradeoff,
                                ) {
                                    self.wizard_recipe.systemone_id = ch.id.to_string();
                                }
                            }
                        });
                    }
                    ui.add_space(10.0);
                }

                // 5. Coding Specialist (when target hardware can fit at least one coder)
                let coder_opts = coding_llm_candidates(effective_mem, &catalog);
                if !coder_opts.is_empty()
                    && matches!(profile, DriveProfile::ChatOnTheGo | DriveProfile::AllInOne)
                {
                    render_optional_toggle_row(
                        ui,
                        &mut self.wizard_recipe.include_coding,
                        "Coding Specialist (for Continue, Cline, Roo Code, Claude Code)",
                        None,
                        "Adds a dedicated code-tuned model for USBuddy's local /v1 Editor Bridge.",
                        "Adds 4.4–17.3 GiB of USB storage space.",
                    );
                    if self.wizard_recipe.include_coding {
                        if self.wizard_recipe.coding_llm_id.is_none()
                            && let Some(first) = coder_opts.first()
                        {
                            self.wizard_recipe.coding_llm_id = Some(first.id.clone());
                        }
                        ui.add_space(6.0);
                        ui.indent("coder-choices", |ui| {
                            for (i, opt) in coder_opts.iter().enumerate() {
                                if i > 0 {
                                    ui.add_space(5.0);
                                }
                                let sel =
                                    self.wizard_recipe.coding_llm_id.as_deref() == Some(&opt.id);
                                if render_choice_row(
                                    ui,
                                    ("wiz-code", &opt.id),
                                    sel,
                                    &opt.name,
                                    &format_bytes(opt.size_bytes),
                                    Some((opt.fit_band, &opt.fit_hover)),
                                    opt.recommended,
                                    opt.pros,
                                    opt.tradeoff,
                                ) {
                                    self.wizard_recipe.coding_llm_id = Some(opt.id.clone());
                                }
                            }
                        });
                    }
                    ui.add_space(10.0);
                }

                // 6. Unfiltered / Minimally-Aligned Model
                let unf_opts = unfiltered_llm_candidates(effective_mem, &catalog);
                if !unf_opts.is_empty()
                    && matches!(profile, DriveProfile::ChatOnTheGo | DriveProfile::AllInOne)
                {
                    render_optional_toggle_row(
                        ui,
                        &mut self.wizard_recipe.include_unfiltered,
                        "Minimally-Aligned / Uncensored Model",
                        None,
                        "Adds an unfiltered local model for research, red-teaming, or creative writing without canned refusals.",
                        "Adds 1.6–4.6 GiB on disk; less polished safety formatting than aligned models.",
                    );
                    if self.wizard_recipe.include_unfiltered {
                        if self.wizard_recipe.unfiltered_llm_id.is_none()
                            && let Some(first) = unf_opts.first()
                        {
                            self.wizard_recipe.unfiltered_llm_id = Some(first.id.clone());
                        }
                        ui.add_space(6.0);
                        ui.indent("unf-choices", |ui| {
                            for (i, opt) in unf_opts.iter().enumerate() {
                                if i > 0 {
                                    ui.add_space(5.0);
                                }
                                let sel = self.wizard_recipe.unfiltered_llm_id.as_deref()
                                    == Some(&opt.id);
                                if render_choice_row(
                                    ui,
                                    ("wiz-unf", &opt.id),
                                    sel,
                                    &opt.name,
                                    &format_bytes(opt.size_bytes),
                                    Some((opt.fit_band, &opt.fit_hover)),
                                    opt.recommended,
                                    opt.pros,
                                    opt.tradeoff,
                                ) {
                                    self.wizard_recipe.unfiltered_llm_id = Some(opt.id.clone());
                                }
                            }
                        });
                    }
                }
            },
        );

        let (back, next) =
            wizard_footer(ui, Some("← Back"), Some(("Next: Review & Install →", true)));
        if back {
            self.wizard_step = WizardStep::Start;
        }
        if next {
            self.wizard_step = WizardStep::Install;
        }
    }

    // ----------------------------------------------------------------
    // Guided Mode — Step 3: Review & One-Click Install
    // ----------------------------------------------------------------

    pub(crate) fn render_wizard_install(&mut self, ui: &mut Ui) {
        let Some(layout) = self.layout().cloned() else {
            section_card(
                ui,
                "Review & Install",
                Some("Pick a USB drive on Step 1 first."),
                |_| {},
                |ui| {
                    if primary_button(ui, true, "← Go to Step 1").clicked() {
                        self.wizard_step = WizardStep::Start;
                    }
                },
            );
            return;
        };
        let Some(catalog) = self.catalog.clone() else {
            return;
        };

        let installed_llm_files: BTreeSet<String> = std::fs::read_dir(layout.models_dir())
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter_map(|e| e.file_name().to_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let installed_voice: BTreeSet<String> = installed_voice_models(&layout)
            .into_iter()
            .map(|m| m.id)
            .collect();
        let queued = self.queue.snapshot();

        // Compute missing LLMs, missing voice packs, and total bytes to download
        let llm_entries: Vec<ModelEntry> = self
            .wizard_recipe
            .selected_llm_ids()
            .iter()
            .filter_map(|id| catalog.models.iter().find(|m| &m.id == id).cloned())
            .collect();
        let voice_ids = self.wizard_recipe.selected_voice_ids();
        let voice_specs: Vec<_> = voice_ids
            .iter()
            .filter_map(|id| curated_voice_models().iter().find(|s| s.id == id.as_str()))
            .collect();

        let missing_llm_bytes: u64 = llm_entries
            .iter()
            .filter(|m| !installed_llm_files.contains(&m.file_name))
            .map(|m| m.size_bytes + m.mmproj.as_ref().map_or(0, |mp| mp.size_bytes))
            .sum();
        let missing_voice_bytes: u64 = voice_specs
            .iter()
            .filter(|s| !installed_voice.contains(s.id))
            .map(|s| s.size_bytes)
            .sum();
        let total_missing_bytes = missing_llm_bytes + missing_voice_bytes;

        let ready = self.readiness();
        let engine_needed = !ready.engine_ok || !ready.runtime_ok;
        let voice_version = layout
            .read_current()
            .map(|c| c.active)
            .unwrap_or_else(|_| compiled_version().to_string());
        let voice_status_target = self.voice_target.status_target();
        let voice_statuses = voice_engine_statuses(&layout, &voice_version, voice_status_target);
        let needed_voice_engines: Vec<VoiceEngineKind> = {
            let mut set = Vec::new();
            for s in &voice_specs {
                let already = voice_statuses
                    .iter()
                    .any(|st| st.engine == s.engine && st.installed);
                if !already && !set.contains(&s.engine) {
                    set.push(s.engine);
                }
            }
            set
        };

        let all_recipe_installed = !engine_needed
            && ready.drive_ok
            && missing_llm_bytes == 0
            && missing_voice_bytes == 0
            && needed_voice_engines.is_empty();

        // Active engine/voice progress bar & download queue cards right at top when running
        self.render_inline_engine_progress(ui);
        self.render_queue_card(ui);

        let mut start_install = false;

        section_card(
            ui,
            "Your Recipe Checklist",
            Some("Review everything that will be installed onto your USB drive."),
            |ui| {
                if all_recipe_installed {
                    pill(ui, "✓ Everything installed", SUCCESS, SUCCESS_BG);
                } else {
                    pill(
                        ui,
                        &format!("{} to download", format_bytes(total_missing_bytes)),
                        ACCENT_LIGHT,
                        ACCENT_BG,
                    );
                }
            },
            |ui| {
                // Storage & free space summary
                if let Some(p) = &self.storage_profile {
                    let avail = p
                        .available_bytes
                        .map(|b| format!("{} free", format_bytes(b)))
                        .unwrap_or_else(|| "unknown free space".into());
                    let streams = self.queue.max_concurrent();
                    ui.label(
                        RichText::new(format!(
                            "Target drive: {} ({avail}) · {streams} parallel stream(s)",
                            p.summary_badge()
                        ))
                        .size(12.0)
                        .color(TEXT_SECONDARY),
                    );
                    if p.has_4gb_file_limit
                        && llm_entries.iter().any(|m| m.size_bytes >= 4_294_967_295)
                    {
                        ui.add_space(4.0);
                        pill(
                            ui,
                            "Warning: FAT32 cannot hold models >= 4 GiB — reformat as exFAT or pick a smaller model",
                            DANGER,
                            DANGER_BG,
                        );
                    }
                    ui.add_space(10.0);
                }

                // Item 1: Drive & Engine
                list_row(ui, false, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(if self.wizard_recipe.portable_all_platforms {
                                "Core Engine & Portable Runtime (all 6 platforms)"
                            } else {
                                "Core Engine & Runtime (llama.cpp + usbuddy-runtime)"
                            })
                            .size(13.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ready.drive_ok && ready.engine_ok && ready.runtime_ok {
                                pill(ui, "✓ Ready", SUCCESS, SUCCESS_BG);
                            } else {
                                pill(ui, "Will install", ACCENT_LIGHT, ACCENT_BG);
                            }
                        });
                    });
                });

                // Item 2..N: Selected LLMs
                for model in &llm_entries {
                    ui.add_space(6.0);
                    let done = installed_llm_files.contains(&model.file_name);
                    let in_q = queued.iter().find(|q| {
                        q.file_name == model.file_name
                            && matches!(q.status, QueueStatus::Pending | QueueStatus::Running)
                    });
                    let sz = model.size_bytes + model.mmproj.as_ref().map_or(0, |mp| mp.size_bytes);
                    list_row(ui, false, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&model.display_name)
                                    .size(13.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            if model.mmproj.is_some() {
                                pill(ui, "+ vision", ACCENT_LIGHT, ACCENT_BG);
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if done {
                                    pill(ui, "✓ Installed", SUCCESS, SUCCESS_BG);
                                } else if let Some(q) = in_q {
                                    let txt = match q.percent() {
                                        Some(p) => format!("Downloading {:.0}%", p * 100.0),
                                        None => "Queued".into(),
                                    };
                                    pill(ui, &txt, ACCENT_LIGHT, ACCENT_BG);
                                } else {
                                    pill(ui, &format_bytes(sz), TEXT_SECONDARY, BG_CARD);
                                }
                            });
                        });
                    });
                }

                // Voice & tool models
                for spec in &voice_specs {
                    ui.add_space(6.0);
                    let done = installed_voice.contains(spec.id);
                    list_row(ui, false, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(spec.display_name)
                                    .size(13.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            let (role_lbl, r_fg, r_bg) = match spec.role {
                                usbuddy_core::voice::VoiceRole::Stt => {
                                    ("STT", ACCENT_LIGHT, ACCENT_BG)
                                }
                                usbuddy_core::voice::VoiceRole::ToolRouter => {
                                    ("Tool", PURPLE, PURPLE_BG)
                                }
                                usbuddy_core::voice::VoiceRole::Tts => ("TTS", SUCCESS, SUCCESS_BG),
                            };
                            pill(ui, role_lbl, r_fg, r_bg);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if done {
                                    pill(ui, "✓ Installed", SUCCESS, SUCCESS_BG);
                                } else {
                                    pill(
                                        ui,
                                        &format_bytes(spec.size_bytes),
                                        TEXT_SECONDARY,
                                        BG_CARD,
                                    );
                                }
                            });
                        });
                    });
                }

                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if all_recipe_installed {
                        if primary_button(ui, true, "Finish & Go to Launch →").clicked() {
                            self.wizard_step = WizardStep::Launch;
                        }
                    } else {
                        let busy = self.job_running;
                        let lbl = if busy || self.queue.has_active_work() {
                            "Installing recipe…"
                        } else {
                            "Install Everything in Recipe"
                        };
                        if primary_button(ui, !busy, lbl).clicked() {
                            start_install = true;
                        }
                    }
                });
            },
        );

        if start_install {
            self.execute_wizard_recipe(llm_entries, voice_ids, needed_voice_engines);
        }

        let (back, next) = wizard_footer(
            ui,
            Some("← Back to Recipe"),
            Some((
                "Continue to Launch →",
                all_recipe_installed || ready.drive_ok,
            )),
        );
        if back {
            self.wizard_step = WizardStep::Recipe;
        }
        if next {
            self.wizard_step = WizardStep::Launch;
        }
    }

    /// Executes the entire Guided Mode recipe in one clean click:
    /// 1. Initialises the drive if needed & saves drive profile + voice prefs.
    /// 2. Immediately enqueues all selected LLMs onto the hardware-aware
    ///    concurrent download queue.
    /// 3. Runs ONE chained background job for engines, runtimes, and voice packs
    ///    so nothing ever hits `[busy]`.
    fn execute_wizard_recipe(
        &mut self,
        llm_entries: Vec<ModelEntry>,
        voice_ids: Vec<String>,
        needed_voice_engines: Vec<VoiceEngineKind>,
    ) {
        let Some(layout) = self.layout().cloned() else {
            return;
        };
        if !layout.is_initialized() {
            self.action_init();
        }
        // Save drive profile + active STT/TTS/Needle prefs.
        let _ = DriveProfileConfig::for_profile(self.drive_profile).save(&layout);
        self.voice_prefs.needle_fast_path = self.wizard_recipe.include_needle;
        if self.wizard_recipe.include_stt {
            self.voice_prefs.active_stt_model = Some(self.wizard_recipe.stt_id.clone());
        }
        if self.wizard_recipe.include_tts {
            self.voice_prefs.active_tts_model = Some(self.wizard_recipe.tts_id.clone());
        }
        let _ = self.voice_prefs.save(&layout);

        // Enqueue all missing LLMs onto the parallel download pool immediately.
        for model in llm_entries {
            let dest = layout.models_dir().join(&model.file_name);
            if !dest.is_file() {
                self.action_download(model);
            }
        }

        // Copy local host runtime first (fast, synchronous).
        self.action_install_runtime_host();

        let Ok(current) = layout.read_current() else {
            return;
        };
        let active = current.active.clone();
        let portable = self.wizard_recipe.portable_all_platforms;
        let remote_linux_target = match self.ram_preview {
            RamPreviewTarget::LinuxGpu16Gb => Some(EngineTarget::LINUX_X64),
            RamPreviewTarget::Pi5_8Gb => Some(EngineTarget::LINUX_ARM64),
            RamPreviewTarget::ThisHost => None,
        };
        let engine_sel = if portable {
            EngineSelection::AllPlatforms
        } else if let Some(target) = remote_linux_target {
            EngineSelection::Named(target)
        } else {
            EngineSelection::CurrentHost
        };
        let voice_targets = if portable {
            EngineTarget::ALL.to_vec()
        } else if let Some(target) = remote_linux_target {
            vec![target]
        } else {
            self.voice_target.resolve()
        };

        let installed_voice: BTreeSet<String> = installed_voice_models(&layout)
            .into_iter()
            .map(|m| m.id)
            .collect();
        let missing_voice: Vec<String> = voice_ids
            .into_iter()
            .filter(|id| !installed_voice.contains(id))
            .collect();

        let ready = self.readiness();
        let need_llm_engine = !ready.engine_ok || portable || remote_linux_target.is_some();
        if !need_llm_engine && needed_voice_engines.is_empty() && missing_voice.is_empty() {
            return;
        }

        let drive_root = layout.root().to_path_buf();
        let tag = DEFAULT_LLAMA_TAG.to_string();
        let base = DEFAULT_RUNTIME_RELEASE_BASE.to_string();
        let label = "Installing recipe engines & voice packs".to_string();

        self.spawn_voice_job(&label, move |tx, prog| {
            let lay = DriveLayout::new(drive_root);

            // 1. llama.cpp engine(s)
            if need_llm_engine {
                let log_tx = tx.clone();
                let prog_cb = prog.clone();
                match install_engines_with_asset_progress(
                    &lay,
                    &active,
                    &engine_sel,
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
                        if let Some(p) = prog_cb.lock().unwrap().as_mut() {
                            p.current_asset = format!("Engine: {name}");
                            p.asset_idx = idx;
                            p.asset_total = total;
                            p.bytes_done = bytes_done;
                            p.bytes_total = bytes_total;
                        }
                    },
                ) {
                    Ok(_) => {
                        let _ = tx.send(Job::EngineStatus(engine_report_status(&lay, &active)));
                        let _ = tx.send(Job::Log("✓ Engine installed".into()));
                    }
                    Err(e) => {
                        let _ = tx.send(Job::Log(format!("[error] engine install: {e}")));
                    }
                }
            }

            // 2. Cross-platform release runtimes when building for a remote Linux host or All-6 Portable
            if portable || remote_linux_target.is_some() {
                let rt_sel = if portable {
                    EngineSelection::AllPlatforms
                } else {
                    EngineSelection::Named(remote_linux_target.unwrap())
                };
                let log_tx = tx.clone();
                let prog_cb = prog.clone();
                let _ = install_runtimes_from_release_with_asset_progress(
                    &lay,
                    &active,
                    &rt_sel,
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
                        if let Some(p) = prog_cb.lock().unwrap().as_mut() {
                            p.current_asset = format!("Runtime: {name}");
                            p.asset_idx = idx;
                            p.asset_total = total;
                            p.bytes_done = bytes_done;
                            p.bytes_total = bytes_total;
                        }
                    },
                );
                let _ = lay.write_launchers();
                let _ = tx.send(Job::EngineStatus(engine_report_status(&lay, &active)));
            }

            // 3. Voice engine binaries
            let total_voice_steps =
                needed_voice_engines.len() * voice_targets.len() + missing_voice.len();
            let mut vstep = 0usize;
            for eng in needed_voice_engines {
                for &target in &voice_targets {
                    if !eng.supports_target(target) {
                        continue;
                    }
                    vstep += 1;
                    let asset = format!("{} ({})", eng.id(), target.dir_name());
                    if let Some(p) = prog.lock().unwrap().as_mut() {
                        p.current_asset = asset.clone();
                        p.asset_idx = vstep;
                        p.asset_total = total_voice_steps;
                        p.bytes_done = 0;
                        p.bytes_total = None;
                    }
                    let prog_cb = prog.clone();
                    match install_voice_engine_with_progress(
                        &lay,
                        &active,
                        eng,
                        target,
                        move |dp| {
                            if let Some(p) = prog_cb.lock().unwrap().as_mut() {
                                p.bytes_done = dp.bytes_done;
                                p.bytes_total = dp.bytes_total;
                            }
                        },
                    ) {
                        Ok(_) => {
                            let _ = tx.send(Job::Log(format!("✓ Installed {asset}")));
                        }
                        Err(e) => {
                            let _ = tx.send(Job::Log(format!("✗ Failed installing {asset}: {e}")));
                        }
                    }
                }
            }

            // 4. Voice & tool models
            for mid in missing_voice {
                vstep += 1;
                if let Some(p) = prog.lock().unwrap().as_mut() {
                    p.current_asset = mid.clone();
                    p.asset_idx = vstep;
                    p.asset_total = total_voice_steps;
                    p.bytes_done = 0;
                    p.bytes_total = None;
                }
                let prog_cb = prog.clone();
                match download_voice_model_with_progress(&lay, &mid, move |dp| {
                    if let Some(p) = prog_cb.lock().unwrap().as_mut() {
                        p.bytes_done = dp.bytes_done;
                        p.bytes_total = dp.bytes_total;
                    }
                }) {
                    Ok(_) => {
                        let _ = tx.send(Job::Log(format!("✓ Verified & installed '{mid}'")));
                    }
                    Err(e) => {
                        let _ = tx.send(Job::Log(format!("✗ Failed downloading '{mid}': {e}")));
                    }
                }
            }

            let _ = tx.send(Job::Log(
                "✓ Recipe engine & voice installation finished".into(),
            ));
        });
    }
}

// --------------------------------------------------------------------
// Recipe card primitives (choice cards with Pros / Trade-offs)
// --------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn render_choice_row(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    selected: bool,
    title: &str,
    size_label: &str,
    fit: Option<(FitBand, &str)>,
    recommended: bool,
    pros: &str,
    tradeoff: &str,
) -> bool {
    let inner_w = (ui.available_width() - 30.0).max(180.0);
    let fill = if selected { BG_ROW_SELECTED } else { BG_ROW };
    let stroke = if selected {
        Stroke::new(1.5_f32, ACCENT)
    } else {
        Stroke::new(1.0_f32, BORDER)
    };
    let frame_resp = Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_min_width(inner_w);
                ui.set_max_width(inner_w);

                // Line 1: Radio circle + title + recommended pill + right-aligned size & Fit pill
                ui.horizontal(|ui| {
                    let dot = if selected { "●" } else { "○" };
                    ui.colored_label(
                        if selected { ACCENT_LIGHT } else { TEXT_MUTED },
                        RichText::new(dot).size(13.0),
                    );
                    ui.label(RichText::new(title).size(13.0).strong().color(if selected {
                        TEXT_PRIMARY
                    } else {
                        Color32::from_rgb(0xE2, 0xE8, 0xF0)
                    }));
                    if recommended {
                        pill(ui, "Recommended", ACCENT_LIGHT, ACCENT_BG);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some((band, tip)) = fit {
                            let (txt, fg, bg) = match band {
                                FitBand::Green => ("Fits", SUCCESS, SUCCESS_BG),
                                FitBand::Yellow => ("Tight", WARNING, WARNING_BG),
                                FitBand::Red => ("Too big", DANGER, DANGER_BG),
                            };
                            pill(ui, txt, fg, bg).on_hover_text(tip);
                        }
                        ui.label(RichText::new(size_label).size(12.0).color(TEXT_SECONDARY));
                    });
                });

                ui.add_space(4.0);
                // Line 2: Plain-English Pros & Trade-off
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Pros:").size(11.5).strong().color(SUCCESS));
                    ui.add(
                        egui::Label::new(RichText::new(pros).size(11.5).color(TEXT_SECONDARY))
                            .wrap(),
                    );
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Trade-off:")
                            .size(11.5)
                            .strong()
                            .color(WARNING),
                    );
                    ui.add(
                        egui::Label::new(RichText::new(tradeoff).size(11.5).color(TEXT_MUTED))
                            .wrap(),
                    );
                });
            });
        });

    let resp = ui.interact(
        frame_resp.response.rect,
        egui::Id::new(id),
        egui::Sense::click(),
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

fn render_optional_toggle_row(
    ui: &mut Ui,
    enabled: &mut bool,
    title: &str,
    badge: Option<&str>,
    unlocks: &str,
    tradeoff: &str,
) {
    list_row(ui, *enabled, |ui| {
        ui.horizontal(|ui| {
            ui.checkbox(
                enabled,
                RichText::new(title).size(13.0).strong().color(TEXT_PRIMARY),
            );
            if let Some(b) = badge {
                pill(ui, b, ACCENT_LIGHT, ACCENT_BG);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                pill(
                    ui,
                    if *enabled { "Included" } else { "Optional" },
                    if *enabled { SUCCESS } else { TEXT_MUTED },
                    if *enabled { SUCCESS_BG } else { BG_CARD },
                );
            });
        });
        ui.add_space(3.0);
        ui.add(egui::Label::new(RichText::new(unlocks).size(12.0).color(TEXT_SECONDARY)).wrap());
        ui.add(
            egui::Label::new(
                RichText::new(format!("Trade-off: {tradeoff}"))
                    .size(11.5)
                    .color(TEXT_MUTED),
            )
            .wrap(),
        );
    });
}
