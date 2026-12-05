//! Safe Rust FFI wrapper over Cactus Compute's `libcactus` (`4.2.2`) shared
//! library (`libloading`), powering BOTH:
//! - **Whistle STT** (`whistle.cact`, 16.9 MB) with true keyword biasing
//! - **Needle 3 Tool Router** (`needle3.cact`, 35.3 MB) with grammar-constrained
//!   function calling, calibrated confidence scores, and clean off-topic refusal.
//!
//! Zero Python, zero subprocess spawn overhead, zero writes to the USB drive.
//! Matches the exact `cactus.h` 4.2.2 C ABI.

use std::{
    ffi::{CStr, CString, c_char, c_float, c_int, c_uchar, c_ulonglong},
    fs,
    path::{Path, PathBuf},
    ptr,
    sync::{Mutex, OnceLock},
};

use libloading::Library;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const CACTUS_TEXT: c_int = 1;
const CACTUS_SPEECH: c_int = 2;

const TRANSCRIBE_BUF_CAP: usize = 256 * 1024;
const COMPLETE_BUF_CAP: usize = 128 * 1024;

type FnLoad = unsafe extern "C" fn(*const c_uchar, c_ulonglong) -> c_int;
type FnModels = unsafe extern "C" fn() -> c_int;
type FnLastError = unsafe extern "C" fn() -> *const c_char;
type FnInit = unsafe extern "C" fn(*const c_char, *const c_char, *const c_char) -> c_int;
type FnComplete =
    unsafe extern "C" fn(*const c_char, *const c_float, c_int, c_int, *mut c_char, c_int) -> c_int;
type FnReset = unsafe extern "C" fn();
type FnSetThreads = unsafe extern "C" fn(c_int);
type FnTranscribe = unsafe extern "C" fn(
    *const c_float,
    c_int,
    *const c_char,
    *const c_char,
    c_int,
    *mut c_char,
    c_int,
) -> c_int;

struct LoadedCactus {
    lib_path: PathBuf,
    _lib: Library,
    fn_load: FnLoad,
    fn_models: FnModels,
    fn_last_error: FnLastError,
    fn_init: FnInit,
    fn_complete: FnComplete,
    fn_reset: FnReset,
    fn_transcribe: FnTranscribe,
    loaded_whistle: Option<PathBuf>,
    loaded_needle: Option<PathBuf>,
    /// Cached `(system_prompt, tools_json)` already prefilled in Needle 3's KV
    /// cache via `cactus_init`. When unchanged across turns, `cactus_reset()`
    /// rewinds only the user turn in 0 ms without re-prefilling thousands of
    /// prefix tokens.
    cached_needle_prefix: Option<(String, String)>,
}

// Safety: all access to `LoadedCactus` is serialized through a single global
// `Mutex` (Cactus's own C runtime is single-engine serialized).
unsafe impl Send for LoadedCactus {}

static CACTUS_SINGLETON: OnceLock<Mutex<Option<LoadedCactus>>> = OnceLock::new();

fn with_cactus<T>(
    lib_path: &Path,
    f: impl FnOnce(&mut LoadedCactus) -> Result<T, String>,
) -> Result<T, String> {
    let lock = CACTUS_SINGLETON.get_or_init(|| Mutex::new(None));
    let mut guard = lock
        .lock()
        .map_err(|_| "cactus runtime lock poisoned".to_string())?;

    let needs_load = match guard.as_ref() {
        Some(loaded) => loaded.lib_path != lib_path,
        None => true,
    };
    if needs_load {
        let loaded = unsafe { load_library(lib_path)? };
        *guard = Some(loaded);
    }
    let engine = guard.as_mut().unwrap();
    f(engine)
}

