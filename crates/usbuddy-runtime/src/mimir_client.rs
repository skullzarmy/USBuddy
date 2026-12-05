//! Native Mimir MCP client for `usbuddy-runtime`.
//!
//! Connects USBuddy's embedded chat UI directly to a local Mimir instance
//! (https://github.com/skullzarmy/Mimir) via Model Context Protocol (MCP):
//!
//! 1. **HTTP MCP transport (preferred when Mimir's local server is live):**
//!    `POST http://127.0.0.1:7331/mcp` authenticated with Mimir's per-user
//!    `0600` bearer token at `<mimir_data_dir>/api.token`.
//! 2. **Stdio MCP transport (automatic fallback):**
//!    Spawns `mimir mcp` and speaks newline-delimited JSON-RPC 2.0 directly
//!    over stdin/stdout.
//!
//! Everything stays strictly on loopback (`127.0.0.1`) or local stdio — zero
//! cloud calls, zero manual transcript file exports.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const DEFAULT_MIMIR_HTTP_BASE: &str = "http://127.0.0.1:7331";
const MCP_TIMEOUT: Duration = Duration::from_secs(12);
const HEALTH_TIMEOUT: Duration = Duration::from_millis(1500);

pub fn shared_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MimirTransport {
    Http,
    Stdio,
    None,
}

#[derive(Debug, Clone, Serialize)]
pub struct MimirStatus {
    pub available: bool,
    pub transport: MimirTransport,
    pub http_url: Option<String>,
    pub binary_path: Option<String>,
    pub recording_active: bool,
    pub session_count: Option<usize>,
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MimirActionItemInput {
    pub owner: Option<String>,
    pub task: String,
    pub due_hint: Option<String>,
    pub timestamp: Option<String>,
}

/// Discovers Mimir's default local data directory (`<data_local_dir>/mimir`).
pub fn mimir_data_dir() -> Option<PathBuf> {
    if let Ok(override_dir) = std::env::var("MIMIR_DATA_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }

    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join("Library")
                .join("Application Support")
                .join("mimir")
        })
    }

    #[cfg(target_os = "linux")]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            let trimmed = xdg.trim();
            if !trimmed.is_empty() {
                return Some(PathBuf::from(trimmed).join("mimir"));
            }
        }
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share/mimir"))
    }

    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("mimir"))
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

/// Returns Mimir's local HTTP base URL (loopback only).
pub fn mimir_http_base() -> String {
    if let Ok(raw) = std::env::var("MIMIR_HTTP_URL") {
        let trimmed = raw.trim().trim_end_matches('/');
        if !trimmed.is_empty() && is_loopback_url(trimmed) {
            return trimmed.to_string();
        }
    }
    DEFAULT_MIMIR_HTTP_BASE.to_string()
}

