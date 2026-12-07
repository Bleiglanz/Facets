//! Phase 1: migrations, the smoke test and the health check.
mod common;

use common::{TestApp, drop_db, fresh_db};

#[tokio::test]
async fn migrations_apply_and_smoke_test_passes() {
    let db = fresh_db().await;
    // A second run applies nothing.
    let again = facets::migrate::run(&db.owner_url).await.unwrap();
    assert!(again.is_empty(), "migrations re-applied: {again:?}");

    let out = std::process::Command::new("psql")
        .args(["-X", "-v", "ON_ERROR_STOP=1", "-q", "-t", "-A", "-f"])
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/sql/99_smoke.sql"))
        .arg(&db.owner_url)
        .output()
        .expect("psql");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("all checks passed"),
        "smoke test failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    drop_db(&db.name).await;
}

#[tokio::test]
async fn health_check_answers() {
    let app = TestApp::start().await;
    let res = reqwest::get(app.url("/healthz")).await.unwrap();
    assert_eq!(res.status(), 200);
    app.stop().await;
}

#[tokio::test]
async fn pending_migrations_are_detected() {
    let db = fresh_db().await;
    let pool = facets::db::connect(&db.app_url, 2).await.unwrap();
    assert!(facets::migrate::pending(&pool).await.unwrap().is_empty());
    pool.close().await;
    drop_db(&db.name).await;
}
