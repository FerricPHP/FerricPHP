// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Statements of `SQLite` the engine's parser refuses or reads otherwise.
//!
//! [`parse`] is what [`crate::dialect::PhpDialect`] parses with, so it also
//! runs when the engine prepares a statement again. An ordinary statement
//! goes through the engine's parser once; only one that fails is looked at
//! again ([`parse_otherwise`]), and the tree is changed only for the few
//! kinds of statements [`adapt`] names.

use crate::compat::{quoted, tokens, unquoted, Token};
use crate::dialect::Rules;
use turso_core as tc;
use turso_core::ast::error::Error;
use turso_core::ast::{
    As, Cmd, ColumnConstraint, CreateTableBody, Distinctness, Expr, FrameBound, FromClause,
    FunctionTail, InsertBody, JoinConstraint, LikeOperator, Literal, Name, OneSelect, Operator,
    QualifiedName, ResultColumn, SchemaExprCall, Select, SelectBody, SelectDistinctness,
    SelectTable, Set, SortedColumn, Stmt, TableConstraint, TriggerCmd, UnaryOperator, Upsert,
    UpsertDo, Window, With,
};
use turso_core::{walk_expr, walk_expr_mut, LimboError, WalkControl};
use turso_parser::parser::Parser;

/// `SQLITE_MAX_EXPR_DEPTH`.
const MAX_EXPR_DEPTH: usize = 1000;
/// What encloses a group [`balanced`] makes: [`Unmark`] finds it by the
/// collation, and the comments tell its parentheses from the statement's own
/// in the names of columns.
const MARK: &str = "\u{1}";
const OPEN: &str = "(/*\u{1}*/";
const CLOSE: &str = "/*\u{1}*/) COLLATE \"\u{1}\"";

fn error(message: String) -> LimboError {
    LimboError::ParseError(message)
}

/// Parses the first statement of `sql`: its tree, and the number of bytes
/// read.
pub(crate) fn parse(sql: &str, rules: Option<&Rules>) -> tc::Result<(Option<Cmd>, usize)> {
    let (mut cmd, used) = read(sql, rules)?;
    if let Some(cmd) = &mut cmd {
        // Not what follows: `exec()` comes here for each of its statements.
        adapt(cmd, sql.get(..used).unwrap_or(sql), rules)?;
        if sql.contains(IN_ORDER.trim()) {
            joins_in_order(statement(cmd));
        }
    }
    Ok((cmd, used))
}

/// Parses the text of an object of the schema.
pub(crate) fn parse_stored(sql: &str) -> tc::Result<(Option<Cmd>, usize)> {
    let (mut cmd, used) = parse_unnamed(sql)?;
    if let Some(Stmt::CreateView { select, .. }) = cmd.as_mut().map(statement) {
        visit_select(select, &mut ViewNames);
    }
    Ok((cmd, used))
}

/// [`parse_stored`] without the names a view's expressions have by their text.
pub(crate) fn parse_unnamed(sql: &str) -> tc::Result<(Option<Cmd>, usize)> {
    let (mut cmd, used) = read(sql, None)?;
    if let Some(Stmt::CreateTable { body, .. }) = cmd.as_mut().map(statement) {
        names_in_quotes(body);
    }
    Ok((cmd, used))
}

fn read(sql: &str, rules: Option<&Rules>) -> tc::Result<(Option<Cmd>, usize)> {
    let mut parser = Parser::new(sql.as_bytes());
    let mut cmd = match parser.next_cmd() {
        Ok(cmd) => cmd,
        Err(e) => return parse_otherwise(sql, e, rules),
    };
    let used = parser.offset();
    if let Some(cmd) = &mut cmd {
        let read = sql.as_bytes().get(..used);
        if read.is_some_and(|s| s.contains(&b'[')) {
            let mut elements = Elements(false);
            visit(statement(cmd), &mut elements);
            if let Some(named) = with_as(sql).filter(|_| elements.0) {
                *cmd = named;
            }
        }
    }
    Ok((cmd, used))
}

/// `x[1]`, an element of an array in the engine. For `SQLite` a name in
/// brackets is another name of `x`.
struct Elements(bool);

impl Visit for Elements {
    fn expr(&mut self, e: &mut Expr) {
        if let Expr::FunctionCall { name, .. } = e {
            self.0 |= matches!(name.as_str(), "array_element" | "array_slice");
        }
    }
}

/// The first statement of `sql` with the `AS` a name in brackets can go
/// without, for the engine's parser takes it for an index.
fn with_as(sql: &str) -> Option<Cmd> {
    /// Words an operand doesn't end with.
    const WORDS: [&str; 50] = [
        "select",
        "distinct",
        "all",
        "from",
        "join",
        "where",
        "and",
        "or",
        "not",
        "on",
        "by",
        "having",
        "limit",
        "offset",
        "when",
        "then",
        "else",
        "case",
        "in",
        "is",
        "like",
        "glob",
        "match",
        "regexp",
        "escape",
        "between",
        "as",
        "set",
        "into",
        "update",
        "collate",
        "union",
        "except",
        "intersect",
        "exists",
        "using",
        "with",
        "recursive",
        "returning",
        "over",
        "window",
        "view",
        "trigger",
        "of",
        "table",
        "replace",
        "insert",
        "delete",
        "values",
        "begin",
    ];
    let bytes = sql.as_bytes();
    let all = tokens(bytes);
    let makes = |w: &str| all.iter().take(4).any(|t| t.is(bytes, w));
    if makes("create") && !makes("view") && !makes("trigger") || makes("alter") {
        return None;
    }
    let mut out = String::with_capacity(sql.len() + 16);
    let mut copied = 0;
    for pair in all.windows(2) {
        let [before, name] = pair else {
            continue;
        };
        if bytes[name.start] != b'[' {
            continue;
        }
        let last = bytes[before.end - 1];
        let ends = matches!(
            last,
            b')' | b'"' | b'`' | b'\'' | b']' | b'_' | b'$' | 0x80..
        ) || last.is_ascii_alphanumeric();
        if ends && !WORDS.iter().any(|w| before.is(bytes, w)) {
            out.push_str(sql.get(copied..name.start)?);
            out.push_str(" AS ");
            copied = name.start;
        }
    }
    if copied == 0 {
        return None;
    }
    out.push_str(sql.get(copied..all.last()?.end)?);
    Parser::new(out.as_bytes()).next_cmd().ok()?
}

/// The columns of a view, and of the queries in it, that are neither columns
/// nor named have the text of their expression as name. The engine writes the
/// expression anew for that.
struct ViewNames;

impl Visit for ViewNames {
    fn column(&mut self, c: &mut ResultColumn) {
        let ResultColumn::Expr(e, name) = c else {
            return;
        };
        let Some(As::ImplicitColumnName(text)) = &*name else {
            return;
        };
        let whole: &Expr = e;
        let mut inner = whole;
        loop {
            inner = match inner {
                Expr::Parenthesized(one) if one.len() == 1 => &one[0],
                Expr::Collate(one, _) => one,
                _ => break,
            };
        }
        let shown = match inner {
            Expr::Id(n) | Expr::Qualified(_, n) | Expr::DoublyQualified(_, _, n) => n,
            _ => text,
        };
        if !std::ptr::eq(inner, whole) || std::ptr::eq(shown, text) {
            *name = Some(As::As(Name::exact(shown.as_str().to_string())));
        }
    }
}

/// A statement the engine's parser refused with `refusal`: read in another
/// form, or refused in `SQLite`'s words.
fn parse_otherwise(
    sql: &str,
    refusal: Error,
    rules: Option<&Rules>,
) -> tc::Result<(Option<Cmd>, usize)> {
    let limit = |t: &str| t.eq_ignore_ascii_case("order") || t.eq_ignore_ascii_case("limit");
    let text = match &refusal {
        Error::ParseError(m) | Error::Custom(m)
            if m.starts_with("Expression tree is too large") =>
        {
            balanced(sql, &tokens(sql.as_bytes()))
        }
        Error::ParseError(m) | Error::Custom(m)
            if m.starts_with("expected ") && m.contains(" columns for ") =>
        {
            deferred_bad_view_sql(sql, m, rules)
        }
        Error::ParseUnexpectedToken { token_text, .. } if limit(token_text) => {
            limited(sql, &tokens(sql.as_bytes()), rules).transpose()?
        }
        _ => {
            let all = tokens(sql.as_bytes());
            let end = all.last().map_or(sql.len(), |t| t.end);
            if all.iter().any(|t| sql.as_bytes()[t.start] == b'[') {
                if let Some(cmd) = with_as(sql) {
                    return Ok((Some(cmd), end));
                }
            }
            None
        }
    };
    let Some(text) = text else {
        return Err(refusal.into());
    };
    let used = tokens(sql.as_bytes()).last().map_or(sql.len(), |t| t.end);
    let mut again = Parser::new(text.as_bytes());
    let Ok(Some(mut cmd)) = again.next_cmd() else {
        return Err(refusal.into());
    };
    let mut unmark = Unmark::default();
    visit(statement(&mut cmd), &mut unmark);
    if unmark.tallest > MAX_EXPR_DEPTH {
        return Err(error(format!(
            "Expression tree is too large (maximum depth {MAX_EXPR_DEPTH})"
        )));
    }
    Ok((Some(cmd), used))
}

/// The statement of a command, explained or not.
pub(crate) fn statement(cmd: &mut Cmd) -> &mut Stmt {
    match cmd {
        Cmd::Stmt(stmt) | Cmd::Explain(stmt) | Cmd::ExplainQueryPlan { stmt, .. } => stmt,
    }
}

// Long chains of AND, OR and ||.

/// An operator of a chain: the index of its first token and the one after it.
type Op = (usize, usize);

/// The chains of one level of parentheses (or of `CASE`), as far as read.
#[derive(Default)]
struct Level {
    case: bool,
    /// The `BETWEEN`s still without their `AND`.
    between: usize,
    or: Vec<Op>,
    and: Vec<Op>,
    concat: Vec<Op>,
}

impl Level {
    /// Ends the chains: what comes next isn't part of their expression.
    fn end(&mut self, tokens: &[Token], cuts: &mut Vec<(usize, bool)>) {
        for run in [&mut self.or, &mut self.and, &mut self.concat] {
            group(run, tokens, cuts);
            run.clear();
        }
    }
}

/// Where the operands between the operators `run` are put in parentheses, in
/// halves and halves of halves. The first and the last operand stay outside:
/// nothing says where they start and end.
fn group(run: &[Op], tokens: &[Token], cuts: &mut Vec<(usize, bool)>) {
    fn halves(operands: &[(usize, usize)], cuts: &mut Vec<(usize, bool)>) {
        if let [first, .., last] = operands {
            cuts.push((first.0, true));
            cuts.push((last.1, false));
            let (a, b) = operands.split_at(operands.len() / 2);
            halves(a, cuts);
            halves(b, cuts);
        }
    }
    let operands: Vec<(usize, usize)> = run
        .windows(2)
        .filter(|w| w[0].1 < w[1].0)
        .map(|w| (tokens[w[0].1].start, tokens[w[1].0 - 1].end))
        .collect();
    if operands.len() + 1 == run.len() {
        halves(&operands, cuts);
    }
}

