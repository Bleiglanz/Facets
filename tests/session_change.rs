//! Session change (implementation3.md section 1.2): pages and answers state their
//! principal, signing in as someone else ends the old session, and the event streams and
//! WebSockets of a session close when the session is over.

mod common;

use common::*;
use futures::StreamExt;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use uuid::Uuid;

const HEADER: &str = "x-facets-principal";

/// Signs in (sending `with`, a cookie the browser already holds) and returns the new
/// session cookie.
async fn sign_in(app: &TestApp, name: &str, password: &str, with: Option<&str>) -> String {
    let c = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let mut req = c
        .post(app.url("/login"))
        .header("origin", app.url(""))
        .form(&[("username", name), ("password", password), ("next", "/")]);
    if let Some(cookie) = with {
        req = req.header("cookie", cookie);
    }
    let r = req.send().await.unwrap();
    assert_eq!(r.status(), 303, "login as {name}");
    let set = r.headers()["set-cookie"].to_str().unwrap();
    set.split(';').next().unwrap().to_string()
}

fn bare() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

async fn get(app: &TestApp, cookie: &str, path: &str) -> reqwest::Response {
    bare()
        .get(app.url(path))
        .header("cookie", cookie)
        .send()
        .await
        .unwrap()
}

async fn post(app: &TestApp, cookie: &str, path: &str, form: &[(&str, &str)]) -> reqwest::Response {
    bare()
        .post(app.url(path))
        .header("cookie", cookie)
        .header("origin", app.url(""))
        .form(form)
        .send()
        .await
        .unwrap()
}

fn stated(res: &reqwest::Response) -> Option<String> {
    res.headers()
        .get(HEADER)
        .map(|v| v.to_str().unwrap().to_string())
}

/// An open event stream and an open collaboration socket of one session.
struct Connections {
    stream: tokio::task::JoinHandle<bool>,
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

const WAIT: Duration = Duration::from_secs(3);

impl Connections {
    async fn open(app: &TestApp, cookie: &str, me: Uuid, doc: Uuid, column: i32) -> Connections {
        let res = get(app, cookie, &format!("/events?scope={me}")).await;
        assert_eq!(res.status(), 200);
        // True when the server ended the stream within the wait.
        let stream = tokio::spawn(async move {
            let mut res = res;
            tokio::time::timeout(WAIT, async { while let Ok(Some(_)) = res.chunk().await {} })
                .await
                .is_ok()
        });
        let url = app
            .url(&format!("/ws/rt/{doc}/{column}"))
            .replace("http://", "ws://");
        let mut req = url.into_client_request().unwrap();
        req.headers_mut().insert("cookie", cookie.parse().unwrap());
        req.headers_mut()
            .insert("origin", app.url("").parse().unwrap());
        let (socket, _) = connect_async(req).await.expect("socket");
        Connections { stream, socket }
    }

    /// (the stream ended, the close code of the socket if it was closed) within the wait.
    async fn outcome(mut self) -> (bool, Option<u16>) {
        let closed = tokio::time::timeout(WAIT, async {
            loop {
                match self.socket.next().await {
                    Some(Ok(WsMessage::Close(frame))) => {
                        break frame.map(|f| u16::from(f.code)).unwrap_or(1005);
                    }
                    Some(Ok(_)) => continue,
                    None | Some(Err(_)) => break 1006,
                }
            }
        })
        .await
        .ok();
        (self.stream.await.unwrap(), closed)
    }
}

async fn welcome(app: &TestApp) -> (Uuid, i32) {
    let doc: Uuid = app
        .as_master(
            "select d.object_id from document d join object o on o.id = d.object_id
             where o.deleted_at is null order by o.created_at limit 1",
            &[],
        )
        .await;
    let col: i32 = app
        .as_master(
            "select c.id from column_def c join facet_def f on f.id = c.facet_id
             where f.name = 'document' and c.pg_name = 'body'",
            &[],
        )
        .await;
    (doc, col)
}

/// The session is over: both connections were closed, the socket with "session over".
const OVER: (bool, Option<u16>) = (true, Some(4401));
/// The session lives: both connections stayed open.
const OPEN: (bool, Option<u16>) = (false, None);

#[tokio::test]
async fn pages_state_their_principal_and_every_answer_carries_it() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let ada = sign_in(&app, "ada", "ada-password-1", None).await;
    let bob = sign_in(&app, "bob", "bob-password-1", None).await;

