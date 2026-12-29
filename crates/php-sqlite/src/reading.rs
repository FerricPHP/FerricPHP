// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Queries that are read while other statements of the connection run.
//!
//! When something is rolled back, `SQLite` has the cursors of all queries note
//! their places, and they go on from there. The engine forgets the places, and
//! a query ends as if it had no more rows. But like `SQLite` it has cursors
//! note them before a statement writes to what they read. So before a rollback
//! each table of an open query is written to, with the values it has
//! ([`Readings::hold`]): the rollback takes that back too.
//!
//! The engine itself rolls back when a statement fails. One that may do so
//! beside an open query gets a savepoint here ([`Beside`]) that is rolled back
//! in place of that. A query whose places are lost all the same has an error
//! for its next row, never an end: `SQLITE_ABORT_ROLLBACK`. `SQLite` has it if
//! the schema was rolled back too and the query comes to a table again; one that
//! only has sorted rows left to give goes on ([`Reading::ahead`]).

use crate::ffi::step_blocking;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use turso_core as tc;
use turso_core::ast::ResolveType;
use turso_core::{Insn, LimboError, NamespaceId};

type Result<T> = std::result::Result<T, LimboError>;

/// A statement that reads.
#[derive(Default)]
pub(crate) struct Reading {
    program: RefCell<Option<tc::Program>>,
    /// How many rows it has given.
    rows: Cell<usize>,
    lost: Cell<Lost>,
}

/// Why a query can't go on.
#[derive(Clone, Copy, Default, PartialEq)]
enum Lost {
    #[default]
    No,
    /// Its places are lost.
    Places,
    /// What it was compiled for was rolled back.
    Schema,
}

/// The queries of a connection that began and aren't at their end.
#[derive(Default)]
pub(crate) struct Readings {
    open: RefCell<Vec<Rc<Reading>>>,
    /// Whether all of them know their places, whatever fails now.
    held: Cell<bool>,
    /// The rows [`Self::hold`] wrote, which `total_changes()` leaves out.
    pub uncounted: Cell<i64>,
}

/// While this lives, a query is open that is run to its end at once.
pub(crate) struct Open<'a>(&'a Readings, Option<Rc<Reading>>);

impl Drop for Open<'_> {
    fn drop(&mut self) {
        if let Some(reading) = &self.1 {
            self.0.ends(reading);
        }
    }
}

impl Reading {
    pub fn is_lost(&self) -> bool {
        self.lost.get() != Lost::No
    }

    /// It gives a row.
    pub fn gives(&self) {
        self.rows.set(self.rows.get() + 1);
    }

    /// `stmt`, whose places are lost, compiled again and run up to the row it
    /// has; none if that can't be. It is for tables `WITHOUT ROWID` with another
    /// index, which only `SQLite` makes: the engine can't write to them, so they
    /// have the same rows.
    pub fn again(&self, stmt: &mut tc::Statement) -> Option<tc::Statement> {
        let conn = Arc::clone(stmt.get_connection());
        let is_fixed = |(db, name): &(usize, String)| {
            conn.with_schema(*db, |schema| {
                let table = schema.get_btree_table(NamespaceId::ROOT, name);
                let mut others = schema.get_indices(NamespaceId::ROOT, name);
                table.is_some_and(|table| !table.has_rowid) && others.next().is_some()
            })
        };
        let tables = self.tables();
        if self.lost.get() != Lost::Places || tables.is_empty() || !tables.iter().all(is_fixed) {
            return None;
        }
        let row = |stmt: &tc::Statement| {
            let row = stmt.row()?;
            Some(row.get_values().cloned().collect::<Vec<_>>())
        };
        let last = row(stmt)?;
        stmt.reset().ok()?;
        let mut fresh = compiled(&conn, stmt).ok()?;
        for _ in 0..self.rows.get() {
            step_blocking(&mut fresh).ok().filter(|more| *more)?;
        }
        if row(&fresh)? != last {
            return None;
        }
        *self.program.borrow_mut() = Some(fresh.get_program().clone());
        self.lost.set(Lost::No);
        Some(fresh)
    }

