// buzzs-rust-php-project - Copyright (c) 2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Keeps the indexes of full-text tables, in `SQLite`'s own format.
//!
//! The rows of a table `v` are in `v_content`, and a statement on `v` is one on that
//! ([`crate::vtabs`]). Triggers on it, which only the schema in memory has, note each row that
//! comes or goes ([`note`]). Before the transaction commits the words of
//! those rows go to the index ([`sync`]), as `SQLite` does it in `xSync()`.

pub(crate) mod definition;
pub(crate) mod listing;
pub(crate) mod search;
pub(crate) mod tokenize;
mod unicode;

use crate::compat::{quoted, schema_of};
use crate::dialect::find_all;
use crate::ffi::step_blocking;
use crate::rewrite::{visit_command, Visit};
use crate::rtree::{nested, Kept, Target};
use crate::vtabs::{VTabEngine, VTabMeta};
use definition::{Content, Definition};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::num::NonZero;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use turso_core as tc;
use turso_core::ast::{Cmd, Expr, Literal, Stmt};
use turso_core::schema::{Schema, Trigger};
use turso_core::{
    Connection, ConnectionHooks, LimboError, LoadQuery, LoadStep, NamespaceId, SavepointMemo,
    SchemaLoad, Value,
};

pub(crate) type Result<T> = std::result::Result<T, String>;

/// The name of the function that the triggers call, and what the name of a trigger begins with.
pub(crate) const NOTE: &str = "__ferric_fts_note";
/// The function for `INSERT INTO v(v) VALUES('rebuild')` and its like.
pub(crate) const COMMAND: &str = "__ferric_fts_command";
/// The function that gets each row of a statement on a table with `content=`.
pub(crate) const ROW: &str = "__ferric_fts_row";
/// The function that has the language of a row for a value.
pub(crate) const LANGUAGE: &str = "__ferric_fts_language";
/// The text of an error that has the code `SQLITE_CONSTRAINT`.
pub(crate) const CONSTRAINT: &str = "\u{1}constraint failed";
/// The same for `SQLITE_ABORT`.
pub(crate) const ABORT: &str = "\u{1}query aborted";
/// The same for `SQLITE_MISMATCH`.
pub(crate) const MISMATCH: &str = "\u{1}datatype mismatch";
/// What stands before the name of a function of searches that is called for another table.
pub(crate) const OUTSIDE: &str = "__ferric_outside_";
/// All functions of full-text tables.
pub(crate) const FUNCTIONS: [&str; 6] = [
    NOTE,
    COMMAND,
    ROW,
    LANGUAGE,
    search::QUERY,
    search::AUXILIARY,
];
/// So many bytes of texts wait for the end of the transaction.
const MOST_WAITING: usize = 16 << 20;

/// A row that comes or goes.
#[derive(Debug, Clone)]
pub(crate) struct Op {
    pub rowid: i64,
    pub is_deleted: bool,
    /// One of each column, and after them the language if the table has one.
    pub texts: Vec<Vec<u8>>,
}

/// The index of one kind of table.
pub(crate) trait FtsIndex {
    /// The statements that make the tables: `{data}` stands for the name of `v_data`.
    fn create(&self) -> Vec<String>;
    /// Writes an index without rows. False if there is nothing to write.
    fn begin(&self, shadow: &Shadow) -> Result<bool>;
    /// Writes what has changed.
    fn apply(&self, shadow: &Shadow, ops: &[Op]) -> Result<()>;
    /// What last_insert_rowid() is after an UPDATE that wrote the row `updated`, or after a DELETE:
    /// the id of what `SQLite` writes last into one of the tables.
    fn last_id(&self, updated: Option<i64>) -> Option<i64> {
        updated
    }
    /// Runs a command, or sets an option to a value. False if there is none of the name.
    fn command(&self, shadow: &Shadow, command: &str, value: &Value) -> Result<bool>;
    /// The id of a new row that the statement gives none, when `highest` is the highest one of those
    /// that wait. (Only for a table with `content=`: the others have `v_content` for it.)
    fn new_id(&self, shadow: &Shadow, highest: i64) -> Result<i64>;
    /// Runs searches that all have to find a row. If there is no index, one of the texts is made.
    fn search(
        &self,
        shadow: &Shadow,
        has_index: bool,
        queries: &[search::Query],
        order: &search::Order,
        language: i64,
    ) -> Result<Rc<dyn search::Hits>>;
    /// Why a row can't go, or can't become another one (`is_update`), if it can't: nobody knows its
    /// words.
    fn refuses(&self, _name: &str, _is_update: bool) -> Option<String> {
        None
    }
    /// Whether the row of a DELETE is gone from the index before the transaction ends.
    fn deletes_at_once(&self) -> bool {
        false
    }
    /// Whether the command `delete` takes a row out.
    fn can_delete(&self) -> bool {
        false
    }
}

/// The index of `meta`, or why it can't be written.
pub(crate) fn index_of(meta: &VTabMeta, args: &[String]) -> Result<Rc<dyn FtsIndex>> {
    let mut made = Definition::read(meta.engine, &meta.name, args)?;
    made.take_columns(meta.columns.clone());
    index_for(meta.engine, &made)
}

fn index_for(module: VTabEngine, made: &Definition) -> Result<Rc<dyn FtsIndex>> {
    if let Some(why) = &made.unknown {
        return Err(why.clone());
    }
    let index: Option<Rc<dyn FtsIndex>> = match module {
        VTabEngine::Fts5 => crate::fts5::Table::new(made).map(|t| Rc::new(t) as Rc<_>),
        VTabEngine::Fts3 => crate::fts3::Table::new(made, false).map(|t| Rc::new(t) as Rc<_>),
        VTabEngine::Fts4 => crate::fts3::Table::new(made, true).map(|t| Rc::new(t) as Rc<_>),
    };
    index.ok_or_else(|| "it has another tokenizer".to_string())
}

