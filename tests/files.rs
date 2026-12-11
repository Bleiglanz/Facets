//! Files: upload limits, content-addressed storage, rights, and what is served how.
//! Uploaded files are hostile; these tests are the minimum of spec section 9.

mod common;

use common::*;
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};
use uuid::Uuid;

const PNG: &[u8] =
    b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89";
const GIF: &[u8] = b"GIF89a\x01\0\x01\0\0\0\0;";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0\0\x10JFIF\0\x01";
const WEBP: &[u8] = b"RIFF\x1a\0\0\0WEBPVP8 \x0e\0\0\0";
const HTML: &[u8] = b"<!doctype html><html><script>alert(document.cookie)</script></html>";
const SVG: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"><script>alert(2)</script></svg>";

async fn upload(
    app: &TestApp,
    c: &reqwest::Client,
    container: Uuid,
    name: &str,
    claimed: &str,
    bytes: &[u8],
) -> (u16, Value) {
    let part = Part::bytes(bytes.to_vec())
        .file_name(name.to_string())
        .mime_str(claimed)
        .unwrap();
    let r = c
        .post(app.url(&format!("/ui/files/{container}")))
        .multipart(Form::new().part("file", part))
        .send()
        .await
        .unwrap();
    let s = r.status().as_u16();
    (s, r.json().await.unwrap_or(Value::Null))
}

async fn upload_ok(
    app: &TestApp,
    c: &reqwest::Client,
    container: Uuid,
    name: &str,
    claimed: &str,
    bytes: &[u8],
) -> Uuid {
    let (s, v) = upload(app, c, container, name, claimed, bytes).await;
    assert_eq!(s, 201, "{v}");
    v["id"].as_str().unwrap().parse().unwrap()
}

fn header<'a>(r: &'a reqwest::Response, name: &str) -> &'a str {
    r.headers()
        .get(name)
        .map(|v| v.to_str().unwrap())
        .unwrap_or("")
}

/// Stored files, without the directory for uploads in progress.
fn stored(app: &TestApp) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let Ok(dirs) = std::fs::read_dir(&app.state.cfg.files_dir) else {
        return out;
    };
    for d in dirs.flatten() {
        if d.file_name() == "tmp" {
            continue;
        }
        for f in std::fs::read_dir(d.path()).unwrap().flatten() {
            out.push(f.path());
        }
    }
    out
}

fn in_progress(app: &TestApp) -> usize {
    std::fs::read_dir(app.state.cfg.files_dir.join("tmp"))
        .map(|d| d.count())
        .unwrap_or(0)
}

struct World {
    app: TestApp,
    ada: reqwest::Client,
    bob: reqwest::Client,
    cy: reqwest::Client,
    dee: reqwest::Client,
    doc: Uuid,
}

/// Ada owns a restricted document; Bob may comment, Cy may read, Dee has no access.
async fn world() -> World {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let cy_id = app.create_user("cy", "cy-password-12").await;
    app.create_user("dee", "dee-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let cy = app.login("cy", "cy-password-12").await;
    let dee = app.login("dee", "dee-password-1").await;
    let home = home(&app).await;
    let doc = create_node(&app, &ada, home, "document").await;
    app.restrict(ada_id, doc).await;
    for (who, rights) in [(bob_id, "3"), (cy_id, "1")] {
        let r = ada
            .post(app.url(&format!("/ui/share/{doc}/grant")))
            .form(&[("principal", who.to_string()), ("rights", rights.into())])
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 200);
    }
    World {
        app,
        ada,
        bob,
        cy,
        dee,
        doc,
    }
}

