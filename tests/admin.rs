//! Admin: only the master reaches it; create user, reset password, deactivate, groups.

mod common;

use common::*;
use uuid::Uuid;

#[tokio::test]
async fn master_manages_users_and_groups() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let master = app.master().await;

    // Only the master reaches the admin routes.
    for p in ["/admin/users", "/admin/groups"] {
        assert_eq!(get_text(&app, &ada, p).await.0, 404, "{p}");
        assert_eq!(get_text(&app, &master, p).await.0, 200, "{p}");
    }
    let r = ada
        .post(app.url("/ui/admin/users"))
        .form(&[("name", "eve"), ("password", "eve-password-1")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);

    // Create a user; they can sign in.
    let r = master
        .post(app.url("/ui/admin/users"))
        .form(&[("name", "bob"), ("password", "bob-password-1")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let html = r.text().await.unwrap();
    assert!(html.contains("Created user “bob”"), "{html}");
    let bob = app.login("bob", "bob-password-1").await;
    assert_eq!(get_text(&app, &bob, "/account").await.0, 200);

    // Duplicate names and short passwords are explained.
    let html = master
        .post(app.url("/ui/admin/users"))
        .form(&[("name", "Bob"), ("password", "bob-password-1")])
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(html.contains("already taken"), "{html}");
    let html = master
        .post(app.url("/ui/admin/users"))
        .form(&[("name", "cy"), ("password", "short")])
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(html.contains("at least 10 characters"));

    let bob_id: Uuid = app
        .as_master(
            "select object_id::text::uuid from principal where name = 'bob'",
            &[],
        )
        .await;

    // Reset the password: the old one stops working, the new one works.
    let r = master
        .post(app.url("/ui/admin/users/password"))
        .form(&[
            ("user", bob_id.to_string()),
            ("password", "bob-new-password".into()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let res = app
        .client()
        .post(app.url("/login"))
        .form(&[
            ("username", "bob"),
            ("password", "bob-password-1"),
            ("next", "/"),
        ])
        .send()
        .await
        .unwrap();
    assert_ne!(res.status(), 303);
    let bob2 = app.login("bob", "bob-new-password").await;

    // Groups: create, add and remove members.
    let r = master
        .post(app.url("/ui/admin/groups"))
        .form(&[("name", "Design")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let group: Uuid = app
        .as_master(
            "select object_id::text::uuid from principal where name = 'Design'",
            &[],
        )
        .await;
    let r = master
        .post(app.url("/ui/admin/groups/member"))
        .form(&[
            ("group", group.to_string()),
            ("member", bob_id.to_string()),
            ("add", "true".into()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let n: i64 = app
        .as_master(
            "select count(*) from membership where group_id = $1::uuid",
            &[&group.to_string()],
        )
        .await;
    assert_eq!(n, 1);
    let (_, html) = get_text(&app, &master, "/admin/users").await;
    assert!(html.contains("Design"));
    let r = master
        .post(app.url("/ui/admin/groups/member"))
        .form(&[
            ("group", group.to_string()),
            ("member", bob_id.to_string()),
            ("add", "false".into()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let n: i64 = app
        .as_master(
            "select count(*) from membership where group_id = $1::uuid",
            &[&group.to_string()],
        )
        .await;
    assert_eq!(n, 0);
    let r = ada
        .post(app.url("/ui/admin/groups/member"))
        .form(&[
            ("group", group.to_string()),
            ("member", bob_id.to_string()),
            ("add", "true".into()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);

    // Deactivate: every session ends and login is refused.
    let r = master
        .post(app.url("/ui/admin/users/deactivate"))
        .form(&[("user", bob_id.to_string())])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let r = bob.get(app.url("/account")).send().await.unwrap();
    assert_eq!(r.status(), 303);
    let r = bob2.get(app.url("/ui/tree/root")).send().await.unwrap();
    assert_eq!(r.status(), 401);
    let res = app
        .client()
        .post(app.url("/login"))
        .form(&[
            ("username", "bob"),
            ("password", "bob-new-password"),
            ("next", "/"),
        ])
        .send()
        .await
        .unwrap();
    assert_ne!(res.status(), 303);
    let (_, html) = get_text(&app, &master, "/admin/users").await;
    assert!(html.contains("Deactivated"));
    // The master cannot be deactivated.
    let r = master
        .post(app.url("/ui/admin/users/deactivate"))
        .form(&[("user", facets::auth::SYSTEM.to_string())])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    app.stop().await;
}
