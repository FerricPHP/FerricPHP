// buzzs-rust-php-project - Copyright (c) 2027 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Searches in full-text tables.
//!
//! `t MATCH q` is `t.rowid IN (SELECT id FROM` [`ROWS`]`(table, q))` ([`crate::vtabs`]), and
//! `snippet(t, ..)` and its like are [`AUXILIARY`]. A search finds all of its rows at once and
//! stays for these functions.

use super::{bytes_of, error, key_of, nested, tables, Shadow, Waiting, NOTE, WAITING};
use crate::dialect::{find_all, rules_of};
use crate::vtabs::{VTabEngine, VTabMeta};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use turso_core as tc;
use turso_core::native_ext::{ConstraintInfo, ConstraintUsage, IndexInfo, OrderByInfo};
use turso_core::sync::RwLock;
use turso_core::vtab::column_definition;
use turso_core::{Connection, InternalVirtualTable, InternalVirtualTableCursor, LimboError, Value};
use turso_ext::{ConstraintOp, ResultCode};

use super::definition::Definition;
use super::Result;

/// The table-valued function that has the rows of a search.
pub(crate) const ROWS: &str = "__ferric_fts_rows";
/// Makes one value of the searches of a statement in one table: the order its rows are to come in
/// (the sum of 1 for the last one first and 2 for the order of `rank`), what `rank` is to be, and
/// for each search its column, which is -1 for all of them, and its text. What stands for the
/// column [`IN_LANGUAGE`] is the language to search in.
pub(crate) const QUERY: &str = "__ferric_fts_query";
pub(crate) const IN_LANGUAGE: i64 = -2;
/// The functions for the rows of a search: its arguments are the name of the function, the table,
/// the searches, the rowid, how many arguments the function has, these arguments, and the
/// columns of the row.
pub(crate) const AUXILIARY: &str = "__ferric_fts_auxiliary";

/// A call that fails with the text `why`.
pub(crate) fn failure(why: &str) -> String {
    format!("{AUXILIARY}('{}')", why.replace('\'', "''"))
}

/// How many searches of a connection stay.
const MOST_KEPT: usize = 8;

/// A search: the column it is for, or None for all, and its text, or None for NULL.
pub(crate) type Query = (Option<usize>, Option<Vec<u8>>);

/// The order that the rows of a search come in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Order {
    Rowid {
        descends: bool,
    },
    /// By `rank`, which is what the value says.
    Rank {
        rank: Value,
        descends: bool,
    },
}

impl Order {
    /// Whether the rowids are read from the last to the first.
    pub fn descends(&self) -> bool {
        matches!(self, Self::Rowid { descends: true })
    }
}

/// What a function gets for a row.
pub(crate) struct Call<'a> {
    pub shadow: &'a Shadow,
    pub function: &'a str,
    pub rowid: i64,
    pub args: &'a [Value],
    /// The columns of the row, if the call has them.
    pub row: &'a [Value],
    /// The row, if it had to be read.
    pub read: RefCell<Option<Vec<Option<Vec<u8>>>>>,
}

impl Call<'_> {
    /// The text of a column; None for NULL.
    pub fn text(&self, column: usize) -> Option<Vec<u8>> {
        if !self.row.is_empty() {
            return text_of(self.row.get(column)?);
        }
        let mut read = self.read.borrow_mut();
        let row = read.get_or_insert_with(|| self.shadow.texts(self.rowid).unwrap_or_default());
        row.get(column)?.clone()
    }
}

/// `sqlite3_value_text()`; None for NULL.
pub(crate) fn text_of(value: &Value) -> Option<Vec<u8>> {
    (!matches!(value, Value::Null)).then(|| bytes_of(value))
}

/// A value of the text `text`.
pub(crate) fn text_value(text: Option<Vec<u8>>) -> Value {
    text.map_or(Value::Null, |text| {
        Value::build_text(crate::rawtext::encode_bytes(&text).into_owned())
    })
}

