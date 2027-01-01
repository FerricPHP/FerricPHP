// Derived from SQLite 3.45.1 src/select.c, which is in the public domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! In which order `SQLite` asks the authorizer about the queries in a query.
//!
//! It looks up all names first, which asks about columns and functions. Then it
//! codes the query, and asks once for each query in it (`SQLITE_SELECT`) and for
//! each table no column of which is read. Which those are depends on the queries
//! in FROM that it merges (`flattenSubquery()`).

/// What reads a column of a table in FROM.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Place {
    /// The result column with this number.
    Column(usize),
    #[default]
    Rest,
}

/// How a table in FROM is joined to what is at its left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Join {
    #[default]
    Inner,
    Cross,
    Outer,
}

/// A query after its names were looked up: its parts from left to right. What
/// belongs to the whole of a compound query, ORDER BY and LIMIT, is with the
/// last one.
#[derive(Clone, Debug, Default)]
pub(crate) struct Coded {
    pub arms: Vec<Arm>,
    /// Whether all parts are joined by `UNION ALL`.
    pub is_union_all: bool,
    pub is_recursive: bool,
}

/// One SELECT.
#[allow(clippy::struct_excessive_bools)] // what flattenSubquery() looks at
#[derive(Clone, Debug, Default)]
pub(crate) struct Arm {
    pub tables: Vec<Table>,
    /// The joins in parentheses in FROM: each is a query of its own.
    pub groups: usize,
    /// Which column of which table is read where. A rowid is none.
    pub reads: Vec<(Place, usize, usize)>,
    /// The queries in WHERE and ON, and then those elsewhere.
    pub in_condition: Vec<Coded>,
    pub in_rest: Vec<Coded>,
    /// The affinities of the result columns.
    pub affinities: Vec<String>,
    pub is_aggregate: bool,
    /// An aggregate function gives something else for another order of the rows.
    pub needs_order: bool,
    pub is_distinct: bool,
    pub has_window: bool,
    pub has_condition: bool,
    pub has_order: bool,
    /// Each term of ORDER BY is a result column.
    pub sorts_by_columns: bool,
    pub has_limit: bool,
    pub has_offset: bool,
    /// The result has a function or a query.
    pub is_complex: bool,
    /// `SELECT count(*) FROM ...` and nothing else.
    pub only_counts: bool,
    /// The tables with a condition that reads no other one.
    pub limited: Vec<usize>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Table {
    /// The name of the table, view or query of WITH.
    pub name: Option<String>,
    pub database: Option<String>,
    pub query: Option<Coded>,
    pub join: Join,
    pub is_virtual: bool,
    /// The number of a query of WITH, and how many use it.
    pub shared: Option<usize>,
    pub uses: usize,
    pub is_materialized: bool,
}

/// What the authorizer is asked, in the name of a view or query of WITH.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Call {
    Select(Option<String>),
    Recursive(Option<String>),
    /// Nothing of this table, of this database, is read.
    Unread(String, Option<String>, Option<String>),
}

/// The calls for `query` while it is coded, but for the first one, which comes
/// before its names are looked up.
pub(crate) fn calls(query: Coded, within: Option<String>) -> Vec<Call> {
    let mut coding = Coding::default();
    coding.query(query, within.as_ref(), true);
    coding.calls
}

#[derive(Default)]
struct Coding {
    calls: Vec<Call>,
    /// The queries of WITH that are in a table already.
    stored: Vec<usize>,
}

impl Coding {
    fn query(&mut self, query: Coded, within: Option<&String>, was_asked: bool) {
        if query.is_recursive {
            if !was_asked {
                self.calls.push(Call::Select(within.cloned()));
            }
            self.calls.push(Call::Recursive(within.cloned()));
            for arm in query.arms {
                self.chain(vec![arm], within, false);
            }
            return;
        }
        self.chain(query.arms, within, was_asked);
    }