#[tokio::test]
async fn the_size_limit_is_enforced_while_the_upload_streams() {
    let w = world().await;
    let app = &w.app;
    let limit = app.state.cfg.max_upload_bytes as usize;

    // Exactly the limit is accepted; one byte more is not.
    let fits = vec![7u8; limit];
    let id = upload_ok(
        app,
        &w.ada,
        w.doc,
        "fits.bin",
        "application/octet-stream",
        &fits,
    )
    .await;
    let r = w
        .ada
        .get(app.url(&format!("/f/{id}")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.bytes().await.unwrap().len(), limit);
    let (s, _) = upload(
        app,
        &w.ada,
        w.doc,
        "big.bin",
        "application/octet-stream",
        &vec![7u8; limit + 1],
    )
    .await;
    assert_eq!(s, 413);

    // Without a declared length the body is cut off when the count passes the limit.
    let chunks: Vec<Result<Vec<u8>, std::io::Error>> =
        (0..40).map(|_| Ok(vec![1u8; 64 * 1024])).collect();
    let part = Part::stream(reqwest::Body::wrap_stream(futures::stream::iter(chunks)))
        .file_name("endless.bin");
    let r = w
        .ada
        .post(app.url(&format!("/ui/files/{}", w.doc)))
        .multipart(Form::new().part("file", part))
        .send()
        .await;
    // The server answers 413 and may close the connection while the client still sends.
    if let Ok(r) = r {
        assert_eq!(r.status().as_u16(), 413);
    }

    // Nothing of the refused uploads is kept: no object, no stored file, nothing in progress.
    let (_, list) = get_text(app, &w.ada, &format!("/ui/files/{}", w.doc)).await;
    assert_eq!(list.matches("data-file=").count(), 1, "{list}");
    assert_eq!(stored(app).len(), 1);
    assert_eq!(in_progress(app), 0);

    // An empty file is refused too.
    let (s, _) = upload(app, &w.ada, w.doc, "empty.txt", "text/plain", b"").await;
    assert_eq!(s, 422);
    assert_eq!(in_progress(app), 0);
    w.app.stop().await;
}

#[tokio::test]
async fn identical_content_is_stored_once_under_its_hash() {
    let w = world().await;
    let app = &w.app;
    let other = create_node(app, &w.ada, home(app).await, "document").await;

    let a = upload_ok(app, &w.ada, w.doc, "logo.png", "image/png", PNG).await;
    let b = upload_ok(app, &w.ada, other, "the same again.png", "image/png", PNG).await;
    let c = upload_ok(app, &w.ada, w.doc, "notes.txt", "text/plain", b"hello").await;
    assert_ne!(a, b, "two file objects");
    let files = stored(app);
    assert_eq!(files.len(), 2, "one stored file per content: {files:?}");

    // The path is <dir>/<first two hex digits>/<sha256>, as recorded in the database.
    let sha: Vec<u8> = app
        .as_master(
            "select sha256 from file where object_id = $1::uuid",
            &[&a.to_string()],
        )
        .await;
    let hex: String = sha.iter().map(|b| format!("{b:02x}")).collect();
    let path = app.state.cfg.files_dir.join(&hex[..2]).join(&hex);
    assert_eq!(std::fs::read(&path).unwrap(), PNG);
    let size: i64 = app
        .as_master(
            "select size from file where object_id = $1::uuid",
            &[&c.to_string()],
        )
        .await;
    assert_eq!(size, 5);

    // Both objects serve the same bytes, each under its own name.
    for (id, name) in [(a, "logo.png"), (b, "the%20same%20again.png")] {
        let r = w
            .ada
            .get(app.url(&format!("/f/{id}")))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 200);
        assert!(
            header(&r, "content-disposition").contains(name),
            "{}",
            header(&r, "content-disposition")
        );
        assert_eq!(r.bytes().await.unwrap().as_ref(), PNG);
    }
    w.app.stop().await;
}