    // A full page says in its head whom it was made for.
    for (cookie, id) in [(&ada, ada_id), (&bob, bob_id)] {
        let res = get(&app, cookie, "/account").await;
        assert_eq!(res.status(), 200);
        assert_eq!(stated(&res), Some(id.to_string()));
        let html = res.text().await.unwrap();
        let meta = format!(r#"<meta name="facets-principal" content="{id}">"#);
        assert!(html.contains(&meta), "no {meta}");
        let head = html.split("</head>").next().unwrap();
        assert!(head.contains(&meta), "the meta element is not in the head");
    }

    // Fragments, JSON answers and the event stream carry it in a header; so do errors.
    for path in [
        "/ui/unread".to_string(),
        "/ui/palette?q=".to_string(),
        "/ui/dm".to_string(),
        "/ui/inbox".to_string(),
        format!("/events?scope={ada_id}"),
        format!("/d/{}", Uuid::new_v4()),
        "/api/tables/00000000-0000-0000-0000-000000000000/rows".to_string(),
    ] {
        let res = get(&app, &ada, &path).await;
        assert_eq!(stated(&res), Some(ada_id.to_string()), "{path}");
    }
    let res = bare()
        .get(app.url("/ui/unread"))
        .header("cookie", &bob)
        .header("hx-request", "true")
        .send()
        .await
        .unwrap();
    assert_eq!(stated(&res), Some(bob_id.to_string()));

    // Without a session there is no principal to state: 401, and the login page has no meta.
    for path in [
        "/ui/unread",
        "/ui/palette?q=",
        "/events?scope=x",
        "/api/tables/x/rows",
    ] {
        let res = bare().get(app.url(path)).send().await.unwrap();
        assert_eq!(res.status(), 401, "{path}");
        assert_eq!(stated(&res), None, "{path}");
    }
    let res = bare().get(app.url("/login")).send().await.unwrap();
    assert_eq!(stated(&res), None);
    assert!(!res.text().await.unwrap().contains("facets-principal"));
    app.stop().await;
}

#[tokio::test]
async fn signing_in_as_someone_else_ends_the_old_session() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let (doc, col) = welcome(&app).await;

    let ada = sign_in(&app, "ada", "ada-password-1", None).await;
    let other_ada = sign_in(&app, "ada", "ada-password-1", None).await;
    let open = Connections::open(&app, &ada, ada_id, doc, col).await;
    let untouched = Connections::open(&app, &other_ada, ada_id, doc, col).await;

    // The browser still holds Ada's cookie when Bob signs in.
    let bob = sign_in(&app, "bob", "bob-password-1", Some(&ada)).await;
    assert_ne!(bob, ada);
    assert_eq!(
        stated(&get(&app, &bob, "/ui/unread").await),
        Some(bob_id.to_string())
    );
    // Ada's session from that browser is gone, and its connections with it.
    assert_eq!(get(&app, &ada, "/ui/unread").await.status(), 401);
    assert_eq!(open.outcome().await, OVER);
    // Her session in another browser is not touched.
    assert_eq!(get(&app, &other_ada, "/ui/unread").await.status(), 200);
    assert_eq!(untouched.outcome().await, OPEN);

    // Signing in again as the same person keeps the session of the other tab.
    let again = sign_in(&app, "bob", "bob-password-1", Some(&bob)).await;
    assert_eq!(get(&app, &bob, "/ui/unread").await.status(), 200);
    assert_eq!(get(&app, &again, "/ui/unread").await.status(), 200);