    /// The tables it reads, with the numbers of their databases.
    fn tables(&self) -> Vec<(usize, String)> {
        let program = self.program.borrow();
        let Some(program) = &*program else {
            return Vec::new();
        };
        let table = |insn: &Insn| {
            let Insn::OpenRead { cursor_id, db, .. } = insn else {
                return None;
            };
            match &program.cursor_ref.get(*cursor_id)?.1 {
                tc::CursorType::BTreeTable(table) => Some((*db, table.name.as_str().to_string())),
                tc::CursorType::BTreeIndex(index) => Some((*db, index.table_name.clone())),
                _ => None,
            }
        };
        program.insns.iter().filter_map(table).collect()
    }

    /// What it does before its next row or its end, as far as its program tells:
    /// at which of its rows it is can't be asked for.
    fn ahead(&self) -> Ahead {
        let program = self.program.borrow();
        let Some(program) = &*program else {
            return Ahead::Unknown;
        };
        // An R*Tree has its rows there. `SQLite` reads many of them at a time.
        if self
            .tables()
            .iter()
            .any(|(_, name)| name.ends_with("_rowid"))
        {
            return Ahead::Unknown;
        }
        let rows = program.insns.iter().enumerate();
        let rows = rows.filter(|(_, insn)| matches!(insn, Insn::ResultRow { .. }));
        let mut all = rows.map(|(at, _)| ahead(program, at + 1));
        let first = all.next().unwrap_or(Ahead::Unknown);
        if all.all(|other| other == first) {
            first
        } else {
            Ahead::Unknown
        }
    }

    /// Whether it was compiled for another schema than there is now.
    fn is_of_another_schema(&self, conn: &Arc<tc::Connection>) -> bool {
        let program = self.program.borrow();
        program.as_ref().is_some_and(|p| is_changed(conn, p))
    }

    /// It can't go on, unless it has no use for a table anymore.
    fn lose(&self, why: Lost) {
        if self.ahead() != Ahead::Rows {
            self.lost.set(why);
        }
    }
}

/// What a query does next.
#[derive(Clone, Copy, PartialEq)]
enum Ahead {
    /// It comes to a table.
    Table,
    /// It gives a row or ends without.
    Rows,
    /// One of the two.
    Unknown,
}

/// Where an instruction leads to.
enum Leads {
    To(Vec<usize>),
    /// To a row, or the end.
    Row,
    Table,
    Unknown,
}

/// What `program` does from instruction `start` on.
fn ahead(program: &tc::Program, start: usize) -> Ahead {
    /// More than any loop without a table has.
    const MOST: usize = 2_000;
    // An instruction, and where the subroutines it is in return to.
    let mut seen = vec![(start, Vec::<(usize, usize)>::new())];
    let (mut table, mut row) = (false, false);
    let mut next = 0;
    while let Some((at, calls)) = seen.get(next).cloned() {
        next += 1;
        let (to, calls) = match program.insns.get(at) {
            Some(Insn::Gosub {
                target_pc,
                return_reg,
            }) => {
                let mut calls = calls;
                calls.retain(|(reg, _)| reg != return_reg);
                calls.push((*return_reg, at + 1));
                (vec![target_pc.as_offset_int() as usize], calls)
            }
            Some(Insn::Return {
                return_reg,
                can_fallthrough: false,
            }) => {
                let known = calls.iter().find(|(reg, _)| reg == return_reg);
                let to = known.map_or_else(
                    || {
                        let calls = program.insns.iter().enumerate();
                        let calls = calls.filter(|(_, insn)| {
                            matches!(insn, Insn::Gosub { return_reg: reg, .. } if reg == return_reg)
                        });
                        calls.map(|(at, _)| at + 1).collect()
                    },
                    |(_, to)| vec![*to],
                );
                (to, calls)
            }
            insn => match insn.map_or(Leads::Unknown, |insn| leads(program, at, insn)) {
                Leads::To(to) => (to, calls),
                Leads::Row => {
                    row = true;
                    continue;
                }
                Leads::Table => {
                    table = true;
                    continue;
                }
                Leads::Unknown => return Ahead::Unknown,
            },
        };
        for to in to {
            let state = (to, calls.clone());
            if !seen.contains(&state) {
                seen.push(state);
            }
        }
        if seen.len() > MOST {
            return Ahead::Unknown;
        }
    }
    match (table, row) {
        (true, false) => Ahead::Table,
        (false, true) => Ahead::Rows,
        _ => Ahead::Unknown,
    }
}

