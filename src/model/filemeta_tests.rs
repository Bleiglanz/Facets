//! Unit tests of `filemeta`.

use super::*;
use std::collections::VecDeque;
use std::pin::Pin;
use std::task::{Context, Poll};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F'];
const GIF: &[u8] = b"GIF89a\x01\0\x01\0";
const WEBP: &[u8] = b"RIFF\x24\0\0\0WEBPVP8 ";
const PDF: &[u8] = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3";
const HTML: &[u8] = b"<!DOCTYPE html><html><script>alert(1)</script>";
const SVG: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\">";
const TEXT: &[u8] = b"Just some notes.\n";

#[test]
fn the_type_is_detected_from_the_content() {
    let cases: [(&str, &[u8], Option<&str>); 20] = [
        ("PNG", PNG, Some("image/png")),
        ("JPEG", JPEG, Some("image/jpeg")),
        ("GIF 89a", GIF, Some("image/gif")),
        ("GIF 87a", b"GIF87a\x01\0", Some("image/gif")),
        ("WebP", WEBP, Some("image/webp")),
        // Everything else has no type of its own here: it will be an attachment.
        ("PDF", PDF, None),
        ("HTML", HTML, None),
        ("SVG", SVG, None),
        ("plain text", TEXT, None),
        ("empty", b"", None),
        // Signatures cut short, or nearly right.
        ("half a PNG signature", b"\x89PNG", None),
        ("PNG without the line ends", b"\x89PNG\n\n\n\n", None),
        ("two bytes of JPEG", &[0xFF, 0xD8], None),
        ("GIF of no version", b"GIF90a", None),
        ("RIFF that is audio", b"RIFF\x24\0\0\0WAVEfmt ", None),
        ("RIFF cut before the form type", b"RIFF\x24\0\0\0WEB", None),
        // A signature that is not at the start does not count.
        ("PNG after a space", b" \x89PNG\r\n\x1a\n", None),
        ("HTML that mentions GIF89a", b"<html>GIF89a", None),
        ("a byte order mark and markup", b"\xEF\xBB\xBF<svg>", None),
        ("zeros", &[0; 16], None),
    ];
    for (what, head, want) in cases {
        assert_eq!(detect(head), want, "{what}");
    }
}

#[test]
fn a_claimed_type_that_contradicts_the_content_loses() {
    let cases: [(&[u8], Option<&str>, &str); 16] = [
        // The content is an image: that is the type, whatever was claimed.
        (PNG, Some("text/html"), "image/png"),
        (PNG, Some("image/jpeg"), "image/png"),
        (JPEG, None, "image/jpeg"),
        (GIF, Some("application/pdf"), "image/gif"),
        (WEBP, Some("not a type"), "image/webp"),
        // The content is no image: a claim to be one is not believed.
        (HTML, Some("image/png"), "application/octet-stream"),
        (SVG, Some("image/jpeg"), "application/octet-stream"),
        (TEXT, Some("IMAGE/GIF"), "application/octet-stream"),
        (PDF, Some("image/webp; q=1"), "application/octet-stream"),
        // Other claims are kept as a label (they never decide how the file is served).
        (PDF, Some("application/pdf"), "application/pdf"),
        (HTML, Some("text/html; charset=utf-8"), "text/html"),
        (SVG, Some("IMAGE/SVG+XML"), "image/svg+xml"),
        (TEXT, Some(" text/plain "), "text/plain"),
        // No claim, or one that is not a media type.
        (TEXT, None, "application/octet-stream"),
        (
            TEXT,
            Some("text/plain\r\nX-Injected: 1"),
            "application/octet-stream",
        ),
        (TEXT, Some(""), "application/octet-stream"),
    ];
    for (content, claimed, want) in cases {
        assert_eq!(stored_type(detect(content), claimed), want, "{claimed:?}");
    }
    for claimed in [
        "text",
        "/plain",
        "text/",
        "text/pl ain",
        "a/b/c",
        "text/<script>",
        "tëxt/plain",
    ] {
        assert_eq!(
            stored_type(None, Some(claimed)),
            "application/octet-stream",
            "{claimed}"
        );
    }
    let long = format!("application/{}", "x".repeat(100));
    assert_eq!(stored_type(None, Some(&long)), "application/octet-stream");
    let fits = format!("application/{}", "x".repeat(88));
    assert_eq!(stored_type(None, Some(&fits)), fits);
}