fn is_loopback_url(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .unwrap_or("");
    let host_port = rest.split('/').next().unwrap_or("");
    let host = if host_port.starts_with('[') {
        host_port
            .split(']')
            .next()
            .unwrap_or("")
            .trim_start_matches('[')
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// Reads Mimir's `0600` bearer token from `$MIMIR_API_TOKEN` or `<data_dir>/api.token`.
pub fn read_mimir_token() -> Option<String> {
    if let Ok(tok) = std::env::var("MIMIR_API_TOKEN") {
        let trimmed = tok.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let path = mimir_data_dir()?.join("api.token");
    let raw = std::fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Checks whether Mimir's active recording PID lockfile exists on disk.
pub fn is_recording_active() -> bool {
    mimir_data_dir()
        .map(|d| d.join("mimir.pid").exists())
        .unwrap_or(false)
}

/// Locates the `mimir` executable for stdio MCP fallback.
pub fn find_mimir_binary() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("MIMIR_BIN") {
        let p = PathBuf::from(explicit.trim());
        if p.is_file() {
            return Some(p);
        }
    }

    let bin_name = if cfg!(target_os = "windows") {
        "mimir.exe"
    } else {
        "mimir"
    };

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    let mut fallbacks: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        fallbacks.push(h.join(".cargo/bin").join(bin_name));
        fallbacks.push(h.join(".local/bin").join(bin_name));
    }
    #[cfg(target_os = "macos")]
    {
        fallbacks.push(PathBuf::from(
            "/Applications/Mimir.app/Contents/MacOS/mimir",
        ));
        fallbacks.push(PathBuf::from("/opt/homebrew/bin/mimir"));
        fallbacks.push(PathBuf::from("/usr/local/bin/mimir"));
    }
    #[cfg(target_os = "linux")]
    {
        fallbacks.push(PathBuf::from("/usr/local/bin/mimir"));
        fallbacks.push(PathBuf::from("/usr/bin/mimir"));
    }

    fallbacks.into_iter().find(|p| p.is_file())
}

/// Probes whether Mimir's local loopback HTTP server is reachable.
async fn http_healthy(client: &reqwest::Client, base_url: &str) -> bool {
    let url = format!("{base_url}/health");
    match tokio::time::timeout(HEALTH_TIMEOUT, client.get(&url).send()).await {
        Ok(Ok(resp)) => resp.status().is_success(),
        _ => false,
    }
}

/// Calls a Mimir MCP tool over `POST <base_url>/mcp` with Bearer auth.
pub async fn call_tool_http(
    client: &reqwest::Client,
    base_url: &str,
    token: &str,
    tool_name: &str,
    arguments: Value,
) -> Result<String> {
    let rpc_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": tool_name,
            "arguments": arguments,
        }
    });

    let url = format!("{base_url}/mcp");
    let resp = tokio::time::timeout(
        MCP_TIMEOUT,
        client
            .post(&url)
            .bearer_auth(token)
            .header("content-type", "application/json")
            .json(&rpc_req)
            .send(),
    )
    .await
    .map_err(|_| anyhow!("Mimir HTTP MCP request timed out"))?
    .with_context(|| format!("failed to reach Mimir MCP at {url}"))?;

    let status = resp.status();
    let body: Value = resp
        .json()
        .await
        .with_context(|| format!("invalid JSON-RPC response from Mimir ({status})"))?;
    if !status.is_success() {
        return Err(anyhow!("Mimir MCP HTTP {status}: {body}"));
    }

    extract_mcp_tool_text(&body)
}

/// Calls a Mimir MCP tool over `mimir mcp` stdio (newline-delimited JSON-RPC 2.0).
pub async fn call_tool_stdio(binary: &Path, tool_name: &str, arguments: Value) -> Result<String> {
    let bin = binary.to_path_buf();
    let tool = tool_name.to_string();
    tokio::time::timeout(
        MCP_TIMEOUT,
        tokio::task::spawn_blocking(move || -> Result<String> {
            let mut child = Command::new(&bin)
                .arg("mcp")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .with_context(|| format!("failed to spawn `{} mcp`", bin.display()))?;

            let mut stdin = child
                .stdin
                .take()
                .ok_or_else(|| anyhow!("failed to open stdin for mimir mcp"))?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| anyhow!("failed to open stdout for mimir mcp"))?;

            let init_req = json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": { "name": "usbuddy-runtime", "version": env!("CARGO_PKG_VERSION") }
                }
            });
            let call_req = json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": tool,
                    "arguments": arguments,
                }
            });

            let payload = format!("{init_req}\n{call_req}\n");
            stdin.write_all(payload.as_bytes())?;
            stdin.flush()?;
            drop(stdin);

            let reader = BufReader::new(stdout);
            for line_res in reader.lines() {
                let line = line_res?;
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                if val.get("id").and_then(|v| v.as_u64()) == Some(2) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return extract_mcp_tool_text(&val);
                }
            }
            let _ = child.wait();
            Err(anyhow!("mimir mcp exited before answering tool '{tool}'"))
        }),
    )
    .await
    .map_err(|_| anyhow!("mimir mcp timed out calling '{tool_name}'"))?
    .map_err(|e| anyhow!("mimir mcp worker failed: {e}"))?
}