/// Where the instruction `insn` at `at` leads to.
fn leads(program: &tc::Program, at: usize, insn: &Insn) -> Leads {
    let to = |target: &tc::BranchOffset| target.as_offset_int() as usize;
    let (cursor, target) = match insn {
        Insn::ResultRow { .. } | Insn::Halt { .. } => return Leads::Row,
        Insn::OpenRead { .. } => return Leads::Table,
        Insn::Goto { target_pc } => return Leads::To(vec![to(target_pc)]),
        Insn::Jump {
            target_pc_lt,
            target_pc_eq,
            target_pc_gt,
        } => {
            let targets = [target_pc_lt, target_pc_eq, target_pc_gt];
            return Leads::To(targets.map(to).to_vec());
        }
        insn if only_computes(insn) => (None, None),
        insn => match jumps(insn) {
            Some((cursor, target)) => (cursor, Some(target)),
            None => match uses(insn) {
                Some(cursor) => (Some(cursor), None),
                None => return Leads::Unknown,
            },
        },
    };
    let is_table = |cursor: usize| {
        let opens =
            |insn: &Insn| matches!(insn, Insn::OpenRead { cursor_id, .. } if *cursor_id == cursor);
        match program.cursor_ref.get(cursor) {
            // Of the virtual ones only `sqlite_schema` is one in the file.
            Some((_, tc::CursorType::VirtualTable(table))) => {
                let mut names = table.columns.iter().filter_map(|c| c.name.as_deref());
                names.any(|name| name == "rootpage")
            }
            _ => program.insns.iter().any(opens),
        }
    };
    if cursor.is_some_and(is_table) {
        return Leads::Table;
    }
    Leads::To(std::iter::once(at + 1).chain(target.map(to)).collect())
}

/// The target of an instruction that may jump, and the cursor it moves or asks
/// for a row.
fn jumps(insn: &Insn) -> Option<(Option<usize>, &tc::BranchOffset)> {
    match insn {
        Insn::Next {
            cursor_id,
            pc_if_next: to,
            ..
        }
        | Insn::Prev {
            cursor_id,
            pc_if_prev: to,
            ..
        }
        | Insn::Rewind {
            cursor_id,
            pc_if_empty: to,
        }
        | Insn::Last {
            cursor_id,
            pc_if_empty: to,
        }
        | Insn::SeekRowid {
            cursor_id,
            target_pc: to,
            ..
        }
        | Insn::Found {
            cursor_id,
            target_pc: to,
            ..
        }
        | Insn::NotFound {
            cursor_id,
            target_pc: to,
            ..
        }
        | Insn::IfNullRow {
            cursor_id,
            target_pc: to,
            ..
        }
        | Insn::VNext {
            cursor_id,
            pc_if_next: to,
        }
        | Insn::VFilter {
            cursor_id,
            pc_if_empty: to,
            ..
        } => Some((Some(*cursor_id), to)),
        Insn::SorterNext { pc_if_next: to, .. }
        | Insn::SorterSort {
            pc_if_empty: to, ..
        }
        | Insn::SorterCompare {
            pc_when_nonequal: to,
            ..
        }
        | Insn::If { target_pc: to, .. }
        | Insn::IfNot { target_pc: to, .. }
        | Insn::IfPos { target_pc: to, .. }
        | Insn::IfNeg { target_pc: to, .. }
        | Insn::IsNull { target_pc: to, .. }
        | Insn::NotNull { target_pc: to, .. }
        | Insn::DecrJumpZero { target_pc: to, .. }
        | Insn::Eq { target_pc: to, .. }
        | Insn::Ne { target_pc: to, .. }
        | Insn::Lt { target_pc: to, .. }
        | Insn::Le { target_pc: to, .. }
        | Insn::Gt { target_pc: to, .. }
        | Insn::Ge { target_pc: to, .. }
        | Insn::Once {
            target_pc_when_reentered: to,
        } => Some((None, to)),
        _ => None,
    }
}