#[test]
fn inline_or_attachment_by_detected_type() {
    let octet = "application/octet-stream";
    let cases: [(&str, &[u8], bool, &str, bool); 14] = [
        ("PNG", PNG, false, "image/png", true),
        ("JPEG", JPEG, false, "image/jpeg", true),
        ("GIF", GIF, false, "image/gif", true),
        ("WebP", WEBP, false, "image/webp", true),
        // The same with "?download": the type stays, the browser saves it.
        ("PNG", PNG, true, "image/png", false),
        ("JPEG", JPEG, true, "image/jpeg", false),
        ("GIF", GIF, true, "image/gif", false),
        ("WebP", WEBP, true, "image/webp", false),
        // Nothing else is ever shown in place.
        ("PDF", PDF, false, octet, false),
        ("HTML", HTML, false, octet, false),
        ("SVG", SVG, false, octet, false),
        ("plain text", TEXT, false, octet, false),
        ("empty", b"", false, octet, false),
        ("HTML", HTML, true, octet, false),
    ];
    for (what, content, download, content_type, inline) in cases {
        assert_eq!(
            served(detect(content), download),
            Served {
                content_type,
                inline
            },
            "{what} download={download}"
        );
    }
    // A type from anywhere else than detection is not trusted either.
    assert_eq!(
        served(Some("text/html"), false),
        Served {
            content_type: octet,
            inline: false
        }
    );
    assert_eq!(
        served(Some("image/svg+xml"), false),
        Served {
            content_type: octet,
            inline: false
        }
    );
}

#[test]
fn content_disposition_for_every_kind_of_name() {
    let cases = [
        (
            false,
            "report.pdf",
            "attachment; filename=\"report.pdf\"; filename*=UTF-8''report.pdf",
        ),
        (
            true,
            "photo 1.png",
            "inline; filename=\"photo 1.png\"; filename*=UTF-8''photo%201.png",
        ),
        // Non-ASCII: an ASCII fallback and the UTF-8 form.
        (
            false,
            "Bericht März.pdf",
            "attachment; filename=\"Bericht M_rz.pdf\"; filename*=UTF-8''Bericht%20M%C3%A4rz.pdf",
        ),
        (
            false,
            "日本語.txt",
            "attachment; filename=\"___.txt\"; filename*=UTF-8''%E6%97%A5%E6%9C%AC%E8%AA%9E.txt",
        ),
        (
            false,
            "😀.gif",
            "attachment; filename=\"_.gif\"; filename*=UTF-8''%F0%9F%98%80.gif",
        ),
        // Hostile: quotes, line breaks, path separators, the header's own syntax.
        (
            false,
            "a\"b.txt",
            "attachment; filename=\"a_b.txt\"; filename*=UTF-8''a%22b.txt",
        ),
        (
            false,
            "a\r\nSet-Cookie: x=1",
            "attachment; filename=\"a__Set-Cookie_ x_1\"; filename*=UTF-8''a%0D%0ASet-Cookie%3A%20x%3D1",
        ),
        (
            false,
            "../../etc/passwd",
            "attachment; filename=\".._.._etc_passwd\"; filename*=UTF-8''..%2F..%2Fetc%2Fpasswd",
        ),
        (
            false,
            "C:\\x\\y.exe",
            "attachment; filename=\"C__x_y.exe\"; filename*=UTF-8''C%3A%5Cx%5Cy.exe",
        ),
        (
            false,
            "x; filename*=UTF-8''evil.html",
            "attachment; filename=\"x_ filename__UTF-8__evil.html\"; filename*=UTF-8''x%3B%20filename%2A%3DUTF-8%27%27evil.html",
        ),
        (
            false,
            "100%.txt",
            "attachment; filename=\"100_.txt\"; filename*=UTF-8''100%25.txt",
        ),
        (false, "", "attachment; filename=\"\"; filename*=UTF-8''"),
    ];
    for (inline, name, want) in cases {
        assert_eq!(content_disposition(inline, name), want, "{name:?}");
    }
    // Very long: the name is cut at the stored length, so the header stays bounded.
    let long = "ä".repeat(5_000);
    let h = content_disposition(false, &long);
    assert_eq!(
        h,
        format!(
            "attachment; filename=\"{}\"; filename*=UTF-8''{}",
            "_".repeat(MAX_NAME),
            "%C3%A4".repeat(MAX_NAME)
        )
    );
    assert!(h.len() < 2_000);
    // Whatever the name, the value is one line of printable ASCII with exactly the two
    // quotes of the fallback.
    for name in [
        "a\"b\\c\r\nd",
        "\u{0}\u{7f}\u{85}\u{2028}",
        "tab\there",
        "\"\"\"",
        &long,
    ] {
        let h = content_disposition(true, name);
        assert!(h.bytes().all(|b| (0x20..0x7f).contains(&b)), "{h:?}");
        assert_eq!(h.matches('"').count(), 2, "{h}");
        assert!(axum::http::HeaderValue::from_str(&h).is_ok());
    }
}

