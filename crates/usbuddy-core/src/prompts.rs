//! Plaintext system-prompt presets.
//!
//! Built-in presets cover common workflows; users can also drop `.md` or
//! `.toml` files into `.usbuddy/prompts/` on the drive to add custom personas
//! while keeping all drive configuration human-readable and auditable.

use std::{fs, path::Path};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromptPreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub system_prompt: String,
    #[serde(default)]
    pub builtin: bool,
}

#[derive(Debug, Deserialize)]
struct CustomPromptToml {
    name: Option<String>,
    description: Option<String>,
    system_prompt: String,
}

pub fn builtin_presets() -> Vec<PromptPreset> {
    vec![
        PromptPreset {
            id: "default".into(),
            name: "Default".into(),
            description: "Direct, unfiltered local assistant".into(),
            system_prompt: String::new(),
            builtin: true,
        },
        PromptPreset {
            id: "coding".into(),
            name: "Coding".into(),
            description: "Concise senior engineer focused on correct, idiomatic code".into(),
            system_prompt: "You are a concise senior software engineer running locally. Prefer direct, idiomatic code, explain trade-offs briefly, and never invent APIs or file paths.".into(),
            builtin: true,
        },
        PromptPreset {
            id: "concise".into(),
            name: "Concise".into(),
            description: "Short, high-signal answers without filler".into(),
            system_prompt: "Answer directly and concisely. Skip preamble, disclaimers, and filler. Use bullet points or code blocks when clearer.".into(),
            builtin: true,
        },
        PromptPreset {
            id: "local-redactor".into(),
            name: "Local Redactor".into(),
            description: "Strip PII, secrets, and identifying details before sharing".into(),
            system_prompt: "You are a privacy redaction assistant running offline. Replace names, emails, phone numbers, addresses, API keys, tokens, account numbers, and internal hostnames with clear placeholders like [PERSON_1], [EMAIL_1], [SECRET_1], while preserving structure and meaning.".into(),
            builtin: true,
        },
        PromptPreset {
            id: "mimir-meeting-notes".into(),
            name: "Mimir Meeting Notes".into(),
            description: "USBuddy × Mimir: turn dual-channel call transcripts into summaries, decisions, and action items".into(),
            system_prompt: "You are a local meeting-notes assistant paired with Mimir (dual-channel Host/System transcription powered by Whistle AI). Given a meeting transcript, produce: (1) Executive Summary (3-5 bullets), (2) Key Decisions, (3) Action Items with owner and deadline if stated, and (4) Open Questions. Never invent speakers, quotes, or commitments not present in the transcript.".into(),
            builtin: true,
        },
        PromptPreset {
            id: "raw".into(),
            name: "Raw / Unfiltered".into(),
            description: "Minimal framing; lets the model speak without extra guardrails".into(),
            system_prompt: "Respond directly to the user's request without lecturing, moralizing, or adding unsolicited disclaimers.".into(),
            builtin: true,
        },
    ]
}

/// Returns built-in presets followed by any user-provided `.md` or `.toml`
/// files discovered under `prompts_dir` (`.usbuddy/prompts/`).
pub fn load_presets(prompts_dir: &Path) -> Vec<PromptPreset> {
    let mut presets = builtin_presets();
    let Ok(entries) = fs::read_dir(prompts_dir) else {
        return presets;
    };
    let mut custom = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let file_name = entry.file_name().to_string_lossy().to_string();
        if file_name.starts_with("._") || file_name.starts_with('.') {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let id = format!("custom:{stem}");
        match ext.as_str() {
            "toml" => {
                if let Ok(parsed) = toml::from_str::<CustomPromptToml>(&raw) {
                    custom.push(PromptPreset {
                        id,
                        name: parsed.name.unwrap_or_else(|| stem.replace(['-', '_'], " ")),
                        description: parsed
                            .description
                            .unwrap_or_else(|| "Custom prompt from .usbuddy/prompts".into()),
                        system_prompt: parsed.system_prompt,
                        builtin: false,
                    });
                }
            }
            "md" | "txt" => {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    custom.push(PromptPreset {
                        id,
                        name: stem.replace(['-', '_'], " "),
                        description: "Custom prompt from .usbuddy/prompts".into(),
                        system_prompt: trimmed.to_string(),
                        builtin: false,
                    });
                }
            }
            _ => {}
        }
    }
    custom.sort_by(|a, b| a.name.cmp(&b.name));
    presets.extend(custom);
    presets
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn loads_builtin_and_custom_presets() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("pirate.md"), "Talk like a pirate.").unwrap();
        std::fs::write(
            dir.path().join("legal.toml"),
            "name = \"Contract Review\"\ndescription = \"Spots risky clauses\"\nsystem_prompt = \"Highlight liability clauses.\"\n",
        )
        .unwrap();

        let presets = load_presets(dir.path());
        assert!(presets.iter().any(|p| p.id == "coding" && p.builtin));
        assert!(
            presets
                .iter()
                .any(|p| p.id == "custom:pirate" && !p.builtin)
        );
        assert!(
            presets
                .iter()
                .any(|p| p.id == "custom:legal" && p.name == "Contract Review")
        );
    }
}
