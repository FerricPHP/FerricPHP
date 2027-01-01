// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The statements that write to an R*Tree table, as statements on its
//! `t_rowid` whose functions ([`crate::rtree::call`]) keep the tree:
//!
//! - INSERT adds the rows of its source for which `put()` is true. `put()`
//!   adds the entry to the tree, `new()` tells what goes into `t_rowid`.
//! - UPDATE is all done by `mov()`, for the rows it reads first. The statement
//!   that is left counts them.
//! - DELETE deletes the rows whose entries `del()` took out.
//!
//! What the statement reads is read whole before the first write: the engine
//! sorts it, `ORDER BY NULL`, which keeps the order. (A CTE would do as well,
//! but in a trigger ALTER TABLE takes its name for that of a table.) Its own
//! parts are moved, not printed: their parameters keep their numbers.

use crate::compat::{quoted, schema_of, tokens};
use crate::dialect::{self, Rules};
use crate::fts::listing;
use crate::rewrite::{visit, Visit};
use crate::rtree::{self, named, Target};
use crate::vtabs::VTabEngine;
use std::collections::BTreeSet;
use std::sync::Arc;
use turso_core as tc;
use turso_core::ast::{
    AlterTableBody, As, Cmd, Expr, FromClause, InsertBody, JoinOperator, JoinedSelectTable,
    Literal, Name, OneSelect, QualifiedName, ResolveType, ResultColumn, Select, Set, Stmt,
    TriggerCmd, With,
};
use turso_core::function::FuncCtx;
use turso_core::{CmdContext, Connection, Insn, LimboError, NamespaceId, ProgramBuilder, Value};

/// A statement with the values of its parameters.
pub(crate) type Step = (String, Vec<Value>);

/// Where a part of the statement goes.
const HOLE: &str = "SELECT \"\u{1}\"";

fn error<T>(message: String) -> tc::Result<T> {
    Err(LimboError::ParseError(message))
}

/// The tree of a statement of ours, with `part` in its [`HOLE`].
pub(crate) fn template(sql: &str, part: Option<Select>) -> tc::Result<Stmt> {
    struct Fill(Option<Select>);
    impl Visit for Fill {
        fn query(&mut self, select: &mut Select) {
            let OneSelect::Select { columns, .. } = &select.body.select else {
                return;
            };
            let hole = |e: &Expr| matches!(e, Expr::Id(n) | Expr::Name(n) if n.as_str() == "\u{1}");
            if matches!(&columns[..], [ResultColumn::Expr(e, _)] if hole(e)) {
                if let Some(part) = self.0.take() {
                    *select = part;
                }
            }
        }
    }
    let read = turso_parser::parser::Parser::new(sql.as_bytes()).next();
    let Some(Ok(Cmd::Stmt(mut stmt))) = read else {
        return Err(LimboError::InternalError(format!("cannot parse {sql}")));
    };
    visit(&mut stmt, &mut Fill(part));
    Ok(stmt)
}

fn query(sql: &str, part: Option<Select>) -> tc::Result<Select> {
    match template(sql, part)? {
        Stmt::Select(select) => Ok(select),
        _ => Err(LimboError::InternalError(sql.to_string())),
    }
}

fn expression(sql: &str, part: Option<Select>) -> tc::Result<Box<Expr>> {
    if let OneSelect::Select { columns, .. } = query(&format!("SELECT {sql}"), part)?.body.select {
        if let Some(ResultColumn::Expr(e, _)) = columns.into_iter().next() {
            return Ok(e);
        }
    }
    Err(LimboError::InternalError(sql.to_string()))
}

/// A list of `count` names or other texts.
fn list(count: usize, of: impl Fn(usize) -> String) -> String {
    (0..count).map(of).collect::<Vec<_>>().join(",")
}

/// The rows of the query in the [`HOLE`], whose columns are `c0`, `c1`, ...
pub(crate) fn rows_of(count: usize) -> String {
    let names = list(count, |i| format!("NULL AS c{i}"));
    format!("SELECT {names} WHERE 0 UNION ALL SELECT * FROM ({HOLE})")
}

/// A name in a query that has parts of the user's too.
fn own(name: &str) -> String {
    quoted(&format!("\u{1}{name}"))
}

/// The query for the only row of a VALUES, as [`rows_of`] names its columns.
fn only_row(source: &mut Select) -> tc::Result<Option<Select>> {
    let OneSelect::Values(rows) = &mut source.body.select else {
        return Ok(None);
    };
    let [row] = &mut rows[..] else {
        return Ok(None);
    };
    if !source.body.compounds.is_empty() || !source.order_by.is_empty() || source.limit.is_some() {
        return Ok(None);
    }
    let mut one = query(
        &format!("SELECT {}", list(row.len(), |i| format!("NULL AS c{i}"))),
        None,
    )?;
    if let OneSelect::Select { columns, .. } = &mut one.body.select {
        for (column, value) in columns.iter_mut().zip(row.drain(..)) {
            if let ResultColumn::Expr(e, _) = column {
                *e = value;
            }
        }
    }
    one.with = source.with.take();
    Ok(Some(one))
}

fn is_rowid(name: &str) -> bool {
    ["rowid", "oid", "_rowid_"]
        .iter()
        .any(|r| name.eq_ignore_ascii_case(r))
}

