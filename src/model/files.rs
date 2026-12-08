//! Files: uploads attached to objects. The content lives in the files directory under its
//! SHA-256 (identical content is stored once); the `file` facet holds name, type and size.
//! Rights are those of the container, enforced by RLS and by `file_create`.

use crate::db::{AppError, AppResult};
use sqlx::PgConnection;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use time::OffsetDateTime;
use uuid::Uuid;

/// The media types that are served inline, and only when the content itself says so.
pub const INLINE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

#[derive(sqlx::FromRow, Debug, Clone)]
pub struct FileRow {
    pub id: Uuid,
    pub container_id: Option<Uuid>,
    pub name: String,
    pub media_type: String,
    pub size: i64,
    pub sha256: Vec<u8>,
    pub created_at: OffsetDateTime,
    pub created_by: Uuid,
    pub creator: Option<String>,
}

impl FileRow {
    /// Whether the stored type is one of the image types shown inline. The download
    /// handler looks at the content again before it believes this.
    pub fn is_image(&self) -> bool {
        INLINE_TYPES.contains(&self.media_type.as_str())
    }
}

const COLS: &str = "f.object_id as id, o.container_id, f.name, f.media_type, f.size, f.sha256,
    o.created_at, o.created_by, p.name as creator";

/// A live file the caller can read.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<FileRow>> {
    let sql = format!(
        "select {COLS} from file f
         join object o on o.id = f.object_id
         left join principal p on p.object_id = o.created_by
         where f.object_id = $1 and o.deleted_at is null"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(conn)
        .await?)
}

/// The files attached to an object (contained in it), oldest first.
pub async fn attached(conn: &mut PgConnection, container: Uuid) -> AppResult<Vec<FileRow>> {
    Ok(attached_many(conn, &[container])
        .await?
        .remove(&container)
        .unwrap_or_default())
}

/// The files attached to each of several objects.
pub async fn attached_many(
    conn: &mut PgConnection,
    containers: &[Uuid],
) -> AppResult<HashMap<Uuid, Vec<FileRow>>> {
    let mut out: HashMap<Uuid, Vec<FileRow>> = HashMap::new();
    if containers.is_empty() {
        return Ok(out);
    }
    let sql = format!(
        "select {COLS} from file f
         join object o on o.id = f.object_id
         left join principal p on p.object_id = o.created_by
         where o.container_id = any($1) and o.deleted_at is null
         order by o.id"
    );
    let rows: Vec<FileRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(containers)
        .fetch_all(conn)
        .await?;
    for r in rows {
        if let Some(c) = r.container_id {
            out.entry(c).or_default().push(r);
        }
    }
    Ok(out)
}

/// Whether the caller may attach a file to `container`: 404 when it cannot be read,
/// otherwise the rule of `file_create` (write, or comment on the caller's own message).
/// Asked before an upload is accepted; `file_create` decides in the end.
pub async fn check_attach(conn: &mut PgConnection, container: Uuid) -> AppResult<()> {
    let row: Option<(i32, bool, bool)> = sqlx::query_as(
        "select my_rights(o.id), o.facet_id = facet('message'), o.created_by = app_principal()
         from object o where o.id = $1 and o.deleted_at is null",
    )
    .bind(container)
    .fetch_optional(conn)
    .await?;
    match row {
        Some((rights, _, _)) if rights & 1 == 0 => Err(AppError::NotFound),
        Some((rights, is_message, own)) => {
            if rights & 4 != 0 || (is_message && own && rights & 2 != 0) {
                Ok(())
            } else {
                Err(AppError::Forbidden)
            }
        }
        None => Err(AppError::NotFound),
    }
}

pub async fn create(
    conn: &mut PgConnection,
    container: Uuid,
    name: &str,
    media_type: &str,
    size: i64,
    sha256: &[u8],
) -> AppResult<Uuid> {
    Ok(sqlx::query_scalar("select file_create($1, $2, $3, $4, $5)")
        .bind(container)
        .bind(name)
        .bind(media_type)
        .bind(size)
        .bind(sha256)
        .fetch_one(conn)
        .await?)
}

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
        .take(200)
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "file".into()
    } else {
        cleaned
    }
}

/// Where the content with this hash is stored: `<dir>/<first two hex digits>/<sha256>`.
pub fn path_for(dir: &Path, sha256: &[u8]) -> PathBuf {
    let hex = hex::encode(sha256);
    dir.join(&hex[..2]).join(&hex)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_images_are_detected() {
        assert_eq!(detect(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(detect(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(detect(b"GIF89a..."), Some("image/gif"));
        assert_eq!(detect(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(detect(b"<html><script>alert(1)</script>"), None);
        assert_eq!(detect(b"<svg xmlns=\"http://www.w3.org/2000/svg\">"), None);
        assert_eq!(detect(b"%PDF-1.7"), None);
        assert_eq!(detect(b""), None);
    }

    #[test]
    fn the_claimed_type_never_makes_a_file_an_inline_image() {
        assert_eq!(
            stored_type(Some("image/png"), Some("text/html")),
            "image/png"
        );
        assert_eq!(
            stored_type(None, Some("image/png")),
            "application/octet-stream"
        );
        assert_eq!(
            stored_type(None, Some("text/html; charset=utf-8")),
            "text/html"
        );
        assert_eq!(stored_type(None, Some("IMAGE/SVG+XML")), "image/svg+xml");
        assert_eq!(
            stored_type(None, Some("not a type")),
            "application/octet-stream"
        );
        assert_eq!(stored_type(None, None), "application/octet-stream");
    }

    #[test]
    fn names_are_cleaned_and_encoded() {
        assert_eq!(clean_name("C:\\Users\\ada\\report.pdf"), "report.pdf");
        assert_eq!(clean_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_name("  \u{7}  "), "file");
        assert_eq!(clean_name(".."), "file");
        assert_eq!(
            content_disposition(false, "Bericht \"März\".pdf"),
            "attachment; filename=\"Bericht _M_rz_.pdf\"; filename*=UTF-8''Bericht%20%22M%C3%A4rz%22.pdf"
        );
        assert!(
            content_disposition(true, "a\r\nSet-Cookie: x=1.png")
                .starts_with("inline; filename=\"a__Set-Cookie_ x_1.png\"")
        );
    }

    #[test]
    fn paths_are_content_addressed() {
        let p = path_for(Path::new("/data"), &[0xAB; 32]);
        assert_eq!(p, PathBuf::from(format!("/data/ab/{}", "ab".repeat(32))));
        assert_eq!(human_size(900), "900 B");
        assert_eq!(human_size(1536), "2 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5.0 MB");
    }
}
