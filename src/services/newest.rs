use std::borrow::Borrow;
use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

/// The newest few of something, by key.
pub struct Newest<K, T> {
    room: usize,
    kept: Mutex<VecDeque<(K, T)>>,
}

impl<K: PartialEq, T: Clone> Newest<K, T> {
    pub fn new(room: usize) -> Self {
        Self {
            room,
            kept: Mutex::new(VecDeque::new()),
        }
    }

    pub fn get<Q: PartialEq + ?Sized>(&self, key: &Q) -> Option<T>
    where
        K: Borrow<Q>,
    {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);

        kept.iter()
            .find(|(k, _)| k.borrow() == key)
            .map(|(_, value)| value.clone())
    }

    pub fn put(&self, key: K, value: T) {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);

        kept.retain(|(k, _)| *k != key);
        kept.push_front((key, value));
        kept.truncate(self.room);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_are_kept() {
        let kept = Newest::new(2);
        for key in ["a", "b", "c"] {
            kept.put(key, ());
        }

        assert!(kept.get("a").is_none());
        assert!(kept.get("c").is_some());
    }
}