/// Adds the CTEs of a statement to those of the query that is left of it.
fn add_with(select: &mut Select, with: Option<With>) {
    let Some(mut with) = with else {
        return;
    };
    if let Some(own) = select.with.take() {
        with.recursive |= own.recursive;
        with.ctes.extend(own.ctes);
    }
    select.with = Some(with);
}

/// An R*Tree table a statement writes to.
struct Write<'a> {
    target: &'a Target,
    /// The database with a dot, or nothing.
    prefix: String,
    conflict: i64,
}

impl<'a> Write<'a> {
    /// In a trigger there is no `database`.
    fn new(target: &'a Target, database: Option<&str>, conflict: Option<ResolveType>) -> Self {
        let conflict = match conflict {
            Some(ResolveType::Ignore) => 1,
            Some(ResolveType::Replace) => 2,
            Some(ResolveType::Fail) => 3,
            Some(ResolveType::Rollback) => 4,
            _ => 0,
        };
        Write {
            target,
            prefix: schema_of(database).1,
            conflict: conflict + database.map_or(rtree::IN_TRIGGER, |_| 0),
        }
    }

    fn table(&self, of: &str) -> String {
        format!(
            "{}{}",
            self.prefix,
            quoted(&format!("{}{of}", self.target.name))
        )
    }

    fn column(&self, name: &str) -> Option<usize> {
        let mut all = self.target.columns.iter();
        all.position(|c| c.eq_ignore_ascii_case(name))
    }

    fn insert(&self, columns: &[Name], source: Option<Select>) -> tc::Result<Stmt> {
        let Target { name, coords, .. } = self.target;
        let all = self.target.columns.len();
        let count = if columns.is_empty() {
            all
        } else {
            columns.len()
        };
        let mut from: Vec<Option<usize>> =
            (0..all).map(|i| columns.is_empty().then_some(i)).collect();
        for (i, column) in columns.iter().enumerate() {
            match self.column(column.as_str()) {
                Some(at) => from[at] = from[at].or(Some(i)),
                None if is_rowid(column.as_str()) => {}
                None => {
                    return error(format!(
                        "table {name} has no column named {}",
                        column.as_str()
                    ))
                }
            }
        }
        let given = source.as_ref().and_then(|s| match &s.body.select {
            OneSelect::Values(rows) => rows.first().map(Vec::len),
            OneSelect::Select { columns, .. } => {
                let known = columns.iter().all(|c| matches!(c, ResultColumn::Expr(..)));
                known.then_some(columns.len())
            }
        });
        match given {
            Some(given) if given != count && columns.is_empty() => {
                return error(format!(
                    "table {name} has {all} columns but {given} values were supplied"
                ));
            }
            Some(given) if given != count => {
                return error(format!("{given} values for {count} columns"));
            }
            _ => {}
        }
        let values = list(all, |i| {
            from[i].map_or("NULL".to_string(), |c| format!("c{c}"))
        });
        let mut source = match source {
            Some(source) => source,
            None => query(
                &format!("VALUES({})", list(count, |_| "NULL".to_string())),
                None,
            )?,
        };
        let auxiliary = all - 1 - coords;
        let (from, source) = match only_row(&mut source)? {
            Some(row) => (HOLE.to_string(), row),
            None => {
                let names = list(count, |i| format!("c{i}"));
                let from = format!("SELECT {names} FROM ({}) ORDER BY NULL", rows_of(count));
                (from, source)
            }
        };
        let sql = format!(
            "INSERT INTO {}(rowid,nodeno{}) SELECT __ferric_rtree_new(-1,c0),\
             __ferric_rtree_new(-2,c0){} FROM ({from}) \
             WHERE __ferric_rtree_put({},{},{values})",
            self.table("_rowid"),
            (0..auxiliary).map(|i| format!(",a{i}")).collect::<String>(),
            (0..auxiliary)
                .map(|i| format!(",__ferric_rtree_new({},c0)", 1 + coords + i))
                .collect::<String>(),
            self.target.number,
            self.conflict,
        );
        template(&sql, Some(source))
    }

    /// The query for the id of the rows an UPDATE or DELETE is for, and then
    /// `more`.
    fn rows(
        &self,
        alias: Option<&Name>,
        more: Vec<Box<Expr>>,
        condition: Option<Box<Expr>>,
        with: Option<With>,
        others: Option<FromClause>,
        order: &str,
    ) -> tc::Result<Select> {
        let alias = quoted(alias.map_or(&self.target.name, |a| a.as_str()));
        let sql = format!(
            "SELECT {alias}.{} AS {} FROM {} AS {alias} ORDER BY {order}",
            quoted(&self.target.columns[0]),
            own("o"),
            self.table(""),
        );
        let mut select = query(&sql, None)?;
        if let OneSelect::Select {
            columns,
            from: Some(from),
            where_clause,
            ..
        } = &mut select.body.select
        {
            columns.extend(more.into_iter().enumerate().map(|(i, e)| {
                let name = Name::exact(format!("\u{1}c{i}"));
                ResultColumn::Expr(e, Some(As::As(name)))
            }));
            *where_clause = condition;
            if let Some(others) = others {
                from.joins.push(JoinedSelectTable {
                    operator: JoinOperator::Comma,
                    table: others.select,
                    constraint: None,
                });
                from.joins.extend(others.joins);
            }
        }
        add_with(&mut select, with);
        Ok(select)
    }

