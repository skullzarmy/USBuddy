//! Pure-Rust read-only `.zim` (Kiwix) offline knowledge pack reader.
//!
//! Discovers `.zim` archives in `knowledge/` at the drive root and supports
//! fast title search + article extraction (uncompressed and zstd clusters)
//! with zero disk writes and bounded memory usage.

use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::error::{Result, UsbBuddyError};

const ZIM_MAGIC: u32 = 0x044D_495A; // "ZIM\x04" little-endian
const SMALL_ZIM_FULL_SCAN_LIMIT: u32 = 2_000;
const BSEARCH_WINDOW_RADIUS: u32 = 24;
const MAX_CLUSTER_DECOMPRESSED: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct KnowledgePack {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    pub article_count: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct KnowledgeHit {
    pub pack_id: String,
    pub pack_name: String,
    pub title: String,
    pub url: String,
    pub excerpt: String,
}

#[derive(Debug, Clone)]
struct ZimHeader {
    article_count: u32,
    cluster_count: u32,
    url_ptr_pos: u64,
    title_ptr_pos: u64,
    cluster_ptr_pos: u64,
    mime_list_pos: u64,
}

#[derive(Debug, Clone)]
struct ContentEntry {
    mime_index: u16,
    namespace: u8,
    cluster_num: u32,
    blob_num: u32,
    url: String,
    title: String,
}

/// Discovers valid `.zim` knowledge packs under `knowledge_dir` (`knowledge/`).
pub fn discover_packs(knowledge_dir: &Path) -> Vec<KnowledgePack> {
    let Ok(entries) = fs::read_dir(knowledge_dir) else {
        return Vec::new();
    };
    let mut packs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("._") || name.starts_with('.') {
            continue;
        }
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("zim"))
        {
            continue;
        }
        let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
        if let Ok(mut file) = File::open(&path)
            && let Ok(header) = read_header(&mut file)
        {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("knowledge")
                .to_string();
            packs.push(KnowledgePack {
                id: stem.clone(),
                name: stem.replace(['_', '-'], " "),
                path,
                size_bytes,
                article_count: header.article_count,
            });
        }
    }
    packs.sort_by(|a, b| a.name.cmp(&b.name));
    packs
}

/// Searches all discovered `.zim` packs for articles matching `query` and
/// returns up to `limit` plain-text excerpts (each capped at `max_excerpt_chars`).
pub fn search_packs(
    knowledge_dir: &Path,
    query: &str,
    limit: usize,
    max_excerpt_chars: usize,
) -> Vec<KnowledgeHit> {
    let terms: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() >= 2)
        .map(|t| t.to_ascii_lowercase())
        .collect();
    if terms.is_empty() || limit == 0 {
        return Vec::new();
    }

    let packs = discover_packs(knowledge_dir);
    let mut results = Vec::new();
    for pack in packs {
        if results.len() >= limit {
            break;
        }
        let remaining = limit - results.len();
        if let Ok(hits) = search_single_pack(&pack, &terms, remaining, max_excerpt_chars) {
            results.extend(hits);
        }
    }
    results
}

/// Formats knowledge hits into a concise grounding block for prompt injection.
pub fn format_knowledge_block(
    knowledge_dir: &Path,
    query: &str,
    limit: usize,
    max_excerpt_chars: usize,
) -> Option<String> {
    let hits = search_packs(knowledge_dir, query, limit, max_excerpt_chars);
    if hits.is_empty() {
        return None;
    }
    let mut out = String::from(
        "The following verified offline reference excerpts were retrieved from local knowledge packs on the USB drive. Ground factual claims in these excerpts and cite the article title:\n\n",
    );
    for hit in hits {
        out.push_str(&format!(
            "--- [{}] {} ---\n{}\n\n",
            hit.pack_name, hit.title, hit.excerpt
        ));
    }
    Some(out)
}

