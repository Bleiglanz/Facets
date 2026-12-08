//! What keeps requests from stalling (implementation2.md section 1): the cap on event
//! streams per session and the safety nets (lock timeout, idle-transaction timeout, pool
//! acquire timeout answered with 503).

mod common;

use common::*;
use futures::StreamExt;
use std::time::{Duration, Instant};

/// Reads the stream until it ends or `wait` passes; returns the text and whether it ended.
async fn read_for(res: reqwest::Response, wait: Duration) -> (String, bool) {
    let mut stream = res.bytes_stream();
    let mut got = String::new();
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        match tokio::time::timeout_at(deadline, stream.next()).await {
            Ok(Some(Ok(chunk))) => got.push_str(&String::from_utf8_lossy(&chunk)),
            Ok(Some(Err(_))) | Ok(None) => return (got, true),
            Err(_) => return (got, false),
        }
    }
}

#[tokio::test]
async fn a_session_keeps_only_its_newest_event_streams() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let master = app.master().await;
    let ada = app.login("ada", "ada-password-1").await;
    let home = home(&app).await;
    let url = app.url(&format!("/events?scope={home}"));

    // Ada has a stream of her own; it must survive what the master's session does.
    let adas = ada.get(&url).send().await.unwrap();
    assert_eq!(adas.status(), 200);

    let max = facets::live::MAX_STREAMS_PER_SESSION;
    let mut streams = Vec::new();
    for _ in 0..max {
        let res = master.get(&url).send().await.unwrap();
        assert_eq!(res.status(), 200);
        streams.push(res);
    }
    // One more: the oldest is told that it was replaced, and ends.
    let newest = master.get(&url).send().await.unwrap();
    assert_eq!(newest.status(), 200);
    let oldest = streams.remove(0);
    let started = Instant::now();
    let (text, ended) = read_for(oldest, Duration::from_secs(3)).await;
    assert!(ended, "the displaced stream stayed open: {text}");
    assert!(text.contains("event: replaced"), "{text}");
    assert!(started.elapsed() < Duration::from_secs(1));

    // The others stay open and still deliver events.
    let r = master
        .post(app.url("/ui/nodes"))
        .form(&[
            ("container", home.to_string()),
            ("facet", "document".to_string()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    for res in streams.into_iter().chain([newest, adas]) {
        let (text, ended) = read_for(res, Duration::from_millis(1500)).await;
        assert!(!ended, "a stream within the cap was closed: {text}");
        assert!(
            text.contains(&format!("\"container\":\"{home}\"")),
            "{text}"
        );
    }
    app.stop().await;
}

#[tokio::test]
async fn the_application_role_has_the_safety_net_timeouts() {
    let app = TestApp::start().await;
    let mut conn = app.pool.acquire().await.unwrap();
    let idle: String = sqlx::query_scalar("show idle_in_transaction_session_timeout")
        .fetch_one(&mut *conn)
        .await
        .unwrap();
    let lock: String = sqlx::query_scalar("show lock_timeout")
        .fetch_one(&mut *conn)
        .await
        .unwrap();
    assert_eq!((idle.as_str(), lock.as_str()), ("15s", "5s"));
    drop(conn);
    app.stop().await;
}

#[tokio::test]
async fn a_lock_that_is_not_released_answers_503_instead_of_hanging() {
    let app = TestApp::start().await;
    let master = app.master().await;
    let home = home(&app).await;
    let table = create_node(&app, &master, home, "datatable").await;
    let pg_table: String = app
        .as_master(
            "select f.pg_table from datatable d join facet_def f on f.id = d.row_facet
             where d.object_id = $1::uuid",
            &[&table.to_string()],
        )
        .await;

    // Someone holds the table exclusively and does not let go.
    let mut owner = app.owner().await;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "begin; lock table {pg_table} in access exclusive mode"
    )))
    .execute(&mut owner)
    .await
    .unwrap();

    let started = Instant::now();
    let res = master
        .get(app.url(&format!("/api/tables/{table}/rows")))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 503);
    let waited = started.elapsed();
    assert!(
        waited > Duration::from_secs(4) && waited < Duration::from_secs(8),
        "waited {waited:?}"
    );
    assert!(res.text().await.unwrap().to_lowercase().contains("busy"));
    // Requests that do not need the lock are not held up meanwhile.
    let started = Instant::now();
    assert_eq!(
        master
            .get(app.url("/healthz"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert!(started.elapsed() < Duration::from_secs(1));

    sqlx::raw_sql("rollback").execute(&mut owner).await.unwrap();
    let (status, _) = api_get(&app, &master, &format!("/api/tables/{table}/rows")).await;
    assert_eq!(status, 200);
    app.stop().await;
}

#[tokio::test]
async fn an_exhausted_pool_answers_503_instead_of_hanging() {
    let app = TestApp::start().await;
    let master = app.master().await;
    // Take every connection the pool can give.
    let mut held = Vec::new();
    while let Ok(Ok(conn)) =
        tokio::time::timeout(Duration::from_millis(500), app.pool.acquire()).await
    {
        held.push(conn);
    }
    assert!(!held.is_empty());

    let started = Instant::now();
    let res = master.get(app.url("/healthz")).send().await.unwrap();
    assert_eq!(res.status(), 503);
    let waited = started.elapsed();
    assert!(
        waited > Duration::from_secs(4) && waited < Duration::from_secs(8),
        "waited {waited:?}"
    );

    held.clear();
    let res = master.get(app.url("/healthz")).send().await.unwrap();
    assert_eq!(res.status(), 200);
    app.stop().await;
}
