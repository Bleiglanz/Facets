//! In-memory login rate limit: at most 5 failed attempts per username and client address
//! in 15 minutes, then 429 until the window passes.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const MAX_FAILURES: usize = 5;
pub const WINDOW: Duration = Duration::from_secs(15 * 60);

#[derive(Default)]
pub struct LoginLimiter {
    failures: Mutex<HashMap<(String, IpAddr), Vec<Instant>>>,
}

impl LoginLimiter {
    /// Seconds until another attempt is allowed, or None when allowed now.
    pub fn blocked_for(&self, user: &str, ip: IpAddr) -> Option<Duration> {
        let mut map = self.failures.lock().unwrap();
        let key = (user.to_lowercase(), ip);
        let list = map.get_mut(&key)?;
        let now = Instant::now();
        list.retain(|t| now.duration_since(*t) < WINDOW);
        if list.len() >= MAX_FAILURES {
            let oldest = list.iter().min().copied()?;
            Some(WINDOW.saturating_sub(now.duration_since(oldest)))
        } else {
            None
        }
    }

    pub fn record_failure(&self, user: &str, ip: IpAddr) {
        let mut map = self.failures.lock().unwrap();
        map.entry((user.to_lowercase(), ip))
            .or_default()
            .push(Instant::now());
    }

    pub fn clear(&self, user: &str, ip: IpAddr) {
        self.failures
            .lock()
            .unwrap()
            .remove(&(user.to_lowercase(), ip));
    }

    /// Drops entries whose window has passed.
    pub fn sweep(&self) {
        let now = Instant::now();
        self.failures.lock().unwrap().retain(|_, list| {
            list.retain(|t| now.duration_since(*t) < WINDOW);
            !list.is_empty()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_after_five_failures() {
        let l = LoginLimiter::default();
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        for _ in 0..4 {
            l.record_failure("Ada", ip);
        }
        assert!(l.blocked_for("ada", ip).is_none());
        l.record_failure("ada", ip);
        assert!(l.blocked_for("ADA", ip).is_some());
        assert!(l.blocked_for("ada", "10.0.0.1".parse().unwrap()).is_none());
    }
}
