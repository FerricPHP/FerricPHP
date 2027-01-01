// buzzs-rust-php-project - Copyright (c) 2025-2027 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Statements that read full-text tables, as statements on the tables behind them.
//!
//! `FROM t WHERE t MATCH q` reads the rows that [`ROWS`] finds for `q` and, for each,
//! the row of `t_content`. `snippet(t, ..)` and its like are calls of [`AUXILIARY`], and so is the
//! column `rank` of FTS5.

use crate::dialect::Rules;
use crate::fts::search::{AUXILIARY, IN_LANGUAGE, QUERY, ROWS};
use crate::fts::LANGUAGE;
use crate::vtabs::{VTabEngine, VTabMeta};
use turso_core as tc;
use turso_core::ast::{
    As, Expr, FromClause, FunctionTail, JoinConstraint, JoinOperator, JoinType, JoinedSelectTable,
    LikeOperator, Literal, Name, OneSelect, Operator, QualifiedName, ResultColumn, Select,
    SelectTable, SortOrder, SortedColumn, UnaryOperator,
};

/// A full-text table of a statement, and how the statement searches in it.
pub(crate) struct Binding {
    alias: String,
    meta: VTabMeta,
    /// What the functions of searches call the table.
    key: String,
    /// Whether the statement changes the table: its columns are those behind it.
    is_target: bool,
    /// The searches that all have to find a row: the column, or -1 for all, and the text.
    queries: Vec<(i64, Expr)>,
    /// `rank MATCH 'bm25(10)'`
    rank: Option<Expr>,
    /// What the column for the language of a row is equal to.
    language: Option<Expr>,
    /// Searches of which one has to find a row (`OR`).
    any: Option<Expr>,
    /// Whether the statement names a column of a table whose texts are nowhere, or calls a
    /// function that reads them.
    reads_texts: bool,
    /// Whether the rows come from the last to the first.
    descends: bool,
    /// Whether they come in the order of `rank`.
    is_ranked: bool,
}

pub(crate) struct Scope {
    tables: Vec<Binding>,
}

fn string(text: &str) -> Box<Expr> {
    let text = text.replace('\'', "''");
    Box::new(Expr::Literal(Literal::String(format!("'{text}'"))))
}

fn number(n: i64) -> Box<Expr> {
    let value = Expr::Literal(Literal::Numeric(n.unsigned_abs().to_string()));
    Box::new(if n < 0 {
        Expr::Unary(UnaryOperator::Negative, Box::new(value))
    } else {
        value
    })
}

fn name(text: &str) -> Name {
    Name::exact(text.to_string())
}

pub(crate) fn call(function: &str, args: Vec<Box<Expr>>) -> Expr {
    Expr::FunctionCall {
        schema_expr: tc::ast::SchemaExprCall(None),
        name: name(function),
        distinctness: None,
        args,
        order_by: Vec::new(),
        within_group: Vec::new(),
        filter_over: FunctionTail {
            filter_clause: None,
            over_clause: None,
        },
    }
}

fn and(left: Expr, right: Expr) -> Expr {
    Expr::Binary(Box::new(left), Operator::And, Box::new(right))
}

fn select(columns: Vec<ResultColumn>, from: Option<FromClause>) -> Select {
    Select {
        with: None,
        body: tc::ast::SelectBody {
            select: OneSelect::Select {
                distinctness: None,
                columns,
                from,
                where_clause: None,
                group_by: None,
                window_clause: Vec::new(),
            },
            compounds: Vec::new(),
        },
        order_by: Vec::new(),
        limit: None,
    }
}

/// The name of a column without its table, or with it.
fn column_of(expr: &Expr) -> Option<(Option<&str>, &str)> {
    match expr {
        Expr::Id(n) | Expr::Name(n) => Some((None, n.as_str())),
        Expr::Qualified(t, n) => Some((Some(t.as_str()), n.as_str())),
        Expr::Parenthesized(list) => match &list[..] {
            [one] => column_of(one),
            _ => None,
        },
        _ => None,
    }
}

impl Binding {
    fn new(
        alias: String,
        meta: VTabMeta,
        database: Option<&str>,
        rules: Option<&Rules>,
        is_target: bool,
    ) -> Self {
        let mut key = crate::fts::trigger_of(&meta.name);
        let id = rules.and_then(|rules| rules.database_id_of(database, &meta.name));
        if let Some(id) = id {
            key = crate::fts::trigger_in(&key, id);
        }
        let descends = meta.descends;
        Self {
            alias,
            meta,
            descends,
            is_ranked: false,
            key,
            is_target,
            queries: Vec::new(),
            rank: None,
            language: None,
            any: None,
            reads_texts: false,
        }
    }

    fn is_fts5(&self) -> bool {
        self.meta.engine == VTabEngine::Fts5
    }

    fn is_named(&self, name: &str) -> bool {
        self.alias.eq_ignore_ascii_case(name)
    }

    /// The column `name` that the statement doesn't see: -1 for the one with the name of the
    /// table, and the number of columns for `rank`.
    fn place_of(&self, name: &str) -> Option<i64> {
        let mut columns = self.meta.columns.iter();
        if let Some(at) = columns.position(|c| c.eq_ignore_ascii_case(name)) {
            return Some(at as i64);
        }
        if self.meta.name.eq_ignore_ascii_case(name) {
            return Some(-1);
        }
        let is_rank = self.is_fts5() && name.eq_ignore_ascii_case("rank");
        is_rank.then_some(self.meta.columns.len() as i64)
    }

