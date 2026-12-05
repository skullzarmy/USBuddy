//! Portable local voice execution (Whistle, whisper.cpp, Piper, sherpa-onnx/Kokoro)
//! and pure-Rust Home Assistant Wyoming TCP servers (STT on :10300, TTS on :10200).
//!
//! Zero host footprint: temporary WAV buffers are written to `/dev/shm` (RAM)
//! on Linux when available or OS temp otherwise — never to the USB drive.

use std::{
    collections::HashMap,
    fs,
    io::Write,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, OnceLock},
    time::UNIX_EPOCH,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::Notify,
};
use usbuddy_core::{
    compiled_version,
    engine::EngineTarget,
    layout::DriveLayout,
    voice::{
        InstalledVoiceModel, NeedleReplyMode, VoiceEngineKind, VoiceEngineStatus, VoicePrefs,
        VoiceRole, find_voice_model, installed_voice_models, resolve_voice_binary,
        verify_voice_model, voice_engine_dir, voice_engine_statuses,
    },
};

use crate::cactus_ffi::{self, NeedleDecision};

#[derive(Debug, Clone, Serialize)]
pub struct VoiceStatusResponse {
    pub engines: Vec<VoiceEngineStatus>,
    pub models: Vec<InstalledVoiceModel>,
    pub active_stt_model: Option<String>,
    pub active_tts_model: Option<String>,
    pub tts_speaker_id: u32,
    pub wyoming_stt_port: u16,
    pub wyoming_tts_port: u16,
    pub wyoming_stt_running: bool,
    pub wyoming_tts_running: bool,
    pub whistle_keywords: Vec<String>,
    pub stt_ready: bool,
    pub tts_ready: bool,
    pub needle3_ready: bool,
    pub needle_fast_path: bool,
    pub needle_min_confidence: f32,
    pub needle_reply_mode: NeedleReplyMode,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateVoicePrefsRequest {
    pub active_stt_model: Option<String>,
    pub active_tts_model: Option<String>,
    pub tts_speaker_id: Option<u32>,
    pub whistle_keywords: Option<Vec<String>>,
    pub needle_fast_path: Option<bool>,
    pub needle_min_confidence: Option<f32>,
    pub needle_reply_mode: Option<NeedleReplyMode>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TranscribeResponse {
    pub text: String,
    pub model: String,
    pub engine: VoiceEngineKind,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpeakRequest {
    pub text: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub speaker_id: Option<u32>,
}

/// OpenAI-compatible `/v1/audio/speech` request body.
#[derive(Debug, Clone, Deserialize)]
pub struct OpenAiSpeechRequest {
    #[serde(default)]
    pub model: Option<String>,
    pub input: String,
    #[serde(default)]
    pub voice: Option<String>,
}

/// Resolve the active runtime version directory name from `current.json`,
/// falling back to the compiled version string.
pub fn active_drive_version(layout: &DriveLayout) -> String {
    layout
        .read_current()
        .map(|c| c.active)
        .unwrap_or_else(|_| compiled_version().to_string())
}

/// Build a full voice status payload for `/api/voice/status`.
pub fn build_voice_status(
    layout: &DriveLayout,
    wyoming_stt_running: bool,
    wyoming_tts_running: bool,
) -> VoiceStatusResponse {
    let version = active_drive_version(layout);
    let target = EngineTarget::current_host().unwrap_or(EngineTarget::LINUX_X64);
    let engines = voice_engine_statuses(layout, &version, target);
    let models = installed_voice_models(layout);
    let prefs = VoicePrefs::load(layout);

    let active_stt_model = resolve_active_model(
        &models,
        &engines,
        prefs.active_stt_model.as_deref(),
        VoiceRole::Stt,
    )
    .map(|m| m.id.clone());
    let active_tts_model = resolve_active_model(
        &models,
        &engines,
        prefs.active_tts_model.as_deref(),
        VoiceRole::Tts,
    )
    .map(|m| m.id.clone());

    let needle3_ready = is_needle3_installed(layout);

    VoiceStatusResponse {
        stt_ready: active_stt_model.is_some(),
        tts_ready: active_tts_model.is_some(),
        needle3_ready,
        needle_fast_path: prefs.needle_fast_path,
        needle_min_confidence: prefs.needle_min_confidence,
        needle_reply_mode: prefs.needle_reply_mode,
        engines,
        models,
        active_stt_model,
        active_tts_model,
        tts_speaker_id: prefs.tts_speaker_id,
        wyoming_stt_port: prefs.wyoming_stt_port,
        wyoming_tts_port: prefs.wyoming_tts_port,
        wyoming_stt_running,
        wyoming_tts_running,
        whistle_keywords: prefs.whistle_keywords,
    }
}

/// True when both `libcactus` and `needle3.cact` are installed on the drive.
pub fn is_needle3_installed(layout: &DriveLayout) -> bool {
    let Some(target) = EngineTarget::current_host() else {
        return false;
    };
    let version = active_drive_version(layout);
    let has_lib = resolve_voice_binary(
        layout,
        &version,
        target,
        VoiceEngineKind::Whistle,
        VoiceRole::ToolRouter,
    )
    .is_some();
    if !has_lib {
        return false;
    }
    installed_voice_models(layout)
        .iter()
        .any(|m| m.id == "needle3")
}

/// Attempt to route a Home Assistant Assist turn with `needle3.cact` via `libcactus`.
/// Returns `None` when Needle 3 isn't installed on the drive.
pub fn try_needle3_route(
    layout: &DriveLayout,
    system_prompt: &str,
    ollama_tools: &[Value],
    user_input: &str,
) -> Option<Result<NeedleDecision, String>> {
    if !is_needle3_installed(layout) {
        return None;
    }
    let target = EngineTarget::current_host()?;
    let version = active_drive_version(layout);
    let lib_path = resolve_voice_binary(
        layout,
        &version,
        target,
        VoiceEngineKind::Whistle,
        VoiceRole::ToolRouter,
    )?;
    let model_path = match verify_voice_model(layout, "needle3") {
        Ok(p) => p,
        Err(e) => return Some(Err(format!("needle3 verification failed: {e}"))),
    };
    Some(cactus_ffi::run_needle3_route(
        &lib_path,
        &model_path,
        system_prompt,
        ollama_tools,
        user_input,
    ))
}

fn resolve_active_model<'a>(
    models: &'a [InstalledVoiceModel],
    engines: &[VoiceEngineStatus],
    preferred_id: Option<&str>,
    role: VoiceRole,
) -> Option<&'a InstalledVoiceModel> {
    let engine_installed =
        |kind: VoiceEngineKind| engines.iter().any(|e| e.engine == kind && e.installed);
    if let Some(pref) = preferred_id
        && let Some(m) = models
            .iter()
            .find(|m| m.role == role && m.id == pref && engine_installed(m.engine))
    {
        return Some(m);
    }
    // Prefer Whistle first for STT, Piper first for TTS, then any installed pair.
    let priority = match role {
        VoiceRole::Stt => &[
            VoiceEngineKind::Whistle,
            VoiceEngineKind::WhisperCpp,
            VoiceEngineKind::SherpaOnnx,
        ][..],
        VoiceRole::Tts => &[VoiceEngineKind::Piper, VoiceEngineKind::SherpaOnnx][..],
        VoiceRole::ToolRouter => &[VoiceEngineKind::Whistle][..],
    };
    for &eng in priority {
        if engine_installed(eng)
            && let Some(m) = models.iter().find(|m| m.role == role && m.engine == eng)
        {
            return Some(m);
        }
    }
    None
}

/// Return a RAM-backed temporary directory (`/dev/shm` on Linux when writable,
/// otherwise OS temp). Never writes to the USB drive.
fn ram_temp_dir() -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        let shm = Path::new("/dev/shm");
        if shm.is_dir() {
            return shm.to_path_buf();
        }
    }
    std::env::temp_dir()
}

