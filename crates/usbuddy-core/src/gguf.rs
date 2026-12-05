//! Minimal streaming GGUF metadata reader.
//!
//! Reads just the architecture-relevant metadata from a GGUF file's header —
//! enough to compute exact KV-cache size per token and cap the runtime UI's
//! context slider to what the model was trained for. Tensor data is never
//! touched; large tokenizer arrays are skipped directly via `Seek` so models
//! with 150k–262k vocabularies (Qwen 3.5, Gemma 4, Llama 3) parse cleanly even
//! when architecture keys appear after multi-megabyte tokenizer tables.
//!
//! Also supports hybrid-attention architectures (Qwen 3.5 Gated DeltaNet,
//! LFM 2.5, Gemma 3/4, Granite Hybrid) where `*.attention.head_count_kv` is a
//! per-layer array (with `0` on linear/SSM layers) and where explicit
//! `*.attention.key_length` / `*.attention.value_length` override
//! `embedding_length / head_count`.
//!
//! GGUF format reference:
//! <https://github.com/ggml-org/ggml/blob/master/docs/gguf.md>

use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

use serde::{Deserialize, Serialize};

const GGUF_MAGIC: &[u8; 4] = b"GGUF";
/// Safety cap on total header metadata read/skipped (64 MiB) so malformed
/// files cannot cause unbounded I/O.
const MAX_HEADER_BYTES: u64 = 64 * 1024 * 1024;

/// The architecture fields the RAM-fit advisor needs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchMeta {
    pub architecture: String,
    /// Number of transformer blocks (layers).
    pub block_count: u32,
    /// Number of attention heads.
    pub head_count: u32,
    /// Representative KV heads per attention layer (equals `head_count` when
    /// the model isn't GQA).
    pub head_count_kv: u32,
    /// Hidden dimension.
    pub embedding_length: u32,
    /// Maximum context the model was trained for, in tokens.
    pub context_length: u32,
    /// Sum of KV heads across all layers. For uniform transformers this equals
    /// `block_count * head_count_kv`; for hybrid models (e.g. Qwen 3.5 where
    /// only 1 in 4 layers uses full KV attention) this sums only the layers
    /// that actually allocate a KV cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_kv_heads: Option<u64>,
    /// Explicit K head dimension (`*.attention.key_length`) when declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_length: Option<u32>,
    /// Explicit V head dimension (`*.attention.value_length`) when declared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_length: Option<u32>,
}

impl ArchMeta {
    /// KV-cache bytes per token, assuming f16 cache (llama.cpp's default).
    ///
    /// Formula: `total_kv_heads * (key_dim + value_dim) * 2 bytes (f16)`,
    /// where `total_kv_heads` defaults to `block_count * head_count_kv` and
    /// `key_dim`/`value_dim` default to `embedding_length / head_count`.
    pub fn kv_bytes_per_token_f16(&self) -> u64 {
        let default_head_dim = (self.embedding_length / self.head_count.max(1)) as u64;
        let k_dim = self
            .key_length
            .map(u64::from)
            .filter(|&v| v > 0)
            .unwrap_or(default_head_dim);
        let v_dim = self
            .value_length
            .map(u64::from)
            .filter(|&v| v > 0)
            .unwrap_or(k_dim);
        let total_kv_heads = self
            .total_kv_heads
            .unwrap_or_else(|| self.block_count as u64 * self.head_count_kv as u64);
        total_kv_heads
            .saturating_mul(k_dim.saturating_add(v_dim))
            .saturating_mul(2)
    }
}

/// Reads `path` and returns its [`ArchMeta`] if it's a GGUF v2/v3 file with
/// the expected fields. Returns `None` for non-GGUF files, IO failures, or
/// when required fields are missing.
pub fn read_arch_meta(path: &Path) -> Option<ArchMeta> {
    let file = File::open(path).ok()?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    parse_reader(&mut reader)
}

// ---------------------------------------------------------------------------
// Streaming parser internals
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValueType {
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    F32,
    Bool,
    String,
    Array,
    U64,
    I64,
    F64,
}

impl ValueType {
    fn from_u32(v: u32) -> Option<Self> {
        Some(match v {
            0 => Self::U8,
            1 => Self::I8,
            2 => Self::U16,
            3 => Self::I16,
            4 => Self::U32,
            5 => Self::I32,
            6 => Self::F32,
            7 => Self::Bool,
            8 => Self::String,
            9 => Self::Array,
            10 => Self::U64,
            11 => Self::I64,
            12 => Self::F64,
            _ => return None,
        })
    }