/// What makes the tables of the full-text table `name`, or the mistake in its arguments. One that
/// we can't write the index of gets only `v_content`.
pub(crate) fn steps(
    prefix: &str,
    schema: &str,
    name: &str,
    module: VTabEngine,
    args: &[String],
    columns_of: impl FnOnce(&str) -> Result<Vec<String>>,
) -> Result<Vec<(String, Vec<Value>)>> {
    let mut made = Definition::read(module, name, args)?;
    if let (Content::Table(table), true) = (&made.content, made.columns.is_empty()) {
        let columns = columns_of(table)?;
        made.take_columns(columns);
    }
    let Ok(index) = index_for(module, &made) else {
        let meta = VTabMeta::from_spec(name, module, args, None);
        return Ok(vec![(meta.create_backing_sql(prefix), Vec::new())]);
    };
    let text = |text: String| Value::build_text(text);
    let keep = format!("UPDATE {schema} SET sql=?1 WHERE type='table' AND name=?2");
    let mut steps = Vec::new();
    for sql in index.create() {
        let of = sql.split_once('{').and_then(|(_, s)| s.split_once('}'));
        let of = of.map_or("", |(of, _)| of);
        // As `SQLite` writes it into `sqlite_schema`: the engine writes the text anew.
        let table = format!("{name}_{of}");
        let quoted = format!("'{}'", table.replace('\'', "''"));
        let with = |name: &str| sql.replacen(&format!("{{{of}}}"), name, 1);
        steps.push((with(&format!("{prefix}{quoted}")), Vec::new()));
        steps.push((keep.clone(), vec![text(with(&quoted)), text(table)]));
    }
    Ok(steps)
}

/// Writes the index of the new table `name`, if it has one. Returns whether something was written.
pub(crate) fn begin(conn: &Arc<Connection>, database: &str, name: &str) -> tc::Result<bool> {
    let found = find_all(conn, Some(database), |id, database| {
        conn.with_schema(id, |schema| {
            let all = tables(schema);
            let (meta, args) = all.into_iter().find(|(m, _)| m.name == name)?;
            let index = index_of(&meta, &args).ok()?;
            Some((Shadow::new(conn, (id, database), &meta), index))
        })
    });
    let Some((shadow, index)) = found else {
        return Ok(false);
    };
    nested(conn, || index.begin(&shadow)).map_err(error)
}

/// The tables of a full-text table, and the statements on them.
pub(crate) struct Shadow {
    conn: Arc<Connection>,
    id: usize,
    database: String,
    name: String,
    rowid: String,
    /// The SQL for the texts of a row, and its language.
    columns: Vec<String>,
    /// The table with the texts, if it is one of the application.
    content: Option<String>,
    /// Whether the texts are nowhere.
    is_contentless: bool,
    statements: RefCell<HashMap<&'static str, Kept>>,
    /// The last block that the deletion of a row of a contentless table wrote.
    pub last_block: Cell<Option<i64>>,
    /// The versions of its database's schema and of `main`'s for which the statements are.
    version: Cell<(u32, u32)>,
}

fn text(error: LimboError) -> String {
    match error {
        LimboError::Corrupt(_) => "database disk image is malformed".to_string(),
        other => other.to_string(),
    }
}

impl Shadow {
    /// Whether the statement that runs can write to the database.
    pub fn can_write(&self) -> bool {
        let pager = self.conn.get_pager_from_database_index(&self.id);
        pager.is_ok_and(|pager| pager.holds_write_lock())
    }

    /// Has [`optimize_later`] write the index.
    pub fn optimize_later(&self) {
        let of = (key_of(&self.conn), self.database.clone(), self.name.clone());
        LATER.with_borrow_mut(|all| {
            if !all.contains(&of) {
                all.push(of);
            }
        });
    }

    fn new(conn: &Arc<Connection>, (id, database): (usize, &str), meta: &VTabMeta) -> Self {
        Self {
            conn: Arc::clone(conn),
            id,
            database: database.to_string(),
            name: meta.name.clone(),
            rowid: meta.rowid_col.clone(),
            columns: meta.values(""),
            content: meta.foreign_content.then(|| meta.backing_table.clone()),
            is_contentless: meta.contentless.is_some(),
            statements: RefCell::default(),
            last_block: Cell::new(None),
            version: Cell::new((0, 0)),
        }
    }

    fn schema_version(&self) -> u32 {
        self.conn.with_schema(self.id, |s| s.schema_version)
    }

    /// Forgets the statements when the schema has changed.
    fn refresh(&self) {
        let of = |id| self.conn.with_schema(id, |s| s.schema_version);
        let now = (of(self.id), of(tc::MAIN_DB_ID));
        if self.version.replace(now) != now {
            drop(self.statements.take());
        }
    }

    pub fn page_size(&self) -> Result<usize> {
        if self.id == tc::MAIN_DB_ID {
            return Ok(self.conn.get_page_size().get() as usize);
        }
        let sql = format!("PRAGMA {}.page_size", quoted(&self.database));
        let mut stmt = self.conn.prepare_internal(sql).map_err(text)?;
        let mut size = None;
        while step_blocking(&mut stmt).map_err(text)? {
            size = stmt.row().and_then(|row| row.get_value(0).as_int());
        }
        Ok(size.and_then(|n| usize::try_from(n).ok()).unwrap_or(4096))
    }

    /// `sql` with the names of the tables in place of `{data}` and its like.
    fn named(&self, sql: &str) -> String {
        let mut out = String::with_capacity(sql.len() + 32);
        let mut rest = sql;
        while let Some((before, after)) = rest.split_once('{') {
            let Some((of, after)) = after.split_once('}') else {
                break;
            };
            out.push_str(before);
            out.push_str(&quoted(&self.database));
            out.push('.');
            match self.content.as_ref().filter(|_| of == "content") {
                Some(table) => out.push_str(&quoted(table)),
                // As `SQLite` writes it into `sqlite_schema`.
                None => out.push_str(&format!("'{}_{of}'", self.name.replace('\'', "''"))),
            }
            rest = after;
        }
        out.push_str(rest);
        out
    }

