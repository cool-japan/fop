//! Short lists without memory of their own

use std::ops::{Deref, DerefMut};

/// A list whose first `N` items need no allocation. Hardly any joint has more frames or
/// spaces, and a paragraph asks for dozens of such lists.
#[derive(Clone, Debug)]
pub struct Few<T, const N: usize> {
    len: usize,
    /// The items while there are at most `N`. Those behind the end are copies of others.
    first: Option<[T; N]>,
    /// All items if there are more
    many: Vec<T>,
}

impl<T, const N: usize> Default for Few<T, N> {
    fn default() -> Self {
        Self {
            len: 0,
            first: None,
            many: Vec::new(),
        }
    }
}

impl<T: Copy, const N: usize> Few<T, N> {
    pub fn push(&mut self, item: T) {
        if self.len < N {
            self.first.get_or_insert([item; N])[self.len] = item;
        } else {
            if self.len == N {
                self.many.extend(self.first.into_iter().flatten());
            }
            self.many.push(item);
        }
        self.len += 1;
    }

    pub fn clear(&mut self) {
        self.len = 0;
        self.many.clear();
    }
}

impl<T, const N: usize> Deref for Few<T, N> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        match &self.first {
            Some(first) if self.len <= N => &first[..self.len],
            _ => &self.many,
        }
    }
}

impl<T, const N: usize> DerefMut for Few<T, N> {
    fn deref_mut(&mut self) -> &mut [T] {
        match &mut self.first {
            Some(first) if self.len <= N => &mut first[..self.len],
            _ => &mut self.many,
        }
    }
}

impl<T: Copy, const N: usize> Extend<T> for Few<T, N> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, items: I) {
        items.into_iter().for_each(|item| self.push(item));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_a_list_of_any_length() {
        let mut few: Few<usize, 3> = Few::default();
        for _ in 0..2 {
            assert!(few.is_empty());
            let mut all = Vec::new();
            for number in 0..8 {
                few.push(number);
                all.push(number);
                assert_eq!(*few, *all);
            }
            few.reverse();
            all.reverse();
            assert_eq!(*few, *all);
            few.clear();
            few.extend([7, 8]);
            few.reverse();
            assert_eq!(*few, [8, 7]);
            few.clear();
        }
    }
}