unsafe fn load_library(lib_path: &Path) -> Result<LoadedCactus, String> {
    let lib = unsafe { Library::new(lib_path) }
        .map_err(|e| format!("failed to load libcactus at {}: {e}", lib_path.display()))?;

    let fn_load: FnLoad = *unsafe { lib.get(b"cactus_load\0") }
        .map_err(|e| format!("libcactus missing cactus_load: {e}"))?;
    let fn_models: FnModels = *unsafe { lib.get(b"cactus_models\0") }
        .map_err(|e| format!("libcactus missing cactus_models: {e}"))?;
    let fn_last_error: FnLastError = *unsafe { lib.get(b"cactus_last_error\0") }
        .map_err(|e| format!("libcactus missing cactus_last_error: {e}"))?;
    let fn_init: FnInit = *unsafe { lib.get(b"cactus_init\0") }
        .map_err(|e| format!("libcactus missing cactus_init: {e}"))?;
    let fn_complete: FnComplete = *unsafe { lib.get(b"cactus_complete\0") }
        .map_err(|e| format!("libcactus missing cactus_complete: {e}"))?;
    let fn_reset: FnReset = *unsafe { lib.get(b"cactus_reset\0") }
        .map_err(|e| format!("libcactus missing cactus_reset: {e}"))?;
    let fn_transcribe: FnTranscribe = *unsafe { lib.get(b"cactus_transcribe\0") }
        .map_err(|e| format!("libcactus missing cactus_transcribe: {e}"))?;
    if let Ok(fn_set_threads) = unsafe { lib.get::<FnSetThreads>(b"cactus_set_threads\0") } {
        // 0 tells Cactus 4.2+ to auto-select the optimal CPU thread count.
        unsafe { (*fn_set_threads)(0) };
    }

    Ok(LoadedCactus {
        lib_path: lib_path.to_path_buf(),
        _lib: lib,
        fn_load,
        fn_models,
        fn_last_error,
        fn_init,
        fn_complete,
        fn_reset,
        fn_transcribe,
        loaded_whistle: None,
        loaded_needle: None,
        cached_needle_prefix: None,
    })
}

impl LoadedCactus {
    fn last_error(&self) -> String {
        let ptr = unsafe { (self.fn_last_error)() };
        if ptr.is_null() {
            return "unknown cactus error".to_string();
        }
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }

    fn ensure_model_loaded(&mut self, path: &Path, expected_mask: c_int) -> Result<(), String> {
        let already = match expected_mask {
            CACTUS_SPEECH => self.loaded_whistle.as_deref() == Some(path),
            CACTUS_TEXT => self.loaded_needle.as_deref() == Some(path),
            _ => false,
        };
        let mask = unsafe { (self.fn_models)() };
        if already && (mask & expected_mask) != 0 {
            return Ok(());
        }
        let bytes = fs::read(path)
            .map_err(|e| format!("failed to read cactus weights {}: {e}", path.display()))?;
        let rc = unsafe { (self.fn_load)(bytes.as_ptr(), bytes.len() as c_ulonglong) };
        if rc < 0 {
            return Err(format!(
                "cactus_load({}) failed (rc={rc}): {}",
                path.display(),
                self.last_error()
            ));
        }
        match expected_mask {
            CACTUS_SPEECH => self.loaded_whistle = Some(path.to_path_buf()),
            CACTUS_TEXT => {
                self.loaded_needle = Some(path.to_path_buf());
                self.cached_needle_prefix = None;
            }
            _ => {}
        }
        Ok(())
    }
}

/// Transcribe 16 kHz mono WAV bytes via `libcactus` + `whistle.cact` in RAM.
pub fn transcribe_whistle_wav(
    lib_path: &Path,
    whistle_path: &Path,
    wav_bytes: &[u8],
    language: Option<&str>,
    keywords: &[String],
) -> Result<String, String> {
    let samples = wav_bytes_to_f32_16k(wav_bytes)?;
    if samples.is_empty() {
        return Ok(String::new());
    }
    let lang_c = language
        .filter(|s| !s.trim().is_empty())
        .map(CString::new)
        .transpose()
        .map_err(|e| format!("invalid language: {e}"))?;
    let kw_joined = keywords.join("\n");
    let kw_c = if kw_joined.trim().is_empty() {
        None
    } else {
        Some(CString::new(kw_joined).map_err(|e| format!("invalid keywords: {e}"))?)
    };

    with_cactus(lib_path, |engine| {
        engine.ensure_model_loaded(whistle_path, CACTUS_SPEECH)?;
        let mut out = vec![0u8; TRANSCRIBE_BUF_CAP];
        let rc = unsafe {
            (engine.fn_transcribe)(
                samples.as_ptr(),
                samples.len() as c_int,
                lang_c.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
                kw_c.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
                0,
                out.as_mut_ptr() as *mut c_char,
                out.len() as c_int,
            )
        };
        if rc < 0 {
            return Err(format!("cactus_transcribe failed: {}", engine.last_error()));
        }
        let raw = c_buf_to_string(&out);
        if let Ok(v) = serde_json::from_str::<Value>(&raw)
            && let Some(text) = v.get("text").and_then(|t| t.as_str())
        {
            return Ok(text.trim().to_string());
        }
        Ok(raw.trim().to_string())
    })
}