    /// Runs a statement and returns its first row.
    pub fn run(&self, sql: &'static str, values: &[Value]) -> Result<Option<Vec<Value>>> {
        let mut first = None;
        self.each(sql, values, |row| {
            if first.is_none() {
                first = Some(row);
            }
        })?;
        Ok(first)
    }

    pub fn rows(&self, sql: &'static str) -> Result<Vec<Vec<Value>>> {
        self.rows_with(sql, &[])
    }

    pub fn rows_with(&self, sql: &'static str, values: &[Value]) -> Result<Vec<Vec<Value>>> {
        let mut all = Vec::new();
        self.each(sql, values, |row| all.push(row))?;
        Ok(all)
    }

    fn each(
        &self,
        sql: &'static str,
        values: &[Value],
        mut row: impl FnMut(Vec<Value>),
    ) -> Result<()> {
        self.refresh();
        let mut all = self.statements.borrow_mut();
        let kept = match all.entry(sql) {
            std::collections::hash_map::Entry::Occupied(kept) => kept.into_mut(),
            std::collections::hash_map::Entry::Vacant(free) => {
                free.insert(Kept::new(&self.conn, &self.named(sql)).map_err(text)?)
            }
        };
        let stmt = &mut kept.1;
        let mut run = || -> tc::Result<()> {
            for (at, value) in (1..).map_while(NonZero::new).zip(values) {
                stmt.bind_at(at, value.clone())?;
            }
            while step_blocking(stmt)? {
                if let Some(found) = stmt.row() {
                    row(found.get_values().cloned().collect());
                }
            }
            Ok(())
        };
        let ran = run();
        let reset = stmt.reset();
        ran.and(reset).map_err(text)
    }

    /// Runs a statement once.
    fn once(&self, sql: &str) -> Result<()> {
        let mut stmt = self.conn.prepare_internal(self.named(sql)).map_err(text)?;
        while step_blocking(&mut stmt).map_err(text)? {}
        Ok(())
    }

    /// Runs a statement that changes `sqlite_schema`.
    fn keep_text(&self, sql: &str, values: &[Value]) -> Result<()> {
        let mut stmt = self
            .conn
            .prepare_engine_schema_statement(sql)
            .map_err(text)?;
        for (at, value) in (1..).map_while(NonZero::new).zip(values) {
            stmt.bind_at(at, value.clone()).map_err(text)?;
        }
        while step_blocking(&mut stmt).map_err(text)? {}
        Ok(())
    }

    fn select(&self, condition: &str) -> String {
        let columns = self.columns.iter().map(|c| format!(",{c}"));
        let columns: String = columns.collect();
        let rowid = quoted(&self.rowid);
        self.named(&format!(
            "SELECT {rowid}{columns} FROM {{content}}{condition}"
        ))
        .replace("{rowid}", &rowid)
    }

    fn read(&self, condition: &str) -> Result<Vec<Op>> {
        let mut stmt = self
            .conn
            .prepare_internal(self.select(condition))
            .map_err(text)?;
        let mut all = Vec::new();
        while step_blocking(&mut stmt).map_err(text)? {
            if let Some(row) = stmt.row() {
                all.extend(row_of(false, row.get_values()));
            }
        }
        Ok(all)
    }

    /// The columns of a row as texts; None for NULL.
    pub fn texts(&self, rowid: i64) -> Result<Vec<Option<Vec<u8>>>> {
        if self.is_contentless {
            return Ok(Vec::new());
        }
        let sql = self.select(&format!(" WHERE {}={rowid}", quoted(&self.rowid)));
        let mut stmt = self.conn.prepare_internal(sql).map_err(text)?;
        let mut row = Vec::new();
        while step_blocking(&mut stmt).map_err(text)? {
            if let Some(found) = stmt.row() {
                row = found.get_values().skip(1).map(search::text_of).collect();
            }
        }
        Ok(row)
    }

    /// The values of a list of literals.
    pub fn values(&self, list: &str) -> Result<Vec<Value>> {
        let mut stmt = self
            .conn
            .prepare_internal(format!("SELECT {list}"))
            .map_err(text)?;
        let mut row = Vec::new();
        while step_blocking(&mut stmt).map_err(text)? {
            if let Some(found) = stmt.row() {
                row = found.get_values().cloned().collect();
            }
        }
        Ok(row)
    }

    /// The rows of the table.
    pub fn content(&self) -> Result<Vec<Op>> {
        self.read("")
    }
}

/// A row: its rowid, and its columns as texts.
fn row_of<'a>(is_deleted: bool, mut values: impl Iterator<Item = &'a Value>) -> Option<Op> {
    let rowid = values.next()?.as_int()?;
    Some(Op {
        rowid,
        is_deleted,
        texts: values.map(bytes_of).collect(),
    })
}

/// `sqlite3_value_text()`
fn bytes_of(value: &Value) -> Vec<u8> {
    match value {
        Value::Null => Vec::new(),
        Value::Text(text) => crate::rawtext::decode_str(text.as_str()).into_owned(),
        Value::Blob(data) => data.clone(),
        other => other.to_string().into_bytes(),
    }
}

/// What a transaction has changed in a table and not yet in its index.
struct Waiting {
    conn: usize,
    trigger: String,
    shadow: Shadow,
    index: Rc<dyn FtsIndex>,
    ops: Vec<Op>,
    bytes: usize,
    /// How many of them are of statements that have ended.
    done: usize,
    /// Whether a savepoint was made after one of them: it can be rolled back, and they stay.
    is_held: bool,
    /// The version of the schema it was opened for.
    version: Option<u32>,
    /// A row that an `INSERT OR REPLACE` can replace: a trigger sees it only before.
    replaced: Option<Op>,
}

