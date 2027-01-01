// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The order of the rows of a join.
//!
//! Without an index the engine joins with a hash table: the rows come in the
//! order of the table it looks up, those without a partner at the end.
//! `SQLite` goes through one table and takes the rows of the next one from an
//! index it makes. No standard promises an order without `ORDER BY`, but
//! programs take the first row. So a statement with a hash join is prepared
//! again, in one of two ways:
//! - With an `ORDER BY` that names `SQLite`'s order: the rowid of the first
//!   table, then for each further one the columns of that index and its rowid.
//!   This reads all rows before the first one comes, so it is for queries that
//!   have no more rows than their tables ([`Sources::bounded`]) and no `LIMIT`.
//! - So that the engine makes such an index too ([`Order::streams`]): up to three
//!   times the time of the hash table, but it stops with the last row asked for
//!   and keeps none of them.
//!
//! Which table is the first follows the main rules of `where.c`; where
//! they don't foresee its choice, the order is another one, as it was before.

use crate::dialect::{self, Object, Rules};
use crate::rewrite::{visit, visit_select, Visit};
use std::collections::BTreeSet;
use std::sync::Arc;
use turso_core as tc;
use turso_core::ast::{
    As, CreateTableBody, Expr, FromClause, InsertBody, JoinConstraint, JoinOperator, JoinType,
    Name, OneSelect, Operator, ResultColumn, Select, SelectTable, SortedColumn, Stmt,
};
use turso_core::{walk_expr, walk_expr_mut, CollationSeq, NamespaceId, WalkControl};

/// At the end of a statement: read with [`in_order`].
pub(crate) const MARK: &str = "\n/*\u{1}in order*/";

/// Aggregates whose result depends on the order of the rows.
const ORDERED: [&str; 4] = [
    "group_concat",
    "string_agg",
    "json_group_array",
    "json_group_object",
];
const AGGREGATES: [&str; 6] = ["count", "sum", "total", "avg", "min", "max"];

/// Whether `e` has an aggregate of its query.
pub(crate) fn aggregates(rules: &Rules, e: &Expr) -> bool {
    let mut is_found = false;
    let _ = walk_expr(e, &mut |part: &Expr| {
        is_found |= is_aggregate(rules, part);
        Ok(WalkControl::Continue)
    });
    is_found
}

/// Whether `e` is a call of an aggregate.
pub(crate) fn is_aggregate(rules: &Rules, e: &Expr) -> bool {
    is_one_of(rules, e, &AGGREGATES) || is_one_of(rules, e, &ORDERED)
}

/// Whether `e` is a call of one of `names` or of an aggregate of the application.
fn is_one_of(rules: &Rules, e: &Expr, names: &[&str]) -> bool {
    match e {
        Expr::FunctionCall {
            name,
            args,
            filter_over,
            ..
        } => {
            let name = name.as_str();
            let single =
                !matches!(name.to_ascii_lowercase().as_str(), "min" | "max") || args.len() == 1;
            filter_over.over_clause.is_none()
                && ((single && names.iter().any(|n| name.eq_ignore_ascii_case(n)))
                    || rules.has_aggregate(name, args.len()))
        }
        Expr::FunctionCallStar { filter_over, .. } => filter_over.over_clause.is_none(),
        _ => false,
    }
}

/// Gives the queries of `stmt` `SQLite`'s order; whether there was any to
/// give it to.
pub(crate) fn in_order(stmt: &mut Stmt, rules: &Rules) -> bool {
    struct Withs(Vec<String>);
    impl Visit for Withs {
        fn query(&mut self, s: &mut Select) {
            for cte in s.with.iter().flat_map(|w| &w.ctes) {
                self.0.push(cte.tbl_name.as_str().to_string());
            }
        }
    }
    let Some(conn) = rules.connection() else {
        return false;
    };
    let mut withs = Withs(Vec::new());
    visit(stmt, &mut withs);
    let mut order = Order {
        conn,
        rules,
        withs: withs.0,
        changed: false,
    };
    match stmt {
        Stmt::Select(select)
        | Stmt::Insert {
            body: InsertBody::Select(select, _),
            ..
        }
        | Stmt::CreateTable {
            body: CreateTableBody::AsSelect(select),
            ..
        } => order.query(select, false),
        _ => {}
    }
    order.changed
}

