// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `SQLite`-compatible `ORDER BY ... COLLATE <custom>` sorter (`vdbeSorterSort`).
//!
//! Turso's in-memory sorter uses Rust's `slice::sort_by`, which performs a
//! different sequence and count of comparisons than `SQLite`'s LIFO bottom-up
//! merge sort (`vdbesort.c`). For top-level `SELECT` statements whose
//! `ORDER BY` references a user-registered collation, this module strips the
//! `ORDER BY` for the underlying fetch and sorts the result rows using
//! `SQLite`'s exact bottom-up merge tree, preserving stability, value storage
//! class ordering, collation callback count, and early-abort on PHP exceptions.

use crate::beside::apart;
use crate::compat::{self, Token};
use crate::ffi::CollationFunction;
use std::cmp::Ordering;
use std::rc::Rc;
use turso_core as tc;
use turso_core::ast::{
    As, Cmd, Expr, Literal, NullsOrder, OneSelect, ResultColumn, SortOrder, Stmt,
};
use turso_core::{walk_expr, Numeric, WalkControl};
use turso_parser::parser::Parser;

/// Column reference for a single `ORDER BY` term before statement preparation.
#[derive(Clone, Debug)]
pub(crate) enum KeyTarget {
    Index(usize),
    Name(String),
}

/// One `ORDER BY` term before column resolution.
#[derive(Clone, Debug)]
pub(crate) struct SortKey {
    pub target: KeyTarget,
    /// Lower-cased collation name (`None` = `BINARY`).
    pub collation: Option<String>,
    pub desc: bool,
    pub nulls_first: bool,
}

/// Planned external-collation sort extracted from a `SELECT` statement.
#[derive(Clone, Debug)]
pub(crate) struct SortPlan {
    /// Original query without its top-level `ORDER BY` (and `LIMIT`) clause.
    pub stripped_sql: String,
    pub keys: Vec<SortKey>,
    pub limit: Option<usize>,
    pub offset: usize,
}

/// Resolved sort key ready to compare rows.
#[derive(Clone, Debug)]
pub(crate) struct ResolvedKey {
    pub col: usize,
    pub collation: Option<String>,
    pub desc: bool,
    pub nulls_first: bool,
}

/// Resolved sort plan bound to a prepared statement's columns.
#[derive(Clone, Debug)]
pub(crate) struct ResolvedSortPlan {
    pub keys: Vec<ResolvedKey>,
    pub limit: Option<usize>,
    pub offset: usize,
}

fn is_builtin_collation(name: &str) -> bool {
    name.eq_ignore_ascii_case("binary")
        || name.eq_ignore_ascii_case("nocase")
        || name.eq_ignore_ascii_case("rtrim")
}

fn has_parameter_or_subquery(e: &Expr) -> bool {
    let mut bad = false;
    let _ = walk_expr(e, &mut |e: &Expr| {
        if matches!(
            e,
            Expr::Parameter(_) | Expr::Subquery(_) | Expr::Exists(_) | Expr::InSelect { .. }
        ) {
            bad = true;
            return Ok(WalkControl::SkipChildren);
        }
        Ok(WalkControl::Continue)
    });
    bad
}

fn parse_nonneg_int(e: &Expr) -> Option<usize> {
    match e {
        Expr::Literal(Literal::Numeric(s)) => s.parse::<usize>().ok(),
        Expr::Parenthesized(v) if v.len() == 1 => parse_nonneg_int(&v[0]),
        _ => None,
    }
}

/// Unwraps outer parentheses and extracts an explicit `COLLATE` clause if any.
fn unwrap_collate(mut e: &Expr) -> (&Expr, Option<String>) {
    let mut coll = None;
    loop {
        match e {
            Expr::Parenthesized(list) if list.len() == 1 => e = &list[0],
            Expr::Collate(inner, name) => {
                if coll.is_none() {
                    coll = Some(name.as_str().to_ascii_lowercase());
                }
                e = inner;
            }
            _ => return (e, coll),
        }
    }
}