thread_local! {
    /// The connection whose statement has changed rows that the engine doesn't know of, and how
    /// many: a command counts as one.
    static RAN: Cell<(usize, i64)> = const { Cell::new((0, 0)) };
    /// The connection whose UPDATE has changed a row, and its id.
    static WROTE: Cell<Option<(usize, i64)>> = const { Cell::new(None) };
    /// Whether rows are copied with the tables of their indexes.
    static COPIES: Cell<bool> = const { Cell::new(false) };
    static WAITING: RefCell<Vec<Waiting>> = const { RefCell::new(Vec::new()) };
}

/// While this lives, a row that comes has its words in the index already, or gets them with it.
pub(crate) struct Copies(bool);

impl Copies {
    pub fn begin() -> Self {
        Self(COPIES.replace(true))
    }
}

impl Drop for Copies {
    fn drop(&mut self) {
        COPIES.set(self.0);
    }
}

thread_local! {
    /// Tables whose index `optimize()` is to write when the statement has ended: the connection,
    /// the database and the name of each.
    static LATER: RefCell<Vec<(usize, String, String)>> = const { RefCell::new(Vec::new()) };
}

/// The tables whose index is to be written now that no statement of `conn` runs.
pub(crate) fn optimize_later(conn: &Arc<Connection>) -> Vec<(String, String)> {
    let key = key_of(conn);
    LATER.with_borrow_mut(|all| {
        let own = all.extract_if(.., |(of, ..)| *of == key);
        own.map(|(_, database, name)| (database, name)).collect()
    })
}

/// Writes the index of the table `name` as one segment.
pub(crate) fn optimize(conn: &Arc<Connection>, database: &str, name: &str) -> Result<()> {
    let found = find_all(conn, None, |id, of| {
        let is_it = of.eq_ignore_ascii_case(database);
        is_it.then(|| {
            conn.with_schema(id, |schema| {
                let (meta, args) = tables(schema).into_iter().find(|(m, _)| m.name == name)?;
                let index = index_of(&meta, &args).ok()?;
                Some((Shadow::new(conn, (id, of), &meta), index))
            })
        })?
    });
    if let Some((shadow, index)) = found {
        nested(conn, || index.command(&shadow, "optimize", &Value::Null))?;
    }
    Ok(())
}

/// Whether a table with an index was seen.
static ANY: AtomicBool = AtomicBool::new(false);

pub(crate) fn any() -> bool {
    ANY.load(Relaxed)
}

/// Whether a table without one was seen: builds before this one wrote only `v_content`.
static OLD: AtomicBool = AtomicBool::new(false);

/// The tables without an index that could have one: each with its database. (One with `content=`
/// has its own copy of the texts from then, which the application relies on.)
pub(crate) fn old(conn: &Arc<Connection>) -> Vec<(String, VTabMeta, Vec<String>)> {
    let mut all = Vec::new();
    if !OLD.load(Relaxed) {
        return all;
    }
    find_all(conn, None, |id, database| {
        conn.with_schema(id, |schema| {
            for (meta, args) in tables(schema) {
                let made = Definition::read(meta.engine, &meta.name, &args);
                let is_own = made.is_ok_and(|made| made.content == Content::Own);
                if is_own && !has_index(schema, &meta) && index_of(&meta, &args).is_ok() {
                    all.push((database.to_string(), meta, args));
                }
            }
        });
        None::<()>
    });
    all
}

fn key_of(conn: &Arc<Connection>) -> usize {
    Arc::as_ptr(conn) as usize
}

/// The full-text table `name`, if it has an index and its texts are in a table of the application.
/// (Builds before this one put them into `v_content` all the same, and made no index.)
pub(crate) fn with_other_texts(
    schema: &Schema,
    name: &str,
    module: VTabEngine,
    args: &[String],
) -> Option<VTabMeta> {
    let made = Definition::read(module, name, args).ok()?;
    if made.content == Content::Own {
        return None;
    }
    let mut meta = VTabMeta::from_spec(name, module, args, None);
    let names = |columns: &[tc::schema::Column]| {
        let names = columns.iter().map(|c| c.name.clone());
        names.collect::<Vec<_>>()
    };
    meta.find_texts(&made, |table| {
        let view = || schema.get_view(NamespaceId::ROOT, table);
        let table = schema.get_btree_table(NamespaceId::ROOT, table);
        table
            .map(|table| names(table.columns()))
            .or_else(|| view().map(|view| names(&view.columns)))
    });
    has_index(schema, &meta).then_some(meta)
}

/// The full-text tables of a schema, each with the arguments of its module.
fn tables(schema: &Schema) -> Vec<(VTabMeta, Vec<String>)> {
    let read = |table: &Arc<tc::schema::Table>| {
        let tc::schema::Table::Virtual(table) = &**table else {
            return None;
        };
        let (module, args) = &**table.created_with.as_ref()?;
        let module = VTabEngine::from_module(module)?;
        let name = tc::schema::Table::Virtual(Arc::clone(table)).legacy_name();
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        if let Some(meta) = with_other_texts(schema, &name, module, &args) {
            return Some((meta, args));
        }
        let content = schema.get_btree_table(NamespaceId::ROOT, &format!("{name}_content"))?;
        let columns = content.columns().iter().map(|c| c.name.clone()).collect();
        let meta = VTabMeta::from_spec(&name, module, &args, Some(columns));
        Some((meta, args))
    };
    schema.tables(NamespaceId::ROOT).filter_map(read).collect()
}

