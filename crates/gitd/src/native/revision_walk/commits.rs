//! The commits read for one answer.

use std::collections::{HashMap, hash_map::Entry};
use std::hash::Hash;

use crate::native::log::Commit;

pub(super) struct Commits<'a, Id> {
    pub(super) known: HashMap<Id, Commit<Id>>,
    limit: usize,
    read: &'a mut dyn FnMut(&Id) -> Option<Commit<Id>>,
}

impl<'a, Id: Copy + Eq + Hash> Commits<'a, Id> {
    pub(super) fn new(limit: usize, read: &'a mut dyn FnMut(&Id) -> Option<Commit<Id>>) -> Self {
        Self {
            known: HashMap::new(),
            limit,
            read,
        }
    }

    /// Reads a commit once. `None` if it cannot be read, or if it would be
    /// one more than the limit.
    pub(super) fn get(&mut self, id: Id) -> Option<&Commit<Id>> {
        let room = self.known.len() < self.limit;
        match self.known.entry(id) {
            Entry::Occupied(known) => Some(known.into_mut()),
            Entry::Vacant(new) => Some(new.insert(room.then(|| (self.read)(&id))??)),
        }
    }
}
