// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a statement asks of `SQLite3::setAuthorizer()`: every table, column
//! and function it uses, also those in views, triggers and subqueries.
//!
//! The engine has no authorizer. [`check`] walks the tree of a statement
//! before the engine gets it, and asks as `sqlite3AuthCheck()` and
//! `sqlite3AuthRead()` do. For `SQLITE_IGNORE` it changes the tree: a column
//! or function becomes NULL. Where that can't be done exactly, the statement
//! is refused.

use crate::coding::{self, Arm, Call, Coded, Join, Place, Table};
use crate::dialect::{find, Object, Rules};
use crate::ffi::{SQLITE_DENY, SQLITE_IGNORE};
use crate::views;
use std::sync::Arc;
use turso_core as tc;
use turso_core::ast::{
    As, CompoundOperator, CreateTableBody, Expr, FrameBound, FromClause, InsertBody,
    JoinConstraint, JoinOperator, JoinType, LikeOperator, Literal, Materialized, Name, OneSelect,
    Operator, QualifiedName, ResultColumn, Select, SelectDistinctness, SelectTable, Set,
    SortedColumn, Stmt, TriggerCmd, TriggerEvent, Upsert, UpsertDo, With,
};
use turso_core::schema::Trigger;
use turso_core::{walk_expr, walk_expr_mut, NamespaceId, WalkControl};

const SQLITE_ERROR: i32 = 1;
const SQLITE_AUTH: i32 = 23;
const DELETE: i32 = 9;
const INSERT: i32 = 18;
const READ: i32 = 20;
const SELECT: i32 = 21;
const UPDATE: i32 = 23;
const FUNCTION: i32 = 31;
const RECURSIVE: i32 = 33;

/// Why a statement doesn't run as it is.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// It does nothing at all.
    Nothing,
    /// The result code and message preparing it gives.
    Refused(i32, String),
}

type Done<T = ()> = Result<T, Stop>;

/// The authorizer: an action and its four arguments.
pub(crate) type Ask<'a> = &'a mut dyn FnMut(i32, [Option<&str>; 4]) -> i32;

fn refused() -> Stop {
    Stop::Refused(SQLITE_AUTH, "not authorized".to_string())
}

/// A table, view or query of a FROM clause.
#[derive(Default)]
struct Source {
    /// The name its columns are qualified with.
    name: String,
    /// The database and the table; none for a query.
    place: Option<(String, String)>,
    /// The columns, and whether they are hidden; none if they aren't known.
    columns: Option<Vec<(String, bool)>>,
    /// What the rowid is reported as.
    rowid: Option<String>,
    /// `NEW`, `OLD` and `excluded`: not meant by a name alone.
    only_qualified: bool,
    /// The affinities of the columns, if they are known.
    affinities: Vec<String>,
}

/// A source a `*` stands for: its number, its name, its place and its columns.
type Meant = (usize, String, Option<(String, String)>, Vec<String>);

/// The names an expression can use.
#[derive(Default)]
struct Scope {
    sources: Vec<Source>,
    /// The names given to result columns.
    aliases: Vec<String>,
    /// Whether columns are joined by `USING` or `NATURAL`.
    merged: bool,
    /// What is being read, and what has read which column of which source.
    place: Place,
    reads: Vec<(Place, usize, usize)>,
    /// The sources as `SQLite` codes them.
    tables: Vec<Table>,
    groups: usize,
}

/// A query of `WITH`.
struct Cte {
    name: String,
    /// The names it gives its columns.
    given: Option<Vec<String>>,
    select: Select,
    number: usize,
    is_materialized: bool,
    /// Whether it is being read: what has its name in there is its own rows.
    is_open: bool,
}

struct Walk<'a> {
    conn: &'a Arc<tc::Connection>,
    rules: &'a Rules,
    ask: Ask<'a>,
    /// The view or trigger being read.
    within: Option<String>,
    /// How many searches the full-text tables in FROM stand for: they are part of the condition.
    searches: usize,
    ctes: Vec<Cte>,
    /// How often each query of `WITH` is read, by its number.
    uses: Vec<usize>,
    /// The queries whose names were looked up, which are to be coded.
    coded: Vec<Coded>,
    scopes: Vec<Scope>,
    /// The triggers being read.
    running: Vec<String>,
    /// 0 in the outermost statement.
    depth: usize,
    /// The tree is one the engine reads for itself.
    fixed: bool,
    changed: bool,
}

/// Asks about everything `stmt` does; whether the tree had to change.
pub(crate) fn check(
    stmt: &mut Stmt,
    conn: &Arc<tc::Connection>,
    rules: &Rules,
    ask: Ask<'_>,
) -> Done<bool> {
    let mut walk = Walk {
        conn,
        rules,
        ask,
        within: None,
        searches: 0,
        ctes: Vec::new(),
        uses: Vec::new(),
        coded: Vec::new(),
        scopes: Vec::new(),
        running: Vec::new(),
        depth: 0,
        fixed: false,
        changed: false,
    };
    match stmt {
        Stmt::Select(select) => {
            walk.whole(select)?;
        }
        Stmt::Insert {
            with,
            tbl_name,
            body,
            returning,
            ..
        } => {
            walk.with(with);
            let rows = match body {
                InsertBody::Select(select, upsert) => Some((select, upsert)),
                InsertBody::DefaultValues => None,
            };
            let database = tbl_name.namespace.as_ref().map(Name::as_str);
            walk.insert(database, tbl_name.name.as_str(), rows, returning)?;
        }
        Stmt::Update(u) => {
            walk.with(&mut u.with);
            let name = &u.tbl_name;
            let target = Target {
                database: name.namespace.as_ref().map(Name::as_str),
                table: name.name.as_str(),
                alias: name.alias.as_ref().map(Name::as_str),
            };
            walk.update(
                &target,
                &mut u.sets,
                u.from.as_mut(),
                u.where_clause.as_deref_mut(),
                &mut u.returning,
            )?;
        }
        Stmt::Delete {
            with,
            tbl_name,
            where_clause,
            returning,
            ..
        } => {
            walk.with(with);
            let target = Target {
                database: tbl_name.namespace.as_ref().map(Name::as_str),
                table: tbl_name.name.as_str(),
                alias: tbl_name.alias.as_ref().map(Name::as_str),
            };
            walk.delete(&target, where_clause.as_deref_mut(), returning)?;
        }
        Stmt::CreateTable {
            body: CreateTableBody::AsSelect(select),
            ..
        } => {
            walk.fixed = true;
            walk.depth = 1;
            walk.whole(select)?;
        }
        _ => {}
    }
    walk.code()?;
    Ok(walk.changed)
}

/// The table an `UPDATE` or `DELETE` names.
struct Target<'a> {
    database: Option<&'a str>,
    table: &'a str,
    alias: Option<&'a str>,
}

/// What fires a trigger.
enum Event<'a> {
    Delete,
    Insert,
    Update(&'a [String]),
}