/// The full-text tables of a schema as triggers write to them, by their lower-case names.
pub(crate) fn targets(schema: &Schema) -> Vec<(String, Target)> {
    let target = |(meta, _): (VTabMeta, Vec<String>)| {
        let target = Target {
            name: meta.name.clone(),
            columns: meta.columns.clone(),
            fts: Some(Arc::new(meta)),
            ..Target::default()
        };
        (target.name.to_ascii_lowercase(), target)
    };
    tables(schema).into_iter().map(target).collect()
}

/// The full-text table `name` of a database: the database, its name as it was given, and the ends of
/// the names of the tables behind it.
pub(crate) fn named(
    conn: &Arc<Connection>,
    database: &str,
    name: &str,
) -> Option<(String, String, Vec<String>)> {
    find_all(conn, Some(database), |id, database| {
        conn.with_schema(id, |schema| {
            let (meta, _) = tables(schema)
                .into_iter()
                .find(|(meta, _)| meta.name.eq_ignore_ascii_case(name))?;
            let has = |of: &String| schema.get_btree_table(NamespaceId::ROOT, of).is_some();
            let all = meta.shadow_table_names().into_iter().filter(has);
            let ends = all.map(|of| of[meta.name.len()..].to_string()).collect();
            Some((database.to_string(), meta.name, ends))
        })
    })
}

/// Whether the schema has the tables of the index of `meta`.
fn has_index(schema: &Schema, meta: &VTabMeta) -> bool {
    let of = match meta.engine {
        VTabEngine::Fts5 => "data",
        VTabEngine::Fts3 | VTabEngine::Fts4 => "segdir",
    };
    let name = format!("{}_{of}", meta.name);
    schema.get_btree_table(NamespaceId::ROOT, &name).is_some()
}

/// The name of the triggers of the table `name`, which the functions get.
pub(crate) fn trigger_of(name: &str) -> String {
    format!("{NOTE} {name}")
}

/// The same for the table of this name in the database with the number `id`.
pub(crate) fn trigger_in(trigger: &str, id: usize) -> String {
    format!("{trigger}\x1f{id}")
}

/// The trigger for a table in the database with the number `id`: other databases can have a table
/// of the same name, and the functions have to know which one it is. None if it calls none of them.
pub(crate) fn with_database(trigger: &Trigger, id: usize) -> Option<Trigger> {
    struct Numbered(usize, bool);
    impl Visit for Numbered {
        fn expr(&mut self, e: &mut Expr) {
            let Expr::Literal(Literal::String(text)) = e else {
                return;
            };
            let is_ours = text.strip_prefix('\'').is_some_and(|t| t.starts_with(NOTE));
            if let Some(inner) = text.strip_suffix('\'').filter(|_| is_ours) {
                *text = format!("{}'", trigger_in(inner, self.0));
                self.1 = true;
            }
        }
    }
    // (A temporary one can write to any database.)
    if trigger.temporary {
        return None;
    }
    let mut made = trigger.clone();
    let mut numbered = Numbered(id, false);
    for command in &mut made.commands {
        visit_command(command, &mut numbered);
    }
    numbered.1.then_some(made)
}

/// Gives the tables of a schema their triggers.
fn add_triggers(schema: &mut Schema) -> tc::Result<()> {
    for (meta, args) in tables(schema) {
        ANY.store(true, Relaxed);
        let table = &meta.backing_table;
        let begin = trigger_of(&meta.name);
        let known = schema.get_triggers_for_table(NamespaceId::ROOT, table);
        if known.into_iter().any(|t| t.name == begin) {
            continue;
        }
        if meta.foreign_content || index_of(&meta, &args).is_err() {
            continue;
        }
        if !has_index(schema, &meta) {
            OLD.store(true, Relaxed);
            continue;
        }
        let row = |of: &str| {
            let values = meta.values(&format!("{of}.")).join(",");
            format!(",{of}.{},{values}", quoted(&meta.rowid_col))
        };
        let name = format!("'{}'", begin.replace('\'', "''"));
        let id = quoted(&meta.rowid_col);
        let (old, new) = (row("old"), row("new"));
        // What the function gets first: 0 a new row, 1 one that goes, 2 the id of one that may be
        // replaced, 3 a row that an UPDATE has changed.
        for (when, calls) in [
            (
                "BEFORE INSERT",
                format!("SELECT {NOTE}({name},2,new.{id});"),
            ),
            ("AFTER INSERT", format!("SELECT {NOTE}({name},0{new});")),
            ("AFTER DELETE", format!("SELECT {NOTE}({name},1{old});")),
            (
                "AFTER UPDATE",
                format!("SELECT {NOTE}({name},1{old}); SELECT {NOTE}({name},3{new});"),
            ),
            (
                "BEFORE UPDATE",
                format!("SELECT {NOTE}({name},2,new.{id}) WHERE new.{id}<>old.{id};"),
            ),
        ] {
            let sql = format!(
                "CREATE TRIGGER {} {when} ON {} BEGIN {calls} END",
                quoted(&begin),
                quoted(table)
            );
            let read = turso_parser::parser::Parser::new(sql.as_bytes()).next();
            let Some(Ok(Cmd::Stmt(Stmt::CreateTrigger {
                time,
                event,
                commands,
                ..
            }))) = read
            else {
                return Err(LimboError::InternalError(format!("cannot parse {sql}")));
            };
            let trigger = Trigger::new(
                begin.clone(),
                sql,
                table.clone(),
                time,
                event,
                true,
                None,
                commands,
                false,
                None,
            );
            schema.add_trigger(NamespaceId::ROOT, trigger, table)?;
        }
    }
    Ok(())
}

/// The step of reading a schema that adds the triggers.
pub(crate) struct Triggers;

impl LoadStep for Triggers {
    fn next_query(&mut self, load: &mut SchemaLoad) -> tc::Result<Option<LoadQuery>> {
        if !tables(load.schema()).is_empty() {
            add_triggers(load.schema_mut()?)?;
        }
        Ok(None)
    }