/// Whether `stmt` is a query with an `ORDER BY`.
pub(crate) fn is_ordered(stmt: &Stmt) -> bool {
    matches!(stmt, Stmt::Select(select) if !select.order_by.is_empty())
}

struct Order<'a> {
    conn: Arc<tc::Connection>,
    rules: &'a Rules,
    /// The names of common table expressions.
    withs: Vec<String>,
    changed: bool,
}

/// A table of a `FROM` clause.
struct Source {
    /// What qualifies its columns.
    name: Name,
    object: Object,
    /// `LEFT JOIN`.
    left: bool,
    /// It comes after all tables before it: `LEFT` and `CROSS JOIN`.
    fixed: bool,
    /// The columns with a unique index of their own.
    unique: Vec<usize>,
}

/// A column of a source; none is its rowid.
type Column = (usize, Option<usize>);

struct Sources(Vec<Source>);

impl Order<'_> {
    /// Gives the rows of `select` their order; `limited` where not all of them
    /// may be asked for.
    fn query(&mut self, select: &mut Select, limited: bool) {
        if !select.body.compounds.is_empty() {
            return;
        }
        let plain = select.order_by.is_empty();
        let limited = plain && (limited || select.limit.is_some());
        let OneSelect::Select {
            distinctness,
            columns,
            from,
            where_clause,
            group_by,
            window_clause,
        } = &mut select.body.select
        else {
            return;
        };
        let mut aggregates = group_by.is_some();
        let mut windows = !window_clause.is_empty();
        for column in columns.iter_mut() {
            if let ResultColumn::Expr(e, _) = column {
                let _ = walk_expr_mut(e, &mut |e: &mut Expr| {
                    if let Expr::Subquery(inner) = e {
                        self.query(inner, true);
                    }
                    aggregates |=
                        self.is_aggregate(e, &AGGREGATES) || self.is_aggregate(e, &ORDERED);
                    windows |= matches!(
                        e,
                        Expr::FunctionCall { filter_over, .. }
                        | Expr::FunctionCallStar { filter_over, .. }
                            if filter_over.over_clause.is_some()
                    );
                    Ok(WalkControl::Continue)
                });
            }
        }
        let Some(from) = from else { return };
        if from.joins.is_empty() && plain && !aggregates && where_clause.is_none() {
            // The rows of another query as they come.
            match &mut *from.select {
                SelectTable::Select { select, .. } => return self.query(select, limited),
                SelectTable::Table(q, _, _) if q.namespace.is_none() => {
                    let own = select.with.iter_mut().flat_map(|w| &mut w.ctes);
                    let named = |n: &Name| n.as_str().eq_ignore_ascii_case(q.name.as_str());
                    if let Some(cte) = own.into_iter().find(|c| named(&c.tbl_name)) {
                        return self.query(&mut cte.select, limited);
                    }
                }
                _ => {}
            }
        }
        // A window sorts by itself, and DISTINCT is done before the sorting.
        if windows || distinctness.is_some() {
            return;
        }
        let Some((keys, bounded)) = self.keys(select) else {
            return;
        };
        if plain && (!bounded || (limited && !aggregates)) {
            self.streams(select);
            return;
        }
        if !aggregates {
            select.order_by.extend(keys);
            self.changed = true;
            return;
        }
        if let OneSelect::Select { columns, .. } = &mut select.body.select {
            for column in columns {
                let ResultColumn::Expr(e, _) = column else {
                    continue;
                };
                let _ = walk_expr_mut(e, &mut |e: &mut Expr| {
                    if self.is_aggregate(e, &ORDERED) {
                        if let Expr::FunctionCall {
                            order_by,
                            distinctness: None,
                            ..
                        } = e
                        {
                            if order_by.is_empty() {
                                order_by.clone_from(&keys);
                                self.changed = true;
                            }
                        }
                    }
                    Ok(WalkControl::Continue)
                });
            }
        }
    }

    /// Makes the engine join without a hash table. It makes an index for `IS`,
    /// so `a = b` gets `a IS b AND a IS NOT NULL`.
    fn streams(&mut self, select: &mut Select) {
        struct Joins(bool);
        impl Visit for Joins {
            fn select(&mut self, s: &mut OneSelect) {
                let OneSelect::Select {
                    from: Some(from),
                    where_clause,
                    ..
                } = s
                else {
                    return;
                };
                let mut tables = Vec::new();
                table_names(from, &mut tables);
                self.0 |= on_terms(from, &tables);
                if let Some(e) = where_clause {
                    self.0 |= equal_columns(e, &tables);
                }
            }
        }
        let mut joins = Joins(false);
        visit_select(select, &mut joins);
        self.changed |= joins.0;
    }

    fn is_aggregate(&self, e: &Expr, names: &[&str]) -> bool {
        is_one_of(self.rules, e, names)
    }

    /// The tables of `from`, if they are all ordinary ones.
    fn sources(&self, from: &FromClause) -> Option<Sources> {
        let joined = from.joins.iter().map(|j| (&j.table, Some(j.operator)));
        let mut sources: Vec<Source> = Vec::new();
        for (table, operator) in std::iter::once((&from.select, None)).chain(joined) {
            let kind = match operator {
                Some(JoinOperator::TypedJoin(Some(kind))) => kind,
                _ => JoinType::INNER,
            };
            let SelectTable::Table(q, alias, _) = &**table else {
                return None;
            };
            let known = |n: &String| n.eq_ignore_ascii_case(q.name.as_str());
            if kind.contains(JoinType::RIGHT)
                || (q.namespace.is_none() && self.withs.iter().any(known))
            {
                return None;
            }
            let database = q.namespace.as_ref().map(Name::as_str);
            let object = dialect::find(&self.conn, database, q.name.as_str())?;
            object.rowid.as_ref()?;
            object.table.as_ref()?.btree()?;
            let name = match alias {
                Some(As::As(n) | As::Elided(n)) => n.clone(),
                _ => q.name.clone(),
            };
            let same = |s: &Source| s.name.as_str().eq_ignore_ascii_case(name.as_str());
            if sources.iter().any(same) {
                return None;
            }
            let unique = self.conn.with_schema(object.id, |schema| {
                let indexes = schema.get_indices(NamespaceId::ROOT, &object.name);
                let alone = indexes.filter(|i| {
                    i.unique
                        && i.where_clause.is_none()
                        && i.columns.iter().all(|c| c.expr.is_none())
                });
                let one = |i: &Arc<tc::schema::Index>| match &i.columns[..] {
                    [c] => Some(c.pos_in_table),
                    _ => None,
                };
                alone.filter_map(one).collect()
            });
            sources.push(Source {
                name,
                object,
                left: kind.contains(JoinType::LEFT),
                fixed: kind.intersects(JoinType::LEFT | JoinType::CROSS),
                unique,
            });
        }
        Some(Sources(sources))
    }

    /// What sorts the rows of a query of several tables as `SQLite` finds
    /// them, and whether that is [`Sources::bounded`].
    fn keys(&self, select: &Select) -> Option<(Vec<SortedColumn>, bool)> {
        let OneSelect::Select {
            from: Some(from),
            where_clause,
            ..
        } = &select.body.select
        else {
            return None;
        };
        let mut sources = self.sources(from)?;
        if sources.0.len() == 1 && !where_clause.as_deref().is_some_and(has_exists) {
            return None;
        }
        // The terms, with the outer join they belong to.
        let mut terms: Vec<(&Expr, Option<usize>)> = Vec::new();
        if let Some(e) = where_clause {
            conjuncts(e, &mut |e| terms.push((e, None)));
        }
        let mut pairs: Vec<(Column, Column)> = Vec::new();
        for (i, join) in from.joins.iter().enumerate() {
            let i = i + 1;
            match &join.constraint {
                Some(JoinConstraint::On(e)) => {
                    let of = sources.0[i].left.then_some(i);
                    conjuncts(e, &mut |e| terms.push((e, of)));
                }
                Some(JoinConstraint::Using(names)) => {
                    for name in names {
                        let place = |s: usize| sources.column(s, name.as_str()).map(|c| (s, c));
                        if let (Some(own), Some(other)) = (place(i), (0..i).find_map(place)) {
                            pairs.push((other, own));
                        }
                    }
                }
                None => {}
            }
        }
        sources.reduce(&terms);
        for (e, _) in &terms {
            if let Expr::Binary(l, Operator::Equals | Operator::Is, r) = e {
                if let (Some(l), Some(r)) = (sources.side(l), sources.side(r)) {
                    if l.0 != r.0 {
                        pairs.push((l, r));
                    }
                }
            }
        }
        let filters: Vec<usize> = (0..sources.0.len())
            .map(|i| {
                let counts = |(e, of): &&(&Expr, Option<usize>)| {
                    of.is_none_or(|j| !sources.0[j].left) && sources.only(e) == Some(i)
                };
                terms.iter().filter(counts).count()
            })
            .collect();
        let used = sources.used(select);
        let order = sources.nested(&pairs, &filters);
        let bounded = sources.bounded(&pairs, &order);
        Some((self.sorted(&sources, &pairs, &order, &used), bounded))
    }

    fn sorted(
        &self,
        sources: &Sources,
        pairs: &[(Column, Column)],
        order: &[usize],
        used: &BTreeSet<(usize, usize)>,
    ) -> Vec<SortedColumn> {
        let mut keys = Vec::new();
        let mut placed: Vec<usize> = Vec::new();
        for &i in order {
            let source = &sources.0[i];
            if !sources.found_by_key(pairs, i, &placed) {
                let own: Vec<Option<usize>> = pairs
                    .iter()
                    .filter_map(|(l, r)| match (l, r) {
                        (own, other) | (other, own) if own.0 == i && placed.contains(&other.0) => {
                            Some(own.1)
                        }
                        _ => None,
                    })
                    .collect();
                if !own.is_empty() && !self.has_index(source, &own) {
                    let columns = used.iter().filter(|(s, _)| *s == i).map(|(_, c)| *c);
                    for c in columns.filter(|c| !own.contains(&Some(*c))) {
                        keys.extend(source.column(c));
                    }
                }
                keys.push(source.rowid());
            }
            placed.push(i);
        }
        let sorted = |expr| SortedColumn {
            expr: Box::new(expr),
            order: None,
            nulls: None,
        };
        keys.into_iter().map(sorted).collect()
    }

    /// Whether an index starts with one of `columns`.
    fn has_index(&self, source: &Source, columns: &[Option<usize>]) -> bool {
        self.conn.with_schema(source.object.id, |schema| {
            let mut indexes = schema.get_indices(NamespaceId::ROOT, &source.object.name);
            indexes.any(|index| {
                let first = index.columns.first().filter(|c| c.expr.is_none());
                index.where_clause.is_none()
                    && first.is_some_and(|c| columns.contains(&Some(c.pos_in_table)))
            })
        })
    }
}

