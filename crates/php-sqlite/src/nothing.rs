// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A `CREATE ... IF NOT EXISTS` of something that is there, and a `DROP ... IF
//! EXISTS` of something that isn't.
//!
//! `SQLite` reads the schema for them and no more, so they neither wait for
//! another connection that writes nor need a file that can be written to. The
//! engine finds out while it compiles them too, but its program begins to write
//! all the same: it gets one that begins to read ([`only_reads`]).
//!
//! That one compares the version of the schema when it runs, too. If somebody
//! has changed it since, there may be something to do: then the statement is
//! prepared again ([`is_stale`]), with all that is done beside it, which the
//! engine by itself would leave out.

use crate::compat::{quoted, statement_end, tokens, Instead};
use crate::dialect::{self, Rules};
use crate::ffi::{after_keyword, starts_with_keyword, without_explain};
use std::sync::Arc;
use turso_core as tc;
use turso_core::ast::{Cmd, CreateVirtualTable, Name, Stmt};
use turso_core::{Insn, LimboError, PrepareContext, PreparedProgram, Program, QueryMode};
use turso_core::{TransactionMode, MAIN_DB_ID};

/// What the engine prepares when it finds another schema than the one in which
/// there was nothing to do. It does nothing either.
const STALE: &str = "PRAGMA legacy_file_format=0 -- it has to be prepared again";

/// What stands for a `DROP ... IF EXISTS` in a database that isn't there. It does
/// nothing later either, when there is one.
pub(crate) const NOWHERE: &str = "PRAGMA legacy_file_format /* of no database */ =0";

/// How often a statement is prepared again because of another schema
/// (`SQLITE_MAX_SCHEMA_RETRY`).
pub(crate) const MOST_TRIES: usize = 50;

/// Whether `sql` is a `CREATE` or a `DROP`. Of most statements the first letter
/// says that they aren't.
pub(crate) fn makes_or_drops(sql: &[u8]) -> bool {
    let first = sql.first().map_or(b' ', u8::to_ascii_lowercase);
    if first.is_ascii_lowercase() && !matches!(first, b'c'..=b'e') {
        return false;
    }
    let sql = without_explain(sql);
    starts_with_keyword(sql, b"create") || starts_with_keyword(sql, b"drop")
}

/// Whether `stmt` stands for a `DROP` in a database that isn't there.
pub(crate) fn is_nowhere(stmt: &tc::Statement) -> bool {
    stmt.get_sql().ends_with(NOWHERE)
}

fn begins(stmt: &tc::Statement) -> bool {
    let mut all = stmt.get_program().prepared().insns.iter();
    all.any(|insn| matches!(insn, Insn::Transaction { .. }))
}

/// Whether `stmt`, which [`makes_or_drops`], finds nothing to do. One that
/// doesn't even begin to read may stand for something this crate does by itself.
pub(crate) fn is(stmt: &tc::Statement) -> bool {
    let mut all = stmt.get_program().prepared().insns.iter();
    let ends = all.all(|insn| {
        matches!(
            insn,
            Insn::Init { .. } | Insn::Halt { .. } | Insn::Goto { .. } | Insn::Transaction { .. }
        )
    });
    ends && (begins(stmt) || stmt.get_sql() == STALE)
}

/// Whether `stmt`, which [`makes_or_drops`], has done nothing because it was
/// prepared for another schema.
pub(crate) fn is_stale(stmt: &tc::Statement) -> bool {
    stmt.get_sql() == STALE && !begins(stmt)
}

/// Lets a connection that may not write prepare what does, until it is dropped.
struct Writable<'a>(&'a tc::Connection);

impl Drop for Writable<'_> {
    fn drop(&mut self) {
        self.0.set_query_only(true);
    }
}

/// `conn.prepare(sql)`. On a connection that may not write the engine refuses
/// each `CREATE` and `DROP`, `SQLite` only one that has something to do or that
/// is wrong by itself.
pub(crate) fn prepare(conn: &Arc<tc::Connection>, sql: &str) -> Result<tc::Statement, LimboError> {
    if !conn.get_query_only() || !makes_or_drops(sql.as_bytes()) {
        return conn.prepare(sql);
    }
    let prepared = conn.prepare(sql);
    if prepared.is_ok() {
        return prepared;
    }
    let writable = Writable(conn);
    conn.set_query_only(false);
    let found = conn.prepare(sql);
    drop(writable);
    match found {
        Ok(stmt) if !is(&stmt) => prepared,
        found => found,
    }
}