fn has_parameter(e: &Expr) -> bool {
    let mut found = false;
    let _ = walk_expr(e, &mut |e: &Expr| {
        // A query may have one: that isn't looked into.
        found |= matches!(
            e,
            Expr::Parameter(_) | Expr::Subquery(_) | Expr::Exists(_) | Expr::InSelect { .. }
        );
        Ok(WalkControl::Continue)
    });
    found
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn name_of(name: &As) -> &str {
    match name {
        As::As(n) | As::Elided(n) | As::ImplicitColumnName(n) | As::ReplacedColumnName(n) => {
            n.as_str()
        }
    }
}

/// The names of the columns a query gives, if they are certain.
fn names_of(columns: &[ResultColumn], scope: &Scope) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for c in columns {
        let only = match c {
            ResultColumn::Expr(e, name) => {
                names.push(match (&**e, name) {
                    (_, Some(As::As(n) | As::Elided(n))) => n.as_str().to_string(),
                    (Expr::Id(n) | Expr::Qualified(_, n) | Expr::DoublyQualified(_, _, n), _) => {
                        n.as_str().to_string()
                    }
                    (_, Some(name)) => name_of(name).to_string(),
                    (_, None) => return None,
                });
                continue;
            }
            ResultColumn::Star => None,
            ResultColumn::TableStar(n) => Some(n.as_str()),
        };
        if scope.merged {
            return None;
        }
        for s in &scope.sources {
            if only.is_none_or(|n| same(n, &s.name)) {
                let all = s.columns.as_ref()?.iter();
                names.extend(all.filter(|(_, hidden)| !hidden).map(|(n, _)| n.clone()));
            }
        }
    }
    Some(names)
}