    fn is_rowid(&self, expr: &Expr) -> bool {
        let Some((table, column)) = column_of(expr) else {
            return false;
        };
        let is_any = |names: &[&str]| names.iter().any(|n| n.eq_ignore_ascii_case(column));
        table.is_none_or(|table| self.is_named(table))
            && (is_any(&["rowid", "_rowid_", "oid"]) || (!self.is_fts5() && is_any(&["docid"])))
    }

    fn is_rank(&self, expr: &Expr) -> bool {
        let Some((table, column)) = column_of(expr) else {
            return false;
        };
        let is_own = table.is_none_or(|table| self.is_named(table));
        is_own && self.place_of(column) == Some(self.meta.columns.len() as i64)
    }

    /// Whether its rows are those of searches.
    fn searches(&self) -> bool {
        !self.queries.is_empty() && self.any.is_none()
    }

    fn rowid(&self) -> Expr {
        if self.is_target {
            return Expr::Id(name(&self.meta.rowid_col));
        }
        Expr::Qualified(name(&self.alias), name("rowid"))
    }

    fn columns(&self) -> Vec<Box<Expr>> {
        if self.is_target {
            let columns = self.meta.backing_cols.iter();
            return columns.map(|c| Box::new(Expr::Id(name(c)))).collect();
        }
        let qualified = |c: &String| Box::new(Expr::Qualified(name(&self.alias), name(c)));
        self.meta.columns.iter().map(qualified).collect()
    }

    /// What the statement says of `rank`.
    fn rank_given(&self) -> Expr {
        let rank = self.rank.clone();
        rank.unwrap_or(Expr::Literal(Literal::Null))
    }

    /// The value that stands for searches.
    fn query(&self, queries: &[(i64, Expr)]) -> Expr {
        let pairs = queries.iter();
        let pairs = pairs.flat_map(|(column, text)| [number(*column), Box::new(text.clone())]);
        let order = i64::from(self.descends) + 2 * i64::from(self.is_ranked);
        let mut args = vec![number(order), Box::new(self.rank_given())];
        if let Some(language) = &self.language {
            args.extend([number(IN_LANGUAGE), Box::new(language.clone())]);
        }
        args.extend(pairs);
        call(QUERY, args)
    }

    /// `FROM` [`ROWS`]`(table, query)`
    fn rows(&self, query: Expr, alias: Option<&str>) -> SelectTable {
        SelectTable::TableCall(
            QualifiedName {
                namespace: None,
                name: name(ROWS),
                alias: None,
            },
            vec![string(&self.key), Box::new(query)],
            alias.map(|alias| As::As(name(alias))),
            None,
        )
    }

    /// Whether a row is one of those that searches find.
    fn is_found(&self, queries: &[(i64, Expr)]) -> Expr {
        let from = FromClause {
            select: Box::new(self.rows(self.query(queries), None)),
            joins: Vec::new(),
        };
        let id = ResultColumn::Expr(Box::new(Expr::Id(name("id"))), None);
        Expr::InSelect {
            lhs: Box::new(self.rowid()),
            not: false,
            rhs: Box::new(select(vec![id], Some(from))),
        }
    }

    /// A call of a function for the row.
    fn auxiliary(&self, function: &str, args: Vec<Box<Expr>>) -> Expr {
        let query = match &self.any {
            Some(any) => any.clone(),
            None => self.query(&self.queries),
        };
        let mut all = vec![
            string(&function.to_ascii_lowercase()),
            string(&self.key),
            Box::new(query),
            Box::new(self.rowid()),
            number(args.len() as i64),
        ];
        all.extend(args);
        if matches!(function, "snippet" | "highlight" | "offsets") {
            all.extend(self.columns());
        }
        call(AUXILIARY, all)
    }
}

impl Scope {
    /// The table that a statement changes. Without `rules` it is one of a trigger, which gets the
    /// number of its database when it is compiled: the schema can't be asked while it is made.
    pub fn of_target(
        alias: &str,
        meta: &VTabMeta,
        database: Option<&str>,
        rules: Option<&Rules>,
    ) -> Self {
        let binding = Binding::new(alias.to_string(), meta.clone(), database, rules, true);
        Self {
            tables: vec![binding],
        }
    }

    /// The table and the column that a name stands for, where that is one that the statement
    /// doesn't see.
    fn hidden(&self, expr: &Expr) -> Option<(usize, i64)> {
        let (table, column) = column_of(expr)?;
        let mut all = self.tables.iter().enumerate();
        all.find_map(|(at, binding)| {
            let is_it = table.is_none_or(|table| binding.is_named(table));
            Some((at, binding.place_of(column).filter(|_| is_it)?))
        })
    }

    /// The search that `expr` is, if it is one: its table, its column and its text.
    /// (`MATCH`, its function, and `=` with a column of FTS5 that isn't seen.)
    fn search(&self, expr: &Expr) -> Option<(usize, i64, Expr)> {
        let (column, text, is_match) = match expr {
            Expr::Like {
                lhs,
                not: false,
                op: LikeOperator::Match,
                rhs,
                escape: None,
            } => (lhs, rhs, true),
            Expr::FunctionCall { name, args, .. }
                if name.as_str().eq_ignore_ascii_case("match") =>
            {
                match &args[..] {
                    [text, column] => (column, text, true),
                    _ => return None,
                }
            }
            Expr::Binary(a, Operator::Equals, b) => {
                let is_first = self.hidden(a).is_some_and(|(at, c)| self.is_unseen(at, c));
                if is_first {
                    (a, b, false)
                } else {
                    (b, a, false)
                }
            }
            Expr::InList {
                lhs,
                not: false,
                rhs,
            } if rhs.len() == 1 => (lhs, &rhs[0], false),
            Expr::Parenthesized(list) if list.len() == 1 => return self.search(&list[0]),
            _ => return None,
        };
        let (at, place) = self.hidden(column)?;
        let counts = is_match || (self.is_unseen(at, place) && self.tables[at].is_fts5());
        counts.then(|| (at, place, (**text).clone()))
    }