    /// sqlite3Select() and multiSelect(): those at the left first, as a query of
    /// their own.
    fn chain(&mut self, mut arms: Vec<Arm>, within: Option<&String>, was_asked: bool) {
        if !was_asked {
            self.calls.push(Call::Select(within.cloned()));
        }
        let Some(last) = arms.pop() else {
            return;
        };
        if arms.is_empty() {
            self.arm(last, within);
        } else {
            for arm in arms.iter_mut().chain([&mut last.clone()]) {
                arm.has_order = false;
            }
            self.chain(arms, within, false);
            self.chain(vec![last], within, false);
        }
    }

    fn arm(&mut self, mut arm: Arm, within: Option<&String>) {
        for _ in 0..std::mem::take(&mut arm.groups) {
            self.calls.push(Call::Select(None));
        }
        if std::mem::take(&mut arm.has_window) {
            // sqlite3WindowRewrite(): the query without its windows is one in FROM.
            self.calls.push(Call::Select(None));
            self.arm(arm, None);
            return;
        }
        let mut at = 0;
        while at < arm.tables.len() {
            if !can_be_merged(&mut arm, at) {
                at += 1;
                continue;
            }
            self.calls.push(Call::Select(arm.tables[at].name.clone()));
            let query = arm.tables[at].query.take().unwrap_or_default();
            if query.arms.len() > 1 {
                let arms = query.arms.into_iter().map(|own| merged(&arm, at, own));
                let mut arms: Vec<Arm> = arms.collect();
                let last = arms.pop().into_iter().collect();
                self.chain(arms, within, false);
                self.chain(last, within, false);
                return;
            }
            for own in query.arms {
                arm = merged(&arm, at, own);
            }
            at = 0;
        }
        if arm.only_counts && arm.tables.len() == 1 && is_counted_by_parts(&arm.tables[0]) {
            // countOfViewOptimization(): the sum of a count for each part.
            let query = arm.tables[0].query.take().unwrap_or_default();
            for own in query.arms {
                self.chain(vec![own], within, false);
            }
            return;
        }
        let tables = std::mem::take(&mut arm.tables);
        for (at, table) in tables.iter().enumerate() {
            if let (false, Some(name)) = (arm.reads.iter().any(|read| read.1 == at), &table.name) {
                let unread = Call::Unread(name.clone(), table.database.clone(), within.cloned());
                self.calls.push(unread);
            }
            let Some(query) = &table.query else {
                continue;
            };
            // (A condition, or a column that isn't read, makes it another query.)
            let is_changed = |at: usize| {
                let own = tables[at].query.iter().flat_map(|query| &query.arms);
                let can_drop = own.clone().all(|own| !own.is_aggregate && !own.is_distinct);
                let columns = own.clone().next().map_or(0, |own| own.affinities.len());
                let is_read = |column| {
                    arm.reads
                        .iter()
                        .any(|read| (read.1, read.2) == (at, column))
                };
                arm.limited.contains(&at) || (can_drop && !(0..columns).all(is_read))
            };
            let is_same = |other: usize| {
                is_same_view(&tables[other], table) && !is_changed(other) && !is_changed(at)
            };
            let is_joined_again = (at + 1..tables.len()).any(is_same);
            if is_joined_again || !can_be_coroutine(&tables, at) {
                let is_stored = table.shared.is_some_and(|own| self.stored.contains(&own))
                    || (0..at).any(is_same);
                if is_stored {
                    continue;
                }
                self.stored.extend(table.shared);
            }
            self.query(query.clone(), table.name.as_ref(), false);
        }
        for query in arm.in_condition.into_iter().chain(arm.in_rest) {
            self.query(query, within, false);
        }
    }
}

