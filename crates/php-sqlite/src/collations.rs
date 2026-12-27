// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Collations of the application in the schema.
//!
//! The engine refuses them there, but it compares by whatever collation a
//! column of its schema has. So a `CREATE TABLE` goes to it with `BINARY` in
//! their place, `sqlite_schema` keeps the text as it was given, and the table
//! read from that text gets them back ([`table`]). Connections may share a
//! schema, while a callback belongs to one of them: the engine knows one
//! collation per name for the whole process ([`of`]), which asks the
//! connection that is running.

use crate::dialect::{self, Rules};
use crate::rewrite;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use turso_core as tc;
use turso_core::ast::{Cmd, ColumnConstraint, CreateTableBody, Expr, Name, Stmt, TableConstraint};
use turso_core::function::ExternalCollation;
use turso_core::schema::{ident::IdentRules, BTreeTable};
use turso_core::{CursorType, LimboError};

type All = BTreeMap<String, Arc<ExternalCollation>>;

/// Every collation a connection registered or a schema names, by lower-case
/// name. They stay: a schema knows them by number only.
static ALL: Mutex<All> = Mutex::new(BTreeMap::new());
static ANY: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// A collation that was asked for without a callback.
    static MISSED: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn all() -> MutexGuard<'static, All> {
    ALL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether `name` is a collation of `SQLite`.