    /// Whether the column is that with the name of the table, or `rank`.
    fn is_unseen(&self, at: usize, column: i64) -> bool {
        column < 0 || column >= self.tables[at].meta.columns.len() as i64
    }

    /// Takes the searches out of a condition of which all parts have to hold. `found` gets
    /// their tables.
    fn take(&mut self, expr: &mut Expr, found: &mut Vec<usize>, rules: &Rules) {
        if let Some((at, column, mut text)) = self.search(expr) {
            self.rewrite(&mut text, rules);
            let table = &mut self.tables[at];
            if column == table.meta.columns.len() as i64 {
                table.rank.get_or_insert(text);
            } else {
                table.queries.push((column, text));
                found.push(at);
            }
            *expr = *number(1);
            return;
        }
        if let Some((at, mut language)) = self.language_in(expr) {
            self.rewrite(&mut language, rules);
            self.tables[at].language = Some(language);
            return;
        }
        match expr {
            Expr::Binary(a, Operator::And, b) => {
                self.take(a, found, rules);
                self.take(b, found, rules);
            }
            Expr::Parenthesized(list) if list.len() == 1 => self.take(&mut list[0], found, rules),
            Expr::Binary(_, Operator::Or, _) => self.take_any(expr, rules),
            _ => {}
        }
    }

    /// The language that a part of a condition asks for, and of which table.
    fn language_in(&self, expr: &Expr) -> Option<(usize, Expr)> {
        let of = |e: &Expr| {
            let (table, column) = column_of(e)?;
            self.tables.iter().position(|t| {
                !t.is_fts5()
                    && table.is_none_or(|name| t.is_named(name))
                    && t.meta.language_name().eq_ignore_ascii_case(column)
            })
        };
        match expr {
            Expr::Binary(a, Operator::Equals, b) => match (of(a), of(b)) {
                (Some(at), _) => Some((at, (**b).clone())),
                (None, Some(at)) => Some((at, (**a).clone())),
                (None, None) => None,
            },
            Expr::InList {
                lhs,
                not: false,
                rhs,
            } if rhs.len() == 1 => Some((of(lhs)?, (*rhs[0]).clone())),
            _ => None,
        }
    }

    /// `SQLite` reads a table once for each part of an `OR`, if each has a search or a rowid.
    fn take_any(&mut self, expr: &mut Expr, rules: &Rules) {
        let mut parts = Vec::new();
        let mut rest = vec![&*expr];
        while let Some(next) = rest.pop() {
            match next {
                Expr::Binary(a, Operator::Or, b) => rest.extend([&**b, &**a]),
                Expr::Parenthesized(list) if list.len() == 1 => rest.push(&list[0]),
                part => parts.push(part.clone()),
            }
        }
        let mut of_table = None;
        let mut cases = Vec::new();
        let mut made: Option<Expr> = None;
        for mut part in parts {
            let before: Vec<usize> = self.tables.iter().map(|t| t.queries.len()).collect();
            let languages: Vec<Option<Expr>> =
                self.tables.iter().map(|t| t.language.clone()).collect();
            let mut found = Vec::new();
            let has_rowid = self.names_rowid(&part);
            self.take(&mut part, &mut found, rules);
            let mut queries = Vec::new();
            for (table, count) in self.tables.iter_mut().zip(before) {
                queries.extend(table.queries.split_off(count));
            }
            let after = self.tables.iter_mut().zip(languages);
            let of_part: Vec<Option<Expr>> = after
                .map(|(table, before)| std::mem::replace(&mut table.language, before))
                .collect();
            match (found.first().copied(), of_table) {
                (Some(at), None) => of_table = Some(at),
                (Some(at), Some(known)) if at == known => {}
                (None, _) if has_rowid.is_some() => {}
                _ => return,
            }
            let mut condition = part;
            if let Some(at) = found.first() {
                let before = self.tables[*at].language.clone();
                self.tables[*at].language.clone_from(&of_part[*at]);
                let is_found = self.tables[*at].is_found(&queries);
                cases.push((is_found.clone(), self.tables[*at].query(&queries)));
                self.tables[*at].language = before;
                condition = and(is_found, condition);
            }
            made = Some(match made {
                None => condition,
                Some(before) => Expr::Binary(Box::new(before), Operator::Or, Box::new(condition)),
            });
        }
        let (Some(at), Some(made)) = (of_table, made) else {
            return;
        };
        let none = self.tables[at].query(&[]);
        let pairs = cases
            .into_iter()
            .map(|(when, then)| (Box::new(when), Box::new(then)));
        self.tables[at].any = Some(Expr::Case {
            base: None,
            when_then_pairs: pairs.collect(),
            else_expr: Some(Box::new(none)),
        });
        *expr = Expr::Parenthesized(vec![Box::new(made)]);
    }