/// Transcribe a WAV buffer using the requested (or active) STT engine & model.
pub fn transcribe_wav(
    layout: &DriveLayout,
    requested_model: Option<&str>,
    wav_bytes: &[u8],
    extra_keywords: &[String],
) -> Result<TranscribeResponse, String> {
    let version = active_drive_version(layout);
    let target = EngineTarget::current_host()
        .ok_or_else(|| "unsupported host platform for local voice".to_string())?;
    let engines = voice_engine_statuses(layout, &version, target);
    let models = installed_voice_models(layout);
    let prefs = VoicePrefs::load(layout);

    let chosen = resolve_active_model(
        &models,
        &engines,
        requested_model.or(prefs.active_stt_model.as_deref()),
        VoiceRole::Stt,
    )
    .ok_or_else(|| {
        "no STT voice engine + model installed (install Whistle, whisper.cpp, or sherpa-onnx in the installer)".to_string()
    })?;

    let bin = resolve_voice_binary(layout, &version, target, chosen.engine, VoiceRole::Stt)
        .ok_or_else(|| {
            format!(
                "STT engine binary for '{}' not found on drive",
                chosen.engine.id()
            )
        })?;
    let model_path = verify_voice_model_cached(layout, &chosen.id)?;

    let engine_dir = voice_engine_dir(layout, &version, target, chosen.engine);
    let text = match chosen.engine {
        VoiceEngineKind::Whistle => {
            let mut keywords = prefs.whistle_keywords.clone();
            keywords.extend(extra_keywords.iter().cloned());
            cactus_ffi::transcribe_whistle_wav(&bin, &model_path, wav_bytes, None, &keywords)?
        }
        VoiceEngineKind::WhisperCpp => {
            let mut tmp_wav = tempfile::Builder::new()
                .prefix("usbuddy-stt-")
                .suffix(".wav")
                .tempfile_in(ram_temp_dir())
                .map_err(|e| format!("create temp wav: {e}"))?;
            tmp_wav
                .write_all(wav_bytes)
                .and_then(|_| tmp_wav.flush())
                .map_err(|e| format!("write temp wav: {e}"))?;
            let mut cmd = Command::new(&bin);
            apply_shared_lib_env(&mut cmd, &engine_dir);
            cmd.arg("-m")
                .arg(&model_path)
                .arg("-f")
                .arg(tmp_wav.path())
                .arg("--no-timestamps")
                .arg("-nt");
            run_stt_command(cmd, "whisper.cpp")?
        }
        VoiceEngineKind::SherpaOnnx => {
            let mut tmp_wav = tempfile::Builder::new()
                .prefix("usbuddy-stt-")
                .suffix(".wav")
                .tempfile_in(ram_temp_dir())
                .map_err(|e| format!("create temp wav: {e}"))?;
            tmp_wav
                .write_all(wav_bytes)
                .and_then(|_| tmp_wav.flush())
                .map_err(|e| format!("write temp wav: {e}"))?;
            run_sherpa_stt(&bin, &engine_dir, &model_path, tmp_wav.path())?
        }
        VoiceEngineKind::Piper => {
            return Err("Piper is a TTS engine, not an STT engine".to_string());
        }
    };

    Ok(TranscribeResponse {
        text: text.trim().to_string(),
        model: chosen.id.clone(),
        engine: chosen.engine,
    })
}