    fn update(
        &self,
        alias: Option<&Name>,
        sets: Vec<Set>,
        condition: Option<Box<Expr>>,
        with: Option<With>,
        others: Option<FromClause>,
    ) -> tc::Result<Stmt> {
        let mut new: Vec<Option<Box<Expr>>> = self.target.columns.iter().map(|_| None).collect();
        for Set { col_names, expr } in sets {
            let count = col_names.len();
            let values = match *expr {
                _ if count == 1 => vec![expr],
                Expr::Parenthesized(values) if values.len() == count => values,
                Expr::Subquery(select) => {
                    let one = |i| {
                        let sql = format!("(SELECT c{i} FROM ({}))", rows_of(count));
                        expression(&sql, Some((*select).clone()))
                    };
                    (0..count).map(one).collect::<tc::Result<_>>()?
                }
                _ => return error(format!("{count} columns assigned 1 values")),
            };
            for (name, value) in col_names.iter().zip(values) {
                match self.column(name.as_str()) {
                    Some(at) => new[at] = Some(value),
                    None if is_rowid(name.as_str()) => {}
                    None => return error(format!("no such column: {}", name.as_str())),
                }
            }
        }
        let table = quoted(alias.map_or(&self.target.name, |a| a.as_str()));
        let columns = new.into_iter().zip(&self.target.columns);
        let values = columns.map(|(value, column)| {
            let same = || expression(&format!("{table}.{}", quoted(column)), None);
            value.map_or_else(same, Ok)
        });
        let values = values.collect::<tc::Result<Vec<_>>>()?;
        let names = list(values.len(), |i| own(&format!("c{i}")));
        let rows = self.rows(alias, values, condition, with, others, "NULL")?;
        let sql = format!(
            "UPDATE {} SET nodeno=nodeno WHERE rowid IN \
             (SELECT __ferric_rtree_mov({},{},{},{names}) FROM ({HOLE}))",
            self.table("_rowid"),
            self.target.number,
            self.conflict,
            own("o"),
        );
        template(&sql, Some(rows))
    }

    fn delete(
        &self,
        alias: Option<&Name>,
        condition: Option<Box<Expr>>,
        with: Option<With>,
    ) -> tc::Result<Stmt> {
        // (C sorts them by their rowid.)
        let rows = self.rows(alias, Vec::new(), condition, with, None, "1")?;
        let sql = format!(
            "DELETE FROM {} WHERE rowid IN (SELECT __ferric_rtree_del({},{}) FROM ({HOLE}))",
            self.table("_rowid"),
            self.target.number,
            own("o"),
        );
        template(&sql, Some(rows))
    }

    /// The RETURNING clause of an INSERT: `SQLite` computes it from what was
    /// given, before the table stores it.
    fn returning(&self, clause: Vec<ResultColumn>) -> tc::Result<Vec<ResultColumn>> {
        let value = |i: usize| {
            let new = format!("__ferric_rtree_new({i},nodeno)");
            let sql = match i {
                0 => format!("CAST({new} AS INTEGER)"),
                _ if i > self.target.coords => new,
                _ if self.target.int => format!("CAST({new} AS INTEGER)"),
                _ => format!("CAST({new} AS REAL)"),
            };
            expression(&sql, None)
        };
        let name = |name: String| Some(As::As(Name::exact(name)));
        let mut out = Vec::new();
        for column in clause {
            let ResultColumn::Expr(mut e, alias) = column else {
                for (i, column) in self.target.columns.iter().enumerate() {
                    out.push(ResultColumn::Expr(value(i)?, name(column.clone())));
                }
                continue;
            };
            let alias = alias.or_else(|| {
                name(match &*e {
                    Expr::Id(n) | Expr::Qualified(_, n) => n.as_str().to_string(),
                    e => e.to_string(),
                })
            });
            tc::walk_expr_mut(&mut e, &mut |e: &mut Expr| {
                if let Expr::Id(n) | Expr::Name(n) | Expr::Qualified(_, n) = e {
                    if let Some(i) = self.column(n.as_str()) {
                        *e = *value(i)?;
                        return Ok(tc::WalkControl::SkipChildren);
                    } else if is_rowid(n.as_str()) {
                        *e = *expression("-1", None)?;
                    }
                }
                Ok(tc::WalkControl::Continue)
            })?;
            out.push(ResultColumn::Expr(e, alias));
        }
        Ok(out)
    }
}

fn upsert<T>(target: &Target) -> tc::Result<T> {
    let name = &target.name;
    error(format!(
        "UPSERT not implemented for virtual table \"{name}\""
    ))
}