fn alias_name(a: &As) -> &str {
    match a {
        As::As(n) | As::Elided(n) | As::ImplicitColumnName(n) | As::ReplacedColumnName(n) => {
            n.as_str()
        }
    }
}

/// Attempts to build a [`SortPlan`] for the first statement in `sql` when its
/// top-level `ORDER BY` uses a user-registered collation.
pub(crate) fn plan(sql: &[u8], has_custom: impl Fn(&str) -> bool) -> Option<SortPlan> {
    if !compat::names_collate(sql) {
        return None;
    }
    let first = sql.iter().find(|b| !b.is_ascii_whitespace())?;
    if !matches!(
        first.to_ascii_lowercase(),
        b's' | b'v' | b'w' | b'(' | b'-' | b'/'
    ) {
        return None;
    }
    let text = std::str::from_utf8(sql).ok()?;
    let mut parser = Parser::new(sql);
    let cmd = parser.next_cmd().ok()??;
    let Cmd::Stmt(Stmt::Select(select)) = cmd else {
        return None;
    };
    if select.order_by.is_empty() {
        return None;
    }

    let mut uses_custom = false;
    for term in &select.order_by {
        if has_parameter_or_subquery(&term.expr) {
            return None;
        }
        let (_, coll) = unwrap_collate(&term.expr);
        if let Some(name) = coll {
            if !is_builtin_collation(&name) && has_custom(&name) {
                uses_custom = true;
            }
        }
    }
    if !uses_custom {
        return None;
    }

    let (limit, offset) = match &select.limit {
        None => (None, 0),
        Some(lim) => {
            let l = parse_nonneg_int(&lim.expr)?;
            let o = match &lim.offset {
                None => 0,
                Some(off) => parse_nonneg_int(off)?,
            };
            (Some(l), o)
        }
    };

    let (cols_opt, has_star) = if select.body.compounds.is_empty() {
        match &select.body.select {
            OneSelect::Select { columns, .. } => {
                let star = columns.iter().any(|c| !matches!(c, ResultColumn::Expr(..)));
                (Some(columns.as_slice()), star)
            }
            OneSelect::Values(_) => (None, false),
        }
    } else {
        (None, false)
    };

    let mut keys = Vec::with_capacity(select.order_by.len());
    for term in &select.order_by {
        let (base, collation) = unwrap_collate(&term.expr);
        let desc = matches!(term.order, Some(SortOrder::Desc));
        let nulls_first = match term.nulls {
            Some(NullsOrder::First) => true,
            Some(NullsOrder::Last) => false,
            None => !desc,
        };
        let target = if let Some(ord) = parse_nonneg_int(base).filter(|&k| k >= 1) {
            KeyTarget::Index(ord - 1)
        } else {
            let name = match base {
                Expr::Id(n) | Expr::Name(n) => Some(n.as_str()),
                Expr::Qualified(_, c) | Expr::DoublyQualified(_, _, c) => Some(c.as_str()),
                _ => None,
            };
            let matched_idx = cols_opt.filter(|_| !has_star).and_then(|cols| {
                cols.iter().position(|c| {
                    let ResultColumn::Expr(expr, alias) = c else {
                        return false;
                    };
                    if let Some(n) = name {
                        if alias
                            .as_ref()
                            .is_some_and(|a| alias_name(a).eq_ignore_ascii_case(n))
                        {
                            return true;
                        }
                        match &**expr {
                            Expr::Id(col)
                            | Expr::Name(col)
                            | Expr::Qualified(_, col)
                            | Expr::DoublyQualified(_, _, col)
                                if col.as_str().eq_ignore_ascii_case(n) =>
                            {
                                return true;
                            }
                            _ => {}
                        }
                    }
                    &**expr == base
                })
            });
            if let Some(idx) = matched_idx {
                KeyTarget::Index(idx)
            } else if let Some(n) = name {
                KeyTarget::Name(n.to_string())
            } else {
                return None;
            }
        };
        keys.push(SortKey {
            target,
            collation,
            desc,
            nulls_first,
        });
    }

    let tokens = compat::tokens(sql);
    let has_semi = tokens.last().is_some_and(|t| t.is(sql, ";"));
    let body = if has_semi {
        &tokens[..tokens.len() - 1]
    } else {
        &tokens[..]
    };
    let order_start = top_level_order_by_start(sql, body)?;
    let prefix = text.get(..order_start)?.trim_end();
    if prefix.is_empty() {
        return None;
    }
    let mut stripped_sql = prefix.to_string();
    if has_semi {
        stripped_sql.push(';');
    }
    Some(SortPlan {
        stripped_sql,
        keys,
        limit,
        offset,
    })
}