/// `stmt`, prepared from `sql`, or what stands for it if it finds nothing to
/// do: a statement that only reads, in the database it names if it does.
pub(crate) fn only_reads(
    conn: &Arc<tc::Connection>,
    rules: &Rules,
    sql: &[u8],
    stmt: tc::Statement,
) -> Result<tc::Statement, LimboError> {
    if !makes_or_drops(sql) || !is(&stmt) {
        return Ok(stmt);
    }
    if let Some(e) = refuses(conn, rules, sql) {
        return Err(e);
    }
    let mut program = PreparedProgram::clone(stmt.get_program().prepared());
    let of_main = |insn: &Insn| matches!(insn, Insn::Transaction { db, .. } if *db == MAIN_DB_ID);
    let of_other = |insn: &Insn| matches!(insn, Insn::Transaction { db, .. } if *db != MAIN_DB_ID);
    if program.insns.iter().any(of_other) {
        program.insns.retain(|insn| !of_main(insn));
    }
    drop(std::mem::take(&mut program.write_databases));
    for insn in &mut program.insns {
        if let Insn::Transaction { db, tx_mode, .. } = insn {
            *tx_mode = TransactionMode::Read;
            program.read_databases.set(*db)?;
        }
    }
    program.readonly = true;
    program.prepare_context = PrepareContext::from_connection(conn);
    if stmt.get_query_mode() == QueryMode::Normal {
        program.sql = STALE.to_string();
    }
    tc::Statement::new(
        Program::from_prepared(Arc::new(program)),
        Arc::clone(conn),
        Arc::clone(stmt.get_pager()),
        stmt.get_query_mode(),
        stmt.tail_offset(),
    )
}

/// The statement `sql` starts with.
fn parsed(sql: &[u8]) -> Option<Stmt> {
    let cmd = turso_parser::parser::Parser::new(sql).next()?.ok()?;
    let (Cmd::Stmt(stmt) | Cmd::Explain(stmt) | Cmd::ExplainQueryPlan { stmt, .. }) = cmd;
    Some(stmt)
}

/// The error `SQLite` has for `sql` although there is nothing to do: the table
/// of an index or a trigger isn't there, or `DROP TABLE` names a view and `DROP
/// VIEW` a table.
fn refuses(conn: &Arc<tc::Connection>, rules: &Rules, sql: &[u8]) -> Option<LimboError> {
    if after_keyword(sql, b"create").is_some_and(|rest| starts_with_keyword(rest, b"table")) {
        return None;
    }
    let database = |name: Option<Name>| {
        let name = name?.as_str().to_string();
        Some(rules.attached_as(&name).unwrap_or(name))
    };
    let missing = |database: Option<String>, name: &str| {
        let found = dialect::find(conn, database.as_deref(), name);
        let database = database.map_or(String::new(), |d| d + ".");
        found
            .is_none()
            .then(|| LimboError::ParseError(format!("no such table: {database}{name}")))
    };
    // Without a name, that of the table if it is a temporary one.
    let own = |given: Option<Name>, table: &str| {
        database(given).unwrap_or_else(|| {
            let temp = dialect::find(conn, Some("temp"), table).is_some();
            if temp { "temp" } else { "main" }.to_string()
        })
    };
    let other_kind = |what: &str, given: Option<Name>, name: &str| {
        let found = dialect::find(conn, database(given).as_deref(), name)?;
        let found = format!("no such {what}: {}.{}", found.database, found.name);
        Some(LimboError::ParseError(found))
    };
    match parsed(sql)? {
        Stmt::CreateIndex {
            idx_name, tbl_name, ..
        } => {
            let table = tbl_name.as_str();
            missing(Some(own(idx_name.namespace, table)), table)
        }
        Stmt::CreateTrigger {
            temporary,
            trigger_name,
            tbl_name,
            ..
        } => {
            let table = tbl_name.name.as_str();
            let of_temp = |n: &Name| n.as_str().eq_ignore_ascii_case("temp");
            if temporary || trigger_name.namespace.as_ref().is_some_and(of_temp) {
                missing(database(tbl_name.namespace), table)
            } else {
                missing(Some(own(trigger_name.namespace, table)), table)
            }
        }
        Stmt::DropTable { tbl_name, .. } => {
            other_kind("table", tbl_name.namespace, tbl_name.name.as_str())
        }
        Stmt::DropView { view_name, .. } => {
            other_kind("view", view_name.namespace, view_name.name.as_str())
        }
        _ => None,
    }
}

/// What to prepare in place of a `CREATE VIRTUAL TABLE IF NOT EXISTS` when
/// there is a table or view of that name, and the statement's length. The
/// engine only looks for a table in `main`, and wants to know the module first.
pub(crate) fn virtual_table(
    conn: &Arc<tc::Connection>,
    rules: &Rules,
    sql: &[u8],
) -> Option<(Instead, usize)> {
    if !after_keyword(sql, b"create").is_some_and(|rest| starts_with_keyword(rest, b"virtual")) {
        return None;
    }
    let Stmt::CreateVirtualTable(CreateVirtualTable {
        if_not_exists: true,
        tbl_name,
        ..
    }) = parsed(sql)?
    else {
        return None;
    };
    let database = match &tbl_name.namespace {
        Some(d) => rules
            .attached_as(d.as_str())
            .unwrap_or_else(|| d.as_str().to_string()),
        None => "main".to_string(),
    };
    dialect::find(conn, Some(&database), tbl_name.name.as_str())?;
    // No object can have a name that starts so.
    let nothing = format!("DROP TABLE IF EXISTS {}.sqlite_none", quoted(&database));
    Some((Instead::Sql(nothing), statement_end(sql, &tokens(sql))?))
}
