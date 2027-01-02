// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The words of `SQLite` for errors the engine words otherwise. Only an
//! error comes here, so a statement that runs pays nothing.

use crate::compat::{statement_end, tokens, Token};
use crate::dialect::{find, rules};
use crate::nothing;
use std::sync::Arc;
use turso_core as tc;

/// The text from the token `from` on that `SQLite` reads as one wrong number.
fn wrong_number(sql: &str, offset: usize) -> Option<&str> {
    let bytes = sql.as_bytes();
    let part = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'.' | 0x80..);
    let before = bytes.get(..offset)?.iter().rev().take_while(|b| part(b));
    let from = offset - before.count();
    let length = bytes[from..].iter().take_while(|b| part(b)).count();
    sql.get(from..from + length)
}

/// `%r` of `sqlite3_mprintf()`.
fn ordinal(n: usize) -> String {
    let end = match (n % 100 / 10, n % 10) {
        (1, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{n}{end}")
}

/// The first term of `GROUP BY` that is a number outside of 1 to `count`.
fn wrong_term(sql: &[u8], tokens: &[Token], count: usize) -> Option<usize> {
    let group = tokens
        .windows(2)
        .position(|w| w[0].is(sql, "group") && w[1].is(sql, "by"))?;
    let mut depth = 0i32;
    let mut term = 1;
    let mut length = 0;
    let mut number = None;
    for t in tokens.get(group + 2..)? {
        match t.bytes(sql) {
            b"(" => depth += 1,
            b")" => depth -= 1,
            _ => {}
        }
        let comma = depth == 0 && t.is(sql, ",");
        if comma || depth < 0 {
            if length == 1 && number.is_some_and(|n| n == 0 || n > count) {
                return Some(term);
            }
            (term, length, number) = (term + 1, 0, None);
            if depth < 0 {
                return None;
            }
            continue;
        }
        length += 1;
        number = std::str::from_utf8(t.bytes(sql))
            .ok()
            .and_then(|n| n.parse::<usize>().ok());
    }
    (length == 1 && number.is_some_and(|n| n == 0 || n > count)).then_some(term)
}

/// The tokens after `EXPLAIN` or `EXPLAIN QUERY PLAN`.
fn unexplained<'a>(all: &'a [Token], sql: &[u8]) -> &'a [Token] {
    match all {
        [a, b, c, rest @ ..] if a.is(sql, "explain") && b.is(sql, "query") && c.is(sql, "plan") => {
            rest
        }
        [a, rest @ ..] if a.is(sql, "explain") => rest,
        _ => all,
    }
}

/// The object a statement that starts with `DROP`, `ALTER` or `CREATE` is
/// about: its kind, and its name as `(database, object)` if it has both.
pub(crate) fn object(all: &[Token], sql: &[u8]) -> Option<(String, Option<(String, String)>)> {
    let kinds = ["table", "index", "view", "trigger"];
    let at = all
        .iter()
        .take(4)
        .position(|t| kinds.iter().any(|k| t.is(sql, k)))?;
    let rest = match all.get(at + 1..)? {
        [i, n, e, rest @ ..] if i.is(sql, "if") && n.is(sql, "not") && e.is(sql, "exists") => rest,
        [i, e, rest @ ..] if i.is(sql, "if") && e.is(sql, "exists") => rest,
        rest => rest,
    };
    let name = match rest {
        [database, dot, name, ..] if dot.is(sql, ".") => Some((database.name(sql), name.name(sql))),
        _ => None,
    };
    Some((all[at].name(sql).to_ascii_lowercase(), name))
}

/// What to prepare in place of a `DROP ... IF EXISTS` in a database that isn't
/// there, and the statement's length: `SQLite` only looks for the object, the
/// engine for the database too.
pub(crate) fn nothing_to_drop(sql: &[u8]) -> Option<(String, usize)> {
    let all = tokens(sql);
    let used = statement_end(sql, &all)?;
    let words = unexplained(&all, sql);
    let [drop, kind, word, exists, ..] = words else {
        return None;
    };
    let kinds = ["table", "index", "view", "trigger"];
    if !drop.is(sql, "drop") || !kinds.iter().any(|k| kind.is(sql, k)) {
        return None;
    }
    if !word.is(sql, "if") || !exists.is(sql, "exists") {
        return None;
    }
    let explain: Vec<&str> = ["EXPLAIN ", "QUERY ", "PLAN "]
        .into_iter()
        .take(all.len() - words.len())
        .collect();
    Some((explain.concat() + nothing::NOWHERE, used))
}

