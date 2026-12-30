// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The programs of the statements a connection prepared last, by their text. An
//! application prepares the same text for each query of a loop, and to compile a
//! query costs more than to run it. The engine never changes a program, and what
//! a statement does with one (its cursors, registers and parameters) is its own,
//! so statements that are open at once share it.

use std::sync::Arc;
use turso_core as tc;
use turso_core::schema::Schema;
use turso_core::PreparedProgram;

/// How many programs a connection keeps, and the longest text of one: a page has
/// few statements that it runs again and again, and those with their values in
/// the text don't come back.
const MOST: usize = 16;
const LONGEST: usize = 2048;

#[derive(Default)]
pub(crate) struct Programs {
    /// The text of each and its program, the one used last first.
    all: Vec<(Box<[u8]>, Arc<PreparedProgram>)>,
    /// The schema they were compiled with. While it is held here the engine
    /// changes a copy of it: another one, even with the same version (after a
    /// rollback), is another object.
    schema: Option<Arc<Schema>>,
}

impl Programs {
    /// Whether what was compiled for `conn` can still run as it is. The engine
    /// counts the changes of its settings, functions and attached databases.
    fn are_valid(&self, conn: &tc::Connection) -> bool {
        let schema = conn.current_schema();
        self.schema
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(s, &schema))
            && self.all.iter().all(|(_, p)| p.is_compatible_with(conn))
    }

    /// The program of `sql`, if it is there and nothing changed since.
    pub fn of(&mut self, conn: &tc::Connection, sql: &[u8]) -> Option<Arc<PreparedProgram>> {
        let at = self.all.iter().position(|(text, _)| **text == *sql)?;
        if !self.are_valid(conn) {
            *self = Programs::default();
            return None;
        }
        self.all[..=at].rotate_right(1);
        Some(Arc::clone(&self.all[0].1))
    }

    /// Keeps the program of `stmt`, which was prepared from `sql`.
    pub fn keep(&mut self, conn: &tc::Connection, sql: &[u8], stmt: &tc::Statement) {
        let program = stmt.get_program().prepared();
        if sql.len() > LONGEST || !program.is_compatible_with(conn) {
            return;
        }
        if !self.are_valid(conn) {
            self.all.clear();
            self.schema = Some(conn.current_schema());
        }
        self.all.truncate(MOST - 1);
        self.all.insert(0, (sql.into(), Arc::clone(program)));
    }
}

/// Whether a statement that begins with the word at the start of `sql` has a
/// program to keep.
pub(crate) fn has_one(sql: &[u8]) -> bool {
    const WORDS: [&[u8]; 7] = [
        b"select", b"insert", b"update", b"delete", b"replace", b"with", b"values",
    ];
    begins_with(sql, &WORDS)
}

/// Whether it leaves what others were compiled with. What isn't sure to does not:
/// a pragma, `ATTACH`, `ANALYZE` and all that changes the schema.
pub(crate) fn leaves_others(sql: &[u8]) -> bool {
    const WORDS: [&[u8]; 6] = [
        b"begin",
        b"commit",
        b"end",
        b"rollback",
        b"savepoint",
        b"release",
    ];
    has_one(sql) || begins_with(sql, &WORDS)
}

fn begins_with(sql: &[u8], words: &[&[u8]]) -> bool {
    let sql = sql.trim_ascii_start();
    let end = sql.iter().position(|b| !b.is_ascii_alphabetic());
    let word = &sql[..end.unwrap_or(sql.len())];
    let first = word.first().map(u8::to_ascii_lowercase);
    words
        .iter()
        .any(|w| w.first().copied() == first && w.eq_ignore_ascii_case(word))
}
