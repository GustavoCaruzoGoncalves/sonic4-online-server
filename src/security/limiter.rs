//! Fixed-window rate limits, kept in memory.
//!
//! One API process serves the platform, so shared storage would add a dependency for nothing.
//! With several instances, each would apply its own limit.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub struct Limit {
    pub name: &'static str,
    pub max: u32,
    pub window: Duration,
}

const fn limit(name: &'static str, max: u32, secs: u64) -> Limit {
    Limit {
        name,
        max,
        window: Duration::from_secs(secs),
    }
}

pub const GLOBAL: Limit = limit("global", 300, 60);
pub const LOGIN: Limit = limit("login", 20, 300);
pub const REGISTER: Limit = limit("register", 5, 3600);
pub const REFRESH: Limit = limit("refresh", 60, 300);
/// Requests for a code, per address and per target.
pub const EMAIL: Limit = limit("email", 5, 3600);
/// Attempts at guessing a code.
pub const CODE: Limit = limit("code", 10, 900);
pub const PASSWORD: Limit = limit("password", 10, 900);
pub const SAVE_UPLOAD: Limit = limit("save_upload", 30, 600);
pub const ACHIEVEMENTS: Limit = limit("achievements", 30, 600);
/// The game's Rankings screen sends up to six results for each stage it opens.
pub const RESULTS: Limit = limit("results", 240, 600);
/// New requests, and everything else that changes the list.
pub const FRIEND: Limit = limit("friend", 30, 3600);
pub const FRIEND_CHANGE: Limit = limit("friend_change", 120, 3600);
pub const PRESENCE: Limit = limit("presence", 60, 300);
pub const COMMENT: Limit = limit("comment", 5, 60);
pub const COMMENT_DAY: Limit = limit("comment_day", 100, 86_400);
pub const REVIEW: Limit = limit("review", 10, 3600);
pub const REACTION: Limit = limit("reaction", 60, 60);
pub const FLAG: Limit = limit("flag", 20, 3600);
pub const REPORT: Limit = limit("report", 5, 3600);

#[derive(Default)]
pub struct Limiter {
    #[allow(clippy::type_complexity)] // (rule, key) -> (start, length, count)
    windows: Mutex<HashMap<(&'static str, String), (Instant, Duration, u32)>>,
}

impl Limiter {
    /// Counts one event. `Err` holds the seconds until the window ends.
    pub fn check(&self, limit: Limit, key: &str) -> Result<(), u64> {
        let now = Instant::now();
        let mut windows = self.windows.lock().unwrap_or_else(|e| e.into_inner());
        if windows.len() > 50_000 {
            windows.retain(|_, (start, window, _)| now.duration_since(*start) < *window);
        }
        let entry = windows
            .entry((limit.name, key.to_string()))
            .or_insert((now, limit.window, 0));
        if now.duration_since(entry.0) >= limit.window {
            *entry = (now, limit.window, 0);
        }
        if entry.2 >= limit.max {
            return Err((limit.window - now.duration_since(entry.0))
                .as_secs()
                .max(1));
        }
        entry.2 += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_each_key_and_recovers() {
        let l = Limiter::default();
        let rule = Limit {
            name: "t",
            max: 2,
            window: Duration::from_millis(40),
        };
        assert!(l.check(rule, "a").is_ok() && l.check(rule, "a").is_ok());
        assert!(l.check(rule, "a").is_err());
        assert!(l.check(rule, "b").is_ok());
        std::thread::sleep(Duration::from_millis(50));
        assert!(l.check(rule, "a").is_ok());
    }
}
