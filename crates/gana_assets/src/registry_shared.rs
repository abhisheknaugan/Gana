//! Ordered, sharded maps whose clones share untouched shards.
use std::collections::{btree_map, hash_map::DefaultHasher, BTreeMap, BinaryHeap};
use std::hash::{Hash, Hasher};
use std::ops::Index;
use std::sync::Arc;

const SHARDS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedMap<K, V> {
    shards: [Arc<BTreeMap<K, V>>; SHARDS],
    len: usize,
}

impl<K, V> Default for SharedMap<K, V> {
    fn default() -> Self {
        let empty = Arc::new(BTreeMap::new());
        Self {
            shards: std::array::from_fn(|_| Arc::clone(&empty)),
            len: 0,
        }
    }
}

impl<K: Ord + Hash + Clone, V: Clone> SharedMap<K, V> {
    fn shard(key: &K) -> usize {
        let mut hash = DefaultHasher::new();
        key.hash(&mut hash);
        hash.finish() as usize % SHARDS
    }

    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn get(&self, key: &K) -> Option<&V> {
        self.shards[Self::shard(key)].get(key)
    }
    pub fn contains_key(&self, key: &K) -> bool {
        self.get(key).is_some()
    }

    pub(super) fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        if !self.contains_key(key) {
            return None;
        }
        Arc::make_mut(&mut self.shards[Self::shard(key)]).get_mut(key)
    }

    pub(super) fn insert(&mut self, key: K, value: V) -> Option<V> {
        let shard = Self::shard(&key);
        let previous = Arc::make_mut(&mut self.shards[shard]).insert(key, value);
        if previous.is_none() {
            self.len += 1;
        }
        previous
    }

    pub(super) fn remove(&mut self, key: &K) -> Option<V> {
        if !self.contains_key(key) {
            return None;
        }
        let previous = Arc::make_mut(&mut self.shards[Self::shard(key)]).remove(key);
        if previous.is_some() {
            self.len -= 1;
        }
        previous
    }

    pub fn iter(&self) -> SharedIter<'_, K, V> {
        let mut shards: Vec<_> = self.shards.iter().map(|s| s.iter().peekable()).collect();
        let mut heads = BinaryHeap::new();
        for (index, shard) in shards.iter_mut().enumerate() {
            if let Some((key, _)) = shard.peek() {
                heads.push(std::cmp::Reverse((*key, index)));
            }
        }
        SharedIter { shards, heads }
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.iter().map(|(_, value)| value)
    }
    pub fn keys(&self) -> impl Iterator<Item = &K> {
        self.iter().map(|(key, _)| key)
    }
}

impl<K: Ord + Hash + Clone, V: Clone> Index<&K> for SharedMap<K, V> {
    type Output = V;
    fn index(&self, key: &K) -> &V {
        self.get(key).expect("Missing registry key")
    }
}

pub struct SharedIter<'a, K, V> {
    shards: Vec<std::iter::Peekable<btree_map::Iter<'a, K, V>>>,
    heads: BinaryHeap<std::cmp::Reverse<(&'a K, usize)>>,
}

impl<'a, K: Ord, V> Iterator for SharedIter<'a, K, V> {
    type Item = (&'a K, &'a V);
    fn next(&mut self) -> Option<Self::Item> {
        let std::cmp::Reverse((_, index)) = self.heads.pop()?;
        let item = self.shards[index].next()?;
        if let Some((key, _)) = self.shards[index].peek() {
            self.heads.push(std::cmp::Reverse((*key, index)));
        }
        Some(item)
    }
}

impl<'a, K: Ord + Hash + Clone, V: Clone> IntoIterator for &'a SharedMap<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = SharedIter<'a, K, V>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_copy_only_the_modified_shard_and_iterate_in_order() {
        let mut map = SharedMap::default();
        for i in 0..1000 {
            map.insert(i, i * 2);
        }
        let snapshot = map.clone();
        assert!(map
            .shards
            .iter()
            .zip(&snapshot.shards)
            .all(|(a, b)| Arc::ptr_eq(a, b)));
        map.insert(1001, 5);
        assert_eq!(
            map.shards
                .iter()
                .zip(&snapshot.shards)
                .filter(|(a, b)| !Arc::ptr_eq(a, b))
                .count(),
            1
        );
        assert_eq!(snapshot.len(), 1000);
        assert_eq!(
            map.iter().map(|(&k, _)| k).collect::<Vec<_>>(),
            (0..1000).chain([1001]).collect::<Vec<_>>()
        );
        map.remove(&1001);
        assert_eq!(map, snapshot);
    }
}