    fn fixed_byte_len(self) -> Option<u64> {
        match self {
            Self::U8 | Self::I8 | Self::Bool => Some(1),
            Self::U16 | Self::I16 => Some(2),
            Self::U32 | Self::I32 | Self::F32 => Some(4),
            Self::U64 | Self::I64 | Self::F64 => Some(8),
            Self::String | Self::Array => None,
        }
    }
}

struct StreamCursor<'a, R: BufRead + Seek> {
    reader: &'a mut R,
    pos: u64,
}

impl<'a, R: BufRead + Seek> StreamCursor<'a, R> {
    fn read_exact_checked(&mut self, buf: &mut [u8]) -> Option<()> {
        let next = self.pos.checked_add(buf.len() as u64)?;
        if next > MAX_HEADER_BYTES {
            return None;
        }
        self.reader.read_exact(buf).ok()?;
        self.pos = next;
        Some(())
    }

    fn skip_bytes(&mut self, n: u64) -> Option<()> {
        let next = self.pos.checked_add(n)?;
        if next > MAX_HEADER_BYTES {
            return None;
        }
        // Fast path: advance within BufReader's in-memory buffer without
        // flushing it or issuing a kernel lseek/read syscall on every token
        // string in a 250k-entry tokenizer array.
        let mut remaining = n;
        while remaining > 0 {
            let buf_len = {
                let buf = self.reader.fill_buf().ok()?;
                if buf.is_empty() {
                    return None;
                }
                buf.len() as u64
            };
            if remaining <= buf_len {
                self.reader.consume(remaining as usize);
                self.pos = next;
                return Some(());
            }
            if remaining > 64 * 1024 {
                self.reader
                    .seek(SeekFrom::Current(i64::try_from(remaining).ok()?))
                    .ok()?;
                self.pos = next;
                return Some(());
            }
            self.reader.consume(buf_len as usize);
            remaining -= buf_len;
        }
        self.pos = next;
        Some(())
    }

    fn read_u8(&mut self) -> Option<u8> {
        let mut b = [0u8; 1];
        self.read_exact_checked(&mut b)?;
        Some(b[0])
    }

    fn read_u16(&mut self) -> Option<u16> {
        let mut b = [0u8; 2];
        self.read_exact_checked(&mut b)?;
        Some(u16::from_le_bytes(b))
    }

    fn read_u32(&mut self) -> Option<u32> {
        let mut b = [0u8; 4];
        self.read_exact_checked(&mut b)?;
        Some(u32::from_le_bytes(b))
    }

    fn read_i32(&mut self) -> Option<i32> {
        let mut b = [0u8; 4];
        self.read_exact_checked(&mut b)?;
        Some(i32::from_le_bytes(b))
    }

    fn read_u64(&mut self) -> Option<u64> {
        let mut b = [0u8; 8];
        self.read_exact_checked(&mut b)?;
        Some(u64::from_le_bytes(b))
    }

    fn read_i64(&mut self) -> Option<i64> {
        let mut b = [0u8; 8];
        self.read_exact_checked(&mut b)?;
        Some(i64::from_le_bytes(b))
    }

    fn read_string(&mut self) -> Option<String> {
        let len = self.read_u64()?;
        if len > 1024 * 1024 {
            return None;
        }
        let mut bytes = vec![0u8; len as usize];
        self.read_exact_checked(&mut bytes)?;
        String::from_utf8(bytes).ok()
    }

    fn skip_string(&mut self) -> Option<()> {
        let len = self.read_u64()?;
        self.skip_bytes(len)
    }

    fn skip_value(&mut self, vt: ValueType) -> Option<()> {
        if let Some(n) = vt.fixed_byte_len() {
            return self.skip_bytes(n);
        }
        match vt {
            ValueType::String => self.skip_string(),
            ValueType::Array => {
                let elem_type = ValueType::from_u32(self.read_u32()?)?;
                let count = self.read_u64()?;
                if let Some(elem_bytes) = elem_type.fixed_byte_len() {
                    let total = count.checked_mul(elem_bytes)?;
                    self.skip_bytes(total)
                } else {
                    for _ in 0..count {
                        self.skip_value(elem_type)?;
                    }
                    Some(())
                }
            }
            _ => unreachable!(),
        }
    }

    fn read_uint_scalar(&mut self, vt: ValueType) -> Option<u64> {
        match vt {
            ValueType::U8 => self.read_u8().map(u64::from),
            ValueType::U16 => self.read_u16().map(u64::from),
            ValueType::U32 => self.read_u32().map(u64::from),
            ValueType::U64 => self.read_u64(),
            ValueType::I32 => self.read_i32().map(|x| x.max(0) as u64),
            ValueType::I64 => self.read_i64().map(|x| x.max(0) as u64),
            _ => None,
        }
    }

