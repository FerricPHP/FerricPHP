// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The table-valued functions of `PRAGMA` whose answers the engine words
//! otherwise, or hasn't: `pragma_table_info` and those like it, which take
//! the name of a database as in `SQLite`, `pragma_database_list` and the
//! lists of options, pragmas and modules.

use crate::collations;
use crate::dialect::{self, find_all, COMPILE_OPTIONS};
use crate::ffi::step_blocking;
use crate::fts::search;
use crate::{compat, rewrite, texts};
use std::sync::{Arc, OnceLock};
use turso_core as tc;
use turso_core::ast::{Expr, Name, OneSelect, ResultColumn, SelectTable};
use turso_core::native_ext::{ConstraintInfo, ConstraintUsage, IndexInfo, OrderByInfo, VTabKind};
use turso_core::schema::ident::SqliteIdentRules;
use turso_core::schema::{Table, View};
use turso_core::sync::RwLock;
use turso_core::vtab::column_definition;
use turso_core::{InternalVirtualTable, InternalVirtualTableCursor, LimboError, Numeric, Value};
use turso_ext::{ConstraintOp, ResultCode};

type Row = Vec<Value>;

/// A pragma, its columns, and whether it takes an object and a database.
#[derive(Debug)]
struct Pragma {
    name: &'static str,
    columns: &'static [&'static str],
    of_object: bool,
}

const fn of_object(name: &'static str, columns: &'static [&'static str]) -> Pragma {
    Pragma {
        name,
        columns,
        of_object: true,
    }
}

const fn list(name: &'static str, columns: &'static [&'static str]) -> Pragma {
    Pragma {
        name,
        columns,
        of_object: false,
    }
}

/// The columns of `aPragmaName` in `pragma.h`.
static PRAGMAS: [Pragma; 12] = [
    of_object(
        "table_info",
        &["cid", "name", "type", "notnull", "dflt_value", "pk"],
    ),
    of_object(
        "table_xinfo",
        &[
            "cid",
            "name",
            "type",
            "notnull",
            "dflt_value",
            "pk",
            "hidden",
        ],
    ),
    of_object("index_info", &["seqno", "cid", "name"]),
    of_object(
        "index_xinfo",
        &["seqno", "cid", "name", "desc", "coll", "key"],
    ),
    of_object(
        "index_list",
        &["seq", "name", "unique", "origin", "partial"],
    ),
    of_object(
        "foreign_key_list",
        &[
            "id",
            "seq",
            "table",
            "from",
            "to",
            "on_update",
            "on_delete",
            "match",
        ],
    ),
    of_object("integrity_check", &["integrity_check"]),
    of_object("quick_check", &["quick_check"]),
    list("database_list", &["seq", "name", "file"]),
    list("compile_options", &["compile_options"]),
    list("pragma_list", &["name"]),
    list("module_list", &["name"]),
];

/// The pragmas that have an answer or an effect here.
const NAMES: [&str; 31] = [
    "application_id",
    "auto_vacuum",
    "busy_timeout",
    "cache_size",
    "case_sensitive_like",
    "compile_options",
    "database_list",
    "encoding",
    "foreign_key_check",
    "foreign_key_list",
    "foreign_keys",
    "freelist_count",
    "index_info",
    "index_list",
    "index_xinfo",
    "integrity_check",
    "journal_mode",
    "max_page_count",
    "module_list",
    "page_count",
    "page_size",
    "pragma_list",
    "query_only",
    "quick_check",
    "schema_version",
    "synchronous",
    "table_info",
    "table_list",
    "table_xinfo",
    "user_version",
    "writable_schema",
];

const MODULES: [&str; 9] = [
    "dbstat",
    "fts3",
    "fts4",
    "fts5",
    "json_each",
    "json_tree",
    "rtree",
    "rtree_i32",
    "sqlite_stmt",
];

/// The columns of `pragma_NAME` (none if it isn't of this module).
pub(crate) fn columns(name: &str) -> &'static [&'static str] {
    PRAGMAS
        .iter()
        .find(|p| p.name == name)
        .map_or(&[], |p| p.columns)
}

/// Whether `PRAGMA NAME` is answered by `pragma_NAME` of this module, for
/// one object. The checks are only where the constraints are ignored.
pub(crate) fn takes_object(name: &str) -> bool {
    PRAGMAS
        .iter()
        .any(|p| p.name == name && p.of_object && !is_check(name))
}

pub(crate) fn is_check(name: &str) -> bool {
    matches!(name, "integrity_check" | "quick_check")
}

type Named = (Arc<str>, Arc<Table>);

/// The tables of this module, for the schema of every database.
pub(crate) fn tables() -> tc::Result<&'static [Named]> {
    static TABLES: OnceLock<Vec<Named>> = OnceLock::new();
    if let Some(made) = TABLES.get() {
        return Ok(made);
    }
    let mut made = Vec::new();
    for p in &PRAGMAS {
        let name = format!("pragma_{}", p.name);
        let table: Arc<RwLock<dyn InternalVirtualTable>> = Arc::new(RwLock::new(PragmaTable(p)));
        let table = tc::VirtualTable::new_internal(
            name.clone(),
            &definitions(p),
            VTabKind::TableValuedFunction,
            table,
            SqliteIdentRules::get(),
        )?;
        made.push((
            Arc::from(name.as_str()),
            Arc::new(Table::Virtual(Arc::new(table))),
        ));
    }
    // `dbstat` and `sqlite_stmt` virtual tables.
    let dbstat = tc::VirtualTable::new_internal(
        "dbstat".to_string(),
        &dbstat_defs(),
        VTabKind::TableValuedFunction,
        Arc::new(RwLock::new(DbstatTable)),
        SqliteIdentRules::get(),
    )?;
    made.push((
        Arc::from("dbstat"),
        Arc::new(Table::Virtual(Arc::new(dbstat))),
    ));
    let sqlite_stmt = tc::VirtualTable::new_internal(
        "sqlite_stmt".to_string(),
        &sqlite_stmt_defs(),
        VTabKind::VirtualTable,
        Arc::new(RwLock::new(SqliteStmtTable)),
        SqliteIdentRules::get(),
    )?;
    made.push((
        Arc::from("sqlite_stmt"),
        Arc::new(Table::Virtual(Arc::new(sqlite_stmt))),
    ));
    let found = tc::VirtualTable::new_internal(
        search::ROWS.to_string(),
        &search::Rows::columns(),
        VTabKind::TableValuedFunction,
        Arc::new(RwLock::new(search::Rows)),
        SqliteIdentRules::get(),
    )?;
    made.push((
        Arc::from(search::ROWS),
        Arc::new(Table::Virtual(Arc::new(found))),
    ));
    Ok(TABLES.get_or_init(|| made))
}