impl Walk<'_> {
    fn answer(&mut self, code: i32, args: [Option<&str>; 3]) -> i32 {
        let [a, b, database] = args;
        (self.ask)(code, [a, b, database, self.within.as_deref()])
    }

    /// `sqlite3AuthCheck()`: whether the answer is `SQLITE_IGNORE`.
    fn ask(&mut self, code: i32, args: [Option<&str>; 3], denied: &str) -> Done<bool> {
        match self.answer(code, args) {
            0 => Ok(false),
            SQLITE_IGNORE => Ok(true),
            SQLITE_DENY if code == FUNCTION => Err(Stop::Refused(SQLITE_ERROR, denied.to_string())),
            SQLITE_DENY => Err(Stop::Refused(SQLITE_AUTH, denied.to_string())),
            _ => Err(Stop::Refused(
                SQLITE_ERROR,
                "authorizer malfunction".to_string(),
            )),
        }
    }

    /// `sqlite3AuthReadCol()`.
    fn read(&mut self, database: &str, table: &str, column: &str) -> Done<bool> {
        let attached = !same(database, "main")
            || self
                .conn
                .list_all_databases()
                .iter()
                .any(|(id, _, _)| *id > 1);
        let shown = self.rules.given_names(database);
        let denied = if attached {
            format!("access to {shown}.{table}.{column} is prohibited")
        } else {
            format!("access to {table}.{column} is prohibited")
        };
        self.ask(READ, [Some(table), Some(column), Some(&shown)], &denied)
    }

    /// What `SQLITE_IGNORE` for a whole statement comes to.
    fn nothing(&self) -> Stop {
        if self.depth == 0 {
            Stop::Nothing
        } else {
            refused()
        }
    }

    /// Makes `e` NULL.
    fn hide(&mut self, e: &mut Expr) -> Done {
        if self.fixed || has_parameter(e) {
            return Err(refused());
        }
        *e = Expr::Literal(Literal::Null);
        self.changed = true;
        Ok(())
    }

    fn find(&self, database: Option<&str>, name: &str) -> Option<Object> {
        find(self.conn, database, name)
    }

    /// Asks about the column a name stands for; whether it must be hidden.
    fn column(&mut self, database: Option<&str>, table: Option<&str>, name: &str) -> Done<bool> {
        let rowid = ["rowid", "_rowid_", "oid"].iter().any(|r| same(r, name));
        let mut certain = true;
        for at in (0..self.scopes.len()).rev() {
            let scope = &mut self.scopes[at];
            let mut found: Vec<(usize, String)> = Vec::new();
            let mut rowids: Vec<(usize, String)> = Vec::new();
            for (i, s) in scope.sources.iter().enumerate() {
                let meant = match table {
                    Some(t) => same(t, &s.name),
                    None => !s.only_qualified,
                };
                let elsewhere = match (database, &s.place) {
                    (Some(d), Some((own, _))) => !same(d, own),
                    _ => false,
                };
                if !meant || elsewhere {
                    continue;
                }
                match &s.columns {
                    None => certain = false,
                    Some(columns) => {
                        if let Some((c, _)) = columns.iter().find(|(c, _)| same(c, name)) {
                            found.push((i, c.clone()));
                        } else if let (true, Some(r)) = (rowid, &s.rowid) {
                            rowids.push((i, r.clone()));
                        }
                    }
                }
            }
            if found.is_empty() {
                found = rowids;
            }
            if found.is_empty() {
                if table.is_none() && scope.aliases.iter().any(|a| same(a, name)) {
                    return Ok(false);
                }
                continue;
            }
            let certain = certain && found.len() == 1;
            let mut hidden = false;
            for (i, column) in found {
                let scope = &mut self.scopes[at];
                scope.note(i, &column);
                let source = &scope.sources[i];
                if let Some((database, table)) = source.place.clone() {
                    hidden |= self.read(&database, &table, &column)?;
                }
            }
            if hidden && !certain {
                return Err(refused());
            }
            return Ok(hidden);
        }
        Ok(false)
    }

    fn expr(&mut self, e: &mut Expr) -> Done {
        let mut stopped = None;
        let _ = walk_expr_mut(e, &mut |e: &mut Expr| {
            if stopped.is_none() {
                match self.part(e) {
                    Ok(true) => return Ok(WalkControl::Continue),
                    Ok(false) => {}
                    Err(stop) => stopped = Some(stop),
                }
            }
            Ok(WalkControl::SkipChildren)
        });
        stopped.map_or(Ok(()), Err)
    }

    fn optional(&mut self, e: Option<&mut Expr>) -> Done {
        e.map_or(Ok(()), |e| self.expr(e))
    }

    /// Asks about `e` itself; whether to go on with its parts.
    fn part(&mut self, e: &mut Expr) -> Done<bool> {
        let hidden = match e {
            Expr::Id(n) | Expr::Name(n) => {
                let n = n.as_str().to_string();
                self.column(None, None, &n)?
            }
            Expr::Qualified(t, c) => {
                let (t, c) = (t.as_str().to_string(), c.as_str().to_string());
                self.column(None, Some(&t), &c)?
            }
            Expr::DoublyQualified(d, t, c) => {
                let d = d.as_str().to_string();
                let (t, c) = (t.as_str().to_string(), c.as_str().to_string());
                self.column(Some(&d), Some(&t), &c)?
            }
            Expr::Exists(s) | Expr::Subquery(s) | Expr::InSelect { rhs: s, .. } => {
                self.nested(s)?;
                self.searches()?;
                false
            }
            Expr::InTable { rhs, .. } => {
                let database = rhs.namespace.as_ref().map(Name::as_str);
                if let Some(o) = self.find(database, rhs.name.as_str()) {
                    for (c, _) in o.columns.iter().filter(|(_, hidden)| !hidden) {
                        if self.read(&o.database, &o.name, c)? {
                            return Err(refused());
                        }
                    }
                }
                false
            }
            // The searches of a call are those of the table, which the statement asks for there.
            Expr::FunctionCall { name, args, .. }
                if name.as_str() == crate::fts::search::AUXILIARY && args.len() > 4 =>
            {
                if let Some(name) = function(e).filter(|name| name != "rank") {
                    let denied = format!("not authorized to use function: {name}");
                    if self.ask(FUNCTION, [None, Some(&name), None], &denied)? {
                        self.hide(e)?;
                        return Ok(false);
                    }
                }
                if let Expr::FunctionCall { args, .. } = e {
                    for arg in &mut args[3..] {
                        self.expr(arg)?;
                    }
                }
                return Ok(false);
            }
            _ => match function(e) {
                Some(name) => {
                    let denied = format!("not authorized to use function: {name}");
                    self.ask(FUNCTION, [None, Some(&name), None], &denied)?
                }
                None => false,
            },
        };
        if hidden {
            self.hide(e)?;
        }
        Ok(!hidden)
    }

    /// Asks about the names in a query that is part of another. What is asked
    /// when it is coded comes later.
    fn nested(&mut self, s: &mut Select) -> Done<Option<Vec<String>>> {
        self.depth += 1;
        let (names, coded) = self.select(s)?;
        self.depth -= 1;
        self.coded.push(coded);
        Ok(names)
    }

    /// Asks about a query that is a statement, or the source of an `INSERT`.
    fn whole(&mut self, s: &mut Select) -> Done {
        if self.ask(SELECT, [None; 3], "not authorized")? {
            return Err(self.nothing());
        }
        self.depth += 1;
        let (_, coded) = self.select(s)?;
        let done = self.calls(coding::calls(coded, self.within.clone()));
        self.depth -= 1;
        done
    }

    /// Asks about the queries that are coded now.
    fn code(&mut self) -> Done {
        for query in std::mem::take(&mut self.coded) {
            self.calls(vec![Call::Select(self.within.clone())])?;
            self.calls(coding::calls(query, self.within.clone()))?;
        }
        Ok(())
    }

    fn calls(&mut self, calls: Vec<Call>) -> Done {
        let own = self.within.clone();
        for call in calls {
            let is_ignored = match call {
                Call::Select(within) => {
                    self.within = within;
                    self.ask(SELECT, [None; 3], "not authorized")?
                }
                Call::Recursive(within) => {
                    self.within = within;
                    self.ask(RECURSIVE, [None; 3], "not authorized")?
                }
                Call::Unread(table, database, within) => {
                    self.within = within;
                    let args = [Some(&*table), Some(""), database.as_deref()];
                    self.ask(READ, args, "not authorized")?;
                    false
                }
            };
            if is_ignored {
                return Err(refused());
            }
        }
        self.within = own;
        Ok(())
    }

    fn with(&mut self, with: &mut Option<With>) {
        let Some(with) = with else {
            return;
        };
        for cte in &with.ctes {
            let given = cte.columns.iter();
            let given: Vec<String> = given.map(|c| c.col_name.as_str().to_string()).collect();
            self.ctes.push(Cte {
                name: cte.tbl_name.as_str().to_string(),
                given: (!given.is_empty()).then_some(given),
                select: cte.select.clone(),
                number: self.uses.len(),
                is_materialized: cte.materialized == Materialized::Yes,
                is_open: false,
            });
            self.uses.push(0);
        }
    }

    /// Asks about the names in a query; the names of its columns if they are certain.
    fn select(&mut self, s: &mut Select) -> Done<(Option<Vec<String>>, Coded)> {
        let known = self.ctes.len();
        self.with(&mut s.with);
        let others = std::mem::take(&mut self.coded);
        let compound = !s.body.compounds.is_empty();
        if let Some(limit) = &mut s.limit {
            self.expr(&mut limit.expr)?;
            self.optional(limit.offset.as_deref_mut())?;
        }
        let in_limit = std::mem::take(&mut self.coded);
        // (The last part of a compound query is the first.)
        let mut arms = Vec::new();
        for c in s.body.compounds.iter_mut().rev() {
            arms.push(self.one(&mut c.select, None)?.1);
        }
        let order = (!compound).then_some(&mut s.order_by);
        let (names, first) = self.one(&mut s.body.select, order)?;
        arms.push(first);
        arms.reverse();
        if let Some(last) = arms.last_mut() {
            last.has_order = !s.order_by.is_empty();
            last.has_limit = s.limit.is_some();
            last.has_offset = s.limit.as_ref().is_some_and(|limit| limit.offset.is_some());
            last.in_condition.splice(0..0, in_limit);
        }
        self.coded = others;
        self.ctes.truncate(known);
        let mut operators = s.body.compounds.iter().map(|c| c.operator);
        let coded = Coded {
            arms,
            is_union_all: operators.all(|operator| operator == CompoundOperator::UnionAll),
            is_recursive: false,
        };
        Ok((names, coded))
    }

    fn one(
        &mut self,
        s: &mut OneSelect,
        order: Option<&mut Vec<SortedColumn>>,
    ) -> Done<(Option<Vec<String>>, Arm)> {
        let (distinctness, columns, from, where_clause, group_by, windows) = match s {
            OneSelect::Values(rows) => {
                for e in rows.iter_mut().flatten() {
                    self.expr(e)?;
                }
                let count = rows.first().map_or(0, Vec::len);
                let names = (1..=count).map(|i| format!("column{i}")).collect();
                let arm = Arm {
                    in_rest: std::mem::take(&mut self.coded),
                    ..Arm::default()
                };
                return Ok((Some(names), arm));
            }
            OneSelect::Select {
                distinctness,
                columns,
                from,
                where_clause,
                group_by,
                window_clause,
            } => (
                distinctness,
                columns,
                from,
                where_clause,
                group_by,
                window_clause,
            ),
        };
        self.depth += 1;
        let mut scope = Scope::default();
        if let Some(from) = from {
            self.sources(from, &mut scope)?;
        }
        let names = names_of(columns, &scope);
        scope.aliases = columns
            .iter()
            .filter_map(|c| match c {
                ResultColumn::Expr(_, Some(As::As(n) | As::Elided(n))) => {
                    Some(n.as_str().to_string())
                }
                _ => None,
            })
            .collect();
        let mut arm = Arm {
            affinities: affinities_of(columns, &scope),
            is_distinct: distinctness.is_some(),
            has_condition: where_clause.is_some() || from.as_ref().is_some_and(has_on),
            is_complex: columns.iter().any(|c| match c {
                ResultColumn::Expr(e, _) => is_complex(e),
                ResultColumn::Star | ResultColumn::TableStar(_) => false,
            }),
            is_aggregate: group_by.is_some(),
            ..Arm::default()
        };
        let terms = order.iter().flat_map(|all| all.iter());
        arm.sorts_by_columns = terms
            .clone()
            .all(|t| is_column(&t.expr, columns, &scope.aliases));
        let values = columns.iter().filter_map(|c| match c {
            ResultColumn::Expr(e, _) => Some(&**e),
            ResultColumn::Star | ResultColumn::TableStar(_) => None,
        });
        let having = group_by.iter().filter_map(|group| group.having.as_deref());
        for e in values.chain(having).chain(terms.map(|t| &*t.expr)) {
            arm.is_aggregate |= crate::joins::aggregates(self.rules, e);
            arm.needs_order |= needs_order(self.rules, e);
            arm.has_window |= has_window(e);
        }
        arm.only_counts = matches!(&columns[..],
            [ResultColumn::Expr(e, _)] if matches!(&**e, Expr::FunctionCallStar { name, .. }
                if same(name.as_str(), "count")))
            && where_clause.is_none()
            && group_by.is_none()
            && order.as_ref().is_none_or(|order| order.is_empty())
            && !arm.has_window;
        arm.limited = limited(where_clause.as_deref(), from.as_ref(), &scope);
        self.scopes.push(scope);
        if let Some(SelectDistinctness::DistinctOn(list)) = distinctness {
            for e in list {
                self.expr(e)?;
            }
        }
        self.columns(columns)?;
        if let Some(group) = group_by {
            self.optional(group.having.as_deref_mut())?;
        }
        arm.in_rest = std::mem::take(&mut self.coded);
        self.optional(where_clause.as_deref_mut())?;
        self.searches()?;
        if let Some(from) = from {
            self.joined(from)?;
        }
        arm.in_condition = std::mem::take(&mut self.coded);
        for t in order.into_iter().flatten() {
            let alias = match &*t.expr {
                Expr::Id(n) => self
                    .scopes
                    .last()
                    .is_some_and(|s| s.aliases.iter().any(|a| same(a, n.as_str()))),
                _ => false,
            };
            if !alias {
                self.expr(&mut t.expr)?;
            }
        }
        if let Some(group) = group_by {
            for e in &mut group.exprs {
                self.expr(e)?;
            }
        }
        for w in windows {
            for e in &mut w.window.partition_by {
                self.expr(e)?;
            }
            for t in &mut w.window.order_by {
                self.expr(&mut t.expr)?;
            }
            if let Some(frame) = &mut w.window.frame_clause {
                for bound in std::iter::once(&mut frame.start).chain(&mut frame.end) {
                    if let FrameBound::Following(e) | FrameBound::Preceding(e) = bound {
                        self.expr(e)?;
                    }
                }
            }
        }
        arm.in_rest.append(&mut self.coded);
        let scope = self.scopes.pop().unwrap_or_default();
        (arm.tables, arm.reads, arm.groups) = (scope.tables, scope.reads, scope.groups);
        self.depth -= 1;
        Ok((names, arm))
    }

    /// Asks about result columns; a `*` with a hidden column is written out.
    fn columns(&mut self, columns: &mut Vec<ResultColumn>) -> Done {
        let mut out = Vec::with_capacity(columns.len());
        let mut number = 0;
        for mut c in std::mem::take(columns) {
            if let Some(scope) = self.scopes.last_mut() {
                scope.place = Place::Column(number);
            }
            let only = match &mut c {
                ResultColumn::Expr(e, _) => {
                    self.expr(e)?;
                    out.push(c);
                    number += 1;
                    continue;
                }
                ResultColumn::Star => None,
                ResultColumn::TableStar(n) => Some(n.as_str().to_string()),
            };
            let Some(scope) = self.scopes.last_mut() else {
                out.push(c);
                continue;
            };
            let mut certain = !scope.merged && !self.fixed;
            let mut meant: Vec<Meant> = Vec::new();
            for (i, s) in scope.sources.iter().enumerate() {
                if s.only_qualified || only.as_ref().is_some_and(|n| !same(n, &s.name)) {
                    continue;
                }
                certain &= s.columns.is_some() && !s.name.is_empty();
                certain &= !meant.iter().any(|(_, n, ..)| same(n, &s.name));
                let shown = s.columns.iter().flatten().filter(|(_, hidden)| !hidden);
                let shown: Vec<String> = shown.map(|(n, _)| n.clone()).collect();
                meant.push((i, s.name.clone(), s.place.clone(), shown));
            }
            let mut hides = false;
            let mut written = Vec::new();
            for (i, source, place, names) in meant {
                for name in names {
                    if let Some(scope) = self.scopes.last_mut() {
                        scope.place = Place::Column(number);
                        scope.note(i, &name);
                    }
                    number += 1;
                    let hidden = match &place {
                        Some((database, table)) => self.read(database, table, &name)?,
                        None => false,
                    };
                    hides |= hidden;
                    let e = if hidden {
                        Expr::Literal(Literal::Null)
                    } else {
                        Expr::Qualified(Name::exact(source.clone()), Name::exact(name.clone()))
                    };
                    let name = Some(As::As(Name::exact(name)));
                    written.push(ResultColumn::Expr(Box::new(e), name));
                }
            }
            if !hides {
                out.push(c);
            } else if certain {
                self.changed = true;
                out.append(&mut written);
            } else {
                return Err(refused());
            }
        }
        *columns = out;
        if let Some(scope) = self.scopes.last_mut() {
            scope.place = Place::Rest;
        }
        Ok(())
    }

    fn sources(&mut self, from: &mut FromClause, scope: &mut Scope) -> Done {
        self.source(&mut from.select, scope)?;
        for join in &mut from.joins {
            let first = scope.tables.len();
            self.source(&mut join.table, scope)?;
            if let Some(table) = scope.tables.get_mut(first) {
                table.join = match join.operator {
                    JoinOperator::TypedJoin(Some(t))
                        if t.intersects(JoinType::LEFT | JoinType::RIGHT | JoinType::OUTER) =>
                    {
                        Join::Outer
                    }
                    JoinOperator::TypedJoin(Some(t)) if t.contains(JoinType::CROSS) => Join::Cross,
                    _ => Join::Inner,
                };
            }
            let natural = matches!(join.operator,
                JoinOperator::TypedJoin(Some(t)) if t.contains(JoinType::NATURAL));
            scope.merged |= natural || matches!(join.constraint, Some(JoinConstraint::Using(_)));
        }
        Ok(())
    }

    fn source(&mut self, t: &mut SelectTable, scope: &mut Scope) -> Done {
        let alias_of = |a: &Option<As>| a.as_ref().map(|a| name_of(a).to_string());
        let mut read = None;
        let mut table = Table::default();
        let source = match t {
            SelectTable::Table(q, alias, _) => {
                let called = q.name.as_str().to_string();
                let name = alias_of(alias).unwrap_or_else(|| called.clone());
                let cte = self.ctes.iter().rposition(|cte| same(&cte.name, &called));
                if let (None, Some(at)) = (&q.namespace, cte) {
                    table.name = Some(self.ctes[at].name.clone());
                    let (columns, select) = self.cte(at, &mut table)?;
                    read = select;
                    let columns: Option<Vec<_>> =
                        columns.map(|all| all.into_iter().map(|n| (n, false)).collect());
                    Source {
                        name,
                        columns,
                        affinities: affinities_in(&table),
                        ..Source::default()
                    }
                } else {
                    let object = self.find(q.namespace.as_ref().map(Name::as_str), &called);
                    table.name = Some(object.as_ref().map_or(called, |o| o.name.clone()));
                    table.database = q.namespace.as_ref().map(|n| n.as_str().to_string());
                    table.is_virtual = object
                        .as_ref()
                        .and_then(|o| o.table.as_ref())
                        .is_some_and(|t| matches!(**t, tc::schema::Table::Virtual(_)));
                    if let Some(view) = object.as_ref().and_then(|o| o.view.clone()) {
                        read = self.view(&view.name, &view.select_stmt)?;
                        if read.is_some() && !view.explicit_columns.is_empty() {
                            return Err(refused());
                        }
                        table.query = self.coded.pop();
                    }
                    let mut source = source_of(name, object);
                    if table.query.is_some() {
                        source.affinities = affinities_in(&table);
                        source.rowid = Some("ROWID".to_string());
                    }
                    source
                }
            }
            SelectTable::TableCall(q, _, alias, _) => {
                let called = q.name.as_str().to_string();
                let name = alias_of(alias).unwrap_or_else(|| called.clone());
                table.is_virtual = true;
                source_of(name, self.find(None, &called))
            }
            SelectTable::Select { select, alias, .. } => {
                let name = alias_of(alias).unwrap_or_default();
                let columns = self.nested(select)?;
                table.query = self.coded.pop();
                Source {
                    name,
                    columns: columns.map(|c| c.into_iter().map(|n| (n, false)).collect()),
                    affinities: affinities_in(&table),
                    ..Source::default()
                }
            }
            SelectTable::Sub(from, alias) => {
                if alias.is_some() {
                    return Err(refused());
                }
                scope.groups += usize::from(!from.joins.is_empty());
                return self.sources(from, scope);
            }
        };
        if let Some(select) = read {
            *t = SelectTable::Select {
                select,
                alias: Some(As::As(Name::exact(source.name.clone()))),
                lateral: false,
                set_operation_input: false,
                stands_for_table: false,
            };
            self.changed = true;
        }
        scope.sources.push(source);
        scope.tables.push(table);
        Ok(())
    }

    /// Asks about the names in the query of `WITH` at `at`, for the place where
    /// `table` is read from it: its columns, and the query if something in it
    /// has to be hidden.
    fn cte(&mut self, at: usize, table: &mut Table) -> Done<(Option<Vec<String>>, Option<Select>)> {
        let cte = &mut self.ctes[at];
        if cte.is_open {
            return Ok((cte.given.clone(), None));
        }
        cte.is_open = true;
        let (given, number) = (cte.given.clone(), cte.number);
        let mut select = cte.select.clone();
        table.shared = Some(number);
        table.is_materialized = cte.is_materialized;
        self.uses[number] += 1;
        let within = self.within.replace(cte.name.clone());
        let scopes = std::mem::take(&mut self.scopes);
        let changed = std::mem::take(&mut self.changed);
        if given.is_none() && !select.body.compounds.is_empty() {
            // (Its own rows have the names of its first part.)
            self.ctes[at].given = plain_names(&select.body.select);
        }
        let is_recursive =
            !select.body.compounds.is_empty() && reads_itself(&select, &self.ctes[at].name);
        let names = self.nested(&mut select)?;
        self.ctes[at].given.clone_from(&given);
        self.ctes[at].is_open = false;
        self.within = within;
        self.scopes = scopes;
        let hides = std::mem::replace(&mut self.changed, changed);
        if hides && (given.is_some() || is_recursive) {
            return Err(refused());
        }
        table.query = self.coded.pop();
        if let Some(query) = &mut table.query {
            query.is_recursive = is_recursive;
        }
        Ok((given.or(names), hides.then_some(select)))
    }

    /// Asks about the query of a view; the query if something in it has to
    /// be hidden.
    fn view(&mut self, name: &str, select: &Select) -> Done<Option<Select>> {
        /// Views in views: none is part of itself, but a file can say so.
        const DEEPEST: usize = 100;
        if self.depth > DEEPEST {
            return Err(refused());
        }
        let mut select = select.clone();
        let within = self.within.replace(name.to_string());
        let scopes = std::mem::take(&mut self.scopes);
        let ctes = std::mem::take(&mut self.ctes);
        let changed = std::mem::take(&mut self.changed);
        self.nested(&mut select)?;
        self.within = within;
        self.scopes = scopes;
        self.ctes = ctes;
        let hides = std::mem::replace(&mut self.changed, changed);
        Ok(hides.then_some(select))
    }

    /// The expressions of a FROM clause.
    fn joined(&mut self, from: &mut FromClause) -> Done {
        self.joined_table(&mut from.select)?;
        for join in &mut from.joins {
            self.joined_table(&mut join.table)?;
            match &mut join.constraint {
                Some(JoinConstraint::On(e)) => self.expr(e)?,
                Some(JoinConstraint::Using(names)) => {
                    for n in names {
                        if self.column(None, None, n.as_str())? {
                            return Err(refused());
                        }
                    }
                }
                None => {}
            }
            let natural = matches!(join.operator,
                JoinOperator::TypedJoin(Some(t)) if t.contains(JoinType::NATURAL));
            if natural {
                let mut seen: Vec<String> = Vec::new();
                let mut both: Vec<String> = Vec::new();
                for s in self.scopes.last().into_iter().flat_map(|s| &s.sources) {
                    for (c, _) in s.columns.iter().flatten() {
                        if seen.iter().any(|n| same(n, c)) {
                            both.push(c.clone());
                        }
                        seen.push(c.clone());
                    }
                }
                for c in both {
                    if self.column(None, None, &c)? {
                        return Err(refused());
                    }
                }
            }
        }
        Ok(())
    }

    /// Asks about the searches that weren't asked about.
    fn searches(&mut self) -> Done {
        for _ in 0..std::mem::take(&mut self.searches) {
            let denied = "not authorized to use function: match";
            if self.ask(FUNCTION, [None, Some("match"), None], denied)? {
                return Err(self.nothing());
            }
        }
        Ok(())
    }

    fn joined_table(&mut self, t: &mut SelectTable) -> Done {
        match t {
            SelectTable::TableCall(table, args, _, _) => {
                let is_search = table.name.as_str() == crate::fts::search::ROWS;
                for e in args {
                    if let (true, Expr::FunctionCall { args, .. }) = (is_search, &mut **e) {
                        // (After two others each search has two arguments.)
                        let language = crate::fts::search::IN_LANGUAGE.to_string();
                        let all = args.iter().skip(2).step_by(2);
                        self.searches += all.filter(|of| of.to_string() != language).count();
                        for arg in args {
                            self.expr(arg)?;
                        }
                        continue;
                    }
                    self.expr(e)?;
                }
                Ok(())
            }
            SelectTable::Sub(from, _) => self.joined(from),
            SelectTable::Table(..) | SelectTable::Select { .. } => Ok(()),
        }
    }

    fn insert(
        &mut self,
        database: Option<&str>,
        table: &str,
        rows: Option<(&mut Select, &mut Option<Box<Upsert>>)>,
        returning: &mut Vec<ResultColumn>,
    ) -> Done {
        let object = self.find(database, table);
        let (name, place) = self.place(object.as_ref(), database, table);
        if self.ask(INSERT, [Some(&name), None, Some(&place)], "not authorized")? {
            return Err(self.nothing());
        }
        if let Some((select, upsert)) = rows {
            if matches!(&select.body.select, OneSelect::Values(rows) if rows.len() == 1) {
                // (One row is no query.)
                self.depth += 1;
                let (_, coded) = self.select(select)?;
                self.depth -= 1;
                let arms = coded.arms.into_iter();
                self.coded.extend(arms.flat_map(|arm| arm.in_rest));
            } else {
                self.whole(select)?;
            }
            if let Some(object) = &object {
                self.upsert(object, upsert.as_deref_mut())?;
            }
        }
        self.code()?;
        if let Some(object) = &object {
            self.keys(object, None)?;
            self.triggers(object, &Event::Insert)?;
        }
        self.returning(table, object, returning)?;
        self.code()
    }

    fn upsert(&mut self, object: &Object, mut upsert: Option<&mut Upsert>) -> Done {
        while let Some(u) = upsert {
            let mut excluded = source_of("excluded".to_string(), Some(object.clone()));
            excluded.place = None;
            excluded.only_qualified = true;
            let target = source_of(object.name.clone(), Some(object.clone()));
            self.scopes.push(Scope {
                sources: vec![target, excluded],
                ..Scope::default()
            });
            if let Some(index) = &mut u.index {
                self.optional(index.where_clause.as_deref_mut())?;
            }
            if let UpsertDo::Set { sets, where_clause } = &mut u.do_clause {
                let changed = self.sets(object, sets)?;
                self.optional(where_clause.as_deref_mut())?;
                self.keys(object, Some(&changed))?;
                self.triggers(object, &Event::Update(&changed))?;
            }
            self.scopes.pop();
            upsert = u.next.as_deref_mut();
        }
        Ok(())
    }

    /// The name a table has, and its database, for the authorizer.
    fn place(
        &self,
        object: Option<&Object>,
        database: Option<&str>,
        table: &str,
    ) -> (String, String) {
        match object {
            Some(o) => (o.name.clone(), self.rules.given_names(&o.database)),
            None => (
                table.to_string(),
                self.rules.given_names(database.unwrap_or("main")),
            ),
        }
    }

    /// Asks about assignments; the names of the columns.
    fn sets(&mut self, object: &Object, sets: &mut [Set]) -> Done<Vec<String>> {
        let place = self.rules.given_names(&object.database);
        let mut changed = Vec::new();
        for set in sets {
            self.expr(&mut set.expr)?;
            let mut hidden = false;
            for c in &set.col_names {
                let own = object.columns.iter().find(|(n, _)| same(n, c.as_str()));
                let name = match (own, &object.rowid) {
                    (Some((n, _)), _) | (None, Some(n)) => n.clone(),
                    (None, None) => c.as_str().to_string(),
                };
                let args = [
                    Some(object.name.as_str()),
                    Some(name.as_str()),
                    Some(&*place),
                ];
                let ignored = self.ask(UPDATE, args, "not authorized")?;
                // `sqlite3Update()` has taken note of a new rowid by then.
                hidden |= ignored && object.rowid.as_ref() != Some(&name);
                changed.push(name);
            }
            if hidden {
                // The column keeps its value.
                let [column] = &set.col_names[..] else {
                    return Err(refused());
                };
                if self.fixed || has_parameter(&set.expr) {
                    return Err(refused());
                }
                *set.expr = Expr::Id(column.clone());
                self.changed = true;
            }
        }
        Ok(changed)
    }

    fn update(
        &mut self,
        target: &Target<'_>,
        sets: &mut [Set],
        from: Option<&mut FromClause>,
        condition: Option<&mut Expr>,
        returning: &mut Vec<ResultColumn>,
    ) -> Done {
        // Without the table the engine reports the error.
        let Some(object) = self.find(target.database, target.table) else {
            return Ok(());
        };
        let name = target.alias.unwrap_or(target.table);
        let mut scope = Scope::default();
        scope
            .sources
            .push(source_of(name.to_string(), Some(object.clone())));
        let mut from = from;
        self.depth += 1;
        if let Some(from) = from.as_deref_mut() {
            self.sources(from, &mut scope)?;
        }
        self.scopes.push(scope);
        let changed = self.sets(&object, sets)?;
        let mut in_sets = std::mem::take(&mut self.coded);
        let within = self.whole_view(&object)?;
        self.optional(condition)?;
        if let Some(from) = from {
            self.joined(from)?;
        }
        self.scopes.pop();
        self.coded.append(&mut in_sets);
        self.code()?;
        self.keys(&object, Some(&changed))?;
        self.triggers(&object, &Event::Update(&changed))?;
        self.returning(name, Some(object), returning)?;
        self.code()?;
        self.within = within;
        self.depth -= 1;
        Ok(())
    }

    fn delete(
        &mut self,
        target: &Target<'_>,
        condition: Option<&mut Expr>,
        returning: &mut Vec<ResultColumn>,
    ) -> Done {
        let object = self.find(target.database, target.table);
        let (name, place) = self.place(object.as_ref(), target.database, target.table);
        // With `SQLITE_IGNORE` the rows are deleted one by one.
        self.ask(DELETE, [Some(&name), None, Some(&place)], "not authorized")?;
        let Some(object) = object else {
            return Ok(());
        };
        let name = target.alias.unwrap_or(target.table);
        self.depth += 1;
        self.scopes.push(Scope {
            sources: vec![source_of(name.to_string(), Some(object.clone()))],
            ..Scope::default()
        });
        let within = self.whole_view(&object)?;
        self.optional(condition)?;
        self.scopes.pop();
        self.code()?;
        self.triggers(&object, &Event::Delete)?;
        self.returning(name, Some(object), returning)?;
        self.code()?;
        self.within = within;
        self.depth -= 1;
        Ok(())
    }

    /// `sqlite3MaterializeView()`: an `UPDATE` or `DELETE` reads all columns
    /// of a view, for its triggers. What follows is asked in the name of the
    /// view; gives the name before it.
    fn whole_view(&mut self, object: &Object) -> Done<Option<String>> {
        let within = self.within.clone();
        if object.view.is_none() {
            return Ok(within);
        }
        self.within = Some(object.name.clone());
        let view = QualifiedName {
            namespace: Some(Name::exact(object.database.clone())),
            name: Name::exact(object.name.clone()),
            alias: None,
        };
        let mut all = views::select(vec![ResultColumn::Star], &view, None, None);
        let changed = std::mem::take(&mut self.changed);
        self.whole(&mut all)?;
        if std::mem::replace(&mut self.changed, changed) {
            // The triggers would see what has to be hidden.
            return Err(refused());
        }
        Ok(within)
    }

    fn returning(
        &mut self,
        name: &str,
        object: Option<Object>,
        columns: &mut Vec<ResultColumn>,
    ) -> Done {
        if columns.is_empty() {
            return Ok(());
        }
        self.scopes.push(Scope {
            sources: vec![source_of(name.to_string(), object)],
            ..Scope::default()
        });
        self.columns(columns)?;
        self.scopes.pop();
        Ok(())
    }

    /// The parents of the foreign keys a new or changed row is looked up in.
    fn keys(&mut self, object: &Object, changed: Option<&[String]>) -> Done {
        if !self.conn.foreign_keys_enabled() {
            return Ok(());
        }
        let Some(table) = object.table.as_ref().and_then(|t| t.btree()) else {
            return Ok(());
        };
        for key in &table.foreign_keys {
            let touched = changed.is_none_or(|all| {
                all.iter()
                    .any(|c| key.child_columns.iter().any(|k| same(c, k)))
            });
            if !touched {
                continue;
            }
            let Some(parent) = self.find(Some(&object.database), key.parent_table.as_str()) else {
                continue;
            };
            let columns = if key.parent_columns.is_empty() {
                let all = parent.table.iter().flat_map(|t| t.columns());
                all.filter(|c| c.primary_key())
                    .map(|c| c.name.clone())
                    .collect()
            } else {
                key.parent_columns.to_vec()
            };
            for c in columns {
                if self.read(&parent.database, &parent.name, &c)? {
                    return Err(refused());
                }
            }
        }
        Ok(())
    }

    fn triggers(&mut self, object: &Object, event: &Event<'_>) -> Done {
        const TEMP: usize = 1;
        let of = |id: usize| -> Vec<Arc<Trigger>> {
            self.conn.with_schema(id, |s| {
                s.get_triggers_for_table(NamespaceId::ROOT, &object.name)
                    .cloned()
                    .collect()
            })
        };
        let mut all = of(object.id);
        if object.id != TEMP && self.conn.has_temp_database() {
            all.extend(of(TEMP));
        }
        for t in all {
            let fires = match (&t.event, event) {
                (TriggerEvent::Delete, Event::Delete)
                | (TriggerEvent::Insert, Event::Insert)
                | (TriggerEvent::Update, Event::Update(_)) => true,
                (TriggerEvent::UpdateOf(of), Event::Update(changed)) => of
                    .iter()
                    .any(|c| changed.iter().any(|n| same(n, c.as_str()))),
                _ => false,
            };
            if !fires || self.running.contains(&t.name) {
                continue;
            }
            let rows = ["new", "old"].map(|name| {
                let mut row = source_of(name.to_string(), Some(object.clone()));
                row.only_qualified = true;
                row
            });
            let scope = Scope {
                sources: rows.into_iter().collect(),
                ..Scope::default()
            };
            let scopes = std::mem::replace(&mut self.scopes, vec![scope]);
            let ctes = std::mem::take(&mut self.ctes);
            let within = self.within.replace(t.name.clone());
            let fixed = std::mem::replace(&mut self.fixed, true);
            self.running.push(t.name.clone());
            self.depth += 1;
            if let Some(mut when) = t.when_clause.clone() {
                self.expr(&mut when)?;
                self.code()?;
            }
            for mut c in t.commands.clone() {
                self.command(&mut c)?;
            }
            self.depth -= 1;
            self.running.pop();
            self.fixed = fixed;
            self.within = within;
            self.ctes = ctes;
            self.scopes = scopes;
        }
        Ok(())
    }

    fn command(&mut self, c: &mut TriggerCmd) -> Done {
        match c {
            TriggerCmd::Update {
                tbl_name,
                sets,
                from,
                where_clause,
                ..
            } => {
                let target = Target {
                    database: None,
                    table: tbl_name.as_str(),
                    alias: None,
                };
                let condition = where_clause.as_deref_mut();
                self.update(&target, sets, from.as_mut(), condition, &mut Vec::new())
            }
            TriggerCmd::Insert {
                tbl_name,
                select,
                upsert,
                ..
            } => self.insert(
                None,
                tbl_name.as_str(),
                Some((select, upsert)),
                &mut Vec::new(),
            ),
            TriggerCmd::Delete {
                tbl_name,
                where_clause,
            } => {
                let target = Target {
                    database: None,
                    table: tbl_name.as_str(),
                    alias: None,
                };
                self.delete(&target, where_clause.as_deref_mut(), &mut Vec::new())
            }
            TriggerCmd::Select(select) => self.whole(select),
        }
    }
}