/// `sql` with its long chains of `AND`, `OR` and `||` as balanced trees: the
/// engine's parser takes 100 levels, `SQLite` 1,000. `a OR b OR c OR d` and
/// `a OR (b OR c) OR d` are the same for each of the three: `AND` and `OR`
/// take the smaller and the larger of false, NULL and true, `||` is NULL as
/// soon as one operand is, and the operands are still read from left to
/// right. `None` where the text doesn't show the operands with certainty.
#[allow(clippy::too_many_lines)] // one arm for each kind of token
fn balanced(sql: &str, tokens: &[Token]) -> Option<String> {
    let bytes = sql.as_bytes();
    let mut cuts: Vec<(usize, bool)> = Vec::new();
    let mut levels = vec![Level::default()];
    let mut at = 0;
    while let Some(&token) = tokens.get(at) {
        let level = levels.last_mut()?;
        let word = token.bytes(bytes).to_ascii_lowercase();
        let next = tokens.get(at + 1);
        match word.as_slice() {
            b"(" => levels.push(Level::default()),
            b"case" => levels.push(Level {
                case: true,
                ..Level::default()
            }),
            b")" => {
                level.end(tokens, &mut cuts);
                if level.case || levels.len() == 1 {
                    return None;
                }
                levels.pop();
            }
            b"end" if level.case => {
                level.end(tokens, &mut cuts);
                levels.pop();
            }
            b"or" => {
                if level.between > 0 {
                    return None;
                }
                group(&level.and, tokens, &mut cuts);
                level.and.clear();
                group(&level.concat, tokens, &mut cuts);
                level.concat.clear();
                level.or.push((at, at + 1));
            }
            b"and" => {
                group(&level.concat, tokens, &mut cuts);
                level.concat.clear();
                if level.between > 0 {
                    level.between -= 1;
                } else {
                    level.and.push((at, at + 1));
                }
            }
            b"|" if next.is_some_and(|n| n.is(bytes, "|") && n.start == token.end) => {
                level.concat.push((at, at + 2));
                at += 2;
                continue;
            }
            b"from"
                if at > 1
                    && tokens[at - 1].is(bytes, "distinct")
                    && (tokens[at - 2].is(bytes, "is") || tokens[at - 2].is(bytes, "not")) =>
            {
                level.concat.clear();
            }
            b"," | b";" | b"select" | b"from" | b"where" | b"group" | b"order" | b"having"
            | b"limit" | b"union" | b"except" | b"intersect" | b"on" | b"using" | b"join"
            | b"as" | b"set" | b"values" | b"returning" | b"when" | b"then" | b"else" => {
                if level.between > 0 {
                    return None;
                }
                level.end(tokens, &mut cuts);
            }
            _ => {
                if word == b"between" {
                    level.between += 1;
                }
                // An operator beside `||` binds less than it does, but for
                // the signs in front of an operand.
                let sign = matches!(word.as_slice(), b"+" | b"-" | b"~")
                    && level.concat.last().is_some_and(|op| op.1 == at);
                let parameter = matches!(word[0], b'?' | b':' | b'@' | b'$');
                let part =
                    word == b"." || token.is_name(bytes) || word[0].is_ascii_digit() || parameter;
                let operator = [
                    "not", "is", "in", "like", "glob", "regexp", "match", "between", "escape",
                    "isnull", "notnull",
                ];
                let part = part && !operator.iter().any(|o| token.is(bytes, o));
                if !part && !sign {
                    group(&level.concat, tokens, &mut cuts);
                    level.concat.clear();
                }
            }
        }
        at += 1;
    }
    if levels.len() != 1 {
        return None;
    }
    levels.last_mut()?.end(tokens, &mut cuts);
    if cuts.is_empty() {
        return None;
    }
    cuts.sort_by_key(|&(at, _)| at);
    let end = tokens.last()?.end;
    let mut out = String::with_capacity(end + cuts.len() * CLOSE.len());
    let mut copied = 0;
    for (at, opens) in cuts {
        out.push_str(sql.get(copied..at)?);
        out.push_str(if opens { OPEN } else { CLOSE });
        copied = at;
    }
    out.push_str(sql.get(copied..end)?);
    Some(out)
}

/// The expression in the marked group `e`, if it is one.
fn marked(e: &Expr) -> Option<&Expr> {
    match e {
        Expr::Collate(inner, name) if name.as_str() == MARK => match &**inner {
            Expr::Parenthesized(list) if list.len() == 1 => list.first().map(|e| &**e),
            other => Some(other),
        },
        _ => None,
    }
}

/// `Expr.nHeight` of the expression as it was written, without the groups of
/// [`balanced`].
fn height(e: &Expr) -> usize {
    fn operands<'a>(e: &'a Expr, op: Operator, out: &mut Vec<&'a Expr>) {
        match marked(e).unwrap_or(e) {
            Expr::Binary(l, o, r) if *o == op => {
                operands(l, op, out);
                operands(r, op, out);
            }
            other => out.push(other),
        }
    }
    if let Expr::Binary(_, op @ (Operator::And | Operator::Or | Operator::Concat), _) = e {
        let mut all = Vec::new();
        operands(e, *op, &mut all);
        return all.iter().enumerate().fold(0, |tall, (i, operand)| {
            let own = height(operand);
            if i == 0 {
                own
            } else {
                tall.max(own) + 1
            }
        });
    }
    let mut tallest = 0;
    let _ = walk_expr(e, &mut |child: &Expr| {
        if std::ptr::eq(child, e) {
            return Ok(WalkControl::Continue);
        }
        tallest = tallest.max(height(child));
        Ok(WalkControl::SkipChildren)
    });
    match e {
        Expr::Parenthesized(_) => tallest,
        _ => tallest + 1,
    }
}

/// Takes the marks of [`balanced`] out of the tree again, and finds the
/// height of the tallest expression.
#[derive(Default)]
struct Unmark {
    tallest: usize,
}

fn without_marks(text: &str) -> String {
    text.replace(OPEN, "").replace(CLOSE, "")
}

impl Visit for Unmark {
    fn root(&mut self, e: &mut Expr) {
        self.tallest = self.tallest.max(height(e));
    }

    fn expr(&mut self, e: &mut Expr) {
        if let Expr::Collate(inner, name) = e {
            if name.as_str() == MARK {
                *e = std::mem::take(&mut **inner);
            }
        }
    }

    fn column(&mut self, c: &mut ResultColumn) {
        if let ResultColumn::Expr(_, Some(As::ImplicitColumnName(name))) = c {
            if name.as_str().contains(MARK) {
                *name = Name::exact(without_marks(name.as_str()));
            }
        }
    }

    fn check(&mut self, source: &mut Option<String>) {
        if let Some(text) = source {
            *text = without_marks(text);
        }
    }
}

// UPDATE and DELETE with ORDER BY and LIMIT.

/// `UPDATE` and `DELETE` with `LIMIT` (`sqlite3LimitWhere()`): the rows are
/// those whose rowid a query with the same table, condition, order and limit
/// gives. `None` if the statement is none of these.
fn limited(sql: &str, tokens: &[Token], rules: Option<&Rules>) -> Option<tc::Result<String>> {
    let bytes = sql.as_bytes();
    let tokens = match tokens.last()? {
        t if t.is(bytes, ";") => &tokens[..tokens.len() - 1],
        _ => tokens,
    };
    // The tokens outside of parentheses.
    let mut depth = 0usize;
    let mut outer = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        match t.bytes(bytes) {
            b"(" => depth += 1,
            b")" => depth = depth.checked_sub(1)?,
            _ if depth == 0 => outer.push(i),
            _ => {}
        }
    }
    let is = |i: usize, word: &str| tokens.get(i).is_some_and(|t| t.is(bytes, word));
    let find = |from: usize, word: &str| outer.iter().copied().find(|&i| i >= from && is(i, word));
    let verb = outer
        .iter()
        .copied()
        .find(|&i| is(i, "update") || is(i, "delete"))?;
    let update = is(verb, "update");
    let other = |&i: &usize| i < verb && (is(i, "insert") || is(i, "replace") || is(i, "select"));
    if verb > 0 && (!is(0, "with") || outer.iter().any(other)) {
        return None;
    }
    let table = match (update, is(verb + 1, "or"), is(verb + 1, "from")) {
        (true, true, _) => verb + 3,
        (true, false, _) => verb + 1,
        (false, _, true) => verb + 2,
        (false, _, false) => return None,
    };
    let end = tokens.len();
    let limit = find(table, "limit");
    let order = outer
        .iter()
        .copied()
        .find(|&i| i >= table && is(i, "order") && is(i + 1, "by"));
    let tail = order.or(limit)?;
    let Some(limit) = limit else {
        let kind = if update { "UPDATE" } else { "DELETE" };
        return Some(Err(error(format!("ORDER BY without LIMIT on {kind}"))));
    };
    if limit < tail {
        return None;
    }
    let returning = find(table, "returning").filter(|&i| i < tail);
    let condition = find(table, "where").filter(|&i| i < returning.unwrap_or(tail));
    let after_table = match find(table, "set").filter(|_| update) {
        Some(set) => {
            // `UPDATE ... FROM`: `IS DISTINCT FROM` has one too.
            let from = outer
                .iter()
                .any(|&i| i > set && i < tail && is(i, "from") && !is(i - 1, "distinct"));
            if from {
                return None;
            }
            set
        }
        None if update => return None,
        None => condition.or(returning).unwrap_or(tail),
    };
    let text = |from: usize, to: usize| {
        let (Some(a), Some(z)) = (tokens.get(from), tokens.get(to.checked_sub(1)?)) else {
            return Some("");
        };
        sql.get(a.start..z.end.max(a.start))
    };
    let returned = returning.map_or(Some(""), |r| text(r, tail))?;
    if returned.contains('?') {
        // It would be numbered after the parameters of LIMIT.
        return None;
    }
    let index = (table..after_table)
        .find(|&i| (is(i, "indexed") && is(i + 1, "by")) || (is(i, "not") && is(i + 1, "indexed")));
    let (schema, name) = if is(table + 1, ".") {
        (Some(tokens.get(table)?.name(bytes)), tokens.get(table + 2)?)
    } else {
        (None, tokens.get(table)?)
    };
    let name = name.name(bytes);
    let rowid = match rules {
        Some(rules) => rules.rowid_name(schema.as_deref(), &name)?,
        None => "rowid",
    };
    let assignments = if update {
        text(after_table, condition.or(returning).unwrap_or(tail))?
    } else {
        ""
    };
    Some(Ok(format!(
        "{} {} {assignments} WHERE {rowid} IN (SELECT {rowid} FROM {} {} {}) {returned}",
        text(0, table)?,
        text(table, index.unwrap_or(after_table))?,
        text(table, after_table)?,
        condition.map_or(Some(""), |c| text(c, returning.unwrap_or(tail)))?,
        text(tail, end)?,
    )))
}

// Changes to the tree.

/// `'it''s'` as the name of a column in `UNIQUE` or `PRIMARY KEY`: the engine
/// looks for a column with two quotes in its name.
fn names_in_quotes(body: &mut CreateTableBody) {
    let CreateTableBody::ColumnsAndConstraints { constraints, .. } = body else {
        return;
    };
    for c in constraints {
        if let TableConstraint::PrimaryKey { columns, .. }
        | TableConstraint::Unique { columns, .. } = &mut c.constraint
        {
            for column in columns {
                if let Expr::Literal(Literal::String(s)) = &*column.expr {
                    if s.len() > 1 && s.starts_with('\'') && s.ends_with('\'') {
                        *column.expr = Expr::Id(Name::from_string(s));
                    }
                }
            }
        }
    }
}