pub(crate) fn is_own(name: &str) -> bool {
    ["binary", "nocase", "rtrim"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
}

/// The engine's collation for the application's `name`.
pub(crate) fn of(name: &str) -> Arc<ExternalCollation> {
    let name = name.to_ascii_lowercase();
    ANY.store(true, Ordering::Relaxed);
    let mut all = all();
    let one = all.entry(name).or_insert_with_key(|name| {
        let context = Box::into_raw(Box::new(name.clone())) as usize;
        ExternalCollation::new(name.clone(), context, compare, None)
    });
    Arc::clone(one)
}

/// Compares by the callback of the connection that is running.
///
/// # Safety
/// `context` must be the pointer [`of`] made, and each pointer must be valid
/// for its length.
unsafe extern "C" fn compare(
    context: usize,
    left_ptr: *const u8,
    left_len: usize,
    right_ptr: *const u8,
    right_len: usize,
) -> i32 {
    // SAFETY: the name [`of`] leaked.
    let name = unsafe { &*(context as *const String) };
    let bytes = |p: *const u8, len: usize| {
        if p.is_null() || len == 0 {
            &[][..]
        } else {
            // SAFETY: the engine passes the bytes of a live text value.
            unsafe { std::slice::from_raw_parts(p, len) }
        }
    };
    let (a, b) = (bytes(left_ptr, left_len), bytes(right_ptr, right_len));
    let da = if crate::rawtext::has_sentinel_bytes(a) {
        std::str::from_utf8(a)
            .map(|s| crate::rawtext::decode_str(s).into_owned())
            .ok()
    } else {
        None
    };
    let db = if crate::rawtext::has_sentinel_bytes(b) {
        std::str::from_utf8(b)
            .map(|s| crate::rawtext::decode_str(s).into_owned())
            .ok()
    } else {
        None
    };
    let a = da.as_deref().unwrap_or(a);
    let b = db.as_deref().unwrap_or(b);
    if let Some(func) = dialect::current().and_then(|r| r.collation(name)) {
        return catch_unwind(AssertUnwindSafe(|| func.compare(a, b))).unwrap_or(0);
    }
    let _ = MISSED.try_with(|m| m.replace(Some(name.clone())));
    a.cmp(b) as i32
}

/// The collation a comparison lacked since this was asked last.
pub(crate) fn missed() -> Option<String> {
    MISSED.with(|m| m.borrow_mut().take())
}

pub(crate) fn unknown(name: &str) -> LimboError {
    LimboError::ParseError(format!("no such collation sequence: {name}"))
}

pub(crate) fn unsupported() -> LimboError {
    let message = "custom collations are not supported in schema definitions";
    LimboError::ParseError(message.to_string())
}

/// Takes the application's collations out of `body`: the columns that have
/// one, and its name.
pub(crate) fn take(body: &mut CreateTableBody) -> tc::Result<Vec<(usize, String)>> {
    let mut taken: Vec<(usize, String)> = Vec::new();
    let CreateTableBody::ColumnsAndConstraints {
        columns,
        constraints,
        ..
    } = body
    else {
        return Ok(taken);
    };
    for (i, column) in columns.iter_mut().enumerate() {
        for c in &mut column.constraints {
            if let ColumnConstraint::Collate { collation_name } = &mut c.constraint {
                // The last one counts.
                taken.retain(|(column, _)| *column != i);
                if !is_own(collation_name.as_str()) {
                    taken.push((i, collation_name.as_str().to_string()));
                    *collation_name = Name::exact("BINARY".to_string());
                }
            }
        }
    }
    for c in constraints {
        let (TableConstraint::PrimaryKey { columns: keys, .. }
        | TableConstraint::Unique { columns: keys, .. }) = &mut c.constraint
        else {
            continue;
        };
        for key in keys {
            let Expr::Collate(inner, name) = &*key.expr else {
                continue;
            };
            if is_own(name.as_str()) {
                continue;
            }
            // The column's own needs no words; another one has no place.
            let (Expr::Id(of) | Expr::Name(of)) = &**inner else {
                return Err(unsupported());
            };
            let same = |(i, n): &(usize, String)| {
                n.eq_ignore_ascii_case(name.as_str())
                    && columns[*i]
                        .col_name
                        .as_str()
                        .eq_ignore_ascii_case(of.as_str())
            };
            if !taken.iter().any(same) {
                return Err(unsupported());
            }
            let inner = inner.clone();
            key.expr = inner;
        }
    }
    Ok(taken)
}

/// [`take`] for a statement of the application, which must know them.
pub(crate) fn created(stmt: &mut Stmt, sql: &str, rules: &Rules) -> tc::Result<()> {
    match stmt {
        Stmt::CreateTable { body, .. } => {
            if let CreateTableBody::ColumnsAndConstraints { columns, .. } = body {
                for c in columns.iter().flat_map(|c| &c.constraints) {
                    if let ColumnConstraint::Collate { collation_name } = &c.constraint {
                        if !rules.has_collation(collation_name.as_str()) {
                            return Err(unknown(collation_name.as_str()));
                        }
                    }
                }
            }
            take(body).map(|_| ())
        }
        Stmt::AlterTable(alter) => {
            use turso_core::ast::AlterTableBody::{AddColumn, AlterColumn};
            // The engine writes a text without them, which then is put right.
            if any() && crate::texts::change(sql.as_bytes()).is_none() {
                return Err(unsupported());
            }
            if let AddColumn(column) | AlterColumn { new: column, .. } = &alter.body {
                for c in &column.constraints {
                    if let ColumnConstraint::Collate { collation_name } = &c.constraint {
                        if !rules.has_collation(collation_name.as_str()) {
                            return Err(unknown(collation_name.as_str()));
                        }
                        if !is_own(collation_name.as_str()) {
                            return Err(unsupported());
                        }
                    }
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn names_one(sql: &str) -> bool {
    let bytes = sql.as_bytes();
    bytes.windows(7).any(|w| w.eq_ignore_ascii_case(b"collate"))
}

/// The table of a `CREATE TABLE` of the schema with a collation of an
/// application.
pub(crate) fn table(
    sql: &str,
    root_page: i64,
    rules: &'static dyn IdentRules,
) -> tc::Result<Option<BTreeTable>> {
    if !names_one(sql) {
        return Ok(None);
    }
    let (cmd, _) = rewrite::parse_stored(sql)?;
    let Some(Cmd::Stmt(Stmt::CreateTable {
        tbl_name, mut body, ..
    })) = cmd
    else {
        return Ok(None);
    };
    let taken = take(&mut body)?;
    if taken.is_empty() {
        return Ok(None);
    }
    let mut table = BTreeTable::from_create_table_ast(&tbl_name, &body, root_page, false, rules)?;
    for (i, name) in taken {
        if let Some(column) = table.columns_mut().get_mut(i) {
            column.set_collation(Some(of(&name).collation));
        }
    }
    Ok(Some(table))
}

/// How many columns of the `CREATE TABLE` `sql` have a collation of an
/// application; one where that can't be told.
pub(crate) fn count(sql: &str) -> usize {
    if !names_one(sql) {
        return 0;
    }
    match rewrite::parse_stored(sql) {
        Ok((Some(Cmd::Stmt(Stmt::CreateTable { mut body, .. })), _)) => {
            take(&mut body).map_or(1, |taken| taken.len())
        }
        _ => 0,
    }
}

/// Whether a schema or a connection has any.
pub(crate) fn any() -> bool {
    ANY.load(Ordering::Relaxed)
}

/// A collation `stmt` compares with and the connection doesn't have.
pub(crate) fn lacking(stmt: &tc::Statement, rules: &Rules) -> Option<String> {
    if !any() {
        return None;
    }
    let missing: Vec<(String, String)> = all()
        .iter()
        .filter(|(name, _)| !rules.has_collation(name))
        .map(|(name, c)| (format!("{:?}", c.collation), name.clone()))
        .collect();
    if missing.is_empty() {
        return None;
    }
    let within = |text: &str| {
        let named = missing.iter().find(|(number, _)| text.contains(number));
        named.map(|(_, name)| name.clone())
    };
    let program = stmt.get_program();
    let indexes = program.cursor_ref.iter().filter_map(|(_, cursor)| {
        let CursorType::BTreeIndex(index) = cursor else {
            return None;
        };
        let mut columns = index.columns.iter();
        columns.find_map(|c| within(&format!("{:?}", c.collation)))
    });
    let insns = program.insns.iter();
    let compared = insns.filter_map(|insn| within(&format!("{insn:?}")));
    indexes.chain(compared).next()
}

/// A collation in the schemas of the connection it doesn't have.
pub(crate) fn lacking_in_schema(rules: &Rules) -> Option<String> {
    if !any() {
        return None;
    }
    let missing: Vec<(tc::CollationSeq, String)> = all()
        .iter()
        .filter(|(name, _)| !rules.has_collation(name))
        .map(|(name, c)| (tc::CollationSeq::Text(c.collation), name.clone()))
        .collect();
    if missing.is_empty() {
        return None;
    }
    let conn = rules.connection()?;
    dialect::find_all(&conn, None, |id, _| {
        conn.with_schema(id, |schema| {
            let tables = schema
                .tables(tc::NamespaceId::ROOT)
                .filter_map(|t| t.btree());
            let mut columns = tables.flat_map(|t| t.columns().to_vec());
            columns.find_map(|c| {
                let of = c.collation();
                missing
                    .iter()
                    .find(|(m, _)| *m == of)
                    .map(|(_, name)| name.clone())
            })
        })
    })
}