    /// The table whose rowid a part of a condition compares.
    fn names_rowid(&self, expr: &Expr) -> Option<usize> {
        match expr {
            Expr::Binary(a, Operator::And, b) => {
                self.names_rowid(a).or_else(|| self.names_rowid(b))
            }
            Expr::Binary(a, _, b) => {
                let of = |e: &Expr| {
                    let (table, column) = column_of(e)?;
                    let names = ["rowid", "docid", "_rowid_", "oid"];
                    let is_rowid = names.iter().any(|n| n.eq_ignore_ascii_case(column));
                    let mut all = self.tables.iter();
                    let at = all.position(|t| table.is_none_or(|name| t.is_named(name)));
                    at.filter(|_| is_rowid)
                };
                of(a).or_else(|| of(b))
            }
            _ => None,
        }
    }

    /// Writes the calls of functions of searches, and `rank`, in an expression.
    pub fn rewrite(&mut self, expr: &mut Expr, rules: &Rules) {
        if self.tables.is_empty() {
            return in_subqueries(expr, rules);
        }
        let hidden = |e: &Expr| matches!(e, Expr::Id(_) | Expr::Name(_) | Expr::Qualified(..));
        if hidden(expr) {
            let Some((at, column)) = self.hidden(expr) else {
                return;
            };
            let table = &self.tables[at];
            if column == table.meta.columns.len() as i64 {
                *expr = table.auxiliary("rank", vec![Box::new(table.rank_given())]);
            }
            return;
        }
        if let Expr::FunctionCall {
            name: function,
            args,
            filter_over,
            ..
        } = expr
        {
            let of_table = args.first().and_then(|first| self.hidden(first));
            let function = function.as_str().to_ascii_lowercase();
            let is_own = |at: usize| {
                if self.tables[at].is_fts5() {
                    matches!(&function[..], "snippet" | "highlight" | "bm25")
                } else {
                    matches!(
                        &function[..],
                        "snippet" | "offsets" | "matchinfo" | "optimize"
                    )
                }
            };
            if let Some((at, column)) = of_table.filter(|(at, _)| is_own(*at)) {
                let mut args: Vec<Box<Expr>> = args.drain(1..).collect();
                args.iter_mut().for_each(|arg| self.rewrite(arg, rules));
                let table = &self.tables[at];
                let made = if column == -1 {
                    table.auxiliary(&function, args)
                } else if table.is_fts5() {
                    // (No cursor has the number that the value is.)
                    call(AUXILIARY, vec![string(&function), string("")])
                } else {
                    let why = format!("illegal first argument to {function}");
                    call(AUXILIARY, vec![string(&why)])
                };
                *expr = made;
                return;
            }
            args.iter_mut().for_each(|arg| self.rewrite(arg, rules));
            if let Some(filter) = &mut filter_over.filter_clause {
                self.rewrite(filter, rules);
            }
            return;
        }
        let all = &mut |e: &mut Expr| self.rewrite(e, rules);
        each_part(expr, all, &mut |select| rewrite_select(select, rules));
    }

    /// The same for a condition, which can have searches. Returns their tables.
    fn rewrite_condition(&mut self, expr: &mut Expr, rules: &Rules) -> Vec<usize> {
        let mut found = Vec::new();
        self.take(expr, &mut found, rules);
        found.sort_unstable();
        found.dedup();
        found
    }

    /// The condition of an UPDATE or a DELETE.
    pub fn rewrite_target(&mut self, condition: &mut Expr, rules: &Rules) {
        let found = self.rewrite_condition(condition, rules);
        self.rewrite(condition, rules);
        if let (Some(_), [table]) = (found.first(), &self.tables[..]) {
            let rest = std::mem::replace(condition, *number(1));
            let rest = Expr::Parenthesized(vec![Box::new(rest)]);
            *condition = and(table.is_found(&table.queries), rest);
        }
    }
}

/// Calls `each` with the parts of an expression, and `of_select` with the queries in it.
fn each_part(
    expr: &mut Expr,
    each: &mut dyn FnMut(&mut Expr),
    of_select: &mut dyn FnMut(&mut Select),
) {
    match expr {
        Expr::Binary(a, _, b) => {
            each(a);
            each(b);
        }
        Expr::Unary(_, a)
        | Expr::NotNull(a)
        | Expr::IsNull(a)
        | Expr::Collate(a, _)
        | Expr::Cast { expr: a, .. } => each(a),
        Expr::Parenthesized(list) => list.iter_mut().for_each(|e| each(e)),
        Expr::FunctionCall { args, .. } => args.iter_mut().for_each(|e| each(e)),
        Expr::Between {
            lhs, start, end, ..
        } => {
            each(lhs);
            each(start);
            each(end);
        }
        Expr::InList { lhs, rhs, .. } => {
            each(lhs);
            rhs.iter_mut().for_each(|e| each(e));
        }
        Expr::InSelect { lhs, rhs, .. } => {
            each(lhs);
            of_select(rhs);
        }
        Expr::Subquery(sub) | Expr::Exists(sub) => of_select(sub),
        Expr::Like {
            lhs, rhs, escape, ..
        } => {
            each(lhs);
            each(rhs);
            if let Some(e) = escape {
                each(e);
            }
        }
        Expr::Case {
            base,
            when_then_pairs,
            else_expr,
        } => {
            if let Some(base) = base {
                each(base);
            }
            for (when, then) in when_then_pairs {
                each(when);
                each(then);
            }
            if let Some(other) = else_expr {
                each(other);
            }
        }
        _ => {}
    }
}

