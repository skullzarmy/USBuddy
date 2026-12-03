//! Local Privacy MCP Server (`usbuddy-runtime mcp --drive <path>`).
//!
//! Speaks standard Model Context Protocol (MCP) JSON-RPC 2.0 over stdio so
//! cloud assistants (Claude Code, Copilot, Cursor, etc.) can offload sensitive
//! chunks to the offline model on the USB stick (`summarize_locally`,
//! `redact_locally`, `classify_locally`) without sensitive bytes leaving the
//! host.
//!
//! Preserves every USBuddy invariant:
//! - Zero host footprint: no files written to host or drive.
//! - RAM-fit Red gate enforced before spawning `llama-server`.
//! - Clean teardown: `llama-server` is killed when stdin reaches EOF.

use std::{
    io::{self, BufRead, Write},
    net::TcpListener,
    path::PathBuf,
    sync::Arc,
};

use serde_json::{Value, json};
use usbuddy_core::compiled_version;

use crate::{
    DEFAULT_IDLE_TIMEOUT_SECS, DEFAULT_PORT, RuntimeState, bridge_model_ids, chats,
    ensure_bridge_model, kill_llama_server, load_state_with_llama_port,
};

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

/// Picks a free ephemeral loopback port so `usbuddy-runtime mcp` never collides
/// with an already-running `usbuddy-runtime serve` instance on port 8766.
fn pick_free_loopback_port() -> anyhow::Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}

pub fn run_mcp(drive: PathBuf, preferred_model: Option<String>) -> anyhow::Result<()> {
    let llama_port = pick_free_loopback_port()?;
    let state = Arc::new(load_state_with_llama_port(
        drive,
        DEFAULT_IDLE_TIMEOUT_SECS,
        DEFAULT_PORT,
        llama_port,
    )?);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    let stdin = io::stdin();
    let mut stdout = io::stdout();

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("parse error: {e}") }
                });
                writeln!(stdout, "{err}")?;
                stdout.flush()?;
                continue;
            }
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications have no `id` and expect no response.
        if id.is_none() {
            continue;
        }
        let id = id.unwrap();

        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "usbuddy-local-privacy",
                        "version": compiled_version(),
                    }
                }
            }),
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions() }
            }),
            "tools/call" => {
                let res = rt.block_on(handle_tool_call(
                    &state,
                    preferred_model.as_deref(),
                    &params,
                ));
                match res {
                    Ok(text) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": text }],
                            "isError": false
                        }
                    }),
                    Err(msg) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{ "type": "text", "text": msg }],
                            "isError": true
                        }
                    }),
                }
            }
            other => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("method not found: {other}") }
            }),
        };

        writeln!(stdout, "{response}")?;
        stdout.flush()?;
    }

    kill_llama_server(&state.llama_process);
    Ok(())
}

pub fn tool_definitions() -> Value {
    json!([
        {
            "name": "summarize_locally",
            "description": "Summarize sensitive text completely offline using the local model on the USBuddy drive so raw bytes never leave the machine.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "Sensitive text to summarize locally." },
                    "focus": { "type": "string", "description": "Optional angle or question to focus the summary on." },
                    "max_sentences": { "type": "integer", "description": "Optional approximate sentence ceiling." }
                },
                "required": ["text"]
            }
        },
        {
            "name": "redact_locally",
            "description": "Strip PII, secrets, API keys, names, emails, and internal hostnames locally on the USBuddy drive before sending text to a cloud model.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "Text to redact offline." },
                    "categories": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional categories to prioritize (e.g. names, emails, secrets, ip_addresses)."
                    }
                },
                "required": ["text"]
            }
        },
        {
            "name": "classify_locally",
            "description": "Classify sensitive text into one of the provided labels offline using the local model on the USBuddy drive.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "Sensitive text to classify locally." },
                    "labels": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Allowed target labels."
                    }
                },
                "required": ["text", "labels"]
            }
        }
    ])
}

fn build_tool_prompt(name: &str, args: &Value) -> Result<(String, String), String> {
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "missing required 'text' argument".to_string())?;

    match name {
        "summarize_locally" => {
            let focus = args.get("focus").and_then(Value::as_str).unwrap_or("");
            let max_s = args
                .get("max_sentences")
                .and_then(Value::as_u64)
                .map(|n| format!(" Limit your summary to at most {n} sentences."))
                .unwrap_or_default();
            let focus_clause = if focus.is_empty() {
                String::new()
            } else {
                format!(" Focus specifically on: {focus}.")
            };
            Ok((
                format!(
                    "You are an offline summarization engine. Summarize the user's text faithfully without inventing details and without copying unnecessary sensitive identifiers.{focus_clause}{max_s}"
                ),
                text.to_string(),
            ))
        }
        "redact_locally" => {
            let cats = args
                .get("categories")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    "names, emails, phone numbers, addresses, API keys, tokens, passwords, account numbers, internal hostnames, and IP addresses".into()
                });
            Ok((
                format!(
                    "You are an offline privacy redaction engine. Return ONLY the redacted text with {cats} replaced by numbered placeholders like [PERSON_1], [EMAIL_1], [SECRET_1]. Preserve formatting and non-sensitive meaning."
                ),
                text.to_string(),
            ))
        }
        "classify_locally" => {
            let labels: Vec<&str> = args
                .get("labels")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if labels.is_empty() {
                return Err("missing required non-empty 'labels' array".into());
            }
            Ok((
                format!(
                    "You are an offline classifier. Choose the single best label from [{}] and respond with a compact JSON object {{\"label\": \"...\", \"reason\": \"...\"}} without repeating sensitive input text.",
                    labels.join(", ")
                ),
                text.to_string(),
            ))
        }
        other => Err(format!("unknown tool '{other}'")),
    }
}

async fn handle_tool_call(
    state: &RuntimeState,
    preferred_model: Option<&str>,
    params: &Value,
) -> Result<String, String> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing tool 'name'".to_string())?;
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let (system_prompt, user_prompt) = build_tool_prompt(name, &args)?;

    let target_model = preferred_model
        .map(str::to_string)
        .or_else(|| bridge_model_ids(state).into_iter().next())
        .ok_or_else(|| "no models installed on this USBuddy drive".to_string())?;

    let prefs = chats::RuntimePrefs::load(&state.layout.runtime_prefs_path());
    let _served = ensure_bridge_model(state, Some(&target_model), prefs.bridge_ctx_tokens)
        .await
        .map_err(|e| e.message)?;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!(
            "http://127.0.0.1:{}/v1/chat/completions",
            state.llama_port
        ))
        .json(&json!({
            "model": target_model,
            "temperature": 0.1,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt }
            ]
        }))
        .send()
        .await
        .map_err(|e| format!("local llama-server call failed: {e}"))?;

    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("invalid response from llama-server: {e}"))?;
    body.get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "llama-server returned no message content".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposes_three_privacy_tools_and_builds_prompts() {
        let tools = tool_definitions();
        assert_eq!(tools.as_array().unwrap().len(), 3);

        let (sys, usr) = build_tool_prompt(
            "redact_locally",
            &json!({ "text": "Email Alice at alice@corp.com" }),
        )
        .unwrap();
        assert!(sys.contains("offline privacy redaction"));
        assert!(usr.contains("alice@corp.com"));

        assert!(
            build_tool_prompt("classify_locally", &json!({ "text": "x", "labels": [] })).is_err()
        );
    }
}
