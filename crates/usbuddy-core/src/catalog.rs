use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use semver::Version;
use serde::{Deserialize, Serialize};

use crate::error::{Result, UsbBuddyError};

pub const CATALOG_SCHEMA_V1: &str = "usbuddy.catalog/v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Catalog {
    pub schema: String,
    #[serde(default)]
    pub generated_at: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    pub runtime: RuntimeCompatibility,
    #[serde(default)]
    pub models: Vec<ModelEntry>,
    #[serde(default)]
    pub advisories: Vec<Advisory>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeCompatibility {
    pub min: Version,
    pub max: Version,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    pub family_id: String,
    pub display_name: String,
    pub version: String,
    pub file_name: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub prompt_template: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub profile: String,
    pub license: LicenseInfo,
    pub source: CatalogSource,
    #[serde(default)]
    pub auth: Option<ModelAuth>,
    /// Optional multimodal vision projector (`mmproj`) sidecar verified by SHA256.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mmproj: Option<MmprojEntry>,
    /// Optional smaller companion model id for speculative decoding (`-md`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_model_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MmprojEntry {
    pub file_name: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub source: CatalogSource,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StickPreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub recommended_drive_gb: u32,
    pub model_ids: Vec<String>,
    pub total_size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LicenseInfo {
    pub spdx: String,
    pub title: String,
    pub url: String,
    pub sha256: String,
    pub requires_attribution: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogSource {
    pub kind: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelAuth {
    #[serde(rename = "type")]
    pub auth_type: String,
    pub gate_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Advisory {
    pub id: String,
    pub severity: String,
    pub summary: String,
    pub recommended_action: String,
    pub affects: AdvisoryAffects,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AdvisoryAffects {
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub runtime_versions: Vec<String>,
    #[serde(default, rename = "llama_server")]
    pub llama_server: Vec<String>,
}

impl Catalog {
    pub fn validate(&self) -> Result<()> {
        if self.schema != CATALOG_SCHEMA_V1 {
            return Err(UsbBuddyError::UnsupportedSchema {
                kind: "catalog",
                expected: CATALOG_SCHEMA_V1,
                found: self.schema.clone(),
            });
        }

        let mut ids = BTreeSet::new();
        let mut aliases = BTreeSet::new();
        for model in &self.models {
            if !ids.insert(model.id.clone()) {
                return Err(UsbBuddyError::InvalidState(format!(
                    "duplicate model id '{}'",
                    model.id
                )));
            }
            if aliases.contains(&model.id) {
                return Err(UsbBuddyError::InvalidState(format!(
                    "alias collision detected for '{}'",
                    model.id
                )));
            }
            if model.family_id.trim().is_empty() {
                return Err(UsbBuddyError::InvalidState(format!(
                    "model '{}' is missing family_id",
                    model.id
                )));
            }
            if model.sha256.len() != 64 {
                return Err(UsbBuddyError::InvalidState(format!(
                    "model '{}' does not have a 64-character sha256",
                    model.id
                )));
            }
            if let Some(mmproj) = &model.mmproj
                && mmproj.sha256.len() != 64
            {
                return Err(UsbBuddyError::InvalidState(format!(
                    "model '{}' mmproj does not have a 64-character sha256",
                    model.id
                )));
            }
            for alias in &model.aliases {
                if ids.contains(alias) || !aliases.insert(alias.clone()) {
                    return Err(UsbBuddyError::InvalidState(format!(
                        "alias collision detected for '{}'",
                        alias
                    )));
                }
            }
        }
        Ok(())
    }

    pub fn supports_runtime(&self, runtime_version: &Version) -> bool {
        runtime_version >= &self.runtime.min && runtime_version <= &self.runtime.max
    }

    pub fn group_by_family(&self) -> BTreeMap<&str, Vec<&ModelEntry>> {
        let mut grouped: BTreeMap<&str, Vec<&ModelEntry>> = BTreeMap::new();
        for model in &self.models {
            grouped.entry(&model.family_id).or_default().push(model);
        }
        grouped
    }

    /// Computes curated one-click "Stick Presets" from the models present in
    /// this catalog so CLI, TUI, and GUI installers all offer identical,
    /// hardware-appropriate bundles (4 GB Pi 4 / HA, 16 GB Pocket, Mimir,
    /// 64 GB Developer, and 64 GB Field & Unfiltered).
    pub fn stick_presets(&self) -> Vec<StickPreset> {
        let non_gated: Vec<&ModelEntry> = self.models.iter().filter(|m| m.auth.is_none()).collect();
        let find_id = |id: &str| non_gated.iter().copied().find(|m| m.id == id);
        let mut presets = Vec::new();

        // 1. Raspberry Pi 4 / Home Assistant (4 GB RAM): sub-1.5 GB models + Laya System-1.
        let mut pi_models: Vec<&ModelEntry> = Vec::new();
        for id in [
            "qwen3.5-2b-q4_k_m",
            "lfm2.5-1.2b-instruct-q4_k_m",
            "laya-q8_0",
        ] {
            if let Some(m) = find_id(id) {
                pi_models.push(m);
            }
        }
        if !pi_models.is_empty() {
            let total = pi_models.iter().map(|m| m.size_bytes).sum();
            presets.push(StickPreset {
                id: "pi4-ha-8gb".into(),
                name: "Raspberry Pi 4 / HA (4 GB RAM)".into(),
                description:
                    "Fast sub-1.5 GB chat/tool models + Laya System-1 decision model sized for 4 GB Pis."
                        .into(),
                recommended_drive_gb: 16,
                model_ids: pi_models.iter().map(|m| m.id.clone()).collect(),
                total_size_bytes: total,
            });
        }

        // 2. Chat on the Go (16 GB+ Stick): Qwen 3.5 9B daily driver + Qwen 3.5 4B compact fallback.
        let mut pocket_models: Vec<&ModelEntry> = Vec::new();
        for id in ["qwen3.5-9b-q4_k_m", "qwen3.5-4b-q4_k_m"] {
            if let Some(m) = find_id(id) {
                pocket_models.push(m);
            }
        }
        if pocket_models.is_empty()
            && let Some(general) = non_gated
                .iter()
                .copied()
                .find(|m| m.capabilities.iter().any(|c| c == "chat") && m.profile != "uncensored")
                .or_else(|| non_gated.first().copied())
        {
            pocket_models.push(general);
        }
        if !pocket_models.is_empty() {
            let total = pocket_models.iter().map(|m| m.size_bytes).sum();
            presets.push(StickPreset {
                id: "pocket-16gb".into(),
                name: "Chat on the Go (16 GB+)".into(),
                description:
                    "Qwen 3.5 9B daily driver + Qwen 3.5 4B compact fallback for 8–16 GB laptops."
                        .into(),
                recommended_drive_gb: 16,
                model_ids: pocket_models.iter().map(|m| m.id.clone()).collect(),
                total_size_bytes: total,
            });
        }

        // 3. USBuddy × Mimir Meeting Notes (16 GB+): fast long-context summarizer.
        if let Some(mimir_model) = find_id("qwen3.5-9b-q4_k_m")
            .or_else(|| find_id("gemma-4-12b-it-q4_k_m"))
            .or_else(|| find_id("qwen3-8b-q4_k_m"))
        {
            presets.push(StickPreset {
                id: "mimir-notes-16gb".into(),
                name: "USBuddy × Mimir Notes (16 GB+)".into(),
                description:
                    "Long-context summarizer tuned for Mimir dual-channel Whistle meeting transcripts."
                        .into(),
                recommended_drive_gb: 16,
                model_ids: vec![mimir_model.id.clone()],
                total_size_bytes: mimir_model.size_bytes,
            });
        }

        // 4. Developer Stick (64 GB+): Qwen 3 Coder 30B-A3B MoE + Qwen 3.5 9B (or 7B coder fallback).
        let mut coder_models: Vec<&ModelEntry> = Vec::new();
        for id in ["qwen3-coder-30b-a3b-instruct-q4_k_m", "qwen3.5-9b-q4_k_m"] {
            if let Some(m) = find_id(id) {
                coder_models.push(m);
            }
        }
        if coder_models.is_empty() {
            if let Some(coder) = non_gated
                .iter()
                .copied()
                .find(|m| m.capabilities.iter().any(|c| c == "code") || m.id.contains("coder"))
            {
                coder_models.push(coder);
            }
            if let Some(general) = non_gated
                .iter()
                .copied()
                .find(|m| !coder_models.iter().any(|c| c.id == m.id) && m.profile != "uncensored")
            {
                coder_models.push(general);
            }
        }
        if !coder_models.is_empty() {
            let total = coder_models.iter().map(|m| m.size_bytes).sum();
            presets.push(StickPreset {
                id: "coder-64gb".into(),
                name: "Developer Stick (64 GB+)".into(),
                description:
                    "Qwen 3 Coder 30B-A3B (3B active) + Qwen 3.5 9B tuned for the /v1 Editor Bridge."
                        .into(),
                recommended_drive_gb: 64,
                model_ids: coder_models.iter().map(|m| m.id.clone()).collect(),
                total_size_bytes: total,
            });
        }

        // 5. Field & Unfiltered Kit (64 GB+): daily + coder + Dolphin 3.0 + abliterated MoE.
        let mut field_models: Vec<&ModelEntry> = Vec::new();
        for id in [
            "qwen3.5-9b-q4_k_m",
            "dolphin-3.0-llama3.1-8b-q4_k_m",
            "qwen3-30b-a3b-abliterated-q4_k_m",
        ] {
            if let Some(m) = find_id(id) {
                field_models.push(m);
            }
        }
        if field_models.is_empty() {
            for candidate in [
                non_gated
                    .iter()
                    .copied()
                    .find(|m| m.profile == "uncensored" || m.id.contains("dolphin")),
                non_gated
                    .iter()
                    .copied()
                    .find(|m| m.capabilities.iter().any(|c| c == "code") || m.id.contains("coder")),
                non_gated
                    .iter()
                    .copied()
                    .find(|m| m.profile != "uncensored"),
            ]
            .into_iter()
            .flatten()
            {
                if !field_models.iter().any(|m| m.id == candidate.id) {
                    field_models.push(candidate);
                }
            }
        }
        if !field_models.is_empty() {
            let total = field_models.iter().map(|m| m.size_bytes).sum();
            presets.push(StickPreset {
                id: "field-64gb".into(),
                name: "Field & Unfiltered Kit (64 GB+)".into(),
                description:
                    "General, Dolphin 3.0, and abliterated 30B-A3B MoE for air-gapped travel."
                        .into(),
                recommended_drive_gb: 64,
                model_ids: field_models.iter().map(|m| m.id.clone()).collect(),
                total_size_bytes: total,
            });
        }

        presets
    }
}

pub fn load_catalog(path: &Path) -> Result<Catalog> {
    let catalog: Catalog = serde_json::from_str(&fs::read_to_string(path)?)?;
    catalog.validate()?;
    Ok(catalog)
}

#[cfg(test)]
mod tests {
    use super::load_catalog;

    #[test]
    fn loads_fixture_catalog() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/catalog/official.catalog.json");
        let catalog = load_catalog(&root).unwrap();
        assert!(
            !catalog.models.is_empty(),
            "fixture catalog should have at least one model"
        );
        assert!(!catalog.group_by_family().is_empty());
    }
}