/// The cursor that an instruction without a jump reads or writes with.
fn uses(insn: &Insn) -> Option<usize> {
    match insn {
        Insn::Column { cursor_id, .. }
        | Insn::ColumnRange { cursor_id, .. }
        | Insn::RowId { cursor_id, .. }
        | Insn::RowData { cursor_id, .. }
        | Insn::VColumn { cursor_id, .. }
        | Insn::IdxInsert { cursor_id, .. }
        | Insn::Delete { cursor_id, .. }
        | Insn::Insert {
            cursor: cursor_id, ..
        }
        | Insn::NewRowid {
            cursor: cursor_id, ..
        }
        | Insn::Sequence { cursor_id, .. } => Some(*cursor_id),
        _ => None,
    }
}

/// Whether an instruction only works on values, or on rows that are sorted.
fn only_computes(insn: &Insn) -> bool {
    matches!(
        insn,
        Insn::SorterData { .. }
            | Insn::SorterOpen { .. }
            | Insn::SorterInsert { .. }
            | Insn::OpenPseudo { .. }
            | Insn::OpenEphemeral { .. }
            | Insn::ResetSorter { .. }
            | Insn::NullRow { .. }
            | Insn::Close { .. }
            | Insn::Null { .. }
            | Insn::Integer { .. }
            | Insn::Int64 { .. }
            | Insn::Real { .. }
            | Insn::String8 { .. }
            | Insn::Blob { .. }
            | Insn::Variable { .. }
            | Insn::Copy { .. }
            | Insn::Move { .. }
            | Insn::Add { .. }
            | Insn::Subtract { .. }
            | Insn::Multiply { .. }
            | Insn::Divide { .. }
            | Insn::Remainder { .. }
            | Insn::Concat { .. }
            | Insn::And { .. }
            | Insn::Or { .. }
            | Insn::Not { .. }
            | Insn::IsTrue { .. }
            | Insn::ZeroOrNull { .. }
            | Insn::AddImm { .. }
            | Insn::Cast { .. }
            | Insn::Affinity { .. }
            | Insn::RealAffinity { .. }
            | Insn::Compare { .. }
            | Insn::Function { .. }
            | Insn::MakeRecord { .. }
            | Insn::AggStep { .. }
            | Insn::AggInverse { .. }
            | Insn::AggValue { .. }
            | Insn::AggFinal { .. }
            | Insn::Noop
    )
}

/// Whether the engine leaves everything as it was before `e`.
fn is_refused(e: &LimboError) -> bool {
    matches!(
        e,
        LimboError::Busy
            | LimboError::BusySnapshot
            | LimboError::TableLocked
            | LimboError::TxError(_)
            | LimboError::StatementsInProgress(_)
            | LimboError::SchemaUpdated
    )
}

/// Takes note that `stmt` failed with `e`: a rollback of the engine's own may
/// have been part of that.
#[cold]
pub(crate) fn failed(stmt: &tc::Statement, e: &LimboError) {
    let program = stmt.get_program();
    let conn = stmt.get_connection();
    let undone =
        conn.get_auto_commit() || program.needs_stmt_subtransactions.load(Ordering::Relaxed);
    if program.is_readonly() || is_refused(e) || !undone {
        return;
    }
    if let Some(rules) = crate::dialect::rules(conn) {
        if !rules.readings.held.get() {
            rules.readings.lose(None);
        }
    }
}

impl Readings {
    pub fn any(&self) -> bool {
        !self.open.borrow().is_empty()
    }

    /// `stmt` begins to run, or has given its first row.
    pub fn begins(&self, reading: &Rc<Reading>, stmt: &tc::Statement) {
        let program = stmt.get_program();
        if !program.is_readonly() || program.cursor_ref.is_empty() {
            return;
        }
        *reading.program.borrow_mut() = Some(program.clone());
        let mut open = self.open.borrow_mut();
        if !open.iter().any(|other| Rc::ptr_eq(other, reading)) {
            reading.lost.set(Lost::No);
            reading.rows.set(0);
            open.push(Rc::clone(reading));
        }
    }