fn is_default(e: &Expr) -> bool {
    matches!(e, Expr::Default)
}

/// `near "...": syntax error` at the first `word` of `sql`.
fn syntax_error_at(sql: &str, word: &str) -> LimboError {
    let bytes = sql.as_bytes();
    let all = tokens(bytes);
    let found = all.iter().find(|t| t.is(bytes, word));
    let text = found.map_or(word.into(), |t| String::from_utf8_lossy(t.bytes(bytes)));
    error(format!("near \"{text}\": syntax error"))
}

/// The word that starts the second half of a compound, taken as another name.
fn compound_word(name: Option<&As>) -> bool {
    matches!(name, Some(As::Elided(n)) if !n.quoted()
        && ["union", "except", "intersect"].iter().any(|w| n.as_str().eq_ignore_ascii_case(w)))
}

/// Refuses what the engine takes and `SQLite` doesn't, and changes what the
/// engine reads otherwise.
#[allow(clippy::too_many_lines)] // one arm per statement kind
fn adapt(cmd: &mut Cmd, sql: &str, rules: Option<&Rules>) -> tc::Result<()> {
    let stmt = statement(cmd);
    match stmt {
        Stmt::CreateTable { tbl_name, body, .. } => {
            names_in_quotes(body);
            if let Some(rules) = rules {
                reorder_foreign_keys(tbl_name, body, rules);
                strip_table_custom_collations(tbl_name, body, rules);
                adapt_without_rowid(tbl_name, body, rules)?;
            }
        }
        Stmt::DropTable { tbl_name, .. } => {
            if let Some(rules) = rules {
                let db = tbl_name.namespace.as_ref().map(|n| n.as_str());
                rules.note_vtab_drop(db, tbl_name.name.as_str());
                rules.drop_table_meta(tbl_name.name.as_str());
            }
        }
        Stmt::CreateIndex {
            unique,
            tbl_name,
            columns,
            ..
        } => {
            if let Some(rules) = rules {
                strip_index_custom_collations(*unique, tbl_name.as_str(), columns, rules);
            }
        }
        Stmt::Insert {
            body: InsertBody::Select(select, _),
            ..
        } => {
            if let OneSelect::Values(rows) = &select.body.select {
                if rows.iter().flatten().any(|e| is_default(e)) {
                    return Err(syntax_error_at(sql, "default"));
                }
            }
        }
        Stmt::Update(u) if u.sets.iter().any(|s| is_default(&s.expr)) => {
            return Err(syntax_error_at(sql, "default"));
        }
        Stmt::CreateTrigger {
            temporary: true,
            trigger_name,
            ..
        } if trigger_name.namespace.is_some() => {
            return Err(error(
                "temporary trigger may not have qualified name".to_string(),
            ));
        }
        Stmt::CreateView {
            view_name,
            columns,
            select,
            ..
        } => {
            visit_select(select, &mut ViewNames);
            let bytes = sql.as_bytes();
            let parameter = |t: &Token| matches!(bytes[t.start], b'?' | b':' | b'@' | b'$');
            if tokens(bytes).iter().any(parameter) {
                return Err(error("parameters are not allowed in views".to_string()));
            }
            if let Some(rules) = rules {
                defer_mismatched_view(view_name, columns, select, rules);
            }
        }
        Stmt::DropView { view_name, .. } => {
            if let Some(rules) = rules {
                rules.clear_bad_view(view_name.name.as_str());
            }
        }
        Stmt::Select(select) => {
            if let OneSelect::Select { columns, from, .. } = &select.body.select {
                let last = match (from, columns.last()) {
                    (Some(from), _) => match from.joins.last().map_or(&from.select, |j| &j.table) {
                        t if matches!(**t, SelectTable::Table(..)) => match &**t {
                            SelectTable::Table(_, name, _) => name.as_ref(),
                            _ => None,
                        },
                        _ => None,
                    },
                    (None, Some(ResultColumn::Expr(_, name))) => name.as_ref(),
                    _ => None,
                };
                if compound_word(last) {
                    let bytes = sql.as_bytes();
                    let all = tokens(bytes);
                    let words = ["union", "except", "intersect"];
                    let at = all
                        .iter()
                        .rposition(|t| words.iter().any(|w| t.is(bytes, w)));
                    return Err(match at.and_then(|i| all.get(i + 1)) {
                        Some(t) => error(format!(
                            "near \"{}\": syntax error",
                            String::from_utf8_lossy(t.bytes(bytes))
                        )),
                        None => error("incomplete input".to_string()),
                    });
                }
            }
        }
        _ => {}
    }
    rewrite_subquery_rowid(stmt);
    let Some(rules) = rules else {
        return Ok(());
    };
    if rules.has_bad_views()
        && !matches!(stmt, Stmt::DropView { .. } | Stmt::CreateView { .. })
    {
        check_bad_views(stmt, rules)?;
    }
    if let Stmt::Attach { db_name, .. } = stmt {
        let name = match &**db_name {
            Expr::Literal(Literal::String(s)) => Some(Name::from_string(s)),
            Expr::Id(n) | Expr::Name(n) => Some(n.clone()),
            _ => None,
        };
        if let Some(name) = name {
            if let Some(plain) = rules.plain_name(name.as_str()) {
                **db_name = Expr::Id(Name::exact(plain));
            }
        }
        rules.attached.set(true);
        return Ok(());
    }
    crate::vtabs::rewrite_vtab_stmt(stmt, rules);
    rewrite_raw_text_exprs(stmt);
    let words = Words::of(sql.as_bytes());
    let has_col_coll = rules.has_column_collations();
    if has_col_coll {
        apply_column_collations(stmt, rules);
    }
    if words.collate || has_col_coll {
        collations(stmt, rules)?;
        rewrite_distinct_collations(stmt, rules);
    }
    if words.operator {
        let mut operators = Operators {
            regexp: rules.has_function("regexp"),
            missing: false,
        };
        visit(stmt, &mut operators);
        if operators.missing {
            let bytes = sql.as_bytes();
            let all = tokens(bytes);
            let word = all.iter().find(|t| t.is(bytes, "regexp"));
            let word = word.map_or("regexp".into(), |t| String::from_utf8_lossy(t.bytes(bytes)));
            return Err(error(format!("no such function: {word}")));
        }
    }
    if rules.has_plain_names() {
        visit(stmt, &mut PlainNames(rules));
    }
    if rules.attached.get() {
        same_names(stmt, rules)?;
    }
    Ok(())
}

/// A collation nothing is compared with may be unknown: `SQLite` looks for it
/// only when it needs it. The engine always does, so it gets another one.
fn collations(stmt: &mut Stmt, rules: &Rules) -> tc::Result<()> {
    /// Of two collations of one value only the outer one counts.
    struct Inside<'a>(&'a Rules);
    impl Visit for Inside<'_> {
        fn expr(&mut self, e: &mut Expr) {
            if let Expr::Collate(inner, _) = e {
                unused_collations(inner, self.0);
            }
        }
    }
    struct Unknown<'a>(&'a Rules, Option<String>);
    impl Visit for Unknown<'_> {
        fn expr(&mut self, e: &mut Expr) {
            if let Expr::Collate(_, name) = e {
                if self.1.is_none() && !self.0.has_collation(name.as_str()) {
                    self.1 = Some(name.as_str().to_string());
                }
            }
        }
    }
    let select = match stmt {
        Stmt::Select(select)
        | Stmt::Insert {
            body: InsertBody::Select(select, _),
            ..
        } => Some(select),
        Stmt::Update(_) | Stmt::Delete { .. } => None,
        // The engine looks for those of the schema itself.
        _ => return Ok(()),
    };
    if let Some(select) = select {
        if select.body.compounds.is_empty() && select.order_by.is_empty() {
            if let OneSelect::Select {
                distinctness: None,
                columns,
                group_by: None,
                ..
            } = &mut select.body.select
            {
                for c in columns {
                    let ResultColumn::Expr(e, _) = c else {
                        continue;
                    };
                    unused_collations(e, rules);
                }
            }
        }
    }
    visit(stmt, &mut Inside(rules));
    let mut unknown = Unknown(rules, None);
    visit(stmt, &mut unknown);
    unknown.1.map_or(Ok(()), |name| {
        Err(error(format!("no such collation sequence: {name}")))
    })
}

/// Gives `e` a collation the engine knows where its own isn't used.
fn unused_collations(mut e: &mut Expr, rules: &Rules) {
    loop {
        e = match e {
            Expr::Parenthesized(one) if one.len() == 1 => &mut one[0],
            Expr::Collate(inner, collation) => {
                if !rules.has_collation(collation.as_str()) {
                    *collation = Name::exact("BINARY".to_string());
                }
                inner
            }
            _ => return,
        };
    }
}

/// At the end of a statement: read with [`joins_in_order`].
pub(crate) const IN_ORDER: &str = "\n/*\u{1}in order*/";

/// Makes the engine join without a hash table. With one the rows come in the
/// order of the second table and those without a partner at the end, where
/// `SQLite` goes through the first table and takes the rows of the other from
/// an index it makes. The engine does the same for `IS`, so `a = b` gets
/// `a IS b AND a IS NOT NULL`.
pub(crate) fn joins_in_order(stmt: &mut Stmt) {
    struct Joins;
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
            on_terms(from, &tables);
            if let Some(e) = where_clause {
                equal_columns(e, &tables);
            }
        }
    }
    visit(stmt, &mut Joins);
}

