//! Ephemeral in-RAM document store with BM25 retrieval.
//!
//! Zero-footprint invariant: uploaded files live strictly in process RAM and
//! are never written to the host filesystem or the USB drive. Clearing or
//! closing the session drops every byte immediately.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::error::{Result, UsbBuddyError};

/// Maximum total text bytes retained across all active session documents (32 MiB).
pub const MAX_TOTAL_BYTES: usize = 32 * 1024 * 1024;
/// Maximum single uploaded file size (8 MiB).
pub const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;

const CHUNK_CHARS: usize = 1_200;
const CHUNK_OVERLAP: usize = 150;

#[derive(Debug, Clone, Serialize)]
pub struct SessionDocSummary {
    pub id: String,
    pub name: String,
    pub bytes: usize,
    pub chunk_count: usize,
    pub estimated_tokens: usize,
}

#[derive(Debug, Clone)]
struct DocChunk {
    doc_id: String,
    doc_name: String,
    index: usize,
    text: String,
    term_freqs: HashMap<String, usize>,
    len: usize,
}

#[derive(Debug, Clone)]
struct StoredDoc {
    summary: SessionDocSummary,
    chunks: Vec<DocChunk>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RetrievedChunk {
    pub doc_id: String,
    pub doc_name: String,
    pub chunk_index: usize,
    pub score: f64,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct SessionDocStore {
    docs: Vec<StoredDoc>,
    total_bytes: usize,
    next_id: u64,
}

impl SessionDocStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    pub fn list(&self) -> Vec<SessionDocSummary> {
        self.docs.iter().map(|d| d.summary.clone()).collect()
    }

    pub fn clear(&mut self) {
        self.docs.clear();
        self.total_bytes = 0;
    }

    pub fn remove(&mut self, id: &str) -> bool {
        if let Some(pos) = self.docs.iter().position(|d| d.summary.id == id) {
            let removed = self.docs.remove(pos);
            self.total_bytes = self.total_bytes.saturating_sub(removed.summary.bytes);
            true
        } else {
            false
        }
    }

    /// Extracts text from `raw_bytes` (supports UTF-8 text/Markdown/code/CSV
    /// and PDF via pure-Rust `lopdf`), chunks it, and stores it in RAM.
    pub fn add_file(&mut self, name: &str, raw_bytes: &[u8]) -> Result<SessionDocSummary> {
        if raw_bytes.len() > MAX_FILE_BYTES {
            return Err(UsbBuddyError::InvalidState(format!(
                "file '{name}' exceeds the {} MiB in-RAM limit",
                MAX_FILE_BYTES / (1024 * 1024)
            )));
        }
        let text = extract_text(name, raw_bytes)?;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(UsbBuddyError::InvalidState(format!(
                "no extractable text found in '{name}'"
            )));
        }
        let text_bytes = trimmed.len();
        if self.total_bytes + text_bytes > MAX_TOTAL_BYTES {
            return Err(UsbBuddyError::InvalidState(format!(
                "session document RAM budget ({} MiB) exceeded; remove an attachment first",
                MAX_TOTAL_BYTES / (1024 * 1024)
            )));
        }

        self.next_id += 1;
        let id = format!("doc-{}", self.next_id);
        let chunks = chunk_text(&id, name, trimmed);
        let summary = SessionDocSummary {
            id,
            name: name.to_string(),
            bytes: text_bytes,
            chunk_count: chunks.len(),
            estimated_tokens: (text_bytes / 4).max(1),
        };
        self.total_bytes += text_bytes;
        self.docs.push(StoredDoc {
            summary: summary.clone(),
            chunks,
        });
        Ok(summary)
    }

    /// Retrieves the top `max_chunks` chunks matching `query` via BM25, capped
    /// to `max_chars` total output characters. Falls back to leading chunks
    /// when the query shares no terms (e.g., "summarize this file").
    pub fn retrieve(
        &self,
        query: &str,
        max_chunks: usize,
        max_chars: usize,
    ) -> Vec<RetrievedChunk> {
        let all_chunks: Vec<&DocChunk> = self.docs.iter().flat_map(|d| d.chunks.iter()).collect();
        if all_chunks.is_empty() || max_chunks == 0 || max_chars == 0 {
            return Vec::new();
        }

        let query_terms = tokenize(query);
        let n = all_chunks.len() as f64;
        let avg_dl = all_chunks.iter().map(|c| c.len).sum::<usize>() as f64 / n.max(1.0);

        let mut doc_freq: HashMap<&str, usize> = HashMap::new();
        let unique_query: HashSet<&str> = query_terms.iter().map(String::as_str).collect();
        for term in &unique_query {
            let df = all_chunks
                .iter()
                .filter(|c| c.term_freqs.contains_key(*term))
                .count();
            doc_freq.insert(*term, df);
        }

        let k1 = 1.5;
        let b = 0.75;
        let mut scored: Vec<(f64, &DocChunk)> = all_chunks
            .iter()
            .map(|chunk| {
                let mut score = 0.0;
                for term in &unique_query {
                    let tf = *chunk.term_freqs.get(*term).unwrap_or(&0) as f64;
                    if tf == 0.0 {
                        continue;
                    }
                    let df = *doc_freq.get(*term).unwrap_or(&0) as f64;
                    let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
                    let denom = tf + k1 * (1.0 - b + b * (chunk.len as f64 / avg_dl.max(1.0)));
                    score += idf * (tf * (k1 + 1.0)) / denom.max(1e-9);
                }
                (score, *chunk)
            })
            .collect();

        scored.sort_by(|a, b| b.0.total_cmp(&a.0));

        // If nothing matched (e.g., "summarize this"), return the first chunks
        // across attached documents so the model still sees the file contents.
        let use_fallback = scored.first().is_none_or(|(s, _)| *s <= 0.0);
        let candidates: Vec<(f64, &DocChunk)> = if use_fallback {
            all_chunks.into_iter().map(|c| (0.0, c)).collect()
        } else {
            scored.into_iter().filter(|(s, _)| *s > 0.0).collect()
        };

        let mut out = Vec::new();
        let mut used_chars = 0usize;
        for (score, chunk) in candidates.into_iter().take(max_chunks) {
            if used_chars + chunk.text.len() > max_chars && !out.is_empty() {
                break;
            }
            used_chars += chunk.text.len();
            out.push(RetrievedChunk {
                doc_id: chunk.doc_id.clone(),
                doc_name: chunk.doc_name.clone(),
                chunk_index: chunk.index,
                score,
                text: chunk.text.clone(),
            });
        }
        out
    }

