//! The daemon's lifetime: it leaves once nothing has happened for a while.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Overrides how long the daemon stays up without requests, in milliseconds.
const IDLE_ENV: &str = "GITD_IDLE_MS";
const DEFAULT_IDLE: Duration = Duration::from_secs(600);

/// The idle time from the environment, or the default.
pub(crate) fn limit() -> Duration {
    let millis = std::env::var(IDLE_ENV).ok().and_then(|ms| ms.parse().ok());
    millis.map_or(DEFAULT_IDLE, Duration::from_millis)
}

/// Requests in flight and when the last one ended.
pub(crate) struct Activity(Mutex<State>);

struct State {
    in_flight: usize,
    last: Instant,
}

impl State {
    /// How much longer to stay up as of `now`. `None` means the time is up.
    /// A daemon with a request in flight is never idle.
    fn remaining(&self, limit: Duration, now: Instant) -> Option<Duration> {
        if self.in_flight > 0 {
            return Some(limit);
        }
        let left = limit.saturating_sub(now.saturating_duration_since(self.last));
        (!left.is_zero()).then_some(left)
    }
}

impl Activity {
    pub(crate) fn new() -> Self {
        Self(Mutex::new(State {
            in_flight: 0,
            last: Instant::now(),
        }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a request as in flight until the returned guard is dropped.
    pub(crate) fn begin(&self) -> InFlight<'_> {
        self.state().in_flight += 1;
        InFlight(self)
    }
}

pub(crate) struct InFlight<'a>(&'a Activity);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.in_flight -= 1;
        state.last = Instant::now();
    }
}

/// Exits the process once the daemon has been idle for `limit`. The lock is
/// held across the exit, so a request cannot begin in between.
///
/// The socket file is this daemon's to remove: it still holds the lifetime
/// lock (see `listener`), which only the exit releases.
pub(crate) fn exit_when_idle(activity: &Activity, limit: Duration, socket: &Path) {
    loop {
        let wait = {
            let state = activity.state();
            let Some(wait) = state.remaining(limit, Instant::now()) else {
                if cfg!(unix) {
                    let _ = std::fs::remove_file(socket);
                }
                std::process::exit(0);
            };
            wait
        };
        std::thread::sleep(wait.max(Duration::from_millis(10)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: Duration = Duration::from_secs(60);

    #[test]
    fn idle_time_counts_from_the_end_of_the_last_request() {
        let activity = Activity::new();
        let started = activity.state().last;
        let at = |seconds| started + Duration::from_secs(seconds);
        let remaining = |now| activity.state().remaining(LIMIT, now);

        assert_eq!(remaining(at(20)), Some(Duration::from_secs(40)));
        assert_eq!(remaining(at(60)), None);

        let first = activity.begin();
        let second = activity.begin();
        assert_eq!(remaining(at(600)), Some(LIMIT), "busy is never idle");
        drop(first);
        assert_eq!(remaining(at(600)), Some(LIMIT), "one request is left");
        drop(second);
        let ended = activity.state().last;
        assert!(ended >= started);
        assert_eq!(remaining(ended + LIMIT), None);
        assert!(remaining(ended + LIMIT / 2).is_some());
    }
}