fn search_single_pack(
    pack: &KnowledgePack,
    terms: &[String],
    limit: usize,
    max_excerpt_chars: usize,
) -> Result<Vec<KnowledgeHit>> {
    let mut file = File::open(&pack.path)?;
    let header = read_header(&mut file)?;
    let mimes = read_mime_list(&mut file, header.mime_list_pos)?;

    // Candidate indices in `title_ptr_pos`. For small ZIMs scan all entries;
    // for large ZIMs (e.g. full Wikipedia with millions of entries) binary
    // search the lexicographically sorted title index in O(log N) seeks per
    // query term and inspect a small window around each insertion point.
    let mut candidate_indices: Vec<u32> = Vec::new();
    if header.article_count <= SMALL_ZIM_FULL_SCAN_LIMIT {
        candidate_indices.extend(0..header.article_count);
    } else {
        let mut seen = std::collections::HashSet::new();
        for term in terms {
            // Try both capitalized (Wikipedia convention) and lowercase prefixes.
            let mut prefixes = vec![term.clone()];
            if let Some(first) = term.chars().next() {
                let cap: String =
                    first.to_uppercase().collect::<String>() + &term[first.len_utf8()..];
                if cap != *term {
                    prefixes.push(cap);
                }
            }
            for prefix in prefixes {
                let pos = lower_bound_title(&mut file, &header, &prefix)?;
                let start = pos.saturating_sub(BSEARCH_WINDOW_RADIUS);
                let end = (pos + BSEARCH_WINDOW_RADIUS).min(header.article_count);
                for idx in start..end {
                    if seen.insert(idx) {
                        candidate_indices.push(idx);
                    }
                }
            }
        }
    }

    let mut scored: Vec<(usize, ContentEntry)> = Vec::new();

    for idx in candidate_indices {
        // ZIM titlePtrPos stores u32 indices into urlPtrPos per spec.
        let url_idx = read_u32_at(&mut file, header.title_ptr_pos + u64::from(idx) * 4)?;
        if url_idx >= header.article_count {
            continue;
        }
        let dir_offset = read_u64_at(&mut file, header.url_ptr_pos + u64::from(url_idx) * 8)?;
        let Some(entry) = read_content_entry(&mut file, dir_offset)? else {
            continue;
        };
        // Only text/html or text/plain content entries in article namespaces ('A' or 'C').
        if entry.namespace != b'A' && entry.namespace != b'C' {
            continue;
        }
        let mime = mimes
            .get(usize::from(entry.mime_index))
            .map(String::as_str)
            .unwrap_or("");
        if !mime.starts_with("text/") {
            continue;
        }

        let hay = format!("{} {}", entry.title, entry.url).to_ascii_lowercase();
        let score: usize = terms
            .iter()
            .map(|t| {
                if entry.title.to_ascii_lowercase() == *t {
                    10
                } else if hay.contains(t.as_str()) {
                    3
                } else {
                    0
                }
            })
            .sum();
        if score > 0 {
            scored.push((score, entry));
        }
    }

    scored.sort_by_key(|b| std::cmp::Reverse(b.0));

    let mut hits = Vec::new();
    for (_, entry) in scored.into_iter().take(limit) {
        if let Ok(raw) = read_blob(&mut file, &header, entry.cluster_num, entry.blob_num) {
            let text = strip_html(&String::from_utf8_lossy(&raw));
            if text.is_empty() {
                continue;
            }
            let excerpt: String = text.chars().take(max_excerpt_chars).collect();
            hits.push(KnowledgeHit {
                pack_id: pack.id.clone(),
                pack_name: pack.name.clone(),
                title: if entry.title.is_empty() {
                    entry.url.clone()
                } else {
                    entry.title
                },
                url: entry.url,
                excerpt,
            });
        }
    }
    Ok(hits)
}