fn in_subqueries(expr: &mut Expr, rules: &Rules) {
    each_part(
        expr,
        &mut |part| in_subqueries(part, rules),
        &mut |select| rewrite_select(select, rules),
    );
}

pub(crate) fn rewrite_select(sel: &mut Select, rules: &Rules) {
    if let Some(with) = &mut sel.with {
        for cte in &mut with.ctes {
            rewrite_select(&mut cte.select, rules);
        }
    }
    let is_single = sel.body.compounds.is_empty();
    let mut none = Vec::new();
    let order = if is_single {
        &mut sel.order_by
    } else {
        &mut none
    };
    rewrite_one(&mut sel.body.select, order, rules);
    for compound in &mut sel.body.compounds {
        rewrite_one(&mut compound.select, &mut Vec::new(), rules);
    }
}

fn rewrite_one(one: &mut OneSelect, order_by: &mut Vec<SortedColumn>, rules: &Rules) {
    let OneSelect::Select {
        distinctness,
        columns,
        from,
        where_clause,
        group_by,
        ..
    } = one
    else {
        return;
    };
    let mut scope = Scope { tables: Vec::new() };
    if let Some(from) = from {
        collect(from, rules, &mut scope);
        if !scope.tables.is_empty() {
            expand_stars(columns, from, &scope);
        }
    }
    let has_star = columns.iter().any(|c| match c {
        ResultColumn::Star => true,
        ResultColumn::TableStar(name) => scope.tables.iter().any(|t| t.is_named(name.as_str())),
        ResultColumn::Expr(..) => false,
    });
    // The searches come first: the functions have to know them.
    let of_where = where_clause
        .as_mut()
        .map(|w| scope.rewrite_condition(w, rules))
        .unwrap_or_default();
    let mut of_joins = Vec::new();
    for join in from.iter_mut().flat_map(|from| &mut from.joins) {
        of_joins.push(match &mut join.constraint {
            Some(JoinConstraint::On(on)) => scope.rewrite_condition(on, rules),
            _ => Vec::new(),
        });
    }
    if scope
        .tables
        .iter()
        .any(|t| t.any.is_some() && !t.queries.is_empty())
    {
        // (The table is read by the search that all rows need, and the other one is a function.)
        let refused = call("match", vec![number(1), number(1)]);
        *where_clause = Some(Box::new(match where_clause.take() {
            None => refused,
            Some(rest) => and(refused, Expr::Parenthesized(vec![rest])),
        }));
    }
    let is_open = |t: &Binding| t.meta.contentless.is_some() || t.meta.packs.is_some();
    if scope.tables.iter().any(is_open) {
        let mut texts: Vec<String> = columns.iter().map(ToString::to_string).collect();
        texts.extend(where_clause.iter().map(ToString::to_string));
        texts.extend(order_by.iter().map(|term| term.expr.to_string()));
        if let Some(group) = group_by {
            texts.extend(group.exprs.iter().map(ToString::to_string));
            texts.extend(group.having.iter().map(ToString::to_string));
        }
        let names = texts.iter().flat_map(|text| {
            let all = crate::compat::tokens(text.as_bytes()).into_iter();
            all.map(|token| token.name(text.as_bytes()))
        });
        let names: Vec<String> = names.collect();
        for table in &mut scope.tables {
            let functions = ["snippet".to_string(), "offsets".to_string()];
            let mut all = table.meta.columns.iter().chain(&functions);
            let is_named = |c: &String| names.iter().any(|name| name.eq_ignore_ascii_case(c));
            // (A join can merge columns of `*`.)
            table.reads_texts = has_star || all.any(is_named);
        }
    }
    order_like_sqlite(
        columns,
        from.as_ref(),
        (group_by.is_some(), distinctness.is_some()),
        order_by,
        &mut scope,
        rules,
    );
    if let Some(from) = from {
        let late = read_tables(from, rules, has_star, &mut scope, &of_where);
        // A search for what a later table has: each row is compared.
        for at in late {
            let condition = scope.tables[at].is_found(&scope.tables[at].queries);
            let rest = where_clause.take();
            *where_clause = Some(Box::new(match rest {
                None => condition,
                Some(rest) => and(condition, Expr::Parenthesized(vec![rest])),
            }));
        }
        // A row that a LEFT JOIN makes up isn't found.
        for at in of_where {
            if !is_left_joined(from, &scope.tables[at].alias) {
                continue;
            }
            if let Some(rest) = where_clause.take() {
                let is_there = Expr::NotNull(Box::new(scope.tables[at].rowid()));
                let rest = Expr::Parenthesized(vec![rest]);
                *where_clause = Some(Box::new(and(is_there, rest)));
            }
        }
        for join in &mut from.joins {
            if let Some(JoinConstraint::On(on)) = &mut join.constraint {
                scope.rewrite(on, rules);
            }
        }
    }
    if let Some(w) = where_clause {
        scope.rewrite(w, rules);
    }
    for column in columns.iter_mut() {
        if let ResultColumn::Expr(e, alias) = column {
            let before = (**e).clone();
            scope.rewrite(e, rules);
            if alias.is_none() && **e != before {
                keep_name(alias, &before, &scope);
            }
        }
    }
    if let Some(group) = group_by {
        group.exprs.iter_mut().for_each(|e| scope.rewrite(e, rules));
        if let Some(having) = &mut group.having {
            scope.rewrite(having, rules);
        }
    }
    for term in order_by {
        scope.rewrite(&mut term.expr, rules);
    }
    let _ = of_joins;
}