/// Rewrites a statement of a connection.
pub(crate) fn statement(stmt: &mut Stmt, rules: &Rules) -> tc::Result<()> {
    let of = |table: &QualifiedName| -> tc::Result<Option<(String, Target)>> {
        let database = table.namespace.as_ref().map(|d| {
            let given = d.as_str().to_string();
            rules.attached_as(d.as_str()).unwrap_or(given)
        });
        let name = table.name.as_str();
        let found = rules
            .connection()
            .and_then(|c| named(&c, database.as_deref(), name));
        match found {
            Some((_, target)) if target.is_old => Err(rtree::is_old(&target.name)),
            found => {
                if let Some((_, target)) = &found {
                    let name = target.name.to_ascii_lowercase();
                    rules.connected.borrow_mut().insert(name);
                }
                Ok(found)
            }
        }
    };
    match stmt {
        Stmt::Insert {
            with,
            or_conflict,
            tbl_name,
            columns,
            body,
            returning,
            ..
        } => {
            let Some((database, target)) = of(tbl_name)? else {
                return Ok(());
            };
            let write = Write::new(&target, Some(&database), *or_conflict);
            let source = match std::mem::replace(body, InsertBody::DefaultValues) {
                InsertBody::Select(_, Some(_)) => return upsert(&target),
                InsertBody::Select(mut select, None) => {
                    add_with(&mut select, with.take());
                    Some(select)
                }
                InsertBody::DefaultValues => None,
            };
            let clause = write.returning(std::mem::take(returning))?;
            let mut new = write.insert(columns, source)?;
            if let Stmt::Insert { returning, .. } = &mut new {
                *returning = clause;
            }
            *stmt = new;
        }
        Stmt::Update(u) => {
            let Some((database, target)) = of(&u.tbl_name)? else {
                return Ok(());
            };
            if !u.returning.is_empty() {
                return error("UPDATE RETURNING is not available on virtual tables".to_string());
            }
            let write = Write::new(&target, Some(&database), u.or_conflict);
            let alias = u.tbl_name.alias.clone();
            let sets = std::mem::take(&mut u.sets);
            let (condition, with) = (u.where_clause.take(), u.with.take());
            *stmt = write.update(alias.as_ref(), sets, condition, with, u.from.take())?;
        }
        Stmt::Delete {
            with,
            tbl_name,
            where_clause,
            returning,
            ..
        } => {
            let Some((database, target)) = of(tbl_name)? else {
                return Ok(());
            };
            if !returning.is_empty() {
                return error("DELETE RETURNING is not available on virtual tables".to_string());
            }
            let write = Write::new(&target, Some(&database), None);
            let alias = tbl_name.alias.clone();
            *stmt = write.delete(alias.as_ref(), where_clause.take(), with.take())?;
        }
        _ => {}
    }
    Ok(())
}

/// Rewrites a statement of a trigger, whose tables are in its database. One
/// that can't be right is refused when the trigger fires.
pub(crate) fn command(stmt: &mut TriggerCmd, target: Option<Target>) {
    let Some(target) = target else {
        return;
    };
    let done = match &target.fts {
        Some(meta) => crate::vtabs::trigger_command(stmt, meta),
        None => rewritten(stmt, &target),
    };
    let Err(e) = done else {
        return;
    };
    let text = match e {
        LimboError::ParseError(text) | LimboError::SqlError(text) => text,
        e => e.to_string(),
    };
    let sql = format!("SELECT __ferric_rtree_no({})", literal(&text));
    if let Ok(select) = query(&sql, None) {
        *stmt = TriggerCmd::Select(select);
    }
}

/// The table a statement of a trigger writes to, in lower case.
pub(crate) fn written(command: &TriggerCmd) -> Option<String> {
    match command {
        TriggerCmd::Insert { tbl_name, .. }
        | TriggerCmd::Update { tbl_name, .. }
        | TriggerCmd::Delete { tbl_name, .. } => Some(tbl_name.as_str().to_ascii_lowercase()),
        TriggerCmd::Select(_) => None,
    }
}

/// Puts `table` before the names of its columns, in a statement of a trigger that
/// has no other table: the engine knows no column of a virtual table when it
/// looks for a name in all triggers, as ALTER TABLE does.
fn qualify(target: &Target, table: &str, e: &mut Expr) {
    let _ = tc::walk_expr_mut(e, &mut |e: &mut Expr| {
        if let Expr::Id(n) | Expr::Name(n) = e {
            let is = |c: &String| c.eq_ignore_ascii_case(n.as_str());
            if target.columns.iter().any(is) || is_rowid(n.as_str()) {
                *e = Expr::Qualified(Name::exact(table.to_string()), n.clone());
                return Ok(tc::WalkControl::SkipChildren);
            }
        }
        Ok(tc::WalkControl::Continue)
    });
}

/// What stands before the name of a column in place of the table's.
const HELD: &str = "\0";

/// The engine gives a column of an ordinary table another name in the texts of
/// triggers, and looks for the table each UPDATE and DELETE writes to: for an
/// R*Tree table that is its `_rowid` until [`given_back`].
pub(crate) fn stand_in(command: &mut TriggerCmd, target: Option<Target>) {
    let Some(target) = target else {
        return;
    };
    let shadow = match &target.fts {
        Some(meta) => meta.backing_table.clone(),
        None => format!("{}_rowid", target.name),
    };
    let table = match command {
        TriggerCmd::Update {
            tbl_name,
            sets,
            where_clause,
            ..
        } => {
            let sets = sets.iter_mut().map(|s| &mut s.expr);
            sets.chain(where_clause)
                .for_each(|e| qualify(&target, HELD, e));
            tbl_name
        }
        TriggerCmd::Delete {
            tbl_name,
            where_clause,
        } => {
            where_clause
                .iter_mut()
                .for_each(|e| qualify(&target, HELD, e));
            tbl_name
        }
        _ => return,
    };
    *table = Name::exact(shadow);
}

