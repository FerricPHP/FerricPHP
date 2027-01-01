// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The programs of the statements a connection prepared last, by their text. An
//! application prepares the same text for each query of a loop, and to compile a
//! query costs more than to run it. The engine never changes a program, and what
//! a statement does with one (its cursors, registers and parameters) is its own,
//! so statements that are open at once share it.
//!
//! In php-fpm each request opens its database anew. What a connection has of the
//! schema and of programs when it closes stays with its thread for the next one,
//! which takes it if the database has the same schema: the engine compares the
//! version and all rows of `sqlite_schema` when it opens a file
//! ([`tc::SchemaStore`]). Only the last database's is kept.

use crate::alike::{self, Alike};
use std::cell::RefCell;
use std::sync::Arc;
use turso_core as tc;
use turso_core::schema::Schema;
use turso_core::PreparedProgram;

/// How many programs a connection keeps, and the longest text of one: a page has
/// few statements that it runs again and again, and those with their values in
/// the text don't come back.
const MOST: usize = 16;
pub(crate) const LONGEST: usize = 2048;

/// The most instructions of the programs that stay for the next connection, each
/// about 60 bytes and what it points to.
const MOST_INSNS: usize = 2000;

/// What a connection leaves to the next one of its thread.
#[derive(Default)]
struct Left {
    schemas: Arc<tc::SchemaStore>,
    programs: Programs,
    settings: Settings,
}

thread_local! {
    static LEFT: RefCell<Left> = RefCell::default();
}

/// What a program depends on besides its text and the schema, for a connection
/// that has no functions, collations or other settings of its own.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Settings {
    pub foreign_keys: bool,
    pub readonly: bool,
}

/// What is known of the statements with one [`Alike::key`].
enum OfAlike {
    /// There was one.
    Seen,
    /// Parameters make another program of it.
    Other,
    Program(Arc<PreparedProgram>),
}

impl OfAlike {
    fn program(&self) -> Option<&Arc<PreparedProgram>> {
        match self {
            Self::Program(program) => Some(program),
            Self::Seen | Self::Other => None,
        }
    }
}

