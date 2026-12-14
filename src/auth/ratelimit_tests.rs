//! Unit tests of `ratelimit`.

use super::*;

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

const MIN: Duration = Duration::from_secs(60);

#[test]
fn under_the_limit_nothing_is_blocked() {
    let l = LoginLimiter::default();
    let t0 = Instant::now();
    let a = ip("192.0.2.1");
    assert_eq!(l.blocked_for_at("ada", a, t0), None);
    for i in 0..MAX_FAILURES - 1 {
        l.record_failure_at("ada", a, t0 + Duration::from_secs(i as u64));
        assert_eq!(
            l.blocked_for_at("ada", a, t0 + Duration::from_secs(i as u64)),
            None,
            "after {} failures",
            i + 1
        );
    }
}

#[test]
fn at_the_limit_the_key_is_blocked_until_the_window_has_passed() {
    let l = LoginLimiter::default();
    let t0 = Instant::now();
    let a = ip("192.0.2.1");
    for i in 0..MAX_FAILURES {
        l.record_failure_at("ada", a, t0 + MIN * i as u32);
    }
    // The fifth failure was at minute 4; the first leaves the window at minute 15.
    let at = |m: u32| l.blocked_for_at("ada", a, t0 + MIN * m);
    assert_eq!(at(4), Some(MIN * 11));
    assert_eq!(at(10), Some(MIN * 5));
    assert_eq!(
        l.blocked_for_at("ada", a, t0 + MIN * 15 - Duration::from_secs(1)),
        Some(Duration::from_secs(1))
    );
    // Roll-over: once the oldest failure is fifteen minutes old, four remain.
    assert_eq!(at(15), None);
    // One more failure and the gate is shut again, now until the second one ages out.
    l.record_failure_at("ada", a, t0 + MIN * 15);
    assert_eq!(at(15), Some(MIN));
    assert_eq!(at(16), None);
    // Long after, everything is forgotten.
    assert_eq!(at(60), None);
    l.record_failure_at("ada", a, t0 + MIN * 60);
    assert_eq!(at(60), None);
}

#[test]
fn more_failures_than_the_limit_keep_the_key_blocked_longer() {
    let l = LoginLimiter::default();
    let t0 = Instant::now();
    let a = ip("192.0.2.1");
    // Eight failures, one a minute (a client that ignores the refusal).
    for i in 0..8 {
        l.record_failure_at("ada", a, t0 + MIN * i);
    }
    // Free again when fewer than five are inside the window: when the fourth (minute 3)
    // has left it, at minute 18.
    assert_eq!(l.blocked_for_at("ada", a, t0 + MIN * 8), Some(MIN * 10));
    assert_eq!(l.blocked_for_at("ada", a, t0 + MIN * 17), Some(MIN));
    assert_eq!(l.blocked_for_at("ada", a, t0 + MIN * 18), None);
}

#[test]
fn keys_are_separate_by_name_and_address() {
    let l = LoginLimiter::default();
    let t0 = Instant::now();
    let (a, b) = (ip("192.0.2.1"), ip("192.0.2.2"));
    for _ in 0..MAX_FAILURES {
        l.record_failure_at("Ada", a, t0);
    }
    // The name counts without regard to case.
    assert!(l.blocked_for_at("ada", a, t0).is_some());
    assert!(l.blocked_for_at("ADA", a, t0).is_some());
    // Another address, another name, IPv6: not affected.
    assert_eq!(l.blocked_for_at("ada", b, t0), None);
    assert_eq!(l.blocked_for_at("bob", a, t0), None);
    assert_eq!(l.blocked_for_at("ada", ip("2001:db8::1"), t0), None);
    assert_eq!(l.blocked_for_at("", a, t0), None);
    assert_eq!(l.len(), 1);
    // A successful login clears its own key only.
    for _ in 0..MAX_FAILURES {
        l.record_failure_at("bob", a, t0);
    }
    l.clear("ADA", a);
    assert_eq!(l.blocked_for_at("ada", a, t0), None);
    assert!(l.blocked_for_at("bob", a, t0).is_some());
    l.clear("nobody", a);
    assert_eq!(l.len(), 1);
}