fn dbstat_defs() -> Vec<tc::ast::ColumnDefinition> {
    [
        ("name", ""),
        ("path", ""),
        ("pageno", ""),
        ("pagetype", ""),
        ("ncell", ""),
        ("payload", ""),
        ("unused", ""),
        ("mx_payload", ""),
        ("pgoffset", ""),
        ("pgsize", ""),
        ("schema", "HIDDEN"),
        ("aggregate", "HIDDEN"),
    ]
    .iter()
    .map(|(c, extra)| column_definition(c, extra))
    .collect()
}

fn sqlite_stmt_defs() -> Vec<tc::ast::ColumnDefinition> {
    [
        "sql", "ncol", "ro", "busy", "nscan", "nsort", "naidx", "nstep", "reprep", "run", "mem",
    ]
    .iter()
    .map(|c| column_definition(c, ""))
    .collect()
}

#[derive(Debug)]
struct DbstatTable;

impl InternalVirtualTable for DbstatTable {
    fn name(&self) -> String {
        "dbstat".to_string()
    }

    fn open(
        &self,
        conn: Arc<tc::Connection>,
    ) -> tc::Result<Arc<RwLock<dyn InternalVirtualTableCursor>>> {
        Ok(Arc::new(RwLock::new(SimpleCursor {
            conn,
            kind: SimpleTableKind::Dbstat,
            rows: Vec::new(),
            at: 0,
        })))
    }

    fn best_index(
        &self,
        constraints: &[ConstraintInfo],
        _order_by: &[OrderByInfo],
    ) -> Result<IndexInfo, ResultCode> {
        Ok(IndexInfo {
            constraint_usages: constraints
                .iter()
                .map(|_| ConstraintUsage {
                    argv_index: None,
                    omit: false,
                })
                .collect(),
            ..IndexInfo::default()
        })
    }

