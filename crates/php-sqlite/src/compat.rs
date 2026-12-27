// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Where the engine answers other than `SQLite`, and SQL of its own makes up
//! for it: [`instead`] gives the SQL to run in place of a statement.

/// A token of an SQL text: a word, a number or a quoted text as a whole,
/// anything else byte by byte. Whitespace and comments are left out.
#[derive(Debug, Clone, Copy)]
struct Token {
    start: usize,
    end: usize,
}

impl Token {
    fn bytes(self, sql: &[u8]) -> &[u8] {
        &sql[self.start..self.end]
    }

    fn is(self, sql: &[u8], word: &str) -> bool {
        self.bytes(sql).eq_ignore_ascii_case(word.as_bytes())
    }

    /// The token without its quotes.
    fn name(self, sql: &[u8]) -> String {
        let text = String::from_utf8_lossy(self.bytes(sql));
        let inner = |t: &str| t.get(1..t.len() - 1).unwrap_or("").to_string();
        match text.as_bytes() {
            [q @ (b'\'' | b'"' | b'`'), _, ..] => {
                let q = char::from(*q).to_string();
                inner(&text).replace(&q.repeat(2), &q)
            }
            [b'[', _, ..] => inner(&text),
            _ => text.into_owned(),
        }
    }
}

/// The tokens of the first statement of `sql`, with the `;` that ends it.
fn tokens(sql: &[u8]) -> Vec<Token> {
    let mut out = Vec::new();
    let mut at = 0;
    let find = |from: usize, what: &[u8]| {
        sql.get(from..)
            .and_then(|s| s.windows(what.len()).position(|w| w == what))
            .map_or(sql.len(), |i| from + i + what.len())
    };
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80;
    while at < sql.len() {
        let start = at;
        at = match sql[at] {
            b if b.is_ascii_whitespace() => {
                at += 1;
                continue;
            }
            b'-' if sql.get(at + 1) == Some(&b'-') => {
                at = find(at, b"\n");
                continue;
            }
            b'/' if sql.get(at + 1) == Some(&b'*') => {
                at = find(at + 2, b"*/");
                continue;
            }
            b'[' => find(at, b"]"),
            q @ (b'\'' | b'"' | b'`') => {
                let mut end = find(at + 1, &[q]);
                while sql.get(end) == Some(&q) {
                    end = find(end + 1, &[q]);
                }
                end
            }
            b if word(b) => sql[at..]
                .iter()
                .position(|b| !word(*b))
                .map_or(sql.len(), |n| at + n),
            _ => at + 1,
        };
        out.push(Token { start, end: at });
        if sql[start] == b';' {
            break;
        }
    }
    out
}

/// What the connection knows that a statement's answer depends on.
pub(crate) trait Settings {
    /// What `PRAGMA auto_vacuum` answers.
    fn auto_vacuum(&self) -> u8;
}

/// What to prepare in place of a statement.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Instead {
    Sql(String),
}

/// What to run in place of the first statement of `sql`, and that
/// statement's length.
pub(crate) fn instead(conn: &dyn Settings, sql: &[u8]) -> Option<(Instead, usize)> {
    let first = sql.iter().find(|b| !b.is_ascii_whitespace())?;
    if !matches!(first.to_ascii_lowercase(), b'p' | b'-' | b'/') {
        return None;
    }
    let tokens = tokens(sql);
    let used = tokens.last()?.end;
    let body = match tokens.last() {
        Some(t) if t.is(sql, ";") => &tokens[..tokens.len() - 1],
        _ => &tokens[..],
    };
    let made = if body.first()?.is(sql, "pragma") {
        pragma(conn, sql, &body[1..])
    } else {
        None
    };
    made.map(|m| (m, used))
}

fn pragma(conn: &dyn Settings, sql: &[u8], tokens: &[Token]) -> Option<Instead> {
    let (schema, rest) = match tokens {
        [schema, dot, rest @ ..] if dot.is(sql, ".") => (Some(schema.name(sql)), rest),
        _ => (None, tokens),
    };
    let (name, rest) = rest.split_first()?;
    let value = match rest {
        [] => None,
        [eq, value @ ..] if eq.is(sql, "=") => Some(value),
        [open, value @ .., close] if open.is(sql, "(") && close.is(sql, ")") => Some(value),
        _ => return None,
    };
    let value = match value {
        Some([v]) => Some(v.name(sql)),
        // A signed number.
        Some([_, v]) => Some(format!("-{}", v.name(sql))),
        Some(_) => return None,
        None => None,
    };
    let main = schema
        .as_deref()
        .is_none_or(|s| s.eq_ignore_ascii_case("main"));
    let made = match (name.name(sql).to_ascii_lowercase().as_str(), value) {
        ("auto_vacuum", None) if main && conn.auto_vacuum() > 0 => {
            format!("SELECT {} AS auto_vacuum", conn.auto_vacuum())
        }
        // The engine does not keep such a file as `SQLite` does.
        ("auto_vacuum", Some(_)) => "PRAGMA auto_vacuum=NONE".to_string(),
        _ => return None,
    };
    Some(Instead::Sql(made))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Conn;

    impl Settings for Conn {
        fn auto_vacuum(&self) -> u8 {
            2
        }
    }

    fn run(conn: &Conn, sql: &str) -> Option<(Instead, usize)> {
        instead(conn, sql.as_bytes())
    }

    fn sql(conn: &Conn, given: &str) -> String {
        match run(conn, given) {
            Some((Instead::Sql(s), _)) => s,
            None => String::new(),
        }
    }

    #[test]
    fn other_pragmas() {
        let c = Conn;
        assert_eq!(sql(&c, "PRAGMA auto_vacuum"), "SELECT 2 AS auto_vacuum");
        assert_eq!(sql(&c, "PRAGMA auto_vacuum(1)"), "PRAGMA auto_vacuum=NONE");
        let run = |s: &str| run(&c, s).map(|(i, _)| (i, 0));
        assert_eq!(run("SELECT 1"), None);
        assert_eq!(run("CREATE TABLE t(a UNIQUE, UNIQUE(a, 'b'))"), None);
    }

    #[test]
    fn the_length_is_the_statements() {
        let c = Conn;
        let text = "/* ; */ PRAGMA auto_vacuum='1' ; SELECT 1";
        assert_eq!(run(&c, text).map(|(_, n)| n), Some(text.len() - 9));
    }
}