    pub fn ends(&self, reading: &Rc<Reading>) {
        if reading.program.take().is_some() {
            let mut open = self.open.borrow_mut();
            open.retain(|other| !Rc::ptr_eq(other, reading));
        }
    }

    /// [`Self::begins`] for one that is run to its end.
    pub fn runs(&self, stmt: &tc::Statement) -> Open<'_> {
        let program = stmt.get_program();
        let reads = program.is_readonly() && !program.cursor_ref.is_empty();
        let reading = reads.then(Rc::<Reading>::default);
        if let Some(reading) = &reading {
            self.begins(reading, stmt);
        }
        Open(self, reading)
    }

    /// The places of all of them are lost, but for `own`.
    pub fn lose(&self, own: Option<&Rc<Reading>>) {
        let open = self.open.borrow();
        let others = open
            .iter()
            .filter(|r| own.is_none_or(|own| !Rc::ptr_eq(r, own)));
        others.for_each(|reading| reading.lose(Lost::Places));
    }

    /// The schema was rolled back after [`Self::hold`]. As in `SQLite`, those
    /// that come to a table now can't go on.
    pub fn schema_is_undone(&self, conn: &Arc<tc::Connection>) {
        for reading in self.open.borrow().iter() {
            if reading.ahead() == Ahead::Table || reading.is_of_another_schema(conn) {
                reading.lose(Lost::Schema);
            }
        }
    }

    /// Has all of them note their places, as something is rolled back next: in
    /// `all` databases, as the engine does it for a savepoint, or in those that
    /// were written to. Queries of a table that can't be written to are lost.
    /// `lock` says whether a database can be written to.
    pub fn hold(&self, conn: &Arc<tc::Connection>, all: bool, lock: impl Fn(usize) -> bool) {
        let open: Vec<_> = self.open.borrow().clone();
        let mut known: Vec<((usize, String), bool)> = Vec::new();
        let (changes, total) = (conn.changes(), conn.total_changes());
        // Another program may be writing: then there is no waiting for it.
        let wait = conn.get_busy_timeout();
        conn.set_busy_timeout(Duration::ZERO);
        for reading in open.iter().filter(|r| !r.is_lost()) {
            let tables = reading.tables().into_iter();
            for table in tables.filter(|(db, _)| all || writes(conn, *db)) {
                let done = known
                    .iter()
                    .find(|(t, _)| *t == table)
                    .map(|(_, done)| *done);
                let done = done.unwrap_or_else(|| {
                    let done =
                        lock(table.0) && write_again(conn, table.0, &table.1).unwrap_or(false);
                    known.push((table, done));
                    done
                });
                if !done {
                    reading.lose(Lost::Places);
                }
            }
        }
        conn.set_busy_timeout(wait);
        conn.set_changes(changes);
        self.uncounted
            .set(self.uncounted.get() + conn.total_changes() - total);
    }
}

/// Whether database `db` may have been written to in this transaction.
fn writes(conn: &Arc<tc::Connection>, db: usize) -> bool {
    match db {
        0 => conn.is_in_write_tx(),
        1 => true,
        _ => conn
            .get_pager_from_database_index(&db)
            .map_or(true, |pager| pager.holds_write_lock()),
    }
}

