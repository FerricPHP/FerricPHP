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
//!
//! A `UNIQUE` or `PRIMARY KEY` can name another collation than its column's:
//! the engine gets the name of a locale there ([`stand_in`]), which the table
//! has in place of ours for a moment. An index with a `COLLATE` can't be given
//! one from outside. It is known by an expression that can't be computed
//! ([`UNKEPT`]), so no query uses it, and no statement that would have to
//! change it can be prepared.

use crate::beside::apart;
use crate::dialect::{self, Rules};
use crate::rewrite::{self, Visit};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use turso_core as tc;
use turso_core::ast::{
    Cmd, ColumnConstraint, ColumnDefinition, CreateTableBody, Expr, Indexed, Name,
    NamedColumnConstraint, QualifiedName, SelectTable, SortedColumn, Stmt, TableConstraint, Update,
};
use turso_core::function::ExternalCollation;
use turso_core::schema::{ident::IdentRules, BTreeTable, CheckConstraint};
use turso_core::{CollationSeq, CursorType, LimboError};

type All = BTreeMap<String, Arc<ExternalCollation>>;

/// Every collation a connection registered or a schema names, by lower-case
/// name. They stay: a schema knows them by number only.
static ALL: Mutex<All> = Mutex::new(BTreeMap::new());
static ANY: AtomicBool = AtomicBool::new(false);

/// Names of the schema and of statements the engine could take for a locale.
static SEEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// The same for a table that can't be read either.
const UNUSABLE: &str = "\u{1}unkept \u{1}";

/// Why there is a function [`UNKEPT`], for each.
static REASONS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The start of the name of a function that fails with the rest of its name.
pub(crate) const UNKEPT: &str = "\u{1}unkept ";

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

/// The engine has a collation for every locale, which it finds in more places
/// than those this crate sees.
pub(crate) fn seen(name: &str) {
    if !is_own(name) {
        ANY.store(true, Ordering::Relaxed);
        let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
        if !seen.contains(name) {
            seen.insert(name.to_string());
        }
    }
}

/// The name of a locale that stands for the collation `name`.
fn stand_in(name: &str) -> String {
    let number: String = format!("{:?}", of(name).collation);
    let digits = number.chars().filter(char::is_ascii_digit);
    format!("en-x-c{}", digits.collect::<String>())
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
        return catch_unwind(AssertUnwindSafe(|| apart(|| func.compare(a, b)))).unwrap_or(0);
    }
    let _ = MISSED.try_with(|m| m.replace(Some(name.clone())));
    a.cmp(b) as i32
}

/// The collation a comparison lacked since this was asked last.
pub(crate) fn missed() -> Option<String> {
    MISSED.with(|m| m.borrow_mut().take())
}

/// Runs `work`, in which no callback can be called; nothing if it compared by
/// one, as it did that by the bytes then.
pub(crate) fn without_callbacks<T>(work: impl FnOnce() -> T) -> Option<T> {
    let _nothing = dialect::preparing_nothing();
    let before = MISSED.try_with(RefCell::take).ok()?;
    let done = work();
    let missed = MISSED.try_with(|m| m.replace(before)).ok()?;
    missed.is_none().then_some(done)
}

pub(crate) fn unknown(name: &str) -> LimboError {
    LimboError::ParseError(format!("no such collation sequence: {name}"))
}

pub(crate) fn unsupported() -> LimboError {
    let message = "custom collations are not supported in schema definitions";
    LimboError::ParseError(message.to_string())
}

/// The collations [`take`] found.
#[derive(Default)]
pub(crate) struct Taken {
    /// The places of columns, and the names of their collations.
    columns: Vec<(usize, String)>,
    /// Those of constraints.
    keys: Vec<String>,
}