    // A cookie that names no session, or a failed login, ends nothing.
    sign_in(&app, "ada", "ada-password-1", Some("facets_sid=nonsense")).await;
    let res = bare()
        .post(app.url("/login"))
        .header("origin", app.url(""))
        .header("cookie", &bob)
        .form(&[
            ("username", "ada"),
            ("password", "wrong-password"),
            ("next", "/"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401);
    assert_eq!(get(&app, &bob, "/ui/unread").await.status(), 200);
    app.stop().await;
}

#[tokio::test]
async fn connections_close_when_their_session_is_over() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let master = app.master().await;
    let (doc, col) = welcome(&app).await;
    let bob = sign_in(&app, "bob", "bob-password-1", None).await;

    // Signing out.
    let ada = sign_in(&app, "ada", "ada-password-1", None).await;
    let hers = Connections::open(&app, &ada, ada_id, doc, col).await;
    let his = Connections::open(&app, &bob, bob_id, doc, col).await;
    assert_eq!(post(&app, &ada, "/logout", &[]).await.status(), 303);
    assert_eq!(hers.outcome().await, OVER, "logout");
    assert_eq!(his.outcome().await, OPEN, "someone else's logout");

    // Changing the password ends the other sessions of the person, not this one.
    let here = sign_in(&app, "ada", "ada-password-1", None).await;
    let there = sign_in(&app, "ada", "ada-password-1", None).await;
    let kept = Connections::open(&app, &here, ada_id, doc, col).await;
    let ended = Connections::open(&app, &there, ada_id, doc, col).await;
    let res = post(
        &app,
        &here,
        "/account/password",
        &[
            ("current", "ada-password-1"),
            ("new", "ada-password-2"),
            ("confirm", "ada-password-2"),
        ],
    )
    .await;
    assert_eq!(res.status(), 200);
    assert_eq!(
        ended.outcome().await,
        OVER,
        "password change, other session"
    );
    assert_eq!(kept.outcome().await, OPEN, "password change, this session");
    assert_eq!(get(&app, &there, "/ui/unread").await.status(), 401);

    // A wrong current password changes nothing and ends nothing.
    let there = sign_in(&app, "ada", "ada-password-2", None).await;
    let stays = Connections::open(&app, &there, ada_id, doc, col).await;
    let res = post(
        &app,
        &here,
        "/account/password",
        &[
            ("current", "not-the-password"),
            ("new", "ada-password-3"),
            ("confirm", "ada-password-3"),
        ],
    )
    .await;
    assert_eq!(res.status(), 200);
    assert_eq!(stays.outcome().await, OPEN, "refused password change");

    // Expiry: the sweep ends what belongs to expired sessions.
    let expiring = Connections::open(&app, &there, ada_id, doc, col).await;
    let living = Connections::open(&app, &here, ada_id, doc, col).await;
    let mut owner = app.owner().await;
    sqlx::query(
        "update session set expires_at = now() - interval '1 second' where token_hash = $1",
    )
    .bind(facets::auth::session::token_hash(
        there.trim_start_matches("facets_sid="),
    ))
    .execute(&mut owner)
    .await
    .unwrap();
    assert_eq!(app.state.end_expired_sessions().await.unwrap(), 1);
    assert_eq!(expiring.outcome().await, OVER, "expiry");
    assert_eq!(living.outcome().await, OPEN, "expiry of another session");

    // Deactivation ends every session of the person.
    let also = sign_in(&app, "ada", "ada-password-2", None).await;
    let one = Connections::open(&app, &here, ada_id, doc, col).await;
    let two = Connections::open(&app, &also, ada_id, doc, col).await;
    let his = Connections::open(&app, &bob, bob_id, doc, col).await;
    let res = master
        .post(app.url("/ui/admin/users/deactivate"))
        .form(&[("user", ada_id.to_string())])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(one.outcome().await, OVER, "deactivation");
    assert_eq!(two.outcome().await, OVER, "deactivation, second session");
    assert_eq!(his.outcome().await, OPEN, "someone else's deactivation");
    assert_eq!(get(&app, &here, "/ui/unread").await.status(), 401);
    app.stop().await;
}
