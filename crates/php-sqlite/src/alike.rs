// buzzs-rust-php-project - Copyright (c) 2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Statements that differ only in their values. `SELECT a FROM t WHERE id=5`
//! is compiled once, and the next one with `id=6` runs the same program with
//! another value, as if the application had prepared `id=?`: to compile a query
//! costs several times what it costs to run it.
//!
//! [`read`] finds the values in a text, and [`is_same`] says whether the engine
//! makes the same program with parameters in their place. Only then it is used.

use turso_core as tc;

use turso_core::{Insn, Numeric, PreparedProgram};

/// A statement with parameters in place of some of its values.
pub(crate) struct Alike {
    /// The text with the parameters, a zero byte, and of each value whether it
    /// is a number or a text.
    pub key: Vec<u8>,
    /// How many bytes of the key are the text.
    text: usize,
    pub values: Vec<tc::Value>,
}

impl Alike {
    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.key[..self.text]).unwrap_or("")
    }
}

/// What the last token was, as far as a value can come after it.
#[derive(Clone, Copy, PartialEq)]
enum Before {
    /// `=`, `<` and so on.
    Comparison,
    /// A comparison or the start of a list item, and a minus sign.
    Minus,
    /// `IN` or `VALUES`: a list comes.
    List,
    /// The `(` of a list, or a `,` in it.
    Item,
    Other,
}

/// The values of `sql`, one statement. None if it has none, or something that
/// makes it too much work to tell.
pub(crate) fn read(sql: &[u8], longest: usize) -> Option<Alike> {
    if sql.len() > longest || !matches!(sql.first()? | 32, b's' | b'i' | b'u' | b'd' | b'r') {
        return None;
    }
    let sql = crate::rawtext::plain(sql)?.as_bytes();
    let mut key = Vec::with_capacity(sql.len() + 8);
    let mut values = Vec::new();
    let mut kinds: Vec<u8> = Vec::new();
    // In `WHERE`, `SET` or `VALUES` of the statement itself: no name of a column
    // of its result comes from there.
    let mut counts = false;
    let mut depth = 0usize;
    // How deep the lists are whose items count.
    let mut lists: u64 = 0;
    let mut before = Before::Other;
    let mut at = 0;
    while at < sql.len() {
        let start = at;
        let byte = sql[at];
        at += 1;
        let takes_value = counts && !matches!(before, Before::Other | Before::List);
        let mut next = Before::Other;
        match byte {
            b' ' | b'\t' | b'\n' | b'\r' => {
                key.push(byte);
                continue;
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' | 0x80.. => {
                while at < sql.len() && is_word(sql[at]) {
                    at += 1;
                }
                let word = &sql[start..at];
                // (`x'00'`)
                if word.len() == 1 && sql.get(at) == Some(&b'\'') {
                    return None;
                }
                if let Some(section) = section(word).filter(|_| depth == 0) {
                    counts = section;
                }
                if word.eq_ignore_ascii_case(b"in") || word.eq_ignore_ascii_case(b"values") {
                    next = Before::List;
                }
            }
            b'0'..=b'9' => {
                while at < sql.len() && (is_word(sql[at]) || sql[at] == b'.') {
                    at += 1;
                }
                let number = &sql[start..at];
                if takes_value && number.iter().all(u8::is_ascii_digit) {
                    let text = std::str::from_utf8(number).ok()?;
                    if let Ok(mut number) = text.parse::<i64>() {
                        if before == Before::Minus {
                            number = -number;
                            while key.pop() != Some(b'-') {}
                        }
                        key.push(b'?');
                        kinds.push(b'i');
                        values.push(tc::Value::from_i64(number));
                        before = Before::Other;
                        continue;
                    }
                }
            }
            b'\'' => {
                let mut doubled = false;
                loop {
                    at += sql[at..].iter().position(|b| *b == b'\'')? + 1;
                    if sql.get(at) != Some(&b'\'') {
                        break;
                    }
                    doubled = true;
                    at += 1;
                }
                if takes_value && before != Before::Minus {
                    let text = std::str::from_utf8(&sql[start + 1..at - 1]).ok()?;
                    let text = if doubled {
                        text.replace("''", "'")
                    } else {
                        text.to_string()
                    };
                    key.push(b'?');
                    kinds.push(b't');
                    values.push(tc::Value::build_text(text));
                    before = Before::Other;
                    continue;
                }
            }
            b'"' | b'`' => at += sql[at..].iter().position(|b| *b == byte)? + 1,
            b'[' => at += sql[at..].iter().position(|b| *b == b']')? + 1,
            b'=' | b'<' | b'>' | b'!' => {
                while matches!(sql.get(at), Some(b'=' | b'<' | b'>')) {
                    at += 1;
                }
                if !matches!(&sql[start..at], b"<<" | b">>") {
                    next = Before::Comparison;
                }
            }
            b'-' => {
                if sql.get(at) == Some(&b'-') {
                    return None;
                }
                if matches!(before, Before::Comparison | Before::Item) {
                    next = Before::Minus;
                }
            }
            b'(' => {
                depth += 1;
                // The rows of VALUES come after one another.
                let is_list = before == Before::List || (before == Before::Item && depth == 1);
                if depth > 63 {
                    return None;
                }
                lists = lists & !(1 << depth) | u64::from(is_list) << depth;
                if is_list {
                    next = Before::Item;
                }
            }
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 && lists & 2 != 0 {
                    // A comma and the next row of VALUES, or something else.
                    lists |= 1;
                }
            }
            b',' => {
                if lists >> depth & 1 != 0 {
                    next = Before::Item;
                }
            }
            b'/' if sql.get(at) == Some(&b'*') => return None,
            b'?' | b':' | b'@' | b'$' | b'#' | b';' | 0 => return None,
            _ => {}
        }
        if depth == 0 && !matches!(byte, b')' | b',') {
            lists = 0;
        }
        before = next;
        key.extend_from_slice(&sql[start..at]);
    }
    if values.is_empty() {
        return None;
    }
    let text = key.len();
    key.push(0);
    key.append(&mut kinds);
    Some(Alike { key, text, values })
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
}

