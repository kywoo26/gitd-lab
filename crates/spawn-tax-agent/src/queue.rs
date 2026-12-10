use std::collections::{HashMap, VecDeque};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Instant;

use crate::cache::Key;

struct Item<T> {
    value: T,
    serial: u64,
    key: Option<Key>,
    barrier: bool,
    queued: Instant,
}

struct State<T> {
    pending: VecDeque<Item<T>>,
    by_file: HashMap<Key, VecDeque<u64>>,
    serial: u64,
    active: usize,
    barrier: bool,
    closed: bool,
}

pub(crate) struct Queue<T> {
    state: Mutex<State<T>>,
    changed: Condvar,
}

impl<T> Queue<T> {
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::new(State {
                pending: VecDeque::new(),
                by_file: HashMap::new(),
                serial: 0,
                active: 0,
                barrier: false,
                closed: false,
            }),
            changed: Condvar::new(),
        }
    }

    pub(crate) fn push(&self, value: T, key: Option<Key>, barrier: bool) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let serial = state.serial;
        state.serial = serial.wrapping_add(1);
        if let Some(key) = key {
            state.by_file.entry(key).or_default().push_back(serial);
        }
        state.pending.push_back(Item {
            value,
            serial,
            key,
            barrier,
            queued: Instant::now(),
        });
        // A worker waiting for its file also uses this condition variable.
        self.changed.notify_all();
    }

    pub(crate) fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.closed = true;
        self.changed.notify_all();
    }

    pub(crate) fn work(&self, mut handle: impl FnMut(T, Instant, Instant)) {
        while let Some((item, started)) = self.take() {
            handle(item.value, item.queued, started);
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(key) = item.key
                && let std::collections::hash_map::Entry::Occupied(mut entry) =
                    state.by_file.entry(key)
            {
                entry.get_mut().pop_front();
                if entry.get().is_empty() {
                    entry.remove();
                }
            }
            state.active -= 1;
            state.barrier = false;
            self.changed.notify_all();
        }
    }

    fn take(&self) -> Option<(Item<T>, Instant)> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if state.closed && state.pending.is_empty() {
                return None;
            }
            if !state.barrier
                && state
                    .pending
                    .front()
                    .is_some_and(|item| !item.barrier || state.active == 0)
                && let Some(item) = state.pending.pop_front()
            {
                let started = Instant::now();
                state.active += 1;
                state.barrier = item.barrier;
                // Keep same-inode processing in dequeue order, including fire-and-forget closes.
                if let Some(key) = item.key {
                    let _guard = self
                        .changed
                        .wait_while(state, |state| {
                            state.by_file.get(&key).and_then(VecDeque::front) != Some(&item.serial)
                        })
                        .unwrap_or_else(PoisonError::into_inner);
                }
                return Some((item, started));
            }
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use super::*;

    #[test]
    fn workers_drain_eight_requests_in_fifo_waves() {
        const REQUESTS: usize = 8;
        for workers in [2, 8] {
            let queue = Queue::new();
            // Fill the real queue before any worker can dequeue a request.
            for request in 0..REQUESTS {
                queue.push(request, None, false);
            }
            let all_queued = Instant::now();
            queue.close();

            thread::scope(|scope| {
                let (enter, entered) = mpsc::channel();
                for _ in 0..workers {
                    let queue = &queue;
                    let enter = enter.clone();
                    scope.spawn(move || {
                        queue.work(|request, queued, started| {
                            let (release, released) = mpsc::channel();
                            if enter.send((request, queued, started, release)).is_ok() {
                                let _ = released.recv();
                            }
                        });
                    });
                }
                drop(enter);

                let mut earliest_start = all_queued;
                for first in (0..REQUESTS).step_by(workers) {
                    // Hold every worker in its handler until we inspect the saturated queue.
                    let wave: Vec<_> = (0..workers)
                        .map(|_| entered.recv_timeout(Duration::from_secs(10)).unwrap())
                        .collect();
                    let mut requests: Vec<_> = wave
                        .iter()
                        .map(|&(request, queued, started, _)| {
                            assert!(queued <= all_queued);
                            assert!(started >= earliest_start, "request {request}");
                            request
                        })
                        .collect();
                    requests.sort_unstable();
                    assert_eq!(requests, (first..first + workers).collect::<Vec<_>>());
                    {
                        let state = queue.state.lock().unwrap();
                        assert_eq!(state.active, workers);
                        assert_eq!(state.pending.len(), REQUESTS - first - workers);
                    }
                    earliest_start = Instant::now();
                    for (_, _, _, release) in wave {
                        release.send(()).unwrap();
                    }
                }
                assert!(matches!(
                    entered.recv_timeout(Duration::from_secs(10)),
                    Err(mpsc::RecvTimeoutError::Disconnected)
                ));
            });
        }
    }
}
