// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The SQL of a database as `SQLite` reads it: [`PhpDialect`] is the
//! engine's own `SQLite` dialect with what differs. The engine asks it for
//! the tree of a statement (also when it prepares one again), for the
//! function behind a name, and for the text of a new table.
//!
//! A database has one dialect for all its connections, while functions,
//! collations and settings are a connection's. [`Rules`] holds those; the
//! dialect finds the ones of the connection that is preparing a statement
//! ([`preparing`]), or that runs one, by thread.

use crate::collations;
use crate::compat::quoted;
use crate::ffi::{call_function, Overloads};
use crate::rewrite::AS_TEXT;
use crate::{pragmas, rewrite, texts};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Weak};
use turso_core as tc;
use turso_core::ast::{Cmd, CreateTableBody, QualifiedName, Stmt};
use turso_core::dialect::{reject_postgres_table_sql, Dialect, ScalarFuncContext};
use turso_core::schema::{BTreeTable, Column, SchemaBuilder, Table, View};
use turso_core::{Func, LimboError, NamespaceId, ScalarFunc};

thread_local! {
    /// The rules of each open connection, by the address of the engine's.
    static CONNECTIONS: RefCell<Vec<(usize, Rc<Rules>)>> = const { RefCell::new(Vec::new()) };
    /// The connection that is preparing a statement (0: none).
    static PREPARING: Cell<usize> = const { Cell::new(0) };
    /// The connections on which `LIKE` or `GLOB` isn't the engine's.
    static OTHER_LIKE: Cell<usize> = const { Cell::new(0) };
}

/// What a connection has of its own.
#[derive(Default)]
pub(crate) struct Rules {
    conn: Weak<tc::Connection>,
    /// The functions registered, by lower-case name.
    pub functions: RefCell<HashMap<String, Overloads>>,
    /// The collations registered.
    collations: RefCell<Vec<(String, Rc<dyn crate::ffi::CollationFunction>)>>,
    /// `PRAGMA recursive_triggers`.
    pub recursive_triggers: Cell<bool>,
    /// Whether a statement runs: what the engine reads now it prepares again.
    pub running: Cell<bool>,
    /// `PRAGMA case_sensitive_like`.
    case_sensitive_like: Cell<bool>,
    /// Whether this connection counts in [`OTHER_LIKE`].
    other_like: Cell<bool>,
    /// Whether a database was attached.
    pub attached: Cell<bool>,
    /// Names of attached databases that aren't plain words, and the plain
    /// ones the engine knows them by.
    names: RefCell<Vec<(String, String)>>,
    /// The file the statement the engine read last is going to open.
    pub names_file: Cell<Option<Opens>>,
}

/// A statement that opens a file, as the engine reads it.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Opens {
    Attached,
    VacuumInto,
}

impl Rules {
    /// Whether a collation is one of `SQLite`'s or of the application's.
    pub fn has_collation(&self, name: &str) -> bool {
        collations::is_own(name) || self.collation(name).is_some()
    }

    /// The application's collation of that name.
    pub fn collation(&self, name: &str) -> Option<Rc<dyn crate::ffi::CollationFunction>> {
        let all = self.collations.borrow();
        let named = all.iter().find(|(n, _)| n.eq_ignore_ascii_case(name));
        named.map(|(_, f)| Rc::clone(f))
    }

    pub fn set_collation(&self, name: &str, func: Option<Rc<dyn crate::ffi::CollationFunction>>) {
        // Dropping the old one may run code of the application.
        let mut all = self.collations.borrow().clone();
        all.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        all.extend(func.map(|f| (name.to_string(), f)));
        let old = self.collations.replace(all);
        drop(old);
    }

    pub fn has_function(&self, name: &str) -> bool {
        self.functions.borrow().contains_key(name)
    }

    pub fn connection(&self) -> Option<Arc<tc::Connection>> {
        self.conn.upgrade()
    }

    /// Whether the application has an aggregate of this name.
    pub fn has_aggregate(&self, name: &str, count: usize) -> bool {
        self.function(name, count)
            .and_then(|all| crate::ffi::overload(&all, count))
            .is_some_and(|f| matches!(*f, crate::ffi::UserFunction::Aggregate(_)))
    }