/// Whether values count after the keyword `word`. None if it is none that
/// begins a part of a statement.
fn section(word: &[u8]) -> Option<bool> {
    const VALUES: [&[u8]; 3] = [b"where", b"set", b"values"];
    const OTHERS: [&[u8]; 14] = [
        b"select",
        b"from",
        b"group",
        b"having",
        b"order",
        b"limit",
        b"offset",
        b"union",
        b"except",
        b"intersect",
        b"returning",
        b"window",
        b"on",
        b"with",
    ];
    if !(2..=9).contains(&word.len()) {
        return None;
    }
    let is = |words: &[&[u8]]| words.iter().any(|w| w.eq_ignore_ascii_case(word));
    if is(&VALUES) {
        return Some(true);
    }
    is(&OTHERS).then_some(false)
}

/// Whether `with_parameters` is the program `written` but for the instructions
/// that load `values`, which load a parameter there, and those that are only for
/// values that the engine doesn't know: it tests them for NULL, which none of
/// them is, and converts them to the type of the column they are searched in.
pub(crate) fn is_same(
    written: &PreparedProgram,
    with_parameters: &PreparedProgram,
    values: &[tc::Value],
) -> bool {
    if with_parameters.parameters.count() != values.len() {
        return false;
    }
    let (a, b) = (&written.insns[..], &with_parameters.insns[..]);
    let value = |index: std::num::NonZero<usize>| values.get(index.get() - 1);
    let loads = |one: &Insn, other: &Insn| match (one, other) {
        (Insn::Integer { value: v, dest: to }, Insn::Variable { index, dest }) => {
            let is_it =
                |x: &tc::Value| matches!(x, tc::Value::Numeric(Numeric::Integer(x)) if x == v);
            to == dest && value(*index).is_some_and(is_it)
        }
        (Insn::String8 { value: v, dest: to }, Insn::Variable { index, dest }) => {
            let is_it = |x: &tc::Value| matches!(x, tc::Value::Text(x) if x.as_str() == v);
            to == dest && value(*index).is_some_and(is_it)
        }
        _ => false,
    };
    // The place of each instruction of `b` in `a`. One that `a` doesn't have gets
    // that of the next one.
    let mut places = Vec::with_capacity(b.len());
    let mut loaded: Vec<usize> = Vec::new();
    let mut at = 0;
    for insn in b {
        places.push(at);
        let is_known = |register: usize| loaded.contains(&register);
        match insn {
            Insn::Variable { dest, .. } => loaded.push(*dest),
            Insn::IsNull { reg, .. }
                if is_known(*reg)
                    && !matches!(a.get(at), Some(Insn::IsNull { reg: own, .. }) if own == reg) =>
            {
                continue;
            }
            Insn::Affinity {
                start_reg, count, ..
            } if (*start_reg..*start_reg + count.get()).all(is_known)
                && !matches!(a.get(at), Some(Insn::Affinity { start_reg: own, .. }) if own == start_reg) =>
            {
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    if at != a.len() {
        return false;
    }
    let is_same = |(insn, place): (&Insn, usize)| {
        let Some(own) = a.get(place) else {
            return false;
        };
        loads(own, insn) || format!("{own:?}") == in_places(&format!("{insn:?}"), &places)
    };
    let kept = places.iter().enumerate();
    let kept = kept.filter(|(i, place)| places.get(i + 1) != Some(*place));
    let mut kept = kept.map(|(i, place)| (&b[i], *place));
    kept.all(is_same)
}

/// The text of an instruction with the places in `places` of those that it can
/// jump to.
fn in_places(insn: &str, places: &[usize]) -> String {
    const TARGET: &str = "Offset(";
    let mut text = String::with_capacity(insn.len());
    let mut rest = insn;
    while let Some(at) = rest.find(TARGET) {
        let (before, after) = rest.split_at(at + TARGET.len());
        text.push_str(before);
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        let place = after[..digits].parse().ok();
        match place.and_then(|place: usize| places.get(place)) {
            Some(place) => text.push_str(&place.to_string()),
            None => text.push_str(&after[..digits]),
        }
        rest = &after[digits..];
    }
    text.push_str(rest);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(sql: &str) -> Option<String> {
        let alike = read(sql.as_bytes(), 2048)?;
        let values: Vec<_> = alike.values.iter().map(ToString::to_string).collect();
        Some(format!("{} | {}", alike.text(), values.join(" ")))
    }

    #[test]
    fn targets_are_where_the_instructions_are() {
        let places = [0, 1, 2, 2, 2, 3];
        for (insn, own) in [
            (
                "Next { cursor_id: 1, pc_if_next: Offset(5) }",
                "Next { cursor_id: 1, pc_if_next: Offset(3) }",
            ),
            (
                "Jump { a: Offset(3), b: Offset(0) }",
                "Jump { a: Offset(2), b: Offset(0) }",
            ),
            (
                "Integer { value: 5, dest: 5 }",
                "Integer { value: 5, dest: 5 }",
            ),
        ] {
            assert_eq!(in_places(insn, &places), own);
        }
    }

    #[test]
    fn values_are_found() {
        for (sql, found) in [
            (
                "SELECT a FROM t WHERE id=5",
                "SELECT a FROM t WHERE id=? | 5",
            ),
            (
                "select 1, a=2 from t where b >= - 7 and c<>'it''s' limit 9",
                "select 1, a=2 from t where b >= ? and c<>? limit 9 | -7 it's",
            ),
            (
                "SELECT (SELECT b FROM u WHERE c=4) FROM t WHERE a IN (1, 'x',-3) AND 5",
                "SELECT (SELECT b FROM u WHERE c=4) FROM t WHERE a IN (?, ?,?) AND 5 | 1 x -3",
            ),
            (
                "INSERT INTO t(a,b) VALUES(1,'x'),(2,f(3))",
                "INSERT INTO t(a,b) VALUES(?,?),(?,f(3)) | 1 x 2",
            ),
            (
                "UPDATE t SET a=1, b=b+2 WHERE c==3 RETURNING a=4",
                "UPDATE t SET a=?, b=b+2 WHERE c==? RETURNING a=4 | 1 3",
            ),
            (
                "DELETE FROM t WHERE a=1.5 OR b=0x10 OR c=12 OR \"d=1\"=99999999999999999999",
                "DELETE FROM t WHERE a=1.5 OR b=0x10 OR c=? OR \"d=1\"=99999999999999999999 | 12",
            ),
            (
                "SELECT a FROM t WHERE b IN (SELECT c FROM u WHERE d=1 LIMIT 2) ORDER BY a=3",
                "SELECT a FROM t WHERE b IN (SELECT c FROM u WHERE d=? LIMIT 2) ORDER BY a=3 | 1",
            ),
        ] {
            assert_eq!(keys(sql).as_deref(), Some(found));
        }
        for sql in [
            "SELECT 1",
            "SELECT a FROM t WHERE b=? AND c=1",
            "SELECT a FROM t WHERE b=x'00' AND c=1",
            "SELECT a FROM t WHERE b=1; DELETE FROM t",
            "SELECT a FROM t WHERE b=1 -- c",
            "SELECT a FROM t WHERE b='1",
            "PRAGMA user_version=1",
            "SELECT a FROM t WHERE b<<1",
            "SELECT a FROM t WHERE 1",
        ] {
            assert_eq!(keys(sql), None, "{sql}");
        }
    }
}