/// What a search has found.
pub(crate) trait Hits {
    /// The rowids in the order that was asked for.
    fn rows(&self) -> &[i64];
    fn call(&self, call: &Call<'_>) -> Result<Value>;
}

/// A table that is searched.
struct Searched {
    conn: usize,
    table: String,
    version: u32,
    shadow: Rc<Shadow>,
    index: Rc<dyn super::FtsIndex>,
    /// Whether its index is in the database. If not, each search makes one of the texts.
    has_index: bool,
    kept: Vec<(Value, Rc<dyn Hits>)>,
}

thread_local! {
    static SEARCHED: RefCell<Vec<Searched>> = const { RefCell::new(Vec::new()) };
}

/// Forgets the tables of a connection that is closed.
pub(super) fn closed(key: usize) {
    let gone = SEARCHED.try_with(|all| {
        let (gone, kept): (Vec<_>, _) = all.take().into_iter().partition(|s| s.conn == key);
        all.replace(kept);
        gone
    });
    drop(gone);
}

/// Forgets what the searches of a connection have found.
pub(super) fn forget(key: usize) {
    let _ = SEARCHED.try_with(|all| {
        let mut all = all.borrow_mut();
        let own = all.iter_mut().filter(|s| s.conn == key);
        own.for_each(|searched| searched.kept.clear());
    });
}

fn open(conn: &Arc<Connection>, table: &str) -> tc::Result<Searched> {
    let (name, place) = match table.split_once('\x1f') {
        Some((name, id)) => (name, id.parse::<usize>().ok()),
        None => (table, None),
    };
    let name = name.strip_prefix(NOTE).unwrap_or(name).trim_start();
    let found = find_all(conn, None, |id, database| {
        if place.is_some_and(|place| place != id) {
            return None;
        }
        conn.with_schema(id, |schema| {
            let all = tables(schema);
            let (meta, args) = all.into_iter().find(|(m, _)| m.name == name)?;
            let index = index_for(&meta, &args);
            let has_index = super::has_index(schema, &meta);
            Some((Shadow::new(conn, (id, database), &meta), index, has_index))
        })
    });
    let Some((shadow, index, has_index)) = found else {
        return Err(LimboError::SqlError(format!("no such table: {name}")));
    };
    Ok(Searched {
        conn: key_of(conn),
        table: table.to_string(),
        version: shadow.schema_version(),
        shadow: Rc::new(shadow),
        index: index.map_err(error)?,
        has_index,
        kept: Vec::new(),
    })
}

/// The index of `meta` to search in, also if it can't be written.
fn index_for(meta: &VTabMeta, args: &[String]) -> Result<Rc<dyn super::FtsIndex>> {
    let mut made = Definition::read(meta.engine, &meta.name, args)?;
    made.take_columns(meta.columns.clone());
    let index: Option<Rc<dyn super::FtsIndex>> = match meta.engine {
        VTabEngine::Fts5 => crate::fts5::Table::new(&made).map(|t| Rc::new(t) as Rc<_>),
        VTabEngine::Fts3 => crate::fts3::Table::new(&made, false).map(|t| Rc::new(t) as Rc<_>),
        VTabEngine::Fts4 => crate::fts3::Table::new(&made, true).map(|t| Rc::new(t) as Rc<_>),
    };
    index.ok_or_else(|| "unknown tokenizer".to_string())
}

/// Writes what waits for the index of a table, so that a search finds it.
pub(super) fn write_waiting(conn: &Arc<Connection>, table: &str) -> tc::Result<()> {
    let waiting = WAITING.with_borrow_mut(|all| {
        let is = |w: &Waiting| w.conn == key_of(conn) && w.trigger == table && !w.ops.is_empty();
        let at = all.iter().position(is)?;
        Some(all.swap_remove(at))
    });
    let Some(mut waiting) = waiting else {
        return Ok(());
    };
    let done = waiting.write();
    WAITING.with_borrow_mut(|all| all.push(waiting));
    done
}

/// What the searches `query` find in `table`. Where `is_new`, they are made again.
fn hits(
    conn: &Arc<Connection>,
    table: &str,
    query: &Value,
    is_new: bool,
) -> tc::Result<(Rc<Shadow>, Rc<dyn Hits>)> {
    let key = key_of(conn);
    let known = SEARCHED.with_borrow(|all| {
        let searched = all.iter().find(|s| s.conn == key && s.table == table)?;
        let (_, hits) = searched.kept.iter().find(|(of, _)| of == query)?;
        Some((Rc::clone(&searched.shadow), Rc::clone(hits)))
    });
    if let Some(known) = known.filter(|_| !is_new) {
        return Ok(known);
    }
    write_waiting(conn, table)?;
    let taken = SEARCHED.with_borrow_mut(|all| {
        let at = all.iter().position(|s| s.conn == key && s.table == table)?;
        Some(all.swap_remove(at))
    });
    let is_right = |s: &Searched| s.version == s.shadow.schema_version();
    let mut searched = match taken.filter(is_right) {
        Some(searched) => searched,
        None => open(conn, table)?,
    };
    let (shadow, index) = (Rc::clone(&searched.shadow), Rc::clone(&searched.index));
    let found = nested(conn, || {
        let (order, language, queries) = read_query(query);
        index.search(&shadow, searched.has_index, &queries, &order, language)
    });
    let found = found.map_err(error).inspect(|hits| {
        searched.kept.retain(|(of, _)| of != query);
        if searched.kept.len() == MOST_KEPT {
            searched.kept.remove(0);
        }
        searched.kept.push((query.clone(), Rc::clone(hits)));
    });
    SEARCHED.with_borrow_mut(|all| all.push(searched));
    Ok((shadow, found?))
}

/// The value of [`QUERY`] for a search in a column: the column and the size of the text as
/// 8 bytes each, and the text. The size of NULL is -1.
fn put_query(to: &mut Vec<u8>, column: i64, text: &Value) {
    let text = text_of(text);
    let size = text.as_ref().map_or(-1, |text| text.len() as i64);
    to.extend(column.to_ne_bytes());
    to.extend(size.to_ne_bytes());
    to.extend(text.unwrap_or_default());
}

/// The order, the language and the searches of [`QUERY`].
fn read_query(value: &Value) -> (Order, i64, Vec<Query>) {
    let mut all = Vec::new();
    let mut language = 0;
    let Value::Blob(data) = value else {
        return (Order::Rowid { descends: false }, language, all);
    };
    let Some((order, mut rest)) = data.split_first() else {
        return (Order::Rowid { descends: false }, language, all);
    };
    while let Some((column, after)) = rest.split_first_chunk::<8>() {
        let Some((size, after)) = after.split_first_chunk::<8>() else {
            break;
        };
        let size = usize::try_from(i64::from_ne_bytes(*size)).ok();
        let text = size.and_then(|size| after.get(..size)).map(<[u8]>::to_vec);
        rest = after.get(size.unwrap_or(0)..).unwrap_or_default();
        let column = i64::from_ne_bytes(*column);
        if column == IN_LANGUAGE {
            language = i64::from(integer_of(&text_value(text)) as i32);
            continue;
        }
        all.push((usize::try_from(column).ok(), text));
    }
    if all.is_empty() {
        return (Order::Rowid { descends: false }, language, all);
    }
    let (_, rank) = all.remove(0);
    let descends = order & 1 != 0;
    let order = if order & 2 == 0 {
        Order::Rowid { descends }
    } else {
        let rank = text_value(rank);
        Order::Rank { rank, descends }
    };
    (order, language, all)
}

/// The functions of searches.
pub(super) fn call(
    conn: &Arc<Connection>,
    name: &str,
    args: &[Value],
) -> Option<tc::Result<Value>> {
    if name == QUERY {
        let [order, rank, args @ ..] = args else {
            return None;
        };
        let mut out = vec![order.as_int().unwrap_or(0) as u8];
        put_query(&mut out, -1, rank);
        for pair in args.chunks_exact(2) {
            put_query(&mut out, pair[0].as_int().unwrap_or(-1), &pair[1]);
        }
        return Some(Ok(Value::Blob(out)));
    }
    if name != AUXILIARY {
        return None;
    }
    let [Value::Text(function), Value::Text(table), query, rowid, count, rest @ ..] = args else {
        // What the statement does wrong.
        let why = match args {
            [Value::Text(function), _] => format!("no such cursor: {}", function.as_str()),
            _ => args.first().map(ToString::to_string).unwrap_or_default(),
        };
        return Some(Err(LimboError::SqlError(why)));
    };
    let count = usize::try_from(count.as_int()?).ok()?;
    let (args, row) = rest.split_at_checked(count)?;
    let Some(rowid) = rowid.as_int() else {
        // (The row of an outer join that isn't there.)
        return Some(Ok(Value::Null));
    };
    let done = hits(conn, table.as_str(), query, false).and_then(|(shadow, hits)| {
        let call = Call {
            shadow: &shadow,
            function: function.as_str(),
            rowid,
            args,
            row,
            read: RefCell::new(None),
        };
        nested(conn, || hits.call(&call)).map_err(error)
    });
    Some(done)
}

/// [`ROWS`]
#[derive(Debug)]
pub(crate) struct Rows;

impl Rows {
    pub fn columns() -> Vec<tc::ast::ColumnDefinition> {
        vec![
            column_definition("id", ""),
            column_definition("of_table", "HIDDEN"),
            column_definition("query", "HIDDEN"),
        ]
    }
}

impl InternalVirtualTable for Rows {
    fn name(&self) -> String {
        ROWS.to_string()
    }