/// The text the engine made of `before` with the tables and names it had.
pub(crate) fn given_back(sql: &str, before: &str) -> String {
    let sql = sql.replace(&format!("\"{HELD}\"."), "");
    let mut read =
        [sql.as_str(), before].map(|sql| crate::rewrite::parse_unnamed(sql).map(|r| r.0));
    let [Ok(Some(Cmd::Stmt(new))), Ok(Some(Cmd::Stmt(old)))] = &mut read else {
        return sql;
    };
    if let (Stmt::CreateTrigger { commands: new, .. }, Stmt::CreateTrigger { commands: old, .. }) =
        (&mut *new, old)
    {
        for pair in new.iter_mut().zip(old) {
            if let (
                TriggerCmd::Update { tbl_name: new, .. },
                TriggerCmd::Update { tbl_name: old, .. },
            )
            | (
                TriggerCmd::Delete { tbl_name: new, .. },
                TriggerCmd::Delete { tbl_name: old, .. },
            ) = pair
            {
                *new = old.clone();
            }
        }
    }
    new.to_string()
}

fn rewritten(command: &mut TriggerCmd, target: &Target) -> tc::Result<()> {
    let new = match command.clone() {
        TriggerCmd::Insert {
            or_conflict,
            col_names,
            select,
            upsert: clause,
            ..
        } => {
            if clause.is_some() {
                return upsert(target);
            }
            Write::new(target, None, or_conflict).insert(&col_names, Some(select))?
        }
        TriggerCmd::Update {
            or_conflict,
            sets,
            from,
            where_clause,
            ..
        } => {
            let write = Write::new(target, None, or_conflict);
            let (mut sets, mut condition) = (sets, where_clause);
            if from.is_none() {
                let sets = sets.iter_mut().map(|s| &mut s.expr);
                sets.chain(&mut condition)
                    .for_each(|e| qualify(target, &target.name, e));
            }
            write.update(None, sets, condition, None, from)?
        }
        TriggerCmd::Delete { where_clause, .. } => {
            let write = Write::new(target, None, None);
            let mut condition = where_clause;
            condition
                .iter_mut()
                .for_each(|e| qualify(target, &target.name, e));
            write.delete(None, condition, None)?
        }
        TriggerCmd::Select(_) => return Ok(()),
    };
    *command = match new {
        Stmt::Insert {
            tbl_name,
            columns,
            body: InsertBody::Select(select, _),
            ..
        } => TriggerCmd::Insert {
            or_conflict: None,
            tbl_name: tbl_name.name,
            col_names: columns,
            select,
            upsert: None,
            returning: Vec::new(),
        },
        Stmt::Update(u) => TriggerCmd::Update {
            or_conflict: None,
            tbl_name: u.tbl_name.name,
            sets: u.sets,
            from: None,
            where_clause: u.where_clause,
        },
        Stmt::Delete {
            tbl_name,
            where_clause,
            ..
        } => TriggerCmd::Delete {
            tbl_name: tbl_name.name,
            where_clause,
        },
        _ => return Ok(()),
    };
    Ok(())
}