/// Runs a statement of our own in the transaction there is. It isn't one of the
/// engine's internal ones: the connection wouldn't know that it wrote.
fn run(conn: &Arc<tc::Connection>, sql: &str) -> Result<()> {
    let _preparing = crate::dialect::preparing(conn);
    let mut stmt = conn.prepare(sql)?;
    let alone = &stmt.get_program().needs_stmt_subtransactions;
    alone.store(false, Ordering::Relaxed);
    while step_blocking(&mut stmt)? {}
    Ok(())
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Whether something may have been written in the transaction there is.
pub(crate) fn wrote(conn: &Arc<tc::Connection>) -> bool {
    conn.is_in_write_tx() || !matches!(database(conn, usize::MAX), Ok((_, 1)))
}

/// The name of database `db`, in SQL, and how many there are.
fn database(conn: &Arc<tc::Connection>, db: usize) -> Result<(Option<String>, usize)> {
    let mut stmt = conn.prepare_internal("PRAGMA database_list")?;
    let (mut name, mut count) = (None, 0);
    while step_blocking(&mut stmt)? {
        count += 1;
        if let Some(row) = stmt.row() {
            if row.get_value(0).to_string() == db.to_string() {
                name = Some(quoted(&row.get_value(1).to_string()));
            }
        }
    }
    Ok((name, count))
}

/// Whether the schema was changed in the transaction there is.
pub(crate) fn changed_schema(conn: &Arc<tc::Connection>) -> bool {
    use tc::connection::TransactionState::Write;
    let state = conn.get_tx_state();
    matches!(state, Write { schema_did_change } if schema_did_change)
}

/// What [`write_again`] needs to know of a table.
struct Written {
    /// The statements that write to it and to each index with only some of its
    /// rows, `{}` being its name.
    sql: Vec<String>,
    fires: bool,
    checks: bool,
}

impl Written {
    fn new(schema: &tc::schema::Schema, table: &str) -> Option<Self> {
        let root = NamespaceId::ROOT;
        let known = schema.get_btree_table(root, table)?;
        let columns = known.columns();
        let own = columns.iter().filter(|c| !c.is_generated());
        let own: Vec<(bool, &str)> = own
            .filter_map(|c| Some((c.is_rowid_alias(), c.name.as_deref()?)))
            .collect();
        let sql = if known.has_rowid {
            let mut free = ["rowid", "_rowid_", "oid"].into_iter();
            let rowid = free.find(|r| {
                !columns
                    .iter()
                    .filter_map(|c| c.name.as_deref())
                    .any(|name| name.eq_ignore_ascii_case(r))
            })?;
            let some = own.iter().any(|(is_rowid, _)| !is_rowid);
            let same = own.iter().filter(|(is_rowid, _)| *is_rowid != some);
            let same = same.map(|(_, name)| format!("{0} = {0}", quoted(name)));
            let same = same.collect::<Vec<_>>().join(", ");
            let which = schema.get_indices(root, table);
            let which = which.filter_map(|index| index.where_clause.as_ref());
            let which = which.map(|which| format!(" WHERE {which}"));
            let which = std::iter::once(String::new()).chain(which);
            which
                .map(|which| {
                    format!(
                        "UPDATE {{}} SET {same} WHERE {rowid} = \
                         (SELECT {rowid} FROM {{}}{which} LIMIT 1)"
                    )
                })
                .collect()
        } else {
            // The engine has no UPDATE for it: a row more, with a key of the
            // same type.
            let key = &known.primary_key_columns.first()?.0;
            let names = own.iter().map(|(_, name)| quoted(name));
            let values = own.iter().map(|(_, name)| {
                let column = quoted(name);
                if name.eq_ignore_ascii_case(key) {
                    format!(
                        "CASE typeof({column}) WHEN 'integer' THEN random() \
                         WHEN 'real' THEN random() + 0.5 \
                         WHEN 'text' THEN hex(randomblob(16)) ELSE randomblob(16) END"
                    )
                } else {
                    column
                }
            });
            let names = names.collect::<Vec<_>>().join(", ");
            let values = values.collect::<Vec<_>>().join(", ");
            vec![format!(
                "INSERT INTO {{}}({names}) SELECT {values} FROM {{}} LIMIT 1"
            )]
        };
        Some(Self {
            sql,
            fires: schema.get_triggers_for_table(root, table).next().is_some(),
            checks: !known.check_constraints.is_empty(),
        })
    }
}

/// Writes a row of `table` again as it is, and one of each index with only some
/// of them. False if that can't be.
fn write_again(conn: &Arc<tc::Connection>, db: usize, table: &str) -> Result<bool> {
    let database = match db {
        0 => Some("main".to_string()),
        1 => Some("temp".to_string()),
        _ => database(conn, db)?.0,
    };
    let written = conn.with_schema(db, |schema| Written::new(schema, table));
    let (Some(written), Some(database)) = (written, database) else {
        return Ok(false);
    };
    let name = format!("{database}.{}", quoted(table));
    let fires = |temp: &tc::schema::Schema| {
        let mut triggers = temp.get_triggers_for_table(NamespaceId::ROOT, table);
        triggers.next().is_some()
    };
    // The engine compiles all statements anew after a change of these.
    let triggers = conn.triggers_enabled() && (written.fires || conn.with_schema(1, fires));
    let keys = conn.foreign_keys_enabled();
    let checks = written.checks && !conn.check_constraints_ignored();
    if triggers {
        conn.set_triggers_enabled(false);
    }
    if keys {
        conn.set_foreign_keys_enabled(false);
    }
    if checks {
        conn.set_check_constraints_ignored(true);
    }
    let mut sql = written.sql.iter();
    let done = sql.try_for_each(|sql| run(conn, &sql.replace("{}", &name)));
    if triggers {
        conn.set_triggers_enabled(true);
    }
    if keys {
        conn.set_foreign_keys_enabled(true);
    }
    if checks {
        conn.set_check_constraints_ignored(false);
    }
    done.map(|()| true)
}

/// The savepoint of a statement that writes beside open queries.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct Beside {
    /// Whether it is a transaction for the statement alone, which `COMMIT` and
    /// `ROLLBACK` end.
    whole: bool,
    /// Whether it may fail with some of its rows written.
    partly: bool,
    /// Whether the schema was changed before it.
    changed: bool,
    /// Previous `readings.held` value to restore when this savepoint ends.
    was_held: bool,
    /// Whether the end of the savepoint is that of the transaction.
    commits: bool,
}