    fn open(
        &self,
        conn: Arc<Connection>,
    ) -> tc::Result<Arc<RwLock<dyn InternalVirtualTableCursor>>> {
        Ok(Arc::new(RwLock::new(Cursor {
            conn,
            rows: Vec::new(),
            at: 0,
        })))
    }

    fn best_index(
        &self,
        constraints: &[ConstraintInfo],
        _: &[OrderByInfo],
    ) -> std::result::Result<IndexInfo, ResultCode> {
        let mut usages = Vec::with_capacity(constraints.len());
        let mut found = 0;
        for constraint in constraints {
            let is_argument = matches!(constraint.column_index, 1 | 2)
                && matches!(constraint.op, ConstraintOp::Eq)
                && constraint.usable;
            found += u32::from(is_argument);
            usages.push(ConstraintUsage {
                argv_index: is_argument.then_some(constraint.column_index as u32),
                omit: is_argument,
            });
        }
        if found != 2 {
            return Err(ResultCode::ConstraintViolation);
        }
        Ok(IndexInfo {
            idx_num: 1,
            estimated_cost: 100.0,
            estimated_rows: 20,
            constraint_usages: usages,
            ..IndexInfo::default()
        })
    }

    fn columns(&self) -> Vec<tc::ast::ColumnDefinition> {
        Self::columns()
    }