/// The statements that create or rename an R*Tree table of `database`, with
/// their values.
pub(crate) fn steps(
    conn: &Arc<Connection>,
    stmt: &Stmt,
    sql: &[u8],
    database: &str,
) -> tc::Result<Vec<Step>> {
    let text = |t: &str| Value::build_text(t.to_string());
    if !has_steps(conn, stmt, sql, database)? {
        return Ok(Vec::new());
    }
    let (schema, prefix) = schema_of(Some(database));
    match stmt {
        Stmt::CreateVirtualTable(t) => {
            let name = t.tbl_name.name.as_str();
            let own = String::from_utf8_lossy(definition(sql).unwrap_or(sql));
            let row = format!("INSERT INTO {schema} VALUES('table',?1,?1,0,?2)");
            let stored = text(&format!("CREATE VIRTUAL TABLE {own}"));
            let mut steps = vec![(row, vec![text(name), stored])];
            if let Some(module) = VTabEngine::from_module(t.module_name.as_str()) {
                let columns_of = |table: &str| {
                    let sql = format!("SELECT * FROM {prefix}{}", quoted(table));
                    let stmt = conn.prepare_internal(sql).map_err(|e| e.to_string())?;
                    let names = (0..stmt.num_columns()).map(|i| stmt.get_column_name(i));
                    Ok(names.map(|name| name.to_string()).collect())
                };
                let tables = crate::fts::steps(&prefix, &schema, name, module, &t.args, columns_of);
                steps.extend(tables.map_err(LimboError::SqlError)?);
                steps.push(refresh(&prefix, &[], &[name.to_string()]));
                return Ok(steps);
            }
            if listing::is_module(t.module_name.as_str()) {
                let is_temp = database.eq_ignore_ascii_case("temp");
                listing::check(t.module_name.as_str(), name, &t.args, is_temp)
                    .map_err(LimboError::SqlError)?;
                steps.push(refresh(&prefix, &[], &[name.to_string()]));
                return Ok(steps);
            }
            rtree::columns(&t.args).map_err(LimboError::SqlError)?;
            let page = conn.get_page_size().get() as usize;
            let tables = rtree::create(&prefix, name, &t.args, page);
            // The engine writes the text of a table anew.
            let kept = format!("UPDATE {schema} SET sql=?1 WHERE type='table' AND name=?2");
            for (sql, of) in tables.into_iter().zip(["rowid", "node", "parent", ""]) {
                let stored = text(&sql.replacen(&prefix, "", 1));
                steps.push((sql, Vec::new()));
                if !of.is_empty() {
                    steps.push((kept.clone(), vec![stored, text(&format!("{name}_{of}"))]));
                }
            }
            steps.push(refresh(&prefix, &[], &[name.to_string()]));
            Ok(steps)
        }
        Stmt::AlterTable(t) => {
            let given = t.name.name.as_str();
            let rtree = named(conn, Some(database), given);
            let found = rtree.map(|(database, target)| {
                let behind = ["_rowid", "_node", "_parent"].map(str::to_string);
                (database, target.name, Vec::from(behind))
            });
            let found = found.or_else(|| crate::fts::named(conn, database, given));
            let found = found.or_else(|| {
                let (database, name) = listing::named(conn, Some(database), given)?;
                Some((database, name, Vec::new()))
            });
            let Some((database, name, behind)) = found else {
                return error(format!("no such table: {given}"));
            };
            let AlterTableBody::RenameTo(new) = &t.body else {
                return Ok(Vec::new());
            };
            let (old, new) = (&name, new.as_str());
            // CREATE VIRTUAL TABLE name, and CREATE TABLE name of the others.
            let renamed = |from: &str, to: &str, at: usize| -> tc::Result<String> {
                let mut sql = crate::pragmas::table_text(conn, &quoted(&database), from)?;
                if let Some(name) = tokens(sql.as_bytes()).get(at).copied() {
                    sql.replace_range(name.start..name.end, &quoted(to));
                }
                Ok(sql)
            };
            let all = || -> tc::Result<_> {
                let row = format!(
                    "UPDATE {schema} SET name=?1,tbl_name=?1,sql=?2 WHERE type='table' AND name=?3"
                );
                let (mut steps, mut gone, mut made) = (Vec::new(), Vec::new(), Vec::new());
                let behind = behind.iter().map(|of| (of.as_str(), 2));
                for (of, at) in std::iter::once(("", 3)).chain(behind) {
                    let (from, to) = (format!("{old}{of}"), format!("{new}{of}"));
                    if crate::dialect::find(conn, Some(&database), &to).is_some() {
                        return Err(LimboError::SqlError("SQL logic error".to_string()));
                    }
                    let sql = renamed(&from, &to, at)?;
                    steps.push((row.clone(), vec![text(&to), text(&sql), text(&from)]));
                    if of == "_segdir" {
                        // Its PRIMARY KEY has an index, which has the name of the table.
                        let of_key = |name: &str| text(&format!("sqlite_autoindex_{name}_1"));
                        let row = format!(
                            "UPDATE {schema} SET name=?1,tbl_name=?2 WHERE type='index' AND name=?3"
                        );
                        steps.push((row, vec![of_key(&to), text(&to), of_key(&from)]));
                    }
                    gone.push(from);
                    made.push(to);
                }
                // A trigger in `temp` finds the table as a statement does.
                let temp = conn.has_temp_database() && !database.eq_ignore_ascii_case("temp");
                let temp = temp.then_some("temp");
                let is_found = named(conn, None, old).is_some_and(|(of, _)| of == database);
                for (of, bare) in [(Some(&database[..]), true), (temp, is_found)] {
                    let Some(of) = of else { continue };
                    let schema = schema_of(Some(of)).0;
                    let of = Renamed {
                        database: &database,
                        old,
                        new,
                        bare,
                    };
                    let all = format!("SELECT type, name, sql FROM {schema} WHERE type<>'table'");
                    for row in crate::pragmas::query(conn, &all)? {
                        let [kind, name, Value::Text(sql)] = &row[..] else {
                            continue;
                        };
                        if let Some(sql) = of.text(sql.as_str()) {
                            let sql = text(&sql);
                            let row =
                                format!("UPDATE {schema} SET sql=?1 WHERE type=?2 AND name=?3");
                            steps.push((row, vec![sql, kind.clone(), name.clone()]));
                        }
                    }
                }
                steps.push(refresh(&prefix, &gone, &made));
                Ok(steps)
            };
            all()
        }
        _ => Ok(Vec::new()),
    }
}

/// `name USING module(..)` of a CREATE VIRTUAL TABLE, as it is written.
fn definition(sql: &[u8]) -> Option<&[u8]> {
    let all = tokens(sql);
    let using = all.iter().position(|t| t.is(sql, "using"))?;
    let name = all.get(using.checked_sub(1)?)?;
    // (A module without arguments has no brackets.)
    let end = all.iter().rfind(|t| !t.is(sql, ";"))?.end;
    sql.get(name.start..end)
}