/// Takes the application's collations out of `body`.
pub(crate) fn take(body: &mut CreateTableBody) -> tc::Result<Taken> {
    let mut taken = Taken::default();
    let CreateTableBody::ColumnsAndConstraints {
        columns,
        constraints,
        options,
    } = body
    else {
        return Ok(taken);
    };
    for (i, column) in columns.iter_mut().enumerate() {
        for c in &mut column.constraints {
            if let ColumnConstraint::Collate { collation_name } = &mut c.constraint {
                // The last one counts.
                taken.columns.retain(|(column, _)| *column != i);
                if !is_own(collation_name.as_str()) {
                    let name = collation_name.as_str().to_string();
                    taken.columns.push((i, name));
                    *collation_name = Name::exact("BINARY".to_string());
                }
            }
        }
    }
    for c in constraints {
        // The rows of a table WITHOUT ROWID are sorted by the columns' own.
        let sorts = options.contains_without_rowid()
            && matches!(c.constraint, TableConstraint::PrimaryKey { .. });
        for key in keys(&mut c.constraint) {
            let Some((of_column, name)) = collated(key) else {
                continue;
            };
            let same = |(i, n): &(usize, String)| {
                n.eq_ignore_ascii_case(name.as_str())
                    && columns[*i]
                        .col_name
                        .as_str()
                        .eq_ignore_ascii_case(of_column.as_str())
            };
            if taken.columns.iter().any(same) {
                // The column's own needs no words.
                *key.expr = Expr::Id(of_column);
            } else if sorts {
                return Err(unsupported());
            } else {
                let stand_in = Name::exact(stand_in(name.as_str()));
                *key.expr = Expr::Collate(Box::new(Expr::Id(of_column)), stand_in);
                taken.keys.push(name.as_str().to_string());
            }
        }
    }
    Ok(taken)
}

/// Fails for two keys that differ only by collation: the engine takes them for
/// one. True for a table `WITHOUT ROWID` with a key that has another collation
/// than its column, the one the engine sorts by.
fn sorts_wrongly(body: &mut CreateTableBody) -> tc::Result<bool> {
    let CreateTableBody::ColumnsAndConstraints {
        columns,
        constraints,
        options,
    } = body
    else {
        return Ok(false);
    };
    let own = |name: &str| {
        let is = |c: &&ColumnDefinition| c.col_name.as_str().eq_ignore_ascii_case(name);
        let constraints = columns
            .iter()
            .find(is)
            .into_iter()
            .flat_map(|c| &c.constraints);
        let mut named = constraints.rev().filter_map(|c| match &c.constraint {
            ColumnConstraint::Collate { collation_name } => Some(collation_name.as_str()),
            _ => None,
        });
        named.next().unwrap_or("binary").to_ascii_lowercase()
    };
    let mut wrongly = false;
    let mut all: Vec<Vec<(String, String)>> = Vec::new();
    for column in columns.iter() {
        let unique = |c: &NamedColumnConstraint| {
            use ColumnConstraint::{PrimaryKey, Unique};
            matches!(c.constraint, PrimaryKey { .. } | Unique(..))
        };
        if column.constraints.iter().any(unique) {
            let name = column.col_name.as_str();
            all.push(vec![(name.to_ascii_lowercase(), own(name))]);
        }
    }
    for c in constraints {
        let sorts = options.contains_without_rowid()
            && matches!(c.constraint, TableConstraint::PrimaryKey { .. });
        let mut key = Vec::new();
        for (column, collation) in keys(&mut c.constraint).iter().filter_map(column_of) {
            let of_column = own(column.as_str());
            let collation =
                collation.map_or_else(|| of_column.clone(), |n| n.as_str().to_ascii_lowercase());
            wrongly |= sorts && collation != of_column;
            key.push((column.as_str().to_ascii_lowercase(), collation));
        }
        all.push(key);
    }
    let columns = |key: &[(String, String)]| key.iter().map(|k| k.0.clone()).collect::<Vec<_>>();
    let twice = all.iter().enumerate().any(|(i, a)| {
        let mut later = all[i + 1..].iter();
        !a.is_empty() && later.any(|b| a != b && columns(a) == columns(b))
    });
    if twice {
        let what = "a table with two keys that differ only by collation is not supported";
        return Err(LimboError::ParseError(what.to_string()));
    }
    Ok(wrongly)
}