/// Synthesize text to WAV bytes using the requested (or active) TTS engine & model.
/// Session-cached SHA256 verification for voice models so Piper / Whistle don't
/// re-hash 60+ MB ONNX files on every single utterance.
fn verify_voice_model_cached(layout: &DriveLayout, model_id: &str) -> Result<PathBuf, String> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (u64, u64)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));

    if let Some(spec) = find_voice_model(model_id)
        && !spec.is_tar_bz2
    {
        let file = layout
            .voice_models_dir()
            .join(spec.id)
            .join(spec.primary_file);
        if let Ok(meta) = fs::metadata(&file) {
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let fp = (meta.len(), mtime);
            if let Ok(guard) = cache.lock()
                && guard.get(&file) == Some(&fp)
            {
                return Ok(file);
            }
            let verified = verify_voice_model(layout, model_id)
                .map_err(|e| format!("voice model verification failed: {e}"))?;
            if let Ok(mut guard) = cache.lock() {
                guard.insert(verified.clone(), fp);
            }
            return Ok(verified);
        }
    }
    verify_voice_model(layout, model_id)
        .map_err(|e| format!("voice model verification failed: {e}"))
}

fn find_espeak_data_dir(bin: &Path, engine_dir: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(parent) = bin.parent() {
        candidates.push(parent.join("espeak-ng-data"));
        candidates.push(parent.join("share").join("espeak-ng-data"));
    }
    candidates.push(engine_dir.join("espeak-ng-data"));
    candidates.push(engine_dir.join("piper").join("espeak-ng-data"));
    candidates.into_iter().find(|p| p.is_dir())
}