impl Source {
    fn qualified(&self, column: &str) -> Expr {
        Expr::Qualified(self.name.clone(), Name::exact(column.to_string()))
    }

    fn rowid(&self) -> Expr {
        let named = |n: &str| {
            let mut columns = self.object.columns.iter();
            columns.any(|(c, _)| c.eq_ignore_ascii_case(n))
        };
        match self.object.rowid.as_deref() {
            Some(alias) if alias != "ROWID" => self.qualified(alias),
            _ => {
                let free = ["rowid", "_rowid_", "oid"].into_iter().find(|n| !named(n));
                self.qualified(free.unwrap_or("rowid"))
            }
        }
    }

    /// A column by its bytes, as `SQLite` sorts it in an index it makes. The
    /// column that is the rowid comes with that.
    fn column(&self, column: usize) -> Option<Expr> {
        let table = self.object.table.as_ref()?;
        let c = table.columns().get(column)?;
        if c.is_rowid_alias() {
            return None;
        }
        let e = self.qualified(&self.object.columns.get(column)?.0);
        Some(if c.collation() == CollationSeq::BINARY {
            e
        } else {
            Expr::Collate(Box::new(e), Name::exact("BINARY".to_string()))
        })
    }

    /// Whether a value of the column belongs to one row at most.
    fn is_key(&self, column: Option<usize>) -> bool {
        let Some(column) = column else { return true };
        if self.unique.contains(&column) {
            return true;
        }
        let table = self.object.table.as_ref();
        let Some(btree) = table.and_then(|t| t.btree()) else {
            return false;
        };
        let name = self.object.columns.get(column).map(|(name, _)| name);
        let alone = |columns: &[tc::schema::UniqueSetColumn]| match columns {
            [one] => name.is_some_and(|n| one.name.eq_ignore_ascii_case(n)),
            _ => false,
        };
        let columns = btree.columns();
        columns
            .get(column)
            .is_some_and(tc::schema::Column::is_rowid_alias)
            || btree.unique_sets.iter().any(|u| alone(&u.columns))
    }
}

