//! Unit tests of `config`.

use super::*;
use std::collections::HashMap;

fn from(vars: &[(&str, &str)]) -> Result<Config> {
    let map: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    Config::from_vars(|k| map.get(k).cloned())
}

fn error(vars: &[(&str, &str)]) -> String {
    format!("{:#}", from(vars).expect_err("a configuration error"))
}

const DB: (&str, &str) = ("DATABASE_URL", "postgres://facets_app@localhost/facets");

#[test]
fn defaults() {
    let c = from(&[DB]).unwrap();
    assert_eq!(c.database_url, "postgres://facets_app@localhost/facets");
    assert!(!c.migrate_url_set);
    assert!(!c.trust_forwarded_for);
    assert_eq!(c.bind_addr, "0.0.0.0:8080".parse().unwrap());
    assert_eq!(c.public_url, "http://localhost:8080");
    assert_eq!(c.session_ttl_days, 14);
    assert!(!c.log_json);
    assert_eq!(c.db_max_connections, 20);
    assert_eq!(c.files_dir, std::path::PathBuf::from("data/files"));
    assert_eq!(c.max_upload_bytes, 25 * 1024 * 1024);
    assert_eq!(DEFAULT_MAX_UPLOAD_BYTES, 26_214_400);
    assert!(!c.secure_cookies());
    assert_eq!(c.ws_origin(), "ws://localhost:8080");
    // A blank value is the same as none.
    let blank = from(&[
        DB,
        ("PUBLIC_URL", "  "),
        ("BIND_ADDR", ""),
        ("SESSION_TTL_DAYS", " "),
        ("LOG_FORMAT", ""),
        ("DB_MAX_CONNECTIONS", ""),
        ("FILES_DIR", ""),
        ("MAX_UPLOAD_BYTES", "\t"),
        ("MIGRATE_DATABASE_URL", ""),
        ("TRUST_FORWARDED_FOR", " "),
    ])
    .unwrap();
    assert_eq!(format!("{blank:?}"), format!("{c:?}"));
}

#[test]
fn every_value_can_be_set() {
    let c = from(&[
        DB,
        (
            "MIGRATE_DATABASE_URL",
            "postgres://facets_owner@localhost/facets",
        ),
        ("BIND_ADDR", "127.0.0.1:8095"),
        ("PUBLIC_URL", "https://Facets.Example.com/some/path"),
        ("SESSION_TTL_DAYS", "30"),
        ("LOG_FORMAT", "json"),
        ("DB_MAX_CONNECTIONS", "5"),
        ("FILES_DIR", "/var/lib/facets/files"),
        ("MAX_UPLOAD_BYTES", "1048576"),
        ("TRUST_FORWARDED_FOR", "true"),
    ])
    .unwrap();
    assert!(c.trust_forwarded_for);
    assert!(
        !from(&[DB, ("TRUST_FORWARDED_FOR", "false")])
            .unwrap()
            .trust_forwarded_for
    );
    assert_eq!(
        c.migrate_url_set
            .then_some("postgres://facets_owner@localhost/facets"),
        Some("postgres://facets_owner@localhost/facets")
    );
    assert_eq!(c.bind_addr, "127.0.0.1:8095".parse().unwrap());
    // The public URL is reduced to its origin.
    assert_eq!(c.public_url, "https://facets.example.com");
    assert_eq!(
        (
            c.session_ttl_days,
            c.log_json,
            c.db_max_connections,
            c.max_upload_bytes
        ),
        (30, true, 5, 1_048_576)
    );
    assert_eq!(
        c.files_dir,
        std::path::PathBuf::from("/var/lib/facets/files")
    );
    assert!(c.secure_cookies());
    assert_eq!(c.ws_origin(), "wss://facets.example.com");
    assert!(!from(&[DB, ("LOG_FORMAT", "text")]).unwrap().log_json);
    assert_eq!(
        from(&[DB, ("BIND_ADDR", "[::1]:9000")])
            .unwrap()
            .bind_addr
            .port(),
        9000
    );
}

#[test]
fn missing_and_invalid_values_are_named() {
    // The one required value.
    assert_eq!(error(&[]), "DATABASE_URL is not set");
    assert_eq!(error(&[("DATABASE_URL", "   ")]), "DATABASE_URL is not set");
    assert_eq!(
        error(&[("PUBLIC_URL", "https://x")]),
        "DATABASE_URL is not set"
    );
    let cases = [
        (
            ("BIND_ADDR", "localhost"),
            "BIND_ADDR is not a socket address",
        ),
        (("BIND_ADDR", "8080"), "BIND_ADDR is not a socket address"),
        (
            ("BIND_ADDR", "0.0.0.0:99999"),
            "BIND_ADDR is not a socket address",
        ),
        (
            ("SESSION_TTL_DAYS", "two weeks"),
            "SESSION_TTL_DAYS is not a number",
        ),
        (
            ("SESSION_TTL_DAYS", "1.5"),
            "SESSION_TTL_DAYS is not a number",
        ),
        (
            ("DB_MAX_CONNECTIONS", "-1"),
            "DB_MAX_CONNECTIONS is not a number",
        ),
        (
            ("DB_MAX_CONNECTIONS", "many"),
            "DB_MAX_CONNECTIONS is not a number",
        ),
        (
            ("MAX_UPLOAD_BYTES", "25MB"),
            "MAX_UPLOAD_BYTES is not a number",
        ),
        (
            ("MAX_UPLOAD_BYTES", "-5"),
            "MAX_UPLOAD_BYTES is not a number",
        ),
        (
            ("TRUST_FORWARDED_FOR", "yes"),
            "TRUST_FORWARDED_FOR must be true or false",
        ),
        (("LOG_FORMAT", "xml"), "LOG_FORMAT must be text or json"),
        (("LOG_FORMAT", "JSON"), "LOG_FORMAT must be text or json"),
        (
            ("PUBLIC_URL", "facets.example.com"),
            "PUBLIC_URL must start with http:// or https://",
        ),
        (
            ("PUBLIC_URL", "ftp://facets.example.com"),
            "PUBLIC_URL must start with http:// or https://",
        ),
        (
            ("PUBLIC_URL", "HTTPS://facets.example.com"),
            "PUBLIC_URL must start with http:// or https://",
        ),
        (("PUBLIC_URL", "https://"), "PUBLIC_URL has no host"),
        (("PUBLIC_URL", "https:///path"), "PUBLIC_URL has no host"),
    ];
    for (var, want) in cases {
        let e = error(&[DB, var]);
        assert!(e.starts_with(want), "{var:?}: {e}");
    }
}

#[test]
fn origin_is_normalized() {
    for (url, want) in [
        ("https://Facets.example.com/", "https://facets.example.com"),
        ("http://localhost:8080/x/y", "http://localhost:8080"),
        ("  https://a.example  ", "https://a.example"),
        ("https://a.example:8443", "https://a.example:8443"),
    ] {
        assert_eq!(normalize_origin(url).unwrap(), want);
    }
    assert!(normalize_origin("ftp://x").is_err());
    assert!(normalize_origin("x").is_err());
    // Other schemes have no WebSocket form.
    let mut c = from(&[DB]).unwrap();
    c.public_url = "gopher://x".into();
    assert_eq!(c.ws_origin(), "gopher://x");
}