pub fn synthesize_wav(
    layout: &DriveLayout,
    requested_model: Option<&str>,
    text: &str,
    speaker_id: Option<u32>,
) -> Result<Vec<u8>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("cannot synthesize empty text".to_string());
    }
    let version = active_drive_version(layout);
    let target = EngineTarget::current_host()
        .ok_or_else(|| "unsupported host platform for local voice".to_string())?;
    let engines = voice_engine_statuses(layout, &version, target);
    let models = installed_voice_models(layout);
    let prefs = VoicePrefs::load(layout);

    let chosen = resolve_active_model(
        &models,
        &engines,
        requested_model.or(prefs.active_tts_model.as_deref()),
        VoiceRole::Tts,
    )
    .ok_or_else(|| {
        "no TTS voice engine + model installed (install Piper or sherpa-onnx + Kokoro in the installer)".to_string()
    })?;

    let bin = resolve_voice_binary(layout, &version, target, chosen.engine, VoiceRole::Tts)
        .ok_or_else(|| {
            format!(
                "TTS engine binary for '{}' not found on drive",
                chosen.engine.id()
            )
        })?;
    let model_path = verify_voice_model_cached(layout, &chosen.id)?;

    let tmp_out = tempfile::Builder::new()
        .prefix("usbuddy-tts-")
        .suffix(".wav")
        .tempfile_in(ram_temp_dir())
        .map_err(|e| format!("create temp wav: {e}"))?;
    let out_path = tmp_out.path().to_path_buf();

    let engine_dir = voice_engine_dir(layout, &version, target, chosen.engine);
    let sid = speaker_id.unwrap_or(prefs.tts_speaker_id);

    match chosen.engine {
        VoiceEngineKind::Piper => {
            let mut cmd = Command::new(&bin);
            apply_shared_lib_env(&mut cmd, &engine_dir);
            if let Some(parent) = bin.parent() {
                cmd.current_dir(parent);
            }
            if let Some(espeak_dir) = find_espeak_data_dir(&bin, &engine_dir) {
                cmd.arg("--espeak_data").arg(espeak_dir);
            }
            cmd.arg("--model")
                .arg(&model_path)
                .arg("--output_file")
                .arg(&out_path)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            let mut child = cmd
                .spawn()
                .map_err(|e| format!("failed to spawn piper: {e}"))?;
            if let Some(mut stdin) = child.stdin.take() {
                let _ = writeln!(stdin, "{trimmed}");
            }
            let output = child
                .wait_with_output()
                .map_err(|e| format!("piper failed: {e}"))?;
            if !output.status.success() {
                let err = String::from_utf8_lossy(&output.stderr);
                return Err(format!(
                    "piper exited with {}: {}",
                    output.status,
                    err.trim()
                ));
            }
        }
        VoiceEngineKind::SherpaOnnx => {
            run_sherpa_kokoro_tts(&bin, &engine_dir, &model_path, &out_path, trimmed, sid)?;
        }
        VoiceEngineKind::Whistle | VoiceEngineKind::WhisperCpp => {
            return Err(format!(
                "{} is an STT engine, not a TTS engine",
                chosen.engine.id()
            ));
        }
    }

    fs::read(&out_path).map_err(|e| format!("read synthesized wav: {e}"))
}

fn run_stt_command(mut cmd: Command, label: &str) -> Result<String, String> {
    let output = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("failed to run {label}: {e}"))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "{label} exited with {}: {}",
            output.status,
            err.trim()
        ));
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    Ok(clean_transcript_output(&raw))
}