#[test]
fn names_are_the_last_path_segment_without_control_characters() {
    let cases = [
        ("report.pdf", "report.pdf"),
        ("C:\\Users\\ada\\report.pdf", "report.pdf"),
        ("../../etc/passwd", "passwd"),
        ("/abs/olute/name.txt", "name.txt"),
        ("mixed\\and/both.txt", "both.txt"),
        ("  spaced.txt  ", "spaced.txt"),
        ("a\u{0}b\u{7}c\r\n.txt", "abc.txt"),
        ("Bericht März.pdf", "Bericht März.pdf"),
        ("", "file"),
        ("  \u{7}  ", "file"),
        (".", "file"),
        ("..", "file"),
        ("dir/", "file"),
        ("dir\\..", "file"),
        ("...", "..."),
        (".hidden", ".hidden"),
    ];
    for (raw, want) in cases {
        assert_eq!(clean_name(raw), want, "{raw:?}");
    }
    assert_eq!(clean_name(&"ä".repeat(500)).chars().count(), MAX_NAME);
    assert_eq!(
        clean_name(&format!("{}.pdf", "x".repeat(MAX_NAME))),
        "x".repeat(MAX_NAME)
    );
}

#[test]
fn the_storage_path_comes_from_a_hash_and_from_nothing_else() {
    let dir = Path::new("/data/files");
    assert_eq!(
        path_for(dir, &[0xAB; 32]),
        Some(PathBuf::from(format!("/data/files/ab/{}", "ab".repeat(32))))
    );
    let mut hash = [0u8; 32];
    hash[0] = 0x0f;
    hash[31] = 0xf0;
    assert_eq!(
        path_for(dir, &hash),
        Some(PathBuf::from(format!(
            "/data/files/0f/0f{}f0",
            "00".repeat(30)
        )))
    );
    // Not a hash: too short, too long, empty, or text that would be a path.
    for bad in [
        &[][..],
        &[0xAB; 31],
        &[0xAB; 33],
        &[0xAB; 20],
        &[0xAB; 64],
        b"../../../../etc/passwd",
        b"ab/../../x",
        &[b'/'; 32][..0],
    ] {
        assert_eq!(path_for(dir, bad), None, "{bad:?}");
    }
    // Bytes that spell a path are still only ever written as hex digits.
    let sneaky = *b"../../../../../../../etc/passwd\0";
    let p = path_for(dir, &sneaky).unwrap();
    assert!(p.starts_with(dir));
    assert_eq!(p.components().count(), dir.components().count() + 2);
    let name = p.file_name().unwrap().to_str().unwrap();
    assert!(name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(
        p.parent().unwrap().file_name().unwrap().to_str().unwrap(),
        &name[..2]
    );
}

#[test]
fn sizes_for_people() {
    for (n, want) in [
        (-5, "0 B"),
        (0, "0 B"),
        (1, "1 B"),
        (900, "900 B"),
        (1023, "1023 B"),
        (1024, "1 KB"),
        (1536, "2 KB"),
        (1024 * 1024 - 1, "1024 KB"),
        (1024 * 1024, "1.0 MB"),
        (5 * 1024 * 1024, "5.0 MB"),
        (1024 * 1024 * 1024, "1.0 GB"),
        (i64::MAX, "8589934592.0 GB"),
    ] {
        assert_eq!(human_size(n), want, "{n}");
    }
    assert_eq!(
        limit_message(25 * 1024 * 1024),
        "The file is larger than the limit of 25.0 MB"
    );
    assert_eq!(
        limit_message(u64::MAX),
        "The file is larger than the limit of 8589934592.0 GB"
    );
}

/// A reader that yields the given chunks and then ends or fails.
struct Fake {
    chunks: VecDeque<Vec<u8>>,
    then_fail: bool,
    asked: usize,
}

impl Fake {
    fn of(chunks: &[&[u8]]) -> Fake {
        Fake {
            chunks: chunks.iter().map(|c| c.to_vec()).collect(),
            then_fail: false,
            asked: 0,
        }
    }
    fn sized(sizes: &[usize]) -> Fake {
        Fake {
            chunks: sizes.iter().map(|n| vec![b'x'; *n]).collect(),
            then_fail: false,
            asked: 0,
        }
    }
    fn failing(mut self) -> Fake {
        self.then_fail = true;
        self
    }
}

impl Chunks for Fake {
    type Chunk = Vec<u8>;
    async fn next_chunk(&mut self) -> AppResult<Option<Vec<u8>>> {
        self.asked += 1;
        match self.chunks.pop_front() {
            Some(c) => Ok(Some(c)),
            None if self.then_fail => Err(AppError::BadRequest(
                "upload failed: connection lost".into(),
            )),
            None => Ok(None),
        }
    }
}

/// A writer that accepts `room` bytes and then fails.
struct Full {
    room: usize,
    written: usize,
}

impl AsyncWrite for Full {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        if self.written + buf.len() > self.room {
            return Poll::Ready(Err(std::io::Error::other("disk full")));
        }
        self.written += buf.len();
        Poll::Ready(Ok(buf.len()))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

#[tokio::test]
async fn an_upload_is_counted_hashed_and_copied() {
    // However the bytes are cut into chunks, the result is the same.
    for chunks in [
        &[&b"abc"[..]][..],
        &[b"a", b"b", b"c"],
        &[b"", b"ab", b"", b"c", b""],
    ] {
        let mut out = Vec::new();
        let got = receive(&mut Fake::of(chunks), &mut out, 10).await.unwrap();
        assert_eq!(
            got,
            Received {
                size: 3,
                sha256: hex::decode(ABC).unwrap(),
                head: b"abc".to_vec()
            }
        );
        assert_eq!(out, b"abc");
    }
    // The head is the first sixteen bytes, across chunk borders.
    let mut out = Vec::new();
    let got = receive(
        &mut Fake::of(&[b"0123456789", b"abcdefghij", b"KLMNOP"]),
        &mut out,
        100,
    )
    .await
    .unwrap();
    assert_eq!(got.head, b"0123456789abcdef");
    assert_eq!((got.size, out.len()), (26, 26));
    assert_eq!(
        detect(
            &receive(&mut Fake::of(&[&PNG[..3], &PNG[3..]]), &mut Vec::new(), 100)
                .await
                .unwrap()
                .head
        ),
        Some("image/png")
    );
}

#[tokio::test]
async fn the_size_limit_holds_against_any_reader() {
    // Exactly the limit is accepted, in one chunk or in several.
    for sizes in [&[100][..], &[60, 40], &[1; 100]] {
        let mut out = Vec::new();
        let got = receive(&mut Fake::sized(sizes), &mut out, 100)
            .await
            .unwrap();
        assert_eq!((got.size, out.len()), (100, 100));
    }
    // One byte more is refused with 413, and reading stops there: the rest of what the
    // reader holds is never asked for, and the chunk that went over is not written.
    let mut reader = Fake::sized(&[60, 41, 1000, 1000]);
    let mut out = Vec::new();
    let e = receive(&mut reader, &mut out, 100).await.unwrap_err();
    assert!(
        matches!(&e, AppError::TooLarge(m) if m == "The file is larger than the limit of 100 B"),
        "{e:?}"
    );
    assert_eq!(e.status(), axum::http::StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!((reader.asked, reader.chunks.len(), out.len()), (2, 2, 60));
    // A first chunk that alone is over the limit; a reader that never ends.
    let e = receive(&mut Fake::sized(&[101]), &mut Vec::new(), 100)
        .await
        .unwrap_err();
    assert!(matches!(e, AppError::TooLarge(_)));
    let mut endless = Fake::sized(&[64; 10_000]);
    assert!(matches!(
        receive(&mut endless, &mut Vec::new(), 1_000).await,
        Err(AppError::TooLarge(_))
    ));
    assert_eq!(endless.asked, 16);
    // A limit of nothing admits nothing.
    assert!(matches!(
        receive(&mut Fake::sized(&[1]), &mut Vec::new(), 0).await,
        Err(AppError::TooLarge(_))
    ));
}

#[tokio::test]
async fn failures_and_empty_uploads_are_errors() {
    // The reader fails midway: its error is the result; what was read stays unconfirmed.
    let mut out = Vec::new();
    let e = receive(&mut Fake::sized(&[10, 10]).failing(), &mut out, 100)
        .await
        .unwrap_err();
    assert!(
        matches!(&e, AppError::BadRequest(m) if m.contains("connection lost")),
        "{e:?}"
    );
    assert_eq!(out.len(), 20);
    // It fails before the first byte.
    assert!(matches!(
        receive(&mut Fake::sized(&[]).failing(), &mut Vec::new(), 100).await,
        Err(AppError::BadRequest(_))
    ));
    // Nothing at all, or only empty chunks: the file is empty.
    for chunks in [&[][..], &[&b""[..], b""]] {
        let e = receive(&mut Fake::of(chunks), &mut Vec::new(), 100)
            .await
            .unwrap_err();
        assert!(
            matches!(&e, AppError::Rule(m) if m == "The file is empty"),
            "{e:?}"
        );
    }
    // The disk fails midway.
    let mut disk = Full {
        room: 15,
        written: 0,
    };
    let e = receive(&mut Fake::sized(&[10, 10]), &mut disk, 100)
        .await
        .unwrap_err();
    assert!(matches!(e, AppError::Internal(_)));
    assert_eq!(disk.written, 10);
}