/// The names the tables of a query have in its expressions, in their order.
fn table_names(from: &FromClause, names: &mut Vec<String>) {
    let joined = from.joins.iter().map(|j| &j.table);
    for table in std::iter::once(&from.select).chain(joined) {
        let (alias, name) = match &**table {
            SelectTable::Table(q, alias, _) | SelectTable::TableCall(q, _, alias) => {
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

fn on_terms(from: &mut FromClause, tables: &[String]) {
    if let SelectTable::Sub(from, _) = &mut *from.select {
        on_terms(from, tables);
    }
    for join in &mut from.joins {
        if let SelectTable::Sub(from, _) = &mut *join.table {
            on_terms(from, tables);
        }
        if let Some(JoinConstraint::On(e)) = &mut join.constraint {
            equal_columns(e, tables);
        }
    }
}

/// [`joins_in_order`] for the terms of a condition.
fn equal_columns(e: &mut Expr, tables: &[String]) {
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
            equal_columns(l, tables);
            equal_columns(r, tables);
        }
        Expr::Binary(l, Operator::Equals, r) => {
            let (Some(left), Some(right)) = (first(l, tables), first(r, tables)) else {
                return;
            };
            if left == usize::MAX || right == usize::MAX || (left == right && left < tables.len()) {
                return;
            }
            let there = Expr::NotNull(if right < left { r.clone() } else { l.clone() });
            let same = Expr::Binary(std::mem::take(l), Operator::Is, std::mem::take(r));
            *e = Expr::Binary(Box::new(same), Operator::And, Box::new(there));
        }
        _ => {}
    }
}

/// The columns the foreign keys of a table name in the other one, by the
/// number `PRAGMA foreign_key_list` gives the key: the last one is 0.
pub(crate) fn foreign_columns(sql: &str) -> Vec<Vec<String>> {
    let Ok((Some(mut cmd), _)) = parse_unnamed(sql) else {
        return Vec::new();
    };
    let Stmt::CreateTable {
        body:
            CreateTableBody::ColumnsAndConstraints {
                columns,
                constraints,
                ..
            },
        ..
    } = statement(&mut cmd)
    else {
        return Vec::new();
    };
    let of_columns = columns.iter().flat_map(|c| &c.constraints);
    let of_columns = of_columns.filter_map(|c| match &c.constraint {
        ColumnConstraint::ForeignKey { clause, .. } => Some(clause),
        _ => None,
    });
    let of_table = constraints.iter().filter_map(|c| match &c.constraint {
        TableConstraint::ForeignKey { clause, .. } => Some(clause),
        _ => None,
    });
    let mut all: Vec<Vec<String>> = of_columns
        .chain(of_table)
        .map(|clause| {
            let names = clause.columns.iter().map(|c| c.col_name.as_str());
            names.map(str::to_string).collect()
        })
        .collect();
    all.reverse();
    all
}

/// Rewrites `CAST(x AS TEXT)`, `CAST(x AS BLOB)`, `a || b`, and `group_concat(x)`
/// in queries/DML so arbitrary non-UTF-8 bytes in BLOBs or TEXT are preserved
/// losslessly via [`crate::rawtext`] while keeping `CAST` affinity and ON CONFLICT
/// index expressions intact.
fn rewrite_raw_text_exprs(stmt: &mut Stmt) {
    if !matches!(
        stmt,
        Stmt::Select(_)
            | Stmt::Insert { .. }
            | Stmt::Update(_)
            | Stmt::Delete { .. }
            | Stmt::CreateTable {
                body: CreateTableBody::AsSelect(_),
                ..
            }
    ) {
        return;
    }
    // Preserve ON CONFLICT index-target expressions verbatim so expression indexes still match.
    let mut indexes = Vec::new();
    if let Stmt::Insert {
        body: InsertBody::Select(_, upsert),
        ..
    } = stmt
    {
        let mut next = upsert.as_deref_mut();
        while let Some(u) = next {
            indexes.push(u.index.take());
            next = u.next.as_deref_mut();
        }
    }
    struct RawTextRewriter;
    impl Visit for RawTextRewriter {
        fn expr(&mut self, e: &mut Expr) {
            match e {
                Expr::Cast {
                    expr,
                    type_name: Some(ty),
                } if !ty.is_array() => {
                    let up = ty.name.to_ascii_uppercase();
                    if !up.contains("INT") {
                        if up.contains("CHAR") || up.contains("CLOB") || up.contains("TEXT") {
                            let inner =
                                std::mem::replace(expr, Box::new(Expr::Literal(Literal::Null)));
                            *expr = Box::new(function_call("__ferric_blob_to_text", vec![inner]));
                        } else if up.contains("BLOB") {
                            let inner =
                                std::mem::replace(expr, Box::new(Expr::Literal(Literal::Null)));
                            *expr = Box::new(function_call("__ferric_text_to_blob", vec![inner]));
                        }
                    }
                }
                Expr::Binary(lhs, Operator::Concat, rhs) => {
                    let a = std::mem::replace(lhs, Box::new(Expr::Literal(Literal::Null)));
                    let b = std::mem::replace(rhs, Box::new(Expr::Literal(Literal::Null)));
                    *e = function_call("__ferric_concat", vec![a, b]);
                }
                Expr::FunctionCall { name, args, .. }
                    if name.as_str().eq_ignore_ascii_case("group_concat")
                        || name.as_str().eq_ignore_ascii_case("string_agg") =>
                {
                    for arg in args.iter_mut() {
                        let inner =
                            std::mem::replace(arg, Box::new(Expr::Literal(Literal::Null)));
                        *arg = Box::new(function_call("__ferric_blob_to_text", vec![inner]));
                    }
                }
                _ => {}
            }
        }
    }
    visit(stmt, &mut RawTextRewriter);
    if !indexes.is_empty() {
        if let Stmt::Insert {
            body: InsertBody::Select(_, upsert),
            ..
        } = stmt
        {
            let mut next = upsert.as_deref_mut();
            for index in indexes {
                let Some(u) = next else { break };
                u.index = index;
                next = u.next.as_deref_mut();
            }
        }
    }
}

fn is_builtin_collation(name: &str) -> bool {
    name.eq_ignore_ascii_case("binary")
        || name.eq_ignore_ascii_case("nocase")
        || name.eq_ignore_ascii_case("rtrim")
}

/// Emulates `WITHOUT ROWID` tables on top of ordinary Turso B-tree tables
/// (where UPDATE, DELETE, REPLACE, UPSERT, secondary UNIQUE indexes, and
/// FOREIGN KEY actions all work) while enforcing SQLite's `WITHOUT ROWID`
/// constraints (PRIMARY KEY required, no AUTOINCREMENT, PK columns NOT NULL).
fn adapt_without_rowid(
    tbl_name: &QualifiedName,
    body: &mut CreateTableBody,
    rules: &Rules,
) -> tc::Result<()> {
    let CreateTableBody::ColumnsAndConstraints {
        columns,
        constraints,
        options,
    } = body
    else {
        return Ok(());
    };
    if options.without_rowid_text.is_none() {
        return Ok(());
    }
    let mut pk_cols: Vec<String> = Vec::new();
    let mut has_autoinc = false;
    for col in columns.iter() {
        for nc in &col.constraints {
            if let ColumnConstraint::PrimaryKey { auto_increment, .. } = nc.constraint {
                pk_cols.push(col.col_name.as_str().to_string());
                has_autoinc |= auto_increment;
            }
        }
    }
    for nc in constraints.iter() {
        if let TableConstraint::PrimaryKey {
            columns: pkc,
            auto_increment,
            ..
        } = &nc.constraint
        {
            has_autoinc |= *auto_increment;
            for sc in pkc {
                if let Expr::Id(n) | Expr::Name(n) = &*sc.expr {
                    pk_cols.push(n.as_str().to_string());
                }
            }
        }
    }
    if pk_cols.is_empty() {
        return Err(error(format!(
            "PRIMARY KEY missing on table {}",
            tbl_name.name.as_str()
        )));
    }
    if has_autoinc {
        return Err(error(
            "AUTOINCREMENT not allowed on WITHOUT ROWID tables".to_string(),
        ));
    }
    for col in columns.iter_mut() {
        if pk_cols
            .iter()
            .any(|p| p.eq_ignore_ascii_case(col.col_name.as_str()))
        {
            let has_nn = col.constraints.iter().any(|nc| {
                matches!(
                    nc.constraint,
                    ColumnConstraint::NotNull {
                        nullable: false,
                        ..
                    }
                )
            });
            if !has_nn {
                col.constraints.push(tc::ast::NamedColumnConstraint {
                    name: None,
                    constraint: ColumnConstraint::NotNull {
                        nullable: false,
                        conflict_clause: None,
                    },
                });
            }
        }
    }
    options.without_rowid_text = None;
    rules.mark_without_rowid(tbl_name.name.as_str());
    Ok(())
}

/// Reorders composite `FOREIGN KEY(y, x) REFERENCES p(b, a)` column lists to
/// match the order of `p`'s primary key or unique index so Turso can match them.
fn reorder_foreign_keys(tbl_name: &QualifiedName, body: &mut CreateTableBody, rules: &Rules) {
    let CreateTableBody::ColumnsAndConstraints { constraints, .. } = body else {
        return;
    };
    let db = tbl_name.namespace.as_ref().map(Name::as_str);
    for c in constraints {
        let TableConstraint::ForeignKey {
            columns, clause, ..
        } = &mut c.constraint
        else {
            continue;
        };
        if columns.len() < 2 || clause.columns.len() != columns.len() {
            continue;
        }
        let keys = rules.unique_keys(db, clause.tbl_name.as_str());
        for key in keys {
            if key.len() != clause.columns.len() {
                continue;
            }
            let exact = key
                .iter()
                .zip(clause.columns.iter())
                .all(|(k, c)| k.eq_ignore_ascii_case(c.col_name.as_str()));
            if exact {
                break;
            }
            let mut perm = Vec::with_capacity(key.len());
            for k in &key {
                let Some(pos) = clause
                    .columns
                    .iter()
                    .position(|c| c.col_name.as_str().eq_ignore_ascii_case(k))
                else {
                    perm.clear();
                    break;
                };
                if perm.contains(&pos) {
                    perm.clear();
                    break;
                }
                perm.push(pos);
            }
            if perm.len() == key.len() {
                *columns = perm.iter().map(|&i| columns[i].clone()).collect();
                clause.columns = perm.iter().map(|&i| clause.columns[i].clone()).collect();
                break;
            }
        }
    }
}

/// Strips custom collations from `CREATE TABLE` column/table constraints so
/// Turso accepts creating the table, while recording them in [`Rules`] so
/// comparisons, sorting, and UNIQUE constraints enforce the custom collation.
fn strip_table_custom_collations(
    tbl_name: &QualifiedName,
    body: &mut CreateTableBody,
    rules: &Rules,
) {
    let CreateTableBody::ColumnsAndConstraints {
        columns,
        constraints,
        ..
    } = body
    else {
        return;
    };
    let table = tbl_name.name.as_str();
    rules.drop_table_meta(table);
    for col in columns {
        let col_name = col.col_name.as_str().to_string();
        let mut custom_coll = None;
        let mut is_unique = false;
        col.constraints.retain(|nc| match &nc.constraint {
            ColumnConstraint::Collate { collation_name }
                if !is_builtin_collation(collation_name.as_str()) =>
            {
                custom_coll = Some(collation_name.as_str().to_string());
                false
            }
            ColumnConstraint::Unique(_) | ColumnConstraint::PrimaryKey { .. } => {
                is_unique = true;
                true
            }
            _ => true,
        });
        if let Some(coll) = custom_coll {
            rules.set_column_collation(table, &col_name, &coll);
            if is_unique {
                rules.add_unique_custom(table, vec![col_name], vec![coll]);
            }
        }
    }
    for nc in constraints {
        let cols_opt = match &mut nc.constraint {
            TableConstraint::Unique { columns, .. }
            | TableConstraint::PrimaryKey { columns, .. } => Some(columns),
            _ => None,
        };
        let Some(cols) = cols_opt else { continue };
        let mut names = Vec::new();
        let mut colls = Vec::new();
        let mut any_custom = false;
        for sc in cols.iter_mut() {
            let (col_name, explicit) = strip_expr_custom_collate(&mut sc.expr);
            let Some(col_name) = col_name else {
                any_custom = false;
                break;
            };
            let coll = explicit.or_else(|| rules.column_collation(table, &col_name));
            if let Some(c) = coll {
                if !is_builtin_collation(&c) {
                    any_custom = true;
                }
                colls.push(c);
            } else {
                colls.push("BINARY".to_string());
            }
            names.push(col_name);
        }
        if any_custom {
            rules.add_unique_custom(table, names, colls);
        }
    }
}

fn strip_expr_custom_collate(expr: &mut Box<Expr>) -> (Option<String>, Option<String>) {
    let mut explicit = None;
    loop {
        match &mut **expr {
            Expr::Collate(inner, name) if !is_builtin_collation(name.as_str()) => {
                if explicit.is_none() {
                    explicit = Some(name.as_str().to_string());
                }
                let next = std::mem::replace(inner, Box::new(Expr::Literal(Literal::Null)));
                *expr = next;
            }
            Expr::Id(n) | Expr::Name(n) => return (Some(n.as_str().to_string()), explicit),
            _ => return (None, explicit),
        }
    }
}

/// Strips custom collations from `CREATE [UNIQUE] INDEX` columns so Turso can
/// create the index; for `UNIQUE` indexes, records uniqueness verification.
fn strip_index_custom_collations(
    unique: bool,
    table: &str,
    columns: &mut [SortedColumn],
    rules: &Rules,
) {
    let mut names = Vec::new();
    let mut colls = Vec::new();
    let mut any_custom = false;
    for sc in columns.iter_mut() {
        let (col_name, explicit) = strip_expr_custom_collate(&mut sc.expr);
        if let Some(c) = &explicit {
            if !is_builtin_collation(c) {
                any_custom = true;
            }
        }
        if let Some(name) = col_name {
            let coll = explicit.or_else(|| rules.column_collation(table, &name));
            if let Some(c) = &coll {
                if !is_builtin_collation(c) {
                    any_custom = true;
                }
            }
            names.push(name);
            colls.push(coll.unwrap_or_else(|| "BINARY".to_string()));
        } else {
            any_custom = false;
        }
    }
    if unique && any_custom && !names.is_empty() {
        rules.add_unique_custom(table, names, colls);
    }
}

/// Propagates default custom column collations (recorded from `CREATE TABLE`)
/// into `WHERE`/`ON`/`HAVING` comparisons and `ORDER BY` terms.
fn apply_column_collations(stmt: &mut Stmt, rules: &Rules) {
    fn from_tables(from: &FromClause) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for t in std::iter::once(&from.select).chain(from.joins.iter().map(|j| &j.table)) {
            if let SelectTable::Table(q, alias, _) = &**t {
                let real = q.name.as_str().to_ascii_lowercase();
                let visible = alias
                    .as_ref()
                    .map(|a| match a {
                        As::As(n)
                        | As::Elided(n)
                        | As::ImplicitColumnName(n)
                        | As::ReplacedColumnName(n) => n.as_str().to_ascii_lowercase(),
                    })
                    .unwrap_or_else(|| real.clone());
                out.push((visible, real));
            }
        }
        out
    }

    fn lookup_col(tables: &[(String, String)], expr: &Expr, rules: &Rules) -> Option<String> {
        match expr {
            Expr::Parenthesized(v) if v.len() == 1 => lookup_col(tables, &v[0], rules),
            Expr::Id(c) | Expr::Name(c) => {
                let mut found = None;
                for (_, real) in tables {
                    if let Some(coll) = rules.column_collation(real, c.as_str()) {
                        if found.is_some() {
                            return None;
                        }
                        found = Some(coll);
                    }
                }
                found
            }
            Expr::Qualified(t, c) => {
                let t_low = t.as_str().to_ascii_lowercase();
                tables
                    .iter()
                    .find(|(vis, _)| *vis == t_low)
                    .and_then(|(_, real)| rules.column_collation(real, c.as_str()))
            }
            _ => None,
        }
    }

    fn has_explicit_collate(expr: &Expr) -> bool {
        match expr {
            Expr::Collate(..) => true,
            Expr::Parenthesized(v) if v.len() == 1 => has_explicit_collate(&v[0]),
            _ => false,
        }
    }

    fn wrap_expr(expr: &mut Box<Expr>, coll: String) {
        let inner = std::mem::replace(expr, Box::new(Expr::Literal(Literal::Null)));
        *expr = Box::new(Expr::Collate(inner, Name::exact(coll)));
    }

    fn rewrite_expr_cmp(expr: &mut Expr, tables: &[(String, String)], rules: &Rules) {
        let _ = walk_expr_mut(expr, &mut |e: &mut Expr| {
            match e {
                Expr::Binary(lhs, op, rhs)
                    if matches!(
                        op,
                        Operator::Equals
                            | Operator::NotEquals
                            | Operator::Less
                            | Operator::LessEquals
                            | Operator::Greater
                            | Operator::GreaterEquals
                            | Operator::Is
                            | Operator::IsNot
                    ) =>
                {
                    if !has_explicit_collate(lhs) && !has_explicit_collate(rhs) {
                        if let Some(coll) = lookup_col(tables, lhs, rules) {
                            wrap_expr(lhs, coll);
                        } else if let Some(coll) = lookup_col(tables, rhs, rules) {
                            wrap_expr(rhs, coll);
                        }
                    }
                }
                Expr::InList { lhs, .. } if !has_explicit_collate(lhs) => {
                    if let Some(coll) = lookup_col(tables, lhs, rules) {
                        wrap_expr(lhs, coll);
                    }
                }
                Expr::Between { lhs, .. } if !has_explicit_collate(lhs) => {
                    if let Some(coll) = lookup_col(tables, lhs, rules) {
                        wrap_expr(lhs, coll);
                    }
                }
                Expr::Subquery(_) | Expr::Exists(_) | Expr::InSelect { .. } => {
                    return Ok(WalkControl::SkipChildren);
                }
                _ => {}
            }
            Ok(WalkControl::Continue)
        });
    }

    fn walk_select(s: &mut Select, rules: &Rules) {
        if let Some(w) = &mut s.with {
            for cte in &mut w.ctes {
                walk_select(&mut cte.select, rules);
            }
        }
        let mut first_tables = Vec::new();
        if let OneSelect::Select {
            from: Some(from), ..
        } = &s.body.select
        {
            first_tables = from_tables(from);
        }
        walk_one(&mut s.body.select, rules);
        for c in &mut s.body.compounds {
            walk_one(&mut c.select, rules);
        }
        if !first_tables.is_empty() {
            for term in &mut s.order_by {
                if !has_explicit_collate(&term.expr) {
                    if let Some(coll) = lookup_col(&first_tables, &term.expr, rules) {
                        wrap_expr(&mut term.expr, coll);
                    }
                }
            }
        }
    }

    fn walk_one(one: &mut OneSelect, rules: &Rules) {
        let OneSelect::Select {
            columns,
            from,
            where_clause,
            group_by,
            ..
        } = one
        else {
            return;
        };
        let tables = from.as_ref().map(from_tables).unwrap_or_default();
        if !tables.is_empty() {
            if let Some(w) = where_clause {
                rewrite_expr_cmp(w, &tables, rules);
            }
            if let Some(g) = group_by {
                for e in &mut g.exprs {
                    if !has_explicit_collate(e) {
                        if let Some(coll) = lookup_col(&tables, e, rules) {
                            wrap_expr(e, coll);
                        }
                    }
                }
                if let Some(h) = &mut g.having {
                    rewrite_expr_cmp(h, &tables, rules);
                }
            }
            for c in columns.iter_mut() {
                if let ResultColumn::Expr(e, _) = c {
                    rewrite_expr_cmp(e, &tables, rules);
                }
            }
        }
        if let Some(from) = from {
            for t in std::iter::once(&mut from.select)
                .chain(from.joins.iter_mut().map(|j| &mut j.table))
            {
                if let SelectTable::Select { select, .. } = &mut **t {
                    walk_select(select, rules);
                }
            }
        }
    }

    match stmt {
        Stmt::Select(s) => walk_select(s, rules),
        Stmt::Update(u) => {
            let tbl = u.tbl_name.name.as_str().to_ascii_lowercase();
            let tables = vec![(tbl.clone(), tbl)];
            if let Some(w) = &mut u.where_clause {
                rewrite_expr_cmp(w, &tables, rules);
            }
        }
        Stmt::Delete {
            tbl_name,
            where_clause,
            ..
        } => {
            let tbl = tbl_name.name.as_str().to_ascii_lowercase();
            let tables = vec![(tbl.clone(), tbl)];
            if let Some(w) = where_clause {
                rewrite_expr_cmp(w, &tables, rules);
            }
        }
        Stmt::Insert {
            body: InsertBody::Select(s, _),
            ..
        } => walk_select(s, rules),
        _ => {}
    }
}

/// Rewrites `SELECT DISTINCT expr COLLATE <custom>` and `fn(DISTINCT expr COLLATE <custom>)`
/// to wrap the expression in `__ferric_canon(slot, '<custom>', inner)` so Turso's
/// binary `DISTINCT` deduplicates using the user-registered collation.
fn rewrite_distinct_collations(stmt: &mut Stmt, rules: &Rules) {
    fn extract_custom_collate(expr: &mut Box<Expr>) -> Option<String> {
        match &mut **expr {
            Expr::Parenthesized(v) if v.len() == 1 => {
                if let Some(coll) = extract_custom_collate(&mut v[0]) {
                    let inner = std::mem::replace(&mut v[0], Box::new(Expr::Literal(Literal::Null)));
                    *expr = inner;
                    return Some(coll);
                }
                None
            }
            Expr::Collate(inner, name) if !is_builtin_collation(name.as_str()) => {
                let coll = name.as_str().to_string();
                let next = std::mem::replace(inner, Box::new(Expr::Literal(Literal::Null)));
                *expr = next;
                Some(coll)
            }
            _ => None,
        }
    }

    fn wrap_canon(expr: &mut Box<Expr>, coll: String, slot: i64) {
        let inner = std::mem::replace(expr, Box::new(Expr::Literal(Literal::Null)));
        *expr = Box::new(Expr::FunctionCall {
            name: Name::exact("__ferric_canon".to_string()),
            distinctness: None,
            args: vec![
                Box::new(Expr::Literal(Literal::Numeric(slot.to_string()))),
                Box::new(Expr::Literal(Literal::String(format!(
                    "'{}'",
                    coll.replace('\'', "''")
                )))),
                inner,
            ],
            order_by: Vec::new(),
            within_group: Vec::new(),
            filter_over: FunctionTail {
                filter_clause: None,
                over_clause: None,
            },
            schema_expr: SchemaExprCall::default(),
        });
    }

    struct DistinctCustom<'a>(&'a Rules);
    impl Visit for DistinctCustom<'_> {
        fn select(&mut self, s: &mut OneSelect) {
            let OneSelect::Select {
                distinctness: Some(SelectDistinctness::Distinct),
                columns,
                ..
            } = s
            else {
                return;
            };
            for col in columns.iter_mut() {
                let ResultColumn::Expr(expr, alias) = col else {
                    continue;
                };
                let orig_name = if alias.is_none() {
                    match &**expr {
                        Expr::Collate(inner, _) => match &**inner {
                            Expr::Id(n) | Expr::Name(n) | Expr::Qualified(_, n) => Some(n.clone()),
                            _ => None,
                        },
                        _ => None,
                    }
                } else {
                    None
                };
                if let Some(coll) = extract_custom_collate(expr) {
                    if let Some(n) = orig_name {
                        *alias = Some(As::As(n));
                    }
                    let slot = self.0.next_distinct_slot();
                    wrap_canon(expr, coll, slot);
                }
            }
        }

        fn expr(&mut self, e: &mut Expr) {
            let Expr::FunctionCall {
                distinctness: Some(Distinctness::Distinct),
                args,
                ..
            } = e
            else {
                return;
            };
            for arg in args.iter_mut() {
                if let Some(coll) = extract_custom_collate(arg) {
                    let slot = self.0.next_distinct_slot();
                    wrap_canon(arg, coll, slot);
                }
            }
        }
    }

    let mut v = DistinctCustom(rules);
    visit(stmt, &mut v);
}