fn source_of(name: String, object: Option<Object>) -> Source {
    let Some(o) = object else {
        return Source {
            name,
            ..Source::default()
        };
    };
    let affinities = o.table.iter().flat_map(|t| t.columns());
    Source {
        name,
        affinities: affinities.map(|c| format!("{:?}", c.affinity())).collect(),
        place: Some((o.database, o.name)),
        columns: Some(o.columns),
        rowid: o.rowid,
        ..Source::default()
    }
}

impl Scope {
    /// Notes that the column `name` of the source at `at` is read. A rowid is no column.
    fn note(&mut self, at: usize, name: &str) {
        let source = &self.sources[at];
        if source
            .rowid
            .as_deref()
            .is_some_and(|rowid| same(rowid, name))
        {
            return;
        }
        let columns = source.columns.iter().flatten();
        if let Some(column) = columns.map(|(n, _)| n).position(|n| same(n, name)) {
            self.reads.push((self.place, at, column));
        }
    }
}

/// The affinities of the columns that the query of `table` gives.
fn affinities_in(table: &Table) -> Vec<String> {
    let first = table.query.iter().find_map(|query| query.arms.first());
    first.map(|arm| arm.affinities.clone()).unwrap_or_default()
}

/// The affinities of result columns (`sqlite3ExprAffinity()`).
fn affinities_of(columns: &[ResultColumn], scope: &Scope) -> Vec<String> {
    let of = |source: &Source, at: usize| source.affinities.get(at).cloned().unwrap_or_default();
    let of_name = |table: Option<&str>, name: &str| {
        let named = |s: &&Source| table.is_none_or(|t| same(t, &s.name));
        scope.sources.iter().filter(named).find_map(|s| {
            let at = s.columns.iter().flatten().position(|(n, _)| same(n, name));
            at.map(|at| of(s, at))
        })
    };
    let mut all = Vec::new();
    for c in columns {
        let only = match c {
            ResultColumn::Expr(e, _) => {
                all.push(match &**e {
                    Expr::Id(n) | Expr::Name(n) => of_name(None, n.as_str()).unwrap_or_default(),
                    Expr::Qualified(t, n) | Expr::DoublyQualified(_, t, n) => {
                        of_name(Some(t.as_str()), n.as_str()).unwrap_or_default()
                    }
                    Expr::Cast { type_name, .. } => format!("{type_name:?}"),
                    _ => String::new(),
                });
                continue;
            }
            ResultColumn::Star => None,
            ResultColumn::TableStar(n) => Some(n.as_str()),
        };
        for s in scope
            .sources
            .iter()
            .filter(|s| only.is_none_or(|n| same(n, &s.name)))
        {
            let count = s
                .columns
                .iter()
                .flatten()
                .filter(|(_, hidden)| !hidden)
                .count();
            all.extend((0..count).map(|at| of(s, at)));
        }
    }
    // (No affinity and that of a column without a type are the same.)
    for own in &mut all {
        if own == "Blob" || own == "None" {
            own.clear();
        }
    }
    all
}