/// Finds the byte offset of the last top-level `ORDER BY` in `body`.
fn top_level_order_by_start(sql: &[u8], body: &[Token]) -> Option<usize> {
    let mut depth = 0usize;
    let mut found = None;
    for (i, t) in body.iter().enumerate() {
        match t.bytes(sql) {
            b"(" => depth += 1,
            b")" => depth = depth.saturating_sub(1),
            _ if depth == 0
                && t.is(sql, "order")
                && body.get(i + 1).is_some_and(|n| n.is(sql, "by")) =>
            {
                found = Some(t.start);
            }
            _ => {}
        }
    }
    found
}

/// Binds a [`SortPlan`]'s key targets to column indices of the prepared
/// stripped statement. Returns `None` if any sort key is not present in the
/// result columns.
pub(crate) fn resolve(plan: &SortPlan, stmt: &tc::Statement) -> Option<ResolvedSortPlan> {
    let ncols = stmt.num_columns();
    let mut resolved = Vec::with_capacity(plan.keys.len());
    for key in &plan.keys {
        let col = match &key.target {
            KeyTarget::Index(i) => (*i < ncols).then_some(*i)?,
            KeyTarget::Name(name) => (0..ncols).find(|&i| {
                let col_name = stmt.get_column_name(i);
                col_name.eq_ignore_ascii_case(name)
                    || col_name
                        .rsplit_once('.')
                        .is_some_and(|(_, tail)| tail.eq_ignore_ascii_case(name))
            })?,
        };
        resolved.push(ResolvedKey {
            col,
            collation: key.collation.clone(),
            desc: key.desc,
            nulls_first: key.nulls_first,
        });
    }
    Some(ResolvedSortPlan {
        keys: resolved,
        limit: plan.limit,
        offset: plan.offset,
    })
}

/// Exact `SQLite` `sqlite3IntFloatCompare` ordering between an `i64` and `f64`.
fn cmp_int_float(i: i64, r: f64) -> Ordering {
    if r.is_nan() {
        return Ordering::Greater;
    }
    if r < -9_223_372_036_854_775_808.0 {
        return Ordering::Greater;
    }
    if r >= 9_223_372_036_854_775_808.0 {
        return Ordering::Less;
    }
    #[allow(clippy::cast_possible_truncation)]
    let y = r as i64;
    match i.cmp(&y) {
        Ordering::Equal => {
            #[allow(clippy::cast_precision_loss)]
            let yf = y as f64;
            yf.total_cmp(&r)
        }
        other => other,
    }
}

