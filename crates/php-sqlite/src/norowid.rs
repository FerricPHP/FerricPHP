// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Tables that `SQLite` made `WITHOUT ROWID`.
//!
//! Ours are ordinary tables (`rewrite::adapt_without_rowid`), but a file may
//! have been made by `SQLite`. The engine can read such a table and insert into
//! it, with three faults:
//!
//! * It expects an automatic index for the `PRIMARY KEY`, where `SQLite` makes
//!   none, and doesn't open the file when the table has a `UNIQUE` too
//!   ([`adapt`]).
//! * A row is stored with the key first, then the other columns. The engine
//!   puts the values in that order, and then converts them to the types of the
//!   columns in the order of the `CREATE TABLE`: in `t(v, k INTEGER PRIMARY
//!   KEY)` the text `'5'` for `v` became the number 5. So a table where this
//!   makes a difference can only be read ([`in_place`]).
//! * `DROP COLUMN` leaves the values of the column in the rows, where the next
//!   column has them then, and `ADD COLUMN` writes the `PRIMARY KEY` behind the
//!   `UNIQUE` constraints, whose indexes have other numbers then.
//!
//! What a statement does is seen in its program ([`refuses`]).

use crate::collations;
use crate::dialect::Rules;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use turso_core as tc;
use turso_core::ast::{Cmd, Stmt};
use turso_core::schema::{BTreeTable, Column, UniqueSet};
use turso_core::{CursorType, Insn, LimboError};

/// Whether a table `WITHOUT ROWID` was read from a file.
static SEEN: AtomicBool = AtomicBool::new(false);

/// Makes a table read from the schema one whose indexes the engine finds.
pub(crate) fn adapt(table: &mut BTreeTable) {
    if table.has_rowid {
        return;
    }
    SEEN.store(true, Ordering::Relaxed);
    // A `UNIQUE` of the same columns has none of its own either.
    let key: Vec<String> = table
        .primary_key_columns
        .iter()
        .map(|(n, _)| n.to_ascii_lowercase())
        .collect();
    let is_key = |set: &UniqueSet| {
        let columns = set.columns.iter().map(|c| c.name.to_ascii_lowercase());
        set.is_primary_key || columns.eq(key.iter().cloned())
    };
    if !table.unique_sets.iter().all(is_key) {
        table.unique_sets.retain(|set| !is_key(set));
    }
}

/// Whether a table has a `UNIQUE` beside its key, after [`adapt`].
fn has_unique(table: &BTreeTable) -> bool {
    table.unique_sets.iter().any(|set| !set.is_primary_key)
}

/// Whether each value of a row is converted to the type of its own column, or
/// to one that is the same.
fn in_place(table: &BTreeTable) -> bool {
    let columns = table.columns().iter().enumerate();
    let stored: Vec<(usize, &Column)> =
        columns.filter(|(_, c)| !c.is_virtual_generated()).collect();
    let converts = |c: &Column| {
        if table.is_strict {
            return c.ty_str.to_ascii_uppercase();
        }
        match c.affinity().aff_mask() {
            // INTEGER converts as NUMERIC does, and none as BLOB.
            'D' => "C".to_string(),
            '@' => "A".to_string(),
            other => other.to_string(),
        }
    };
    stored.iter().all(|(i, own)| {
        let taken = stored.get(table.logical_to_physical_column(*i));
        taken.is_some_and(|(_, taken)| converts(taken) == converts(own))
    })
}

/// Why `stmt` can't be run, if it would change such a table wrongly.
pub(crate) fn refuses(stmt: &tc::Statement, rules: &Rules) -> Option<LimboError> {
    if !SEEN.load(Ordering::Relaxed) {
        return None;
    }
    let tables: Vec<(usize, Arc<BTreeTable>)> = rules
        .tables()
        .into_iter()
        .filter(|(_, table)| !table.has_rowid)
        .collect();
    let refused = |(database, table): &(usize, Arc<BTreeTable>), why: &str| {
        let remedy = remedy(rules, *database);
        let name = table.name.as_str();
        LimboError::ParseError(format!("table {name}: {why}{remedy}"))
    };
    let inserts = "no row can be inserted, as it is WITHOUT ROWID and its columns are stored in another order than they are declared";
    let drops = "no column can be dropped, as it is WITHOUT ROWID";
    let adds = "no column can be added, as it is WITHOUT ROWID and has a UNIQUE constraint";
    let altered = |database: usize, name: &str| {
        let is = |(id, t): &&(usize, Arc<BTreeTable>)| {
            *id == database && t.name.as_str().eq_ignore_ascii_case(name)
        };
        tables.iter().find(is)
    };
    let program = stmt.get_program();
    // An `ALTER` that writes the rows inserts them before it says what it is.
    let alters = program.insns.iter().find_map(|insn| match insn {
        Insn::DropColumn { db, table, .. } => {
            altered(*db, table).map(|table| refused(table, drops))
        }
        Insn::AddColumn { data } => altered(data.db, &data.table)
            .filter(|(_, table)| has_unique(table))
            .map(|table| refused(table, adds)),
        _ => None,
    });
    let writes = |insn: &Insn| match insn {
        Insn::Insert { cursor, .. } => {
            let Some((_, CursorType::BTreeTable(table))) = program.cursor_ref.get(*cursor) else {
                return None;
            };
            if table.has_rowid || in_place(table) {
                return None;
            }
            let is = |(_, t): &&(usize, Arc<BTreeTable>)| {
                t.root_page == table.root_page && t.name.as_str() == table.name.as_str()
            };
            let of_main = (tc::MAIN_DB_ID, Arc::clone(table));
            Some(refused(tables.iter().find(is).unwrap_or(&of_main), inserts))
        }
        Insn::Program { program, .. } => {
            let mut wrong = tables.iter().filter(|(_, t)| !in_place(t)).peekable();
            wrong.peek()?;
            // The type of this one has no name outside the engine.
            let program = format!("{program:?}").to_ascii_lowercase();
            wrong
                .find(|(_, table)| inserts_into(&program, table))
                .map(|table| refused(table, inserts))
        }
        _ => None,
    };
    alters.or_else(|| program.insns.iter().find_map(writes))
}