/// Counts the result columns of a `SELECT` when determinable from AST + schema.
fn select_column_count(select: &Select, rules: &Rules) -> Option<usize> {
    match &select.body.select {
        OneSelect::Values(rows) => rows.first().map(Vec::len),
        OneSelect::Select { columns, from, .. } => {
            let mut total = 0usize;
            for col in columns {
                match col {
                    ResultColumn::Expr(..) => total += 1,
                    ResultColumn::Star => {
                        let from = from.as_ref()?;
                        for t in std::iter::once(&from.select)
                            .chain(from.joins.iter().map(|j| &j.table))
                        {
                            let SelectTable::Table(q, _, _) = &**t else {
                                return None;
                            };
                            let (_, cols) = rules.table(
                                q.namespace.as_ref().map(Name::as_str),
                                q.name.as_str(),
                            )?;
                            total += cols.len();
                        }
                    }
                    ResultColumn::TableStar(tbl) => {
                        let (_, cols) = rules.table(None, tbl.as_str())?;
                        total += cols.len();
                    }
                }
            }
            Some(total)
        }
    }
}

/// When `turso_parser` rejects `CREATE VIEW v(x) AS SELECT a, b ...` at parse
/// time for a column-count mismatch, rewrites the view body to `SELECT NULL, ...`
/// with the declared column count and records the deferred error in [`Rules`]
/// so `CREATE VIEW` succeeds and querying `v` reports SQLite's error.
fn deferred_bad_view_sql(sql: &str, msg: &str, rules: Option<&Rules>) -> Option<String> {
    let rest = msg.strip_prefix("expected ")?;
    let (want_s, rest) = rest.split_once(" columns for ")?;
    let (view_raw, got_s) = rest.split_once(" but got ")?;
    let want: usize = want_s.parse().ok()?;
    let got: usize = got_s.parse().ok()?;
    let view = view_raw.trim_matches('\'');
    let bytes = sql.as_bytes();
    let all = tokens(bytes);
    if !all.first()?.is(bytes, "create") {
        return None;
    }
    let as_pos = all.iter().position(|t| t.is(bytes, "as"))?;
    let head = sql.get(..all[as_pos].end)?;
    if let Some(rules) = rules {
        rules.set_bad_view(
            view,
            format!("expected {want} columns for '{view}' but got {got}"),
        );
    }
    let nulls = std::iter::repeat_n("NULL", want.max(1))
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!("{head} SELECT {nulls}"))
}