fn cmp_nocase(a: &[u8], b: &[u8]) -> Ordering {
    for (&x, &y) in a.iter().zip(b.iter()) {
        let ord = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

fn cmp_rtrim(a: &[u8], b: &[u8]) -> Ordering {
    fn trim(s: &[u8]) -> &[u8] {
        let mut end = s.len();
        while end > 0 && s[end - 1] == b' ' {
            end -= 1;
        }
        &s[..end]
    }
    trim(a).cmp(trim(b))
}

fn cmp_text(
    a: &[u8],
    b: &[u8],
    collation: Option<&str>,
    lookup: &impl Fn(&str) -> Option<Rc<dyn CollationFunction>>,
) -> Ordering {
    let da = if crate::rawtext::has_sentinel_bytes(a) {
        std::str::from_utf8(a)
            .map(|s| crate::rawtext::decode_str(s).into_owned())
            .ok()
    } else {
        None
    };
    let db = if crate::rawtext::has_sentinel_bytes(b) {
        std::str::from_utf8(b)
            .map(|s| crate::rawtext::decode_str(s).into_owned())
            .ok()
    } else {
        None
    };
    let a = da.as_deref().unwrap_or(a);
    let b = db.as_deref().unwrap_or(b);
    match collation {
        None | Some("binary") => a.cmp(b),
        Some("nocase") => cmp_nocase(a, b),
        Some("rtrim") => cmp_rtrim(a, b),
        Some(name) => match lookup(name) {
            Some(func) => apart(|| func.compare(a, b)).cmp(&0),
            None => a.cmp(b),
        },
    }
}

fn cmp_value(
    a: &tc::Value,
    b: &tc::Value,
    key: &ResolvedKey,
    lookup: &impl Fn(&str) -> Option<Rc<dyn CollationFunction>>,
) -> Ordering {
    use tc::Value::{Blob, Null, Numeric as Num, Text};
    match (a, b) {
        (Null, Null) => return Ordering::Equal,
        (Null, _) => {
            return if key.nulls_first {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        (_, Null) => {
            return if key.nulls_first {
                Ordering::Greater
            } else {
                Ordering::Less
            };
        }
        _ => {}
    }
    let ord = match (a, b) {
        (Num(Numeric::Integer(x)), Num(Numeric::Integer(y))) => x.cmp(y),
        (Num(Numeric::Integer(x)), Num(Numeric::Float(y))) => cmp_int_float(*x, f64::from(*y)),
        (Num(Numeric::Float(x)), Num(Numeric::Integer(y))) => {
            cmp_int_float(*y, f64::from(*x)).reverse()
        }
        (Num(Numeric::Float(x)), Num(Numeric::Float(y))) => f64::from(*x).total_cmp(&f64::from(*y)),
        (Num(_), Text(_) | Blob(_)) => Ordering::Less,
        (Text(_) | Blob(_), Num(_)) => Ordering::Greater,
        (Text(x), Text(y)) => cmp_text(
            x.as_str().as_bytes(),
            y.as_str().as_bytes(),
            key.collation.as_deref(),
            lookup,
        ),
        (Text(_), Blob(_)) => Ordering::Less,
        (Blob(_), Text(_)) => Ordering::Greater,
        (Blob(x), Blob(y)) => x.cmp(y),
        (Null, _) | (_, Null) => Ordering::Equal,
    };
    if key.desc {
        ord.reverse()
    } else {
        ord
    }
}

fn cmp_row(
    a: &[tc::Value],
    b: &[tc::Value],
    keys: &[ResolvedKey],
    lookup: &impl Fn(&str) -> Option<Rc<dyn CollationFunction>>,
) -> Ordering {
    for key in keys {
        let va = a.get(key.col).unwrap_or(&tc::Value::Null);
        let vb = b.get(key.col).unwrap_or(&tc::Value::Null);
        let ord = cmp_value(va, vb, key, lookup);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    Ordering::Equal
}

/// Merges two already-sorted runs (`left` contains earlier original rows than
/// `right`, so ties prefer `left` for stability). Stops calling `cmp` once
/// `aborted` is true (e.g. a PHP collation callback raised an exception).
fn merge_runs<T>(
    left: Vec<T>,
    right: Vec<T>,
    cmp: &mut impl FnMut(&T, &T) -> Ordering,
    aborted: &mut impl FnMut() -> bool,
) -> Vec<T> {
    let mut out = Vec::with_capacity(left.len() + right.len());
    let mut li = left.into_iter().peekable();
    let mut ri = right.into_iter().peekable();
    while let (Some(l), Some(r)) = (li.peek(), ri.peek()) {
        if aborted() {
            break;
        }
        if cmp(l, r) != Ordering::Greater {
            if let Some(v) = li.next() {
                out.push(v);
            }
        } else if let Some(v) = ri.next() {
            out.push(v);
        }
    }
    out.extend(li);
    out.extend(ri);
    out
}

/// Sorts `rows` with `SQLite`'s exact `vdbeSorterSort()` bottom-up merge tree
/// (`vdbesort.c`), inserting into a LIFO stack and merging powers-of-two runs.
pub(crate) fn sort_rows(
    rows: Vec<Vec<tc::Value>>,
    plan: &ResolvedSortPlan,
    lookup: impl Fn(&str) -> Option<Rc<dyn CollationFunction>>,
    mut aborted: impl FnMut() -> bool,
) -> Vec<Vec<tc::Value>> {
    let mut sorted = if rows.len() <= 1 {
        rows
    } else {
        let mut tree: Vec<Option<Vec<Vec<tc::Value>>>> = vec![None; 64];
        let mut cmp = |a: &Vec<tc::Value>, b: &Vec<tc::Value>| cmp_row(a, b, &plan.keys, &lookup);
        // SQLite prepends rows onto a LIFO singly-linked list, then pops from
        // the head (reverse insertion order) into the merge tree.
        for item in rows.into_iter().rev() {
            let mut run = vec![item];
            for slot in &mut tree {
                if let Some(existing) = slot.take() {
                    run = merge_runs(run, existing, &mut cmp, &mut aborted);
                } else {
                    *slot = Some(run);
                    break;
                }
            }
            if aborted() {
                break;
            }
        }
        let mut acc: Option<Vec<Vec<tc::Value>>> = None;
        for slot in &mut tree {
            if let Some(existing) = slot.take() {
                acc = Some(match acc {
                    None => existing,
                    Some(cur) => merge_runs(cur, existing, &mut cmp, &mut aborted),
                });
            }
        }
        acc.unwrap_or_default()
    };

    if plan.offset > 0 {
        if plan.offset >= sorted.len() {
            sorted.clear();
        } else {
            sorted.drain(..plan.offset);
        }
    }
    if let Some(limit) = plan.limit {
        sorted.truncate(limit);
    }
    sorted
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct CountingNat(Rc<Cell<usize>>);

    impl CollationFunction for CountingNat {
        fn compare(&self, a: &[u8], b: &[u8]) -> i32 {
            self.0.set(self.0.get() + 1);
            let parse = |s: &[u8]| -> (u8, i64) {
                let t = std::str::from_utf8(s).unwrap_or("");
                let (p, n) = t.split_at(1.min(t.len()));
                (
                    p.as_bytes().first().copied().unwrap_or(0),
                    n.parse().unwrap_or(0),
                )
            };
            match parse(a).cmp(&parse(b)) {
                Ordering::Less => -1,
                Ordering::Equal => 0,
                Ordering::Greater => 1,
            }
        }
    }

    #[test]
    fn sqlite_vdbe_sorter_matches_comparison_count_for_three_rows() {
        let calls = Rc::new(Cell::new(0));
        let coll: Rc<dyn CollationFunction> = Rc::new(CountingNat(Rc::clone(&calls)));
        let rows = vec![
            vec![tc::Value::build_text("a1".to_string())],
            vec![tc::Value::build_text("a10".to_string())],
            vec![tc::Value::build_text("a2".to_string())],
        ];
        let resolved = ResolvedSortPlan {
            keys: vec![ResolvedKey {
                col: 0,
                collation: Some("nat".to_string()),
                desc: false,
                nulls_first: true,
            }],
            limit: None,
            offset: 0,
        };
        let out = sort_rows(rows, &resolved, |_| Some(Rc::clone(&coll)), || false);
        let texts: Vec<String> = out.into_iter().map(|r| r[0].to_string()).collect();
        assert_eq!(texts, ["a1", "a2", "a10"]);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn plan_strips_top_level_order_by_for_custom_collation() {
        let sql = b"SELECT s FROM t ORDER BY s COLLATE NAT;";
        let p = plan(sql, |n| n.eq_ignore_ascii_case("nat")).expect("plan");
        assert_eq!(p.stripped_sql, "SELECT s FROM t;");
        assert_eq!(p.keys.len(), 1);
        assert_eq!(p.keys[0].collation.as_deref(), Some("nat"));
        assert!(plan(b"SELECT s FROM t ORDER BY s COLLATE NOCASE", |_| true).is_none());
    }
}
