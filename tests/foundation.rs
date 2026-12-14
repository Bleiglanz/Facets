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

/// Schema v2 (implementation4.md, step 0): the database has one rights function and one
/// creation path, and the application calls neither of the functions that are gone, nor
/// the internal creation function (it is revoked from the application role).
#[test]
fn the_application_calls_none_of_the_functions_that_are_gone() {
    fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs" || e == "ts") {
                out.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    sources(&root.join("src"), &mut files);
    sources(&root.join("web"), &mut files);
    assert!(files.len() > 50, "the sources were found");
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for gone in ["may_admin", "object_insert_plain", "object_create("] {
            assert!(!text.contains(gone), "{} mentions {gone}", file.display());
        }
    }
}

#[tokio::test]
async fn the_application_role_cannot_create_objects_directly() {
    let db = fresh_db().await;
    let pool = facets::db::connect(&db.app_url, 2).await.unwrap();
    let mut tx = facets::db::begin_as(&pool, facets::auth::SYSTEM)
        .await
        .unwrap();
    let err = sqlx::query("select object_create(facet('document'), null, null, 0)")
        .execute(&mut *tx)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("permission denied"),
        "the creation function is internal: {err}"
    );
    drop(tx);
    // The partitions of the months ahead are made by the application itself, as the
    // master; without a principal the function refuses.
    let refused = sqlx::query("select partitions_ensure(3)")
        .execute(&pool)
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("permission denied"),
        "{refused}"
    );
    let mut tx = facets::db::begin_as(&pool, facets::auth::SYSTEM)
        .await
        .unwrap();
    sqlx::query("select partitions_ensure(3)")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    pool.close().await;
    drop_db(&db.name).await;
}