#[test]
fn sweeping_forgets_what_has_left_the_window() {
    let l = LoginLimiter::default();
    let t0 = Instant::now();
    assert!(l.is_empty());
    l.record_failure_at("old", ip("192.0.2.1"), t0);
    l.record_failure_at("mixed", ip("192.0.2.1"), t0);
    l.record_failure_at("mixed", ip("192.0.2.1"), t0 + MIN * 10);
    l.record_failure_at("new", ip("192.0.2.1"), t0 + MIN * 14);
    l.sweep_at(t0 + MIN * 14);
    assert_eq!(l.len(), 3);
    l.sweep_at(t0 + MIN * 15);
    assert_eq!(l.len(), 2);
    l.sweep_at(t0 + MIN * 25);
    assert_eq!(l.len(), 1);
    l.sweep_at(t0 + MIN * 29);
    assert!(l.is_empty());
    // A clock that steps back blocks nobody and loses nothing.
    l.record_failure_at("x", ip("192.0.2.1"), t0 + MIN * 30);
    l.sweep_at(t0);
    assert_eq!(l.len(), 1);
    assert_eq!(l.blocked_for_at("x", ip("192.0.2.1"), t0), None);
}

#[test]
fn the_clock_of_the_machine_is_used_when_none_is_given() {
    let l = LoginLimiter::default();
    let a = ip("192.0.2.9");
    for _ in 0..MAX_FAILURES {
        l.record_failure("ada", a);
    }
    let wait = l.blocked_for("ada", a).expect("blocked");
    assert!(wait <= WINDOW && wait > WINDOW - MIN);
    l.sweep();
    assert_eq!(l.len(), 1);
    assert_eq!((MAX_FAILURES, WINDOW), (5, MIN * 15));
}

#[test]
fn an_attempt_is_counted_when_it_is_allowed_and_refused_at_the_limit() {
    let l = LoginLimiter::default();
    let t0 = Instant::now();
    let a = ip("203.0.113.7");
    for i in 0..MAX_FAILURES {
        assert_eq!(
            l.attempt_at("Ada", a, t0 + Duration::from_secs(i as u64)),
            Ok(())
        );
    }
    // The next one is refused and not counted; the name is the same in any case.
    let wait = l
        .attempt_at("ada", a, t0 + Duration::from_secs(10))
        .unwrap_err();
    assert_eq!(wait, WINDOW - Duration::from_secs(10));
    assert_eq!(
        l.attempt_at("ada", a, t0 + Duration::from_secs(20))
            .unwrap_err(),
        WINDOW - Duration::from_secs(20)
    );
    // Another address and another name have their own count.
    assert_eq!(l.attempt_at("ada", ip("203.0.113.8"), t0), Ok(()));
    assert_eq!(l.attempt_at("bob", a, t0), Ok(()));
    // When the first attempt leaves the window, one more is allowed.
    assert_eq!(l.attempt_at("ada", a, t0 + WINDOW), Ok(()));
    assert!(l.attempt_at("ada", a, t0 + WINDOW).is_err());
    // A success forgets the attempts.
    l.clear("ADA", a);
    assert_eq!(l.attempt_at("ada", a, t0 + WINDOW), Ok(()));
}

#[test]
fn attempts_at_the_same_moment_cannot_all_pass() {
    let l = std::sync::Arc::new(LoginLimiter::default());
    let a = ip("203.0.113.7");
    let threads: Vec<_> = (0..40)
        .map(|_| {
            let l = l.clone();
            std::thread::spawn(move || l.attempt("ada", a).is_ok())
        })
        .collect();
    let passed = threads
        .into_iter()
        .map(|t| t.join().unwrap())
        .filter(|ok| *ok)
        .count();
    assert_eq!(passed, MAX_FAILURES);
}
