// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
// Follows SQLite 3.45.1 src/vdbe.c (`OP_Savepoint`), whose authors dedicated
// it to the public domain.
//! The savepoints of a transaction that has not read the database file.
//!
//! `SQLite` only notes the name: the first statement that reads takes the lock,
//! and waits for it. The engine reads at once, and what it has read then may be
//! old when the first statement writes. So it gets the names when that
//! statement has its locks.

/// The savepoints that are open, the outermost first, as long as the engine
/// does not know all there is to know about them.
#[derive(Debug, Default)]
pub(crate) struct Savepoints {
    names: Vec<String>,
    /// How many of them the engine has.
    given: usize,
    /// Whether the outermost one began the transaction. The engine had a
    /// `BEGIN` for it.
    began: bool,
}

impl Savepoints {
    /// Whether what happens to savepoints has to be noted here.
    pub fn any(&self) -> bool {
        !self.names.is_empty()
    }

    /// The transaction has ended.
    pub fn clear(&mut self) {
        *self = Savepoints::default();
    }

    /// The savepoint `name` stands for: the innermost one of that name.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.names
            .iter()
            .rposition(|n| n.eq_ignore_ascii_case(name))
    }

    /// Whether the transaction ends when savepoint number `at` is released.
    pub fn ends(&self, at: usize) -> bool {
        self.began && at == 0
    }

    /// Notes that the next one begins a transaction.
    pub fn begin(&mut self) {
        self.clear();
        self.began = true;
    }

    /// Notes a new savepoint; `given` says whether the engine has it.
    pub fn open(&mut self, name: String, given: bool) {
        self.names.push(name);
        if given {
            self.gave();
        }
    }

    /// Leaves the outermost `count` ones.
    pub fn keep(&mut self, count: usize) {
        self.names.truncate(count);
        self.given = self.given.min(count);
    }

    /// The next one the engine has to be told of.
    pub fn next(&self) -> Option<&str> {
        self.names.get(self.given).map(String::as_str)
    }

    /// Notes that the engine has the [`Self::next`] one. When it has them all,
    /// it only needs help to end a transaction it did not see one begin.
    pub fn gave(&mut self) {
        self.given += 1;
        if self.given >= self.names.len() && !self.began {
            self.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_mean_the_innermost_one() {
        let mut all = Savepoints::default();
        assert!(!all.any());
        all.begin();
        for name in ["a", "b", "A"] {
            all.open(name.to_string(), false);
        }
        assert_eq!(
            (all.find("a"), all.find("B"), all.find("c")),
            (Some(2), Some(1), None)
        );
        all.keep(2);
        assert_eq!(all.find("a"), Some(0));
        assert!(all.ends(0) && !all.ends(1));
    }

    #[test]
    fn the_engine_gets_them_in_order() {
        let mut all = Savepoints::default();
        all.open("a".to_string(), false);
        all.open("b".to_string(), false);
        assert_eq!(all.next(), Some("a"));
        all.gave();
        assert_eq!(all.next(), Some("b"));
        all.gave();
        // It knows as much as we do now.
        assert!(!all.any() && all.next().is_none());
        all.begin();
        all.open("a".to_string(), false);
        all.gave();
        assert!(all.any() && all.next().is_none());
        all.open("b".to_string(), true);
        assert!(all.next().is_none());
        all.keep(1);
        all.open("c".to_string(), false);
        assert_eq!(all.next(), Some("c"));
    }
}