    /// Reads either a scalar uint or a per-layer uint array (used by hybrid
    /// architectures like Qwen 3.5 / LFM 2.5 / Gemma 3/4 for `head_count_kv`).
    /// Returns `(representative_max, sum_if_array)`.
    fn read_uint_or_array(&mut self, vt: ValueType) -> Option<(u64, Option<u64>)> {
        if let Some(v) = self.read_uint_scalar(vt) {
            return Some((v, None));
        }
        if vt == ValueType::Array {
            let elem_type = ValueType::from_u32(self.read_u32()?)?;
            let count = self.read_u64()?;
            if elem_type.fixed_byte_len().is_some()
                && matches!(
                    elem_type,
                    ValueType::U8
                        | ValueType::U16
                        | ValueType::U32
                        | ValueType::U64
                        | ValueType::I32
                        | ValueType::I64
                )
            {
                let mut sum: u64 = 0;
                let mut max_v: u64 = 0;
                for _ in 0..count {
                    let v = self.read_uint_scalar(elem_type)?;
                    sum = sum.saturating_add(v);
                    if v > max_v {
                        max_v = v;
                    }
                }
                return Some((max_v, Some(sum)));
            }
            // Non-int array: skip remaining elements cleanly.
            for _ in 0..count {
                self.skip_value(elem_type)?;
            }
            return None;
        }
        self.skip_value(vt)?;
        None
    }
}

#[cfg(test)]
fn parse(buf: &[u8]) -> Option<ArchMeta> {
    let mut cur = std::io::Cursor::new(buf);
    parse_reader(&mut cur)
}