#[tokio::test]
async fn upload_and_download_follow_the_rights_of_the_container() {
    let w = world().await;
    let app = &w.app;
    let id = upload_ok(app, &w.ada, w.doc, "plan.txt", "text/plain", b"the plan").await;

    // Readers download; someone without access cannot tell that the file exists.
    for c in [&w.ada, &w.bob, &w.cy] {
        let r = c.get(app.url(&format!("/f/{id}"))).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 200);
        assert_eq!(r.text().await.unwrap(), "the plan");
        assert_eq!(get_text(app, c, &format!("/f/{id}/page")).await.0, 200);
    }
    for path in [
        format!("/f/{id}"),
        format!("/f/{id}?download=1"),
        format!("/f/{id}/page"),
        format!("/ui/files/{}", w.doc),
    ] {
        assert_eq!(get_text(app, &w.dee, &path).await.0, 404, "{path}");
    }
    let anon = app.client();
    let r = anon.get(app.url(&format!("/f/{id}"))).send().await.unwrap();
    assert!(matches!(r.status().as_u16(), 303 | 401), "{}", r.status());

    // Attaching to the document needs write: not for the commenter, the reader, the outsider.
    assert_eq!(
        upload(app, &w.bob, w.doc, "b.txt", "text/plain", b"x")
            .await
            .0,
        403
    );
    assert_eq!(
        upload(app, &w.cy, w.doc, "c.txt", "text/plain", b"x")
            .await
            .0,
        403
    );
    assert_eq!(
        upload(app, &w.dee, w.doc, "d.txt", "text/plain", b"x")
            .await
            .0,
        404
    );
    assert_eq!(stored(app).len(), 1, "refused uploads are not stored");

    // A commenter attaches to a message of their own, and only to that.
    let post = |c: &reqwest::Client, attachments: bool| {
        let req = c
            .post(app.url(&format!("/ui/messages/{}", w.doc)))
            .json(&json!({
                "content": {"type": "doc", "content": [{"type": "paragraph"}]},
                "attachments": attachments,
            }));
        async move {
            let r = req.send().await.unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    assert_eq!(
        post(&w.bob, false).await.0,
        422,
        "an empty message needs files"
    );
    let (s, html) = post(&w.bob, true).await;
    assert_eq!(s, 201);
    let at = html.find("data-id=\"").unwrap() + 9;
    let message: Uuid = html[at..at + 36].parse().unwrap();
    let shot = upload_ok(app, &w.bob, message, "screenshot.png", "image/png", PNG).await;
    assert_eq!(
        upload(app, &w.ada, message, "a.txt", "text/plain", b"x")
            .await
            .0,
        201,
        "a writer may"
    );
    assert_eq!(
        upload(app, &w.cy, message, "c.txt", "text/plain", b"x")
            .await
            .0,
        403
    );
    let (s, html) = post(&w.ada, true).await;
    assert_eq!(s, 201);
    let at = html.find("data-id=\"").unwrap() + 9;
    let adas: Uuid = html[at..at + 36].parse().unwrap();
    let cy_message = adas;
    assert_eq!(
        upload(app, &w.bob, cy_message, "b.txt", "text/plain", b"x")
            .await
            .0,
        403,
        "not to another's message"
    );

    // The message shows its attachments: the image as a picture, the other as a chip.
    let (_, shown) = get_text(app, &w.cy, &format!("/ui/message/{message}")).await;
    assert!(
        shown.contains(&format!("<img src=\"/f/{shot}\"")),
        "{shown}"
    );
    assert!(shown.contains("a.txt"));
    // The document lists its own files, not those of its comments.
    let (_, list) = get_text(app, &w.cy, &format!("/ui/files/{}", w.doc)).await;
    assert!(
        list.contains("plan.txt") && !list.contains("screenshot.png"),
        "{list}"
    );
    assert!(
        !list.contains("data-upload="),
        "a reader gets no upload button"
    );
    let (_, list) = get_text(app, &w.ada, &format!("/ui/files/{}", w.doc)).await;
    assert!(list.contains("data-upload="));
    let (_, page) = get_text(app, &w.ada, &format!("/d/{}", w.doc)).await;
    assert!(page.contains("plan.txt") && page.contains("Attachments"));

    // Access taken away is access to the file taken away.
    let cy_id: Uuid = app
        .as_master("select object_id from principal where name = 'cy'", &[])
        .await;
    let r = w
        .ada
        .post(app.url(&format!("/ui/share/{}/grant", w.doc)))
        .form(&[("principal", cy_id.to_string()), ("rights", "0".into())])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(get_text(app, &w.cy, &format!("/f/{id}")).await.0, 404);
    assert_eq!(get_text(app, &w.cy, &format!("/f/{shot}")).await.0, 404);

    // A deleted file is gone for everyone.
    let r = w
        .ada
        .post(app.url(&format!("/ui/nodes/{id}/delete")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(get_text(app, &w.ada, &format!("/f/{id}")).await.0, 404);
    w.app.stop().await;
}

#[tokio::test]
async fn only_real_images_are_served_inline_and_everything_else_is_an_attachment() {
    let w = world().await;
    let app = &w.app;
    let get = |id: Uuid, query: &'static str| {
        let req = w.ada.get(app.url(&format!("/f/{id}{query}")));
        async move { req.send().await.unwrap() }
    };
    let strict = |r: &reqwest::Response| {
        assert_eq!(header(r, "x-content-type-options"), "nosniff");
        assert_eq!(
            header(r, "content-security-policy"),
            "default-src 'none'; sandbox"
        );
        assert_eq!(header(r, "cross-origin-resource-policy"), "same-origin");
    };

    // The four image types, whatever the client called them: inline, with the detected type.
    for (bytes, name, claimed, served) in [
        (PNG, "a.png", "image/png", "image/png"),
        (JPEG, "b.jpg", "application/octet-stream", "image/jpeg"),
        (GIF, "c.gif", "text/html", "image/gif"),
        (WEBP, "d.webp", "image/webp", "image/webp"),
    ] {
        let id = upload_ok(app, &w.ada, w.doc, name, claimed, bytes).await;
        let r = get(id, "").await;
        assert_eq!(r.status().as_u16(), 200);
        assert_eq!(header(&r, "content-type"), served, "{name}");
        assert!(
            header(&r, "content-disposition").starts_with("inline;"),
            "{name}"
        );
        strict(&r);
        assert_eq!(r.bytes().await.unwrap().as_ref(), bytes);
        // On request an image is a download too.
        let r = get(id, "?download=1").await;
        assert!(header(&r, "content-disposition").starts_with("attachment;"));
    }

    // HTML, SVG, PDF and text: attachments with a type no browser renders.
    for (bytes, name, claimed) in [
        (HTML, "page.html", "text/html"),
        (SVG, "drawing.svg", "image/svg+xml"),
        (b"%PDF-1.7 ..." as &[u8], "paper.pdf", "application/pdf"),
        (b"plain words" as &[u8], "notes.txt", "text/plain"),
    ] {
        let id = upload_ok(app, &w.ada, w.doc, name, claimed, bytes).await;
        let r = get(id, "").await;
        assert_eq!(r.status().as_u16(), 200);
        assert_eq!(
            header(&r, "content-type"),
            "application/octet-stream",
            "{name}"
        );
        assert!(
            header(&r, "content-disposition").starts_with("attachment;"),
            "{name}"
        );
        strict(&r);
        assert_eq!(r.bytes().await.unwrap().as_ref(), bytes);
        // The file page offers no inline preview of it either.
        let (_, page) = get_text(app, &w.ada, &format!("/f/{id}/page")).await;
        assert!(!page.contains(&format!("<img src=\"/f/{id}\"")), "{name}");
        assert!(page.contains("No preview"));
    }

    // Claimed to be a PNG, but HTML inside: not inline, not an image anywhere.
    let liar = upload_ok(app, &w.ada, w.doc, "innocent.png", "image/png", HTML).await;
    let r = get(liar, "").await;
    assert_eq!(header(&r, "content-type"), "application/octet-stream");
    assert!(header(&r, "content-disposition").starts_with("attachment;"));
    strict(&r);
    let kind: String = app
        .as_master(
            "select media_type from file where object_id = $1::uuid",
            &[&liar.to_string()],
        )
        .await;
    assert_eq!(kind, "application/octet-stream");
    let (_, list) = get_text(app, &w.ada, &format!("/ui/files/{}", w.doc)).await;
    assert!(!list.contains(&format!("<img src=\"/f/{liar}\"")));

    // The stored name is only ever a header value, encoded; a path in it is dropped.
    let odd = upload_ok(
        app,
        &w.ada,
        w.doc,
        "../../etc/Bericht \"März\".pdf",
        "application/pdf",
        b"%PDF",
    )
    .await;
    let r = get(odd, "").await;
    assert_eq!(
        header(&r, "content-disposition"),
        "attachment; filename=\"Bericht _M_rz_.pdf\"; filename*=UTF-8''Bericht%20%22M%C3%A4rz%22.pdf"
    );
    let (_, page) = get_text(app, &w.ada, &format!("/f/{odd}/page")).await;
    assert!(
        page.contains("Bericht &quot;März&quot;.pdf"),
        "escaped in HTML"
    );
    assert!(!page.contains("etc/"));

    // Unchanged content is answered 304, after the rights check.
    let r = get(odd, "").await;
    let etag = header(&r, "etag").to_string();
    assert!(!etag.is_empty());
    let r = w
        .ada
        .get(app.url(&format!("/f/{odd}")))
        .header("if-none-match", &etag)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 304);
    strict(&r);
    let r = w
        .dee
        .get(app.url(&format!("/f/{odd}")))
        .header("if-none-match", &etag)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 404);

    // Ordinary pages keep the application's own policy.
    let r = w
        .ada
        .get(app.url(&format!("/f/{odd}/page")))
        .send()
        .await
        .unwrap();
    assert!(header(&r, "content-security-policy").contains("script-src 'self'"));
    w.app.stop().await;
}