/// Defers `CREATE VIEW v(cols) AS SELECT ...` column-count mismatches until the
/// view is queried, matching C SQLite.
fn defer_mismatched_view(
    view_name: &QualifiedName,
    columns: &[turso_core::ast::IndexedColumn],
    select: &mut Select,
    rules: &Rules,
) {
    let name = view_name.name.as_str();
    if columns.is_empty() {
        return;
    }
    let Some(got) = select_column_count(select, rules) else {
        return;
    };
    if got == columns.len() {
        return;
    }
    rules.set_bad_view(
        name,
        format!("expected {} columns for '{}' but got {got}", columns.len(), name),
    );
    let nulls = (0..columns.len())
        .map(|_| ResultColumn::Expr(Box::new(Expr::Literal(Literal::Null)), None))
        .collect();
    *select = Select {
        with: None,
        body: SelectBody {
            select: OneSelect::Select {
                distinctness: None,
                columns: nulls,
                from: None,
                where_clause: None,
                group_by: None,
                window_clause: Vec::new(),
            },
            compounds: Vec::new(),
        },
        order_by: Vec::new(),
        limit: None,
    };
}

fn check_bad_views(stmt: &mut Stmt, rules: &Rules) -> tc::Result<()> {
    struct Check<'a>(&'a Rules, Option<String>);
    impl Visit for Check<'_> {
        fn qualified(&mut self, q: &mut QualifiedName) {
            if self.1.is_none() {
                if let Some(msg) = self.0.bad_view_error(q.name.as_str()) {
                    self.1 = Some(msg);
                }
            }
        }
    }
    let mut check = Check(rules, None);
    visit(stmt, &mut check);
    check.1.map_or(Ok(()), |m| Err(error(m)))
}

/// Rewrites `rowid` / `_rowid_` / `oid` selected from a subquery that does not
/// expose such a column into `NULL`, matching C SQLite.
fn rewrite_subquery_rowid(stmt: &mut Stmt) {
    fn is_rowid_name(s: &str) -> bool {
        s.eq_ignore_ascii_case("rowid")
            || s.eq_ignore_ascii_case("_rowid_")
            || s.eq_ignore_ascii_case("oid")
    }

    fn sub_exposes(select: &Select, target: &str) -> bool {
        match &select.body.select {
            OneSelect::Values(_) => false,
            OneSelect::Select { columns, .. } => columns.iter().any(|c| match c {
                ResultColumn::Star | ResultColumn::TableStar(_) => true,
                ResultColumn::Expr(e, alias) => {
                    if let Some(a) = alias {
                        let name = match a {
                            As::As(n)
                            | As::Elided(n)
                            | As::ImplicitColumnName(n)
                            | As::ReplacedColumnName(n) => n.as_str(),
                        };
                        if name.eq_ignore_ascii_case(target) {
                            return true;
                        }
                    }
                    match &**e {
                        Expr::Id(n) | Expr::Name(n) | Expr::Qualified(_, n) => {
                            n.as_str().eq_ignore_ascii_case(target)
                        }
                        _ => false,
                    }
                }
            }),
        }
    }

    fn replace_in_expr(expr: &mut Expr, bare_allowed: &[bool; 3], aliases: &[(String, [bool; 3])]) {
        let idx = |s: &str| {
            if s.eq_ignore_ascii_case("rowid") {
                Some(0)
            } else if s.eq_ignore_ascii_case("_rowid_") {
                Some(1)
            } else if s.eq_ignore_ascii_case("oid") {
                Some(2)
            } else {
                None
            }
        };
        let _ = walk_expr_mut(expr, &mut |e: &mut Expr| {
            match e {
                Expr::Id(n) | Expr::Name(n) => {
                    if let Some(i) = idx(n.as_str()) {
                        if bare_allowed[i] {
                            *e = Expr::Literal(Literal::Null);
                        }
                    }
                }
                Expr::Qualified(t, c) => {
                    if let Some(i) = idx(c.as_str()) {
                        if aliases
                            .iter()
                            .any(|(a, allow)| a.eq_ignore_ascii_case(t.as_str()) && allow[i])
                        {
                            *e = Expr::Literal(Literal::Null);
                        }
                    }
                }
                Expr::Subquery(_) | Expr::Exists(_) | Expr::InSelect { .. } => {
                    return Ok(WalkControl::SkipChildren);
                }
                _ => {}
            }
            Ok(WalkControl::Continue)
        });
    }

    struct SubRowid;
    impl Visit for SubRowid {
        fn select(&mut self, s: &mut OneSelect) {
            let OneSelect::Select {
                columns,
                from: Some(from),
                where_clause,
                group_by,
                ..
            } = s
            else {
                return;
            };
            let mut all_sub = true;
            let mut bare_allowed = [true; 3];
            let mut aliases: Vec<(String, [bool; 3])> = Vec::new();
            for t in std::iter::once(&from.select).chain(from.joins.iter().map(|j| &j.table)) {
                match &**t {
                    SelectTable::Select { select, alias, .. } => {
                        let allow = [
                            !sub_exposes(select, "rowid"),
                            !sub_exposes(select, "_rowid_"),
                            !sub_exposes(select, "oid"),
                        ];
                        for i in 0..3 {
                            bare_allowed[i] &= allow[i];
                        }
                        if let Some(a) = alias {
                            let name = match a {
                                As::As(n)
                                | As::Elided(n)
                                | As::ImplicitColumnName(n)
                                | As::ReplacedColumnName(n) => n.as_str().to_string(),
                            };
                            aliases.push((name, allow));
                        }
                    }
                    _ => {
                        all_sub = false;
                        bare_allowed = [false; 3];
                    }
                }
            }
            if !all_sub && aliases.is_empty() {
                return;
            }
            if !bare_allowed.iter().any(|&b| b) && aliases.is_empty() {
                return;
            }
            for c in columns.iter_mut() {
                let ResultColumn::Expr(e, alias) = c else {
                    continue;
                };
                if alias.is_none() {
                    if let Expr::Id(n) | Expr::Name(n) = &**e {
                        if is_rowid_name(n.as_str()) {
                            let i = if n.as_str().eq_ignore_ascii_case("rowid") {
                                0
                            } else if n.as_str().eq_ignore_ascii_case("_rowid_") {
                                1
                            } else {
                                2
                            };
                            if bare_allowed[i] {
                                *alias = Some(As::As(n.clone()));
                                **e = Expr::Literal(Literal::Null);
                                continue;
                            }
                        }
                    }
                }
                replace_in_expr(e, &bare_allowed, &aliases);
            }
            if let Some(w) = where_clause {
                replace_in_expr(w, &bare_allowed, &aliases);
            }
            if let Some(g) = group_by {
                for e in &mut g.exprs {
                    replace_in_expr(e, &bare_allowed, &aliases);
                }
                if let Some(h) = &mut g.having {
                    replace_in_expr(h, &bare_allowed, &aliases);
                }
            }
        }
    }

    let mut v = SubRowid;
    visit(stmt, &mut v);
}

/// The words in a statement that need a closer look, found in one pass.
#[derive(Default)]
struct Words {
    collate: bool,
    /// `MATCH` or `REGEXP`.
    operator: bool,
}

impl Words {
    fn of(sql: &[u8]) -> Self {
        let mut found = Words::default();
        unquoted(sql, |part| {
            for (i, b) in part.iter().enumerate() {
                let is = |word: &[u8]| {
                    let there = part.get(i..i + word.len());
                    there.is_some_and(|s| s.eq_ignore_ascii_case(word))
                };
                match b {
                    b'c' | b'C' => found.collate |= is(b"collate"),
                    b'm' | b'M' => found.operator |= is(b"match"),
                    b'r' | b'R' => found.operator |= is(b"regexp"),
                    _ => {}
                }
            }
            false
        });
        found
    }
}

#[allow(clippy::vec_box)] // what the tree has
fn function_call(name: &str, args: Vec<Box<Expr>>) -> Expr {
    Expr::FunctionCall {
        name: Name::exact(name.to_string()),
        distinctness: None,
        args,
        order_by: Vec::new(),
        within_group: Vec::new(),
        filter_over: FunctionTail {
            filter_clause: None,
            over_clause: None,
        },
        schema_expr: SchemaExprCall::default(),
    }
}

/// `x MATCH y` is `match(y, x)`, which the engine only has for its own
/// index, and `x REGEXP y` is a function `SQLite` doesn't have.
struct Operators {
    regexp: bool,
    missing: bool,
}

impl Visit for Operators {
    fn expr(&mut self, e: &mut Expr) {
        let Expr::Like {
            lhs,
            not,
            op,
            rhs,
            escape,
        } = e
        else {
            return;
        };
        match op {
            LikeOperator::Match => {
                let mut args = vec![std::mem::take(rhs), std::mem::take(lhs)];
                args.extend(escape.take());
                let call = function_call("match", args);
                *e = if *not {
                    Expr::Unary(UnaryOperator::Not, Box::new(call))
                } else {
                    call
                };
            }
            LikeOperator::Regexp if !self.regexp => self.missing = true,
            _ => {}
        }
    }
}

/// Names of attached databases that aren't plain words, as the engine knows
/// them ([`Rules::plain_name`]).
struct PlainNames<'a>(&'a Rules);

