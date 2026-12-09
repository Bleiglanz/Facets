//! Embeds the migrations (`sql/[0-8]*.sql`) and the built static assets (`static/dist`)
//! into the binary.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// The rule for what is a migration and in which order, shared with the application.
#[allow(dead_code)]
#[path = "src/migrate_plan.rs"]
mod plan;

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=sql");
    println!("cargo:rerun-if-changed=src/migrate_plan.rs");
    println!("cargo:rerun-if-changed=static/dist");
    println!("cargo:rerun-if-changed=web/icons");

    // Icons: the inner markup of each web/icons/*.svg, looked up by name.
    let mut icons: Vec<(String, String)> = fs::read_dir(root.join("web/icons"))
        .expect("web/icons directory")
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let stem = name.strip_suffix(".svg")?.to_string();
            let svg = fs::read_to_string(e.path()).ok()?;
            let start = svg.find('>')? + 1;
            let end = svg.rfind("</svg>")?;
            Some((stem, svg[start..end].trim().to_string()))
        })
        .collect();
    icons.sort();
    let mut src =
        String::from("pub fn icon_body(name: &str) -> Option<&'static str> {\n    match name {\n");
    for (name, body) in &icons {
        writeln!(src, "        {name:?} => Some({body:?}),").unwrap();
    }
    src.push_str("        _ => None,\n    }\n}\n");
    fs::write(out.join("icons.rs"), src).unwrap();

    // Migrations: every sql/[0-8]*.sql in name order. 99_smoke.sql is a test, never a migration.
    let names: Vec<String> = fs::read_dir(root.join("sql"))
        .expect("sql/ directory")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let migrations = plan::ordered(&names);
    let mut src = String::from("pub static MIGRATIONS: &[(&str, &str)] = &[\n");
    for name in &migrations {
        let path = root.join("sql").join(name);
        writeln!(
            src,
            "    ({name:?}, include_str!({:?})),",
            path.display().to_string()
        )
        .unwrap();
    }
    src.push_str("];\n");
    fs::write(out.join("migrations.rs"), src).unwrap();

    // Static assets. The front-end build writes content-hashed files and manifest.json,
    // which maps logical entry names ("app.js") to the hashed file names.
    let dist = root.join("static/dist");
    let mut files = Vec::new();
    if dist.is_dir() {
        collect(&dist, &dist, &mut files);
    }
    files.sort();
    let mut src = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for rel in &files {
        let path = dist.join(rel);
        writeln!(
            src,
            "    ({rel:?}, include_bytes!({:?})),",
            path.display().to_string()
        )
        .unwrap();
    }
    src.push_str("];\n");
    let manifest = fs::read_to_string(dist.join("manifest.json")).unwrap_or_else(|_| "{}".into());
    writeln!(src, "pub static MANIFEST: &str = {manifest:?};").unwrap();
    fs::write(out.join("assets.rs"), src).unwrap();
}

fn collect(base: &Path, dir: &Path, files: &mut Vec<String>) {
    for entry in fs::read_dir(dir).unwrap().filter_map(|e| e.ok()) {
        let path = entry.path();
        if path.is_dir() {
            collect(base, &path, files);
        } else {
            let rel = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if rel != "manifest.json" && !rel.ends_with(".map") {
                files.push(rel);
            }
        }
    }
}