    /// Whether the application has a function of this name for `count`
    /// arguments.
    pub fn takes(&self, name: &str, count: usize) -> bool {
        self.function(name, count).is_some()
    }

    /// The functions of this name, if one of them takes `count` arguments.
    fn function(&self, name: &str, count: usize) -> Option<Overloads> {
        let functions = self.functions.borrow();
        if functions.is_empty() {
            return None;
        }
        let all = if functions.contains_key(name) {
            functions.get(name)
        } else {
            functions.get(&name.to_ascii_lowercase())
        }?;
        crate::ffi::overload(all, count).map(|_| Rc::clone(all))
    }

    pub fn set_case_sensitive_like(&self, on: bool) {
        self.case_sensitive_like.set(on);
        self.count_like();
    }

    /// Counts this connection in [`OTHER_LIKE`], or no longer.
    pub fn count_like(&self) {
        let other = self.case_sensitive_like.get()
            || self.has_function("like")
            || self.has_function("glob");
        if other != self.other_like.replace(other) {
            OTHER_LIKE.with(|n| {
                n.set(if other {
                    n.get() + 1
                } else {
                    n.get().saturating_sub(1)
                });
            });
        }
    }

    /// The name the engine gets for a database attached as `name`, if that
    /// isn't a plain word: the engine puts it into SQL as it is.
    pub fn plain_name(&self, name: &str) -> Option<String> {
        if rewrite::plain_or_quoted(name) == name {
            return None;
        }
        if let Some(known) = self.attached_as(name) {
            return Some(known);
        }
        let mut plain = "attached_".to_string();
        for b in name.to_ascii_lowercase().bytes() {
            use std::fmt::Write as _;
            let _ = write!(plain, "{b:02x}");
        }
        self.names
            .borrow_mut()
            .push((name.to_string(), plain.clone()));
        Some(plain)
    }

    pub fn has_plain_names(&self) -> bool {
        !self.names.borrow().is_empty()
    }

    /// The engine's name for the attached database `name`, if it has another.
    pub fn attached_as(&self, name: &str) -> Option<String> {
        self.names
            .borrow()
            .iter()
            .find(|(given, _)| given.eq_ignore_ascii_case(name))
            .map(|(_, plain)| plain.clone())
    }

    /// `text` with the names of databases as they were given.
    pub fn given_names(&self, text: &str) -> String {
        let mut text = text.to_string();
        for (given, plain) in &*self.names.borrow() {
            text = text.replace(plain, given);
        }
        text
    }

    /// The database a table is in, looked up as `SQLite` does, and its
    /// columns.
    pub fn table(&self, database: Option<&str>, table: &str) -> Option<(String, Vec<String>)> {
        let object = find(&self.conn.upgrade()?, database, table)?;
        let columns = object.columns.into_iter().map(|(n, _)| n).collect();
        Some((object.database, columns))
    }

    /// A name of the rowid that is no column of the table; `None` without
    /// one. The engine reports a table that isn't there.
    pub fn rowid_name(&self, database: Option<&str>, table: &str) -> Option<&'static str> {
        let database = database.map(|d| self.attached_as(d).unwrap_or_else(|| d.to_string()));
        let Some(object) = find(&self.conn.upgrade()?, database.as_deref(), table) else {
            return Some("rowid");
        };
        object.rowid?;
        let column = |r: &str| {
            object
                .columns
                .iter()
                .any(|(c, _)| c.eq_ignore_ascii_case(r))
        };
        ["rowid", "_rowid_", "oid"].into_iter().find(|r| !column(r))
    }
}

pub(crate) fn column_names(columns: &[Column]) -> Vec<String> {
    let name = |c: &Column| c.name.clone().unwrap_or_default();
    columns.iter().map(name).collect()
}

/// A table or view.
#[derive(Clone)]
pub(crate) struct Object {
    /// Its database, for the engine.
    pub id: usize,
    pub database: String,
    /// The name it was made with.
    pub name: String,
    /// The columns, and whether they are hidden.
    pub columns: Vec<(String, bool)>,
    /// What the rowid is called: its column, or `ROWID`.
    pub rowid: Option<String>,
    pub table: Option<Arc<Table>>,
    pub view: Option<Arc<View>>,
}