    fn row(&mut self, _: &mut SchemaLoad, _: &tc::Row) -> tc::Result<()> {
        Ok(())
    }
}

/// The same after a table was made, which changes the schema that is there.
pub(crate) fn hook(conn: &Arc<Connection>, database: Option<&str>) {
    let mut ids = Vec::new();
    find_all(conn, database, |id, _| {
        ids.push(id);
        None::<()>
    });
    for id in ids {
        let _ = conn.with_database_schema_mut(id, add_triggers);
    }
}

/// Why the index of `meta` in the database `id` can't be written, if it can't.
pub(crate) fn why_only_read(conn: &Connection, id: usize, meta: &VTabMeta) -> Option<String> {
    conn.with_schema(id, |schema| {
        let all = tables(schema);
        let of = all
            .iter()
            .find(|(m, _)| m.name.eq_ignore_ascii_case(&meta.name));
        match of {
            Some((meta, args)) => index_of(meta, args).err(),
            None => Some("its rows are in another table".to_string()),
        }
    })
}

fn open(conn: &Arc<Connection>, trigger: &str) -> tc::Result<Waiting> {
    let (begin, place) = match trigger.split_once('\x1f') {
        Some((begin, id)) => (begin, id.parse().ok()),
        None => (trigger, None),
    };
    let name = begin.strip_prefix(NOTE).unwrap_or(begin).trim_start();
    let found = find_all(conn, None, |id, database| {
        if place.is_some_and(|place: usize| place != id) {
            return None;
        }
        conn.with_schema(id, |schema| {
            let all = tables(schema);
            let (meta, args) = all.into_iter().find(|(m, _)| m.name == name)?;
            let of_table = schema.get_triggers_for_table(NamespaceId::ROOT, &meta.backing_table);
            if !meta.foreign_content && !of_table.into_iter().any(|t| t.name == begin) {
                return None;
            }
            let index = index_of(&meta, &args).ok()?;
            Some((Shadow::new(conn, (id, database), &meta), index))
        })
    });
    let Some((shadow, index)) = found else {
        return Err(LimboError::SqlError(format!("no such table: {name}")));
    };
    let version = Some(shadow.schema_version());
    Ok(Waiting {
        conn: key_of(conn),
        trigger: trigger.to_string(),
        shadow,
        index,
        ops: Vec::new(),
        bytes: 0,
        done: 0,
        is_held: false,
        version,
        replaced: None,
    })
}

/// Calls `f` with what waits for the table of `trigger`. Nothing is borrowed meanwhile.
fn with<T>(
    conn: &Arc<Connection>,
    trigger: &str,
    f: impl FnOnce(&mut Waiting) -> tc::Result<T>,
) -> tc::Result<T> {
    let known = WAITING.with_borrow_mut(|all| {
        let is = |w: &Waiting| w.conn == key_of(conn) && w.trigger == trigger;
        let at = all.iter().position(is)?;
        Some(all.swap_remove(at))
    });
    // (The table can be another one by now.)
    let is_right = |w: &Waiting| {
        !w.ops.is_empty() || w.version.is_some_and(|v| v == w.shadow.schema_version())
    };
    let mut waiting = match known.filter(is_right) {
        Some(waiting) => waiting,
        None => open(conn, trigger)?,
    };
    let done = f(&mut waiting);
    WAITING.with_borrow_mut(|all| all.push(waiting));
    done
}

/// The functions of the triggers and of commands.
pub(crate) fn call(
    conn: &Arc<Connection>,
    name: &str,
    args: &[Value],
) -> Option<tc::Result<Value>> {
    if let Some(done) = search::call(conn, name, args) {
        return Some(done);
    }
    match (name, args) {
        (NOTE, [Value::Text(trigger), what, row @ ..]) => {
            Some(note(conn, trigger.as_str(), what.as_int()?, row))
        }
        (COMMAND, [Value::Text(trigger), is_direct, command, value, row @ ..]) => {
            let is_direct = is_direct.as_int() == Some(1);
            let done = command_of(conn, trigger.as_str(), (command, value, row), is_direct);
            Some(done)
        }
        (LANGUAGE, [value]) => {
            // (`sqlite3_value_int()`)
            let language = search::integer_of(value) as i32;
            Some(if language < 0 {
                Err(error(CONSTRAINT.to_string()))
            } else {
                Ok(Value::from_i64(i64::from(language)))
            })
        }
        (ROW, [Value::Text(trigger), is_direct, what, row @ ..]) => {
            let is_direct = is_direct.as_int() == Some(1);
            Some(row_of_statement(
                conn,
                trigger.as_str(),
                what.as_int()?,
                row,
                is_direct,
            ))
        }
        _ => None,
    }
}

fn error(why: String) -> LimboError {
    if why == "database disk image is malformed" {
        return LimboError::Corrupt(why);
    }
    LimboError::SqlError(why)
}

fn note(conn: &Arc<Connection>, trigger: &str, what: i64, row: &[Value]) -> tc::Result<Value> {
    if COPIES.get() {
        return Ok(Value::Null);
    }
    with(conn, trigger, |waiting| {
        if what == 2 {
            let id = row.first().and_then(Value::as_int);
            // (A row without an id has -1 before it is there.)
            let id = id.filter(|id| *id != -1);
            let old = id.map(|id| {
                let condition = format!(" WHERE {}={id}", quoted(&waiting.shadow.rowid));
                nested(conn, || waiting.shadow.read(&condition))
            });
            let old = old.transpose().map_err(error)?;
            waiting.replaced = old.and_then(|rows| rows.into_iter().next());
            return Ok(Value::Null);
        }
        let Some(mut op) = row_of(what == 1, row.iter()) else {
            return Ok(Value::Null);
        };
        op.is_deleted = what == 1;
        let of = (what == 3).then_some(op.rowid);
        if let Some(id) = waiting.index.last_id(of).filter(|_| what != 0) {
            WROTE.set(Some((key_of(conn), id)));
        }
        if !op.is_deleted {
            let replaced = waiting.replaced.take();
            if let Some(old) = replaced.filter(|old| old.rowid == op.rowid) {
                waiting.add(Op {
                    is_deleted: true,
                    ..old
                });
            }
        }
        waiting.add(op);
        if waiting.bytes > MOST_WAITING && waiting.done == 0 && !waiting.is_held {
            waiting.write()?;
        }
        Ok(Value::Null)
    })
}