/// The columns of a `UNIQUE` or `PRIMARY KEY`.
fn keys(constraint: &mut TableConstraint) -> &mut [SortedColumn] {
    match constraint {
        TableConstraint::PrimaryKey { columns, .. } | TableConstraint::Unique { columns, .. } => {
            columns
        }
        _ => &mut [],
    }
}

/// The column a key names, and its collation if that isn't one of `SQLite`'s.
fn collated(key: &SortedColumn) -> Option<(Name, Name)> {
    let (column, collation) = column_of(key)?;
    let name = collation.filter(|n| !is_own(n.as_str()))?;
    Some((column.clone(), name.clone()))
}

/// The column a key names, and the collation given with it.
pub(crate) fn column_of(key: &SortedColumn) -> Option<(&Name, Option<&Name>)> {
    let mut e = &*key.expr;
    let mut collation = None;
    loop {
        e = match e {
            Expr::Parenthesized(one) if one.len() == 1 => &one[0],
            Expr::Collate(inner, name) => {
                // Of two the outer one counts.
                collation = collation.or(Some(name));
                inner
            }
            Expr::Id(column) | Expr::Name(column) => return Some((column, collation)),
            _ => return None,
        };
    }
}

/// [`take`] for a statement of the application, which must know them.
pub(crate) fn created(stmt: &mut Stmt, sql: &str, rules: &Rules) -> tc::Result<()> {
    let known = |name: &Name| {
        if rules.has_collation(name.as_str()) {
            Ok(())
        } else {
            Err(unknown(name.as_str()))
        }
    };
    let database = |name: &QualifiedName| name.namespace.as_ref().map(|n| n.as_str().to_string());
    match stmt {
        Stmt::CreateTable {
            tbl_name,
            temporary,
            body,
            ..
        } => {
            let named = database(tbl_name);
            let place = if *temporary { "temp" } else { "main" };
            let place = named.as_deref().unwrap_or(place);
            // One that is there already is the first thing to be said.
            if rules.table(Some(place), tbl_name.name.as_str()).is_none() {
                if let CreateTableBody::ColumnsAndConstraints {
                    columns,
                    constraints,
                    ..
                } = body
                {
                    for c in columns.iter().flat_map(|c| &c.constraints) {
                        if let ColumnConstraint::Collate { collation_name } = &c.constraint {
                            known(collation_name)?;
                        }
                    }
                    let is_column = |name: &Name| {
                        let mut names = columns.iter().map(|c| c.col_name.as_str());
                        names.any(|c| c.eq_ignore_ascii_case(name.as_str()))
                    };
                    for c in constraints {
                        for (column, name) in keys(&mut c.constraint).iter().filter_map(collated) {
                            // The engine reports a column that isn't there.
                            if is_column(&column) {
                                known(&name)?;
                            }
                        }
                    }
                }
            }
            if sorts_wrongly(body)? {
                let why = "another collation in the PRIMARY KEY of a WITHOUT ROWID table than its column has is not supported";
                return Err(LimboError::ParseError(why.to_string()));
            }
            take(body).map(|_| ())
        }
        Stmt::CreateIndex {
            idx_name,
            tbl_name,
            columns,
            ..
        } => {
            let table = rules.table(database(idx_name).as_deref(), tbl_name.as_str());
            for (column, name) in columns.iter().filter_map(collated) {
                let there = table.as_ref().is_some_and(|(_, names)| {
                    names
                        .iter()
                        .any(|n| n.eq_ignore_ascii_case(column.as_str()))
                });
                if there {
                    known(&name)?;
                }
            }
            Ok(())
        }
        Stmt::AlterTable(alter) => {
            use turso_core::ast::AlterTableBody::{AddColumn, AlterColumn};
            // The engine writes a text without them, which then is put right.
            if any() && crate::texts::change(sql.as_bytes()).is_none() {
                return Err(unsupported());
            }
            if let AddColumn(column) | AlterColumn { new: column, .. } = &alter.body {
                let table = rules.table(database(&alter.name).as_deref(), alter.name.name.as_str());
                for c in &column.constraints {
                    if let ColumnConstraint::Collate { collation_name } = &c.constraint {
                        let new = table.as_ref().is_some_and(|(_, names)| {
                            let is = |n: &String| n.eq_ignore_ascii_case(column.col_name.as_str());
                            !names.iter().any(is)
                        });
                        if new {
                            known(collation_name)?;
                        }
                        if !is_own(collation_name.as_str()) && table.is_some() {
                            return Err(if new {
                                unsupported()
                            } else {
                                let name = column.col_name.as_str();
                                LimboError::ParseError(format!("duplicate column name: {name}"))
                            });
                        }
                    }
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Reads an object of the schema: notes its collations, and makes an index
/// with one of an application [`UNKEPT`].
pub(crate) fn stored(sql: &str, stmt: &mut Stmt) {
    struct Names;
    impl Visit for Names {
        fn expr(&mut self, e: &mut Expr) {
            if let Expr::Collate(_, name) = e {
                seen(name.as_str());
            }
        }
    }
    if !names_one(sql) {
        return;
    }
    rewrite::visit(stmt, &mut Names);
    if let Stmt::CreateIndex {
        idx_name,
        tbl_name,
        columns,
        ..
    } = stmt
    {
        for key in columns {
            let mut e = &mut *key.expr;
            while let Expr::Parenthesized(one) = e {
                let [one] = &mut one[..] else { return };
                e = one;
            }
            let Expr::Collate(inner, name) = e else {
                continue;
            };
            if is_own(name.as_str()) {
                continue;
            }
            let why = format!(
                "table {} can only be read: its index {} is sorted by {}, a collation of the application",
                tbl_name.as_str(),
                idx_name.name.as_str(),
                name.as_str()
            );
            *e = rewrite::function_call(&format!("{UNKEPT}{why}"), vec![std::mem::take(inner)]);
            let mut unkept = REASONS.lock().unwrap_or_else(PoisonError::into_inner);
            if !unkept.contains(&why) {
                unkept.push(why);
            }
        }
    }
}

/// Why `stmt` can't be run, for a collation.
pub(crate) fn refuses(stmt: &tc::Statement, rules: &Rules) -> Option<LimboError> {
    lacking(stmt, rules)
        .map(|name| unknown(&name))
        .or_else(|| changes_unkept(stmt))
        .or_else(|| opens_unusable(stmt))
}

/// Why `stmt` can't be run, if it opens a table that is [`UNUSABLE`].
fn opens_unusable(stmt: &tc::Statement) -> Option<LimboError> {
    if !any() {
        return None;
    }
    let mut cursors = stmt.get_program().cursor_ref.iter();
    cursors.find_map(|(_, cursor)| {
        let CursorType::BTreeTable(table) = cursor else {
            return None;
        };
        table
            .check_constraints
            .iter()
            .find_map(|c| match &c.expr {
                Expr::FunctionCall { name, .. } => name.as_str().strip_prefix(UNUSABLE),
                _ => None,
            })
            .map(|why| LimboError::ParseError(why.to_string()))
    })
}

/// Why `stmt` can't be run, if it changes an index that is [`UNKEPT`].
fn changes_unkept(stmt: &tc::Statement) -> Option<LimboError> {
    if !any() {
        return None;
    }
    let reasons = REASONS.lock().unwrap_or_else(PoisonError::into_inner);
    if reasons.is_empty() {
        return None;
    }
    let written = |why: &String| format!("{why:?}").trim_matches('"').to_string();
    let written: Vec<String> = reasons.iter().map(written).collect();
    let insns = &stmt.get_program().insns;
    let mut called = insns.iter().filter_map(|insn| {
        let insn = format!("{insn:?}");
        if insn.starts_with("DropIndex") {
            return None;
        }
        written.iter().position(|why| insn.contains(why.as_str()))
    });
    called
        .next()
        .map(|i| LimboError::ParseError(reasons[i].clone()))
}

/// The keys of the `CREATE INDEX` `sql`: the column, and the collation given
/// with it; none for an expression.
pub(crate) fn index_keys(sql: &str) -> Vec<Option<(String, Option<String>)>> {
    let Ok((Some(Cmd::Stmt(Stmt::CreateIndex { columns, .. })), _)) = rewrite::parse_unnamed(sql)
    else {
        return Vec::new();
    };
    let text = |n: &Name| n.as_str().to_string();
    let key = |key: &SortedColumn| column_of(key).map(|(c, n)| (text(c), n.map(text)));
    columns.iter().map(key).collect()
}

/// The collations of the columns of the `CREATE TABLE` `sql`, as written.
pub(crate) fn of_columns(sql: &str) -> Vec<Option<String>> {
    let Ok((Some(Cmd::Stmt(Stmt::CreateTable { body, .. })), _)) = rewrite::parse_unnamed(sql)
    else {
        return Vec::new();
    };
    let CreateTableBody::ColumnsAndConstraints { columns, .. } = body else {
        return Vec::new();
    };
    let named = |c: &ColumnDefinition| {
        let mut names = c
            .constraints
            .iter()
            .rev()
            .filter_map(|c| match &c.constraint {
                ColumnConstraint::Collate { collation_name } => Some(collation_name.as_str()),
                _ => None,
            });
        names.next().map(str::to_string)
    };
    columns.iter().map(named).collect()
}

/// Why a schema with `sql`, which makes `name`, can't be changed by the engine:
/// it would write what stands for a key it doesn't know, or leave that index
/// empty.
pub(crate) fn changes_text(statement: &str, name: &str, sql: &str) -> Option<LimboError> {
    let is = |key: &SortedColumn| matches!(&*key.expr, Expr::FunctionCall { name, .. } if name.as_str().starts_with(UNKEPT));
    if !names_one(sql) {
        return None;
    }
    let (Some(Cmd::Stmt(stmt)), _) = rewrite::parse_stored(sql).ok()? else {
        return None;
    };
    let what = match stmt {
        Stmt::CreateIndex { columns, .. } if columns.iter().any(is) => "index",
        Stmt::CreateTable { mut body, .. } => match sorts_wrongly(&mut body) {
            Ok(false) => return None,
            _ => "PRIMARY KEY of",
        },
        _ => return None,
    };
    Some(LimboError::ParseError(format!(
        "{statement} is not possible in this database: the {what} {name} has a collation of its own"
    )))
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
    let wrongly = sorts_wrongly(&mut body)?;
    let taken = take(&mut body)?;
    if !wrongly && taken.columns.is_empty() && taken.keys.is_empty() {
        return Ok(None);
    }
    let mut table = BTreeTable::from_create_table_ast(&tbl_name, &body, root_page, false, rules)?;
    for name in &taken.keys {
        let CollationSeq::Text(stand_in) = CollationSeq::new(&stand_in(name))? else {
            return Err(unsupported());
        };
        for key in table.unique_sets.iter_mut().flat_map(|u| &mut u.columns) {
            if key.collation == Some(stand_in) {
                key.collation = Some(of(name).collation);
            }
        }
    }
    for (i, name) in taken.columns {
        if let Some(column) = table.columns_mut().get_mut(i) {
            column.set_collation(Some(of(&name).collation));
        }
    }
    if wrongly {
        // Its rows are in an order the engine doesn't find them by: whatever
        // opens the table is refused by this.
        let why = format!(
            "{UNUSABLE}table {} can't be used: its PRIMARY KEY has another collation than the column",
            tbl_name.name.as_str()
        );
        let mark = rewrite::function_call(&why, Vec::new());
        table
            .check_constraints
            .push(CheckConstraint::new(None, &mark, None, None));
        ANY.store(true, Ordering::Relaxed);
    }
    Ok(Some(table))
}

/// How many columns and keys of the `CREATE TABLE` `sql` have a collation of an
/// application; one where that can't be told.
pub(crate) fn count(sql: &str) -> usize {
    if !names_one(sql) {
        return 0;
    }
    match rewrite::parse_stored(sql) {
        Ok((Some(Cmd::Stmt(Stmt::CreateTable { mut body, .. })), _)) => {
            take(&mut body).map_or(1, |taken| taken.columns.len() + taken.keys.len())
        }
        _ => 0,
    }
}

/// Whether a schema or a connection has any.
pub(crate) fn any() -> bool {
    ANY.load(Ordering::Relaxed)
}

/// Collations by how `{:?}` writes them, with their names.
type Numbers = Vec<(String, String)>;

/// Those the connection doesn't have, and the engine's own for locales.
fn missing(rules: &Rules) -> Numbers {
    let mut missing: Numbers = all()
        .iter()
        .filter(|(name, _)| !rules.has_collation(name))
        .map(|(name, c)| (format!("{:?}", c.collation), name.clone()))
        .collect();
    let seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    let of_locale = |name: &String| match CollationSeq::new(name) {
        Ok(CollationSeq::Text(c)) => Some((format!("{c:?}"), name.clone())),
        _ => None,
    };
    missing.extend(seen.iter().filter_map(of_locale));
    missing
}

/// A collation `stmt` compares with and the connection doesn't have; of
/// several the one `SQLite` names.
fn lacking(stmt: &tc::Statement, rules: &Rules) -> Option<String> {
    if !any() {
        return None;
    }
    let missing = missing(rules);
    if missing.is_empty() {
        return None;
    }
    let within = |text: &str| named_last(text, &missing);
    let program = stmt.get_program();
    let mut indexes = program.cursor_ref.iter().filter_map(|(_, cursor)| {
        let CursorType::BTreeIndex(index) = cursor else {
            return None;
        };
        let columns = index.columns.iter().rev();
        let mut lacking = columns.filter_map(|c| within(&format!("{:?}", c.collation)));
        lacking.next()
    });
    let mut insns = program.insns.iter();
    let mut insns = insns
        .by_ref()
        .filter_map(|insn| within(&format!("{insn:?}")));
    // A write opens the indexes first, a query looks at its expressions.
    let found = if program.readonly {
        insns.next().or_else(|| indexes.next())
    } else {
        indexes.next().or_else(|| insns.next())
    }?;
    Some(as_written(&found, rules).unwrap_or(found))
}

/// Of the `missing` collations the one that stands last in `text`: each error
/// takes the place of the one before.
fn named_last(text: &str, missing: &Numbers) -> Option<String> {
    let at = missing
        .iter()
        .filter_map(|m| Some((text.rfind(&m.0)?, &m.1)));
    at.max().map(|(_, name)| name.clone())
}

/// At the end of a statement: read with [`not_indexed`].
pub(crate) const MARK: &str = "\n/*\u{1}not indexed*/";

/// Whether `stmt` needs a missing collation only for an index: `SQLite` does
/// without the index then (`Index.bNoQuery`), except to count the rows.
pub(crate) fn only_by_index(stmt: &tc::Statement, rules: &Rules) -> bool {
    if lacking(stmt, rules).is_none() {
        return false;
    }
    let missing = missing(rules);
    let program = stmt.get_program();
    let counts = |insn: &tc::Insn| matches!(insn, tc::Insn::Count { .. });
    let compares = |insn: &tc::Insn| named_last(&format!("{insn:?}"), &missing).is_some();
    !program.insns.iter().any(|i| counts(i) || compares(i))
}

/// Has `stmt` read its tables without their indexes.
pub(crate) fn not_indexed(stmt: &mut Stmt) {
    struct Tables;
    impl Visit for Tables {
        fn table(&mut self, t: &mut SelectTable) {
            if let SelectTable::Table(_, _, indexed @ None) = t {
                *indexed = Some(Indexed::NotIndexed);
            }
        }
    }
    if let Stmt::Delete { indexed, .. } | Stmt::Update(Update { indexed, .. }) = stmt {
        indexed.get_or_insert(Indexed::NotIndexed);
    }
    rewrite::visit(stmt, &mut Tables);
}

/// The name of a collation as the schema has it first: `SQLite` keeps the name
/// it reads first.
fn as_written(name: &str, rules: &Rules) -> Option<String> {
    struct Written<'a>(&'a str, Option<String>);
    impl Written<'_> {
        fn is(&mut self, name: &Name) {
            if self.1.is_none() && name.as_str().eq_ignore_ascii_case(self.0) {
                self.1 = Some(name.as_str().to_string());
            }
        }
    }
    impl Visit for Written<'_> {
        fn expr(&mut self, e: &mut Expr) {
            if let Expr::Collate(_, name) = e {
                self.is(name);
            }
        }
    }
    let conn = rules.connection()?;
    let mut databases = conn.list_all_databases();
    databases.sort_by_key(|(id, _, _)| *id);
    databases.iter().find_map(|(_, database, _)| {
        crate::pragmas::schema_texts(&conn, database)
            .iter()
            .find_map(|sql| {
                let (cmd, _) = rewrite::parse_unnamed(sql).ok()?;
                let Some(Cmd::Stmt(mut stmt)) = cmd else {
                    return None;
                };
                let mut written = Written(name, None);
                if let Stmt::CreateTable {
                    body:
                        CreateTableBody::ColumnsAndConstraints {
                            columns,
                            constraints,
                            ..
                        },
                    ..
                } = &mut stmt
                {
                    for c in columns.iter().flat_map(|c| &c.constraints) {
                        if let ColumnConstraint::Collate { collation_name } = &c.constraint {
                            written.is(collation_name);
                        }
                    }
                    for c in constraints {
                        for (_, name) in keys(&mut c.constraint).iter().filter_map(collated) {
                            written.is(&name);
                        }
                    }
                }
                rewrite::visit(&mut stmt, &mut written);
                written.1
            })
    })
}

/// How many columns, and how many keys of indexes, the connection compares by a
/// collation of the application, as it knows its schemas now.
pub(crate) fn held(conn: &Arc<tc::Connection>) -> (usize, usize) {
    let known: Vec<_> = all()
        .values()
        .map(|c| CollationSeq::Text(c.collation))
        .collect();
    let own = |c: &CollationSeq| known.contains(c);
    let (mut columns, mut keys) = (0, 0);
    dialect::find_all(conn, None, |id, _| {
        conn.with_schema(id, |schema| {
            for table in schema.tables(tc::NamespaceId::ROOT) {
                let table = table.btree();
                let all = table.iter().flat_map(|t| t.columns());
                columns += all.filter(|c| own(&c.collation())).count();
            }
            let all = schema.indexes(tc::NamespaceId::ROOT);
            let all = all.flat_map(|index| &index.columns);
            keys += all.filter(|key| own(&key.collation)).count();
        });
        None::<()>
    });
    (columns, keys)
}

/// The columns [`held`] counts in the text of a table.
pub(crate) fn columns_with_own(sql: &str) -> usize {
    if !names_one(sql) {
        return 0;
    }
    let names = of_columns(sql).into_iter().flatten();
    names.filter(|name| !is_own(name)).count()
}

/// A collation in the schemas of the connection it doesn't have.
pub(crate) fn lacking_in_schema(rules: &Rules) -> Option<String> {
    if !any() {
        return None;
    }
    let missing: Vec<(CollationSeq, String)> = all()
        .iter()
        .filter(|(name, _)| !rules.has_collation(name))
        .map(|(name, c)| (CollationSeq::Text(c.collation), name.clone()))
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
