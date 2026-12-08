//! Files: upload, download, the file page and the attachment list of an object.
//!
//! Uploaded files are hostile. They are stored under their hash, never executed or
//! interpreted, and served with `nosniff` and a sandboxing policy of their own; only the
//! four image types are shown inline, and only when the content itself is such an image.

use super::{Hx, frame};
use crate::auth::CurrentUser;
use crate::config::Config;
use crate::db::{AppError, AppResult, Db};
use crate::model::{files, nodes, refs};
use crate::server::AppState;
use crate::views::files as v;
use crate::views::node::path_ids;
use axum::Json;
use axum::body::Body;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use maud::Markup;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use uuid::Uuid;

/// What an upload left in the files directory.
struct Stored {
    name: String,
    media_type: String,
    size: i64,
    sha256: Vec<u8>,
}

fn limit_message(cfg: &Config) -> String {
    format!(
        "The file is larger than the limit of {}",
        files::human_size(cfg.max_upload_bytes as i64)
    )
}

fn io(e: std::io::Error) -> AppError {
    AppError::Internal(e.into())
}

/// Streams the `file` field of the form to a temporary file while hashing and counting,
/// stops at the size limit, and moves the result to its content address.
async fn receive(cfg: &Config, form: &mut Multipart) -> AppResult<Stored> {
    let bad = |e: axum::extract::multipart::MultipartError| {
        AppError::BadRequest(format!("upload failed: {}", e.body_text()))
    };
    while let Some(mut field) = form.next_field().await.map_err(bad)? {
        if field.name() != Some("file") {
            continue;
        }
        let name = files::clean_name(field.file_name().unwrap_or("file"));
        let claimed = field.content_type().map(str::to_string);
        let tmp_dir = cfg.files_dir.join("tmp");
        tokio::fs::create_dir_all(&tmp_dir).await.map_err(io)?;
        let tmp = tmp_dir.join(Uuid::new_v4().simple().to_string());
        let mut out = tokio::fs::File::create(&tmp).await.map_err(io)?;
        let mut hasher = Sha256::new();
        let mut head: Vec<u8> = Vec::with_capacity(16);
        let mut size: u64 = 0;
        // Everything that can go wrong from here on leaves no temporary file behind.
        let result: AppResult<()> = async {
            while let Some(chunk) = field.chunk().await.map_err(bad)? {
                size += chunk.len() as u64;
                if size > cfg.max_upload_bytes {
                    return Err(AppError::TooLarge(limit_message(cfg)));
                }
                if head.len() < 16 {
                    let take = (16 - head.len()).min(chunk.len());
                    head.extend_from_slice(&chunk[..take]);
                }
                hasher.update(&chunk);
                out.write_all(&chunk).await.map_err(io)?;
            }
            if size == 0 {
                return Err(AppError::Rule("The file is empty".into()));
            }
            out.flush().await.map_err(io)?;
            out.sync_all().await.map_err(io)?;
            Ok(())
        }
        .await;
        drop(out);
        if let Err(e) = result {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
        let sha256 = hasher.finalize().to_vec();
        let dest = files::path_for(&cfg.files_dir, &sha256);
        let moved: std::io::Result<()> = async {
            if tokio::fs::try_exists(&dest).await? {
                // Identical content is stored once.
                tokio::fs::remove_file(&tmp).await
            } else {
                if let Some(dir) = dest.parent() {
                    tokio::fs::create_dir_all(dir).await?;
                }
                tokio::fs::rename(&tmp, &dest).await
            }
        }
        .await;
        if let Err(e) = moved {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(io(e));
        }
        return Ok(Stored {
            name,
            media_type: files::stored_type(files::detect(&head), claimed.as_deref()),
            size: size as i64,
            sha256,
        });
    }
    Err(AppError::BadRequest("the form has no file".into()))
}

/// `POST /ui/files/{container}` (multipart, field `file`): attaches a file to an object.
pub async fn upload(
    State(st): State<AppState>,
    db: Db,
    user: CurrentUser,
    Path(container): Path<Uuid>,
    headers: HeaderMap,
    mut form: Multipart,
) -> AppResult<Response> {
    // Refused before a byte of the body is stored: no access, or obviously too large.
    files::check_attach(&mut *db.conn().await?, container).await?;
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    // The form adds a little to the file: allow for its boundaries and headers.
    if declared.is_some_and(|n| n > st.cfg.max_upload_bytes + 64 * 1024) {
        return Err(AppError::TooLarge(limit_message(&st.cfg)));
    }
    // Receiving the body is not database work: the connection goes back meanwhile.
    db.pause().await?;
    let stored = receive(&st.cfg, &mut form).await;
    db.resume(&st.pool, user.id).await?;
    let s = stored?;
    let id = files::create(
        &mut *db.conn().await?,
        container,
        &s.name,
        &s.media_type,
        s.size,
        &s.sha256,
    )
    .await?;
    let image = files::INLINE_TYPES.contains(&s.media_type.as_str());
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "id": id, "name": s.name, "size": s.size, "media_type": s.media_type,
            "image": image, "url": format!("/f/{id}"), "page": format!("/f/{id}/page"),
        })),
    )
        .into_response())
}

