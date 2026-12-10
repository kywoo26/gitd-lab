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
    ready: Condvar,
    file_ready: Condvar,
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
            ready: Condvar::new(),
            file_ready: Condvar::new(),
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
        drop(state);
        self.ready.notify_one();
    }

    pub(crate) fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.closed = true;
        drop(state);
        self.ready.notify_all();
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
                } else {
                    // Only a worker behind this inode can advance here.
                    self.file_ready.notify_all();
                }
            }
            state.active -= 1;
            state.barrier = false;
            if item.barrier || (state.closed && state.pending.is_empty()) {
                self.ready.notify_all();
            } else if state.active == 0 && state.pending.front().is_some_and(|item| item.barrier) {
                self.ready.notify_one();
            }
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
                        .file_ready
                        .wait_while(state, |state| {
                            state.by_file.get(&key).and_then(VecDeque::front) != Some(&item.serial)
                        })
                        .unwrap_or_else(PoisonError::into_inner);
                }
                return Some((item, started));
            }
            state = self
                .ready
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}
