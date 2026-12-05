//! Ollama-compatible API translation layer for Home Assistant Assist.
//!
//! Home Assistant's official first-party **Ollama** integration supports custom
//! local URLs (e.g. `http://127.0.0.1:8765` or `http://local-usbuddy:8765`)
//! with native smart-home tool calling ("Control Home Assistant") and zero
//! HACS/custom-component setup.
//!
//! This module translates Ollama's `/api/tags`, `/api/show`, `/api/chat`, and
//! `/api/generate` shapes to/from `llama-server`'s OpenAI `/v1` endpoints,
//! including converting `tool_calls[].function.arguments` between OpenAI's
//! JSON-encoded string and Ollama's native JSON object.

use std::collections::HashSet;

use serde_json::{Value, json};

/// Result of compacting Home Assistant's verbose Assist tool schemas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCompactionStats {
    pub before_count: usize,
    pub after_count: usize,
    pub before_bytes: usize,
    pub after_bytes: usize,
    pub system_bytes: usize,
    pub active_domain_count: usize,
    pub kept_names: Vec<String>,
}

const KNOWN_HA_DOMAINS: &[&str] = &[
    "alarm_control_panel",
    "assist_satellite",
    "automation",
    "binary_sensor",
    "button",
    "calendar",
    "camera",
    "climate",
    "cover",
    "date",
    "datetime",
    "device_tracker",
    "event",
    "fan",
    "group",
    "humidifier",
    "image",
    "input_boolean",
    "input_button",
    "input_datetime",
    "input_number",
    "input_select",
    "input_text",
    "lawn_mower",
    "light",
    "lock",
    "media_player",
    "notify",
    "number",
    "person",
    "remote",
    "scene",
    "schedule",
    "script",
    "select",
    "sensor",
    "siren",
    "switch",
    "text",
    "time",
    "timer",
    "todo",
    "shopping_list",
    "update",
    "vacuum",
    "valve",
    "water_heater",
    "weather",
    "zone",
];

fn extract_ha_domains_from_system(system_prompt: &str) -> HashSet<String> {
    let mut domains = HashSet::new();
    for line in system_prompt.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("domain:") {
            let d = rest
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .to_ascii_lowercase();
            if !d.is_empty() && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                domains.insert(d);
            }
        }
    }
    let lower = system_prompt.to_ascii_lowercase();
    for &d in KNOWN_HA_DOMAINS {
        // Match YAML entity prefixes like `light.kitchen`, `switch.lamp`, etc.
        let prefix = format!("{d}.");
        if lower.contains(&prefix) {
            domains.insert(d.to_string());
        }
    }
    domains
}

const PRUNABLE_DEVICE_NAMESPACES: &[&str] = &[
    "alarm_control_panel",
    "assist_satellite",
    "calendar",
    "camera",
    "climate",
    "cover",
    "fan",
    "humidifier",
    "lawn_mower",
    "light",
    "lock",
    "media_player",
    "remote",
    "shopping_list",
    "siren",
    "todo",
    "vacuum",
    "valve",
    "water_heater",
    "weather",
];

/// Returns `true` if a Home Assistant tool should be kept given the exposed
/// domains present in the system prompt. Supports both legacy (`HassTurnOn`,
/// `HassLightSet`) and HA 2026+ namespaced tool names (`intent__HassTurnOn`,
/// `homeassistant__GetLiveContext`, `light__HassLightSet`, `vacuum__*`).
fn keep_ha_tool(name: &str, active_domains: &HashSet<String>) -> bool {
    if active_domains.is_empty() {
        return true;
    }
    let has = |d: &str| active_domains.contains(d);
    let (ns, base) = match name.split_once("__") {
        Some((a, b)) => (Some(a), b),
        None => (None, name),
    };
    if let Some(domain_ns) = ns
        && PRUNABLE_DEVICE_NAMESPACES.contains(&domain_ns)
        && !has(domain_ns)
    {
        return false;
    }
    if base.starts_with("HassLight") {
        has("light")
    } else if base.starts_with("HassClimate") {
        has("climate")
    } else if base.starts_with("HassFan") {
        has("fan")
    } else if base.starts_with("HassCover") {
        has("cover")
    } else if base.starts_with("HassValve") {
        has("valve")
    } else if base == "HassSetPosition" || base == "HassStopMoving" {
        has("cover") || has("valve")
    } else if base.starts_with("HassLock") {
        has("lock")
    } else if base.starts_with("HassMedia")
        || base == "HassSetVolume"
        || base == "HassSetVolumeRelative"
    {
        has("media_player")
    } else if base.starts_with("HassVacuum") {
        has("vacuum")
    } else if base.starts_with("HassLawnMower") {
        has("lawn_mower")
    } else if base.starts_with("HassList") || base.starts_with("HassShoppingList") {
        has("todo") || has("shopping_list")
    } else if base == "HassBroadcast" {
        has("assist_satellite")
    } else {
        true
    }
}

fn short_description(desc: &str, max_chars: usize) -> String {
    let trimmed = desc.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let first_line = trimmed.lines().next().unwrap_or(trimmed).trim();
    let first_sent = first_line
        .split_once(". ")
        .map(|(s, _)| format!("{s}."))
        .unwrap_or_else(|| first_line.to_string());
    if first_sent.chars().count() <= max_chars {
        first_sent
    } else {
        let mut out: String = first_sent
            .chars()
            .take(max_chars.saturating_sub(3))
            .collect();
        out.push_str("...");
        out
    }
}

