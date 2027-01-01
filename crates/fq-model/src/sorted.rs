//! A sorted list that takes about as long to change when it is long as when it is short.

use std::fmt;

/// Keys in order, each with a value. It does the same as a `BTreeMap`, but adding to a long
/// one is about twice as fast, because it looks at fewer places in memory: everything is
/// in blocks, and one short list says where each block starts.
#[derive(Clone)]
pub struct Sorted<K, V> {
    /// The first key of each block.
    firsts: Vec<K>,
    /// Never empty ones.
    blocks: Vec<Block<K, V>>,
    len: usize,
}

/// Keys are apart from the values, so that a search reads less memory.
#[derive(Clone)]
struct Block<K, V> {
    keys: Vec<K>,
    values: Vec<V>,
}

/// The most in one block. More would take longer to move, and less would make more blocks.
const MOST: usize = 64;

impl<K: Copy + Ord, V: Copy> Block<K, V> {
    fn new(key: K, value: V) -> Self {
        let mut new = Self {
            keys: Vec::with_capacity(MOST),
            values: Vec::with_capacity(MOST),
        };
        new.insert(0, key, value);
        new
    }

    fn insert(&mut self, at: usize, key: K, value: V) {
        self.keys.insert(at, key);
        self.values.insert(at, value);
    }

    /// How many keys come before this one.
    fn before(&self, key: K) -> usize {
        self.keys.partition_point(|other| *other < key)
    }

    /// Takes away the second half.
    fn split(&mut self) -> Self {
        let mut half = Self {
            keys: Vec::with_capacity(MOST),
            values: Vec::with_capacity(MOST),
        };
        half.keys.extend(self.keys.drain(MOST / 2..));
        half.values.extend(self.values.drain(MOST / 2..));
        half
    }
}

impl<K: Copy + Ord, V: Copy> Sorted<K, V> {
    pub fn new() -> Self {
        Self {
            firsts: Vec::new(),
            blocks: Vec::new(),
            len: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// The only block that can have this key, unless there are none.
    fn block(&self, key: K) -> usize {
        // New things nearly always go at the end.
        if self.firsts.last().is_some_and(|first| *first <= key) {
            return self.firsts.len() - 1;
        }
        let after = self.firsts.partition_point(|first| *first <= key);
        after.saturating_sub(1)
    }

    /// Where this key is.
    fn find(&self, key: K) -> Option<(usize, usize)> {
        let number = self.block(key);
        let block = self.blocks.get(number)?;
        let at = block.before(key);
        (block.keys.get(at) == Some(&key)).then_some((number, at))
    }

    pub fn get(&self, key: K) -> Option<V> {
        let (block, at) = self.find(key)?;
        Some(self.blocks[block].values[at])
    }

    /// Adds a value, or replaces the one with this key, which it returns.
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        let mut number = self.block(key);
        let is_last = number + 1 >= self.blocks.len();
        let Some(mut block) = self.blocks.get_mut(number) else {
            self.add_block(0, Block::new(key, value));
            self.len = 1;
            return None;
        };
        let mut at = block.before(key);
        if block.keys.get(at) == Some(&key) {
            return Some(std::mem::replace(&mut block.values[at], value));
        }
        self.len += 1;
        if block.keys.len() == MOST {
            if is_last && at == MOST {
                // Most keys are added in order, so this keeps blocks full.
                self.add_block(number + 1, Block::new(key, value));
                return None;
            }
            let half = block.split();
            self.add_block(number + 1, half);
            if at > MOST / 2 {
                number += 1;
                at -= MOST / 2;
            }
            block = &mut self.blocks[number];
        }
        block.insert(at, key, value);
        if at == 0 {
            self.firsts[number] = key;
        }
        None
    }

    fn add_block(&mut self, number: usize, block: Block<K, V>) {
        self.firsts.insert(number, block.keys[0]);
        self.blocks.insert(number, block);
    }

    pub fn remove(&mut self, key: K) -> Option<V> {
        let (number, at) = self.find(key)?;
        self.len -= 1;
        let block = &mut self.blocks[number];
        block.keys.remove(at);
        let value = block.values.remove(at);
        match block.keys.first() {
            Some(first) => self.firsts[number] = *first,
            None => {
                self.firsts.remove(number);
                self.blocks.remove(number);
            }
        }
        Some(value)
    }

    /// Everything in order.
    pub fn iter(&self) -> impl Iterator<Item = (K, V)> + '_ {
        let blocks = self.blocks.iter();
        blocks.flat_map(|block| block.keys.iter().copied().zip(block.values.iter().copied()))
    }