/// A column that is `rank` keeps its name. (The text of a call is its name already.)
fn keep_name(alias: &mut Option<As>, before: &Expr, scope: &Scope) {
    if let Some((_, column)) = column_of(before).filter(|_| scope.hidden(before).is_some()) {
        *alias = Some(As::ReplacedColumnName(name(column)));
    }
}

/// Which way a table is read: as the statement orders the rows by the rowid, or else as its index
/// is. (`fts3BestIndexMethod()`, `fts5BestIndexMethod()`)
fn order_like_sqlite(
    columns: &[ResultColumn],
    from: Option<&FromClause>,
    (is_grouped, is_distinct): (bool, bool),
    order_by: &mut Vec<SortedColumn>,
    scope: &mut Scope,
    rules: &Rules,
) {
    let is_single = from.is_some_and(|from| from.joins.is_empty());
    let ([table], true, false) = (&mut scope.tables[..], is_single, is_grouped) else {
        return;
    };
    let is_aggregate = columns.iter().any(
        |column| matches!(column, ResultColumn::Expr(e, _) if crate::joins::aggregates(rules, e)),
    );
    if let [term] = &order_by[..] {
        let by = ordered_by(&term.expr, columns);
        let descends = term.order == Some(SortOrder::Desc);
        let is_plain = term.nulls.is_none() && !is_distinct && !is_aggregate;
        if table.is_rowid(by) {
            table.descends = descends;
            if is_plain && table.searches() {
                order_by.clear();
                return;
            }
        } else if is_plain && table.searches() && table.is_rank(by) {
            // (The functions are called for one row after the other in this order.)
            (table.descends, table.is_ranked) = (descends, true);
            order_by.clear();
            return;
        }
    }
    if order_by.is_empty() && table.meta.descends && !is_aggregate {
        order_by.push(SortedColumn {
            expr: Box::new(table.rowid()),
            order: Some(SortOrder::Desc),
            nulls: None,
        });
    }
}

/// What a term of `ORDER BY` stands for: the number or the name of a column of the result, or
/// itself.
fn ordered_by<'a>(term: &'a Expr, columns: &'a [ResultColumn]) -> &'a Expr {
    if let Expr::Literal(Literal::Numeric(number)) = term {
        let at = number.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
        return match at.and_then(|at| columns.get(at)) {
            Some(ResultColumn::Expr(expr, _)) => expr,
            _ => term,
        };
    }
    let Some((None, own)) = column_of(term) else {
        return term;
    };
    let named = columns.iter().find_map(|column| match column {
        ResultColumn::Expr(expr, Some(As::As(name) | As::Elided(name)))
            if name.as_str().eq_ignore_ascii_case(own) =>
        {
            Some(&**expr)
        }
        _ => None,
    });
    named.unwrap_or(term)
}

fn is_left_joined(from: &FromClause, alias: &str) -> bool {
    from.joins.iter().any(|join| {
        let is_left = matches!(&join.operator, JoinOperator::TypedJoin(Some(of))
            if of.contains(JoinType::LEFT));
        is_left && name_of(&join.table).is_some_and(|n| n.as_str().eq_ignore_ascii_case(alias))
    })
}

/// The name that a statement has for a table.
fn name_of(table: &SelectTable) -> Option<Name> {
    match table {
        SelectTable::Table(_, Some(As::As(name) | As::Elided(name)), _)
        | SelectTable::TableCall(_, _, Some(As::As(name) | As::Elided(name)), _)
        | SelectTable::Select {
            alias: Some(As::As(name) | As::Elided(name)),
            ..
        } => Some(name.clone()),
        SelectTable::Table(name, None, _) | SelectTable::TableCall(name, _, None, _) => {
            Some(name.name.clone())
        }
        _ => None,
    }
}

/// Writes the columns of full-text tables in place of `*`, which has no `rowid`. Nothing is done
/// where a table has no name, or a join makes one column of two.
fn expand_stars(columns: &mut Vec<ResultColumn>, from: &FromClause, scope: &Scope) {
    let is_star = |c: &ResultColumn| matches!(c, ResultColumn::Star | ResultColumn::TableStar(_));
    let merges = |join: &JoinedSelectTable| {
        let of = match &join.operator {
            JoinOperator::TypedJoin(Some(of)) => of.contains(JoinType::NATURAL),
            _ => false,
        };
        of || matches!(join.constraint, Some(JoinConstraint::Using(_)))
    };
    if !columns.iter().any(is_star) || from.joins.iter().any(merges) {
        return;
    }
    let tables = std::iter::once(&from.select).chain(from.joins.iter().map(|join| &join.table));
    let Some(names) = tables.map(|t| name_of(t)).collect::<Option<Vec<Name>>>() else {
        return;
    };
    let of_table = |name: &Name| -> Vec<ResultColumn> {
        let is = |b: &&Binding| b.alias.eq_ignore_ascii_case(name.as_str());
        let Some(binding) = scope.tables.iter().find(is) else {
            return vec![ResultColumn::TableStar(name.clone())];
        };
        let column = |column: &String| {
            let column = Name::exact(column.clone());
            let of = Expr::Qualified(name.clone(), column.clone());
            ResultColumn::Expr(Box::new(of), Some(As::As(column)))
        };
        binding.meta.columns.iter().map(column).collect()
    };
    let expanded = std::mem::take(columns)
        .into_iter()
        .flat_map(|column| match &column {
            ResultColumn::Star => names.iter().flat_map(of_table).collect(),
            ResultColumn::TableStar(name) => of_table(name),
            _ => vec![column],
        });
    *columns = expanded.collect();
}

