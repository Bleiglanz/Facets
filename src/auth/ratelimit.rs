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
    /// Time until another attempt is allowed, or None when allowed now.
    pub fn blocked_for(&self, user: &str, ip: IpAddr) -> Option<Duration> {
        self.blocked_for_at(user, ip, Instant::now())
    }

    pub fn record_failure(&self, user: &str, ip: IpAddr) {
        self.record_failure_at(user, ip, Instant::now())
    }

    /// Counts an attempt, unless the key is blocked: then the time until another attempt
    /// is allowed. Checking and counting are one step, so attempts made at the same
    /// moment cannot all pass. A successful attempt is forgotten with [`Self::clear`].
    pub fn attempt(&self, user: &str, ip: IpAddr) -> Result<(), Duration> {
        self.attempt_at(user, ip, Instant::now())
    }

    /// `attempt` with the clock given.
    pub fn attempt_at(&self, user: &str, ip: IpAddr, now: Instant) -> Result<(), Duration> {
        let mut map = self.failures.lock().unwrap();
        let list = map.entry((user.to_lowercase(), ip)).or_default();
        list.retain(|t| now.saturating_duration_since(*t) < WINDOW);
        if list.len() >= MAX_FAILURES {
            let mut times = list.clone();
            times.sort_unstable();
            let decisive = times[times.len() - MAX_FAILURES];
            return Err(WINDOW.saturating_sub(now.saturating_duration_since(decisive)));
        }
        list.push(now);
        Ok(())
    }

    /// Drops entries whose window has passed.
    pub fn sweep(&self) {
        self.sweep_at(Instant::now())
    }

    /// `blocked_for` with the clock given.
    pub fn blocked_for_at(&self, user: &str, ip: IpAddr, now: Instant) -> Option<Duration> {
        let mut map = self.failures.lock().unwrap();
        let key = (user.to_lowercase(), ip);
        let list = map.get_mut(&key)?;
        list.retain(|t| now.saturating_duration_since(*t) < WINDOW);
        if list.len() >= MAX_FAILURES {
            // The attempt that opens the gate again is the one that leaves fewer than
            // the maximum inside the window.
            let mut times = list.clone();
            times.sort_unstable();
            let decisive = times[times.len() - MAX_FAILURES];
            Some(WINDOW.saturating_sub(now.saturating_duration_since(decisive)))
        } else {
            None
        }
    }

    pub fn record_failure_at(&self, user: &str, ip: IpAddr, now: Instant) {
        let mut map = self.failures.lock().unwrap();
        map.entry((user.to_lowercase(), ip)).or_default().push(now);
    }

    pub fn clear(&self, user: &str, ip: IpAddr) {
        self.failures
            .lock()
            .unwrap()
            .remove(&(user.to_lowercase(), ip));
    }

    pub fn sweep_at(&self, now: Instant) {
        self.failures.lock().unwrap().retain(|_, list| {
            list.retain(|t| now.saturating_duration_since(*t) < WINDOW);
            !list.is_empty()
        });
    }

    /// How many keys are remembered.
    pub fn len(&self) -> usize {
        self.failures.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
#[path = "ratelimit_tests.rs"]
mod tests;
