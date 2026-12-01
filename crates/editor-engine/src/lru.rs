//! A small least-recently-used store by key, as 0.1.11's preview keeps its staged frames and gaps.

use std::collections::HashMap;

pub struct Lru<V> {
    cap: usize,
    order: Vec<i64>,
    map: HashMap<i64, V>,
}

impl<V> Lru<V> {
    /// Takes every value out (the caller gives them back).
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

    /// The value at `k`, which becomes the most recently used.
    pub fn get(&mut self, k: i64) -> Option<&V> {
        if self.map.contains_key(&k) {
            self.order.retain(|x| *x != k);
            self.order.push(k);
        }
        self.map.get(&k)
    }

    /// Stores `v` at `k`; answers what it pushed out: the value `k` held before, and the least recently used beyond the
    /// capacity (for the caller to give back).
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
}