/// Whether the program of a trigger inserts into `table`. It is given as its
/// `Debug` text in lower case, in which those of the triggers it fires are too.
fn inserts_into(program: &str, table: &BTreeTable) -> bool {
    let lower = |text: String| text.to_ascii_lowercase();
    let name = lower(format!("{:?} }}", table.name.as_str()));
    let opened = lower(format!(
        "BTreeTable {{ root_page: {}, name: {:?}, ",
        table.root_page, table.name
    ));
    let first = |text: &str, field: &str, value: &str| {
        let found = text.split_once(field);
        found.is_some_and(|(_, rest)| rest.starts_with(value))
    };
    let mut inserts = program.split("insert { cursor: ").skip(1);
    let mut opens = program.split(&opened).skip(1);
    inserts.any(|insert| first(insert, "table_name: ", &name))
        && opens.any(|table| first(table, "has_rowid: ", "false"))
}

/// What helps, where it is possible: `VACUUM` copies the rows into a table as
/// ours are. The engine has it for the main database, and it is refused for a
/// file with a collation of the application.
fn remedy(rules: &Rules, database: usize) -> &'static str {
    if !rules.can_vacuum(database) || collations::any() {
        ""
    } else if database == tc::MAIN_DB_ID {
        "; VACUUM turns it into an ordinary table"
    } else {
        "; VACUUM turns it into an ordinary table when its file is opened by itself"
    }
}

/// Why `sql`, read as `cmd` while a statement runs, can't be run. The engine
/// prepares it again after a change of the schema, which may have made such a
/// table or a trigger that writes to one: it is looked at once more.
pub(crate) fn refuses_again(sql: &str, cmd: Option<&Cmd>, rules: &Rules) -> Option<LimboError> {
    use Stmt::{AlterTable, Delete, Insert, Update};
    let writes = matches!(
        cmd,
        Some(Cmd::Stmt(
            Insert { .. } | Update(_) | Delete { .. } | AlterTable(_)
        ))
    );
    if !writes || !SEEN.load(Ordering::Relaxed) {
        return None;
    }
    // An error is the engine's to report.
    refuses(&rules.prepared(sql)?, rules)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_is_in_place_when_the_types_are_in_both_orders_the_same() {
        for (columns, expected) in [
            ("k INTEGER PRIMARY KEY, v, w TEXT", true),
            ("v, k INTEGER PRIMARY KEY", false),
            ("v TEXT, k INTEGER PRIMARY KEY", false),
            ("v TEXT, k VARCHAR(9) PRIMARY KEY", true),
            ("v NUMERIC, k INTEGER PRIMARY KEY", true),
            ("v BLOB, k PRIMARY KEY", true),
            ("v REAL, k INTEGER PRIMARY KEY", false),
            ("a TEXT, b INTEGER, PRIMARY KEY(a, b)", true),
            ("a TEXT, b INTEGER, PRIMARY KEY(b, a)", false),
            ("a TEXT, b INTEGER, c TEXT, PRIMARY KEY(c, b, a)", true),
            ("g TEXT AS (k), k INTEGER PRIMARY KEY, v", true),
            ("g TEXT AS (k) STORED, k INTEGER PRIMARY KEY, v", false),
        ] {
            let sql = format!("CREATE TABLE t({columns}) WITHOUT ROWID");
            let dialect = crate::dialect::PhpDialect::new();
            let table = BTreeTable::from_stored_sql(&dialect, &sql, 2, false).expect(&sql);
            assert!(!table.has_rowid, "{sql}");
            assert_eq!(in_place(&table), expected, "{sql}");
        }
        let strict = |columns: &str| {
            let sql = format!("CREATE TABLE t({columns}) STRICT, WITHOUT ROWID");
            let dialect = crate::dialect::PhpDialect::new();
            in_place(&BTreeTable::from_stored_sql(&dialect, &sql, 2, false).expect(&sql))
        };
        assert!(strict("v TEXT, k TEXT PRIMARY KEY"));
        assert!(!strict("v ANY, k TEXT PRIMARY KEY"));
    }
}