fn run_sherpa_stt(
    bin: &Path,
    engine_dir: &Path,
    model_dir: &Path,
    wav_path: &Path,
) -> Result<String, String> {
    let root = find_nested_model_root(model_dir);
    let tokens = root.join("tokens.txt");
    let mut cmd = Command::new(bin);
    apply_shared_lib_env(&mut cmd, engine_dir);
    cmd.arg(format!("--tokens={}", tokens.display()));

    if root.join("preprocess.onnx").is_file() {
        // Moonshine architecture
        let enc = find_first_matching(&root, "encode", ".onnx")
            .ok_or_else(|| "moonshine encoder onnx not found".to_string())?;
        let uncached = find_first_matching(&root, "uncached_decode", ".onnx")
            .ok_or_else(|| "moonshine uncached_decode onnx not found".to_string())?;
        let cached = find_first_matching(&root, "cached_decode", ".onnx")
            .ok_or_else(|| "moonshine cached_decode onnx not found".to_string())?;
        cmd.arg(format!(
            "--moonshine-preprocessor={}",
            root.join("preprocess.onnx").display()
        ))
        .arg(format!("--moonshine-encoder={}", enc.display()))
        .arg(format!(
            "--moonshine-uncached-decoder={}",
            uncached.display()
        ))
        .arg(format!("--moonshine-cached-decoder={}", cached.display()));
    } else if let Some(sv) = find_first_matching(&root, "model", ".onnx") {
        // SenseVoice architecture
        cmd.arg(format!("--sense-voice-model={}", sv.display()))
            .arg("--sense-voice-use-itn=1");
    } else {
        return Err(format!(
            "unrecognized sherpa-onnx STT model layout in {}",
            root.display()
        ));
    }

    cmd.arg(wav_path);
    let output = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("failed to run sherpa-onnx-offline: {e}"))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "sherpa-onnx-offline exited with {}: {}",
            output.status,
            err.trim()
        ));
    }
    // sherpa-onnx-offline logs JSON `{"text": "..."}` to stderr or stdout.
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    for line in combined.lines().rev() {
        if let Ok(v) = serde_json::from_str::<Value>(line.trim())
            && let Some(t) = v.get("text").and_then(|x| x.as_str())
        {
            return Ok(t.trim().to_string());
        }
    }
    Ok(clean_transcript_output(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

fn run_sherpa_kokoro_tts(
    bin: &Path,
    engine_dir: &Path,
    model_dir: &Path,
    out_wav: &Path,
    text: &str,
    sid: u32,
) -> Result<(), String> {
    let root = find_nested_model_root(model_dir);
    let model = if root.join("model.int8.onnx").is_file() {
        root.join("model.int8.onnx")
    } else {
        root.join("model.onnx")
    };
    let voices = root.join("voices.bin");
    let tokens = root.join("tokens.txt");
    let data_dir = root.join("espeak-ng-data");

    let mut cmd = Command::new(bin);
    apply_shared_lib_env(&mut cmd, engine_dir);
    cmd.arg(format!("--kokoro-model={}", model.display()))
        .arg(format!("--kokoro-voices={}", voices.display()))
        .arg(format!("--kokoro-tokens={}", tokens.display()))
        .arg(format!("--kokoro-data-dir={}", data_dir.display()))
        .arg(format!("--sid={sid}"))
        .arg(format!("--output-filename={}", out_wav.display()))
        .arg(text);

    let output = cmd
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("failed to run sherpa-onnx-offline-tts: {e}"))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "sherpa-onnx-offline-tts exited with {}: {}",
            output.status,
            err.trim()
        ));
    }
    Ok(())
}

fn find_nested_model_root(dir: &Path) -> PathBuf {
    if dir.join("tokens.txt").is_file() || dir.join("voices.bin").is_file() {
        return dir.to_path_buf();
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() && (p.join("tokens.txt").is_file() || p.join("voices.bin").is_file()) {
                return p;
            }
        }
    }
    dir.to_path_buf()
}

fn find_first_matching(dir: &Path, contains: &str, suffix: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if let Some(name) = p.file_name().and_then(|n| n.to_str())
            && name.contains(contains)
            && name.ends_with(suffix)
        {
            return Some(p);
        }
    }
    None
}

/// Set `LD_LIBRARY_PATH` / `DYLD_LIBRARY_PATH` / `PATH` so shared libraries
/// unpacked alongside the portable voice binary (`lib/`, sibling `.so`/`.dylib`/`.dll`)
/// load cleanly without any host installation.
fn apply_shared_lib_env(cmd: &mut Command, engine_dir: &Path) {
    let mut dirs = vec![engine_dir.to_path_buf(), engine_dir.join("lib")];
    if let Ok(entries) = fs::read_dir(engine_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                dirs.push(p.clone());
                dirs.push(p.join("lib"));
            }
        }
    }
    let joined = std::env::join_paths(dirs.into_iter().filter(|d| d.is_dir())).ok();
    if let Some(paths) = joined {
        #[cfg(target_os = "linux")]
        cmd.env("LD_LIBRARY_PATH", &paths);
        #[cfg(target_os = "macos")]
        cmd.env("DYLD_LIBRARY_PATH", &paths);
        #[cfg(target_os = "windows")]
        {
            let existing = std::env::var_os("PATH").unwrap_or_default();
            let mut all = std::env::split_paths(&paths).collect::<Vec<_>>();
            all.extend(std::env::split_paths(&existing));
            if let Ok(merged) = std::env::join_paths(all) {
                cmd.env("PATH", merged);
            }
        }
    }
}

fn clean_transcript_output(raw: &str) -> String {
    // Cactus / whisper-cli may emit JSON or plain lines. Handle both cleanly.
    let trimmed = raw.trim();
    if trimmed.starts_with('{')
        && let Ok(v) = serde_json::from_str::<Value>(trimmed)
        && let Some(t) = v.get("text").and_then(|x| x.as_str())
    {
        return t.trim().to_string();
    }
    trimmed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('['))
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------------------
// PCM <-> WAV helpers (16-bit signed LE PCM)
// ---------------------------------------------------------------------------