fn compact_schema(
    node: &Value,
    prop_name: Option<&str>,
    active_domains: &HashSet<String>,
    keep_param_desc: bool,
) -> Value {
    let Some(obj) = node.as_object() else {
        return node.clone();
    };

    // Unwrap nullable `anyOf`/`oneOf` like `[{"type": "string"}, {"type": "null"}]`.
    for union_key in ["anyOf", "oneOf"] {
        if let Some(variants) = obj.get(union_key).and_then(Value::as_array) {
            let non_null: Vec<&Value> = variants
                .iter()
                .filter(|v| v.get("type").and_then(Value::as_str) != Some("null"))
                .collect();
            if non_null.len() == 1 {
                return compact_schema(non_null[0], prop_name, active_domains, keep_param_desc);
            }
        }
    }

    let mut out = serde_json::Map::new();
    for (k, v) in obj {
        match k.as_str() {
            // Strip schema boilerplate & nested property prose that bloats prompts.
            "additionalProperties" | "$schema" | "title" | "default" | "examples" => continue,
            "description" if prop_name.is_some() => {
                if keep_param_desc && let Some(desc) = v.as_str() {
                    let short = short_description(desc, 64);
                    if !short.is_empty() {
                        out.insert(k.clone(), Value::String(short));
                    }
                }
                continue;
            }
            "enum" => {
                if let Some(arr) = v.as_array() {
                    let is_domain_field =
                        prop_name.is_some_and(|p| p == "domain" || p == "domains");
                    if is_domain_field && arr.len() > 8 && !active_domains.is_empty() {
                        let filtered: Vec<Value> = arr
                            .iter()
                            .filter(|item| {
                                item.as_str().is_some_and(|s| {
                                    active_domains.contains(&s.to_ascii_lowercase())
                                })
                            })
                            .cloned()
                            .collect();
                        if !filtered.is_empty() {
                            out.insert(k.clone(), Value::Array(filtered));
                        }
                    } else if arr.len() <= 24 {
                        out.insert(k.clone(), v.clone());
                    }
                    // Giant enums (>24 items, e.g. 140 CSS color names) are dropped;
                    // the sibling `"type": "string"` remains intact.
                }
            }
            "properties" => {
                if let Some(props) = v.as_object() {
                    let mut compact_props = serde_json::Map::new();
                    for (pk, pv) in props {
                        compact_props.insert(
                            pk.clone(),
                            compact_schema(pv, Some(pk), active_domains, keep_param_desc),
                        );
                    }
                    out.insert(k.clone(), Value::Object(compact_props));
                }
            }
            "items" => {
                out.insert(
                    k.clone(),
                    compact_schema(v, prop_name, active_domains, keep_param_desc),
                );
            }
            "required" => {
                if v.as_array().is_some_and(|a| !a.is_empty()) {
                    out.insert(k.clone(), v.clone());
                }
            }
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    Value::Object(out)
}

/// Maximum tools forwarded to local models / Needle 3 when Home Assistant
/// dumps 20-100+ tools (intents + MCP admin tools + scripts). Keeps a small,
/// turn-invariant voice + history core so prompts stay ~1.5k tokens AND
/// llama-server / Needle 3 KV caches stay hot across turns.
const MAX_LOCAL_HA_TOOLS: usize = 12;

fn is_core_ha_tool(name: &str) -> bool {
    let base = name.rsplit_once("__").map(|(_, b)| b).unwrap_or(name);
    matches!(
        base,
        "GetLiveContext"
            | "HassGetState"
            | "HassTurnOn"
            | "HassTurnOff"
            | "HassToggle"
            | "HassNevermind"
            | "GetDateTime"
    )
}

/// Returns `true` for Home Assistant admin/authoring/config MCP tools
/// (blueprints, automations, labels, dashboards, backups, script/scene config)
/// that clutter voice-assistant prompts and bust KV caches unless the user
/// explicitly asks about them.
fn is_ha_admin_tool(name: &str) -> bool {
    let (ns, base) = match name.split_once("__") {
        Some((a, b)) => (Some(a), b),
        None => (None, name),
    };
    const ADMIN_NAMESPACES: &[&str] = &[
        "addon",
        "addons",
        "area_registry",
        "automation",
        "automations",
        "backup",
        "backups",
        "blueprint",
        "blueprints",
        "config",
        "dashboard",
        "dashboards",
        "device_registry",
        "entity_registry",
        "esphome",
        "hacs",
        "helper",
        "helpers",
        "integration",
        "integrations",
        "label",
        "labels",
        "lovelace",
        "recorder",
        "registry",
        "supervisor",
        "system",
        "update",
        "yaml",
        "zone",
    ];
    if let Some(ns) = ns {
        if ADMIN_NAMESPACES.contains(&ns) {
            return true;
        }
        if matches!(ns, "scene" | "script")
            && (base.starts_with("list_")
                || base.starts_with("get_config")
                || base.starts_with("create_")
                || base.starts_with("update_")
                || base.starts_with("delete_")
                || base.starts_with("remove_"))
        {
            return true;
        }
    }
    !base.starts_with("Hass")
        && (base.starts_with("create_")
            || base.starts_with("delete_")
            || base.starts_with("update_")
            || base.starts_with("remove_")
            || base.ends_with("_config")
            || base.contains("blueprint"))
}

fn query_requests_admin_tools(query_tokens: &HashSet<String>) -> bool {
    const ADMIN_KEYWORDS: &[&str] = &[
        "addon",
        "addons",
        "automation",
        "automations",
        "backup",
        "backups",
        "blueprint",
        "blueprints",
        "config",
        "configure",
        "create",
        "dashboard",
        "dashboards",
        "delete",
        "edit",
        "esphome",
        "hacs",
        "helper",
        "helpers",
        "integration",
        "integrations",
        "label",
        "labels",
        "lovelace",
        "modify",
        "registry",
        "remove",
        "script",
        "scripts",
        "supervisor",
        "update",
        "yaml",
    ];
    ADMIN_KEYWORDS.iter().any(|k| query_tokens.contains(*k))
}

/// Voice-assistant tools kept in a stable, turn-invariant prefix order so
/// `llama-server`'s LCP KV cache and Needle 3's `cactus_init` prefix stay hot
/// across consecutive turns (avoiding 100s+ cold prompt re-evaluations).
fn is_stable_ha_voice_tool(name: &str) -> bool {
    if is_core_ha_tool(name) {
        return true;
    }
    let (ns, base) = match name.split_once("__") {
        Some((a, b)) => (Some(a), b),
        None => (None, name),
    };
    if base.starts_with("Hass") {
        return true;
    }
    if ns == Some("history") {
        return true;
    }
    matches!(
        base,
        "get_history"
            | "search_statistics"
            | "get_statistics"
            | "search_entities"
            | "get_entity"
            | "get_state"
            | "get_states"
    )
}

/// Split camelCase / snake_case / whitespace into lowercase search tokens.
fn tokenize_identifier(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            if ch.is_ascii_uppercase() && prev_lower && !cur.is_empty() {
                out.push(cur.to_ascii_lowercase());
                cur.clear();
            }
            cur.push(ch);
            prev_lower = ch.is_ascii_lowercase();
        } else {
            if !cur.is_empty() {
                out.push(cur.to_ascii_lowercase());
                cur.clear();
            }
            prev_lower = false;
        }
    }
    if !cur.is_empty() {
        out.push(cur.to_ascii_lowercase());
    }
    out.into_iter().filter(|t| t.len() >= 2).collect()
}

