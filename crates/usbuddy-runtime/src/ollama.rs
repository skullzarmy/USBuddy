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

use serde_json::{Value, json};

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
}