impl Sources {
    /// The place of a column of that name; none within is the rowid.
    #[allow(clippy::option_option)]
    fn column(&self, source: usize, name: &str) -> Option<Option<usize>> {
        let object = &self.0[source].object;
        let mut columns = object.columns.iter();
        if let Some(c) = columns.position(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return Some(Some(c));
        }
        let rowid = ["rowid", "_rowid_", "oid"];
        rowid
            .iter()
            .any(|n| name.eq_ignore_ascii_case(n))
            .then_some(None)
    }

    /// The column `e` names.
    fn resolve(&self, e: &Expr) -> Option<Column> {
        match e {
            Expr::Qualified(t, c) | Expr::DoublyQualified(_, t, c) => {
                let named = |s: &Source| s.name.as_str().eq_ignore_ascii_case(t.as_str());
                let source = self.0.iter().position(named)?;
                Some((source, self.column(source, c.as_str())?))
            }
            Expr::Id(n) | Expr::Name(n) => (0..self.0.len()).find_map(|s| {
                let column = self.column(s, n.as_str())?;
                column.map(|c| (s, Some(c)))
            }),
            _ => None,
        }
    }

    /// The columns in `e`; none with a query in it.
    fn columns(&self, e: &Expr) -> Option<Vec<Column>> {
        let mut found = Vec::new();
        let mut query = false;
        let _ = walk_expr(e, &mut |e: &Expr| {
            query |= matches!(
                e,
                Expr::Exists(_) | Expr::Subquery(_) | Expr::InSelect { .. }
            );
            found.extend(self.resolve(e));
            Ok(WalkControl::Continue)
        });
        (!query).then_some(found)
    }