#[derive(Deserialize, Default)]
pub struct DownloadQuery {
    /// Send also an image as an attachment.
    download: Option<String>,
}

/// `GET /f/{id}`: the content. Rights are those of the file object, through RLS.
pub async fn download(
    State(st): State<AppState>,
    db: Db,
    Path(id): Path<Uuid>,
    Query(q): Query<DownloadQuery>,
    request_headers: HeaderMap,
) -> AppResult<Response> {
    let f = files::get(&mut *db.conn().await?, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let path = files::path_for(&st.cfg.files_dir, &f.sha256);
    let mut file = match tokio::fs::File::open(&path).await {
        Ok(file) => file,
        Err(e) => {
            tracing::error!(file = %id, error = %e, "stored file is missing");
            return Err(AppError::NotFound);
        }
    };
    let len = file.metadata().await.map_err(io)?.len();
    // The type comes from the content, never from what the uploader claimed.
    let mut head = [0u8; 16];
    let mut n = 0;
    while n < head.len() {
        let read = file.read(&mut head[n..]).await.map_err(io)?;
        if read == 0 {
            break;
        }
        n += read;
    }
    file.rewind().await.map_err(io)?;
    let detected = files::detect(&head[..n]);
    let inline = detected.is_some() && q.download.is_none();

    let etag = format!("\"{}\"", hex::encode(&f.sha256));
    let mut h = HeaderMap::new();
    let set = |h: &mut HeaderMap, k: header::HeaderName, v: &str| {
        if let Ok(v) = HeaderValue::from_str(v) {
            h.insert(k, v);
        }
    };
    set(&mut h, header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(
        &mut h,
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; sandbox",
    );
    set(
        &mut h,
        header::HeaderName::from_static("cross-origin-resource-policy"),
        "same-origin",
    );
    // Rights can change: the browser asks again every time, and gets 304 for what it has.
    set(&mut h, header::CACHE_CONTROL, "private, no-cache");
    set(&mut h, header::ETAG, &etag);
    if request_headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|t| t.trim() == etag))
    {
        return Ok((StatusCode::NOT_MODIFIED, h).into_response());
    }
    set(
        &mut h,
        header::CONTENT_TYPE,
        detected.unwrap_or("application/octet-stream"),
    );
    set(&mut h, header::CONTENT_LENGTH, &len.to_string());
    set(
        &mut h,
        header::CONTENT_DISPOSITION,
        &files::content_disposition(inline, &f.name),
    );
    let body = Body::from_stream(tokio_util::io::ReaderStream::new(file));
    Ok((StatusCode::OK, h, body).into_response())
}

/// `GET /f/{id}/page`: preview, metadata and comments.
pub async fn page(db: Db, user: CurrentUser, hx: Hx, Path(id): Path<Uuid>) -> AppResult<Response> {
    let mut c = db.conn().await?;
    let f = files::get(&mut c, id).await?.ok_or(AppError::NotFound)?;
    let node = nodes::get_live(&mut c, id, "file")
        .await?
        .ok_or(AppError::NotFound)?;
    let mut crumbs = nodes::path(&mut c, id).await?;
    if crumbs.len() <= 1 {
        // Attached to a row or a message, which are not pages of the tree: the path is
        // that of the nearest page above (the table, the channel, the document).
        let mut at = f.container_id;
        for _ in 0..4 {
            let Some(cur) = at else { break };
            let above = nodes::path(&mut c, cur).await?;
            if !above.is_empty() {
                crumbs.splice(0..0, above);
                break;
            }
            at = sqlx::query_scalar("select container_id from object where id = $1")
                .bind(cur)
                .fetch_optional(&mut *c)
                .await?
                .flatten();
        }
    }
    // What the file is attached to, when the reader can see it.
    let place = match f.container_id {
        Some(p) => refs::resolve(&mut c, &[p]).await?.remove(&p),
        None => None,
    };
    let linked = super::refs::linked_section(&mut c, id).await?;
    let comments = super::messages::comments_section(&mut c, &user, id).await?;
    let below = maud::html! { (linked) (comments) };
    drop(c);
    let fr = frame(&db, &user, hx, Some(id), &path_ids(&crumbs)).await?;
    Ok(v::file_page(fr, &node, &f, &crumbs, place.as_ref(), below).into_response())
}

/// `GET /ui/files/{container}`: the attachment list of an object, as a fragment.
pub async fn list(db: Db, Path(container): Path<Uuid>) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    let rights = nodes::my_rights(&mut c, container).await?;
    if rights & 1 == 0 {
        return Err(AppError::NotFound);
    }
    let list = files::attached(&mut c, container).await?;
    Ok(v::attachments(container, &list, rights & 4 != 0))
}

/// The attachment section of an object's page.
pub async fn attachments_section(
    conn: &mut sqlx::PgConnection,
    container: Uuid,
    can_write: bool,
) -> AppResult<Markup> {
    let list = files::attached(conn, container).await?;
    Ok(v::attachments(container, &list, can_write))
}