pub fn encode_pcm_to_wav(
    pcm: &[u8],
    sample_rate: u32,
    channels: u16,
    sample_width: u16,
) -> Vec<u8> {
    let bits_per_sample = sample_width * 8;
    let byte_rate = sample_rate * u32::from(channels) * u32::from(sample_width);
    let block_align = channels * sample_width;
    let data_len = pcm.len() as u32;
    let riff_len = 36u32.saturating_add(data_len);

    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits_per_sample.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

pub struct DecodedWav<'a> {
    pub sample_rate: u32,
    pub channels: u16,
    pub sample_width: u16,
    pub pcm: &'a [u8],
}

pub fn decode_wav(wav: &[u8]) -> Result<DecodedWav<'_>, String> {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err("invalid WAV header".to_string());
    }
    let mut pos = 12usize;
    let mut sample_rate = 22050u32;
    let mut channels = 1u16;
    let mut sample_width = 2u16;
    while pos + 8 <= wav.len() {
        let id = &wav[pos..pos + 4];
        let size = u32::from_le_bytes(wav[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let data_start = pos + 8;
        let data_end = data_start.saturating_add(size).min(wav.len());
        if id == b"fmt " && size >= 16 && data_end - data_start >= 16 {
            channels = u16::from_le_bytes([wav[data_start + 2], wav[data_start + 3]]);
            sample_rate = u32::from_le_bytes([
                wav[data_start + 4],
                wav[data_start + 5],
                wav[data_start + 6],
                wav[data_start + 7],
            ]);
            let bits = u16::from_le_bytes([wav[data_start + 14], wav[data_start + 15]]);
            sample_width = (bits / 8).max(1);
        } else if id == b"data" {
            return Ok(DecodedWav {
                sample_rate,
                channels,
                sample_width,
                pcm: &wav[data_start..data_end],
            });
        }
        pos = data_start.saturating_add(size + (size % 2));
    }
    Err("WAV missing data chunk".to_string())
}

// ---------------------------------------------------------------------------
// Pure-Rust Home Assistant Wyoming TCP Protocol (STT + TTS)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct WyomingEvent {
    pub event_type: String,
    pub data: Value,
    pub payload: Vec<u8>,
}

pub async fn read_wyoming_event<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
) -> std::io::Result<Option<WyomingEvent>> {
    let mut line = String::new();
    let n = reader.read_line(&mut line).await?;
    if n == 0 {
        return Ok(None);
    }
    let header: Value = serde_json::from_str(line.trim()).map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("wyoming header: {e}"),
        )
    })?;
    let event_type = header
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let data_length = header
        .get("data_length")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let payload_length = header
        .get("payload_length")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;

    let mut data = header.get("data").cloned().unwrap_or_else(|| json!({}));
    if data_length > 0 {
        let mut buf = vec![0u8; data_length];
        reader.read_exact(&mut buf).await?;
        if let Ok(extra) = serde_json::from_slice::<Value>(&buf) {
            data = extra;
        }
    }
    let mut payload = Vec::new();
    if payload_length > 0 {
        payload.resize(payload_length, 0);
        reader.read_exact(&mut payload).await?;
    }
    Ok(Some(WyomingEvent {
        event_type,
        data,
        payload,
    }))
}

pub async fn write_wyoming_event<W: tokio::io::AsyncWrite + Unpin>(
    writer: &mut W,
    event_type: &str,
    data: Value,
    payload: &[u8],
) -> std::io::Result<()> {
    let data_bytes = if data.is_object() && !data.as_object().unwrap().is_empty() {
        serde_json::to_vec(&data).unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut header = json!({
        "type": event_type,
        "version": compiled_version(),
    });
    if !data_bytes.is_empty() {
        header["data_length"] = json!(data_bytes.len());
    }
    if !payload.is_empty() {
        header["payload_length"] = json!(payload.len());
    }
    let mut line = serde_json::to_string(&header).unwrap_or_else(|_| "{}".to_string());
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    if !data_bytes.is_empty() {
        writer.write_all(&data_bytes).await?;
    }
    if !payload.is_empty() {
        writer.write_all(payload).await?;
    }
    writer.flush().await
}

/// Spawn the Home Assistant Wyoming STT TCP server (default port 10300).
pub async fn spawn_wyoming_stt(
    layout: DriveLayout,
    bind: IpAddr,
    port: u16,
    shutdown: Arc<Notify>,
) -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind(SocketAddr::new(bind, port)).await?;
    let local_addr = listener.local_addr()?;
    if let Some(listener6) = crate::bind_ipv6_companion(bind, local_addr.port()) {
        let l6 = layout.clone();
        let s6 = shutdown.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = s6.notified() => break,
                    accepted = listener6.accept() => {
                        if let Ok((stream, _)) = accepted {
                            let l = l6.clone();
                            tokio::spawn(async move {
                                let _ = handle_wyoming_stt_conn(l, stream).await;
                            });
                        }
                    }
                }
            }
        });
    }
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown.notified() => break,
                accepted = listener.accept() => {
                    if let Ok((stream, _)) = accepted {
                        let l = layout.clone();
                        tokio::spawn(async move {
                            let _ = handle_wyoming_stt_conn(l, stream).await;
                        });
                    }
                }
            }
        }
    });
    Ok(local_addr)
}