fn parse_reader<R: BufRead + Seek>(reader: &mut R) -> Option<ArchMeta> {
    let mut cur = StreamCursor { reader, pos: 0 };
    let mut magic = [0u8; 4];
    cur.read_exact_checked(&mut magic)?;
    if &magic != GGUF_MAGIC {
        return None;
    }
    let _version = cur.read_u32()?;
    let _tensor_count = cur.read_u64()?;
    let kv_count = cur.read_u64()?;

    let mut architecture: Option<String> = None;
    let mut block_count: Option<u64> = None;
    let mut head_count: Option<u64> = None;
    let mut head_count_kv: Option<u64> = None;
    let mut total_kv_heads: Option<u64> = None;
    let mut embedding_length: Option<u64> = None;
    let mut context_length: Option<u64> = None;
    let mut key_length: Option<u64> = None;
    let mut value_length: Option<u64> = None;

    for _ in 0..kv_count {
        let key = cur.read_string()?;
        let vt = ValueType::from_u32(cur.read_u32()?)?;

        // All architecture metadata precedes `tokenizer.*` in standard GGUF
        // files. Stop immediately once we reach tokenizer arrays if we already
        // have every required field — turns parsing 250k-vocab GGUFs over USB
        // from multi-second I/O into <1 ms!
        if key.starts_with("tokenizer.")
            && architecture.is_some()
            && block_count.is_some()
            && head_count.is_some()
            && embedding_length.is_some()
            && context_length.is_some()
        {
            break;
        }

        // Ignore vision/audio projector nested keys (`clip.*`) so multimodal
        // keys never clobber the main LLM architecture metadata.
        if key.starts_with("clip.") {
            cur.skip_value(vt)?;
            continue;
        }

        if key == "general.architecture" {
            if vt == ValueType::String {
                architecture = cur.read_string();
            } else {
                cur.skip_value(vt)?;
            }
            continue;
        }

        if key.ends_with(".block_count") {
            if let Some((v, _)) = cur.read_uint_or_array(vt) {
                block_count = Some(v);
            }
        } else if key.ends_with(".attention.head_count") {
            if let Some((v, _)) = cur.read_uint_or_array(vt) {
                head_count = Some(v);
            }
        } else if key.ends_with(".attention.head_count_kv") {
            if let Some((rep, maybe_sum)) = cur.read_uint_or_array(vt) {
                head_count_kv = Some(rep);
                if let Some(sum) = maybe_sum {
                    total_kv_heads = Some(sum);
                }
            }
        } else if key.ends_with(".attention.key_length") {
            if let Some((v, _)) = cur.read_uint_or_array(vt) {
                key_length = Some(v);
            }
        } else if key.ends_with(".attention.value_length") {
            if let Some((v, _)) = cur.read_uint_or_array(vt) {
                value_length = Some(v);
            }
        } else if key.ends_with(".embedding_length") {
            if let Some((v, _)) = cur.read_uint_or_array(vt) {
                embedding_length = Some(v);
            }
        } else if key.ends_with(".context_length") {
            if let Some((v, _)) = cur.read_uint_or_array(vt) {
                context_length = Some(v);
            }
        } else {
            cur.skip_value(vt)?;
        }
    }

    let bc = u32::try_from(block_count?).ok()?;
    let hc = u32::try_from(head_count?).ok()?;
    let hckv = u32::try_from(head_count_kv.unwrap_or(hc as u64)).ok()?;

    Some(ArchMeta {
        architecture: architecture?,
        block_count: bc,
        head_count: hc,
        head_count_kv: hckv,
        embedding_length: u32::try_from(embedding_length?).ok()?,
        context_length: u32::try_from(context_length?).ok()?,
        total_kv_heads,
        key_length: key_length.and_then(|v| u32::try_from(v).ok()),
        value_length: value_length.and_then(|v| u32::try_from(v).ok()),
    })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn put_str(b: &mut Vec<u8>, s: &str) {
        b.extend_from_slice(&(s.len() as u64).to_le_bytes());
        b.extend_from_slice(s.as_bytes());
    }

    fn put_u32_kv(b: &mut Vec<u8>, k: &str, v: u32) {
        put_str(b, k);
        b.extend_from_slice(&4u32.to_le_bytes()); // U32
        b.extend_from_slice(&v.to_le_bytes());
    }

    fn put_u32_array_kv(b: &mut Vec<u8>, k: &str, vals: &[u32]) {
        put_str(b, k);
        b.extend_from_slice(&9u32.to_le_bytes()); // Array
        b.extend_from_slice(&4u32.to_le_bytes()); // U32 elem
        b.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for &v in vals {
            b.extend_from_slice(&v.to_le_bytes());
        }
    }

    /// Build a minimal valid GGUF v3 buffer with just the keys we care about.
    fn build_synthetic_gguf(
        arch: &str,
        block_count: u32,
        head_count: u32,
        head_count_kv: u32,
        embedding_length: u32,
        context_length: u32,
    ) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(GGUF_MAGIC);
        b.extend_from_slice(&3u32.to_le_bytes()); // version
        b.extend_from_slice(&0u64.to_le_bytes()); // tensor count
        b.extend_from_slice(&6u64.to_le_bytes());

        put_str(&mut b, "general.architecture");
        b.extend_from_slice(&8u32.to_le_bytes()); // String
        put_str(&mut b, arch);

        put_u32_kv(&mut b, &format!("{arch}.block_count"), block_count);
        put_u32_kv(&mut b, &format!("{arch}.attention.head_count"), head_count);
        put_u32_kv(
            &mut b,
            &format!("{arch}.attention.head_count_kv"),
            head_count_kv,
        );
        put_u32_kv(
            &mut b,
            &format!("{arch}.embedding_length"),
            embedding_length,
        );
        put_u32_kv(&mut b, &format!("{arch}.context_length"), context_length);
        b
    }

    #[test]
    fn parses_synthetic_llama_3_1_8b_shape() {
        let buf = build_synthetic_gguf("llama", 32, 32, 8, 4096, 131_072);
        let meta = parse(&buf).expect("valid GGUF");
        assert_eq!(meta.architecture, "llama");
        assert_eq!(meta.block_count, 32);
        assert_eq!(meta.head_count, 32);
        assert_eq!(meta.head_count_kv, 8);
        assert_eq!(meta.embedding_length, 4096);
        assert_eq!(meta.context_length, 131_072);
        // 2 * 32 * 8 * (4096/32=128) * 2 = 131_072 bytes/token.
        assert_eq!(meta.kv_bytes_per_token_f16(), 131_072);
    }

    #[test]
    fn parses_mistral_7b_non_gqa_shape() {
        let buf = build_synthetic_gguf("llama", 32, 32, 32, 4096, 32_768);
        let meta = parse(&buf).expect("valid GGUF");
        assert_eq!(meta.kv_bytes_per_token_f16(), 524_288);
    }

    #[test]
    fn parses_hybrid_qwen35_per_layer_kv_array_and_explicit_key_length() {
        // Simulates Qwen 3.5 0.8B: 24 layers where 6 layers use 2 KV heads
        // with key_length = value_length = 256, and 18 DeltaNet layers use 0.
        let mut per_layer_kv = vec![0u32; 24];
        for i in [3, 7, 11, 15, 19, 23] {
            per_layer_kv[i] = 2;
        }
        let mut b = Vec::new();
        b.extend_from_slice(GGUF_MAGIC);
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(&0u64.to_le_bytes());
        b.extend_from_slice(&8u64.to_le_bytes());

        put_str(&mut b, "general.architecture");
        b.extend_from_slice(&8u32.to_le_bytes());
        put_str(&mut b, "qwen35");

        put_u32_kv(&mut b, "qwen35.block_count", 24);
        put_u32_kv(&mut b, "qwen35.attention.head_count", 8);
        put_u32_array_kv(&mut b, "qwen35.attention.head_count_kv", &per_layer_kv);
        put_u32_kv(&mut b, "qwen35.attention.key_length", 256);
        put_u32_kv(&mut b, "qwen35.attention.value_length", 256);
        put_u32_kv(&mut b, "qwen35.embedding_length", 1024);
        put_u32_kv(&mut b, "qwen35.context_length", 262_144);

        let meta = parse(&b).expect("hybrid GGUF should parse");
        assert_eq!(meta.architecture, "qwen35");
        assert_eq!(meta.total_kv_heads, Some(12));
        // 12 total KV heads * (256 + 256) * 2 bytes (f16) = 12,288 bytes/token (~12 KiB/tok!).
        assert_eq!(meta.kv_bytes_per_token_f16(), 12_288);
    }

    #[test]
    fn skips_large_tokenizer_vocab_past_4mib_and_still_parses_arch() {
        let mut b = Vec::new();
        b.extend_from_slice(GGUF_MAGIC);
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(&0u64.to_le_bytes());
        b.extend_from_slice(&7u64.to_le_bytes());

        // Large >5 MiB string array before any arch keys.
        put_str(&mut b, "tokenizer.ggml.tokens");
        b.extend_from_slice(&9u32.to_le_bytes()); // Array
        b.extend_from_slice(&8u32.to_le_bytes()); // String elem
        b.extend_from_slice(&1024u64.to_le_bytes());
        let big_tok = "a".repeat(5 * 1024); // 5 KiB * 1024 = 5 MiB
        for _ in 0..1024 {
            put_str(&mut b, &big_tok);
        }

        put_str(&mut b, "general.architecture");
        b.extend_from_slice(&8u32.to_le_bytes());
        put_str(&mut b, "qwen35");
        put_u32_kv(&mut b, "qwen35.block_count", 24);
        put_u32_kv(&mut b, "qwen35.attention.head_count", 8);
        put_u32_kv(&mut b, "qwen35.attention.head_count_kv", 2);
        put_u32_kv(&mut b, "qwen35.embedding_length", 1024);
        put_u32_kv(&mut b, "qwen35.context_length", 262_144);

        let meta = parse(&b).expect("must parse past 5 MiB tokenizer table");
        assert_eq!(meta.architecture, "qwen35");
        assert_eq!(meta.kv_bytes_per_token_f16(), 2 * 24 * 2 * 128 * 2);
    }

    #[test]
    fn skips_250k_vocab_fast_without_thrashing_bufreader() {
        let mut b = Vec::new();
        b.extend_from_slice(GGUF_MAGIC);
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(&0u64.to_le_bytes());
        b.extend_from_slice(&7u64.to_le_bytes());

        // 250,000 short tokenizer strings BEFORE arch keys (worst case: cannot early-break).
        put_str(&mut b, "tokenizer.ggml.tokens");
        b.extend_from_slice(&9u32.to_le_bytes());
        b.extend_from_slice(&8u32.to_le_bytes());
        b.extend_from_slice(&250_000u64.to_le_bytes());
        for _ in 0..250_000 {
            put_str(&mut b, "tok");
        }

        put_str(&mut b, "general.architecture");
        b.extend_from_slice(&8u32.to_le_bytes());
        put_str(&mut b, "qwen35");
        put_u32_kv(&mut b, "qwen35.block_count", 24);
        put_u32_kv(&mut b, "qwen35.attention.head_count", 8);
        put_u32_kv(&mut b, "qwen35.attention.head_count_kv", 2);
        put_u32_kv(&mut b, "qwen35.embedding_length", 1024);
        put_u32_kv(&mut b, "qwen35.context_length", 262_144);

        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("vocab250k.gguf");
        std::fs::write(&file_path, &b).unwrap();

        let started = std::time::Instant::now();
        let meta = read_arch_meta(&file_path).expect("must parse 250k vocab GGUF");
        assert_eq!(meta.architecture, "qwen35");
        assert!(
            started.elapsed().as_millis() < 500,
            "250k vocab parse took {:?} (expected <500ms)",
            started.elapsed()
        );
    }

    #[test]
    fn rejects_non_gguf() {
        assert!(parse(b"not a gguf file at all, sorry").is_none());
        assert!(parse(b"").is_none());
    }
}