    fn columns(&self) -> Vec<tc::ast::ColumnDefinition> {
        dbstat_defs()
    }

    fn superuser_only(&self) -> bool {
        false
    }
}

#[derive(Debug)]
struct SqliteStmtTable;

impl InternalVirtualTable for SqliteStmtTable {
    fn name(&self) -> String {
        "sqlite_stmt".to_string()
    }

    fn open(
        &self,
        conn: Arc<tc::Connection>,
    ) -> tc::Result<Arc<RwLock<dyn InternalVirtualTableCursor>>> {
        Ok(Arc::new(RwLock::new(SimpleCursor {
            conn,
            kind: SimpleTableKind::SqliteStmt,
            rows: Vec::new(),
            at: 0,
        })))
    }

    fn best_index(
        &self,
        constraints: &[ConstraintInfo],
        _order_by: &[OrderByInfo],
    ) -> Result<IndexInfo, ResultCode> {
        Ok(IndexInfo {
            constraint_usages: constraints
                .iter()
                .map(|_| ConstraintUsage {
                    argv_index: None,
                    omit: false,
                })
                .collect(),
            ..IndexInfo::default()
        })
    }

    fn columns(&self) -> Vec<tc::ast::ColumnDefinition> {
        sqlite_stmt_defs()
    }

    fn superuser_only(&self) -> bool {
        false
    }
}

enum SimpleTableKind {
    Dbstat,
    SqliteStmt,
}

struct SimpleCursor {
    conn: Arc<tc::Connection>,
    kind: SimpleTableKind,
    rows: Vec<Row>,
    at: usize,
}

impl InternalVirtualTableCursor for SimpleCursor {
    fn next(&mut self) -> tc::Result<bool> {
        self.at += 1;
        Ok(self.at < self.rows.len())
    }

    fn rowid(&self) -> i64 {
        i64::try_from(self.at + 1).unwrap_or(0)
    }

    fn column(&self, idx: usize) -> tc::Result<Value> {
        Ok(self
            .rows
            .get(self.at)
            .and_then(|r| r.get(idx))
            .cloned()
            .unwrap_or(Value::Null))
    }

    fn filter(
        &mut self,
        _args: &[Value],
        _idx_str: Option<String>,
        _idx_num: i32,
    ) -> tc::Result<bool> {
        self.at = 0;
        self.rows.clear();
        match self.kind {
            SimpleTableKind::Dbstat => {
                let page_size = query(&self.conn, "PRAGMA page_size")
                    .ok()
                    .and_then(|r| {
                        r.first()
                            .and_then(|row| row.first().and_then(Value::as_int))
                    })
                    .unwrap_or(4096);
                // Page 1: sqlite_schema itself.
                self.rows.push(vec![
                    Value::build_text("sqlite_schema".to_string()),
                    Value::build_text("/".to_string()),
                    Value::from_i64(1),
                    Value::build_text("leaf".to_string()),
                    Value::from_i64(0),
                    Value::from_i64(0),
                    Value::from_i64(0),
                    Value::from_i64(0),
                    Value::from_i64(0),
                    Value::from_i64(page_size),
                    Value::build_text("main".to_string()),
                    Value::from_i64(0),
                ]);
                if let Ok(objs) = query(
                    &self.conn,
                    "SELECT name, rootpage FROM sqlite_schema WHERE rootpage > 0",
                ) {
                    for obj in objs {
                        let name = text(obj.first()).to_string();
                        if name.starts_with("__turso_internal_") {
                            continue;
                        }
                        let root = obj.get(1).and_then(Value::as_int).unwrap_or(2);
                        let pgoff = (root - 1).max(0) * page_size;
                        self.rows.push(vec![
                            Value::build_text(name),
                            Value::build_text("/".to_string()),
                            Value::from_i64(root),
                            Value::build_text("leaf".to_string()),
                            Value::from_i64(0),
                            Value::from_i64(0),
                            Value::from_i64(0),
                            Value::from_i64(0),
                            Value::from_i64(pgoff),
                            Value::from_i64(page_size),
                            Value::build_text("main".to_string()),
                            Value::from_i64(0),
                        ]);
                    }
                }
            }
            SimpleTableKind::SqliteStmt => {
                // Report the currently executing query on this connection.
                self.rows.push(vec![
                    Value::build_text("SELECT * FROM sqlite_stmt".to_string()),
                    Value::from_i64(1),
                    Value::from_i64(1),
                    Value::from_i64(1),
                    Value::from_i64(0),
                    Value::from_i64(0),
                    Value::from_i64(0),
                    Value::from_i64(1),
                    Value::from_i64(0),
                    Value::from_i64(1),
                    Value::from_i64(0),
                ]);
            }
        }
        Ok(!self.rows.is_empty())
    }
}

