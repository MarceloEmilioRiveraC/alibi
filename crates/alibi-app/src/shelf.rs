//! What was read from the history to be looked at: outputs, pictures and recordings. The ones
//! nobody looked at for the longest make room for new ones, so a long day does not fill the
//! memory. Whatever goes can be read again.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;

pub struct Shelf {
    kept: HashMap<String, (Arc<[u8]>, Cell<u64>)>,
    bytes: usize,
    most: usize,
    looks: Cell<u64>,
}

impl Shelf {
    pub fn new(most: usize) -> Self {
        Self {
            kept: HashMap::new(),
            bytes: 0,
            most,
            looks: Cell::new(0),
        }
    }

    fn look(&self) -> u64 {
        self.looks.set(self.looks.get() + 1);
        self.looks.get()
    }

    pub fn get(&self, key: &str) -> Option<&Arc<[u8]>> {
        let (bytes, last) = self.kept.get(key)?;
        last.set(self.look());
        Some(bytes)
    }

    /// Keeps it, whatever its size, and says what had to go.
    pub fn keep(&mut self, key: String, bytes: Arc<[u8]>) -> Vec<String> {
        self.bytes += bytes.len();
        let look = Cell::new(self.look());
        if let Some((old, _)) = self.kept.insert(key, (bytes, look)) {
            self.bytes -= old.len();
        }
        let mut gone = Vec::new();
        while self.bytes > self.most && self.kept.len() > 1 {
            let oldest = self.kept.iter().min_by_key(|(_, (_, look))| look.get());
            let Some(key) = oldest.map(|(key, _)| key.clone()) else {
                break;
            };
            if let Some((bytes, _)) = self.kept.remove(&key) {
                self.bytes -= bytes.len();
            }
            gone.push(key);
        }
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_nobody_looks_at_goes_first_and_the_newest_always_stays() {
        let mut shelf = Shelf::new(100);
        let of = |n: usize| -> Arc<[u8]> { vec![0; n].into() };
        assert!(shelf.keep("a".into(), of(40)).is_empty());
        assert!(shelf.keep("b".into(), of(40)).is_empty());
        shelf.get("a");
        assert_eq!(shelf.keep("c".into(), of(40)), ["b"]);
        assert!(shelf.get("a").is_some() && shelf.get("b").is_none());
        // The same again is not counted twice.
        assert!(shelf.keep("c".into(), of(50)).is_empty());
        assert_eq!(shelf.keep("film".into(), of(900)).len(), 2);
        assert!(shelf.get("film").is_some());
        assert_eq!(shelf.keep("d".into(), of(10)), ["film"]);
    }
}