/// The first answer of `f` for the databases of a connection, or for the one
/// named: `temp`, `main`, then the attached ones, as `sqlite3FindTable()`.
pub(crate) fn find_all<T>(
    conn: &Arc<tc::Connection>,
    database: Option<&str>,
    mut f: impl FnMut(usize, &str) -> Option<T>,
) -> Option<T> {
    let mut all = conn.list_all_databases();
    all.sort_by_key(|(id, _, _)| if *id < 2 { 1 - *id } else { *id });
    all.iter()
        .filter(|(_, name, _)| database.is_none_or(|d| d.eq_ignore_ascii_case(name)))
        .find_map(|(id, name, _)| f(*id, name))
}

pub(crate) fn find(
    conn: &Arc<tc::Connection>,
    database: Option<&str>,
    name: &str,
) -> Option<Object> {
    find_all(conn, database, |id, database| {
        conn.with_schema(id, |schema| {
            let view = schema.get_view(NamespaceId::ROOT, name);
            let table = schema.get_table(NamespaceId::ROOT, name);
            let btree = table.as_ref().and_then(|t| t.btree());
            let columns = match (&view, &table) {
                (Some(view), _) => &view.columns[..],
                (None, Some(table)) => table.columns(),
                (None, None) => return None,
            };
            let rowid = match (&view, &btree) {
                (Some(_), _) => None,
                (None, Some(t)) if !t.has_rowid => None,
                (None, _) => Some(
                    columns
                        .iter()
                        .find(|c| c.is_rowid_alias())
                        .and_then(|c| c.name.clone())
                        .unwrap_or_else(|| "ROWID".to_string()),
                ),
            };
            let own = btree.as_ref().map(|t| t.name.as_str().to_string());
            Some(Object {
                id,
                database: database.to_string(),
                name: own
                    .or_else(|| view.as_ref().map(|v| v.name.clone()))
                    .unwrap_or_else(|| name.to_ascii_lowercase()),
                columns: columns
                    .iter()
                    .map(|c| (c.name.clone().unwrap_or_default(), c.hidden()))
                    .collect(),
                rowid,
                table: table.filter(|_| view.is_none()),
                view,
            })
        })
    })
}

/// The [`Rules`] of a connection, known to the dialect as long as this lives.
pub(crate) struct Handle(Rc<Rules>);

impl Handle {
    pub fn new(conn: &Arc<tc::Connection>) -> Self {
        let rules = Rc::new(Rules {
            conn: Arc::downgrade(conn),
            ..Rules::default()
        });
        CONNECTIONS.with(|c| {
            c.borrow_mut()
                .push((Arc::as_ptr(conn) as usize, Rc::clone(&rules)));
        });
        Handle(rules)
    }
}

impl std::ops::Deref for Handle {
    type Target = Rules;

    fn deref(&self) -> &Rules {
        &self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = CONNECTIONS.try_with(|c| {
            if let Ok(mut c) = c.try_borrow_mut() {
                c.retain(|(_, r)| !Rc::ptr_eq(r, &self.0));
            }
        });
        if self.0.other_like.get() {
            let _ = OTHER_LIKE.try_with(|n| n.set(n.get().saturating_sub(1)));
        }
    }
}

fn rules_of(address: usize) -> Option<Rc<Rules>> {
    CONNECTIONS.with(|c| {
        let c = c.try_borrow().ok()?;
        // The address of a connection that is closed may be in use again.
        c.iter()
            .rev()
            .find(|(a, _)| *a == address)
            .map(|(_, r)| Rc::clone(r))
    })
}

/// The rules of an engine connection of this thread.
pub(crate) fn rules(conn: &Arc<tc::Connection>) -> Option<Rc<Rules>> {
    rules_of(Arc::as_ptr(conn) as usize)
}

/// While this lives, the dialect answers by the rules of one connection.
pub(crate) struct Preparing(usize);

/// Says that `conn` prepares a statement now, or may prepare one again.
pub(crate) fn preparing(conn: &Arc<tc::Connection>) -> Preparing {
    Preparing(PREPARING.with(|p| p.replace(Arc::as_ptr(conn) as usize)))
}

impl Drop for Preparing {
    fn drop(&mut self) {
        PREPARING.with(|p| p.set(self.0));
    }
}