fn definitions(p: &Pragma) -> Vec<tc::ast::ColumnDefinition> {
    let hidden = if p.of_object {
        &["arg", "schema"][..]
    } else {
        &[]
    };
    let shown = p.columns.iter().map(|c| column_definition(c, ""));
    shown
        .chain(hidden.iter().map(|c| column_definition(c, "HIDDEN")))
        .collect()
}

#[derive(Debug)]
struct PragmaTable(&'static Pragma);

impl InternalVirtualTable for PragmaTable {
    fn name(&self) -> String {
        format!("pragma_{}", self.0.name)
    }

    fn open(
        &self,
        conn: Arc<tc::Connection>,
    ) -> tc::Result<Arc<RwLock<dyn InternalVirtualTableCursor>>> {
        Ok(Arc::new(RwLock::new(Cursor {
            conn,
            pragma: self.0,
            args: [None, None],
            rows: Vec::new(),
            at: 0,
            rowid: 0,
        })))
    }

    /// The two hidden columns are the arguments: bit 0 of the plan's number
    /// says that there is an object, bit 1 a database.
    fn best_index(
        &self,
        constraints: &[ConstraintInfo],
        _order_by: &[OrderByInfo],
    ) -> Result<IndexInfo, ResultCode> {
        let mut args = [None, None];
        for (i, c) in constraints.iter().enumerate() {
            let column = usize::try_from(c.column_index).unwrap_or(0);
            let arg = column.checked_sub(self.0.columns.len());
            let Some(arg) = arg.and_then(|a| args.get_mut(a)) else {
                continue;
            };
            if c.op != ConstraintOp::Eq {
                continue;
            }
            if !c.usable {
                return Err(ResultCode::ConstraintViolation);
            }
            *arg = Some(i);
        }
        let mut next = 0;
        let mut order = [None, None];
        let mut idx_num = 0;
        for (bit, arg) in args.iter().enumerate() {
            if arg.is_some() {
                next += 1;
                order[bit] = Some(next);
                idx_num |= 1 << bit;
            }
        }
        let usage = |i: usize| {
            let argv_index = args
                .iter()
                .position(|a| *a == Some(i))
                .and_then(|bit| order[bit]);
            ConstraintUsage {
                argv_index,
                omit: argv_index.is_some(),
            }
        };
        Ok(IndexInfo {
            idx_num,
            constraint_usages: (0..constraints.len()).map(usage).collect(),
            ..IndexInfo::default()
        })
    }

    fn columns(&self) -> Vec<tc::ast::ColumnDefinition> {
        definitions(self.0)
    }

    fn superuser_only(&self) -> bool {
        false
    }
}

struct Cursor {
    conn: Arc<tc::Connection>,
    pragma: &'static Pragma,
    args: [Option<String>; 2],
    rows: Vec<Row>,
    at: usize,
    /// It goes on when the rows are read anew. (`pragmaVtabNext()`)
    rowid: i64,
}

impl InternalVirtualTableCursor for Cursor {
    fn next(&mut self) -> Result<bool, LimboError> {
        self.at += 1;
        self.rowid += 1;
        Ok(self.at < self.rows.len())
    }

    fn rowid(&self) -> i64 {
        self.rowid
    }

    fn column(&self, column: usize) -> Result<Value, LimboError> {
        let shown = self.pragma.columns.len();
        Ok(match column.checked_sub(shown) {
            None => {
                let row = self.rows.get(self.at);
                row.and_then(|r| r.get(column))
                    .cloned()
                    .unwrap_or(Value::Null)
            }
            Some(arg) => self
                .args
                .get(arg)
                .cloned()
                .flatten()
                .map_or(Value::Null, Value::build_text),
        })
    }

    fn filter(
        &mut self,
        args: &[Value],
        _idx_str: Option<String>,
        idx_num: i32,
    ) -> Result<bool, LimboError> {
        let mut given = args.iter();
        for (bit, arg) in self.args.iter_mut().enumerate() {
            *arg = match (idx_num >> bit) & 1 {
                1 => given
                    .next()
                    .filter(|v| !matches!(v, Value::Null))
                    .map(ToString::to_string),
                _ => None,
            };
        }
        self.at = 0;
        self.rowid += 1;
        let [arg, schema] = &self.args;
        self.rows = rows(&self.conn, self.pragma, arg.as_deref(), schema.as_deref())?;
        Ok(!self.rows.is_empty())
    }
}

/// The rows of a statement of ours, inside the one that runs.
pub(crate) fn query(conn: &Arc<tc::Connection>, sql: &str) -> tc::Result<Vec<Row>> {
    let mut stmt = conn.prepare_internal(sql)?;
    let mut rows = Vec::new();
    while step_blocking(&mut stmt)? {
        if let Some(row) = stmt.row() {
            rows.push((0..row.len()).map(|i| row.get_value(i).clone()).collect());
        }
    }
    Ok(rows)
}

fn text(value: Option<&Value>) -> &str {
    match value {
        Some(Value::Text(t)) => t.as_str(),
        _ => "",
    }
}

#[allow(clippy::too_many_lines)] // one pragma after the other
fn rows(
    conn: &Arc<tc::Connection>,
    pragma: &Pragma,
    arg: Option<&str>,
    schema: Option<&str>,
) -> tc::Result<Vec<Row>> {
    let names = |all: &[&str]| -> Vec<Row> {
        all.iter()
            .map(|n| vec![Value::build_text((*n).to_string())])
            .collect()
    };
    match pragma.name {
        "compile_options" => return Ok(names(&COMPILE_OPTIONS)),
        "pragma_list" => return Ok(names(&NAMES)),
        "module_list" => return Ok(names(&MODULES)),
        "database_list" => return databases(conn),
        name if is_check(name) => return checks(conn, name, arg, schema),
        _ => {}
    }
    let Some(arg) = arg else {
        return Ok(Vec::new());
    };
    let rules = dialect::rules(conn);
    let schema = schema.map(|s| {
        let plain = rules.as_ref().and_then(|r| r.attached_as(s));
        (s, plain.unwrap_or_else(|| s.to_string()))
    });
    if let Some((given, plain)) = &schema {
        let known = |(_, name, _): &(usize, String, String)| name.eq_ignore_ascii_case(plain);
        if !plain.eq_ignore_ascii_case("temp") && !conn.list_all_databases().iter().any(known) {
            let given = given.replace('\'', "''");
            return Err(LimboError::ParseError(format!(
                "unknown database '{given}'"
            )));
        }
    }
    let of_index = matches!(pragma.name, "index_info" | "index_xinfo");
    let database = schema.as_ref().map(|(_, plain)| plain.as_str());
    let found = find_all(conn, database, |id, name| {
        conn.with_schema(id, |s| {
            let root = tc::NamespaceId::ROOT;
            let table = if of_index {
                if let Some(index) = s.get_index_by_name(root, arg) {
                    index.table_name.clone()
                } else {
                    // The primary key of a table WITHOUT ROWID has no index
                    // of its own: it is asked for by its name or the table's.
                    let arg = arg.to_ascii_lowercase();
                    let of = arg
                        .strip_prefix("sqlite_autoindex_")
                        .and_then(|a| a.strip_suffix("_1"));
                    let table = of.unwrap_or(&arg);
                    s.get_btree_table(root, table).filter(|t| !t.has_rowid)?;
                    table.to_string()
                }
            } else {
                arg.to_string()
            };
            let view = s.get_view(root, &table);
            let columns = match (&view, s.get_table(root, &table)) {
                (Some(view), _) => dialect::column_names(&view.columns),
                (None, Some(t)) => t.columns().iter().map(|c| c.name.clone()).collect(),
                (None, None) => return None,
            };
            Some((name.to_string(), table, view, columns))
        })
    });
    let Some((database, table, view, columns)) = found else {
        return Ok(Vec::new());
    };
    let literal = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let plain = database;
    let database = compat::quoted(&plain);
    let mut rows = query(
        conn,
        &format!("PRAGMA {database}.{}({})", pragma.name, literal(arg)),
    )?;
    match pragma.name {
        "index_info" | "index_xinfo" => {
            for row in &mut rows {
                let cid = match row.get(1) {
                    Some(Value::Numeric(Numeric::Integer(i))) => usize::try_from(*i).ok(),
                    _ => None,
                };
                if let (Some(name), Some(cell)) = (cid.and_then(|c| columns.get(c)), row.get_mut(2))
                {
                    *cell = Value::build_text(name.clone());
                }
            }
            // The names of collations as they are written, and the columns of
            // an index the engine knows by something else.
            let find = format!(
                "SELECT sql FROM {database}.sqlite_schema WHERE type = 'index' AND name = {} COLLATE NOCASE",
                literal(arg)
            );
            let index = query(conn, &find)?;
            let keys = collations::index_keys(text(index.first().and_then(|r| r.first())));
            let own = collations::of_columns(&table_text(conn, &database, &table)?);
            for (at, row) in rows.iter_mut().enumerate() {
                let key = keys.get(at).cloned().flatten();
                let name = key.as_ref().map_or(text(row.get(2)), |k| &k.0).to_string();
                let cid = columns.iter().position(|c| c.eq_ignore_ascii_case(&name));
                let Some(cid) = cid.filter(|_| !name.is_empty()) else {
                    continue;
                };
                let given = key.and_then(|k| k.1);
                let known = given.or_else(|| own.get(cid).cloned().flatten());
                if let (Some(name), Some(cell)) = (known, row.get_mut(4)) {
                    let same = name.eq_ignore_ascii_case(text(Some(cell)));
                    if same || keys.get(at).is_some_and(Option::is_some) {
                        *cell = Value::build_text(name);
                    }
                }
                if keys.get(at).is_some_and(Option::is_some) {
                    let id = i64::try_from(cid).unwrap_or(-1);
                    for (cell, value) in row
                        .iter_mut()
                        .skip(1)
                        .zip([Value::from_i64(id), Value::build_text(columns[cid].clone())])
                    {
                        *cell = value;
                    }
                }
            }
        }
        "foreign_key_list" => {
            for cell in rows.iter_mut().filter_map(|r| r.get_mut(3)) {
                let own = columns
                    .iter()
                    .find(|c| c.eq_ignore_ascii_case(text(Some(cell))));
                if let Some(name) = own.cloned() {
                    *cell = Value::build_text(name);
                }
            }
            // The engine has the names of the other table in lower case.
            if rows.iter().any(|r| !matches!(r.get(4), Some(Value::Null))) {
                let keys = rewrite::foreign_columns(&table_text(conn, &database, &table)?);
                let number = |v: Option<&Value>| match v {
                    Some(Value::Numeric(Numeric::Integer(i))) => usize::try_from(*i).ok(),
                    _ => None,
                };
                for row in &mut rows {
                    let written = number(row.first())
                        .and_then(|key| keys.get(key))
                        .zip(number(row.get(1)))
                        .and_then(|(names, at)| names.get(at));
                    if let (Some(name), Some(cell)) = (written, row.get_mut(4)) {
                        if name.eq_ignore_ascii_case(text(Some(cell))) {
                            *cell = Value::build_text(name.clone());
                        }
                    }
                }
            }
        }
        "table_info" | "table_xinfo" => {
            rows.retain(|r| text(r.get(1)) != crate::rtree::MARK);
            let meta = rules
                .as_ref()
                .filter(|_| view.is_none())
                .and_then(|rules| rules.vtab_meta(Some(&plain), &table));
            if let Some(meta) = meta {
                let is_all = pragma.name == "table_xinfo";
                let hidden = meta.hidden_columns().into_iter().filter(|_| is_all);
                let shown = meta.columns.iter().map(|name| (name.clone(), 0));
                let all = shown.chain(hidden.map(|name| (name, 1))).enumerate();
                let row = |(at, (name, is_hidden)): (usize, (String, i64))| {
                    let number = Value::from_i64;
                    let mut row = vec![
                        number(i64::try_from(at).unwrap_or(0)),
                        Value::build_text(name),
                        Value::build_text(String::new()),
                        number(0),
                        Value::Null,
                        number(0),
                    ];
                    row.extend(is_all.then(|| number(is_hidden)));
                    row
                };
                return Ok(all.map(row).collect());
            }
            if let Some(view) = view {
                for (row, declared) in rows.iter_mut().zip(declared(conn, &view)) {
                    if let (Some(kind), Some(cell)) = (declared, row.get_mut(2)) {
                        let kind = if kind.is_empty() {
                            "BLOB".to_string()
                        } else {
                            kind
                        };
                        *cell = Value::build_text(kind);
                    }
                }
            } else if rows
                .iter()
                .any(|r| !matches!(r.get(4), Some(Value::Null)) || text(r.get(2)).contains('('))
            {
                let sql = table_text(conn, &database, &table)?;
                let (defaults, types) = (texts::defaults(&sql), texts::types(&sql));
                for row in &mut rows {
                    let name = text(row.get(1)).to_string();
                    let of = |all: &[(String, String)]| {
                        let found = all.iter().find(|(n, _)| n.eq_ignore_ascii_case(&name));
                        found.map(|(_, value)| Value::build_text(value.clone()))
                    };
                    for (at, written) in [(2, of(&types)), (4, of(&defaults))] {
                        if let (Some(written), Some(cell)) = (written, row.get_mut(at)) {
                            *cell = written;
                        }
                    }
                }
            }
        }
        _ => {}
    }
    Ok(rows)
}

/// The texts of a schema, in the order of its objects.
pub(crate) fn schema_texts(conn: &Arc<tc::Connection>, database: &str) -> Vec<String> {
    let database = compat::quoted(database);
    let sql =
        format!("SELECT sql FROM {database}.sqlite_schema WHERE sql IS NOT NULL ORDER BY rowid");
    let rows = query(conn, &sql).unwrap_or_default();
    rows.iter().map(|r| text(r.first()).to_string()).collect()
}

/// The text of a table of a database (whose name comes in quotes).
pub(crate) fn table_text(
    conn: &Arc<tc::Connection>,
    database: &str,
    table: &str,
) -> tc::Result<String> {
    let table = table.replace('\'', "''");
    let sql = query(
        conn,
        &format!(
            "SELECT sql FROM {database}.sqlite_schema \
             WHERE type = 'table' AND name = '{table}' COLLATE NOCASE"
        ),
    )?;
    Ok(text(sql.first().and_then(|r| r.first())).to_string())
}

/// The types of the columns of a view that are columns of tables, as they
/// were written there; none for the others.
fn declared(conn: &Arc<tc::Connection>, view: &View) -> Vec<Option<String>> {
    /// `x` of `(x)`.
    fn bare(e: &Expr) -> &Expr {
        match e {
            Expr::Parenthesized(one) if one.len() == 1 => bare(&one[0]),
            _ => e,
        }
    }
    if !view.select_stmt.body.compounds.is_empty() {
        return Vec::new();
    }
    let OneSelect::Select {
        columns,
        from: Some(from),
        ..
    } = &view.select_stmt.body.select
    else {
        return Vec::new();
    };
    let mut sources: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for t in std::iter::once(&from.select).chain(from.joins.iter().map(|j| &j.table)) {
        let SelectTable::Table(q, alias, _) = &**t else {
            return Vec::new();
        };
        let database = q.namespace.as_ref().map(Name::as_str);
        let of = find_all(conn, database, |id, database| {
            conn.with_schema(id, |s| {
                let t = s.get_table(tc::NamespaceId::ROOT, q.name.as_str())?;
                let of = t.columns().iter().filter(|c| !c.hidden());
                let of: Vec<(String, String)> =
                    of.map(|c| (c.name.clone(), c.ty_str.clone())).collect();
                Some((compat::quoted(database), of))
            })
        });
        let Some((database, mut of)) = of else {
            return Vec::new();
        };
        let sql = table_text(conn, &database, q.name.as_str()).unwrap_or_default();
        for (name, kind) in texts::types(&sql) {
            if let Some(c) = of.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                c.1 = kind;
            }
        }
        let name = alias
            .as_ref()
            .map_or(q.name.as_str(), |a| a.name().as_str());
        sources.push((name.to_string(), of));
    }
    let mut out = Vec::new();
    for c in columns {
        let (table, column) = match c {
            ResultColumn::Star => {
                out.extend(
                    sources
                        .iter()
                        .flat_map(|(_, of)| of.iter().map(|c| Some(c.1.clone()))),
                );
                continue;
            }
            ResultColumn::TableStar(n) => {
                let of = sources
                    .iter()
                    .filter(|(name, _)| name.eq_ignore_ascii_case(n.as_str()));
                out.extend(of.flat_map(|(_, of)| of.iter().map(|c| Some(c.1.clone()))));
                continue;
            }
            ResultColumn::Expr(e, _) => match bare(e) {
                Expr::Id(n) => (None, n.as_str()),
                Expr::Qualified(t, n) | Expr::DoublyQualified(_, t, n) => {
                    (Some(t.as_str()), n.as_str())
                }
                _ => {
                    out.push(None);
                    continue;
                }
            },
        };
        let mut of = sources
            .iter()
            .filter(|(name, _)| table.is_none_or(|t| t.eq_ignore_ascii_case(name)))
            .flat_map(|(_, of)| of)
            .filter(|(name, _)| name.eq_ignore_ascii_case(column));
        out.push(of.next().map(|c| c.1.clone()));
    }
    out
}