/// A row of a statement on a table with `content=`: 0 a new row, 1 one that goes, 2 one that an
/// UPDATE changes, as it was and as it will be, 3 a new row in place of one with its id, 4 one of
/// which an UPDATE says too little.
fn row_of_statement(
    conn: &Arc<Connection>,
    trigger: &str,
    what: i64,
    row: &[Value],
    is_direct: bool,
) -> tc::Result<Value> {
    with(conn, trigger, |waiting| {
        let name = &waiting.shadow.name;
        if what == 4 {
            return Err(LimboError::SqlError(format!(
                "cannot UPDATE a subset of columns on fts5 contentless-delete table: {name}"
            )));
        }
        if let Some(why) = waiting
            .index
            .refuses(name, what == 2)
            .filter(|_| matches!(what, 1 | 2))
        {
            return Err(LimboError::SqlError(why));
        }
        let (old, new) = match what {
            0 => (&row[..0], row),
            1 => (row, &row[..0]),
            3 => (row, row),
            _ => row.split_at(row.len() / 2),
        };
        waiting.ops_of(old, true)?;
        if let Some((id, texts)) = new.split_first() {
            let id = match id {
                Value::Null if matches!(what, 0 | 3) => {
                    let highest = waiting.ops.iter().map(|op| op.rowid).max().unwrap_or(0);
                    nested(conn, || waiting.index.new_id(&waiting.shadow, highest))
                        .map_err(error)?
                }
                Value::Null => old.first().and_then(Value::as_int).unwrap_or(0),
                id => match id.to_string().trim().parse() {
                    Ok(id) => id,
                    Err(_) => return Err(error(MISMATCH.to_string())),
                },
            };
            waiting.add(Op {
                rowid: id,
                is_deleted: false,
                texts: texts.iter().map(bytes_of).collect(),
            });
            if is_direct {
                let last = if matches!(what, 0 | 3) {
                    Some(id)
                } else {
                    waiting.index.last_id(Some(id))
                };
                WROTE.set(last.map(|id| (key_of(conn), id)));
            }
        } else if waiting.index.deletes_at_once() {
            waiting.write()?;
            let last = waiting.shadow.last_block.take();
            if let Some(id) = last.filter(|_| is_direct) {
                WROTE.set(Some((key_of(conn), id)));
            }
        } else if let Some(id) = waiting.index.last_id(None).filter(|_| is_direct) {
            WROTE.set(Some((key_of(conn), id)));
        }
        if is_direct {
            ran(conn);
        }
        Ok(Value::from_i64(0))
    })
}

/// Counts a row that the statement of `conn` has changed without the engine.
fn ran(conn: &Arc<Connection>) {
    let (of, count) = RAN.get();
    let key = key_of(conn);
    RAN.set((key, if of == key { count + 1 } else { 1 }));
}

impl Waiting {
    /// Adds the row `row`, if it has an id.
    fn ops_of(&mut self, row: &[Value], is_deleted: bool) -> tc::Result<()> {
        if let Some(op) = row_of(is_deleted, row.iter()) {
            self.add(op);
        }
        Ok(())
    }

    fn add(&mut self, op: Op) {
        self.bytes += 64 + op.texts.iter().map(Vec::len).sum::<usize>();
        self.ops.push(op);
    }

    /// Forgets all but the first `count`.
    fn keep(&mut self, count: usize) {
        if count < self.ops.len() {
            self.ops.truncate(count);
            self.done = self.done.min(count);
        }
        if count == 0 {
            (self.bytes, self.is_held) = (0, false);
        }
        self.replaced = None;
    }

    /// Writes what waits to the index.
    fn write(&mut self) -> tc::Result<()> {
        let ops = std::mem::take(&mut self.ops);
        (self.bytes, self.done, self.is_held) = (0, 0, false);
        if ops.is_empty() {
            return Ok(());
        }
        let conn = Arc::clone(&self.shadow.conn);
        let rowid = conn.last_insert_rowid();
        let done = nested(&conn, || self.index.apply(&self.shadow, &ops));
        conn.update_last_rowid(rowid);
        done.map_err(error)
    }
}

/// Writes what waits for the tables of `conn` to their indexes.
pub(crate) fn sync(conn: &Arc<Connection>) -> tc::Result<()> {
    let key = key_of(conn);
    loop {
        let next = WAITING.with_borrow_mut(|all| {
            let at = all
                .iter()
                .position(|w| w.conn == key && !w.ops.is_empty())?;
            Some(all.swap_remove(at))
        });
        let Some(mut waiting) = next else {
            return Ok(());
        };
        let done = waiting.write();
        WAITING.with_borrow_mut(|all| all.push(waiting));
        done?;
    }
}

/// Calls `f` with what waits for each table of `conn`.
fn each_of(conn: &Connection, mut f: impl FnMut(&mut Waiting)) {
    if !any() {
        return;
    }
    let key = std::ptr::from_ref(conn) as usize;
    let _ = WAITING.try_with(|all| {
        let mut all = all.borrow_mut();
        all.iter_mut().filter(|w| w.conn == key).for_each(&mut f);
    });
}

/// What the engine tells of a connection.
pub(crate) struct Hooks;

impl ConnectionHooks for Hooks {
    fn before_commit(&self, conn: &Arc<Connection>) -> tc::Result<()> {
        if any() {
            sync(conn)?;
        }
        Ok(())
    }

