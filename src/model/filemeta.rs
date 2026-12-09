//! What is decided about a file without looking at the database or the disk: its type,
//! its name, where its content is stored, how it is served, and how much of it is taken.

use crate::db::{AppError, AppResult};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncWrite, AsyncWriteExt};

/// The media types that are served inline, and only when the content itself says so.
pub const INLINE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];
/// The longest stored file name, in characters.
pub const MAX_NAME: usize = 200;
/// How many leading bytes of a file are looked at to tell its type.
pub const HEAD: usize = 16;

/// The image type the content itself declares, for the four types that are shown inline.
pub fn detect(head: &[u8]) -> Option<&'static str> {
    if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// The type to store: what the content says for the inline image types, otherwise what
/// the client claimed when that is a well-formed type which is not one of them.
pub fn stored_type(detected: Option<&'static str>, claimed: Option<&str>) -> String {
    if let Some(t) = detected {
        return t.to_string();
    }
    let claimed = claimed
        .map(|c| {
            c.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
        .unwrap_or_default();
    let token = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-' | '_'))
    };
    let well_formed = claimed.len() <= 100
        && claimed
            .split_once('/')
            .is_some_and(|(a, b)| token(a) && token(b));
    if well_formed && !INLINE_TYPES.contains(&claimed.as_str()) {
        claimed
    } else {
        "application/octet-stream".into()
    }
}

/// A file name as it is stored: the last path segment, without control characters.
pub fn clean_name(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_NAME)
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "file".into()
    } else {
        cleaned
    }
}

/// Where the content with this hash is stored: `<dir>/<first two hex digits>/<sha256>`.
/// Anything that is not a SHA-256 (32 bytes) has no place: None.
pub fn path_for(dir: &Path, sha256: &[u8]) -> Option<PathBuf> {
    if sha256.len() != 32 {
        return None;
    }
    let hex = hex::encode(sha256);
    Some(dir.join(&hex[..2]).join(&hex))
}

/// "1.4 MB"
pub fn human_size(n: i64) -> String {
    let n = n.max(0) as f64;
    if n < 1024.0 {
        format!("{n:.0} B")
    } else if n < 1024.0 * 1024.0 {
        format!("{:.0} KB", (n / 1024.0).max(1.0))
    } else if n < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", n / 1024.0 / 1024.0)
    } else {
        format!("{:.1} GB", n / 1024.0 / 1024.0 / 1024.0)
    }
}

/// `Content-Disposition` with the stored name: an ASCII fallback and the UTF-8 form.
pub fn content_disposition(inline: bool, name: &str) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    // RFC 5987 attr-char: everything else is percent-encoded.
    const KEEP: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');
    // The stored name is at most this long already; a header is not the place to find
    // out that one was not.
    let name: String = name.chars().take(MAX_NAME).collect();
    let name = name.as_str();
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!(
        "{}; filename=\"{}\"; filename*=UTF-8''{}",
        if inline { "inline" } else { "attachment" },
        ascii,
        utf8_percent_encode(name, KEEP)
    )
}

/// How a file is sent: its `Content-Type` and whether the browser may show it in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Served {
    pub content_type: &'static str,
    pub inline: bool,
}

/// The inline-or-attachment decision. Only what the content itself proves to be one of
/// the four image types is shown inline, and not when a download was asked for;
/// everything else is an attachment of an opaque type, whatever was claimed at upload.
pub fn served(detected: Option<&'static str>, download: bool) -> Served {
    match detected {
        Some(t) if INLINE_TYPES.contains(&t) => Served {
            content_type: t,
            inline: !download,
        },
        _ => Served {
            content_type: "application/octet-stream",
            inline: false,
        },
    }
}

pub fn limit_message(limit: u64) -> String {
    format!(
        "The file is larger than the limit of {}",
        human_size(limit.min(i64::MAX as u64) as i64)
    )
}

/// Where the bytes of an upload come from, one chunk at a time.
pub trait Chunks {
    type Chunk: AsRef<[u8]>;
    fn next_chunk(&mut self) -> impl Future<Output = AppResult<Option<Self::Chunk>>>;
}

/// What was taken in.
#[derive(Debug, PartialEq, Eq)]
pub struct Received {
    pub size: u64,
    pub sha256: Vec<u8>,
    /// The first bytes, for the type.
    pub head: Vec<u8>,
}

/// Copies an upload to `out` while counting and hashing. Stops with 413 at the first
/// chunk that takes it past `limit` (that chunk is not written), refuses an empty file,
/// and passes on a failure of the source or of the writer.
pub async fn receive<C: Chunks, W: AsyncWrite + Unpin>(
    source: &mut C,
    out: &mut W,
    limit: u64,
) -> AppResult<Received> {
    let mut hasher = Sha256::new();
    let mut head: Vec<u8> = Vec::with_capacity(HEAD);
    let mut size: u64 = 0;
    while let Some(chunk) = source.next_chunk().await? {
        let chunk = chunk.as_ref();
        size = size.saturating_add(chunk.len() as u64);
        if size > limit {
            return Err(AppError::TooLarge(limit_message(limit)));
        }
        if head.len() < HEAD {
            let take = (HEAD - head.len()).min(chunk.len());
            head.extend_from_slice(&chunk[..take]);
        }
        hasher.update(chunk);
        out.write_all(chunk)
            .await
            .map_err(|e| AppError::Internal(e.into()))?;
    }
    if size == 0 {
        return Err(AppError::Rule("The file is empty".into()));
    }
    out.flush()
        .await
        .map_err(|e| AppError::Internal(e.into()))?;
    Ok(Received {
        size,
        sha256: hasher.finalize().to_vec(),
        head,
    })
}

#[cfg(test)]
#[path = "filemeta_tests.rs"]
mod tests;