/// Expand natural-language user words into HA tool keywords so e.g.
/// "dim the bedroom lamp" scores `HassLightSet` and "how hot is it" scores
/// `climate` / `temperature`.
fn expand_ha_query_tokens(user_text: &str) -> HashSet<String> {
    const STOPWORDS: &[&str] = &[
        "am", "an", "and", "are", "as", "at", "be", "by", "can", "did", "do", "does", "for",
        "from", "get", "has", "have", "how", "if", "in", "is", "it", "many", "me", "my", "no",
        "of", "on", "or", "please", "so", "that", "the", "there", "this", "to", "up", "us", "was",
        "we", "were", "what", "when", "where", "which", "who", "with", "you", "your",
    ];
    let mut toks: HashSet<String> = tokenize_identifier(user_text)
        .into_iter()
        .filter(|t| !STOPWORDS.contains(&t.as_str()))
        .collect();
    let extra_pairs: &[(&[&str], &[&str])] = &[
        (
            &[
                "light",
                "lights",
                "lamp",
                "lamps",
                "dim",
                "dimmer",
                "bright",
                "brighter",
                "brightness",
                "dark",
                "darker",
                "color",
                "colour",
                "bulb",
                "bulbs",
            ],
            &[
                "light",
                "brightness",
                "color",
                "turn",
                "live",
                "context",
                "state",
            ],
        ),
        (
            &[
                "temp",
                "temperature",
                "thermostat",
                "heat",
                "heating",
                "cool",
                "cooling",
                "hvac",
                "ac",
                "hot",
                "cold",
                "warm",
                "chilly",
                "freezing",
                "degree",
                "degrees",
            ],
            &[
                "climate",
                "temperature",
                "hvac",
                "thermostat",
                "live",
                "context",
            ],
        ),
        (
            &[
                "volume", "louder", "quieter", "mute", "unmute", "music", "song", "play", "pause",
                "skip", "next", "previous", "tv", "speaker", "media",
            ],
            &[
                "media", "player", "volume", "mute", "pause", "play", "next", "previous",
            ],
        ),
        (
            &[
                "timer",
                "timers",
                "alarm",
                "countdown",
                "minute",
                "minutes",
                "second",
                "seconds",
                "hour",
                "hours",
            ],
            &[
                "timer", "cancel", "start", "pause", "resume", "increase", "decrease", "status",
            ],
        ),
        (
            &["lock", "locks", "unlock", "door", "doors", "deadbolt"],
            &["lock", "unlock", "turn"],
        ),
        (
            &[
                "blind", "blinds", "shade", "shades", "curtain", "curtains", "garage", "shutter",
                "cover", "open", "close", "position",
            ],
            &[
                "cover", "position", "valve", "open", "close", "stop", "moving",
            ],
        ),
        (
            &["fan", "fans", "speed", "breeze"],
            &["fan", "speed", "percentage"],
        ),
        (
            &[
                "list",
                "shopping",
                "grocery",
                "groceries",
                "todo",
                "buy",
                "add",
                "item",
            ],
            &["list", "todo", "shopping", "item", "complete", "add"],
        ),
        (
            &["schedule", "later", "delay", "remind", "reminder", "after"],
            &["schedule", "command", "timer"],
        ),
        (
            &["time", "date", "today", "tomorrow", "day", "clock"],
            &["date", "time", "current"],
        ),
        (
            &["vacuum", "clean", "mop", "sweep", "roomba"],
            &["vacuum", "start", "return", "base"],
        ),
        (
            &["broadcast", "announce", "intercom", "say"],
            &["broadcast", "assist", "satellite"],
        ),
    ];
    let snapshot: Vec<String> = toks.iter().cloned().collect();
    for (triggers, expansions) in extra_pairs {
        if snapshot.iter().any(|w| triggers.contains(&w.as_str())) {
            for &exp in *expansions {
                toks.insert(exp.to_string());
            }
        }
    }
    toks
}

fn score_tool_for_query(tool: &Value, query_tokens: &HashSet<String>) -> u32 {
    if query_tokens.is_empty() {
        return 0;
    }
    let func = tool.get("function").unwrap_or(tool);
    let name = func.get("name").and_then(Value::as_str).unwrap_or("");
    let desc = func
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut score = 0u32;
    for tok in tokenize_identifier(name) {
        if query_tokens.contains(&tok) {
            score = score.saturating_add(10);
        }
    }
    for tok in tokenize_identifier(desc) {
        if query_tokens.contains(&tok) {
            score = score.saturating_add(3);
        }
    }
    if let Some(props) = func
        .get("parameters")
        .and_then(|p| p.get("properties"))
        .and_then(Value::as_object)
    {
        for prop_key in props.keys() {
            for tok in tokenize_identifier(prop_key) {
                if query_tokens.contains(&tok) {
                    score = score.saturating_add(2);
                }
            }
        }
    }
    score
}

