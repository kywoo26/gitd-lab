use std::fs::Metadata;
use std::num::NonZeroUsize;
use std::os::linux::fs::MetadataExt as _;

use lru::LruCache;
use spawn_tax_wire::Identity;

pub type Key = (u64, u64);

pub fn key(id: Identity) -> Key {
    (id.dev, id.ino)
}

pub fn identity(meta: &Metadata) -> Identity {
    Identity {
        dev: meta.st_dev(),
        ino: meta.st_ino(),
        size: meta.st_size(),
        mtime_ns: meta
            .st_mtime()
            .saturating_mul(1_000_000_000)
            .saturating_add(meta.st_mtime_nsec()),
    }
}

struct Entry {
    id: Identity,
    generation: u64,
    trusted: Option<bool>,
}

pub struct Cache {
    entries: Option<LruCache<Key, Entry>>,
    generation: u64,
}

impl Cache {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: NonZeroUsize::new(capacity).map(LruCache::new),
            generation: 0,
        }
    }

    pub fn lookup(&mut self, id: Identity) -> Option<Option<bool>> {
        let entries = self.entries.as_mut()?;
        let entry = entries.get(&key(id))?;
        if entry.id == id && entry.generation == self.generation {
            Some(entry.trusted)
        } else {
            entries.pop(&key(id));
            None
        }
    }

    pub fn insert(&mut self, id: Identity, trusted: Option<bool>) {
        if let Some(entries) = &mut self.entries {
            entries.put(
                key(id),
                Entry {
                    id,
                    generation: self.generation,
                    trusted,
                },
            );
        }
    }

    pub fn invalidate(&mut self, id: Identity) {
        if let Some(entries) = &mut self.entries {
            entries.pop(&key(id));
        }
    }

    pub fn bump_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(entries) = &mut self.entries {
            entries.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_checks_content_metadata_generation_and_lru() {
        let mut cache = Cache::new(2);
        let id = Identity {
            dev: 1,
            ino: 2,
            size: 3,
            mtime_ns: 4,
        };
        let other = Identity { ino: 10, ..id };
        cache.insert(other, None);
        cache.insert(id, Some(true));
        assert_eq!(cache.lookup(other), Some(None));
        cache.insert(Identity { dev: 2, ..id }, None);
        assert_eq!(cache.lookup(id), None);
        for changed in [Identity { size: 4, ..id }, Identity { mtime_ns: 5, ..id }] {
            cache.insert(id, Some(true));
            assert_eq!(cache.lookup(id), Some(Some(true)));
            assert_eq!(cache.lookup(changed), None);
            assert_eq!(cache.lookup(id), None);
        }
        cache.insert(id, None);
        cache.invalidate(id);
        assert_eq!(cache.lookup(id), None);
        cache.insert(id, None);
        cache.bump_generation();
        assert_eq!(cache.lookup(id), None);
        let mut disabled = Cache::new(0);
        disabled.insert(id, None);
        assert_eq!(disabled.lookup(id), None);
    }
}