impl PlainNames<'_> {
    fn change(&self, name: &mut Name) {
        if let Some(plain) = self.0.attached_as(name.as_str()) {
            *name = Name::exact(plain);
        }
    }
}

impl Visit for PlainNames<'_> {
    fn expr(&mut self, e: &mut Expr) {
        if let Expr::DoublyQualified(db, _, _) = e {
            self.change(db);
        }
    }

    fn qualified(&mut self, q: &mut QualifiedName) {
        if let Some(db) = &mut q.namespace {
            self.change(db);
        }
    }

    fn database(&mut self, e: &mut Expr) {
        let name = match &*e {
            Expr::Literal(Literal::String(s)) => Name::from_string(s),
            Expr::Id(n) | Expr::Name(n) => n.clone(),
            _ => return,
        };
        if let Some(plain) = self.0.attached_as(name.as_str()) {
            *e = Expr::Id(Name::exact(plain));
        }
    }
}

// Tables of the same name in two databases.

/// A table of a FROM clause that shares its name with another one.
struct Twin {
    database: String,
    table: String,
    /// The name it gets.
    alias: String,
    columns: Vec<String>,
}

/// Gives tables of one name in two databases (`FROM t, x.t`) names of their
/// own: the engine tells tables apart by the name alone.
fn same_names(stmt: &mut Stmt, rules: &Rules) -> tc::Result<()> {
    struct Queries<'a>(&'a Rules, Option<LimboError>);
    impl Visit for Queries<'_> {
        fn select(&mut self, s: &mut OneSelect) {
            if self.1.is_none() {
                self.1 = same_names_in(s, self.0).err();
            }
        }
    }
    let mut queries = Queries(rules, None);
    visit(stmt, &mut queries);
    queries.1.map_or(Ok(()), Err)
}

fn unnamed_tables(from: &mut FromClause) -> Vec<&mut Box<SelectTable>> {
    std::iter::once(&mut from.select)
        .chain(from.joins.iter_mut().map(|j| &mut j.table))
        .filter(|t| matches!(***t, SelectTable::Table(_, None, _)))
        .collect()
}

fn same_names_in(select: &mut OneSelect, rules: &Rules) -> tc::Result<()> {
    let OneSelect::Select {
        columns,
        from: Some(from),
        ..
    } = select
    else {
        return Ok(());
    };
    if from.joins.is_empty() {
        return Ok(());
    }
    let mut twins: Vec<Twin> = Vec::new();
    {
        let tables = unnamed_tables(from);
        let names: Vec<(Option<String>, String)> = tables
            .iter()
            .filter_map(|t| match &***t {
                SelectTable::Table(q, _, _) => Some((
                    q.namespace.as_ref().map(|n| n.as_str().to_string()),
                    q.name.as_str().to_string(),
                )),
                _ => None,
            })
            .collect();
        for (i, t) in tables.into_iter().enumerate() {
            let (database, table) = &names[i];
            let other = |j: usize, (d, t): &(Option<String>, String)| {
                j != i && t.eq_ignore_ascii_case(table) && d != database
            };
            if !names.iter().enumerate().any(|(j, n)| other(j, n)) {
                continue;
            }
            let Some((database, columns)) = rules.table(database.as_deref(), table) else {
                return Ok(());
            };
            let alias = format!("{database}.{table}");
            if let SelectTable::Table(_, name, _) = &mut **t {
                *name = Some(As::As(Name::exact(alias.clone())));
            }
            twins.push(Twin {
                database,
                table: table.clone(),
                alias,
                columns,
            });
        }
    }
    if twins.is_empty() {
        return Ok(());
    }
    *columns = std::mem::take(columns)
        .into_iter()
        .flat_map(|c| match &c {
            ResultColumn::TableStar(t) => {
                let of: Vec<ResultColumn> = twins
                    .iter()
                    .filter(|w| w.table.eq_ignore_ascii_case(t.as_str()))
                    .map(|w| ResultColumn::TableStar(Name::exact(w.alias.clone())))
                    .collect();
                if of.is_empty() {
                    vec![c]
                } else {
                    of
                }
            }
            _ => vec![c],
        })
        .collect();
    let mut names = TwinNames {
        twins,
        refused: None,
    };
    visit_one(select, &mut names);
    names.refused.map_or(Ok(()), Err)
}

struct TwinNames {
    twins: Vec<Twin>,
    refused: Option<LimboError>,
}

impl Visit for TwinNames {
    fn expr(&mut self, e: &mut Expr) {
        let twin = match &*e {
            Expr::DoublyQualified(db, t, c) => self
                .twins
                .iter()
                .find(|w| {
                    w.table.eq_ignore_ascii_case(t.as_str())
                        && w.database.eq_ignore_ascii_case(db.as_str())
                })
                .map(|w| (w, c)),
            Expr::Qualified(t, c) => {
                let mut with = self.twins.iter().filter(|w| {
                    w.table.eq_ignore_ascii_case(t.as_str())
                        && w.columns.iter().any(|n| n.eq_ignore_ascii_case(c.as_str()))
                });
                let first = with.next();
                if with.next().is_some() {
                    self.refused = Some(error(format!(
                        "ambiguous column name: {}.{}",
                        t.as_str(),
                        c.as_str()
                    )));
                    return;
                }
                first.map(|w| (w, c))
            }
            _ => None,
        };
        if let Some((twin, column)) = twin {
            *e = Expr::Qualified(Name::exact(twin.alias.clone()), column.clone());
        }
    }

    /// A query inside that reads a table of the same name hides the outer
    /// one from its expressions, which this doesn't follow.
    fn table(&mut self, t: &mut SelectTable) {
        if let SelectTable::Table(q, None, _) = t {
            if self
                .twins
                .iter()
                .any(|w| w.table.eq_ignore_ascii_case(q.name.as_str()))
            {
                self.refused = Some(error(format!("ambiguous table name: {}", q.name.as_str())));
            }
        }
    }
}

// A walk through a whole statement.

/// What [`visit`] calls, with each part before the parts inside it.
pub(crate) trait Visit {
    /// An expression that is not part of another one.
    fn root(&mut self, _: &mut Expr) {}
    /// Every expression.
    fn expr(&mut self, _: &mut Expr) {}
    /// The name of a table, view, index, trigger or pragma.
    fn qualified(&mut self, _: &mut QualifiedName) {}
    /// The name of a database that stands alone.
    fn database(&mut self, _: &mut Expr) {}
    fn select(&mut self, _: &mut OneSelect) {}
    fn table(&mut self, _: &mut SelectTable) {}
    fn column(&mut self, _: &mut ResultColumn) {}
    /// The text of a CHECK constraint.
    fn check(&mut self, _: &mut Option<String>) {}
}

fn visit_expr(e: &mut Expr, v: &mut dyn Visit) {
    v.root(e);
    let _ = walk_expr_mut(e, &mut |e: &mut Expr| {
        v.expr(e);
        match e {
            Expr::Exists(s) | Expr::Subquery(s) | Expr::InSelect { rhs: s, .. } => {
                visit_select(s, v);
            }
            Expr::InTable { rhs, .. } => v.qualified(rhs),
            _ => {}
        }
        Ok(WalkControl::Continue)
    });
}

fn visit_with(with: &mut Option<With>, v: &mut dyn Visit) {
    for cte in with.iter_mut().flat_map(|w| &mut w.ctes) {
        visit_select(&mut cte.select, v);
    }
}

pub(crate) fn visit_select(s: &mut Select, v: &mut dyn Visit) {
    visit_with(&mut s.with, v);
    visit_one(&mut s.body.select, v);
    for c in &mut s.body.compounds {
        visit_one(&mut c.select, v);
    }
    for t in &mut s.order_by {
        visit_expr(&mut t.expr, v);
    }
    if let Some(limit) = &mut s.limit {
        visit_expr(&mut limit.expr, v);
        if let Some(offset) = &mut limit.offset {
            visit_expr(offset, v);
        }
    }
}

fn visit_one(s: &mut OneSelect, v: &mut dyn Visit) {
    v.select(s);
    match s {
        OneSelect::Values(rows) => {
            for e in rows.iter_mut().flatten() {
                visit_expr(e, v);
            }
        }
        OneSelect::Select {
            columns,
            from,
            where_clause,
            group_by,
            window_clause,
            ..
        } => {
            visit_columns(columns, v);
            if let Some(from) = from {
                visit_from(from, v);
            }
            if let Some(e) = where_clause {
                visit_expr(e, v);
            }
            if let Some(group) = group_by {
                for e in &mut group.exprs {
                    visit_expr(e, v);
                }
                if let Some(e) = &mut group.having {
                    visit_expr(e, v);
                }
            }
            for w in window_clause {
                visit_window(&mut w.window, v);
            }
        }
    }
}

fn visit_window(w: &mut Window, v: &mut dyn Visit) {
    for e in &mut w.partition_by {
        visit_expr(e, v);
    }
    for t in &mut w.order_by {
        visit_expr(&mut t.expr, v);
    }
    if let Some(frame) = &mut w.frame_clause {
        for bound in std::iter::once(&mut frame.start).chain(&mut frame.end) {
            if let FrameBound::Following(e) | FrameBound::Preceding(e) = bound {
                visit_expr(e, v);
            }
        }
    }
}

fn visit_columns(columns: &mut [ResultColumn], v: &mut dyn Visit) {
    for c in columns {
        v.column(c);
        if let ResultColumn::Expr(e, _) = c {
            visit_expr(e, v);
        }
    }
}

fn visit_from(from: &mut FromClause, v: &mut dyn Visit) {
    visit_table(&mut from.select, v);
    for join in &mut from.joins {
        visit_table(&mut join.table, v);
        if let Some(JoinConstraint::On(e)) = &mut join.constraint {
            visit_expr(e, v);
        }
    }
}

fn visit_table(t: &mut SelectTable, v: &mut dyn Visit) {
    match t {
        SelectTable::Table(q, _, _) => v.qualified(q),
        SelectTable::TableCall(q, args, _) => {
            v.qualified(q);
            for e in args {
                visit_expr(e, v);
            }
        }
        SelectTable::Select { select, .. } => visit_select(select, v),
        SelectTable::Sub(from, _) => visit_from(from, v),
    }
    v.table(t);
}

fn visit_sets(sets: &mut [Set], v: &mut dyn Visit) {
    for set in sets {
        visit_expr(&mut set.expr, v);
    }
}

fn visit_upsert(upsert: &mut Option<Box<Upsert>>, v: &mut dyn Visit) {
    let mut next = upsert.as_deref_mut();
    while let Some(u) = next {
        if let Some(index) = &mut u.index {
            for t in &mut index.targets {
                visit_expr(&mut t.expr, v);
            }
            if let Some(e) = &mut index.where_clause {
                visit_expr(e, v);
            }
        }
        if let UpsertDo::Set { sets, where_clause } = &mut u.do_clause {
            visit_sets(sets, v);
            if let Some(e) = where_clause {
                visit_expr(e, v);
            }
        }
        next = u.next.as_deref_mut();
    }
}

fn visit_command(c: &mut TriggerCmd, v: &mut dyn Visit) {
    match c {
        TriggerCmd::Update {
            sets,
            from,
            where_clause,
            ..
        } => {
            visit_sets(sets, v);
            if let Some(from) = from {
                visit_from(from, v);
            }
            if let Some(e) = where_clause {
                visit_expr(e, v);
            }
        }
        TriggerCmd::Insert { select, upsert, .. } => {
            visit_select(select, v);
            visit_upsert(upsert, v);
        }
        TriggerCmd::Delete { where_clause, .. } => {
            if let Some(e) = where_clause {
                visit_expr(e, v);
            }
        }
        TriggerCmd::Select(select) => visit_select(select, v),
    }
}