fn collect(from: &mut FromClause, rules: &Rules, scope: &mut Scope) {
    let joins = from.joins.iter_mut().map(|join| &mut join.table);
    for table in std::iter::once(&mut from.select).chain(joins) {
        let alias = table_alias(table);
        match &mut **table {
            SelectTable::Table(of, ..) => {
                bind(of, None, alias, rules, scope);
            }
            SelectTable::TableCall(of, args, ..) => {
                let (of, args) = (of.clone(), args.clone());
                bind(&of, Some(args), alias, rules, scope);
            }
            SelectTable::Select { select, .. } => rewrite_select(select, rules),
            SelectTable::Sub(inside, _) => {
                let mut inner = Scope { tables: Vec::new() };
                collect(inside, rules, &mut inner);
                read_tables(inside, rules, false, &mut inner, &[]);
            }
        }
    }
}

fn table_alias(table: &SelectTable) -> Option<String> {
    name_of(table).map(|name| name.as_str().to_string())
}

/// Adds the table `of`, if it is a full-text table. The arguments of a call are searches:
/// `t('word', 'bm25(10)')`.
fn bind(
    of: &QualifiedName,
    args: Option<Vec<Box<Expr>>>,
    alias: Option<String>,
    rules: &Rules,
    scope: &mut Scope,
) {
    let database = of.namespace.as_ref().map(|n| n.as_str());
    let Some(meta) = rules.vtab_meta(database, of.name.as_str()) else {
        return;
    };
    let alias = alias.unwrap_or_else(|| meta.name.clone());
    let mut binding = Binding::new(alias, meta, database, Some(rules), false);
    let mut args = args.into_iter().flatten();
    if let Some(query) = args.next() {
        if binding.is_fts5() {
            binding.queries.push((-1, *query));
            binding.rank = args.next().map(|rank| *rank);
        } else {
            // (The column with the name of the table never is equal to anything.)
            binding.queries.push((-1, Expr::Literal(Literal::Null)));
        }
    }
    scope.tables.push(binding);
}

/// Whether `expr` can read one of `tables`.
fn reads(expr: &Expr, tables: &[Name]) -> bool {
    let mut expr = expr.clone();
    let mut found = false;
    let _ = tc::walk_expr_mut(&mut expr, &mut |e: &mut Expr| {
        found |= match e {
            Expr::Id(_) | Expr::Name(_) | Expr::Subquery(_) | Expr::Exists(_) => !tables.is_empty(),
            Expr::InSelect { .. } => !tables.is_empty(),
            Expr::Qualified(of, _) => {
                let is = |name: &Name| name.as_str().eq_ignore_ascii_case(of.as_str());
                tables.iter().any(is)
            }
            _ => false,
        };
        Ok(tc::WalkControl::Continue)
    });
    found
}

/// Whether `expr` names a column of one of `tables`, outside of queries in it.
fn names_one_of(expr: &Expr, tables: &[Name]) -> bool {
    let mut expr = expr.clone();
    let mut found = false;
    let _ = tc::walk_expr_mut(&mut expr, &mut |e: &mut Expr| {
        if let Expr::Qualified(of, _) = e {
            let is = |name: &Name| name.as_str().eq_ignore_ascii_case(of.as_str());
            found |= tables.iter().any(is);
        }
        Ok(tc::WalkControl::Continue)
    });
    found
}

/// Puts the tables behind them in place of the full-text tables. Returns those whose searches
/// depend on a later table.
fn read_tables(
    from: &mut FromClause,
    rules: &Rules,
    has_star: bool,
    scope: &mut Scope,
    of_where: &[usize],
) -> Vec<usize> {
    let _ = of_where;
    // Whether a table can't change its place.
    let is_fixed = |join: &JoinedSelectTable| {
        let fixed = JoinType::CROSS | JoinType::OUTER;
        matches!(&join.operator, JoinOperator::TypedJoin(Some(of)) if of.intersects(fixed))
    };
    let is_kept: Vec<bool> = std::iter::once(false)
        .chain(from.joins.iter().map(is_fixed))
        .collect();
    let joined = from.joins.iter().map(|join| name_of(&join.table));
    let names: Vec<Option<Name>> = std::iter::once(name_of(&from.select))
        .chain(joined)
        .collect();
    let mut late = Vec::new();
    let joins = from.joins.iter_mut().map(|join| &mut join.table);
    let mut next = 0;
    for (place, table) in std::iter::once(&mut from.select).chain(joins).enumerate() {
        let of = match &**table {
            SelectTable::Table(of, ..) | SelectTable::TableCall(of, ..) => of.clone(),
            _ => continue,
        };
        let database = of.namespace.as_ref().map(|n| n.as_str());
        if rules.vtab_meta(database, of.name.as_str()).is_none() {
            continue;
        }
        let Some(binding) = scope.tables.get_mut(next) else {
            break;
        };
        // (`SQLite` begins with the table that is searched, where nothing forbids that, and then
        // it doesn't know what the others have.)
        let others = names.iter().enumerate().filter(|(at, _)| *at != place);
        let others: Vec<Name> = others.filter_map(|(_, name)| name.clone()).collect();
        let needs_others = |text: &Expr| names_one_of(text, &others);
        if !is_kept[place]
            && binding.language.as_ref().is_some_and(needs_others)
            && !binding.queries.iter().any(|(_, text)| needs_others(text))
        {
            binding.language = None;
        }
        let after: Vec<Name> = names[place + 1..].iter().flatten().cloned().collect();
        let texts = binding.queries.iter().map(|(_, text)| text);
        let depends = texts
            .chain(&binding.language)
            .any(|text| reads(text, &after));
        if depends {
            late.push(next);
        }
        next += 1;
        let searches = !binding.queries.is_empty() && !depends;
        **table = read_table(binding, &of, rules, has_star, searches);
    }
    late
}