    fn superuser_only(&self) -> bool {
        false
    }
}

struct Cursor {
    conn: Arc<Connection>,
    rows: Vec<i64>,
    at: usize,
}

impl InternalVirtualTableCursor for Cursor {
    fn next(&mut self) -> tc::Result<bool> {
        self.at += 1;
        Ok(self.at < self.rows.len())
    }

    fn rowid(&self) -> i64 {
        self.at as i64 + 1
    }

    fn column(&self, _: usize) -> tc::Result<Value> {
        let rowid = self.rows.get(self.at);
        Ok(rowid.map_or(Value::Null, |rowid| Value::from_i64(*rowid)))
    }

    fn filter(&mut self, args: &[Value], _: Option<String>, _: i32) -> tc::Result<bool> {
        (self.rows, self.at) = (Vec::new(), 0);
        if let [Value::Text(table), query] = args {
            let own = rules_of(Arc::as_ptr(&self.conn) as usize).and_then(|r| r.connection());
            let conn = own.unwrap_or_else(|| Arc::clone(&self.conn));
            let (_, hits) = hits(&conn, table.as_str(), query, true)?;
            self.rows = hits.rows().to_vec();
        }
        Ok(!self.rows.is_empty())
    }
}

/// `sqlite3_value_int64()`
pub(crate) fn integer_of(value: &Value) -> i64 {
    let cast = value.exec_cast("INTEGER").ok();
    cast.and_then(|value| value.as_int()).unwrap_or(0)
}

/// `sqlite3_value_double()`
pub(crate) fn real_of(value: &Value) -> f64 {
    match value.exec_cast("REAL") {
        Ok(value @ Value::Numeric(_)) => value.as_float(),
        _ => 0.0,
    }
}