    /// The one source `e` reads.
    fn only(&self, e: &Expr) -> Option<usize> {
        let columns = self.columns(e)?;
        let first = columns.first()?.0;
        columns.iter().all(|c| c.0 == first).then_some(first)
    }

    /// One side of `=`: its column, or for more than a column one that is no
    /// key.
    fn side(&self, e: &Expr) -> Option<Column> {
        match e {
            Expr::Parenthesized(one) if one.len() == 1 => self.side(&one[0]),
            Expr::Collate(e, _) => self.side(e),
            _ => self
                .resolve(e)
                .or_else(|| self.only(e).map(|s| (s, Some(usize::MAX)))),
        }
    }

    /// A `LEFT JOIN` is an ordinary one where a term is never true for a
    /// row without a partner (`simplify outer joins` in `select.c`).
    fn reduce(&mut self, terms: &[(&Expr, Option<usize>)]) {
        loop {
            let mut found = None;
            for (e, of) in terms {
                if of.is_none_or(|j| !self.0[j].left) {
                    let mut reads = Vec::new();
                    self.rejects_null(e, &mut reads);
                    found = found.or(reads.into_iter().find(|s| self.0[*s].left));
                }
            }
            let Some(s) = found else { return };
            self.0[s].left = false;
            self.0[s].fixed = false;
        }
    }

    /// The sources whose NULLs make the term `e` untrue.
    fn rejects_null(&self, e: &Expr, out: &mut Vec<usize>) {
        match e {
            Expr::Parenthesized(one) if one.len() == 1 => self.rejects_null(&one[0], out),
            Expr::Binary(
                l,
                Operator::Equals
                | Operator::NotEquals
                | Operator::Less
                | Operator::LessEquals
                | Operator::Greater
                | Operator::GreaterEquals,
                r,
            ) => {
                self.strict(l, out);
                self.strict(r, out);
            }
            Expr::NotNull(e)
            | Expr::Between {
                lhs: e, not: false, ..
            }
            | Expr::InList {
                lhs: e, not: false, ..
            } => self.strict(e, out),
            Expr::Like { lhs, rhs, .. } => {
                self.strict(lhs, out);
                self.strict(rhs, out);
            }
            _ => {}
        }
    }