/// Parsed response from Needle 3 (`needle3.cact`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NeedleToolCall {
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NeedleDecision {
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub success: bool,
    #[serde(default)]
    pub function_calls: Vec<NeedleToolCall>,
    #[serde(default)]
    pub confidence: f32,
    #[serde(default)]
    pub reasoning: String,
    #[serde(default)]
    pub suppressed_calls: Vec<NeedleToolCall>,
}

/// Convert OpenAI / Ollama `tools` array into Needle 3's flat tool-schema array.
///
/// Ollama/OpenAI pass `[{"type": "function", "function": {"name", "description", "parameters"}}]`;
/// Needle 3 consumes `[{"name", "description", "parameters"}]`.
pub fn ollama_tools_to_needle_json(tools: &[Value]) -> String {
    let converted: Vec<Value> = tools
        .iter()
        .filter_map(|t| {
            let func = t.get("function").unwrap_or(t);
            let name = func.get("name")?.as_str()?;
            let description = func
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or("");
            let parameters = func.get("parameters").cloned().unwrap_or_else(|| {
                json!({
                    "type": "object",
                    "properties": {},
                    "required": []
                })
            });
            Some(json!({
                "name": name,
                "description": description,
                "parameters": parameters,
            }))
        })
        .collect();
    serde_json::to_string(&converted).unwrap_or_else(|_| "[]".to_string())
}

/// Conservative UTF-8 byte cap before invoking Needle 3's 8,192-token context
/// window (~3.2 bytes/token on JSON schemas) so oversized prompts skip in 0 ms
/// instead of spending 30+ seconds failing inside `cactus_init`.
const NEEDLE3_MAX_PREFIX_BYTES: usize = 24_000;

/// Run Needle 3 (`needle3.cact`) against a user utterance + Home Assistant tool schemas.
pub fn run_needle3_route(
    lib_path: &Path,
    needle_path: &Path,
    system_prompt: &str,
    ollama_tools: &[Value],
    user_input: &str,
) -> Result<NeedleDecision, String> {
    let tools_json = ollama_tools_to_needle_json(ollama_tools);
    let prefix_bytes = system_prompt.len().saturating_add(tools_json.len());
    if prefix_bytes > NEEDLE3_MAX_PREFIX_BYTES {
        return Err(format!(
            "prefix too large for needle3 8k context ({prefix_bytes} bytes > {NEEDLE3_MAX_PREFIX_BYTES} byte fast-skip limit)"
        ));
    }
    let sys_c = CString::new(system_prompt).map_err(|e| format!("invalid system prompt: {e}"))?;
    let tools_c =
        CString::new(tools_json.as_str()).map_err(|e| format!("invalid tools json: {e}"))?;
    let input_c = CString::new(user_input).map_err(|e| format!("invalid input: {e}"))?;

    with_cactus(lib_path, |engine| {
        engine.ensure_model_loaded(needle_path, CACTUS_TEXT)?;
        let prefix_unchanged = engine
            .cached_needle_prefix
            .as_ref()
            .is_some_and(|(s, t)| s == system_prompt && t == &tools_json);
        if prefix_unchanged {
            // Rewind only the previous user turn while keeping the prefilled
            // system + tools KV cache intact (0 ms instead of re-prefilling!).
            unsafe { (engine.fn_reset)() };
        } else {
            // Cactus 4.2+ `cactus_init` returns >= 0 (prefilled prefix token
            // count) on success, and < 0 on error.
            let init_rc =
                unsafe { (engine.fn_init)(sys_c.as_ptr(), tools_c.as_ptr(), ptr::null()) };
            if init_rc < 0 {
                engine.cached_needle_prefix = None;
                return Err(format!(
                    "cactus_init(needle3) failed (rc={init_rc}): {}",
                    engine.last_error()
                ));
            }
            engine.cached_needle_prefix = Some((system_prompt.to_string(), tools_json.clone()));
        }
        let mut out = vec![0u8; COMPLETE_BUF_CAP];
        let rc = unsafe {
            (engine.fn_complete)(
                input_c.as_ptr(),
                ptr::null(),
                0,
                512,
                out.as_mut_ptr() as *mut c_char,
                out.len() as c_int,
            )
        };
        if rc < 0 {
            // Invalidate cached prefix on completion error so next turn re-inits cleanly.
            engine.cached_needle_prefix = None;
            return Err(format!(
                "cactus_complete(needle3) failed (rc={rc}): {}",
                engine.last_error()
            ));
        }
        let raw = c_buf_to_string(&out);
        serde_json::from_str::<NeedleDecision>(&raw)
            .map_err(|e| format!("failed to parse needle3 JSON ({e}): {raw}"))
    })
}