/// The sources with a condition that reads no other one (pushDownWhereTerms()).
fn limited(condition: Option<&Expr>, from: Option<&FromClause>, scope: &Scope) -> Vec<usize> {
    let mut all = Vec::new();
    let mut of_where = Vec::new();
    terms(condition, &mut of_where);
    let is_outer = |at: usize| scope.tables.get(at).is_some_and(|t| t.join == Join::Outer);
    let only_one = |term: &Expr| match read_in(term, scope)[..] {
        [one] => Some(one),
        _ => None,
    };
    all.extend(
        of_where
            .into_iter()
            .filter_map(only_one)
            .filter(|at| !is_outer(*at)),
    );
    for (at, join) in from.into_iter().flat_map(|from| &from.joins).enumerate() {
        let mut of_on = Vec::new();
        if let Some(JoinConstraint::On(e)) = &join.constraint {
            terms(Some(e), &mut of_on);
        }
        // (The table of an outer join is only limited by its own condition.)
        let is_fit = |one: &usize| {
            if is_outer(at + 1) {
                *one == at + 1
            } else {
                !is_outer(*one)
            }
        };
        all.extend(of_on.into_iter().filter_map(only_one).filter(is_fit));
    }
    all
}

/// The parts of `e` that AND joins.
fn terms<'e>(e: Option<&'e Expr>, all: &mut Vec<&'e Expr>) {
    match e {
        Some(Expr::Binary(left, Operator::And, right)) => {
            terms(Some(left), all);
            terms(Some(right), all);
        }
        Some(Expr::Parenthesized(inner)) if inner.len() == 1 => terms(Some(&inner[0]), all),
        Some(e) => all.push(e),
        None => {}
    }
}