fn visit_body(body: &mut CreateTableBody, v: &mut dyn Visit) {
    match body {
        CreateTableBody::AsSelect(select) => visit_select(select, v),
        CreateTableBody::ColumnsAndConstraints {
            columns,
            constraints,
            ..
        } => {
            for c in columns.iter_mut().flat_map(|c| &mut c.constraints) {
                match &mut c.constraint {
                    ColumnConstraint::Check { expr, source } => {
                        v.check(source);
                        visit_expr(expr, v);
                    }
                    ColumnConstraint::Default(expr) | ColumnConstraint::Generated { expr, .. } => {
                        visit_expr(expr, v);
                    }
                    _ => {}
                }
            }
            for c in constraints {
                if let TableConstraint::Check { expr, source } = &mut c.constraint {
                    v.check(source);
                    visit_expr(expr, v);
                }
            }
        }
    }
}

/// Shows `v` every part of `stmt`.
pub(crate) fn visit(stmt: &mut Stmt, v: &mut dyn Visit) {
    match stmt {
        Stmt::AlterTable(a) => v.qualified(&mut a.name),
        Stmt::Analyze { name: Some(name) }
        | Stmt::Reindex { name: Some(name) }
        | Stmt::DropIndex { idx_name: name, .. }
        | Stmt::DropTable { tbl_name: name, .. }
        | Stmt::DropTrigger {
            trigger_name: name, ..
        }
        | Stmt::DropView {
            view_name: name, ..
        }
        | Stmt::Pragma { name, .. } => v.qualified(name),
        Stmt::CreateVirtualTable(t) => v.qualified(&mut t.tbl_name),
        Stmt::Detach { name } => v.database(name),
        Stmt::CreateIndex {
            idx_name,
            columns,
            where_clause,
            ..
        } => {
            v.qualified(idx_name);
            for c in columns {
                visit_expr(&mut c.expr, v);
            }
            if let Some(e) = where_clause {
                visit_expr(e, v);
            }
        }
        Stmt::CreateTable { tbl_name, body, .. } => {
            v.qualified(tbl_name);
            visit_body(body, v);
        }
        Stmt::CreateTrigger {
            trigger_name,
            tbl_name,
            when_clause,
            commands,
            ..
        } => {
            v.qualified(trigger_name);
            v.qualified(tbl_name);
            if let Some(e) = when_clause {
                visit_expr(e, v);
            }
            for c in commands {
                visit_command(c, v);
            }
        }
        Stmt::CreateView {
            view_name, select, ..
        } => {
            v.qualified(view_name);
            visit_select(select, v);
        }
        Stmt::Delete {
            with,
            tbl_name,
            where_clause,
            returning,
            ..
        } => {
            visit_with(with, v);
            v.qualified(tbl_name);
            if let Some(e) = where_clause {
                visit_expr(e, v);
            }
            visit_columns(returning, v);
        }
        Stmt::Insert {
            with,
            tbl_name,
            body,
            returning,
            ..
        } => {
            visit_with(with, v);
            v.qualified(tbl_name);
            if let InsertBody::Select(select, upsert) = body {
                visit_select(select, v);
                visit_upsert(upsert, v);
            }
            visit_columns(returning, v);
        }
        Stmt::Select(select) => visit_select(select, v),
        Stmt::Update(u) => {
            visit_with(&mut u.with, v);
            v.qualified(&mut u.tbl_name);
            visit_sets(&mut u.sets, v);
            if let Some(from) = &mut u.from {
                visit_from(from, v);
            }
            if let Some(e) = &mut u.where_clause {
                visit_expr(e, v);
            }
            visit_columns(&mut u.returning, v);
        }
        _ => {}
    }
}

/// The scalar query a result column of `sql` is, as a statement of its own.
pub(crate) fn scalar_query(sql: &str, column: usize) -> Option<String> {
    let (cmd, _) = parse(sql, None).ok()?;
    let Some(Cmd::Stmt(Stmt::Select(select))) = cmd else {
        return None;
    };
    let OneSelect::Select { columns, .. } = select.body.select else {
        return None;
    };
    let star = |c: &ResultColumn| !matches!(c, ResultColumn::Expr(..));
    if columns.iter().take(column).any(star) {
        return None;
    }
    let ResultColumn::Expr(mut e, _) = columns.into_iter().nth(column)? else {
        return None;
    };
    while let Expr::Parenthesized(list) = *e {
        e = list.into_iter().next()?;
    }
    match *e {
        Expr::Subquery(select) => Some(Stmt::Select(*select).to_string()),
        _ => None,
    }
}

/// `name` for a text of SQL: as it is when it is a plain word.
pub(crate) fn plain_or_quoted(name: &str) -> String {
    if Name::exact(name.to_string()).as_ident() == name {
        name.to_string()
    } else {
        quoted(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(sql: &str) -> String {
        match parse(sql, None) {
            Ok((Some(cmd), _)) => match cmd {
                Cmd::Stmt(s) => s.to_string(),
                other => format!("{other:?}"),
            },
            Ok((None, _)) => String::new(),
            Err(e) => e.into_sqlite_error().to_string(),
        }
    }

    fn chain(word: &str, operand: &str, n: usize) -> String {
        vec![operand; n].join(word)
    }

    #[test]
    fn names_in_brackets_without_as() {
        for (sql, want) in [
            (
                "select a [b c] from t [u]",
                "select a as [b c] from t as [u]",
            ),
            ("select [a] from [t]", "select [a] from [t]"),
            ("select u.[a] from t u", "select u.[a] from t u"),
            ("select id[1]", "select id as [1]"),
            (
                "select case when a then [b] else [c] end [d]",
                "select case when a then [b] else [c] end as [d]",
            ),
            (
                "select 1 from t where [a] in ([b], 2) order by [a]",
                "select 1 from t where [a] in ([b], 2) order by [a]",
            ),
        ] {
            assert_eq!(text(sql), text(want), "{sql}");
        }
    }

    #[test]
    fn long_chains_parse_up_to_sqlite_s_limit() {
        // `a = 1` is two high, and each further one adds a level.
        for (sql, fits) in [
            (chain(" OR ", "a = 1", 150), true),
            (chain(" AND ", "a = 1", 999), true),
            (chain(" AND ", "a = 1", 1000), false),
            (chain(" || ", "'x'", 1000), true),
            (chain("||", "'x'", 1001), false),
            (chain(" AND ", "a BETWEEN 1 AND 2", 300), true),
            (chain(" OR ", "(a = 1 AND b = 2)", 300), true),
            (chain(" OR ", "NOT a IN (1, 2)", 300), true),
        ] {
            let sql = format!("SELECT 1 FROM t WHERE {sql}; SELECT 2");
            match parse(&sql, None) {
                Ok((Some(_), used)) => {
                    assert!(fits, "{}", &sql[..60]);
                    assert_eq!(&sql[used..], " SELECT 2");
                }
                Ok((None, _)) => panic!("no statement"),
                Err(e) => {
                    assert!(!fits, "{}", &sql[..60]);
                    assert_eq!(
                        e.into_sqlite_error().to_string(),
                        "Expression tree is too large (maximum depth 1000)"
                    );
                }
            }
        }
    }

    #[test]
    fn other_operators_are_not_grouped() {
        for operator in [" + ", " - ", " = "] {
            let sql = format!("SELECT {}", chain(operator, "1", 150));
            assert!(text(&sql).contains("maximum depth 100)"), "{operator}");
        }
    }

    #[test]
    fn the_name_of_a_column_is_its_text() {
        let sql = format!("SELECT {}", chain(" || ", "'x'", 150));
        let Ok((Some(Cmd::Stmt(Stmt::Select(s))), _)) = parse(&sql, None) else {
            panic!("not parsed");
        };
        let OneSelect::Select { columns, .. } = s.body.select else {
            panic!("no columns");
        };
        let Some(ResultColumn::Expr(_, Some(name))) = columns.first() else {
            panic!("no name");
        };
        assert_eq!(name.name().as_str(), &sql[7..]);
    }

    #[test]
    fn a_chain_ends_with_its_clause() {
        let long = chain(" AND ", "a", 120);
        let sql = format!(
            "SELECT CASE WHEN {long} THEN b OR c ELSE d END, e BETWEEN 1 AND 2 \
             FROM t WHERE {long} ORDER BY f OR g"
        );
        let made = text(&sql);
        let start = made.replace(' ', "");
        assert!(start.starts_with("SELECTCASEWHENaAND("), "{made}");
        assert!(made.contains("THEN b OR c ELSE d END"), "{made}");
        assert!(made.ends_with("ORDER BY f OR g"), "{made}");
    }

    #[test]
    fn update_and_delete_with_limit() {
        for (sql, want) in [
            (
                "DELETE FROM t WHERE a = ? ORDER BY b LIMIT ? OFFSET 2;",
                "DELETE FROM t WHERE rowid IN (SELECT rowid FROM t WHERE a = ? ORDER BY b LIMIT ? OFFSET 2)",
            ),
            (
                "UPDATE t AS x SET a = 1, b = (SELECT 1 FROM u LIMIT 1) LIMIT 1",
                "UPDATE t AS x SET a = 1, b = (SELECT 1 FROM u LIMIT 1) \
                 WHERE rowid IN (SELECT rowid FROM t AS x LIMIT 1)",
            ),
            (
                "DELETE FROM t INDEXED BY i WHERE a = 1 RETURNING a LIMIT 3",
                "DELETE FROM t WHERE rowid IN (SELECT rowid FROM t INDEXED BY i WHERE a = 1 LIMIT 3) RETURNING a",
            ),
            ("DELETE FROM t ORDER BY a", "ORDER BY without LIMIT on DELETE"),
            (
                "UPDATE t SET a = 1 FROM u LIMIT 1",
                "near \"LIMIT\": syntax error",
            ),
        ] {
            let plain = |s: &str| s.replace([' ', '\n'], "");
            // The tree writes both the same way.
            let want = match parse(want, None) {
                Ok(_) if !want.starts_with("ORDER") => text(want),
                _ => want.to_string(),
            };
            assert_eq!(plain(&text(sql)), plain(&want), "{sql}");
        }
    }

    #[test]
    fn what_sqlite_refuses() {
        for (sql, want) in [
            (
                "insert into t values(default)",
                "near \"default\": syntax error",
            ),
            ("update t set a = DEFAULT", "near \"DEFAULT\": syntax error"),
            ("select 1 union", "incomplete input"),
            ("select 1 from t union;", "near \";\": syntax error"),
            (
                "create view v as select a from t where a = ?1",
                "parameters are not allowed in views",
            ),
        ] {
            assert_eq!(text(sql), want, "{sql}");
        }
        assert_eq!(text("select 1 \"union\""), "SELECT 1 \"union\"");
    }

    #[test]
    fn the_query_of_a_column() {
        let query = |s: &str, i| scalar_query(s, i);
        assert_eq!(
            query("select 1, ((select a from t)) as s", 1).as_deref(),
            Some("SELECT a FROM t")
        );
        assert_eq!(query("select *, (select a from t)", 1), None);
        assert_eq!(query("select a from t", 0), None);
    }
}