/// Binary searches the ZIM title pointer table for the first entry whose title
/// (or URL fallback) is `>= prefix`.
fn lower_bound_title(file: &mut File, header: &ZimHeader, prefix: &str) -> Result<u32> {
    let mut lo = 0u32;
    let mut hi = header.article_count;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let url_idx = read_u32_at(file, header.title_ptr_pos + u64::from(mid) * 4)?;
        let title = if url_idx < header.article_count {
            let dir_off = read_u64_at(file, header.url_ptr_pos + u64::from(url_idx) * 8)?;
            read_entry_title_only(file, dir_off).unwrap_or_default()
        } else {
            String::new()
        };
        if title.as_str() < prefix {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    Ok(lo)
}

fn read_entry_title_only(file: &mut File, offset: u64) -> Result<String> {
    file.seek(SeekFrom::Start(offset))?;
    let mut head = [0u8; 4];
    file.read_exact(&mut head)?;
    let mime_index = u16::from_le_bytes(head[0..2].try_into().unwrap());
    if mime_index == 0xffff {
        // Redirect entry: 12-byte header before url\0 title\0
        file.seek(SeekFrom::Start(offset + 12))?;
    } else if mime_index >= 0xfffd {
        return Ok(String::new());
    } else {
        file.seek(SeekFrom::Start(offset + 16))?;
    }
    let url = read_cstr(file)?;
    let title = read_cstr(file)?;
    Ok(if title.is_empty() { url } else { title })
}

fn read_header(file: &mut File) -> Result<ZimHeader> {
    file.seek(SeekFrom::Start(0))?;
    let mut buf = [0u8; 80];
    file.read_exact(&mut buf)?;
    let magic = u32::from_le_bytes(buf[0..4].try_into().unwrap());
    if magic != ZIM_MAGIC {
        return Err(UsbBuddyError::InvalidState(
            "invalid ZIM magic header".into(),
        ));
    }
    Ok(ZimHeader {
        article_count: u32::from_le_bytes(buf[24..28].try_into().unwrap()),
        cluster_count: u32::from_le_bytes(buf[28..32].try_into().unwrap()),
        url_ptr_pos: u64::from_le_bytes(buf[32..40].try_into().unwrap()),
        title_ptr_pos: u64::from_le_bytes(buf[40..48].try_into().unwrap()),
        cluster_ptr_pos: u64::from_le_bytes(buf[48..56].try_into().unwrap()),
        mime_list_pos: u64::from_le_bytes(buf[56..64].try_into().unwrap()),
    })
}

fn read_mime_list(file: &mut File, pos: u64) -> Result<Vec<String>> {
    file.seek(SeekFrom::Start(pos))?;
    let mut mimes = Vec::new();
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    for _ in 0..512 {
        buf.clear();
        loop {
            if file.read(&mut byte)? == 0 || byte[0] == 0 {
                break;
            }
            buf.push(byte[0]);
            if buf.len() > 256 {
                break;
            }
        }
        if buf.is_empty() {
            break;
        }
        mimes.push(String::from_utf8_lossy(&buf).to_string());
    }
    Ok(mimes)
}

fn read_u32_at(file: &mut File, offset: u64) -> Result<u32> {
    file.seek(SeekFrom::Start(offset))?;
    let mut b = [0u8; 4];
    file.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_u64_at(file: &mut File, offset: u64) -> Result<u64> {
    file.seek(SeekFrom::Start(offset))?;
    let mut b = [0u8; 8];
    file.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

fn read_cstr(file: &mut File) -> Result<String> {
    let mut out = Vec::new();
    let mut b = [0u8; 1];
    while out.len() < 1024 {
        if file.read(&mut b)? == 0 || b[0] == 0 {
            break;
        }
        out.push(b[0]);
    }
    Ok(String::from_utf8_lossy(&out).to_string())
}

fn read_content_entry(file: &mut File, offset: u64) -> Result<Option<ContentEntry>> {
    file.seek(SeekFrom::Start(offset))?;
    let mut head = [0u8; 16];
    file.read_exact(&mut head)?;
    let mime_index = u16::from_le_bytes(head[0..2].try_into().unwrap());
    // 0xffff = redirect, 0xfffe = linktarget, 0xfffd = deleted
    if mime_index >= 0xfffd {
        return Ok(None);
    }
    let namespace = head[3];
    let cluster_num = u32::from_le_bytes(head[8..12].try_into().unwrap());
    let blob_num = u32::from_le_bytes(head[12..16].try_into().unwrap());
    let url = read_cstr(file)?;
    let title = read_cstr(file)?;
    Ok(Some(ContentEntry {
        mime_index,
        namespace,
        cluster_num,
        blob_num,
        url,
        title,
    }))
}

fn read_blob(
    file: &mut File,
    header: &ZimHeader,
    cluster_num: u32,
    blob_num: u32,
) -> Result<Vec<u8>> {
    if cluster_num >= header.cluster_count {
        return Err(UsbBuddyError::InvalidState(
            "cluster index out of range".into(),
        ));
    }
    let cluster_offset = read_u64_at(file, header.cluster_ptr_pos + u64::from(cluster_num) * 8)?;
    file.seek(SeekFrom::Start(cluster_offset))?;
    let mut info = [0u8; 1];
    file.read_exact(&mut info)?;
    let compression = info[0] & 0x0f;
    let extended = (info[0] & 0x10) != 0;

    let cluster_bytes = match compression {
        0 | 1 => {
            // Uncompressed: read up to next cluster offset (or bounded cap).
            let next_offset = if cluster_num + 1 < header.cluster_count {
                read_u64_at(
                    file,
                    header.cluster_ptr_pos + u64::from(cluster_num + 1) * 8,
                )?
            } else {
                file.metadata()?.len()
            };
            let len = next_offset
                .saturating_sub(cluster_offset + 1)
                .min(MAX_CLUSTER_DECOMPRESSED as u64) as usize;
            let mut data = vec![0u8; len];
            file.read_exact(&mut data)?;
            data
        }
        5 => {
            // Zstd compressed cluster.
            let mut decoder = ruzstd::StreamingDecoder::new(file).map_err(|e| {
                UsbBuddyError::InvalidState(format!("zstd cluster init failed: {e}"))
            })?;
            let mut out = Vec::new();
            let mut chunk = [0u8; 16 * 1024];
            while out.len() < MAX_CLUSTER_DECOMPRESSED {
                let n = decoder.read(&mut chunk).map_err(|e| {
                    UsbBuddyError::InvalidState(format!("zstd cluster decode failed: {e}"))
                })?;
                if n == 0 {
                    break;
                }
                let take = n.min(MAX_CLUSTER_DECOMPRESSED - out.len());
                out.extend_from_slice(&chunk[..take]);
            }
            out
        }
        other => {
            return Err(UsbBuddyError::InvalidState(format!(
                "unsupported ZIM cluster compression type {other}"
            )));
        }
    };

    let offset_size = if extended { 8usize } else { 4usize };
    let idx = blob_num as usize;
    let start_pos = idx * offset_size;
    let end_pos = (idx + 1) * offset_size;
    if end_pos + offset_size > cluster_bytes.len() {
        return Err(UsbBuddyError::InvalidState(
            "blob offset table out of range".into(),
        ));
    }
    let read_off = |pos: usize| -> usize {
        if extended {
            u64::from_le_bytes(cluster_bytes[pos..pos + 8].try_into().unwrap()) as usize
        } else {
            u32::from_le_bytes(cluster_bytes[pos..pos + 4].try_into().unwrap()) as usize
        }
    };
    let blob_start = read_off(start_pos);
    let blob_end = read_off(end_pos);
    if blob_end < blob_start || blob_end > cluster_bytes.len() {
        return Err(UsbBuddyError::InvalidState(
            "invalid ZIM blob bounds".into(),
        ));
    }
    Ok(cluster_bytes[blob_start..blob_end].to_vec())
}

/// Strips HTML tags, drops `<script>` and `<style>` bodies completely, and
/// decodes common HTML entities so raw JS/CSS never leaks into prompts.
fn strip_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len().min(4096));
    let mut chars = html.chars().peekable();
    let mut skip_tag: Option<&'static str> = None;
    let mut prev_space = false;

    while let Some(ch) = chars.next() {
        if ch == '<' {
            let mut tag_buf = String::new();
            for tc in chars.by_ref() {
                if tc == '>' {
                    break;
                }
                if tag_buf.len() < 64 {
                    tag_buf.push(tc);
                }
            }
            let tag_lower = tag_buf.trim().to_ascii_lowercase();
            let tag_name = tag_lower
                .split(|c: char| c.is_whitespace() || c == '/')
                .find(|s| !s.is_empty())
                .unwrap_or("");
            let is_closing = tag_lower.starts_with('/');

            if let Some(active) = skip_tag {
                if is_closing && tag_name == active {
                    skip_tag = None;
                }
            } else if !is_closing && (tag_name == "script" || tag_name == "style") {
                skip_tag = Some(if tag_name == "script" {
                    "script"
                } else {
                    "style"
                });
            } else if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }

        if skip_tag.is_some() {
            continue;
        }

        if ch == '&' {
            let mut entity = String::new();
            let mut terminated = false;
            while let Some(&ec) = chars.peek() {
                if ec == ';' {
                    chars.next();
                    terminated = true;
                    break;
                }
                if !ec.is_alphanumeric() && ec != '#' || entity.len() >= 10 {
                    break;
                }
                entity.push(ec);
                chars.next();
            }
            if terminated {
                let decoded = match entity.as_str() {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" | "#39" => Some('\''),
                    "nbsp" => Some(' '),
                    _ => None,
                };
                if let Some(d) = decoded {
                    if d == ' ' {
                        if !prev_space {
                            out.push(' ');
                            prev_space = true;
                        }
                    } else {
                        out.push(d);
                        prev_space = false;
                    }
                    continue;
                }
            }
            out.push('&');
            out.push_str(&entity);
            if terminated {
                out.push(';');
            }
            prev_space = false;
            continue;
        }

        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    /// Builds a minimal spec-compliant uncompressed ZIM file with one HTML article.
    fn write_test_zim(path: &Path, title: &str, url: &str, html: &str) {
        let mut bytes = vec![0u8; 80];
        let mime_list_pos = 80u64;
        bytes.extend_from_slice(b"text/html\0\0");

        let dir_entry_pos = bytes.len() as u64;
        // Content entry: mime=0, param_len=0, ns='A', rev=0, cluster=0, blob=0, url\0, title\0
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes.push(0);
        bytes.push(b'A');
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(url.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(title.as_bytes());
        bytes.push(0);

        let url_ptr_pos = bytes.len() as u64;
        bytes.extend_from_slice(&dir_entry_pos.to_le_bytes());

        let title_ptr_pos = bytes.len() as u64;
        bytes.extend_from_slice(&0u32.to_le_bytes());

        let cluster_pos = bytes.len() as u64;
        // Cluster info byte: uncompressed (1), 32-bit offsets
        bytes.push(1);
        let blob_start = 8u32;
        let blob_end = 8u32 + html.len() as u32;
        bytes.extend_from_slice(&blob_start.to_le_bytes());
        bytes.extend_from_slice(&blob_end.to_le_bytes());
        bytes.extend_from_slice(html.as_bytes());

        let cluster_ptr_pos = bytes.len() as u64;
        bytes.extend_from_slice(&cluster_pos.to_le_bytes());

        // Patch 80-byte ZIM header
        bytes[0..4].copy_from_slice(&ZIM_MAGIC.to_le_bytes());
        bytes[24..28].copy_from_slice(&1u32.to_le_bytes()); // article_count
        bytes[28..32].copy_from_slice(&1u32.to_le_bytes()); // cluster_count
        bytes[32..40].copy_from_slice(&url_ptr_pos.to_le_bytes());
        bytes[40..48].copy_from_slice(&title_ptr_pos.to_le_bytes());
        bytes[48..56].copy_from_slice(&cluster_ptr_pos.to_le_bytes());
        bytes[56..64].copy_from_slice(&mime_list_pos.to_le_bytes());

        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn discovers_and_searches_zim_pack() {
        let dir = tempdir().unwrap();
        write_test_zim(
            &dir.path().join("wikimed_mini.zim"),
            "Water Purification",
            "Water_Purification",
            "<html><body><h1>Water Purification</h1><p>Boiling water for 1 minute kills pathogens.</p></body></html>",
        );

        let packs = discover_packs(dir.path());
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0].article_count, 1);

        let hits = search_packs(dir.path(), "how does water purification work", 3, 500);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Water Purification");
        assert!(hits[0].excerpt.contains("Boiling water for 1 minute"));
    }

    #[test]
    fn strips_script_style_and_decodes_entities() {
        let cleaned = strip_html(
            "<html><head><style>body { color: red; }</style></head><body><script>alert(1)</script><p>Safe &amp; clean &lt;water&gt;&nbsp;&#39;ok&#39;</p></body></html>",
        );
        assert!(!cleaned.contains("color: red"));
        assert!(!cleaned.contains("alert(1)"));
        assert_eq!(cleaned, "Safe & clean <water> 'ok'");
    }
}