/// The query for the rows of a full-text table, or for those that its searches find.
fn read_table(
    binding: &Binding,
    of: &QualifiedName,
    rules: &Rules,
    has_star: bool,
    searches: bool,
) -> SelectTable {
    const FOUND: &str = "__ferric_found";
    const CONTENT: &str = "__ferric_content";
    let meta = &binding.meta;
    let nowhere = meta.contentless.map(|_| match meta.engine {
        VTabEngine::Fts5 => Expr::Literal(Literal::Null),
        // (To read the texts is a mistake. The engine reads all columns of a query in FROM.)
        VTabEngine::Fts3 | VTabEngine::Fts4 if searches && binding.reads_texts => {
            call(AUXILIARY, vec![string("SQL logic error")])
        }
        VTabEngine::Fts3 | VTabEngine::Fts4 => Expr::Literal(Literal::Null),
    });
    let behind = |column: &str| {
        Box::new(if searches {
            Expr::Qualified(name(CONTENT), name(column))
        } else {
            Expr::Id(name(column))
        })
    };
    let named =
        |expr: Box<Expr>, column: &str| ResultColumn::Expr(expr, Some(As::As(name(column))));
    let mut columns: Vec<ResultColumn> = Vec::new();
    for (column, own) in meta.columns.iter().zip(&meta.backing_cols) {
        let value = match (&nowhere, &meta.packs) {
            (Some(nowhere), _) => Box::new(nowhere.clone()),
            (None, Some((_, unpack))) if binding.reads_texts => {
                Box::new(call(unpack, vec![behind(own)]))
            }
            (None, _) => behind(own),
        };
        columns.push(named(value, column));
    }
    if !has_star {
        let rowid = || {
            if searches {
                Box::new(Expr::Qualified(name(FOUND), name("id")))
            } else if meta.why_not_listed().is_some() {
                Box::new(Expr::Literal(Literal::Null))
            } else {
                behind(&meta.rowid_col)
            }
        };
        columns.push(named(rowid(), tc::schema::ROW_ID_COLUMN));
        let has = |column: &str| meta.columns.iter().any(|c| c.eq_ignore_ascii_case(column));
        if !has("docid") {
            columns.push(named(rowid(), "docid"));
        }
        if !binding.is_fts5() {
            let value = match &meta.language {
                None => number(0),
                Some((_, own)) if meta.contentless.is_none() => behind(own),
                Some(_) => match &binding.language {
                    None => number(0),
                    Some(language) => Box::new(call(LANGUAGE, vec![Box::new(language.clone())])),
                },
            };
            columns.push(named(value, meta.language_name()));
        }
        if !has(&meta.name) {
            columns.push(named(Box::new(Expr::Literal(Literal::Null)), &meta.name));
        }
    }
    let mut namespace = of.namespace.clone();
    if meta.foreign_content && namespace.is_none() {
        // (Another database can have a table of this name too.)
        namespace = rules.database_of(&meta.name).map(Name::exact);
    }
    let content = SelectTable::Table(
        QualifiedName {
            namespace,
            name: name(&meta.backing_table),
            alias: None,
        },
        searches.then(|| As::As(name(CONTENT))),
        None,
    );
    let found = binding.rows(binding.query(&binding.queries), Some(FOUND));
    if let (false, Some(why)) = (searches, meta.why_not_listed()) {
        let mut rows = select(columns, None);
        if let OneSelect::Select { where_clause, .. } = &mut rows.body.select {
            *where_clause = Some(Box::new(call(AUXILIARY, vec![string(&why)])));
        }
        return SelectTable::Select {
            select: rows,
            alias: Some(As::As(name(&binding.alias))),
            lateral: false,
            set_operation_input: false,
            stands_for_table: true,
        };
    }
    let from = if searches && meta.contentless.is_some() {
        FromClause {
            select: Box::new(found),
            joins: Vec::new(),
        }
    } else if searches {
        let is_row = Expr::Binary(
            behind(&meta.rowid_col),
            Operator::Equals,
            Box::new(Expr::Qualified(name(FOUND), name("id"))),
        );
        FromClause {
            select: Box::new(found),
            joins: vec![JoinedSelectTable {
                operator: JoinOperator::TypedJoin(Some(JoinType::LEFT | JoinType::OUTER)),
                table: Box::new(content),
                constraint: Some(JoinConstraint::On(Box::new(is_row))),
            }],
        }
    } else {
        FromClause {
            select: Box::new(content),
            joins: Vec::new(),
        }
    };
    SelectTable::Select {
        select: select(columns, Some(from)),
        alias: Some(As::As(name(&binding.alias))),
        lateral: searches,
        set_operation_input: false,
        stands_for_table: true,
    }
}