/// The sources that `e` reads. None if it has a query.
fn read_in(e: &Expr, scope: &Scope) -> Vec<usize> {
    let mut all = Vec::new();
    let mut has_query = false;
    let _ = walk_expr(e, &mut |e: &Expr| {
        let (table, name) = match e {
            Expr::Id(n) | Expr::Name(n) => (None, n),
            Expr::Qualified(t, n) | Expr::DoublyQualified(_, t, n) => (Some(t), n),
            _ => {
                has_query |= matches!(
                    e,
                    Expr::Subquery(_) | Expr::Exists(_) | Expr::InSelect { .. }
                );
                return Ok(WalkControl::Continue);
            }
        };
        let found = scope.sources.iter().position(|s| {
            table.is_none_or(|t| same(t.as_str(), &s.name))
                && s.columns
                    .iter()
                    .flatten()
                    .any(|(n, _)| same(n, name.as_str()))
        });
        if let Some(at) = found.filter(|at| !all.contains(at)) {
            all.push(at);
        }
        Ok(WalkControl::Continue)
    });
    if has_query {
        all.clear();
    }
    all
}

/// Whether a FROM clause has conditions.
fn has_on(from: &FromClause) -> bool {
    from.joins.iter().any(|join| {
        join.constraint.is_some()
            || matches!(join.operator,
                JoinOperator::TypedJoin(Some(t)) if t.contains(JoinType::NATURAL))
    })
}