/// What `SQLite` says where the engine says `message` about `sql`; none
/// where it says the same.
#[allow(clippy::too_many_lines)] // one message after the other
pub(crate) fn of_sqlite(
    message: &str,
    sql: &str,
    conn: Option<&Arc<tc::Connection>>,
) -> Option<String> {
    let bytes = sql.as_bytes();
    let all = tokens(bytes);
    let all = unexplained(&all, bytes);
    let after = |start: &str| message.strip_prefix(start);
    let between = |start: &str, end: &str| after(start)?.strip_suffix(end);
    let first = |word: &str| all.first().is_some_and(|t| t.is(bytes, word));
    // The table or view the engine calls `name`, maybe with its database.
    let known = |name: &str| {
        let conn = conn?;
        find(conn, None, name).or_else(|| {
            let (database, name) = name.split_once('.')?;
            find(conn, Some(database), name)
        })
    };
    let is_view = |name: &str| known(name).map(|o| o.view.is_some());
    // What `DROP` and `ALTER` don't find has its database in front if given.
    let missing = || {
        if !first("drop") && !first("alter") {
            return None;
        }
        let (kind, name) = object(all, bytes)?;
        name.map(|(database, name)| format!("no such {kind}: {database}.{name}"))
    };
    let writes = ["insert", "replace", "update", "delete", "with"]
        .iter()
        .any(|w| first(w));

    // The text.
    for (start, whole) in [
        ("non-terminated literal '", true),
        ("non-terminated bracket '", true),
        ("bad number '", false),
        ("bad fractional part '", false),
        ("bad exponent part '", false),
        ("malformed hex integer '", false),
    ] {
        if let Some((text, offset)) = after(start).and_then(|m| m.rsplit_once("' at offset ")) {
            let text = if whole {
                text
            } else {
                wrong_number(sql, offset.parse().ok()?)?
            };
            return Some(format!("unrecognized token: \"{text}\""));
        }
    }
    if after("expected = sign '!'").is_some() {
        return Some("unrecognized token: \"!\"".to_string());
    }
    if let Some(text) = between("near \"", "\": syntax error") {
        // (`ALTER TABLE t ALTER COLUMN ...` is of the engine.)
        let second = all.iter().skip(2).take(4).find(|t| t.is(bytes, "alter"));
        if let Some(second) = second.filter(|_| first("alter")) {
            let text = String::from_utf8_lossy(second.bytes(bytes));
            return Some(format!("near \"{text}\": syntax error"));
        }
        // (So is `DISTINCT ON`.)
        let after_distinct = all.iter().skip_while(|t| !t.is(bytes, "distinct")).nth(1);
        if let Some(on) = after_distinct.filter(|t| t.is(bytes, "on")) {
            let on = String::from_utf8_lossy(on.bytes(bytes));
            return Some(format!("near \"{on}\": syntax error"));
        }
        let illegal = matches!(text, "#" | "\\" | "{" | "}" | "^" | "!" | ":" | "@" | "$");
        return illegal.then(|| format!("unrecognized token: \"{text}\""));
    }
    if let Some(text) = after("unexpected token: ") {
        return Some(format!("near \"{text}\": syntax error"));
    }
    if message == "Parse error: number too large to fit in target type" {
        let number = all.iter().find_map(|t| {
            let text = std::str::from_utf8(t.bytes(bytes)).ok()?;
            let digits = text
                .strip_prefix("0x")
                .or_else(|| text.strip_prefix("0X"))?;
            (digits.trim_start_matches('0').len() > 16).then_some(text)
        })?;
        return Some(format!("hex literal too big: {number}"));
    }

    // Names.
    if let Some(name) = after("no such table: ") {
        return if let Some(view) = known(name).filter(|o| o.view.is_some()) {
            let name = view.name;
            if first("drop") {
                Some(format!("use DROP VIEW to delete view {name}"))
            } else {
                writes.then(|| format!("cannot modify {name} because it is a view"))
            }
        } else {
            // Named inside of a view or trigger.
            let written = |t: &Token| t.name(bytes).eq_ignore_ascii_case(name);
            (!name.contains('.') && !all.is_empty() && !all.iter().any(written))
                .then(|| format!("no such table: main.{name}"))
        };
    }
    if let Some(name) = after("no such view: ") {
        if let Some(table) = known(name).filter(|o| o.view.is_none()) {
            let name = table.name;
            return Some(format!("use DROP TABLE to delete table {name}"));
        }
        return missing();
    }
    if let Some(name) = after("no such column: ") {
        let (_, column) = name.split_once('.').filter(|_| first("update"))?;
        let qualified = all.iter().any(|t| t.is(bytes, "."));
        return (!qualified).then(|| format!("no such column: {column}"));
    }
    if let Some((column, _)) = after("Column ").and_then(|m| m.split_once(" not found in table ")) {
        return Some(format!("no such column: {column}"));
    }
    if let Some(name) = after("no such database: ") {
        if first("detach") {
            return None;
        }
        return missing().or_else(|| Some(format!("unknown database {name}")));
    }
    if message == "temporary table name must be unqualified"
        || (after("no such module: ").is_some() && first("create"))
    {
        // `SQLite` looks for the database first.
        let (database, _) = object(all, bytes)?.1?;
        let conn = conn?;
        let plain = rules(conn).and_then(|r| r.attached_as(&database));
        let plain = plain.as_deref().unwrap_or(&database);
        let known = plain.eq_ignore_ascii_case("temp")
            || conn
                .list_all_databases()
                .iter()
                .any(|(_, n, _)| n.eq_ignore_ascii_case(plain));
        return (!known).then(|| format!("unknown database {database}"));
    }
    if let Some(name) = between("reserved name ", " is already in use") {
        return Some(format!("database {name} is already in use"));
    }
    if after("output file already exists: ").is_some() {
        return Some("output file already exists".to_string());
    }
    if let Some((_, table)) = message
        .split_once("view cannot reference table in attached database: ")
        .filter(|(start, _)| start.is_empty() && first("create"))
    {
        let at = all.iter().position(|t| t.is(bytes, "view"))? + 1;
        let given = all.get(at..)?;
        let skip = if given.first()?.is(bytes, "if") { 3 } else { 0 };
        let dot = given.get(skip + 1).is_some_and(|t| t.is(bytes, "."));
        let view = given.get(if dot { skip + 2 } else { skip })?;
        let view = String::from_utf8_lossy(view.bytes(bytes));
        let (database, _) = table.split_once('.')?;
        return Some(format!(
            "view {view} cannot reference objects in database {database}"
        ));
    }
    if message.starts_with("unknown database '") && first("pragma") {
        // Asked for by a table-valued function, but written as a name.
        let name = std::str::from_utf8(all.get(1)?.bytes(bytes)).ok()?;
        return Some(format!("unknown database {name}"));
    }
    if let Some(name) = after("No such index: ") {
        return missing().or_else(|| Some(format!("no such index: {name}")));
    }
    if after("no such index: ").is_some() || after("no such trigger: ").is_some() {
        return missing();
    }
    if let Some(name) = after("no such table or index: ") {
        return Some(format!("no such table: {name}"));
    }
    if let Some(name) = after("cannot detach database: ") {
        return Some(format!("cannot detach database {name}"));
    }
    if let Some(name) = between(
        "VACUUM is only supported for the main database; schema '",
        "' is not supported yet",
    ) {
        let known = conn.is_some_and(|c| {
            c.list_all_databases()
                .iter()
                .any(|(_, n, _)| n.eq_ignore_ascii_case(name))
        });
        return (!known).then(|| format!("unknown database {name}"));
    }
    if let Some((_, parent)) = after("foreign key mismatch - \"")
        .and_then(|m| m.strip_suffix('"'))
        .and_then(|m| m.split_once("\" referencing \""))
    {
        return is_view(parent)
            .is_none()
            .then(|| format!("no such table: main.{parent}"));
    }

    // The schema.
    if let Some(name) = between("PRIMARY KEY missing on table \"", "\"") {
        return Some(format!("PRIMARY KEY missing on table {name}"));
    }
    if let Some(name) = after("Object name reserved for internal use: ") {
        return Some(format!("object name reserved for internal use: {name}"));
    }
    if message.starts_with("foreign key on \"") && message.ends_with(" parent column(s)") {
        return Some(
            "number of columns in foreign key does not match the number of columns in the \
             referenced table"
                .to_string(),
        );
    }
    if let Some(name) = between("generated column \"", "\" cannot reference itself") {
        return Some(format!("generated column loop on \"{name}\""));
    }
    if let Some(name) = after("Cannot drop system table ") {
        return Some(format!("table {name} may not be dropped"));
    }
    if let Some((column, rest)) = after("cannot drop column \"")
        .and_then(|m| m.split_once("\": it is referenced in the index "))
    {
        let (index, _) = rest.split_once(';')?;
        return Some(format!(
            "error in index {index} after drop column: no such column: {column}"
        ));
    }
    if first("alter") {
        if let Some(m) = message.strip_suffix(" in ALTER TABLE statement") {
            return Some(m.to_string());
        }
        if let Some(column) = between("duplicate column name: \"", "\"") {
            let name = if all.get(3).is_some_and(|t| t.is(bytes, ".")) {
                4
            } else {
                2
            };
            let table = all.get(name)?.name(bytes);
            let renames = all.get(name + 1)?.is(bytes, "rename");
            return Some(if renames {
                format!("error in table {table} after rename: duplicate column name: {column}")
            } else {
                format!("duplicate column name: {column}")
            });
        }
    }

    // Rows and functions.
    if let Some((head, column)) = after("cannot store ").and_then(|m| m.rsplit_once(" column ")) {
        let (value, kind) = head.rsplit_once(" in ")?;
        return Some(format!(
            "cannot store {value} in {} column {column}",
            kind.to_ascii_uppercase()
        ));
    }
    if let Some((table, rest)) = after("table ").and_then(|m| m.split_once(" has ")) {
        let (values, names) = rest
            .strip_suffix(" column names were provided")?
            .split_once(" columns but ")?;
        return Some(format!(
            "table {table} has {values} values for {names} columns"
        ));
    }
    if let Some(name) = message.strip_suffix(" function requires an even number of arguments") {
        return Some(format!("{name}() requires an even number of arguments"));
    }
    if message == "DISTINCT aggregate functions must have exactly one argument" {
        return Some("DISTINCT aggregates must have exactly one argument".to_string());
    }
    if let Some(name) =
        message.strip_suffix(" is an extension aggregate and cannot be used as a window function")
    {
        return Some(format!("{name} may not be used as a window function"));
    }
    if message == "runtime extension loading is disabled" {
        return Some("not authorized".to_string());
    }
    if let Some((_, count)) =
        message.split_once(" GROUP BY term out of range - should be between 1 and ")
    {
        let term = wrong_term(bytes, all, count.parse().ok()?)?;
        return Some(format!(
            "{} GROUP BY term out of range - should be between 1 and {count}",
            ordinal(term)
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_of_sqlite() {
        for (sql, engine, want) in [
            (
                "select 'abc",
                "non-terminated literal ''abc' at offset 7",
                "unrecognized token: \"'abc\"",
            ),
            (
                "select 123abc",
                "bad number '123' at offset 7",
                "unrecognized token: \"123abc\"",
            ),
            (
                "select 1__0",
                "bad number '_' at offset 8",
                "unrecognized token: \"1__0\"",
            ),
            (
                "select #",
                "near \"#\": syntax error",
                "unrecognized token: \"#\"",
            ),
            (
                "select a, b from t group by a, 3",
                "1st GROUP BY term out of range - should be between 1 and 2",
                "2nd GROUP BY term out of range - should be between 1 and 2",
            ),
            (
                "insert into s values('x')",
                "cannot store TEXT value in int column s.a",
                "cannot store TEXT value in INT column s.a",
            ),
            (
                "update t set a = missing",
                "no such column: t.missing",
                "no such column: missing",
            ),
        ] {
            assert_eq!(of_sqlite(engine, sql, None).as_deref(), Some(want), "{sql}");
        }
        for (sql, engine) in [
            ("select from", "near \"from\": syntax error"),
            ("select * from missing", "no such table: missing"),
            ("select t.missing from t", "no such column: t.missing"),
        ] {
            assert_eq!(of_sqlite(engine, sql, None), None, "{sql}");
        }
    }

    #[test]
    fn ordinals() {
        let all: Vec<String> = [1, 2, 3, 4, 11, 12, 21, 111, 122].map(ordinal).to_vec();
        assert_eq!(
            all,
            ["1st", "2nd", "3rd", "4th", "11th", "12th", "21st", "111th", "122nd"]
        );
    }
}