/// Whether there is something to do for a statement on a table of ours in
/// `database`, and why it can't be done, as far as the schema that is known
/// says that: no file is read, and none has to be locked.
pub(crate) fn has_steps(
    conn: &Arc<Connection>,
    stmt: &Stmt,
    sql: &[u8],
    database: &str,
) -> tc::Result<bool> {
    let find = |name: &str| crate::dialect::find(conn, Some(database), name).is_some();
    match stmt {
        Stmt::CreateVirtualTable(t) if !find(t.tbl_name.name.as_str()) => Ok(true),
        Stmt::CreateVirtualTable(t) if t.if_not_exists => Ok(false),
        Stmt::CreateVirtualTable(_) => {
            let sql = definition(sql).unwrap_or(sql);
            let name = tokens(sql).first().map_or(sql, |t| t.bytes(sql));
            let name = String::from_utf8_lossy(name);
            error(format!("table {name} already exists"))
        }
        Stmt::AlterTable(t) => {
            let what = match &t.body {
                AlterTableBody::RenameTo(new) if find(new.as_str()) => {
                    let what = "there is already another table or index with this name";
                    format!("{what}: {}", new.as_str())
                }
                AlterTableBody::RenameTo(_) => return Ok(true),
                body => {
                    let what = match body {
                        AlterTableBody::RenameColumn { .. } => "rename columns of",
                        AlterTableBody::DropColumn(_) => "drop column from",
                        _ => return error("virtual tables may not be altered".to_string()),
                    };
                    let given = t.name.name.as_str();
                    let table = named(conn, Some(database), given).map(|(_, t)| t.name);
                    let table = table.unwrap_or_else(|| given.to_string());
                    format!("cannot {what} virtual table \"{table}\"")
                }
            };
            error(what)
        }
        _ => Ok(true),
    }
}

fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// An R*Tree table that gets another name.
struct Renamed<'a> {
    database: &'a str,
    old: &'a str,
    new: &'a str,
    /// Whether the name alone means it.
    bare: bool,
}

impl Visit for Renamed<'_> {
    fn qualified(&mut self, name: &mut QualifiedName) {
        let of = name.namespace.as_ref().map(Name::as_str);
        let is_it = of.map_or(self.bare, |d| d.eq_ignore_ascii_case(self.database));
        if is_it && name.name.as_str().eq_ignore_ascii_case(self.old) {
            name.name = Name::exact(self.new.to_string());
        }
    }

    fn expr(&mut self, e: &mut Expr) {
        if let Expr::Qualified(table, _) | Expr::DoublyQualified(_, table, _) = e {
            if self.bare && table.as_str().eq_ignore_ascii_case(self.old) {
                *table = Name::exact(self.new.to_string());
            }
        }
    }
}

impl Renamed<'_> {
    /// The text of a trigger or view after it, if that names the table. The
    /// engine does this only for tables of its own.
    fn text(&self, sql: &str) -> Option<String> {
        let mut read = crate::rewrite::parse_unnamed(sql).ok()?.0?;
        let stmt = crate::rewrite::statement(&mut read);
        let before = stmt.to_string();
        let mut names = Renamed { ..*self };
        visit(stmt, &mut names);
        if let Stmt::CreateTrigger { commands, .. } = stmt {
            for command in commands {
                // (That one is always in the table's database.)
                if let TriggerCmd::Insert { tbl_name, .. }
                | TriggerCmd::Update { tbl_name, .. }
                | TriggerCmd::Delete { tbl_name, .. } = command
                {
                    if tbl_name.as_str().eq_ignore_ascii_case(self.old) {
                        *tbl_name = Name::exact(self.new.to_string());
                    }
                }
            }
        }
        let after = stmt.to_string();
        if after == before {
            return None;
        }
        crate::texts::after_rename(sql, &after, self.old, self.new).or(Some(after))
    }
}

/// Whether a text is one the engine made of a rewritten trigger.
pub(crate) fn is_ours(sql: &str) -> bool {
    sql.contains("__ferric_rtree_")
}

/// Whether the engine's text of a trigger may be such a one, or one with the
/// table of [`stand_in`]: then it is to be read again from the file.
fn is_other(sql: &str) -> bool {
    is_ours(sql) || sql.to_ascii_lowercase().contains("_rowid")
}

/// Whether the engine has such a text.
pub(crate) fn has_other_texts(conn: &Arc<Connection>) -> bool {
    conn.list_all_databases().iter().any(|(id, _, _)| {
        conn.with_schema(*id, |s| {
            s.triggers(NamespaceId::ROOT).any(|t| is_other(&t.sql))
        })
    })
}

/// The program goes on with [`rtree::reads_triggers`].
pub(crate) fn reads_triggers(program: &mut ProgramBuilder, of: Option<usize>) {
    // (What VACUUM writes is a copy, by a connection that has no functions.)
    if !rtree::any() || dialect::current().is_some_and(|r| r.copying.get()) {
        return;
    }
    let first = program.alloc_registers(2);
    if let Some(id) = of.and_then(|id| i64::try_from(id).ok()) {
        program.emit_int(id, first);
    }
    let register = |at: usize| u32::try_from(at).unwrap_or(u32::MAX);
    program.emit_insn(Insn::Function {
        constant_mask: 0,
        start_reg: register(first),
        dest: register(first + 1),
        func: FuncCtx::new(
            dialect::own("__ferric_rtree_triggers"),
            usize::from(of.is_some()),
        ),
    });
}