/// Spawn the Home Assistant Wyoming TTS TCP server (default port 10200).
pub async fn spawn_wyoming_tts(
    layout: DriveLayout,
    bind: IpAddr,
    port: u16,
    shutdown: Arc<Notify>,
) -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind(SocketAddr::new(bind, port)).await?;
    let local_addr = listener.local_addr()?;
    if let Some(listener6) = crate::bind_ipv6_companion(bind, local_addr.port()) {
        let l6 = layout.clone();
        let s6 = shutdown.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = s6.notified() => break,
                    accepted = listener6.accept() => {
                        if let Ok((stream, _)) = accepted {
                            let l = l6.clone();
                            tokio::spawn(async move {
                                let _ = handle_wyoming_tts_conn(l, stream).await;
                            });
                        }
                    }
                }
            }
        });
    }
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown.notified() => break,
                accepted = listener.accept() => {
                    if let Ok((stream, _)) = accepted {
                        let l = layout.clone();
                        tokio::spawn(async move {
                            let _ = handle_wyoming_tts_conn(l, stream).await;
                        });
                    }
                }
            }
        }
    });
    Ok(local_addr)
}

async fn handle_wyoming_stt_conn(layout: DriveLayout, stream: TcpStream) -> std::io::Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);

    let mut pcm = Vec::<u8>::new();
    let mut rate = 16000u32;
    let mut width = 2u16;
    let mut channels = 1u16;
    let mut requested_model: Option<String> = None;

    while let Some(ev) = read_wyoming_event(&mut reader).await? {
        match ev.event_type.as_str() {
            "describe" => {
                let installed: Vec<Value> = installed_voice_models(&layout)
                    .into_iter()
                    .filter(|m| m.role == VoiceRole::Stt)
                    .map(|m| {
                        let lic = find_voice_model(&m.id).map(|s| s.license).unwrap_or("Apache-2.0");
                        json!({
                            "name": m.id,
                            "description": m.display_name,
                            "installed": true,
                            "languages": m.languages,
                            "version": compiled_version(),
                            "attribution": { "name": lic, "url": "https://github.com/skullzarmy/USBuddy" }
                        })
                    })
                    .collect();
                let info = json!({
                    "asr": [{
                        "name": "usbuddy-stt",
                        "description": "USBuddy Local STT (Whistle / whisper.cpp / sherpa-onnx)",
                        "installed": true,
                        "version": compiled_version(),
                        "attribution": { "name": "USBuddy", "url": "https://github.com/skullzarmy/USBuddy" },
                        "models": installed,
                    }]
                });
                write_wyoming_event(&mut write_half, "info", info, &[]).await?;
            }
            "transcribe" => {
                pcm.clear();
                requested_model = ev
                    .data
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned);
            }
            "audio-start" => {
                pcm.clear();
                if let Some(r) = ev.data.get("rate").and_then(|v| v.as_u64()) {
                    rate = r as u32;
                }
                if let Some(w) = ev.data.get("width").and_then(|v| v.as_u64()) {
                    width = w as u16;
                }
                if let Some(c) = ev.data.get("channels").and_then(|v| v.as_u64()) {
                    channels = c as u16;
                }
            }
            "audio-chunk" => {
                pcm.extend_from_slice(&ev.payload);
            }
            "audio-stop" => {
                let wav = encode_pcm_to_wav(&pcm, rate, channels, width);
                let l = layout.clone();
                let req_m = requested_model.clone();
                let stt_res = tokio::task::spawn_blocking(move || {
                    transcribe_wav(&l, req_m.as_deref(), &wav, &[])
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                match stt_res {
                    Ok(res) => {
                        write_wyoming_event(
                            &mut write_half,
                            "transcript",
                            json!({ "text": res.text }),
                            &[],
                        )
                        .await?;
                    }
                    Err(err) => {
                        eprintln!("USBuddy Wyoming STT error: {err}");
                        write_wyoming_event(
                            &mut write_half,
                            "error",
                            json!({ "text": err, "code": "stt_failed" }),
                            &[],
                        )
                        .await?;
                    }
                }
                pcm.clear();
            }
            _ => {}
        }
    }
    Ok(())
}