/// Whether `found` is true for a part of `e`.
fn has(e: &Expr, found: &dyn Fn(&Expr) -> bool) -> bool {
    let mut is_found = false;
    let _ = walk_expr(e, &mut |part: &Expr| {
        is_found |= found(part);
        Ok(WalkControl::Continue)
    });
    is_found
}

/// Whether `e` calls a function or has a query.
fn is_complex(e: &Expr) -> bool {
    has(e, &|e| {
        matches!(
            e,
            Expr::FunctionCall { .. }
                | Expr::FunctionCallStar { .. }
                | Expr::Like { .. }
                | Expr::Subquery(_)
                | Expr::Exists(_)
                | Expr::InSelect { .. }
        )
    })
}

fn has_window(e: &Expr) -> bool {
    has(e, &|e| match e {
        Expr::FunctionCall { filter_over, .. } | Expr::FunctionCallStar { filter_over, .. } => {
            filter_over.over_clause.is_some()
        }
        _ => false,
    })
}

/// Whether `e` has an aggregate that gives something else for another order of the rows.
fn needs_order(rules: &Rules, e: &Expr) -> bool {
    has(e, &|e| match e {
        Expr::FunctionCall { name, .. } => {
            let is_any = ["count", "min", "max"]
                .iter()
                .any(|n| same(n, name.as_str()));
            !is_any && crate::joins::is_aggregate(rules, e)
        }
        _ => false,
    })
}