    /// The last thing before this key.
    pub fn last_before(&self, key: K) -> Option<(K, V)> {
        let after = self.firsts.partition_point(|first| *first < key);
        let block = &self.blocks[after.checked_sub(1)?];
        let at = block.before(key) - 1;
        Some((block.keys[at], block.values[at]))
    }
}

impl<K: Copy + Ord, V: Copy> FromIterator<(K, V)> for Sorted<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(items: I) -> Self {
        let mut new = Self::new();
        for (key, value) in items {
            new.insert(key, value);
        }
        new
    }
}

/// Which block something is in makes no difference.
impl<K: Copy + Ord, V: Copy + PartialEq> PartialEq for Sorted<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.iter().eq(other.iter())
    }
}

impl<K: Copy + Ord + fmt::Debug, V: Copy + fmt::Debug> fmt::Debug for Sorted<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::tests::random_numbers;

    fn check(sorted: &Sorted<u64, u64>, expected: &BTreeMap<u64, u64>) {
        assert_eq!(sorted.len(), expected.len());
        assert!(sorted.iter().eq(expected.iter().map(|(k, v)| (*k, *v))));
        assert_eq!(sorted.firsts.len(), sorted.blocks.len());
        for (first, block) in sorted.firsts.iter().zip(&sorted.blocks) {
            assert_eq!(block.keys.first(), Some(first));
            assert_eq!(block.keys.len(), block.values.len());
            assert!(block.keys.len() <= MOST);
        }
    }

    #[test]
    fn it_does_what_a_tree_does() {
        let mut below = random_numbers(0x2545_F491_4F6C_DD1D);
        // A few keys that are often used again, and many that seldom are.
        for keys in [1, 40, 1_000, 100_000] {
            let (mut sorted, mut expected) = (Sorted::new(), BTreeMap::new());
            check(&sorted, &expected);
            for turn in 0..6_000 {
                let key = below(keys);
                // It grows at first, and then shrinks to nothing.
                if below(6_000) > turn {
                    assert_eq!(sorted.insert(key, turn), expected.insert(key, turn));
                } else {
                    let some = expected.range(key..).next().map_or(key, |(key, _)| *key);
                    assert_eq!(sorted.remove(some), expected.remove(&some));
                }
                let key = below(keys + 2);
                assert_eq!(sorted.get(key), expected.get(&key).copied());
                let before = expected.range(..key).next_back();
                assert_eq!(sorted.last_before(key), before.map(|(k, v)| (*k, *v)));
                if turn % 100 == 0 {
                    check(&sorted, &expected);
                }
            }
            for (key, value) in std::mem::take(&mut expected) {
                assert_eq!(sorted.remove(key), Some(value));
            }
            check(&sorted, &expected);
        }
    }

    #[test]
    fn keys_in_order_fill_each_block() {
        let sorted: Sorted<_, _> = (0..10 * MOST).map(|key| (key, ())).collect();
        assert_eq!(sorted.blocks.len(), 10);
    }

    #[test]
    fn lists_are_the_same_however_they_were_made() {
        let forwards: Sorted<_, _> = (0..1_000).map(|key| (key, 0)).collect();
        let mut backwards: Sorted<_, _> = (0..1_000).rev().map(|key| (key, 0)).collect();
        assert_ne!(forwards.blocks.len(), backwards.blocks.len());
        assert_eq!(forwards, backwards);
        backwards.insert(500, 1);
        assert_ne!(forwards, backwards);
        backwards.remove(500);
        assert_ne!(forwards, backwards);
    }
}