    /// The sources whose NULLs make `e` NULL.
    fn strict(&self, e: &Expr, out: &mut Vec<usize>) {
        match e {
            Expr::Parenthesized(one) if one.len() == 1 => self.strict(&one[0], out),
            Expr::Collate(e, _) | Expr::Unary(_, e) => self.strict(e, out),
            Expr::Binary(
                l,
                Operator::Add
                | Operator::Subtract
                | Operator::Multiply
                | Operator::Divide
                | Operator::Concat,
                r,
            ) => {
                self.strict(l, out);
                self.strict(r, out);
            }
            _ => out.extend(self.resolve(e).map(|c| c.0)),
        }
    }

    /// Whether one of `others` has the key of a row of `source`.
    fn found_by_key(&self, pairs: &[(Column, Column)], source: usize, others: &[usize]) -> bool {
        let of = |own: &Column, other: &Column| {
            own.0 == source
                && others.contains(&other.0)
                && self.0[source].is_key(own.1)
                && !self.0[other.0].is_key(other.1)
        };
        pairs.iter().any(|(l, r)| of(l, r) || of(r, l))
    }

    /// Whether the query has no more rows than its tables together: each one
    /// is joined through a key, its own or one of a table whose rows come once
    /// so far.
    fn bounded(&self, pairs: &[(Column, Column)], order: &[usize]) -> bool {
        // The tables no row of which comes twice.
        let mut once: Vec<usize> = order.first().copied().into_iter().collect();
        for (n, &i) in order.iter().enumerate().skip(1) {
            let placed = &order[..n];
            let own = pairs.iter().filter_map(|(l, r)| match (l, r) {
                (own, other) | (other, own) if own.0 == i && placed.contains(&other.0) => {
                    Some((self.0[i].is_key(own.1), other))
                }
                _ => None,
            });
            let own: Vec<(bool, &Column)> = own.collect();
            let to_one = |(_, other): &(bool, &Column)| {
                once.contains(&other.0) && self.0[other.0].is_key(other.1)
            };
            let one_each = own.iter().any(to_one);
            if own.iter().any(|(key, _)| *key) {
                once.extend(one_each.then_some(i));
            } else if one_each {
                once = vec![i];
            } else {
                return false;
            }
        }
        true
    }

    /// The order in which `SQLite` nests the tables.
    fn nested(&self, pairs: &[(Column, Column)], filters: &[usize]) -> Vec<usize> {
        let mut left: Vec<usize> = (0..self.0.len()).collect();
        let mut placed: Vec<usize> = Vec::new();
        while let Some(&next) = left.first() {
            let free: Vec<usize> = left
                .iter()
                .copied()
                .filter(|i| !self.0[*i].fixed || *i == next)
                .collect();
            let joined = |i: usize| {
                let others = |a: usize, b: usize| a == i && placed.contains(&b);
                let mut pairs = pairs.iter();
                pairs.any(|(l, r)| others(l.0, r.0) || others(r.0, l.0))
            };
            let mut inside = free.iter().copied();
            let mut inside = inside
                .find(|i| self.found_by_key(pairs, *i, &placed))
                .or_else(|| free.iter().copied().find(|i| joined(*i)));
            if inside.is_none() {
                let others =
                    |i: usize| free.iter().copied().filter(|j| *j != i).collect::<Vec<_>>();
                let first = free
                    .iter()
                    .copied()
                    .filter(|i| !self.found_by_key(pairs, *i, &others(*i)));
                // The first of those with the most conditions.
                inside = first.rev().max_by_key(|i| filters[*i]);
            }
            let i = inside.unwrap_or(next);
            left.retain(|j| *j != i);
            placed.push(i);
        }
        placed
    }

    /// The columns a query reads.
    fn used(&self, select: &Select) -> BTreeSet<(usize, usize)> {
        struct Used<'a>(&'a Sources, BTreeSet<(usize, usize)>);
        impl Used<'_> {
            fn all(&mut self, source: usize) {
                let count = self.0 .0[source].object.columns.len();
                self.1.extend((0..count).map(|c| (source, c)));
            }
        }
        impl Visit for Used<'_> {
            fn expr(&mut self, e: &mut Expr) {
                if let Some((s, Some(c))) = self.0.resolve(e) {
                    self.1.insert((s, c));
                }
            }
            fn column(&mut self, c: &mut ResultColumn) {
                match c {
                    ResultColumn::Star => (0..self.0 .0.len()).for_each(|s| self.all(s)),
                    ResultColumn::TableStar(t) => {
                        let named = |s: &Source| s.name.as_str().eq_ignore_ascii_case(t.as_str());
                        if let Some(s) = self.0 .0.iter().position(named) {
                            self.all(s);
                        }
                    }
                    ResultColumn::Expr(..) => {}
                }
            }
        }
        let mut used = Used(self, BTreeSet::new());
        visit_select(&mut select.clone(), &mut used);
        used.1
    }
}