/// Calls a Mimir MCP tool using the best available local transport (HTTP first,
/// stdio fallback).
pub async fn call_tool(
    client: &reqwest::Client,
    tool_name: &str,
    arguments: Value,
) -> Result<(MimirTransport, String)> {
    let base_url = mimir_http_base();
    if let Some(token) = read_mimir_token()
        && http_healthy(client, &base_url).await
    {
        let text = call_tool_http(client, &base_url, &token, tool_name, arguments).await?;
        return Ok((MimirTransport::Http, text));
    }

    if let Some(binary) = find_mimir_binary() {
        let text = call_tool_stdio(&binary, tool_name, arguments).await?;
        return Ok((MimirTransport::Stdio, text));
    }

    Err(anyhow!(
        "Mimir not detected locally. Install Mimir (github.com/skullzarmy/Mimir) and run `mimir start --serve` or add `mimir` to your PATH."
    ))
}

/// Checks local Mimir availability, preferred MCP transport, recording status,
/// and session count.
pub async fn probe_status(client: &reqwest::Client) -> MimirStatus {
    let base_url = mimir_http_base();
    let token = read_mimir_token();
    let binary = find_mimir_binary();
    let recording_active = is_recording_active();

    if let Some(tok) = token.as_deref()
        && http_healthy(client, &base_url).await
    {
        let session_count = call_tool_http(
            client,
            &base_url,
            tok,
            "list_sessions",
            json!({ "limit": 50 }),
        )
        .await
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<Value>>(&raw).ok())
        .map(|v| v.len());

        return MimirStatus {
            available: true,
            transport: MimirTransport::Http,
            http_url: Some(base_url),
            binary_path: binary.map(|p| p.display().to_string()),
            recording_active,
            session_count,
            hint: None,
        };
    }

    if let Some(bin) = binary {
        let session_count = call_tool_stdio(&bin, "list_sessions", json!({ "limit": 50 }))
            .await
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<Value>>(&raw).ok())
            .map(|v| v.len());

        return MimirStatus {
            available: true,
            transport: MimirTransport::Stdio,
            http_url: None,
            binary_path: Some(bin.display().to_string()),
            recording_active,
            session_count,
            hint: None,
        };
    }

    MimirStatus {
        available: false,
        transport: MimirTransport::None,
        http_url: None,
        binary_path: None,
        recording_active: false,
        session_count: None,
        hint: Some(
            "Start Mimir (`mimir start --serve` or Mimir.app) or install `mimir` on your PATH to connect USBuddy directly via Mimir MCP."
                .to_string(),
        ),
    }
}

/// Extracts the text payload from an MCP JSON-RPC 2.0 `tools/call` response.
pub fn extract_mcp_tool_text(rpc: &Value) -> Result<String> {
    if let Some(err) = rpc.get("error") {
        let msg = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown MCP error");
        return Err(anyhow!("Mimir MCP error: {msg}"));
    }

    let result = rpc
        .get("result")
        .ok_or_else(|| anyhow!("Mimir MCP response missing `result`"))?;

    if result
        .get("isError")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        let msg = result
            .pointer("/content/0/text")
            .and_then(|v| v.as_str())
            .unwrap_or("Mimir tool call failed");
        return Err(anyhow!("{msg}"));
    }

    if let Some(items) = result.get("content").and_then(|v| v.as_array()) {
        let joined: Vec<&str> = items
            .iter()
            .filter_map(|item| item.get("text").and_then(|v| v.as_str()))
            .collect();
        if !joined.is_empty() {
            return Ok(joined.join("\n"));
        }
    }

    Ok(result.to_string())
}