    fn root_statement_ended(&self, conn: &Connection, failed: bool) {
        if any() {
            let (of, count) = RAN.take();
            if of == std::ptr::from_ref(conn) as usize {
                conn.set_changes(count);
            }
        }
        if let Some((of, rowid)) = WROTE.take() {
            if of == std::ptr::from_ref(conn) as usize && !failed {
                conn.update_last_rowid(rowid);
            }
        }
        let is_over = conn.get_auto_commit() && !conn.get_pager().holds_write_lock();
        if is_over {
            search::forget(std::ptr::from_ref(conn) as usize);
        }
        each_of(conn, |waiting| {
            if is_over {
                waiting.keep(0);
            } else if failed {
                waiting.keep(waiting.done);
            }
            waiting.done = waiting.ops.len();
        });
    }

    fn transaction_rolled_back(&self, conn: &Connection) {
        each_of(conn, |waiting| {
            waiting.keep(0);
            waiting.version = None;
        });
    }

    fn savepoint_created(&self, conn: &Connection) -> SavepointMemo {
        let mut lengths = Vec::new();
        each_of(conn, |waiting| {
            waiting.is_held |= !waiting.ops.is_empty();
            lengths.push((waiting.trigger.clone(), waiting.ops.len()));
        });
        Arc::new(lengths)
    }

    fn rolled_back_to_savepoint(&self, conn: &Connection, memo: &SavepointMemo) {
        let lengths = memo.downcast_ref::<Vec<(String, usize)>>();
        each_of(conn, |waiting| {
            let known = lengths.and_then(|all| all.iter().find(|(t, _)| *t == waiting.trigger));
            waiting.keep(known.map_or(0, |(_, length)| *length));
            waiting.version = None;
        });
    }
}

/// Forgets what was kept for a connection, or for its schema as it was.
pub(crate) fn closed(conn: &Arc<Connection>) {
    let key = key_of(conn);
    search::closed(key);
    let gone = WAITING.try_with(|all| {
        let (gone, kept): (Vec<_>, _) = all.take().into_iter().partition(|w| w.conn == key);
        all.replace(kept);
        gone
    });
    drop(gone);
}

/// `INSERT INTO v(v, rank) VALUES(command, value)`
fn command_of(
    conn: &Arc<Connection>,
    trigger: &str,
    (command, value, row): (&Value, &Value, &[Value]),
    is_direct: bool,
) -> tc::Result<Value> {
    with(conn, trigger, |waiting| {
        let command = command.to_string();
        if waiting.index.can_delete() && command.eq_ignore_ascii_case("delete") {
            waiting.ops_of(row, true)?;
            if is_direct {
                ran(conn);
                WROTE.set(Some((key_of(conn), 0)));
            }
            return Ok(Value::from_i64(0));
        }
        waiting.write()?;
        let rowid = conn.last_insert_rowid();
        let done = nested(conn, || {
            waiting.index.command(&waiting.shadow, &command, value)
        });
        conn.update_last_rowid(if done == Ok(true) { 0 } else { rowid });
        match done.map_err(error)? {
            true => {
                if is_direct {
                    ran(conn);
                }
                Ok(Value::from_i64(0))
            }
            false => Err(LimboError::SqlError("SQL logic error".to_string())),
        }
    })
}

/// Makes the tables of the index of `meta`, and its index from the rows that are there.
/// A table that we made before had none.
pub(crate) fn create(
    conn: &Arc<Connection>,
    database: &str,
    meta: &VTabMeta,
    args: &[String],
) -> Result<()> {
    let index = index_of(meta, args)?;
    let Some(id) = find_all(conn, Some(database), |id, _| Some(id)) else {
        return Err(format!("unknown database {database}"));
    };
    let shadow = Shadow::new(conn, (id, database), meta);
    let has_rows = conn.with_schema(id, |schema| {
        schema.get_btree_table(NamespaceId::ROOT, &meta.backing_table)
    });
    let schema = schema_of(Some(database)).0;
    for sql in index.create() {
        if has_rows.is_some() && sql.contains("{content}") {
            continue;
        }
        shadow.once(&sql)?;
        // The engine writes the text of a table anew.
        let of = sql
            .split_once('{')
            .and_then(|(_, rest)| rest.split_once('}'));
        let name = format!("{}_{}", meta.name, of.map_or("", |(of, _)| of));
        let text = |text: &str| Value::build_text(text.to_string());
        let stored = shadow
            .named(&sql)
            .replacen(&format!("{}.", quoted(database)), "", 1);
        let keep = format!("UPDATE {schema} SET sql=?1 WHERE type='table' AND name=?2");
        shadow.keep_text(&keep, &[text(&stored), text(&name)])?;
    }
    index.begin(&shadow)?;
    if has_rows.is_some() {
        index.apply(&shadow, &shadow.content()?)?;
    }
    Ok(())
}

/// What is in quotes, or `value` as it is.
pub(crate) fn unquoted(value: &str) -> String {
    let value = value.trim();
    let first = value.chars().next().unwrap_or(' ');
    let last = match first {
        '\'' | '"' | '`' => first,
        '[' => ']',
        _ => return value.to_string(),
    };
    let inner = &value[1..];
    let inner = inner.strip_suffix(last).unwrap_or(inner);
    inner.replace(&format!("{last}{last}"), &last.to_string())
}

/// Whether `INSERT INTO v(v)` names the table as a column.
pub(crate) fn is_command(meta: &VTabMeta, columns: &[tc::ast::Name]) -> bool {
    let names_table = |c: &tc::ast::Name| c.as_str().eq_ignore_ascii_case(&meta.name);
    let is_column = meta
        .columns
        .iter()
        .any(|c| c.eq_ignore_ascii_case(&meta.name));
    !is_column && columns.iter().any(names_table)
}