fn conjuncts<'a>(e: &'a Expr, f: &mut dyn FnMut(&'a Expr)) {
    match e {
        Expr::Parenthesized(one) if one.len() == 1 => conjuncts(&one[0], f),
        Expr::Binary(l, Operator::And, r) => {
            conjuncts(l, f);
            conjuncts(r, f);
        }
        _ => f(e),
    }
}

fn has_exists(e: &Expr) -> bool {
    let mut found = false;
    let _ = walk_expr(e, &mut |e: &Expr| {
        found |= matches!(e, Expr::Exists(_));
        Ok(WalkControl::Continue)
    });
    found
}

/// The names the tables of a query have in its expressions, in their order.
fn table_names(from: &FromClause, names: &mut Vec<String>) {
    let joined = from.joins.iter().map(|j| &j.table);
    for table in std::iter::once(&from.select).chain(joined) {
        let (alias, name) = match &**table {
            SelectTable::Table(q, alias, _) | SelectTable::TableCall(q, _, alias, _) => {
                (alias, q.name.as_str())
            }
            SelectTable::Select { alias, .. } => (alias, ""),
            SelectTable::Sub(from, _) => {
                table_names(from, names);
                continue;
            }
        };
        names.push(match alias {
            Some(As::As(n) | As::Elided(n)) => n.as_str().to_string(),
            _ => name.to_string(),
        });
    }
}

/// [`Order::streams`] for the conditions of joins; whether it changed one.
fn on_terms(from: &mut FromClause, tables: &[String]) -> bool {
    let mut changed = false;
    if let SelectTable::Sub(from, _) = &mut *from.select {
        changed |= on_terms(from, tables);
    }
    for join in &mut from.joins {
        if let SelectTable::Sub(from, _) = &mut *join.table {
            changed |= on_terms(from, tables);
        }
        if let Some(JoinConstraint::On(e)) = &mut join.constraint {
            changed |= equal_columns(e, tables);
        }
    }
    changed
}

/// [`Order::streams`] for the terms of a condition.
fn equal_columns(e: &mut Expr, tables: &[String]) -> bool {
    /// The place of the first table a side reads; none where it isn't only
    /// columns and operators.
    fn first(e: &Expr, tables: &[String]) -> Option<usize> {
        match e {
            Expr::Id(_) => Some(tables.len()),
            // A table of the query around this one comes last.
            Expr::Qualified(t, _) | Expr::DoublyQualified(_, t, _) => Some(
                tables
                    .iter()
                    .position(|name| name.eq_ignore_ascii_case(t.as_str()))
                    .unwrap_or(tables.len() + 1),
            ),
            Expr::Literal(_) => Some(usize::MAX),
            Expr::Parenthesized(one) if one.len() == 1 => first(&one[0], tables),
            Expr::Collate(e, _) | Expr::Unary(_, e) | Expr::Cast { expr: e, .. } => {
                first(e, tables)
            }
            Expr::Binary(l, _, r) => Some(first(l, tables)?.min(first(r, tables)?)),
            _ => None,
        }
    }
    match e {
        Expr::Parenthesized(one) if one.len() == 1 => equal_columns(&mut one[0], tables),
        Expr::Binary(l, Operator::And, r) => {
            let left = equal_columns(l, tables);
            equal_columns(r, tables) || left
        }
        Expr::Binary(l, Operator::Equals, r) => {
            let (Some(left), Some(right)) = (first(l, tables), first(r, tables)) else {
                return false;
            };
            if left == usize::MAX || right == usize::MAX || (left == right && left < tables.len()) {
                return false;
            }
            let there = Expr::NotNull(if right < left { r.clone() } else { l.clone() });
            let same = Expr::Binary(std::mem::take(l), Operator::Is, std::mem::take(r));
            *e = Expr::Binary(Box::new(same), Operator::And, Box::new(there));
            true
        }
        _ => false,
    }
}