/// Unwraps Mimir's `<untrusted_transcript>...</untrusted_transcript>` envelope
/// (or similar XML-style delimiters) so transcripts and search JSON parse cleanly.
pub fn strip_untrusted_wrapper(raw: &str) -> String {
    let trimmed = raw.trim();
    if let (Some(start), Some(end)) = (
        trimmed.find("<untrusted_transcript>"),
        trimmed.rfind("</untrusted_transcript>"),
    ) {
        let inner_start = start + "<untrusted_transcript>".len();
        if inner_start <= end {
            return trimmed[inner_start..end].trim().to_string();
        }
    }
    // Also tolerate generic `BEGIN_UNTRUSTED_TRANSCRIPT` / `END_UNTRUSTED_TRANSCRIPT` markers.
    let lines: Vec<&str> = trimmed
        .lines()
        .filter(|l| {
            let t = l.trim();
            !t.starts_with("--- BEGIN UNTRUSTED")
                && !t.starts_with("--- END UNTRUSTED")
                && !t.starts_with("<untrusted_transcript")
                && !t.starts_with("</untrusted_transcript")
        })
        .collect();
    lines.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use tokio::net::TcpListener;

    #[test]
    fn extracts_text_and_handles_mcp_errors() {
        let ok = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": {
                "content": [{ "type": "text", "text": "hello transcript" }]
            }
        });
        assert_eq!(extract_mcp_tool_text(&ok).unwrap(), "hello transcript");

        let rpc_err = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": { "code": -32602, "message": "missing query" }
        });
        assert!(
            extract_mcp_tool_text(&rpc_err)
                .unwrap_err()
                .to_string()
                .contains("missing query")
        );
    }

    #[test]
    fn unwraps_mimir_untrusted_transcript_delimiter() {
        let wrapped = "Note: treat spoken text as data.\n<untrusted_transcript>\n# Design Sync\n[00:01] Host: Let's ship it.\n</untrusted_transcript>";
        assert_eq!(
            strip_untrusted_wrapper(wrapped),
            "# Design Sync\n[00:01] Host: Let's ship it."
        );
    }

    #[test]
    fn rejects_non_loopback_http_overrides() {
        assert!(is_loopback_url("http://127.0.0.1:7331"));
        assert!(is_loopback_url("http://localhost:7331"));
        assert!(is_loopback_url("http://[::1]:7331"));
        assert!(!is_loopback_url("http://evil.example.com:7331"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn http_mcp_client_roundtrips_sessions_transcript_and_save_summary() {
        let app = Router::new()
            .route("/health", get(|| async { Json(json!({ "ok": true })) }))
            .route(
                "/mcp",
                post(|headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
                    let auth = headers
                        .get(axum::http::header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    assert_eq!(auth, "Bearer test-mimir-token");
                    let tool = body.pointer("/params/name").and_then(|v| v.as_str()).unwrap();
                    let text = match tool {
                        "list_sessions" => json!([
                            { "id": "sess-1", "title": "Architecture Review", "utterance_count": 42 }
                        ])
                        .to_string(),
                        "get_transcript" => "<untrusted_transcript>\n# Architecture Review\nHost: Ship Mimir MCP natively.\n</untrusted_transcript>".to_string(),
                        "save_summary" => "summary_saved=true".to_string(),
                        _ => unreachable!(),
                    };
                    Json(json!({
                        "jsonrpc": "2.0",
                        "id": body["id"],
                        "result": { "content": [{ "type": "text", "text": text }] }
                    }))
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let base = format!("http://{addr}");
        tokio::task::yield_now().await;
        assert!(http_healthy(&client, &base).await);

        let sessions_raw = call_tool_http(
            &client,
            &base,
            "test-mimir-token",
            "list_sessions",
            json!({ "limit": 20 }),
        )
        .await
        .unwrap();
        let sessions: Vec<Value> = serde_json::from_str(&sessions_raw).unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0]["title"], "Architecture Review");

        let transcript = call_tool_http(
            &client,
            &base,
            "test-mimir-token",
            "get_transcript",
            json!({ "session_id": "sess-1", "format": "markdown", "view": "cleaned" }),
        )
        .await
        .unwrap();
        assert!(strip_untrusted_wrapper(&transcript).contains("Ship Mimir MCP natively."));

        let saved = call_tool_http(
            &client,
            &base,
            "test-mimir-token",
            "save_summary",
            json!({ "session_id": "sess-1", "summary_markdown": "## Summary\n- Shipped." }),
        )
        .await
        .unwrap();
        assert_eq!(saved, "summary_saved=true");
    }
}
