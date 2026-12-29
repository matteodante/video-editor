use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

pub struct Lru<V> {
    cap: usize,
    order: Vec<i64>,
    map: HashMap<i64, V>,
}

impl<V> Lru<V> {
    pub fn drain(&mut self) -> Vec<V> {
        self.order.clear();
        self.map.drain().map(|(_, v)| v).collect()
    }

    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            order: Vec::new(),
            map: HashMap::new(),
        }
    }

    pub fn get(&mut self, k: i64) -> Option<&V> {
        if self.map.contains_key(&k) {
            self.order.retain(|x| *x != k);
            self.order.push(k);
        }
        self.map.get(&k)
    }

    #[must_use = "the values pushed out go back to their pool, or are dropped on purpose"]
    pub fn put(&mut self, k: i64, v: V) -> Vec<V> {
        let mut out: Vec<V> = self.map.insert(k, v).into_iter().collect();
        self.order.retain(|x| *x != k);
        self.order.push(k);
        while self.order.len() > self.cap {
            let old = self.order.remove(0);
            out.extend(self.map.remove(&old));
        }
        out
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// Generic byte- and/or entry-bounded LRU cache with hit/miss accounting.
pub struct ByteLruCache<K, V> {
    max_entries: Option<usize>,
    max_bytes: usize,
    min_entries_on_evict: usize,
    used_bytes: usize,
    entries: HashMap<K, (V, usize)>,
    order: VecDeque<K>,
    hits: u64,
    misses: u64,
}

impl<K: Eq + Hash + Clone, V> ByteLruCache<K, V> {
    /// Creates a cache bounded only by `max_bytes`.
    pub fn with_max_bytes(max_bytes: usize) -> Self {
        Self {
            max_entries: None,
            max_bytes,
            min_entries_on_evict: 0,
            used_bytes: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
            hits: 0,
            misses: 0,
        }
    }

    /// Creates a cache bounded only by `max_entries`.
    pub fn with_max_entries(max_entries: usize) -> Self {
        Self {
            max_entries: Some(max_entries),
            max_bytes: usize::MAX,
            min_entries_on_evict: 0,
            used_bytes: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
            hits: 0,
            misses: 0,
        }
    }

    /// Creates a cache bounded by both `max_entries` and `max_bytes`.
    pub fn with_limits(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries: Some(max_entries),
            max_bytes,
            min_entries_on_evict: 0,
            used_bytes: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
            hits: 0,
            misses: 0,
        }
    }

    /// Keeps at least `min_entries` resident during eviction (so a single oversized entry is
    /// accepted and retained rather than dropped on insert).
    pub fn with_min_entries_on_evict(mut self, min_entries: usize) -> Self {
        self.min_entries_on_evict = min_entries;
        self
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.used_bytes
    }

    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    pub fn hit_count(&self) -> u64 {
        self.hits
    }

    pub fn miss_count(&self) -> u64 {
        self.misses
    }

    pub fn peek(&self, key: &K) -> Option<&V> {
        self.entries.get(key).map(|(v, _)| v)
    }

    pub fn get(&mut self, key: &K) -> Option<&V> {
        if self.entries.contains_key(key) {
            self.hits += 1;
            self.touch(key);
            self.entries.get(key).map(|(v, _)| v)
        } else {
            self.misses += 1;
            None
        }
    }

    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        if self.entries.contains_key(key) {
            self.hits += 1;
            self.touch(key);
            self.entries.get_mut(key).map(|(v, _)| v)
        } else {
            self.misses += 1;
            None
        }
    }

    pub fn remove(&mut self, key: &K) -> Option<V> {
        let (val, bytes) = self.entries.remove(key)?;
        self.used_bytes = self.used_bytes.saturating_sub(bytes);
        self.order.retain(|k| k != key);
        Some(val)
    }

    /// Inserts `value` accounting for `size` bytes. When `min_entries_on_evict == 0` and
    /// `size > max_bytes`, the entry is not cached (and any previous value under `key` is removed).
    pub fn insert(&mut self, key: K, value: V, size: usize) {
        if let Some((_, prev_bytes)) = self.entries.remove(&key) {
            self.used_bytes = self.used_bytes.saturating_sub(prev_bytes);
            self.order.retain(|k| k != &key);
        }
        if self.min_entries_on_evict == 0 && size > self.max_bytes {
            return;
        }
        self.used_bytes = self.used_bytes.saturating_add(size);
        self.order.push_back(key.clone());
        self.entries.insert(key, (value, size));
        while self.order.len() > self.min_entries_on_evict
            && (self.max_entries.is_some_and(|cap| self.order.len() > cap)
                || self.used_bytes > self.max_bytes)
        {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some((_, removed_bytes)) = self.entries.remove(&oldest) {
                self.used_bytes = self.used_bytes.saturating_sub(removed_bytes);
            }
        }
    }

    /// Retains entries whose keys satisfy `keep`, returning how many entries were evicted.
    pub fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) -> usize {
        let mut evicted = 0usize;
        self.order.retain(|k| {
            if keep(k) {
                true
            } else {
                if let Some((_, removed_bytes)) = self.entries.remove(k) {
                    self.used_bytes = self.used_bytes.saturating_sub(removed_bytes);
                    evicted += 1;
                }
                false
            }
        });
        evicted
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.used_bytes = 0;
    }

    fn touch(&mut self, key: &K) {
        if let Some(pos) = self.order.iter().position(|k| k == key)
            && let Some(item) = self.order.remove(pos)
        {
            self.order.push_back(item);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_least_recently_used_goes_first() {
        let mut lru = Lru::new(2);
        assert!(lru.put(1, 'a').is_empty());
        assert!(lru.put(2, 'b').is_empty());
        assert_eq!(lru.get(1), Some(&'a'));
        assert_eq!(lru.put(3, 'c'), vec!['b'], "pushed out, for its pool");
        assert_eq!(lru.get(2), None, "2 was the least recently used");
        assert_eq!(
            lru.put(3, 'd'),
            vec!['c'],
            "a value replaced is pushed out too"
        );
        assert_eq!(lru.get(1), Some(&'a'));
        assert_eq!(lru.get(3), Some(&'d'));
        assert_eq!(lru.len(), 2);
    }

    #[test]
    fn byte_lru_evicts_oldest_and_tracks_hits_misses_and_retain() {
        let mut cache = ByteLruCache::with_max_bytes(10);
        cache.insert("a", 1, 6);
        cache.insert("b", 2, 4);
        assert_eq!(cache.bytes(), 10);
        assert_eq!(cache.get(&"a"), Some(&1));
        assert_eq!(cache.get(&"missing"), None);
        assert_eq!((cache.hit_count(), cache.miss_count()), (1, 1));
        // "b" is LRU now, so inserting 5 bytes evicts "b" (4 bytes) and keeps "a"? Wait: 6+5=11>10,
        // so both "b" and "a" evict to make room for "c" (5 bytes).
        cache.insert("c", 3, 5);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.bytes(), 5);
        assert_eq!(cache.peek(&"c"), Some(&3));
        // Oversized entry is ignored when min_entries_on_evict == 0.
        cache.insert("huge", 9, 11);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.retain(|k| *k != "c"), 1);
        assert!(cache.is_empty());
        assert_eq!(cache.bytes(), 0);
    }
}