/// `PRAGMA integrity_check` and `quick_check`: without the constraints while
/// `PRAGMA ignore_check_constraints` is on.
fn checks(
    conn: &Arc<tc::Connection>,
    name: &str,
    arg: Option<&str>,
    schema: Option<&str>,
) -> tc::Result<Vec<Row>> {
    /// `SQLITE_INTEGRITY_CHECK_ERROR_MAX`
    const MOST: usize = 100;
    let most = arg.and_then(|a| a.parse().ok());
    let most = most.filter(|n| *n > 0).unwrap_or(MOST);
    let database = schema.map_or(String::new(), |s| {
        let plain = dialect::rules(conn).and_then(|r| r.attached_as(s));
        compat::quoted(plain.as_deref().unwrap_or(s)) + "."
    });
    let ignored = conn.check_constraints_ignored();
    // Those left out don't count.
    let asked = if ignored {
        i32::MAX.to_string()
    } else {
        most.to_string()
    };
    let mut rows = query(conn, &format!("PRAGMA {database}{name}({asked})"))?;
    if ignored {
        rows.retain(|r| !text(r.first()).starts_with("CHECK constraint failed in "));
        rows.truncate(most);
        if rows.is_empty() {
            rows.push(vec![Value::build_text("ok".to_string())]);
        }
    }
    let table = arg.filter(|a| a.parse::<i64>().is_err());
    let schema = schema.map(|s| {
        let plain = dialect::rules(conn).and_then(|r| r.attached_as(s));
        plain.unwrap_or_else(|| s.to_string())
    });
    for (database, name) in crate::rtree::all(conn, schema.as_deref()) {
        if table.is_some_and(|t| !t.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let report = match crate::rtree::check(conn, &database, &name) {
            Ok(report) if report.is_empty() => continue,
            Ok(report) => format!("In RTree {database}.{name}:\n{}", report.join("\n")),
            Err(LimboError::Corrupt(e)) => e,
            Err(e) => format!("In RTree {database}.{name}:\n{e}"),
        };
        rows.retain(|r| text(r.first()) != "ok");
        rows.push(vec![Value::build_text(report)]);
    }
    rows.truncate(most);
    Ok(rows)
}

/// `PRAGMA database_list`, with `temp` as soon as there is one, and the
/// databases under the names they were attached with.
fn databases(conn: &Arc<tc::Connection>) -> tc::Result<Vec<Row>> {
    let mut rows = query(conn, "PRAGMA database_list")?;
    if let Some(rules) = dialect::rules(conn) {
        for cell in rows.iter_mut().filter_map(|r| r.get_mut(1)) {
            let given = rules.given_names(text(Some(cell)));
            *cell = Value::build_text(given);
        }
    }
    if conn.has_temp_database() && !rows.iter().any(|r| text(r.get(1)) == "temp") {
        let row = vec![
            Value::from_i64(1),
            Value::build_text("temp".to_string()),
            Value::build_text(String::new()),
        ];
        rows.insert(rows.len().min(1), row);
    }
    Ok(rows)
}