/// The rules of the connection that prepares or runs a statement.
pub(crate) fn current() -> Option<Rc<Rules>> {
    match PREPARING.with(Cell::get) {
        0 => None,
        address => rules_of(address),
    }
}

/// Functions the engine has beside `SQLite`'s. A name an application may use
/// for a function of its own, or look for, isn't there without one.
const NOT_IN_SQLITE: [&str; 21] = [
    "age",
    "date_add",
    "date_part",
    "date_trunc",
    "dur_ms",
    "dur_s",
    "gen_random_uuid",
    "make_date",
    "make_timestamp",
    "now",
    "regexp",
    "regexp_like",
    "regexp_replace",
    "regexp_substr",
    "to_timestamp",
    "uuid4",
    "uuid4_str",
    "uuid7",
    "uuid7_str",
    "uuid_blob",
    "uuid_str",
];

/// `sqlite3_compileoption_get()`: what holds for the engine and this crate.
pub(crate) const COMPILE_OPTIONS: [&str; 5] = [
    "ENABLE_COLUMN_METADATA",
    "ENABLE_MATH_FUNCTIONS",
    "ENABLE_UPDATE_DELETE_LIMIT",
    "OMIT_LOAD_EXTENSION",
    "THREADSAFE=1",
];

/// `sqlite3_compileoption_used()`.
fn compile_option_used(name: &str) -> bool {
    let name = match name.get(..7) {
        Some(p) if p.eq_ignore_ascii_case("SQLITE_") => &name[7..],
        _ => name,
    };
    COMPILE_OPTIONS.iter().any(|o| {
        o.get(..name.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(name))
            && !o[name.len()..]
                .starts_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'))
    })
}

/// Turso's `SQLite` dialect, with the differences of this crate.
pub(crate) struct PhpDialect(turso_sqlite::SqliteDialect);

impl PhpDialect {
    pub const fn new() -> Self {
        PhpDialect(turso_sqlite::SqliteDialect)
    }
}

#[turso_macros::delegate(to = self.0)]
impl Dialect for PhpDialect {
    fn parse(&self, sql: &str) -> tc::Result<(Option<Cmd>, usize)> {
        let rules = current();
        if let Some(rules) = rules.as_ref().filter(|r| r.running.get()) {
            if let Some(name) = collations::lacking_in_schema(rules) {
                return Err(collations::unknown(&name));
            }
        }
        let read = rewrite::parse(sql, rules.as_deref())?;
        if let Some(rules) = rules.as_ref().filter(|r| r.recursive_triggers.get()) {
            if let Some(Cmd::Stmt(stmt) | Cmd::Explain(stmt)) = &read.0 {
                crate::triggers::check(stmt, rules)?;
            }
        }
        let opens = match &read.0 {
            Some(Cmd::Stmt(Stmt::Attach { .. })) => Opens::Attached,
            Some(Cmd::Stmt(Stmt::Vacuum { into: Some(_), .. })) => Opens::VacuumInto,
            _ => return Ok(read),
        };
        if let Some(rules) = rules {
            rules.names_file.set(Some(opens));
        }
        Ok(read)
    }

    fn parse_internal(&self, sql: &str) -> tc::Result<(Option<Cmd>, usize)> {
        rewrite::parse_stored(sql)
    }

    fn parse_table_sql(&self, sql: &str, root_page: i64) -> tc::Result<BTreeTable> {
        reject_postgres_table_sql(sql)?;
        if let Some(table) = collations::table(sql, root_page, self.ident_rules())? {
            return Ok(table);
        }
        BTreeTable::from_stored_sql(self, sql, root_page, false)
    }

    fn parse_table_sql_ast(&self, sql: &str) -> tc::Result<Stmt> {
        reject_postgres_table_sql(sql)?;
        tc::dialect::parse_table_sql_ast(self, sql)
    }

    fn table_sql_for_replay(&self, sql: &str) -> tc::Result<String> {
        reject_postgres_table_sql(sql)?;
        tc::dialect::table_sql_for_replay(self, sql)
    }