/// Prunes unused domain-specific Home Assistant Assist tools, applies Top-K
/// relevance filtering when HA dumps >12 tools (e.g. 70+ intents/scripts), and
/// strips verbose JSON-Schema boilerplate in place.
pub fn compact_ha_request_tools(req_json: &mut Value) -> Option<ToolCompactionStats> {
    let tools = req_json.get("tools")?.as_array()?;
    if tools.is_empty() {
        return None;
    }

    let msgs = req_json.get("messages").and_then(Value::as_array);
    let system_prompt: String = msgs
        .map(|arr| {
            arr.iter()
                .filter(|m| m.get("role").and_then(Value::as_str) == Some("system"))
                .filter_map(|m| m.get("content").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    let last_user_text: String = msgs
        .and_then(|arr| {
            arr.iter()
                .rev()
                .find(|m| m.get("role").and_then(Value::as_str) == Some("user"))
                .and_then(|m| m.get("content").and_then(Value::as_str))
        })
        .unwrap_or("")
        .to_string();

    // Always preserve any tool already called earlier in this conversation so
    // multi-turn tool-result loops stay consistent.
    let mut history_tools: HashSet<String> = HashSet::new();
    if let Some(arr) = msgs {
        for m in arr {
            if let Some(calls) = m.get("tool_calls").and_then(Value::as_array) {
                for c in calls {
                    if let Some(n) = c
                        .get("function")
                        .unwrap_or(c)
                        .get("name")
                        .and_then(Value::as_str)
                    {
                        history_tools.insert(n.to_string());
                    }
                }
            }
        }
    }

    let system_bytes = system_prompt.len();
    let active_domains = extract_ha_domains_from_system(&system_prompt);

    let before_count = tools.len();
    let before_bytes = serde_json::to_string(tools).map(|s| s.len()).unwrap_or(0);

    let looks_like_ha = tools.iter().any(|t| {
        let name = t
            .get("function")
            .unwrap_or(t)
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("");
        let base = name.rsplit_once("__").map(|(_, b)| b).unwrap_or(name);
        base.starts_with("Hass")
            || base == "GetLiveContext"
            || name.starts_with("homeassistant__")
            || name.starts_with("intent__")
    });
    // Compact HA Assist tool payloads always; also compact any other huge
    // (> 4 KB) Ollama tool payload so local models don't choke on schema prose.
    if !looks_like_ha && before_bytes <= 4_096 {
        return None;
    }

    let query_tokens = expand_ha_query_tokens(&last_user_text);
    let allow_admin = query_requests_admin_tools(&query_tokens);

    let mut compacted = Vec::with_capacity(tools.len());
    for tool in tools {
        let func = tool.get("function").unwrap_or(tool);
        let Some(name) = func.get("name").and_then(Value::as_str) else {
            continue;
        };
        if looks_like_ha && !history_tools.contains(name) {
            if !keep_ha_tool(name, &active_domains) {
                continue;
            }
            if !allow_admin && is_ha_admin_tool(name) {
                continue;
            }
        }
        let base = name.rsplit_once("__").map(|(_, b)| b).unwrap_or(name);
        let is_builtin_hass = base.starts_with("Hass") || base == "GetLiveContext";
        let desc = func
            .get("description")
            .and_then(Value::as_str)
            .map(|d| short_description(d, if is_builtin_hass { 96 } else { 160 }))
            .unwrap_or_default();
        let params = func
            .get("parameters")
            .map(|p| compact_schema(p, None, &active_domains, !is_builtin_hass))
            .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));

        let mut f_obj = serde_json::Map::new();
        f_obj.insert("name".into(), Value::String(name.to_string()));
        if !desc.is_empty() {
            f_obj.insert("description".into(), Value::String(desc));
        }
        f_obj.insert("parameters".into(), params);
        compacted.push(json!({
            "type": "function",
            "function": Value::Object(f_obj),
        }));
    }

    // For HA Assist payloads with > MAX_LOCAL_HA_TOOLS (or mixed voice + custom
    // tools), put the turn-invariant voice/history core FIRST in deterministic
    // order so llama-server's LCP KV cache and Needle 3's `cactus_init` prefix
    // stay hot across consecutive turns, and only append extra tools that were
    // either called earlier or explicitly matched the user's query (score > 0).
    if looks_like_ha && (before_count > MAX_LOCAL_HA_TOOLS || compacted.len() > MAX_LOCAL_HA_TOOLS)
    {
        let mut stable_core: Vec<usize> = Vec::new();
        let mut history_extra: Vec<usize> = Vec::new();
        let mut scored_extra: Vec<(usize, u32)> = Vec::new();

        for (idx, tool) in compacted.iter().enumerate() {
            let name = tool
                .get("function")
                .and_then(|f| f.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if is_stable_ha_voice_tool(name) {
                stable_core.push(idx);
            } else if history_tools.contains(name) {
                history_extra.push(idx);
            } else {
                let s = score_tool_for_query(tool, &query_tokens);
                if s > 0 {
                    scored_extra.push((idx, s));
                }
            }
        }

        // If the stable voice core itself exceeds MAX_LOCAL_HA_TOOLS (e.g. a
        // home with every HA domain exposed), keep core tools first plus the
        // earliest/highest-scoring stable tools up to MAX_LOCAL_HA_TOOLS.
        if stable_core.len() > MAX_LOCAL_HA_TOOLS {
            let mut must: Vec<usize> = Vec::new();
            let mut rest: Vec<(usize, u32)> = Vec::new();
            for idx in stable_core {
                let name = compacted[idx]
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if is_core_ha_tool(name) || history_tools.contains(name) {
                    must.push(idx);
                } else {
                    rest.push((idx, score_tool_for_query(&compacted[idx], &query_tokens)));
                }
            }
            rest.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let slots = MAX_LOCAL_HA_TOOLS.saturating_sub(must.len());
            must.extend(rest.into_iter().take(slots).map(|(i, _)| i));
            must.sort_unstable();
            stable_core = must;
        }

        scored_extra.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        // Stable voice/history core stays FIRST in exact original order for
        // maximum KV-cache LCP hit across turns; history & query-matched extras
        // are appended AFTER the stable prefix.
        let mut chosen_indices: Vec<usize> = stable_core;
        for idx in history_extra {
            if !chosen_indices.contains(&idx) {
                chosen_indices.push(idx);
            }
        }
        let remaining_slots = MAX_LOCAL_HA_TOOLS.saturating_sub(chosen_indices.len());
        for (idx, _) in scored_extra.into_iter().take(remaining_slots) {
            if !chosen_indices.contains(&idx) {
                chosen_indices.push(idx);
            }
        }
        compacted = chosen_indices
            .into_iter()
            .map(|i| compacted[i].clone())
            .collect();
    } else if compacted.len() > MAX_LOCAL_HA_TOOLS {
        let mut scored: Vec<(usize, u32)> = compacted
            .iter()
            .enumerate()
            .map(|(idx, t)| (idx, score_tool_for_query(t, &query_tokens)))
            .collect();
        scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut chosen: Vec<usize> = scored
            .into_iter()
            .take(MAX_LOCAL_HA_TOOLS)
            .map(|(i, _)| i)
            .collect();
        chosen.sort_unstable();
        compacted = chosen.into_iter().map(|i| compacted[i].clone()).collect();
    }

    let kept_names: Vec<String> = compacted
        .iter()
        .filter_map(|t| {
            t.get("function")
                .and_then(|f| f.get("name"))
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        })
        .collect();
    let after_count = compacted.len();
    let after_bytes = serde_json::to_string(&compacted)
        .map(|s| s.len())
        .unwrap_or(0);
    req_json["tools"] = Value::Array(compacted);

    Some(ToolCompactionStats {
        before_count,
        after_count,
        before_bytes,
        after_bytes,
        system_bytes,
        active_domain_count: active_domains.len(),
        kept_names,
    })
}

/// Converts an Ollama `POST /api/chat` payload into an OpenAI
/// `/v1/chat/completions` request plus `(stream, optional_num_ctx)`.
pub fn ollama_chat_to_openai_request(body: &Value) -> Result<(Value, bool, Option<u32>), String> {
    let raw_msgs = body
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing required 'messages' array".to_string())?;

    let mut messages = Vec::with_capacity(raw_msgs.len());
    for msg in raw_msgs {
        let role = msg.get("role").and_then(Value::as_str).unwrap_or("user");
        let content = msg.get("content").and_then(Value::as_str).unwrap_or("");

        // Map Ollama assistant tool_calls (arguments as JSON object) to OpenAI
        // tool_calls (arguments as JSON string).
        if let Some(calls) = msg.get("tool_calls").and_then(Value::as_array)
            && !calls.is_empty()
        {
            let mapped_calls: Vec<Value> = calls
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let func = c.get("function").unwrap_or(c);
                    let name = func.get("name").and_then(Value::as_str).unwrap_or("");
                    let args = match func.get("arguments") {
                        Some(Value::String(s)) => s.clone(),
                        Some(other) => serde_json::to_string(other).unwrap_or_else(|_| "{}".into()),
                        None => "{}".into(),
                    };
                    json!({
                        "id": format!("call_{i}"),
                        "type": "function",
                        "function": { "name": name, "arguments": args }
                    })
                })
                .collect();
            messages.push(json!({
                "role": role,
                "content": if content.is_empty() { Value::Null } else { Value::String(content.into()) },
                "tool_calls": mapped_calls,
            }));
        } else if let Some(images) = msg.get("images").and_then(Value::as_array)
            && !images.is_empty()
        {
            let mut parts = Vec::new();
            if !content.is_empty() {
                parts.push(json!({ "type": "text", "text": content }));
            }
            for img in images {
                if let Some(b64) = img.as_str() {
                    let url = if b64.starts_with("data:") {
                        b64.to_string()
                    } else {
                        format!("data:image/jpeg;base64,{b64}")
                    };
                    parts.push(json!({ "type": "image_url", "image_url": { "url": url } }));
                }
            }
            messages.push(json!({ "role": role, "content": parts }));
        } else {
            messages.push(json!({ "role": role, "content": content }));
        }
    }

    // Ollama defaults `stream` to `true` when omitted.
    let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(true);
    let mut out = json!({
        "model": body.get("model").and_then(Value::as_str).unwrap_or("auto"),
        "messages": messages,
        "stream": stream,
    });

    if let Some(tools) = body.get("tools").and_then(Value::as_array)
        && !tools.is_empty()
    {
        out["tools"] = Value::Array(tools.clone());
    }

    // Home Assistant omits `think` (or sends `null`/`false`) unless the user
    // explicitly enables "Think before responding". Default `enable_thinking`
    // to `false` so reasoning models (Qwen 3 / 3.5) don't burn minutes on
    // hidden `<think>` tokens during Assist commands.
    let enable_thinking = body.get("think").and_then(Value::as_bool).unwrap_or(false);
    out["chat_template_kwargs"] = json!({ "enable_thinking": enable_thinking });

    let mut num_ctx: Option<u32> = None;
    if let Some(opts) = body.get("options").and_then(Value::as_object) {
        if let Some(temp) = opts.get("temperature") {
            out["temperature"] = temp.clone();
        }
        if let Some(top_p) = opts.get("top_p") {
            out["top_p"] = top_p.clone();
        }
        if let Some(max_tok) = opts.get("num_predict").and_then(Value::as_i64)
            && max_tok > 0
        {
            out["max_tokens"] = json!(max_tok);
        }
        if let Some(stop) = opts.get("stop") {
            out["stop"] = stop.clone();
        }
        if let Some(ctx) = opts.get("num_ctx").and_then(Value::as_u64) {
            num_ctx = Some(ctx as u32);
        }
    }

    Ok((out, stream, num_ctx))
}