#[tokio::test]
async fn a_file_column_holds_a_file_attached_to_its_row() {
    use reqwest::Method;
    let w = world().await;
    let app = &w.app;
    let t = create_node(app, &w.ada, home(app).await, "datatable").await;
    let col = |name: &'static str, kind: &'static str| {
        let (path, body) = (
            format!("/api/tables/{t}/columns"),
            json!({"name": name, "kind": kind}),
        );
        let ada = &w.ada;
        async move {
            let (s, v) = api_send(app, ada, Method::POST, &path, body).await;
            assert_eq!(s, 201, "{v}");
            v["id"].as_i64().unwrap()
        }
    };
    let scan = col("Scan", "file").await;

    // The column is of the kind "file": a list of files, without a table to link to.
    let (_, schema) = api_get(app, &w.ada, &format!("/api/tables/{t}/schema")).await;
    let c = schema["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == scan)
        .unwrap()
        .clone();
    assert_eq!(c["kind"], "file");
    assert_eq!(c["file"], true);
    assert_eq!(c["multi"], true);
    assert_eq!(c["target"], Value::Null);
    let name = schema["primary"].as_i64().unwrap();

    let row = |title: &'static str| {
        let (path, body) = (
            format!("/api/tables/{t}/rows"),
            json!({name.to_string(): title}),
        );
        let ada = &w.ada;
        async move {
            let (s, v) = api_send(app, ada, Method::POST, &path, body).await;
            assert_eq!(s, 201, "{v}");
            v["id"].as_str().unwrap().parse::<Uuid>().unwrap()
        }
    };
    let r1 = row("Invoice 1").await;
    let r2 = row("Invoice 2").await;
    let pic = upload_ok(app, &w.ada, r1, "scan.png", "image/png", PNG).await;
    let pdf = upload_ok(app, &w.ada, r1, "terms.pdf", "application/pdf", b"%PDF-1.7").await;
    let elsewhere = upload_ok(app, &w.ada, r2, "other.pdf", "application/pdf", b"%PDF-1.4").await;

    // The cell offers the files of its own row only.
    let (s, found) = api_get(
        app,
        &w.ada,
        &format!("/api/tables/{t}/lookup?column={scan}&row={r1}"),
    )
    .await;
    assert_eq!(s, 200);
    let titles: Vec<&str> = found
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["scan.png", "terms.pdf"]);
    let (_, found) = api_get(
        app,
        &w.ada,
        &format!("/api/tables/{t}/lookup?column={scan}&row={r1}&q=term"),
    )
    .await;
    assert_eq!(found.as_array().unwrap().len(), 1);

    // It takes any number of them, in order, and shows name and whether each is an image.
    let set = |r: Uuid, f: Value| {
        let (path, body) = (
            format!("/api/tables/{t}/rows/{r}"),
            json!({scan.to_string(): f}),
        );
        let ada = &w.ada;
        async move { api_send(app, ada, Method::PATCH, &path, body).await }
    };
    let (s, v) = set(r1, json!(pic)).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(
        v["relations"][scan.to_string()],
        json!([{"id": pic, "title": "scan.png", "access": true, "image": true}])
    );
    let (s, v) = set(r1, json!([pdf, pic])).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(
        v["relations"][scan.to_string()],
        json!([
            {"id": pdf, "title": "terms.pdf", "access": true, "image": false},
            {"id": pic, "title": "scan.png", "access": true, "image": true},
        ])
    );
    // A file of another row, or something that is no file, is refused, and the cell stays.
    assert_eq!(set(r1, json!([pdf, elsewhere])).await.0, 422);
    assert_eq!(set(r1, json!(elsewhere)).await.0, 422);
    assert_eq!(set(r1, json!(r2)).await.0, 422);
    let (_, v) = api_get(app, &w.ada, &format!("/api/tables/{t}/rows/{r1}")).await;
    assert_eq!(
        v["relations"][scan.to_string()].as_array().unwrap().len(),
        2
    );
    // Rows are found by what their file cell holds, or does not hold.
    let empty = format!(
        "/api/tables/{t}/rows?filters=%5B%7B%22col%22%3A{scan}%2C%22op%22%3A%22is_empty%22%7D%5D"
    );
    let (s, p) = api_get(app, &w.ada, &empty).await;
    assert_eq!(s, 200, "{p}");
    assert_eq!(p["last_row"], 1);
    assert_eq!(p["data"][0]["id"], json!(r2));

    // The row page lists the cell's files as chips, in the order of the cell.
    let (_, page) = get_text(app, &w.ada, &format!("/t/{t}/r/{r1}")).await;
    let at = |needle: String| {
        page.find(&needle)
            .unwrap_or_else(|| panic!("{needle}: {page}"))
    };
    assert!(at(format!("/f/{pdf}/page")) < at(format!("/f/{pic}/page")));
    let (s, v) = set(r1, Value::Null).await;
    assert_eq!(s, 200);
    assert_eq!(v["relations"][scan.to_string()], json!([]));

    // The row page lists the row's attachments.
    let (_, page) = get_text(app, &w.ada, &format!("/t/{t}/r/{r1}")).await;
    assert!(
        page.contains("terms.pdf") && page.contains("data-file-col"),
        "{page}"
    );
    w.app.stop().await;
}