    /// Formats retrieved chunks as a clean context block ready to prepend to
    /// the user's message or system prompt.
    pub fn format_context_block(
        &self,
        query: &str,
        max_chunks: usize,
        max_chars: usize,
    ) -> Option<String> {
        let chunks = self.retrieve(query, max_chunks, max_chars);
        if chunks.is_empty() {
            return None;
        }
        let mut out = String::from(
            "The user attached the following local in-RAM document excerpts for this session. Use them to answer accurately and cite filenames when relevant:\n\n",
        );
        for c in chunks {
            out.push_str(&format!(
                "--- {} (excerpt #{}) ---\n{}\n\n",
                c.doc_name,
                c.chunk_index + 1,
                c.text
            ));
        }
        Some(out)
    }
}

fn extract_text(name: &str, raw_bytes: &[u8]) -> Result<String> {
    let is_pdf = name.to_ascii_lowercase().ends_with(".pdf") || raw_bytes.starts_with(b"%PDF-");
    if is_pdf {
        let doc = lopdf::Document::load_mem(raw_bytes).map_err(|e| {
            UsbBuddyError::InvalidState(format!("could not parse PDF '{name}': {e}"))
        })?;
        let mut pages: Vec<u32> = doc.get_pages().keys().copied().collect();
        pages.sort_unstable();
        let mut out = String::new();
        for page_num in pages {
            if let Ok(text) = doc.extract_text(&[page_num]) {
                let t = text.trim();
                if !t.is_empty() {
                    out.push_str(t);
                    out.push_str("\n\n");
                }
            }
        }
        return Ok(out);
    }

    // Plain UTF-8 text (Markdown, source code, JSON, CSV, logs, etc.)
    String::from_utf8(raw_bytes.to_vec()).map_err(|_| {
        UsbBuddyError::InvalidState(format!(
            "'{name}' is not valid UTF-8 text or a supported PDF"
        ))
    })
}

fn chunk_text(doc_id: &str, doc_name: &str, text: &str) -> Vec<DocChunk> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut start = 0usize;
    let mut idx = 0usize;
    while start < chars.len() {
        let end = (start + CHUNK_CHARS).min(chars.len());
        let slice: String = chars[start..end].iter().collect();
        let tokens = tokenize(&slice);
        let len = tokens.len();
        let mut term_freqs = HashMap::new();
        for t in tokens {
            *term_freqs.entry(t).or_insert(0) += 1;
        }
        chunks.push(DocChunk {
            doc_id: doc_id.to_string(),
            doc_name: doc_name.to_string(),
            index: idx,
            text: slice,
            term_freqs,
            len,
        });
        idx += 1;
        if end == chars.len() {
            break;
        }
        start = end.saturating_sub(CHUNK_OVERLAP);
    }
    chunks
}

fn tokenize(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 2)
        .map(|w| w.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retrieves_most_relevant_chunks_with_bm25() {
        let mut store = SessionDocStore::new();
        store
            .add_file(
                "notes.md",
                b"USBuddy uses Argon2id and XChaCha20-Poly1305 for on-drive vault encryption.",
            )
            .unwrap();
        store
            .add_file(
                "recipes.md",
                b"Sourdough bread requires flour, water, salt, and a lively starter.",
            )
            .unwrap();

        let hits = store.retrieve("How does vault encryption work?", 2, 4000);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].doc_name, "notes.md");

        // Generic query falls back cleanly instead of returning nothing.
        let fallback = store.retrieve("summarize everything", 2, 4000);
        assert_eq!(fallback.len(), 2);
    }

    #[test]
    fn removes_and_clears_docs() {
        let mut store = SessionDocStore::new();
        let doc = store.add_file("a.txt", b"hello world").unwrap();
        assert_eq!(store.list().len(), 1);
        assert!(store.remove(&doc.id));
        assert!(store.is_empty());
    }
}