#[derive(Default)]
pub(crate) struct Programs {
    /// The text of each and its program, the one used last first.
    all: Vec<(Box<[u8]>, Arc<PreparedProgram>)>,
    /// The same of statements that differ in their values: [`Alike::key`].
    alike: Vec<(Box<[u8]>, OfAlike)>,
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
            && self
                .alike
                .iter()
                .filter_map(|(_, of)| of.program())
                .all(|p| p.is_compatible_with(conn))
    }

    /// Forgets all when that can't run any more.
    fn refresh(&mut self, conn: &tc::Connection) {
        if !self.are_valid(conn) {
            self.all.clear();
            self.alike.clear();
            self.schema = Some(conn.current_schema());
        }
    }

    /// The program of the statements like `like`, if there is one.
    pub fn of_alike(
        &mut self,
        conn: &tc::Connection,
        like: &Alike,
    ) -> Option<Arc<PreparedProgram>> {
        let at = self.alike.iter().position(|(key, _)| **key == *like.key)?;
        if !self.are_valid(conn) {
            *self = Programs::default();
            return None;
        }
        self.alike[..=at].rotate_right(1);
        self.alike[0].1.program().map(Arc::clone)
    }

    /// Notes `like`, whose statement was prepared as it is written: `stmt`. When
    /// it is the second one, `prepare` makes the one with parameters.
    pub fn learn(
        &mut self,
        conn: &tc::Connection,
        like: &Alike,
        stmt: &tc::Statement,
        prepare: impl FnOnce(&str) -> Option<tc::Statement>,
    ) {
        let written = stmt.get_program().prepared();
        if !written.is_compatible_with(conn) {
            return;
        }
        self.refresh(conn);
        let Some(at) = self.alike.iter().position(|(key, _)| **key == *like.key) else {
            self.alike.truncate(MOST - 1);
            self.alike
                .insert(0, (like.key.as_slice().into(), OfAlike::Seen));
            return;
        };
        if !matches!(self.alike[at].1, OfAlike::Seen) {
            return;
        }
        // An index of some rows can be right for one value and not for another.
        let schema = conn.current_schema();
        let of_some_rows = |index: &Arc<tc::schema::Index>| index.where_clause.is_some();
        let has_one = || schema.all_indexes().any(of_some_rows);
        let made = (!has_one()).then(|| prepare(like.text())).flatten();
        let program = made.map(|made| Arc::clone(made.get_program().prepared()));
        let same = program.filter(|program| alike::is_same(written, program, &like.values));
        self.alike[at].1 = same.map_or(OfAlike::Other, OfAlike::Program);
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

    /// Adds what the last connection of this thread left, if that had the schema
    /// `conn` has and the same `settings`.
    pub fn take(&mut self, conn: &tc::Connection, settings: Settings) {
        let schema = conn.current_schema();
        let left = LEFT.try_with(|left| {
            let mut left = left.try_borrow_mut().ok()?;
            let same = |s: &Arc<Schema>| Arc::ptr_eq(s, &schema);
            let fits = left.settings == settings && left.programs.schema.as_ref().is_some_and(same);
            fits.then(|| std::mem::take(&mut left.programs))
        });
        let Ok(Some(mut left)) = left else { return };
        self.refresh(conn);
        left.all
            .retain_mut(|(_, program)| PreparedProgram::move_to(program, conn));
        self.all.append(&mut left.all);
        self.all.truncate(MOST);
        left.alike.retain_mut(|(_, of)| match of {
            OfAlike::Program(program) => PreparedProgram::move_to(program, conn),
            OfAlike::Seen | OfAlike::Other => true,
        });
        self.alike.append(&mut left.alike);
        self.alike.truncate(MOST);
    }

    /// Leaves them to the next connection of this thread, when `conn` closes, if
    /// its schema is still the one that was read when the file was opened.
    pub fn leave(mut self, conn: &tc::Connection, settings: Settings) {
        if (self.all.is_empty() && self.alike.is_empty()) || !self.are_valid(conn) {
            return;
        }
        let mut room = MOST_INSNS;
        let mut has_room = |program: &Arc<PreparedProgram>| {
            // One that doesn't read the file runs while another process locks it.
            let left = room.checked_sub(program.insns.len());
            let left = left.filter(|_| program.reads_database_file);
            room = left.unwrap_or(room);
            left.is_some()
        };
        self.alike
            .retain(|(_, of)| of.program().is_none_or(&mut has_room));
        self.all.retain(|(_, program)| has_room(program));
        let _ = LEFT.try_with(|left| {
            let mut left = left.try_borrow_mut().ok()?;
            let known = left.schemas.schema()?;
            let same = |schema| Arc::ptr_eq(schema, &known);
            if self.schema.as_ref().is_some_and(same) {
                (left.programs, left.settings) = (self, settings);
            }
            Some(())
        });
    }

    /// Keeps the program of `stmt`, which was prepared from `sql`.
    pub fn keep(&mut self, conn: &tc::Connection, sql: &[u8], stmt: &tc::Statement) {
        let program = stmt.get_program().prepared();
        if sql.len() > LONGEST || !program.is_compatible_with(conn) {
            return;
        }
        self.refresh(conn);
        self.all.truncate(MOST - 1);
        self.all.insert(0, (sql.into(), Arc::clone(program)));
    }
}

/// Where the engine finds the schema that was read last, and leaves the one it
/// reads.
pub(crate) fn schemas() -> Option<Arc<tc::SchemaStore>> {
    LEFT.try_with(|left| Arc::clone(&left.borrow().schemas))
        .ok()
}

/// Whether the last connection of this thread left a program of `sql`, or knew
/// statements like `like`.
pub(crate) fn has_left(sql: &[u8], like: Option<&Alike>) -> bool {
    let has = |left: &RefCell<Left>| {
        let left = &left.borrow().programs;
        left.all.iter().any(|(text, _)| **text == *sql)
            || like.is_some_and(|like| left.alike.iter().any(|(key, _)| **key == *like.key))
    };
    LEFT.try_with(has).unwrap_or(false)
}

/// Frees the programs that were left when their schema is not in [`schemas`] any
/// more.
pub(crate) fn drop_stale() {
    let _ = LEFT.try_with(|left| {
        let mut left = left.borrow_mut();
        let known = left.schemas.schema();
        let of_known = |schema| known.as_ref().is_some_and(|k| Arc::ptr_eq(k, schema));
        if !left.programs.schema.as_ref().is_none_or(of_known) {
            left.programs = Programs::default();
        }
    });
}

/// Whether the pragma `name` changes nothing that a statement is compiled with
/// but what [`Settings`] has.
pub(crate) fn is_harmless(name: &str) -> bool {
    const NAMES: [&str; 8] = [
        "busy_timeout",
        "cache_size",
        "foreign_keys",
        "journal_mode",
        "journal_size_limit",
        "mmap_size",
        "synchronous",
        "temp_store",
    ];
    NAMES.iter().any(|n| n.eq_ignore_ascii_case(name))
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