const SAVEPOINT: &str = "SAVEPOINT beside_queries";
const RELEASE: &str = "RELEASE beside_queries";

/// Whether the engine will compile `stmt` again when it runs.
fn is_stale(conn: &Arc<tc::Connection>, stmt: &tc::Statement) -> bool {
    let program = stmt.get_program();
    !program.is_compatible_with(conn) || is_changed(conn, program)
}

/// Whether the schema isn't the one `program` was compiled for.
fn is_changed(conn: &Arc<tc::Connection>, program: &tc::Program) -> bool {
    program.insns.iter().any(|insn| match insn {
        Insn::Transaction {
            db, schema_cookie, ..
        } => conn.with_schema(*db, |schema| schema.schema_version != *schema_cookie),
        _ => false,
    })
}

/// `stmt` compiled again, with the values it has.
fn compiled(conn: &Arc<tc::Connection>, stmt: &tc::Statement) -> Result<tc::Statement> {
    let _preparing = crate::dialect::preparing(conn);
    let mut fresh = conn.prepare(stmt.get_sql())?;
    for i in 1..=stmt.parameters_count().min(fresh.parameters_count()) {
        if let Some(i) = std::num::NonZero::new(i) {
            fresh.bind_at(i, stmt.parameter_value(i))?;
        }
    }
    Ok(fresh)
}

/// Whether `stmt` may roll back the whole transaction by itself.
fn rolls_back(conn: &Arc<tc::Connection>, stmt: &tc::Statement) -> bool {
    let program = stmt.get_program();
    let raises = |sql: &str| {
        let sql = sql.to_ascii_lowercase();
        sql.contains("raise") && sql.contains("rollback")
    };
    let calls = |insn: &Insn| matches!(insn, Insn::Program { .. });
    let fires = |db: usize| {
        conn.with_schema(db, |schema| {
            schema.triggers(NamespaceId::ROOT).any(|t| raises(&t.sql))
        })
    };
    matches!(program.resolve_type, ResolveType::Rollback)
        || program.insns.iter().any(calls)
            && (fires(1) || program.write_databases.iter().any(fires))
}

