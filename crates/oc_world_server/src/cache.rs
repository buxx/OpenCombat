//! Server side caches of expensive computations, shared by processors (which only read world).
use std::{
    hash::Hash,
    sync::Mutex,
    time::{Duration, Instant},
};

use rustc_hash::FxHashMap;

/// Value computed for an `id` (like a squad), reused while its `key` (the inputs it depends on)
/// doesn't change, during `ttl` at most: world changes not part of the key (like smoke) are taken
/// into account after it.
pub struct KeyedCache<I, K, V> {
    ttl: Duration,
    entries: Mutex<FxHashMap<I, (K, V, Instant)>>,
}

impl<I: Eq + Hash, K: PartialEq, V: Clone> KeyedCache<I, K, V> {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: Mutex::new(FxHashMap::default()),
        }
    }

    /// Cached value for `id` if computed with same `key` less than `ttl` ago
    pub fn get(&self, id: &I, key: &K) -> Option<V> {
        let entries = self
            .entries
            .lock()
            .expect("Cache lock must not be poisoned");
        entries
            .get(id)
            .filter(|(key_, _, at)| key_ == key && at.elapsed() < self.ttl)
            .map(|(_, value, _)| value.clone())
    }

    pub fn insert(&self, id: I, key: K, value: V) {
        self.entries
            .lock()
            .expect("Cache lock must not be poisoned")
            .insert(id, (key, value, Instant::now()));
    }

    /// Cached value for `id` and `key`, else computed (without holding the cache lock) and cached
    pub fn get_or_insert_with(&self, id: I, key: K, compute: impl FnOnce() -> V) -> V {
        if let Some(value) = self.get(&id, &key) {
            return value;
        }
        let value = compute();
        self.insert(id, key, value.clone());
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cache_reused_for_same_key_only() {
        let cache = KeyedCache::new(Duration::from_secs(60));

        assert_eq!(cache.get_or_insert_with(0, 'a', || 1), 1);
        assert_eq!(cache.get_or_insert_with(0, 'a', || 2), 1);
        assert_eq!(cache.get_or_insert_with(1, 'a', || 3), 3);
        assert_eq!(cache.get_or_insert_with(0, 'b', || 4), 4);
    }

    #[test]
    fn test_cache_expires() {
        let cache = KeyedCache::new(Duration::ZERO);

        assert_eq!(cache.get_or_insert_with(0, 'a', || 1), 1);
        assert_eq!(cache.get_or_insert_with(0, 'a', || 2), 2);
    }
}