    /// `SQLite` keeps the text as it was given, comments and all.
    fn format_table_sql(
        &self,
        input: &str,
        tbl_name: &QualifiedName,
        body: &CreateTableBody,
    ) -> tc::Result<String> {
        let text = texts::created_table(input);
        if let Some(text) = text.as_ref().filter(|text| texts::makes(text, body)) {
            return Ok(text.clone());
        }
        let own = self.0.format_table_sql(input, tbl_name, body)?;
        if let Some(text) = text.filter(|text| texts::same(text, &own)) {
            return Ok(text);
        }
        if collations::count(input) > 0 {
            return Err(collations::unsupported());
        }
        Ok(own)
    }

    fn schema_builder(&self, enable_custom_types: bool) -> tc::Result<SchemaBuilder> {
        let mut builder = self.0.schema_builder(enable_custom_types)?;
        for (name, table) in pragmas::tables()? {
            builder = builder.table(Arc::clone(name), Arc::clone(table));
        }
        Ok(builder)
    }

    fn resolve_function(&self, name: &str, arg_count: usize) -> tc::Result<Option<Func>> {
        if name.starts_with(collations::UNKEPT) {
            return Ok(Some(Func::Dialect(name.to_string())));
        }
        let rules = current();
        if rules
            .as_ref()
            .is_some_and(|r| r.function(name, arg_count).is_some())
        {
            return Ok(None);
        }
        let of_ours = match arg_count {
            1 if name == AS_TEXT => Some(AS_TEXT),
            1 => ["sqlite_compileoption_used", "sqlite_compileoption_get"]
                .into_iter()
                .find(|n| name.eq_ignore_ascii_case(n)),
            2 | 3 => Some("match").filter(|n| name.eq_ignore_ascii_case(n)),
            _ => None,
        };
        if let Some(name) = of_ours {
            return Ok(Some(Func::Dialect(name.to_string())));
        }
        let own = rules.as_ref().is_some_and(|r| r.has_function(name));
        if rules.is_some() && !own && NOT_IN_SQLITE.iter().any(|n| name.eq_ignore_ascii_case(n)) {
            return Err(LimboError::ParseError(format!("no such function: {name}")));
        }
        self.0.resolve_function(name, arg_count)
    }

    fn call_scalar(
        &self,
        context: &ScalarFuncContext<'_>,
        func: &ScalarFunc,
        args: &[tc::Register],
    ) -> tc::Result<tc::Value> {
        if matches!(func, ScalarFunc::Like | ScalarFunc::Glob) && OTHER_LIKE.with(Cell::get) > 0 {
            if let Some(rules) = rules(context.connection) {
                let like = matches!(func, ScalarFunc::Like);
                let name = if like { "like" } else { "glob" };
                if let Some(all) = rules.function(name, args.len()) {
                    return call_function(&all, args.iter().map(tc::Register::get_value));
                }
                if like && rules.case_sensitive_like.get() {
                    return case_sensitive_like(args);
                }
            }
        }
        self.0.call_scalar(context, func, args)
    }

    fn exec_scalar_function(
        &self,
        conn: &tc::Connection,
        name: &str,
        args: &[tc::Value],
    ) -> tc::Result<tc::Value> {
        match (name, args) {
            (AS_TEXT, [tc::Value::Blob(bytes)]) => Ok(crate::ffi::text_value(bytes)),
            (AS_TEXT, [value]) => Ok(value.exec_cast("TEXT")?),
            ("match", _) => Err(LimboError::SqlError(
                "unable to use function MATCH in the requested context".to_string(),
            )),
            ("sqlite_compileoption_used" | "sqlite_compileoption_get", [tc::Value::Null]) => {
                Ok(tc::Value::Null)
            }
            ("sqlite_compileoption_used", [option]) => Ok(tc::Value::from_i64(i64::from(
                compile_option_used(&option.to_string()),
            ))),
            ("sqlite_compileoption_get", [n]) => Ok(n
                .to_string()
                .parse::<usize>()
                .ok()
                .and_then(|n| COMPILE_OPTIONS.get(n))
                .map_or(tc::Value::Null, |o| tc::Value::build_text((*o).to_string()))),
            // A statement prepared again; others are refused before they run.
            _ => match name.strip_prefix(collations::UNKEPT) {
                Some(why) => Err(LimboError::ParseError(
                    why.trim_start_matches('\u{1}').to_string(),
                )),
                None => self.0.exec_scalar_function(conn, name, args),
            },
        }
    }
}