/// Whether a term of ORDER BY is one of the result columns.
fn is_column(term: &Expr, columns: &[ResultColumn], aliases: &[String]) -> bool {
    match term {
        Expr::Literal(Literal::Numeric(_)) => true,
        Expr::Id(name) if aliases.iter().any(|a| same(a, name.as_str())) => true,
        term => columns.iter().any(|c| match c {
            ResultColumn::Expr(e, _) => **e == *term,
            ResultColumn::Star => matches!(term, Expr::Id(_) | Expr::Qualified(..)),
            ResultColumn::TableStar(_) => matches!(term, Expr::Qualified(..)),
        }),
    }
}

/// The names of the columns of a query without `*`.
fn plain_names(select: &OneSelect) -> Option<Vec<String>> {
    match select {
        OneSelect::Values(rows) => {
            let count = rows.first().map_or(0, Vec::len);
            Some((1..=count).map(|i| format!("column{i}")).collect())
        }
        OneSelect::Select { columns, .. } => {
            let is_star = |c: &ResultColumn| !matches!(c, ResultColumn::Expr(..));
            if columns.iter().any(is_star) {
                return None;
            }
            names_of(columns, &Scope::default())
        }
    }
}

/// Whether the FROM clauses of a compound query name it itself.
fn reads_itself(select: &Select, name: &str) -> bool {
    fn names(table: &SelectTable, name: &str) -> bool {
        match table {
            SelectTable::Table(q, ..) => q.namespace.is_none() && same(q.name.as_str(), name),
            SelectTable::Sub(from, _) => reads(from, name),
            SelectTable::TableCall(..) | SelectTable::Select { .. } => false,
        }
    }
    fn reads(from: &FromClause, name: &str) -> bool {
        names(&from.select, name) || from.joins.iter().any(|join| names(&join.table, name))
    }
    select.body.compounds.iter().any(|c| match &c.select {
        OneSelect::Select {
            from: Some(from), ..
        } => reads(from, name),
        _ => false,
    })
}

/// The function an expression calls, if it calls one. Those of this crate that
/// a statement is rewritten to are what they stand for: one of `SQLite`'s for
/// the full-text search, else an operator, a `CAST` or a comparison.
fn function(e: &Expr) -> Option<String> {
    let name = match e {
        Expr::FunctionCall { name, args, .. } if name.as_str() == crate::fts::search::AUXILIARY => {
            return match args.first().map(|first| &**first) {
                Some(Expr::Literal(Literal::String(name))) => Some(crate::fts::unquoted(name)),
                _ => None,
            };
        }
        Expr::FunctionCall { name, .. } if name.as_str() == crate::fts::search::QUERY => "match",
        Expr::FunctionCall { name, .. } | Expr::FunctionCallStar { name, .. } => {
            let name = name.as_str().to_ascii_lowercase();
            return match name.strip_prefix("__ferric_") {
                Some(own) => own.strip_prefix("fts_").map(ToString::to_string),
                None => Some(name),
            };
        }
        Expr::Like { op, .. } => match op {
            LikeOperator::Glob => "glob",
            LikeOperator::Like => "like",
            LikeOperator::Match => "match",
            LikeOperator::Regexp => "regexp",
        },
        Expr::Binary(_, Operator::ArrowRight, _) => "->",
        Expr::Binary(_, Operator::ArrowRightShift, _) => "->>",
        Expr::Literal(Literal::CurrentDate) => "current_date",
        Expr::Literal(Literal::CurrentTime) => "current_time",
        Expr::Literal(Literal::CurrentTimestamp) => "current_timestamp",
        _ => return None,
    };
    Some(name.to_string())
}
