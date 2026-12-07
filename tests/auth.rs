//! Section 14: login, sessions, unauthenticated access, CSRF, security headers.
mod common;

use common::{TestApp, location};
use sqlx::Executor;

#[tokio::test]
async fn login_succeeds_and_fails_with_one_message() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;

    // Wrong password and unknown user give the same answer.
    let c = app.client();
    let wrong = c
        .post(app.url("/login"))
        .form(&[("username", "ada"), ("password", "nope"), ("next", "/")])
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), 401);
    let wrong_body = wrong.text().await.unwrap();
    let unknown = c
        .post(app.url("/login"))
        .form(&[("username", "nobody"), ("password", "nope"), ("next", "/")])
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), 401);
    let unknown_body = unknown.text().await.unwrap();
    assert!(wrong_body.contains("Incorrect username or password."));
    assert!(unknown_body.contains("Incorrect username or password."));

    // Correct password: a session cookie and a redirect to the next page.
    let res = c
        .post(app.url("/login"))
        .form(&[
            ("username", "ada"),
            ("password", "ada-password-1"),
            ("next", "/account"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 303);
    assert_eq!(location(&res), "/account");
    let cookie = res
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(cookie.starts_with("facets_sid="), "{cookie}");
    assert!(
        cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax") && cookie.contains("Path=/")
    );
    assert!(!cookie.contains("Secure"), "plain http must not set Secure");
    let page = c.get(app.url("/account")).send().await.unwrap();
    assert_eq!(page.status(), 200);
    assert!(page.text().await.unwrap().contains("Change password"));

    // Only local paths are followed after login.
    let c2 = app.client();
    let res = c2
        .post(app.url("/login"))
        .form(&[
            ("username", "ada"),
            ("password", "ada-password-1"),
            ("next", "//evil.example"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(location(&res), "/");
    app.stop().await;
}

#[tokio::test]
async fn login_is_rate_limited() {
    let app = TestApp::start().await;
    app.create_user("bob", "bob-password-1").await;
    let c = app.client();
    for _ in 0..5 {
        let r = c
            .post(app.url("/login"))
            .form(&[("username", "bob"), ("password", "wrong"), ("next", "/")])
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401);
    }
    // Even the right password is refused until the window passes.
    let r = c
        .post(app.url("/login"))
        .form(&[
            ("username", "bob"),
            ("password", "bob-password-1"),
            ("next", "/"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 429);
    assert!(r.text().await.unwrap().contains("Too many failed attempts"));
    app.stop().await;
}

#[tokio::test]
async fn logout_ends_the_session_and_expired_sessions_redirect() {
    let app = TestApp::start().await;
    app.create_user("carol", "carol-password-1").await;
    let c = app.login("carol", "carol-password-1").await;
    assert_eq!(
        c.get(app.url("/account")).send().await.unwrap().status(),
        200
    );
    let r = c.post(app.url("/logout")).send().await.unwrap();
    assert_eq!(r.status(), 303);
    assert_eq!(location(&r), "/login");
    let r = c.get(app.url("/account")).send().await.unwrap();
    assert_eq!(r.status(), 303);
    assert!(location(&r).starts_with("/login"));

    // Expired session.
    let c = app.login("carol", "carol-password-1").await;
    let mut owner = app.owner().await;
    owner
        .execute("update session set expires_at = now() - interval '1 second'")
        .await
        .unwrap();
    let r = c.get(app.url("/account")).send().await.unwrap();
    assert_eq!(r.status(), 303);
    assert_eq!(location(&r), "/login?next=/account");
    app.stop().await;
}

#[tokio::test]
async fn unauthenticated_requests_are_refused() {
    let app = TestApp::start().await;
    let c = app.client();
    let id = uuid::Uuid::new_v4();
    for page in [
        "/",
        "/account",
        "/trash",
        &format!("/d/{id}"),
        &format!("/s/{id}"),
    ] {
        let r = c.get(app.url(page)).send().await.unwrap();
        assert_eq!(r.status(), 303, "{page}");
        assert!(location(&r).starts_with("/login"), "{page}");
    }
    for api in [
        "/ui/tree/root".to_string(),
        format!("/ui/activity/{id}"),
        format!("/api/tables/{id}/schema"),
        format!("/api/tables/{id}/rows"),
        format!("/events?scope={id}"),
    ] {
        let r = c.get(app.url(&api)).send().await.unwrap();
        assert_eq!(r.status(), 401, "{api}");
    }
    // The login page and health check are public.
    assert_eq!(c.get(app.url("/login")).send().await.unwrap().status(), 200);
    assert_eq!(
        c.get(app.url("/healthz")).send().await.unwrap().status(),
        200
    );
    app.stop().await;
}

#[tokio::test]
async fn foreign_origin_is_refused() {
    let app = TestApp::start().await;
    app.create_user("dan", "dan-password-1").await;
    let c = app.login("dan", "dan-password-1").await;
    let r = c
        .post(app.url("/logout"))
        .header("origin", "http://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    // Still signed in.
    assert_eq!(
        c.get(app.url("/account")).send().await.unwrap().status(),
        200
    );
    // No Origin and no Referer at all is refused too.
    let bare = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let r = bare
        .post(app.url("/login"))
        .form(&[("username", "dan"), ("password", "dan-password-1")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    app.stop().await;
}

#[tokio::test]
async fn security_headers_are_present() {
    let app = TestApp::start().await;
    for path in ["/login", "/healthz", "/nope"] {
        let r = app.client().get(app.url(path)).send().await.unwrap();
        let h = r.headers();
        let csp = h.get("content-security-policy").unwrap().to_str().unwrap();
        for part in [
            "default-src 'self'",
            "script-src 'self'",
            "style-src 'self' 'unsafe-inline'",
            "img-src 'self' data:",
            "frame-ancestors 'none'",
            "base-uri 'self'",
            "form-action 'self'",
        ] {
            assert!(csp.contains(part), "{path}: {csp}");
        }
        assert!(
            csp.contains("connect-src 'self' ws://127.0.0.1:"),
            "{csp}"
        );
        assert_eq!(h.get("x-content-type-options").unwrap(), "nosniff");
        assert_eq!(h.get("referrer-policy").unwrap(), "same-origin");
    }
    app.stop().await;
}

#[tokio::test]
async fn password_change_ends_other_sessions() {
    let app = TestApp::start().await;
    app.create_user("erin", "erin-password-1").await;
    let a = app.login("erin", "erin-password-1").await;
    let b = app.login("erin", "erin-password-1").await;
    let r = a
        .post(app.url("/account/password"))
        .form(&[
            ("current", "erin-password-1"),
            ("new", "erin-password-2"),
            ("confirm", "erin-password-2"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert!(r.text().await.unwrap().contains("Password changed"));
    assert_eq!(
        a.get(app.url("/account")).send().await.unwrap().status(),
        200
    );
    assert_eq!(
        b.get(app.url("/account")).send().await.unwrap().status(),
        303
    );
    app.login("erin", "erin-password-2").await;

    // A wrong current password changes nothing.
    let r = a
        .post(app.url("/account/password"))
        .form(&[
            ("current", "nope"),
            ("new", "erin-password-3"),
            ("confirm", "erin-password-3"),
        ])
        .send()
        .await
        .unwrap();
    assert!(
        r.text()
            .await
            .unwrap()
            .contains("current password is not correct")
    );
    app.login("erin", "erin-password-2").await;
    app.stop().await;
}

#[tokio::test]
async fn master_can_log_in_after_set_password() {
    let app = TestApp::start().await;
    // Before set-password nobody can log in as the master.
    let c = app.client();
    let r = c
        .post(app.url("/login"))
        .form(&[("username", "system"), ("password", common::MASTER_PW)])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    let m = app.master().await;
    assert_eq!(
        m.get(app.url("/account")).send().await.unwrap().status(),
        200
    );
    app.stop().await;
}