/// A part of a `LIKE` pattern.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    Any,
    One,
    Char(char),
}

/// `patternCompare()` with `noCase` off, on whole texts.
fn matches_exactly(pattern: &str, text: &str, escape: Option<char>) -> bool {
    let mut parts = Vec::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        parts.push(if Some(c) == escape {
            match chars.next() {
                Some(c) => Part::Char(c),
                None => return false,
            }
        } else {
            match c {
                '%' => Part::Any,
                '_' => Part::One,
                c => Part::Char(c),
            }
        });
    }
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    // Where to go on when what follows the last `%` doesn't fit.
    let mut back = None;
    while t < text.len() {
        match parts.get(p) {
            Some(Part::Any) => {
                back = Some((p + 1, t));
                p += 1;
            }
            Some(Part::One) => {
                p += 1;
                t += 1;
            }
            Some(Part::Char(c)) if *c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match back {
                Some((after, at)) => {
                    back = Some((after, at + 1));
                    p = after;
                    t = at + 1;
                }
                None => return false,
            },
        }
    }
    parts[p..].iter().all(|p| *p == Part::Any)
}

/// `likeFunc()` after `PRAGMA case_sensitive_like = 1`.
fn case_sensitive_like(args: &[tc::Register]) -> tc::Result<tc::Value> {
    /// `SQLITE_MAX_LIKE_PATTERN_LENGTH`.
    const MAX_PATTERN: usize = 50_000;
    let error = |m: &str| Err(LimboError::SqlError(m.to_string()));
    let values: Vec<&tc::Value> = args.iter().map(tc::Register::get_value).collect();
    if values.iter().any(|v| matches!(v, tc::Value::Null)) {
        return Ok(tc::Value::Null);
    }
    let text = |i: usize| match values.get(i) {
        Some(tc::Value::Blob(b)) => String::from_utf8_lossy(b).into_owned(),
        Some(v) => v.to_string(),
        None => String::new(),
    };
    let pattern = text(0);
    if pattern.len() > MAX_PATTERN {
        return error("LIKE or GLOB pattern too complex");
    }
    let escape = if values.len() > 2 {
        let escape = text(2);
        let mut chars = escape.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => Some(c),
            _ => return error("ESCAPE expression must be a single character"),
        }
    } else {
        None
    };
    let found = matches_exactly(&pattern, &text(1), escape);
    Ok(tc::Value::from_i64(i64::from(found)))
}

/// `PRAGMA`'s table-valued function `name` for one object of a database.
pub(crate) fn pragma_query(name: &str, arg: Option<&str>, schema: Option<&str>) -> String {
    let literal = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let columns = pragmas::columns(name)
        .iter()
        .map(|c| format!("{0} AS {0}", quoted(c)))
        .collect::<Vec<_>>()
        .join(", ");
    let args = match (arg, schema) {
        (None, None) => String::new(),
        (Some(arg), None) => literal(arg),
        (arg, Some(schema)) => {
            let arg = arg.map_or("NULL".to_string(), literal);
            format!("{arg}, {}", literal(schema))
        }
    };
    format!("SELECT {columns} FROM pragma_{name}({args})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn like_with_case() {
        // php8.5 after `pragma case_sensitive_like = 1`.
        for (text, pattern, escape, want) in [
            ("a", "A", None, false),
            ("a", "a", None, true),
            ("abcabd", "%ab_", None, true),
            ("abc", "%c%", None, true),
            ("abc", "a%b", None, false),
            ("", "%", None, true),
            ("", "_", None, false),
            ("a%c", "a!%c", Some('!'), true),
            ("abc", "a!%c", Some('!'), false),
            ("a", "a!", Some('!'), false),
            ("é", "_", None, true),
        ] {
            assert_eq!(
                matches_exactly(pattern, text, escape),
                want,
                "{text} {pattern}"
            );
        }
    }

    #[test]
    fn compile_options() {
        assert!(compile_option_used("THREADSAFE"));
        assert!(compile_option_used("sqlite_threadsafe=1"));
        assert!(!compile_option_used("THREADS"));
        assert!(!compile_option_used("ENABLE_FTS5"));
        assert!(COMPILE_OPTIONS.windows(2).all(|w| w[0] < w[1]));
    }
}