/// Converts a non-streaming OpenAI chat completion response into an Ollama
/// `/api/chat` response object, converting OpenAI string `arguments` into
/// Ollama's expected JSON object.
pub fn openai_to_ollama_chat_response(openai: &Value, model_id: &str) -> Value {
    let choice = openai
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first());
    let msg = choice.and_then(|c| c.get("message"));
    let content = msg
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .unwrap_or("");

    let mut ollama_msg = json!({
        "role": "assistant",
        "content": content,
    });

    if let Some(calls) = msg
        .and_then(|m| m.get("tool_calls"))
        .and_then(Value::as_array)
        && !calls.is_empty()
    {
        let mapped: Vec<Value> = calls
            .iter()
            .map(|c| {
                let func = c.get("function").unwrap_or(c);
                let name = func.get("name").and_then(Value::as_str).unwrap_or("");
                let args_val: Value = match func.get("arguments") {
                    Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
                    Some(other) => other.clone(),
                    None => json!({}),
                };
                json!({
                    "function": {
                        "name": name,
                        "arguments": args_val,
                    }
                })
            })
            .collect();
        ollama_msg["tool_calls"] = Value::Array(mapped);
    }

    let prompt_eval_count = openai
        .get("usage")
        .and_then(|u| u.get("prompt_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let eval_count = openai
        .get("usage")
        .and_then(|u| u.get("completion_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);

    json!({
        "model": model_id,
        "created_at": "2026-01-01T00:00:00Z",
        "message": ollama_msg,
        "done": true,
        "done_reason": "stop",
        "prompt_eval_count": prompt_eval_count,
        "eval_count": eval_count,
    })
}

/// Converts an Ollama `POST /api/generate` payload into an OpenAI
/// `/v1/chat/completions` request so `llama-server`'s `--jinja` chat template
/// still formats the prompt cleanly.
pub fn ollama_generate_to_openai_request(
    body: &Value,
) -> Result<(Value, bool, Option<u32>), String> {
    let prompt = body.get("prompt").and_then(Value::as_str).unwrap_or("");
    let mut messages = Vec::new();
    if let Some(sys) = body.get("system").and_then(Value::as_str)
        && !sys.trim().is_empty()
    {
        messages.push(json!({ "role": "system", "content": sys }));
    }
    messages.push(json!({ "role": "user", "content": prompt }));
    let mut synthetic = body.clone();
    synthetic["messages"] = Value::Array(messages);
    ollama_chat_to_openai_request(&synthetic)
}

/// Stateful incremental translator from OpenAI SSE chunks into Ollama NDJSON
/// lines (`application/x-ndjson`) for `/api/chat` and `/api/generate`.
pub struct OllamaNdjsonTranslator {
    model_id: String,
    is_generate: bool,
    line_buf: String,
    /// Accumulates partial streamed tool calls keyed by OpenAI tool index:
    /// `(name, args_json_str)`.
    tool_acc: std::collections::BTreeMap<usize, (String, String)>,
    eval_count: u64,
    finished: bool,
}

impl OllamaNdjsonTranslator {
    pub fn new(model_id: impl Into<String>, is_generate: bool) -> Self {
        Self {
            model_id: model_id.into(),
            is_generate,
            line_buf: String::new(),
            tool_acc: std::collections::BTreeMap::new(),
            eval_count: 0,
            finished: false,
        }
    }

    pub fn push_bytes(&mut self, bytes: &[u8]) -> String {
        if self.finished {
            return String::new();
        }
        self.line_buf.push_str(&String::from_utf8_lossy(bytes));
        let mut out = String::new();
        while let Some(pos) = self.line_buf.find('\n') {
            let line = self.line_buf[..pos].trim().to_string();
            self.line_buf.drain(..=pos);
            self.process_line(&line, &mut out);
        }
        out
    }

    pub fn finish(&mut self) -> String {
        let mut out = String::new();
        if !self.line_buf.trim().is_empty() {
            let trailing = std::mem::take(&mut self.line_buf);
            self.process_line(trailing.trim(), &mut out);
        }
        self.emit_done(&mut out);
        out
    }

    fn process_line(&mut self, line: &str, out: &mut String) {
        if self.finished {
            return;
        }
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            return;
        };
        if data == "[DONE]" {
            self.emit_done(out);
            return;
        }
        let Ok(chunk) = serde_json::from_str::<Value>(data) else {
            return;
        };
        let Some(delta) = chunk
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|c| c.first())
            .and_then(|c| c.get("delta"))
        else {
            return;
        };

        if !self.is_generate
            && let Some(thinking) = delta
                .get("reasoning_content")
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
        {
            self.eval_count += 1;
            let frame = json!({
                "model": self.model_id,
                "created_at": "2026-01-01T00:00:00Z",
                "message": { "role": "assistant", "content": "", "thinking": thinking },
                "done": false,
            });
            out.push_str(&frame.to_string());
            out.push('\n');
        }

        if let Some(text) = delta.get("content").and_then(Value::as_str)
            && !text.is_empty()
        {
            self.eval_count += 1;
            let frame = if self.is_generate {
                json!({
                    "model": self.model_id,
                    "created_at": "2026-01-01T00:00:00Z",
                    "response": text,
                    "done": false,
                })
            } else {
                json!({
                    "model": self.model_id,
                    "created_at": "2026-01-01T00:00:00Z",
                    "message": { "role": "assistant", "content": text },
                    "done": false,
                })
            };
            out.push_str(&frame.to_string());
            out.push('\n');
        }

        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for tc in calls {
                let idx = tc.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                let entry = self.tool_acc.entry(idx).or_default();
                if let Some(name) = tc
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(Value::as_str)
                    && !name.is_empty()
                {
                    entry.0.push_str(name);
                }
                if let Some(args) = tc
                    .get("function")
                    .and_then(|f| f.get("arguments"))
                    .and_then(Value::as_str)
                {
                    entry.1.push_str(args);
                }
            }
        }
    }

    fn emit_done(&mut self, out: &mut String) {
        if self.finished {
            return;
        }
        self.finished = true;

        // Emit accumulated tool calls as a final assistant message before `done: true`.
        if !self.is_generate && !self.tool_acc.is_empty() {
            let calls: Vec<Value> = self
                .tool_acc
                .values()
                .map(|(name, args_str)| {
                    let args_val: Value =
                        serde_json::from_str(args_str).unwrap_or_else(|_| json!({}));
                    json!({
                        "function": {
                            "name": name,
                            "arguments": args_val,
                        }
                    })
                })
                .collect();
            let tc_frame = json!({
                "model": self.model_id,
                "created_at": "2026-01-01T00:00:00Z",
                "message": { "role": "assistant", "content": "", "tool_calls": calls },
                "done": false,
            });
            out.push_str(&tc_frame.to_string());
            out.push('\n');
        }

        let done_frame = if self.is_generate {
            json!({
                "model": self.model_id,
                "created_at": "2026-01-01T00:00:00Z",
                "response": "",
                "done": true,
                "done_reason": "stop",
                "eval_count": self.eval_count,
            })
        } else {
            json!({
                "model": self.model_id,
                "created_at": "2026-01-01T00:00:00Z",
                "message": { "role": "assistant", "content": "" },
                "done": true,
                "done_reason": "stop",
                "eval_count": self.eval_count,
            })
        };
        out.push_str(&done_frame.to_string());
        out.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_ollama_chat_and_tool_calls_roundtrip() {
        let req = json!({
            "model": "qwen2.5-7b-instruct-q4_k_m",
            "stream": false,
            "messages": [
                { "role": "user", "content": "Turn on the kitchen lights" }
            ],
            "tools": [{
                "type": "function",
                "function": {
                    "name": "HassTurnOn",
                    "description": "Turn on an entity",
                    "parameters": { "type": "object", "properties": { "name": { "type": "string" } } }
                }
            }],
            "options": { "temperature": 0.2, "num_ctx": 8192 }
        });
        let (oai, stream, ctx) = ollama_chat_to_openai_request(&req).unwrap();
        assert!(!stream);
        assert_eq!(ctx, Some(8192));
        assert_eq!(oai["temperature"], 0.2);
        assert_eq!(oai["tools"].as_array().unwrap().len(), 1);

        let oai_resp = json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "",
                    "tool_calls": [{
                        "id": "call_0",
                        "type": "function",
                        "function": {
                            "name": "HassTurnOn",
                            "arguments": "{\"name\":\"kitchen lights\"}"
                        }
                    }]
                }
            }],
            "usage": { "prompt_tokens": 50, "completion_tokens": 12 }
        });
        let ollama = openai_to_ollama_chat_response(&oai_resp, "qwen2.5-7b-instruct-q4_k_m");
        assert_eq!(ollama["done"], true);
        assert_eq!(
            ollama["message"]["tool_calls"][0]["function"]["name"],
            "HassTurnOn"
        );
        // Critical for Home Assistant: arguments MUST be a JSON object, not a string!
        assert_eq!(
            ollama["message"]["tool_calls"][0]["function"]["arguments"]["name"],
            "kitchen lights"
        );
    }

    #[test]
    fn streams_ndjson_with_text_and_tool_calls() {
        let mut tr = OllamaNdjsonTranslator::new("qwen2.5-7b", false);
        let sse = b"data: {\"choices\":[{\"delta\":{\"content\":\"Turning on\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"HassTurnOn\",\"arguments\":\"{\\\"name\\\":\\\"lamp\\\"}\"}}]}}]}\n\ndata: [DONE]\n\n";
        let ndjson = tr.push_bytes(sse);
        let lines: Vec<Value> = ndjson
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0]["message"]["content"], "Turning on");
        assert_eq!(
            lines[1]["message"]["tool_calls"][0]["function"]["arguments"]["name"],
            "lamp"
        );
        assert_eq!(lines[2]["done"], true);
    }

    #[test]
    fn maps_think_flag_and_streams_reasoning_content() {
        let req = json!({
            "model": "qwen3.5-0.8b-q4_k_m",
            "think": false,
            "messages": [{ "role": "user", "content": "Hi" }]
        });
        let (oai, stream, _) = ollama_chat_to_openai_request(&req).unwrap();
        assert!(stream);
        assert_eq!(oai["chat_template_kwargs"]["enable_thinking"], false);

        let mut tr = OllamaNdjsonTranslator::new("qwen3.5-0.8b-q4_k_m", false);
        let sse = b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"plan\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"Done.\"}}]}\n\ndata: [DONE]\n\n";
        let lines: Vec<Value> = tr
            .push_bytes(sse)
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0]["message"]["thinking"], "plan");
        assert_eq!(lines[1]["message"]["content"], "Done.");
        assert_eq!(lines[2]["done"], true);
    }

    #[test]
    fn compacts_and_prunes_home_assistant_tools_without_breaking_active_domains() {
        let all_domains: Vec<Value> = KNOWN_HA_DOMAINS.iter().map(|&d| json!(d)).collect();
        let all_colors: Vec<Value> = (0..60).map(|i| json!(format!("color_{i}"))).collect();
        let mut req = json!({
            "model": "qwen3.5-4b-q4_k_m",
            "messages": [
                {
                    "role": "system",
                    "content": "Exposed entities:\n- names: Kitchen Light\n  domain: light\n  areas: Kitchen\n- names: Porch Switch\n  domain: switch\n"
                },
                { "role": "user", "content": "How many lights are on?" }
            ],
            "tools": [
                {
                    "type": "function",
                    "function": {
                        "name": "HassTurnOn",
                        "description": "Turns on/opens/presses a device or entity. For locks, this performs a 'lock' action. Use for lights, switches, fans, and more.",
                        "parameters": {
                            "type": "object",
                            "additionalProperties": false,
                            "properties": {
                                "name": { "type": "string", "description": "Very long description explaining what a name is in Home Assistant." },
                                "domain": {
                                    "type": "array",
                                    "description": "List of domains to filter by.",
                                    "items": { "type": "string", "enum": all_domains }
                                }
                            }
                        }
                    }
                },
                {
                    "type": "function",
                    "function": {
                        "name": "HassLightSet",
                        "description": "Sets the brightness percentage or color of a light.",
                        "parameters": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string", "description": "Light name." },
                                "color": { "type": "string", "enum": all_colors, "description": "CSS color name." }
                            }
                        }
                    }
                },
                {
                    "type": "function",
                    "function": {
                        "name": "HassVacuumStart",
                        "description": "Starts a vacuum cleaner.",
                        "parameters": { "type": "object", "properties": { "name": { "type": "string" } } }
                    }
                },
                {
                    "type": "function",
                    "function": {
                        "name": "HassLawnMowerStartMowing",
                        "description": "Starts a robotic lawn mower.",
                        "parameters": { "type": "object", "properties": { "name": { "type": "string" } } }
                    }
                }
            ]
        });

        let stats = compact_ha_request_tools(&mut req).expect("should compact HA tools");
        assert_eq!(stats.before_count, 4);
        assert_eq!(stats.after_count, 2, "vacuum & lawn_mower must be pruned");
        assert!(
            stats.after_bytes * 3 < stats.before_bytes,
            "compaction should shrink payload substantially: {} -> {}",
            stats.before_bytes,
            stats.after_bytes
        );

        let tools = req["tools"].as_array().unwrap();
        assert_eq!(tools[0]["function"]["name"], "HassTurnOn");
        let domain_enum =
            tools[0]["function"]["parameters"]["properties"]["domain"]["items"]["enum"]
                .as_array()
                .unwrap();
        assert_eq!(domain_enum.len(), 2);
        assert!(
            tools[0]["function"]["parameters"]["properties"]["name"]
                .get("description")
                .is_none()
        );

        assert_eq!(tools[1]["function"]["name"], "HassLightSet");
        // Giant 60-item color enum is dropped while type: string stays.
        assert_eq!(
            tools[1]["function"]["parameters"]["properties"]["color"]["type"],
            "string"
        );
        assert!(
            tools[1]["function"]["parameters"]["properties"]["color"]
                .get("enum")
                .is_none()
        );

        // Non-HA small requests are untouched.
        let mut non_ha = json!({
            "messages": [{ "role": "user", "content": "hi" }],
            "tools": [{ "type": "function", "function": { "name": "search_web", "parameters": {} } }]
        });
        assert!(compact_ha_request_tools(&mut non_ha).is_none());

        // HA 2026+ namespaced tools (`homeassistant__GetLiveContext`, `intent__HassTurnOn`,
        // `light__HassLightSet`, `vacuum__start`) must also be detected and pruned.
        let mut ha_2026 = json!({
            "model": "qwen3.5-4b-q4_k_m",
            "messages": [
                { "role": "system", "content": "Static Context:\n- names: Living Room\n  domain: light\n" },
                { "role": "user", "content": "how many lights are on?" }
            ],
            "tools": [
                { "type": "function", "function": { "name": "homeassistant__GetLiveContext", "description": "Get live state.", "parameters": { "type": "object", "properties": {} } } },
                { "type": "function", "function": { "name": "intent__HassTurnOn", "description": "Turn on.", "parameters": { "type": "object", "properties": {} } } },
                { "type": "function", "function": { "name": "light__HassLightSet", "description": "Set light.", "parameters": { "type": "object", "properties": {} } } },
                { "type": "function", "function": { "name": "vacuum__start", "description": "Start vacuum.", "parameters": { "type": "object", "properties": {} } } },
                { "type": "function", "function": { "name": "media_player__HassMediaPause", "description": "Pause media.", "parameters": { "type": "object", "properties": {} } } }
            ]
        });
        let s26 =
            compact_ha_request_tools(&mut ha_2026).expect("must compact HA 2026 namespaced tools");
        assert_eq!(s26.before_count, 5);
        assert_eq!(s26.after_count, 3, "vacuum and media_player must be pruned");
        let kept_names: Vec<&str> = ha_2026["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["function"]["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            kept_names,
            vec![
                "homeassistant__GetLiveContext",
                "intent__HassTurnOn",
                "light__HassLightSet"
            ]
        );
    }

    #[test]
    fn top_k_selects_relevant_tools_from_large_ha_catalog() {
        let mut tools = vec![
            json!({
                "type": "function",
                "function": {
                    "name": "homeassistant__GetLiveContext",
                    "description": "Provides real-time state of exposed entities.",
                    "parameters": { "type": "object", "properties": {} }
                }
            }),
            json!({
                "type": "function",
                "function": {
                    "name": "intent__HassTurnOn",
                    "description": "Turns on a device or entity.",
                    "parameters": { "type": "object", "properties": { "name": { "type": "string" } } }
                }
            }),
            json!({
                "type": "function",
                "function": {
                    "name": "intent__HassTurnOff",
                    "description": "Turns off a device or entity.",
                    "parameters": { "type": "object", "properties": { "name": { "type": "string" } } }
                }
            }),
            json!({
                "type": "function",
                "function": {
                    "name": "intent__HassToggle",
                    "description": "Toggles a device or entity.",
                    "parameters": { "type": "object", "properties": { "name": { "type": "string" } } }
                }
            }),
            json!({
                "type": "function",
                "function": {
                    "name": "intent__HassNevermind",
                    "description": "Cancels the current request.",
                    "parameters": { "type": "object", "properties": {} }
                }
            }),
        ];
        // Add 63 unrelated script/integration tools before the relevant light tool.
        for i in 0..63 {
            tools.push(json!({
                "type": "function",
                "function": {
                    "name": format!("script__unrelated_routine_{i}"),
                    "description": format!("Runs unrelated household automation number {i} on the hub with lots of extra schema prose."),
                    "parameters": {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "target": { "type": "string", "description": "Unused verbose parameter description." },
                            "mode": { "type": "string", "description": "Another unused verbose parameter description." }
                        }
                    }
                }
            }));
        }
        // Relevant light tool and a history tool buried at the end of the 70-tool list.
        tools.push(json!({
            "type": "function",
            "function": {
                "name": "light__HassLightSet",
                "description": "Sets brightness or color of a light.",
                "parameters": { "type": "object", "properties": { "brightness": { "type": "integer" } } }
            }
        }));
        tools.push(json!({
            "type": "function",
            "function": {
                "name": "script__custom_history_action",
                "description": "Previously invoked script.",
                "parameters": { "type": "object", "properties": {} }
            }
        }));
        assert_eq!(tools.len(), 70);

        let mut req = json!({
            "model": "qwen3.5-4b-q4_k_m",
            "messages": [
                {
                    "role": "system",
                    "content": "Exposed entities:\n- names: Kitchen Light\n  domain: light\n- names: Custom\n  domain: script\n"
                },
                {
                    "role": "assistant",
                    "content": "",
                    "tool_calls": [{
                        "function": { "name": "script__custom_history_action", "arguments": {} }
                    }]
                },
                { "role": "user", "content": "how many lights are on?" }
            ],
            "tools": tools,
        });

        let stats = compact_ha_request_tools(&mut req).expect("must compact 70-tool HA payload");
        assert_eq!(stats.before_count, 70);
        // Stable voice core (5 core + light__HassLightSet) + 1 history tool = 7;
        // zero unrelated `score == 0` scripts should be padded in.
        assert_eq!(stats.after_count, 7);
        assert!(
            stats.after_bytes < 2_500,
            "7 compacted tools should fit well under 2.5 KB, got {} bytes",
            stats.after_bytes
        );
        assert!(
            stats
                .kept_names
                .contains(&"homeassistant__GetLiveContext".to_string())
        );
        assert!(stats.kept_names.contains(&"intent__HassTurnOn".to_string()));
        assert!(
            stats
                .kept_names
                .contains(&"light__HassLightSet".to_string())
        );
        assert!(
            stats
                .kept_names
                .contains(&"script__custom_history_action".to_string())
        );
    }

    #[test]
    fn ha_voice_tools_stay_kv_cache_stable_across_turns_and_drop_admin_clutter() {
        let catalog_tools = json!([
            { "type": "function", "function": { "name": "automation__list_automations", "description": "List all automations.", "parameters": { "type": "object", "properties": {} } } },
            { "type": "function", "function": { "name": "blueprint__list_blueprints", "description": "List blueprints.", "parameters": { "type": "object", "properties": {} } } },
            { "type": "function", "function": { "name": "config__create_label", "description": "Create a registry label.", "parameters": { "type": "object", "properties": {} } } },
            { "type": "function", "function": { "name": "scene__get_config", "description": "Get scene YAML config.", "parameters": { "type": "object", "properties": {} } } },
            { "type": "function", "function": { "name": "script__list_scripts", "description": "List scripts.", "parameters": { "type": "object", "properties": {} } } },
            { "type": "function", "function": { "name": "history__get_history", "description": "Fetch entity state history over a time window.", "parameters": { "type": "object", "properties": { "entity_id": { "type": "string", "description": "Entity ID like light.bedroom_lamp_1" }, "hours": { "type": "integer", "description": "Hours of history to return" } } } } },
            { "type": "function", "function": { "name": "history__search_statistics", "description": "Query recorder long-term statistics.", "parameters": { "type": "object", "properties": {} } } },
            { "type": "function", "function": { "name": "homeassistant__GetLiveContext", "description": "Live entity state.", "parameters": { "type": "object", "properties": {} } } },
            { "type": "function", "function": { "name": "intent__HassTurnOn", "description": "Turn on.", "parameters": { "type": "object", "properties": { "name": { "type": "string", "description": "Verbose Hass param desc" } } } } },
            { "type": "function", "function": { "name": "intent__HassTurnOff", "description": "Turn off.", "parameters": { "type": "object", "properties": {} } } },
            { "type": "function", "function": { "name": "light__HassLightSet", "description": "Set brightness.", "parameters": { "type": "object", "properties": {} } } },
            { "type": "function", "function": { "name": "vacuum__start", "description": "Start vacuum.", "parameters": { "type": "object", "properties": {} } } },
            { "type": "function", "function": { "name": "config__update_label_settings", "description": "Update label.", "parameters": { "type": "object", "properties": {} } } }
        ]);

        let sys = "Exposed entities:\n- names: Bedroom Lamp 1\n  domain: light\n  areas: Bedroom\n";
        let mut turn1 = json!({
            "model": "qwen3.5-4b-q4_k_m",
            "messages": [
                { "role": "system", "content": sys },
                { "role": "user", "content": "how many lights are on in the bedroom" }
            ],
            "tools": catalog_tools.clone()
        });
        let mut turn2 = json!({
            "model": "qwen3.5-4b-q4_k_m",
            "messages": [
                { "role": "system", "content": sys },
                { "role": "user", "content": "how long have the lamps been on?" }
            ],
            "tools": catalog_tools.clone()
        });
        let s1 = compact_ha_request_tools(&mut turn1).unwrap();
        let s2 = compact_ha_request_tools(&mut turn2).unwrap();

        // Identical tool list & order across both turns -> 100% KV cache LCP hit!
        assert_eq!(s1.kept_names, s2.kept_names);
        assert_eq!(
            s1.kept_names,
            vec![
                "history__get_history",
                "history__search_statistics",
                "homeassistant__GetLiveContext",
                "intent__HassTurnOn",
                "intent__HassTurnOff",
                "light__HassLightSet",
            ]
        );
        // Non-Hass query tools keep concise parameter hints so Qwen knows how to call them.
        assert_eq!(
            turn1["tools"][0]["function"]["parameters"]["properties"]["entity_id"]["description"],
            "Entity ID like light.bedroom_lamp_1"
        );
        // Built-in Hass tools still strip parameter descriptions.
        assert!(
            turn1["tools"][3]["function"]["parameters"]["properties"]["name"]
                .get("description")
                .is_none()
        );

        // Admin queries explicitly opt into admin tools APPENDED AFTER the stable core.
        let mut admin_turn = json!({
            "model": "qwen3.5-4b-q4_k_m",
            "messages": [
                { "role": "system", "content": sys },
                { "role": "user", "content": "list my automations" }
            ],
            "tools": catalog_tools
        });
        let s_admin = compact_ha_request_tools(&mut admin_turn).unwrap();
        assert_eq!(&s_admin.kept_names[..6], s1.kept_names.as_slice());
        assert_eq!(s_admin.kept_names[6], "automation__list_automations");
    }
}
