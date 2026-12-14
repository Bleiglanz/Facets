//! Unit tests of `rules`.

use super::*;
use std::collections::HashSet;
use time::macros::datetime;

#[test]
fn a_token_is_43_characters_of_base64url() {
    let cases = [
        ([0u8; 32], "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        ([0xff; 32], "__________________________________________8"),
        ([0xfb; 32], "-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_s"),
    ];
    for (bytes, want) in cases {
        let t = token_from(bytes);
        assert_eq!(t, want);
        assert_eq!(t.len(), 43);
        // Safe in a cookie and a URL: no padding, no "+" or "/".
        assert!(
            t.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        );
        assert_eq!(URL_SAFE_NO_PAD.decode(&t).unwrap(), bytes);
    }
    // Different bytes, different tokens.
    let mut seen = HashSet::new();
    for i in 0..=255u8 {
        let mut b = [0u8; 32];
        b[31] = i;
        assert!(seen.insert(token_from(b)));
    }
    // The tokens the server makes have that form and do not repeat.
    let (a, b) = (
        crate::auth::session::new_token(),
        crate::auth::session::new_token(),
    );
    assert_eq!((a.len(), b.len()), (43, 43));
    assert_ne!(a, b);
}

#[test]
fn only_the_hash_of_a_token_is_stored() {
    let hash = token_hash("abc");
    assert_eq!(
        hex::encode(&hash),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(hash.len(), 32);
    // The same token, the same hash; any other token, another.
    let t = token_from([7; 32]);
    assert_eq!(token_hash(&t), token_hash(&t.clone()));
    assert_ne!(token_hash(&t), token_hash(&token_from([8; 32])));
    assert_ne!(token_hash(&t), token_hash(&t.to_lowercase()));
    assert_ne!(token_hash(&t), token_hash(&format!("{t} ")));
    assert_ne!(token_hash(""), token_hash(" "));
    // The hash is not the token in another dress.
    assert!(!hex::encode(token_hash(&t)).contains(&t));
}

#[test]
fn the_cookie_for_http_and_https() {
    let token = token_from([1; 32]);
    let plain = session_cookie(token.clone(), false, 14).to_string();
    assert_eq!(
        plain,
        format!("facets_sid={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age=1209600")
    );
    let secure = session_cookie(token.clone(), true, 14).to_string();
    assert_eq!(
        secure,
        format!("facets_sid={token}; HttpOnly; SameSite=Lax; Secure; Path=/; Max-Age=1209600")
    );
    assert!(
        session_cookie(token.clone(), true, 1)
            .to_string()
            .ends_with("Max-Age=86400")
    );
    // Removing it: the same attributes, an empty value, and a date in the past.
    for (secure, flag) in [(false, ""), (true, " Secure;")] {
        let gone = removal_cookie(secure).to_string();
        assert!(
            gone.starts_with(&format!(
                "facets_sid=; HttpOnly; SameSite=Lax;{flag} Path=/; Max-Age=0; Expires="
            )),
            "{gone}"
        );
    }
    // The decision follows the public URL.
    let cfg = |url: &str| {
        crate::config::Config::from_vars(|k| match k {
            "DATABASE_URL" => Some("postgres://x".to_string()),
            "PUBLIC_URL" => Some(url.to_string()),
            _ => None,
        })
        .unwrap()
    };
    assert!(cfg("https://facets.example.com").secure_cookies());
    assert!(!cfg("http://localhost:8080").secure_cookies());
}

#[test]
fn the_expiry_slides_at_most_once_a_minute() {
    let now = datetime!(2026-03-01 12:00:00 UTC);
    assert_eq!(expires_at(now, 14), datetime!(2026-03-15 12:00:00 UTC));
    assert_eq!(expires_at(now, 1), datetime!(2026-03-02 12:00:00 UTC));
    assert_eq!(expires_at(now, 0), now);
    assert_eq!(expires_at(now, -3), now);
    assert!(expires_at(now, i64::MAX) > now);
    assert_eq!(REFRESH_EVERY, Duration::minutes(1));
    assert_eq!(refresh_before(now), datetime!(2026-03-01 11:59:00 UTC));

    let refresh = [
        // (last seen, due)
        (datetime!(2026-03-01 12:00:00 UTC), false),
        (datetime!(2026-03-01 11:59:30 UTC), false),
        (datetime!(2026-03-01 11:59:00 UTC), false),
        (datetime!(2026-03-01 11:58:59.999 UTC), true),
        (datetime!(2026-03-01 11:00:00 UTC), true),
        (datetime!(2026-02-20 12:00:00 UTC), true),
        // Last seen in the future (the clock was set back): not yet.
        (datetime!(2026-03-01 12:05:00 UTC), false),
        // Another offset is the same instant.
        (datetime!(2026-03-01 13:59:30 +2), false),
        (datetime!(2026-03-01 13:58:00 +2), true),
    ];
    for (last_seen, due) in refresh {
        assert_eq!(refresh_due(last_seen, now), due, "{last_seen}");
    }

    let expired = [
        (datetime!(2026-03-15 12:00:00 UTC), false),
        (datetime!(2026-03-01 12:00:00.001 UTC), false),
        // From the instant of expiry on.
        (datetime!(2026-03-01 12:00:00 UTC), true),
        (datetime!(2026-03-01 11:59:59 UTC), true),
        (datetime!(2020-01-01 00:00:00 UTC), true),
        (datetime!(2026-03-01 14:00:00 +2), true),
        (datetime!(2026-03-01 14:00:01 +2), false),
    ];
    for (expires, over) in expired {
        assert_eq!(is_expired(expires, now), over, "{expires}");
    }

    // A session in use never runs out; one left alone for its lifetime does.
    let ttl = 14;
    let mut t = now;
    let mut expires = expires_at(t, ttl);
    let mut last_seen = t;
    for _ in 0..1000 {
        t += Duration::hours(13);
        assert!(!is_expired(expires, t));
        if refresh_due(last_seen, t) {
            last_seen = t;
            expires = expires_at(t, ttl);
        }
    }
    assert!(!is_expired(
        expires,
        t + Duration::days(14) - Duration::seconds(1)
    ));
    assert!(is_expired(expires, t + Duration::days(14)));
}

#[test]
fn the_origin_check() {
    let public = "https://facets.example.com";
    let cases = [
        // (Origin, Referer, allowed)
        (Some("https://facets.example.com"), None, true),
        (Some("HTTPS://Facets.Example.COM"), None, true),
        // Scheme, host and port must each match.
        (Some("http://facets.example.com"), None, false),
        (Some("https://evil.example"), None, false),
        (Some("https://facets.example.com.evil.example"), None, false),
        (Some("https://sub.facets.example.com"), None, false),
        (Some("https://facets.example.com:8443"), None, false),
        (Some("https://facets.example.com:443"), None, false),
        // Malformed values of Origin.
        (Some("null"), None, false),
        (Some(""), None, false),
        (Some("facets.example.com"), None, false),
        (Some("https://facets.example.com/"), None, false),
        (Some("https://facets.example.com/path"), None, false),
        (Some(" https://facets.example.com"), None, false),
        (
            Some("https://facets.example.com, https://evil.example"),
            None,
            false,
        ),
        // An Origin decides alone: a friendly Referer does not rescue a foreign Origin.
        (
            Some("https://evil.example"),
            Some("https://facets.example.com/d/1"),
            false,
        ),
        (Some("null"), Some("https://facets.example.com/d/1"), false),
        (
            Some("https://facets.example.com"),
            Some("https://evil.example/"),
            true,
        ),
        // No Origin: the Referer's origin counts.
        (None, Some("https://facets.example.com/d/1?x=1#y"), true),
        (None, Some("https://facets.example.com"), true),
        (None, Some("https://FACETS.example.com/"), true),
        (None, Some("http://facets.example.com/d/1"), false),
        (
            None,
            Some("https://evil.example/https://facets.example.com/"),
            false,
        ),
        (None, Some("https://facets.example.com:8443/"), false),
        (
            None,
            Some("https://facets.example.com@evil.example/"),
            false,
        ),
        (
            None,
            Some("https://evil.example?https://facets.example.com"),
            false,
        ),
        (
            None,
            Some("https://evil.example#https://facets.example.com"),
            false,
        ),
        // Malformed values of Referer.
        (None, Some("/d/1"), false),
        (None, Some("facets.example.com/d/1"), false),
        (None, Some("javascript:alert(1)"), false),
        (None, Some("https://"), false),
        (None, Some(""), false),
        // Neither: refused.
        (None, None, false),
    ];
    for (origin, referer, want) in cases {
        assert_eq!(
            origin_ok(origin, referer, public),
            want,
            "{origin:?} {referer:?}"
        );
    }
    // With a port in the public URL.
    assert!(origin_ok(
        Some("http://localhost:8080"),
        None,
        "http://localhost:8080"
    ));
    assert!(!origin_ok(
        Some("http://localhost:8081"),
        None,
        "http://localhost:8080"
    ));
    assert!(!origin_ok(
        Some("http://localhost"),
        None,
        "http://localhost:8080"
    ));
    assert!(origin_ok(
        None,
        Some("http://localhost:8080/x"),
        "http://localhost:8080"
    ));
    assert!(!origin_ok(
        None,
        Some("http://127.0.0.1:8080/x"),
        "http://localhost:8080"
    ));

    assert_eq!(
        origin_of("https://Example.com:8443/a/b?c#d").as_deref(),
        Some("https://example.com:8443")
    );
    assert_eq!(origin_of("  http://x  ").as_deref(), Some("http://x"));
    for bad in [
        "ftp://x",
        "x",
        "",
        "https://",
        "https:///x",
        "https://a b/",
        "https://a\\b/",
        "//x",
    ] {
        assert_eq!(origin_of(bad), None, "{bad:?}");
    }
    for (m, safe) in [
        (Method::GET, true),
        (Method::HEAD, true),
        (Method::OPTIONS, true),
        (Method::POST, false),
        (Method::PUT, false),
        (Method::PATCH, false),
        (Method::DELETE, false),
    ] {
        assert_eq!(is_safe(&m), safe, "{m}");
    }
}

#[test]
fn the_origin_check_reads_the_headers_of_a_request() {
    use crate::auth::middleware::origin_ok as check;
    use axum::http::header::{HeaderMap, HeaderValue, ORIGIN, REFERER};
    let public = "http://localhost:8080";
    let mut h = HeaderMap::new();
    assert!(!check(&h, public));
    h.insert(
        REFERER,
        HeaderValue::from_static("http://localhost:8080/d/1"),
    );
    assert!(check(&h, public));
    h.insert(ORIGIN, HeaderValue::from_static("http://evil.example"));
    assert!(!check(&h, public));
    h.insert(ORIGIN, HeaderValue::from_static("http://localhost:8080"));
    assert!(check(&h, public));
    // An Origin that is not text is malformed; the Referer does not stand in for it.
    h.insert(
        ORIGIN,
        HeaderValue::from_bytes(b"http://localhost:8080\xff").unwrap(),
    );
    assert!(!check(&h, public));
    h.remove(ORIGIN);
    h.insert(
        REFERER,
        HeaderValue::from_bytes(b"http://localhost:8080/\xff").unwrap(),
    );
    assert!(!check(&h, public));
}

#[test]
fn a_request_without_a_session_gets_401_or_the_login_page() {
    use Unauthenticated::{Redirect, Status};
    let cases = [
        // Pages: to the login page, and back afterwards.
        (Method::GET, "/", false, Redirect("/login".into())),
        (
            Method::GET,
            "/d/123",
            false,
            Redirect("/login?next=/d/123".into()),
        ),
        (
            Method::GET,
            "/s/1?tab=tickets&x=a b",
            false,
            Redirect("/login?next=/s/1%3Ftab%3Dtickets%26x%3Da%20b".into()),
        ),
        (
            Method::GET,
            "/search?q=%22x%22",
            false,
            Redirect("/login?next=/search%3Fq%3D%2522x%2522".into()),
        ),
        // Fragments, API, the event stream and WebSockets: 401.
        (
            Method::GET,
            "/ui/tree",
            false,
            Status { hx_redirect: false },
        ),
        (
            Method::GET,
            "/api/tables/1/rows?page=2",
            false,
            Status { hx_redirect: false },
        ),
        (Method::GET, "/events", false, Status { hx_redirect: false }),
        (
            Method::GET,
            "/events?scope=x",
            false,
            Status { hx_redirect: false },
        ),
        (
            Method::GET,
            "/ws/doc/1/2",
            false,
            Status { hx_redirect: false },
        ),
        // An htmx request is told where to send the browser.
        (Method::GET, "/ui/tree", true, Status { hx_redirect: true }),
        (Method::GET, "/d/123", true, Status { hx_redirect: true }),
        (
            Method::POST,
            "/ui/nodes",
            true,
            Status { hx_redirect: true },
        ),
        // Anything that is not a GET.
        (
            Method::POST,
            "/logout",
            false,
            Status { hx_redirect: false },
        ),
        (
            Method::DELETE,
            "/d/123",
            false,
            Status { hx_redirect: false },
        ),
        (Method::HEAD, "/d/123", false, Status { hx_redirect: false }),
        // A path that only looks like an API path further in is a page.
        (
            Method::GET,
            "/d/ui/",
            false,
            Redirect("/login?next=/d/ui/".into()),
        ),
        (
            Method::GET,
            "/f/1?x=/api/",
            false,
            Redirect("/login?next=/f/1%3Fx%3D/api/".into()),
        ),
    ];
    for (method, target, hx, want) in cases {
        assert_eq!(
            unauthenticated(&method, target, hx),
            want,
            "{method} {target} hx={hx}"
        );
    }
    assert_eq!(urlencode("/d/1?x=a b"), "/d/1%3Fx%3Da%20b");
    assert_eq!(urlencode("A-z_0.9~/ä"), "A-z_0.9~/%C3%A4");
    assert_eq!(urlencode(""), "");
}

#[test]
fn after_login_only_local_paths_are_followed() {
    for ok in ["/", "/d/123", "/s/1?tab=tickets#x", "/search?q=//x"] {
        assert_eq!(safe_next(ok), ok);
    }
    for bad in [
        "",
        "//evil.example",
        "/\\evil.example",
        "https://evil.example",
        "javascript:alert(1)",
        "d/123",
        " /d/1",
        "/d/1\r\nSet-Cookie: x=1",
        "/\t/evil.example",
    ] {
        assert_eq!(safe_next(bad), "/", "{bad:?}");
    }
}

#[test]
fn the_client_address_is_the_peer_unless_a_proxy_is_trusted() {
    let peer = |s: &str| s.parse::<SocketAddr>().unwrap();
    let ip = |s: &str| s.parse::<IpAddr>().unwrap();
    // Behind a reverse proxy (TRUST_FORWARDED_FOR): the last entry is the proxy's.
    let trusted = [
        ("127.0.0.1:5000", Some("203.0.113.7"), "203.0.113.7"),
        // Earlier entries are whatever the client sent.
        (
            "127.0.0.1:5000",
            Some("10.0.0.1, 203.0.113.7"),
            "203.0.113.7",
        ),
        (
            "127.0.0.1:5000",
            Some("203.0.113.7 ,  198.51.100.2 "),
            "198.51.100.2",
        ),
        ("[::1]:5000", Some("2001:db8::7"), "2001:db8::7"),
        // The proxy may be on another host (a container network).
        ("172.18.0.1:5000", Some("203.0.113.7"), "203.0.113.7"),
        ("127.0.0.1:5000", None, "127.0.0.1"),
        ("127.0.0.1:5000", Some("unknown"), "127.0.0.1"),
        ("127.0.0.1:5000", Some(""), "127.0.0.1"),
        ("127.0.0.1:5000", Some("203.0.113.7, garbage"), "127.0.0.1"),
    ];
    for (p, forwarded, want) in trusted {
        assert_eq!(
            client_ip(peer(p), forwarded, true),
            ip(want),
            "{p} {forwarded:?}"
        );
    }
    // Without the setting the header is the client's own claim, from loopback too.
    let untrusted = [
        ("127.0.0.1:5000", Some("203.0.113.7"), "127.0.0.1"),
        ("[::1]:5000", Some("2001:db8::7"), "::1"),
        ("198.51.100.9:5000", Some("203.0.113.7"), "198.51.100.9"),
        ("198.51.100.9:5000", None, "198.51.100.9"),
    ];
    for (p, forwarded, want) in untrusted {
        assert_eq!(
            client_ip(peer(p), forwarded, false),
            ip(want),
            "{p} {forwarded:?}"
        );
    }
    use axum::http::header::{HeaderMap, HeaderValue};
    let mut h = HeaderMap::new();
    h.insert("x-forwarded-for", HeaderValue::from_static("203.0.113.7"));
    assert_eq!(
        crate::routes::auth::client_ip(peer("127.0.0.1:1"), &h, true),
        ip("203.0.113.7")
    );
    assert_eq!(
        crate::routes::auth::client_ip(peer("127.0.0.1:1"), &h, false),
        ip("127.0.0.1")
    );
    assert_eq!(
        crate::routes::auth::client_ip(peer("127.0.0.1:1"), &HeaderMap::new(), true),
        ip("127.0.0.1")
    );
}

#[test]
fn the_principal_mismatch_rule() {
    let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let cases = [
        (Some(a), Some(a), false),
        (Some(a), Some(b), true),
        (Some(b), Some(a), true),
        // An answer that names nobody (a static file, a proxy's error page) proves nothing.
        (Some(a), None, false),
        // A page that names nobody (the login page) cannot be contradicted.
        (None, Some(a), false),
        (None, None, false),
        (Some(Uuid::nil()), Some(Uuid::nil()), false),
        (Some(Uuid::nil()), Some(a), true),
    ];
    for (page, answer, want) in cases {
        assert_eq!(
            principal_mismatch(page, answer),
            want,
            "{page:?} {answer:?}"
        );
    }
    // Signing in over somebody else's session replaces it; over one's own, or none, not.
    assert!(replaces_session(Some(a), b));
    assert!(!replaces_session(Some(a), a));
    assert!(!replaces_session(None, a));
    assert_eq!(
        (COOKIE, PRINCIPAL_HEADER, PRINCIPAL_META),
        ("facets_sid", "x-facets-principal", "facets-principal")
    );
}
