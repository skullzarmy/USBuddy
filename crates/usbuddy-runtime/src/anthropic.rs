//! Anthropic Messages API (`/v1/messages`) translation layer for the
//! Developer Bridge.
//!
//! Unlocks Claude Code and Anthropic-SDK clients against the local model on
//! the USB stick without depending on whether a given pinned `llama-server`
//! binary exposes native Anthropic routes. Translates requests to OpenAI
//! `/v1/chat/completions` and maps both JSON and SSE responses back to
//! Anthropic's exact event/message schema.

use serde_json::{Value, json};

/// Converts an Anthropic `POST /v1/messages` request body into an OpenAI
/// `/v1/chat/completions` payload understood by `llama-server`.
pub fn anthropic_to_openai_request(body: &Value) -> Result<(Value, bool), String> {
    let mut messages: Vec<Value> = Vec::new();

    // System prompt can be a string or an array of text blocks.
    if let Some(sys) = body.get("system") {
        let sys_text = match sys {
            Value::String(s) => s.clone(),
            Value::Array(blocks) => blocks
                .iter()
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        if !sys_text.trim().is_empty() {
            messages.push(json!({ "role": "system", "content": sys_text }));
        }
    }

    let raw_msgs = body
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing required 'messages' array".to_string())?;

    for msg in raw_msgs {
        let role = msg.get("role").and_then(Value::as_str).unwrap_or("user");
        match msg.get("content") {
            Some(Value::String(s)) => {
                messages.push(json!({ "role": role, "content": s }));
            }
            Some(Value::Array(blocks)) => {
                // Separate tool_result blocks (which become role:"tool" in OpenAI)
                // from text/image/tool_use content.
                let mut text_parts: Vec<Value> = Vec::new();
                let mut tool_calls: Vec<Value> = Vec::new();
                let mut tool_results: Vec<Value> = Vec::new();

                for block in blocks {
                    match block.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(t) = block.get("text").and_then(Value::as_str) {
                                text_parts.push(json!({ "type": "text", "text": t }));
                            }
                        }
                        Some("image") => {
                            if let Some(src) = block.get("source")
                                && src.get("type").and_then(Value::as_str) == Some("base64")
                                && let (Some(media), Some(data)) = (
                                    src.get("media_type").and_then(Value::as_str),
                                    src.get("data").and_then(Value::as_str),
                                )
                            {
                                text_parts.push(json!({
                                    "type": "image_url",
                                    "image_url": { "url": format!("data:{media};base64,{data}") }
                                }));
                            }
                        }
                        Some("tool_use") => {
                            let id = block.get("id").and_then(Value::as_str).unwrap_or("call_1");
                            let name = block.get("name").and_then(Value::as_str).unwrap_or("");
                            let input = block.get("input").cloned().unwrap_or_else(|| json!({}));
                            tool_calls.push(json!({
                                "id": id,
                                "type": "function",
                                "function": {
                                    "name": name,
                                    "arguments": serde_json::to_string(&input).unwrap_or_else(|_| "{}".into()),
                                }
                            }));
                        }
                        Some("tool_result") => {
                            let call_id = block
                                .get("tool_use_id")
                                .and_then(Value::as_str)
                                .unwrap_or("call_1");
                            let content = match block.get("content") {
                                Some(Value::String(s)) => s.clone(),
                                Some(Value::Array(arr)) => arr
                                    .iter()
                                    .filter_map(|b| b.get("text").and_then(Value::as_str))
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                                Some(other) => other.to_string(),
                                None => String::new(),
                            };
                            tool_results.push(json!({
                                "role": "tool",
                                "tool_call_id": call_id,
                                "content": content,
                            }));
                        }
                        _ => {}
                    }
                }

                if !tool_calls.is_empty() {
                    let combined_text: String = text_parts
                        .iter()
                        .filter_map(|p| p.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("\n");
                    messages.push(json!({
                        "role": "assistant",
                        "content": if combined_text.is_empty() { Value::Null } else { Value::String(combined_text) },
                        "tool_calls": tool_calls,
                    }));
                } else if !text_parts.is_empty() {
                    if text_parts.len() == 1
                        && text_parts[0].get("type").and_then(Value::as_str) == Some("text")
                    {
                        messages.push(json!({
                            "role": role,
                            "content": text_parts[0]["text"],
                        }));
                    } else {
                        messages.push(json!({ "role": role, "content": text_parts }));
                    }
                }

                for tr in tool_results {
                    messages.push(tr);
                }
            }
            _ => {}
        }
    }

    let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let mut out = json!({
        "model": body.get("model").and_then(Value::as_str).unwrap_or("local"),
        "messages": messages,
        "stream": stream,
    });

    if let Some(max_tokens) = body.get("max_tokens").and_then(Value::as_u64) {
        out["max_tokens"] = json!(max_tokens);
    }
    if let Some(temp) = body.get("temperature") {
        out["temperature"] = temp.clone();
    }
    if let Some(top_p) = body.get("top_p") {
        out["top_p"] = top_p.clone();
    }
    if let Some(stop) = body.get("stop_sequences") {
        out["stop"] = stop.clone();
    }
    if let Some(tools) = body.get("tools").and_then(Value::as_array) {
        let mapped: Vec<Value> = tools
            .iter()
            .filter_map(|t| {
                let name = t.get("name").and_then(Value::as_str)?;
                Some(json!({
                    "type": "function",
                    "function": {
                        "name": name,
                        "description": t.get("description").and_then(Value::as_str).unwrap_or(""),
                        "parameters": t.get("input_schema").cloned().unwrap_or_else(|| json!({"type": "object"})),
                    }
                }))
            })
            .collect();
        if !mapped.is_empty() {
            out["tools"] = Value::Array(mapped);
        }
    }

    Ok((out, stream))
}