/// A statement after those that wrote to the schema table themselves. It makes
/// no view: [`refreshed`] tells the engine which tables are `gone` and `made`,
/// and the engine does what it does for every statement that changes a schema.
/// (To read all of it again isn't possible in a transaction.)
pub(crate) fn refresh(prefix: &str, gone: &[String], made: &[String]) -> Step {
    let gone = gone.iter().map(|name| literal(&format!("-{name}")));
    let made = made.iter().map(|name| literal(&format!("+{name}")));
    let names = gone.chain(made).chain(["NULL".to_string()]);
    let names = names.collect::<Vec<_>>().join(",");
    let view = quoted(REFRESH);
    (
        format!("CREATE VIEW {prefix}{view} AS SELECT {names}"),
        Vec::new(),
    )
}

/// The name of the view of [`refresh`].
pub(crate) const REFRESH: &str = "\u{1}refresh";

/// What the engine runs for [`refresh`]. It reads the triggers again that name
/// one of the tables, or have a text that isn't the user's; after a new name the
/// views too.
pub(crate) fn refreshed(program: &mut ProgramBuilder, ctx: &CmdContext<'_>, names: &Select) {
    let OneSelect::Select { columns, .. } = &names.body.select else {
        return;
    };
    let (mut gone, mut made) = (Vec::new(), Vec::new());
    for column in columns {
        let ResultColumn::Expr(e, _) = column else {
            continue;
        };
        let Expr::Literal(Literal::String(text)) = &**e else {
            continue;
        };
        let text = text
            .trim_matches('\'')
            .replace("''", "'")
            .to_ascii_lowercase();
        match text.split_at_checked(1) {
            Some(("-", name)) => gone.push(name.to_string()),
            Some(("+", name)) => made.push(name.to_string()),
            _ => {}
        }
    }
    let (conn, own, namespace) = (ctx.connection, ctx.database_id, NamespaceId::ROOT);
    let names_one = |sql: &str| {
        let sql = sql.to_ascii_lowercase();
        gone.iter()
            .chain(&made)
            .any(|name| sql.contains(name.as_str()))
            || is_other(&sql)
    };
    // The engine fires the last one of a table first, so all of that table are
    // read, in the order they have.
    let triggers_of = |id| {
        conn.with_schema(id, |schema| {
            let found = schema.triggers(namespace).filter(|t| names_one(&t.sql));
            let tables: BTreeSet<_> = found.map(|t| t.table_name.to_ascii_lowercase()).collect();
            let of = |table: &String| {
                let all = schema.get_triggers_for_table(namespace, table);
                let all = all.map(|t| (t.name.clone(), t.target_database_id));
                let mut all: Vec<_> = all.collect();
                all.reverse();
                all
            };
            tables.iter().flat_map(of).collect::<Vec<_>>()
        })
    };
    let views: Vec<String> = if gone.is_empty() || made.is_empty() {
        Vec::new()
    } else {
        conn.with_schema(own, |schema| {
            let all = schema.views(namespace);
            let all = all.filter(|(_, view)| names_one(&view.sql));
            all.map(|(name, _)| name.to_string()).collect()
        })
    };
    for table_name in gone.iter().cloned() {
        program.emit_insn(Insn::DropTable {
            db: own,
            namespace,
            _p2: 0,
            _p3: 0,
            table_name,
        });
    }
    let read = |program: &mut ProgramBuilder, db, kind, names: &[String], of| {
        if names.is_empty() {
            return;
        }
        let names: Vec<_> = names
            .iter()
            .map(|n| format!("lower({})", literal(n)))
            .collect();
        let names = names.join(",");
        program.emit_insn(Insn::ParseSchema {
            db,
            where_clause: Some(format!("type='{kind}' AND lower(name) IN ({names})")),
            trigger_target_database_id: of,
        });
    };
    read(program, own, "table", &made, None);
    // (The index of a PRIMARY KEY has the name of its table, and only `v_segdir` of FTS3 and 4 has one.)
    let of_key = |name: &String| format!("sqlite_autoindex_{name}_1");
    let keys = made.iter().filter(|name| name.ends_with("_segdir"));
    let keys: Vec<String> = keys.map(of_key).collect();
    read(program, own, "index", &keys, None);
    for view_name in &views {
        program.emit_insn(Insn::DropView {
            db: own,
            namespace,
            view_name: view_name.clone(),
        });
    }
    read(program, own, "view", &views, None);
    for (id, _, _) in conn.list_all_databases() {
        if id != own && id != tc::TEMP_DB_ID {
            continue;
        }
        let triggers = triggers_of(id);
        if triggers.is_empty() {
            continue;
        }
        for (trigger_name, _) in &triggers {
            program.emit_insn(Insn::DropTrigger {
                db: id,
                namespace,
                trigger_name: trigger_name.clone(),
            });
        }
        reads_triggers(program, Some(id));
        for (name, of) in triggers {
            read(program, id, "trigger", &[name], of);
        }
    }
}