async fn handle_wyoming_tts_conn(layout: DriveLayout, stream: TcpStream) -> std::io::Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);

    while let Some(ev) = read_wyoming_event(&mut reader).await? {
        match ev.event_type.as_str() {
            "describe" => {
                let voices: Vec<Value> = installed_voice_models(&layout)
                    .into_iter()
                    .filter(|m| m.role == VoiceRole::Tts)
                    .map(|m| {
                        let lic = find_voice_model(&m.id).map(|s| s.license).unwrap_or("MIT");
                        json!({
                            "name": m.id,
                            "description": m.display_name,
                            "installed": true,
                            "languages": m.languages,
                            "version": compiled_version(),
                            "attribution": { "name": lic, "url": "https://github.com/skullzarmy/USBuddy" }
                        })
                    })
                    .collect();
                let info = json!({
                    "tts": [{
                        "name": "usbuddy-tts",
                        "description": "USBuddy Local TTS (Piper / Kokoro)",
                        "installed": true,
                        "version": compiled_version(),
                        "attribution": { "name": "USBuddy", "url": "https://github.com/skullzarmy/USBuddy" },
                        "voices": voices,
                    }]
                });
                write_wyoming_event(&mut write_half, "info", info, &[]).await?;
            }
            "synthesize" => {
                let text = ev
                    .data
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let voice_name = ev
                    .data
                    .get("voice")
                    .and_then(|v| v.get("name"))
                    .and_then(|v| v.as_str())
                    .map(ToOwned::to_owned);
                let l = layout.clone();
                let wav_res = tokio::task::spawn_blocking(move || {
                    synthesize_wav(&l, voice_name.as_deref(), &text, None)
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));

                match wav_res {
                    Ok(wav) => match decode_wav(&wav) {
                        Ok(decoded) => {
                            let fmt = json!({
                                "rate": decoded.sample_rate,
                                "width": decoded.sample_width,
                                "channels": decoded.channels,
                            });
                            write_wyoming_event(&mut write_half, "audio-start", fmt.clone(), &[])
                                .await?;
                            for chunk in decoded.pcm.chunks(4096) {
                                write_wyoming_event(
                                    &mut write_half,
                                    "audio-chunk",
                                    fmt.clone(),
                                    chunk,
                                )
                                .await?;
                            }
                            write_wyoming_event(&mut write_half, "audio-stop", json!({}), &[])
                                .await?;
                        }
                        Err(err) => {
                            eprintln!("USBuddy Wyoming TTS decode error: {err}");
                            write_wyoming_event(
                                &mut write_half,
                                "error",
                                json!({ "text": err, "code": "tts_decode_failed" }),
                                &[],
                            )
                            .await?;
                        }
                    },
                    Err(err) => {
                        eprintln!("USBuddy Wyoming TTS error: {err}");
                        write_wyoming_event(
                            &mut write_half,
                            "error",
                            json!({ "text": err, "code": "tts_failed" }),
                            &[],
                        )
                        .await?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn pcm_wav_round_trip() {
        let pcm: Vec<u8> = (0..160u8).collect();
        let wav = encode_pcm_to_wav(&pcm, 16000, 1, 2);
        let decoded = decode_wav(&wav).unwrap();
        assert_eq!(decoded.sample_rate, 16000);
        assert_eq!(decoded.channels, 1);
        assert_eq!(decoded.sample_width, 2);
        assert_eq!(decoded.pcm, pcm.as_slice());
    }

    #[tokio::test]
    async fn wyoming_stt_describe_returns_info() {
        let dir = tempfile::tempdir().unwrap();
        let layout = DriveLayout::new(dir.path());
        layout.initialize_structure("0.1.5").unwrap();

        let shutdown = Arc::new(Notify::new());
        let addr = spawn_wyoming_stt(layout, IpAddr::V4(Ipv4Addr::LOCALHOST), 0, shutdown.clone())
            .await
            .unwrap();

        let stream = TcpStream::connect(addr).await.unwrap();
        let (r, mut w) = stream.into_split();
        let mut reader = BufReader::new(r);

        write_wyoming_event(&mut w, "describe", json!({}), &[])
            .await
            .unwrap();
        let reply = read_wyoming_event(&mut reader).await.unwrap().unwrap();
        assert_eq!(reply.event_type, "info");
        assert!(reply.data.get("asr").is_some());
        shutdown.notify_waiters();
    }
}