/// Converts a non-streaming OpenAI chat completion response into an Anthropic
/// `message` response object.
pub fn openai_to_anthropic_response(openai: &Value, model_id: &str) -> Value {
    let id = openai
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("msg_usbuddy");
    let choice = openai
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first());

    let mut content_blocks: Vec<Value> = Vec::new();
    let mut has_tool_use = false;

    if let Some(msg) = choice.and_then(|c| c.get("message")) {
        if let Some(text) = msg.get("content").and_then(Value::as_str)
            && !text.is_empty()
        {
            content_blocks.push(json!({ "type": "text", "text": text }));
        }
        if let Some(calls) = msg.get("tool_calls").and_then(Value::as_array) {
            for call in calls {
                has_tool_use = true;
                let call_id = call.get("id").and_then(Value::as_str).unwrap_or("toolu_1");
                let name = call
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let args_str = call
                    .get("function")
                    .and_then(|f| f.get("arguments"))
                    .and_then(Value::as_str)
                    .unwrap_or("{}");
                let input: Value = serde_json::from_str(args_str).unwrap_or_else(|_| json!({}));
                content_blocks.push(json!({
                    "type": "tool_use",
                    "id": call_id,
                    "name": name,
                    "input": input,
                }));
            }
        }
    }

    let stop_reason = match choice
        .and_then(|c| c.get("finish_reason"))
        .and_then(Value::as_str)
    {
        Some("length") => "max_tokens",
        Some("tool_calls") => "tool_use",
        _ if has_tool_use => "tool_use",
        _ => "end_turn",
    };

    let input_tokens = openai
        .get("usage")
        .and_then(|u| u.get("prompt_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output_tokens = openai
        .get("usage")
        .and_then(|u| u.get("completion_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);

    json!({
        "id": id,
        "type": "message",
        "role": "assistant",
        "model": model_id,
        "content": content_blocks,
        "stop_reason": stop_reason,
        "stop_sequence": Value::Null,
        "usage": {
            "input_tokens": input_tokens,
            "output_tokens": output_tokens,
        }
    })
}

/// Converts a single OpenAI SSE `data: {...}` payload into Anthropic SSE frames.
pub fn openai_sse_chunk_to_anthropic_events(
    chunk_json: &Value,
    model_id: &str,
    started: &mut bool,
    output_tokens: &mut u64,
) -> String {
    let mut out = String::new();
    if !*started {
        *started = true;
        let msg_start = json!({
            "type": "message_start",
            "message": {
                "id": chunk_json.get("id").and_then(Value::as_str).unwrap_or("msg_usbuddy"),
                "type": "message",
                "role": "assistant",
                "model": model_id,
                "content": [],
                "stop_reason": Value::Null,
                "stop_sequence": Value::Null,
                "usage": { "input_tokens": 0, "output_tokens": 0 }
            }
        });
        out.push_str(&format!("event: message_start\ndata: {msg_start}\n\n"));
        let block_start = json!({
            "type": "content_block_start",
            "index": 0,
            "content_block": { "type": "text", "text": "" }
        });
        out.push_str(&format!(
            "event: content_block_start\ndata: {block_start}\n\n"
        ));
    }

    if let Some(choice) = chunk_json
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        && let Some(text) = choice
            .get("delta")
            .and_then(|d| d.get("content"))
            .and_then(Value::as_str)
        && !text.is_empty()
    {
        *output_tokens += 1;
        let delta = json!({
            "type": "content_block_delta",
            "index": 0,
            "delta": { "type": "text_delta", "text": text }
        });
        out.push_str(&format!("event: content_block_delta\ndata: {delta}\n\n"));
    }
    out
}

/// Emits the closing Anthropic SSE events when the OpenAI stream terminates.
pub fn anthropic_sse_finish(output_tokens: u64) -> String {
    let block_stop = json!({ "type": "content_block_stop", "index": 0 });
    let msg_delta = json!({
        "type": "message_delta",
        "delta": { "stop_reason": "end_turn", "stop_sequence": Value::Null },
        "usage": { "output_tokens": output_tokens }
    });
    let msg_stop = json!({ "type": "message_stop" });
    format!(
        "event: content_block_stop\ndata: {block_stop}\n\n\
         event: message_delta\ndata: {msg_delta}\n\n\
         event: message_stop\ndata: {msg_stop}\n\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_anthropic_request_and_response() {
        let req = json!({
            "model": "qwen2.5-coder-7b",
            "max_tokens": 256,
            "system": "Be concise.",
            "messages": [
                { "role": "user", "content": [{ "type": "text", "text": "Hello" }] }
            ],
            "stream": false
        });
        let (oai, stream) = anthropic_to_openai_request(&req).unwrap();
        assert!(!stream);
        assert_eq!(oai["messages"][0]["role"], "system");
        assert_eq!(oai["messages"][1]["content"], "Hello");

        let oai_resp = json!({
            "id": "chatcmpl-1",
            "choices": [{
                "message": { "role": "assistant", "content": "Hi there!" },
                "finish_reason": "stop"
            }],
            "usage": { "prompt_tokens": 12, "completion_tokens": 4 }
        });
        let anth = openai_to_anthropic_response(&oai_resp, "qwen2.5-coder-7b");
        assert_eq!(anth["type"], "message");
        assert_eq!(anth["stop_reason"], "end_turn");
        assert_eq!(anth["content"][0]["text"], "Hi there!");
        assert_eq!(anth["usage"]["output_tokens"], 4);
    }

    #[test]
    fn translates_sse_chunks() {
        let mut started = false;
        let mut tokens = 0;
        let chunk = json!({
            "id": "chatcmpl-2",
            "choices": [{ "delta": { "content": "ok" } }]
        });
        let events = openai_sse_chunk_to_anthropic_events(&chunk, "m", &mut started, &mut tokens);
        assert!(started);
        assert_eq!(tokens, 1);
        assert!(events.contains("event: message_start"));
        assert!(events.contains("event: content_block_delta"));
        assert!(anthropic_sse_finish(tokens).contains("event: message_stop"));
    }
}
