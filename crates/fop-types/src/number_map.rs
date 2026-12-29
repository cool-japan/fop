//! Maps whose keys are numbers that the program itself gives out
//!
//! Such keys are numbers of nodes, frames and glyphs, and addresses of shared objects. No
//! document can choose them, so that a hash that is quick is enough. Names and ids of a
//! document stay in the maps of the standard library, which no choice of keys makes slow.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// A map by numbers
pub type NumberMap<K, V> = HashMap<K, V, BuildHasherDefault<NumberHasher>>;

/// A set of numbers
pub type NumberSet<K> = HashSet<K, BuildHasherDefault<NumberHasher>>;

/// An odd number with its bits spread evenly: 2^64 divided by the golden ratio
const FACTOR: u64 = 0x9E37_79B9_7F4A_7C15;

/// Multiplies the numbers of a key together.
#[derive(Clone, Copy, Debug, Default)]
pub struct NumberHasher(u64);

impl NumberHasher {
    fn add(&mut self, number: u64) {
        self.0 = (self.0.rotate_left(5) ^ number).wrapping_mul(FACTOR);
    }
}

impl Hasher for NumberHasher {
    fn finish(&self) -> u64 {
        // A map takes the lowest bits, which know nothing of the higher ones of a key.
        self.0 ^ (self.0 >> 32)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.add(byte.into());
        }
    }

    fn write_u8(&mut self, number: u8) {
        self.add(number.into());
    }

    fn write_u16(&mut self, number: u16) {
        self.add(number.into());
    }

    fn write_u32(&mut self, number: u32) {
        self.add(number.into());
    }

    fn write_u64(&mut self, number: u64) {
        self.add(number);
    }

    fn write_usize(&mut self, number: usize) {
        self.add(number as u64);
    }

    fn write_isize(&mut self, number: isize) {
        self.add(number as u64);
    }

    fn write_i64(&mut self, number: i64) {
        self.add(number as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::BuildHasher;

    /// A thousand numbers in a row, or addresses in steps of 16 and 4096, fill a map of 2048
    /// places about as evenly as chance does: of 1000 keys, 1000 - 2048 * (1 - e^(-1000/2048))
    /// = 209 meet another one.
    #[test]
    fn numbers_in_a_row_are_spread() {
        let hasher = BuildHasherDefault::<NumberHasher>::default();
        for step in [1_usize, 16, 4096] {
            let places = (0..1000).map(|n| hasher.hash_one(n * step) % 2048);
            let places: HashSet<u64> = places.collect();
            assert!(places.len() > 700, "{step}: {}", places.len());
        }
    }
}