impl Beside {
    /// Begins it for `stmt`, if there are open queries to care about.
    pub fn begin(
        readings: &Readings,
        conn: &Arc<tc::Connection>,
        stmt: &mut tc::Statement,
        run: impl Fn(&str) -> Result<()>,
        lock: impl Fn(usize) -> bool,
    ) -> Result<Option<Self>> {
        if !readings.any() || stmt.get_program().is_readonly() {
            return Ok(None);
        }
        if is_stale(conn, stmt) {
            *stmt = compiled(conn, stmt)?;
        }
        let alone = &stmt.get_program().needs_stmt_subtransactions;
        let partly = alone.load(Ordering::Relaxed);
        let changed = !conn.get_auto_commit() && changed_schema(conn);
        let mut whole = false;
        let commits = conn.get_auto_commit();
        if commits {
            // The engine refuses it beside a statement that still writes.
            if run(SAVEPOINT).is_err() {
                return Ok(None);
            }
            if rolls_back(conn, stmt) {
                // Its places are noted now, and that takes the lock.
                run(RELEASE)?;
                run("BEGIN IMMEDIATE")?;
                whole = true;
            }
        } else if !partly && !rolls_back(conn, stmt) || run(SAVEPOINT).is_err() {
            return Ok(None);
        }
        let was_held = readings.held.get();
        if whole || rolls_back(conn, stmt) {
            readings.hold(conn, true, lock);
            readings.held.set(true);
        }
        let alone = &stmt.get_program().needs_stmt_subtransactions;
        alone.store(false, Ordering::Relaxed);
        Ok(Some(Self {
            whole,
            partly,
            changed,
            was_held,
            commits,
        }))
    }

    /// Ends it, `done` being how `stmt` ended. `commits` is asked before a
    /// transaction is committed, while it can still be undone.
    #[allow(clippy::too_many_arguments)]
    pub fn end<T>(
        self,
        readings: &Readings,
        conn: &Arc<tc::Connection>,
        stmt: &mut tc::Statement,
        done: Result<T>,
        run: impl Fn(&str) -> Result<()>,
        lock: impl Fn(usize) -> bool,
        commits: impl FnOnce() -> Result<()>,
    ) -> Result<T> {
        let program = stmt.get_program();
        let alone = &program.needs_stmt_subtransactions;
        alone.store(self.partly, Ordering::Relaxed);
        let fails_there = program.resolve_type == ResolveType::Fail;
        readings.held.set(self.was_held);
        let keeps = match &done {
            Ok(_) => true,
            Err(LimboError::Raise(how, _)) => *how == ResolveType::Fail,
            Err(e) if e.is_constraint_failure() && fails_there => {
                !matches!(e, LimboError::ForeignKeyConstraint(_))
            }
            Err(e) => !self.partly || is_refused(e),
        };
        if done.is_err() {
            let _ = stmt.reset();
        }
        if conn.get_auto_commit() {
            if self.changed {
                readings.schema_is_undone(conn);
            }
            return done;
        }
        let changes = conn.changes();
        let (release, undo) = if self.whole {
            ("COMMIT", "ROLLBACK")
        } else {
            (RELEASE, "ROLLBACK TO beside_queries")
        };
        if keeps && self.commits {
            if let Err(e) = commits() {
                // The savepoint can't be released either: that commits.
                readings.hold(conn, false, lock);
                // (It may tell of the same failure once more.)
                let undone = run("ROLLBACK");
                conn.set_changes(0);
                if !conn.get_auto_commit() {
                    undone?;
                }
                return Err(e);
            }
        }
        // A deferred key may refuse the end of the transaction.
        let ended = if keeps { run(release) } else { Ok(()) };
        if conn.get_auto_commit() && ended.is_err() {
            // What failed was the commit, and the engine has undone it all. The
            // places are noted in a transaction that never gets into the file.
            // (`run` would tell of the failure again, and leave it open.)
            self::run(conn, "BEGIN")?;
            readings.hold(conn, true, lock);
            self::run(conn, "ROLLBACK")?;
        } else if !keeps || ended.is_err() {
            readings.hold(conn, !self.whole, lock);
            let undone = run(undo);
            let undone = undone.and_then(|()| if self.whole { Ok(()) } else { run(release) });
            if undone.is_err() && self.commits && !conn.get_auto_commit() {
                // Nobody would end it.
                run("ROLLBACK")?;
            }
            undone?;
        }
        conn.set_changes(if ended.is_err() { 0 } else { changes });
        done.and_then(|done| ended.map(|()| done))
    }
}
