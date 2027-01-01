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

use crate::dialect::{find, Object, Rules};
use crate::ffi::{SQLITE_DENY, SQLITE_IGNORE};
use crate::views;
use std::sync::Arc;
use turso_core as tc;
use turso_core::ast::{
    As, CreateTableBody, Expr, FrameBound, FromClause, InsertBody, JoinConstraint, JoinOperator,
    JoinType, LikeOperator, Literal, Name, OneSelect, Operator, QualifiedName, ResultColumn,
    Select, SelectDistinctness, SelectTable, Set, SortedColumn, Stmt, TriggerCmd, TriggerEvent,
    Upsert, UpsertDo, With,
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
    used: bool,
}

/// A source a `*` stands for: its name, its place and its columns.
type Meant = (String, Option<(String, String)>, Vec<String>);

/// The names an expression can use.
#[derive(Default)]
struct Scope {
    sources: Vec<Source>,
    /// The names given to result columns.
    aliases: Vec<String>,
    /// Whether columns are joined by `USING` or `NATURAL`.
    merged: bool,
}

struct Walk<'a> {
    conn: &'a Arc<tc::Connection>,
    rules: &'a Rules,
    ask: Ask<'a>,
    /// The view or trigger being read.
    within: Option<String>,
    /// How many searches the full-text tables in FROM stand for: they are part of the condition.
    searches: usize,
    /// The queries of `WITH`, and their columns if known.
    ctes: Vec<(String, Option<Vec<String>>)>,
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
        scopes: Vec::new(),
        running: Vec::new(),
        depth: 0,
        fixed: false,
        changed: false,
    };
    match stmt {
        Stmt::Select(select) => {
            walk.select(select)?;
        }
        Stmt::Insert {
            with,
            tbl_name,
            body,
            returning,
            ..
        } => {
            walk.with(with)?;
            let rows = match body {
                InsertBody::Select(select, upsert) => Some((select, upsert)),
                InsertBody::DefaultValues => None,
            };
            let database = tbl_name.namespace.as_ref().map(Name::as_str);
            walk.insert(database, tbl_name.name.as_str(), rows, returning)?;
        }
        Stmt::Update(u) => {
            walk.with(&mut u.with)?;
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
            walk.with(with)?;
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
            walk.select(select)?;
        }
        _ => {}
    }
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
                let source = &mut self.scopes[at].sources[i];
                source.used = true;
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

    fn nested(&mut self, s: &mut Select) -> Done<Option<Vec<String>>> {
        self.depth += 1;
        let names = self.select(s)?;
        self.depth -= 1;
        Ok(names)
    }

    fn with(&mut self, with: &mut Option<With>) -> Done {
        let Some(with) = with else {
            return Ok(());
        };
        for cte in &mut with.ctes {
            let at = self.ctes.len();
            self.ctes.push((cte.tbl_name.as_str().to_string(), None));
            if with.recursive
                && !cte.select.body.compounds.is_empty()
                && self.ask(RECURSIVE, [None; 3], "not authorized")?
            {
                return Err(refused());
            }
            let names = self.nested(&mut cte.select)?;
            let given: Vec<String> = cte
                .columns
                .iter()
                .map(|c| c.col_name.as_str().to_string())
                .collect();
            self.ctes[at].1 = if given.is_empty() { names } else { Some(given) };
        }
        Ok(())
    }

    /// Asks about a query; the names of its columns if they are certain.
    fn select(&mut self, s: &mut Select) -> Done<Option<Vec<String>>> {
        let known = self.ctes.len();
        self.with(&mut s.with)?;
        let compound = !s.body.compounds.is_empty();
        let order = (!compound).then_some(&mut s.order_by);
        let names = self.one(&mut s.body.select, order)?;
        for c in &mut s.body.compounds {
            self.one(&mut c.select, None)?;
        }
        if let Some(limit) = &mut s.limit {
            self.expr(&mut limit.expr)?;
            self.optional(limit.offset.as_deref_mut())?;
        }
        self.ctes.truncate(known);
        Ok(names)
    }

    fn one(
        &mut self,
        s: &mut OneSelect,
        order: Option<&mut Vec<SortedColumn>>,
    ) -> Done<Option<Vec<String>>> {
        let (distinctness, columns, from, where_clause, group_by, windows) = match s {
            OneSelect::Values(rows) => {
                for e in rows.iter_mut().flatten() {
                    self.expr(e)?;
                }
                let count = rows.first().map_or(0, Vec::len);
                return Ok(Some((1..=count).map(|i| format!("column{i}")).collect()));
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
        if self.ask(SELECT, [None; 3], "not authorized")? {
            return Err(self.nothing());
        }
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
        self.optional(where_clause.as_deref_mut())?;
        self.searches()?;
        if let Some(from) = from {
            self.joined(from)?;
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
        let scope = self.scopes.pop().unwrap_or_default();
        for s in scope.sources.into_iter().filter(|s| !s.used) {
            // A table no column is read of, as in `SELECT count(*)`: only
            // `SQLITE_DENY` counts.
            if let Some((database, table)) = &s.place {
                let database = self.rules.given_names(database);
                let args = [Some(table.as_str()), Some(""), Some(database.as_str())];
                self.ask(READ, args, "not authorized")?;
            }
        }
        self.depth -= 1;
        Ok(names)
    }

    /// Asks about result columns; a `*` with a hidden column is written out.
    fn columns(&mut self, columns: &mut Vec<ResultColumn>) -> Done {
        let mut out = Vec::with_capacity(columns.len());
        for mut c in std::mem::take(columns) {
            let only = match &mut c {
                ResultColumn::Expr(e, _) => {
                    self.expr(e)?;
                    out.push(c);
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
            for s in &mut scope.sources {
                if s.only_qualified || only.as_ref().is_some_and(|n| !same(n, &s.name)) {
                    continue;
                }
                s.used = true;
                certain &= s.columns.is_some() && !s.name.is_empty();
                certain &= !meant.iter().any(|(n, _, _)| same(n, &s.name));
                let shown = s.columns.iter().flatten().filter(|(_, hidden)| !hidden);
                let shown: Vec<String> = shown.map(|(n, _)| n.clone()).collect();
                meant.push((s.name.clone(), s.place.clone(), shown));
            }
            let mut hides = false;
            let mut written = Vec::new();
            for (source, place, names) in meant {
                for name in names {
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
        Ok(())
    }

    fn sources(&mut self, from: &mut FromClause, scope: &mut Scope) -> Done {
        self.source(&mut from.select, scope)?;
        for join in &mut from.joins {
            self.source(&mut join.table, scope)?;
            let natural = matches!(join.operator,
                JoinOperator::TypedJoin(Some(t)) if t.contains(JoinType::NATURAL));
            scope.merged |= natural || matches!(join.constraint, Some(JoinConstraint::Using(_)));
        }
        Ok(())
    }

    fn source(&mut self, t: &mut SelectTable, scope: &mut Scope) -> Done {
        let alias_of = |a: &Option<As>| a.as_ref().map(|a| name_of(a).to_string());
        let mut read = None;
        let source = match t {
            SelectTable::Table(q, alias, _) => {
                let table = q.name.as_str().to_string();
                let name = alias_of(alias).unwrap_or_else(|| table.clone());
                let cte = self.ctes.iter().rev().find(|(n, _)| same(n, &table));
                if let (None, Some((_, columns))) = (&q.namespace, cte) {
                    let columns = columns.as_ref();
                    Source {
                        name,
                        columns: columns.map(|c| c.iter().map(|n| (n.clone(), false)).collect()),
                        ..Source::default()
                    }
                } else {
                    let object = self.find(q.namespace.as_ref().map(Name::as_str), &table);
                    if let Some(view) = object.as_ref().and_then(|o| o.view.clone()) {
                        read = self.view(&view.name, &view.select_stmt)?;
                        if read.is_some() && !view.explicit_columns.is_empty() {
                            return Err(refused());
                        }
                    }
                    source_of(name, object)
                }
            }
            SelectTable::TableCall(q, _, alias, _) => {
                let table = q.name.as_str().to_string();
                let name = alias_of(alias).unwrap_or_else(|| table.clone());
                source_of(name, self.find(None, &table))
            }
            SelectTable::Select { select, alias, .. } => {
                let name = alias_of(alias).unwrap_or_default();
                let within = std::mem::take(&mut self.within);
                self.within = within.clone().or_else(|| alias_of(alias));
                let columns = self.nested(select)?;
                self.within = within;
                Source {
                    name,
                    columns: columns.map(|c| c.into_iter().map(|n| (n, false)).collect()),
                    ..Source::default()
                }
            }
            SelectTable::Sub(from, alias) => {
                if alias.is_some() {
                    return Err(refused());
                }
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
        Ok(())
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
            self.nested(select)?;
            if let Some(object) = &object {
                self.upsert(object, upsert.as_deref_mut())?;
            }
        }
        if let Some(object) = &object {
            self.keys(object, None)?;
            self.triggers(object, &Event::Insert)?;
        }
        self.returning(table, object, returning)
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
        let within = self.whole_view(&object)?;
        self.optional(condition)?;
        if let Some(from) = from {
            self.joined(from)?;
        }
        self.scopes.pop();
        self.keys(&object, Some(&changed))?;
        self.triggers(&object, &Event::Update(&changed))?;
        self.returning(name, Some(object), returning)?;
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
        self.triggers(&object, &Event::Delete)?;
        self.returning(name, Some(object), returning)?;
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
        self.nested(&mut all)?;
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
            TriggerCmd::Select(select) => self.nested(select).map(|_| ()),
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
    Source {
        name,
        place: Some((o.database, o.name)),
        columns: Some(o.columns),
        rowid: o.rowid,
        ..Source::default()
    }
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