/// flattenSubquery() and what sqlite3Select() looks at before it.
fn can_be_merged(arm: &mut Arm, at: usize) -> bool {
    let is_join = arm.tables.len() > 1;
    let is_held = arm
        .tables
        .get(1)
        .is_some_and(|table| table.join != Join::Inner);
    let (has_order, needs_order) = (arm.has_order, arm.needs_order);
    let table = &mut arm.tables[at];
    let (is_outer, is_fence) = (table.join == Join::Outer, table.is_materialized);
    let Some(query) = table.query.as_mut().filter(|query| !query.is_recursive) else {
        return false;
    };
    let (parts, is_union_all) = (query.arms.len(), query.is_union_all);
    let all_plain = query.arms.iter().all(|own| {
        !own.is_aggregate && !own.is_distinct && !own.has_window && !own.tables.is_empty()
    });
    let mut kinds = query.arms.iter().map(|own| &own.affinities);
    let first = kinds.next();
    let is_of_one_kind = kinds.all(|own| Some(own) == first);
    let Some(own) = query.arms.last_mut() else {
        return false;
    };
    if is_fence || own.is_aggregate {
        return false;
    }
    if (has_order || is_join) && !own.has_limit && !needs_order {
        own.has_order = false;
    }
    let is_simple = !(own.has_order && at == 0 && arm.is_complex && (!is_join || is_held));
    let fits_limit = !own.has_limit
        || !(arm.has_limit || is_join || arm.is_aggregate || arm.has_condition || arm.is_distinct);
    let fits_order = !own.has_order || !(has_order || arm.is_aggregate);
    let fits_outer =
        !is_outer || (own.tables.len() == 1 && !own.tables[0].is_virtual && !arm.is_distinct);
    let fits_union = parts == 1
        || (is_union_all
            && is_of_one_kind
            && !own.has_order
            && !is_outer
            && !arm.is_aggregate
            && !arm.is_distinct
            && (!has_order || arm.sorts_by_columns));
    all_plain
        && !own.has_offset
        && !arm.has_window
        && is_simple
        && fits_limit
        && fits_order
        && fits_outer
        && fits_union
}

/// `arm` with the tables of `own` in place of the one at `at`.
fn merged(arm: &Arm, at: usize, own: Arm) -> Arm {
    let mut all = arm.clone();
    let count = own.tables.len();
    let mut tables = own.tables;
    if let Some(first) = tables.first_mut() {
        first.join = arm.tables[at].join;
    }
    all.tables.splice(at..=at, tables);
    all.reads.clear();
    for (place, table, column) in &arm.reads {
        if *table != at {
            let table = if *table < at {
                *table
            } else {
                table + count - 1
            };
            all.reads.push((*place, table, *column));
            continue;
        }
        let of_column = own
            .reads
            .iter()
            .filter(|read| read.0 == Place::Column(*column));
        all.reads
            .extend(of_column.map(|read| (*place, at + read.1, read.2)));
    }
    let shifted = |table: usize| if table < at { table } else { table + count - 1 };
    let others = arm.limited.iter().filter(|table| **table != at);
    all.limited = others.map(|table| shifted(*table)).collect();
    all.limited
        .extend(own.limited.iter().map(|table| at + table));
    let rest = own.reads.iter().filter(|read| read.0 == Place::Rest);
    all.reads
        .extend(rest.map(|read| (Place::Rest, at + read.1, read.2)));
    all.in_condition.splice(0..0, own.in_condition);
    all.in_rest.extend(own.in_rest);
    all.groups += own.groups;
    all.has_condition |= own.has_condition;
    all.has_order |= own.has_order;
    all.has_limit |= own.has_limit;
    all.is_complex |= own.is_complex;
    all
}

/// fromClauseTermCanBeCoroutine()
fn can_be_coroutine(tables: &[Table], at: usize) -> bool {
    let table = &tables[at];
    if table.shared.is_some() && (table.is_materialized || table.uses > 1) {
        return false;
    }
    at == 0
        || (tables[1..=at].iter().all(|table| table.join == Join::Inner)
            && tables[..at].iter().all(|table| table.query.is_none()))
}

/// Whether the rows of a table in FROM are counted for each part of it.
fn is_counted_by_parts(table: &Table) -> bool {
    table.shared.is_none()
        && table.query.as_ref().is_some_and(|query| {
            let is_plain = |own: &Arm| !own.has_condition && !own.has_limit && !own.is_aggregate;
            query.arms.len() > 1 && query.is_union_all && query.arms.iter().all(is_plain)
        })
}

fn is_same_view(a: &Table, b: &Table) -> bool {
    a.query.is_some()
        && b.query.is_some()
        && a.name.is_some()
        && a.shared == b.shared
        && a.name == b.name
        && a.database == b.database
}