/// Format a concise, spoken-friendly confirmation from Home Assistant tool
/// results when running in `FastConfirm` mode (zero LLM wake-up on 2–4 GB Pis).
pub fn format_fast_tool_confirmation(tool_outputs: &[String]) -> String {
    for raw in tool_outputs.iter().rev() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            if let Some(speech) = v
                .pointer("/speech/plain/speech")
                .or_else(|| v.get("message"))
                .or_else(|| v.get("result"))
                .and_then(|s| s.as_str())
                && !speech.trim().is_empty()
            {
                return speech.trim().to_string();
            }
            if let Some(err) = v.get("error").and_then(|s| s.as_str()) {
                return format!("Sorry, that failed: {err}");
            }
        }
    }
    "Done.".to_string()
}

fn c_buf_to_string(buf: &[u8]) -> String {
    let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..nul]).into_owned()
}

/// Decode 16-bit PCM WAV bytes into 16 kHz mono f32 samples in `[-1.0, 1.0]`.
pub fn wav_bytes_to_f32_16k(wav: &[u8]) -> Result<Vec<f32>, String> {
    let decoded = crate::voice_runtime::decode_wav(wav)?;
    if decoded.sample_width != 2 {
        return Err(format!(
            "unsupported WAV sample width {} bytes (expected 16-bit PCM)",
            decoded.sample_width
        ));
    }
    let ch = usize::from(decoded.channels.max(1));
    let frame_bytes = ch * 2;
    let mut mono = Vec::with_capacity(decoded.pcm.len() / frame_bytes);
    for frame in decoded.pcm.chunks_exact(frame_bytes) {
        let mut sum = 0.0f32;
        for c in 0..ch {
            let s = i16::from_le_bytes([frame[c * 2], frame[c * 2 + 1]]);
            sum += f32::from(s) / 32768.0;
        }
        mono.push(sum / ch as f32);
    }
    if decoded.sample_rate == 16000 || mono.is_empty() {
        return Ok(mono);
    }
    let ratio = decoded.sample_rate as f64 / 16000.0;
    let out_len = ((mono.len() as f64) / ratio).round().max(1.0) as usize;
    let mut resampled = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src = (i as f64) * ratio;
        let idx = (src.floor() as usize).min(mono.len() - 1);
        let next = (idx + 1).min(mono.len() - 1);
        let frac = (src - src.floor()) as f32;
        resampled.push(mono[idx] * (1.0 - frac) + mono[next] * frac);
    }
    Ok(resampled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_ollama_tools_to_needle_schema() {
        let tools = vec![json!({
            "type": "function",
            "function": {
                "name": "HassTurnOff",
                "description": "Turn off a device or light",
                "parameters": {
                    "type": "object",
                    "properties": { "name": { "type": "string" } },
                    "required": ["name"]
                }
            }
        })];
        let out: Value = serde_json::from_str(&ollama_tools_to_needle_json(&tools)).unwrap();
        assert_eq!(out[0]["name"], "HassTurnOff");
        assert_eq!(out[0]["parameters"]["required"][0], "name");
    }

    #[test]
    fn parses_needle_decision_envelope() {
        let raw = r#"{
            "type": "call",
            "success": true,
            "function_calls": [{"name": "HassLightSet", "arguments": {"area": "living room", "brightness": 30}}],
            "reasoning": "'living room' -> area; '30' -> brightness",
            "confidence": 0.94
        }"#;
        let d: NeedleDecision = serde_json::from_str(raw).unwrap();
        assert!(d.success);
        assert_eq!(d.function_calls.len(), 1);
        assert_eq!(d.function_calls[0].name, "HassLightSet");
        assert!(d.confidence >= 0.9);
    }

    #[test]
    fn decodes_and_resamples_wav_to_16k_f32() {
        // 32 samples at 32 kHz -> 16 samples at 16 kHz.
        let mut pcm = Vec::new();
        for _ in 0..32 {
            pcm.extend_from_slice(&16384i16.to_le_bytes());
        }
        let wav = crate::voice_runtime::encode_pcm_to_wav(&pcm, 32000, 1, 2);
        let samples = wav_bytes_to_f32_16k(&wav).unwrap();
        assert_eq!(samples.len(), 16);
        assert!((samples[0] - 0.5).abs() < 0.01);
    }

    #[test]
    fn formats_fast_confirmation_from_ha_tool_response() {
        let ha_json = r#"{"speech":{"plain":{"speech":"Turned off kitchen lights"}}}"#;
        assert_eq!(
            format_fast_tool_confirmation(&[ha_json.to_string()]),
            "Turned off kitchen lights"
        );
        assert_eq!(format_fast_tool_confirmation(&[]), "Done.");
    }
}
