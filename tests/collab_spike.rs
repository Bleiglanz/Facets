//! The collaboration spike: the browser binding (Tiptap + y-tiptap, real editor schema) and
//! yrs on the server must agree on the document format, in both directions.
//! Needs Node and the npm packages (`npm ci`).

use facets::collab::doc;
use std::path::PathBuf;
use std::process::Command;

fn node(args: &[&str]) -> String {
    let out = Command::new("node")
        .arg("web/spike/run.mjs")
        .args(args)
        .output()
        .expect("node must be installed");
    assert!(
        out.status.success(),
        "node {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn tmp(name: &str) -> PathBuf {
    let dir = PathBuf::from("target/spike");
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(format!("{}-{name}", std::process::id()))
}

#[test]
fn a_document_written_by_the_editor_binding_is_read_by_yrs() {
    let file = tmp("editor.bin");
    node(&["write", file.to_str().unwrap()]);
    let bytes = std::fs::read(&file).unwrap();
    let d = doc::load(&bytes).expect("yrs decodes the browser's update");
    assert_eq!(
        doc::projection(&d),
        [
            "Roadmap",
            "Plain, bold and a link",
            "- First item",
            "- Second item",
            "- Numbered",
            "- Done task",
            "Quoted",
            "let x = 1;",
            "Line one line two",
        ]
        .join("\n")
    );
    // Re-encoding on the server keeps the document readable for the editor.
    std::fs::write(&file, doc::encode(&d)).unwrap();
    let json = node(&["read", file.to_str().unwrap()]);
    assert!(json.contains("\"type\":\"taskItem\"") && json.contains("\"checked\":true"));
    let _ = std::fs::remove_file(file);
}

#[test]
fn server_built_initial_content_opens_in_the_editor() {
    let d = yrs::Doc::new();
    doc::fill_from_text(
        &d,
        "This is the first document. It starts in the draft state.\n\nSecond paragraph",
    );
    let file = tmp("server.bin");
    std::fs::write(&file, doc::encode(&d)).unwrap();
    let json: serde_json::Value =
        serde_json::from_str(&node(&["read", file.to_str().unwrap()])).unwrap();
    let content = json["content"].as_array().unwrap();
    assert_eq!(content.len(), 3);
    assert!(content.iter().all(|n| n["type"] == "paragraph"));
    assert_eq!(
        content[0]["content"][0]["text"],
        "This is the first document. It starts in the draft state."
    );
    assert!(content[1].get("content").is_none());
    assert_eq!(content[2]["content"][0]["text"], "Second paragraph");
    let _ = std::fs::remove_file(file);
}
