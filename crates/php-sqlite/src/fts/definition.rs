// Derived from SQLite 3.45.1 ext/fts5/fts5_config.c, ext/fts3/fts3.c and ext/fts3/fts3_tokenizer.c,
// which are in the public domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Reads what `CREATE VIRTUAL TABLE v USING fts5(...)` has in its brackets, and says of a mistake
//! what `SQLite` does.

use super::tokenize::Tokenizer;
use super::unquoted;
use crate::vtabs::VTabEngine;

/// `FTS5_MAX_PREFIX_INDEXES`
const MOST_PREFIXES: usize = 31;
/// `MAX_NPREFIX`
const LONGEST_PREFIX: u64 = 10_000_000;

/// The hidden column for the language of a row in a table without `languageid=`.
pub(crate) const NO_LANGUAGE: &str = "__langid";

/// Where the texts of the rows are.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) enum Content {
    /// In `v_content`.
    #[default]
    Own,
    /// Nowhere.
    None,
    /// In a table of the application.
    Table(String),
}

/// What an FTS5 index has of each word in a row: its places, the columns it is in, or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Detail {
    #[default]
    Full,
    Columns,
    None,
}

/// A full-text table.
#[derive(Debug, Clone, Default)]
pub(crate) struct Definition {
    pub columns: Vec<String>,
    /// Of each column whether its words are in the index.
    pub is_indexed: Vec<bool>,
    /// How many characters (for FTS3 and 4: bytes) the words of the other indexes have.
    pub prefixes: Vec<usize>,
    /// The name of the tokenizer and its options, if it has one.
    pub tokenizer: Vec<String>,
    pub content: Content,
    pub content_rowid: Option<String>,
    /// Whether it has `v_docsize`.
    pub has_sizes: bool,
    pub detail: Detail,
    /// Whether rows can go though their texts are nowhere: `contentless_delete=1`.
    pub deletes: bool,
    /// Whether the lists of an FTS4 table begin with the highest id.
    pub descends: bool,
    /// The column with the number of the language of a row: `languageid=`.
    pub language: Option<String>,
    /// The functions that the texts go through to `v_content` and back: `compress=` and
    /// `uncompress=`.
    pub packs: Option<(String, String)>,
    /// The names of `notindexed=`.
    left_out: Vec<String>,
    /// What it has that we can't write.
    pub unknown: Option<String>,
}

/// `fts5_iswhitespace()`. (Of other characters the text has none at its ends.)
fn skipped(text: &str) -> &str {
    text.trim_start_matches(' ')
}

/// The first word of `text`, in quotes or not, and what comes after it.
/// (`fts5ConfigGobbleWord()`)
fn word(text: &str) -> Option<(String, bool, &str)> {
    let first = text.chars().next()?;
    if matches!(first, '[' | '\'' | '"' | '`') {
        let last = if first == '[' { ']' } else { first };
        let mut inner = String::new();
        let mut rest = text[1..].chars();
        while let Some(c) = rest.next() {
            if c == last {
                if !rest.as_str().starts_with(last) {
                    break;
                }
                rest.next();
            }
            inner.push(c);
        }
        return Some((inner, true, rest.as_str()));
    }
    let (bare, rest) = bare_word(text)?;
    Some((bare.to_string(), false, rest))
}

/// `fts5ConfigSkipBareword()`
fn bare_word(text: &str) -> Option<(&str, &str)> {
    let is_in = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '\x1a' || !c.is_ascii();
    let end = text.find(|c| !is_in(c)).unwrap_or(text.len());
    (end > 0).then(|| text.split_at(end))
}

/// The words of `tokenize=`: each is bare, or in `'`.
fn tokenizer_words(text: &str) -> Option<Vec<String>> {
    let mut all = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        rest = skipped(rest);
        let (found, after) = if rest.starts_with('\'') {
            let mut end = 1;
            loop {
                end += rest[end..].find('\'')? + 1;
                if !rest[end..].starts_with('\'') {
                    break;
                }
                end += 1;
            }
            (unquoted(&rest[..end]), &rest[end..])
        } else {
            let (found, after) = bare_word(rest)?;
            (found.to_string(), after)
        };
        all.push(found);
        rest = skipped(after);
    }
    Some(all)
}

fn flag(name: &str, value: &str) -> Result<bool, String> {
    match value {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(format!("malformed {name}=... directive")),
    }
}

/// `sqlite3Fts3IsIdChar()`
fn is_id(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '$' | '_') || !c.is_ascii()
}

/// The first word of `text`, in quotes if it has them, and what comes after it.
/// (`sqlite3Fts3NextToken()`)
fn old_word(text: &str) -> Option<(&str, &str)> {
    let start = text.find(|c| is_id(c) || matches!(c, '\'' | '"' | '`' | '['))?;
    let text = &text[start..];
    let end = match text.as_bytes()[0] {
        quote @ (b'\'' | b'"' | b'`') => {
            let bytes = text.as_bytes();
            let mut at = 1;
            while at < bytes.len() {
                if bytes[at] == quote {
                    at += 1;
                    if bytes.get(at) != Some(&quote) {
                        break;
                    }
                }
                at += 1;
            }
            at.min(bytes.len())
        }
        b'[' => text.find(']').map_or(text.len(), |at| at + 1),
        _ => text.find(|c| !is_id(c)).unwrap_or(text.len()),
    };
    Some(text.split_at(end))
}

impl Definition {
    /// Reads the arguments of the module for the table `name`.
    pub fn read(module: VTabEngine, name: &str, args: &[String]) -> Result<Self, String> {
        let args = args.iter().map(|arg| arg.trim()).filter(|a| !a.is_empty());
        let args: Vec<&str> = args.collect();
        let (made, hidden) = match module {
            VTabEngine::Fts5 => (Self::of_fts5(name, &args)?, ["rank"]),
            VTabEngine::Fts3 => (Self::of_fts3(&args, false)?, ["docid"]),
            VTabEngine::Fts4 => (Self::of_fts3(&args, true)?, ["docid"]),
        };
        // `sqlite3_declare_vtab()` makes a table of them.
        let of_table = [name, hidden[0]];
        let mut names: Vec<String> = made
            .columns
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let has_columns = !names.is_empty();
        names.extend(of_table.iter().map(|name| name.to_ascii_lowercase()));
        if module != VTabEngine::Fts5 {
            let language = made.language.as_deref().unwrap_or(NO_LANGUAGE);
            names.push(language.to_ascii_lowercase());
        }
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        let is_open = matches!(made.content, Content::Table(_)) && module == VTabEngine::Fts4;
        if names.len() < count || !has_columns && !is_open {
            return Err(format!("vtable constructor failed: {name}"));
        }
        Ok(made)
    }

    /// `sqlite3Fts5ConfigParse()`
    fn of_fts5(name: &str, args: &[&str]) -> Result<Self, String> {
        let mut made = Definition {
            has_sizes: true,
            ..Definition::default()
        };
        if name.eq_ignore_ascii_case("rank") {
            return Err(format!("reserved fts5 table name: {name}"));
        }
        for arg in args {
            let wrong = || format!("parse error in \"{arg}\"");
            let (first, is_quoted, rest) = word(arg).ok_or_else(wrong)?;
            let rest = skipped(rest);
            let value = rest.strip_prefix('=');
            if value.is_some() && is_quoted {
                return Err(wrong());
            }
            let rest = skipped(value.unwrap_or(rest));
            let second = if rest.is_empty() {
                None
            } else {
                match word(rest) {
                    Some((second, _, "")) => Some(second),
                    _ => return Err(wrong()),
                }
            };
            if value.is_some() {
                let value = second.unwrap_or_default();
                made.option(&first, &value)?;
                continue;
            }
            if ["rank", "rowid"]
                .iter()
                .any(|n| first.eq_ignore_ascii_case(n))
            {
                return Err(format!("reserved fts5 column name: {first}"));
            }
            if let Some(other) = second
                .as_ref()
                .filter(|s| !s.eq_ignore_ascii_case("unindexed"))
            {
                return Err(format!("unrecognized column option: {other}"));
            }
            made.columns.push(first);
            made.is_indexed.push(second.is_none());
        }
        if made.deletes {
            if made.content != Content::None {
                return Err("contentless_delete=1 requires a contentless table".to_string());
            }
            if !made.has_sizes {
                return Err("contentless_delete=1 is incompatible with columnsize=0".to_string());
            }
        }
        Ok(made)
    }

    /// `fts5ConfigParseSpecial()`
    fn option(&mut self, name: &str, value: &str) -> Result<(), String> {
        // (Any beginning of a name will do.)
        let given = name.to_ascii_lowercase();
        let is = |option: &str| option.starts_with(&given);
        if is("prefix") {
            return self.read_prefixes(value);
        }
        if is("tokenize") {
            if !self.tokenizer.is_empty() {
                return Err("multiple tokenize=... directives".to_string());
            }
            let words = tokenizer_words(value).ok_or("parse error in tokenize directive")?;
            self.tokenizer = if words.is_empty() {
                vec!["unicode61".to_string()]
            } else {
                words
            };
            let name = self.tokenizer[0].to_ascii_lowercase();
            if !["unicode61", "ascii", "trigram", "porter"].contains(&name.as_str()) {
                return Err(format!("no such tokenizer: {}", self.tokenizer[0]));
            }
            return match Tokenizer::of_fts5(&self.tokenizer) {
                Some(_) => Ok(()),
                None => Err("error in tokenizer constructor".to_string()),
            };
        }
        if is("content") {
            if self.content != Content::Own {
                return Err("multiple content=... directives".to_string());
            }
            self.content = match value {
                "" => Content::None,
                table => Content::Table(table.to_string()),
            };
        } else if is("contentless_delete") {
            self.deletes = flag("contentless_delete", value)?;
        } else if is("content_rowid") {
            if self.content_rowid.is_some() {
                return Err("multiple content_rowid=... directives".to_string());
            }
            self.content_rowid = Some(value.to_string());
        } else if is("columnsize") {
            self.has_sizes = flag("columnsize", value)?;
        } else if is("detail") {
            let value = value.to_ascii_lowercase();
            let all = [
                ("none", Detail::None),
                ("full", Detail::Full),
                ("columns", Detail::Columns),
            ];
            let mut of = all.iter().filter(|(name, _)| name.starts_with(&value));
            match (of.next(), of.next()) {
                (Some((_, detail)), None) => self.detail = *detail,
                _ => return Err("malformed detail=... directive".to_string()),
            }
        } else if is("tokendata") {
            // (None of the tokenizers adds data to its words.)
            flag("tokendata", value)?;
        } else {
            return Err(format!("unrecognized option: \"{name}\""));
        }
        Ok(())
    }

    fn read_prefixes(&mut self, value: &str) -> Result<(), String> {
        let mut rest = value;
        let mut is_first = true;
        loop {
            rest = skipped(rest);
            if let Some(after) = rest.strip_prefix(',').filter(|_| !is_first) {
                rest = skipped(after);
            } else if rest.is_empty() {
                return Ok(());
            }
            let end = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            if end == 0 {
                return Err("malformed prefix=... directive".to_string());
            }
            if self.prefixes.len() == MOST_PREFIXES {
                return Err(format!("too many prefix indexes (max {MOST_PREFIXES})"));
            }
            let length = rest[..end].parse().ok().filter(|n| (1..1000).contains(n));
            let length = length.ok_or("prefix length out of range (max 999)")?;
            self.prefixes.push(length);
            rest = &rest[end..];
            is_first = false;
        }
    }

    /// `fts3InitVtab()`
    fn of_fts3(args: &[&str], is_fts4: bool) -> Result<Self, String> {
        let mut made = Definition {
            has_sizes: is_fts4,
            ..Definition::default()
        };
        let (mut left_out, mut pack, mut unpack) = (Vec::new(), None, None);
        let mut prefixes = String::new();
        for arg in args {
            let after = arg
                .get(..8)
                .filter(|name| name.eq_ignore_ascii_case("tokenize"));
            let after = after.and_then(|_| arg[8..].chars().next());
            if let Some(next) = after.filter(|c| !is_id(*c) && made.tokenizer.is_empty()) {
                made.read_tokenizer(&arg[8 + next.len_utf8()..])?;
                continue;
            }
            let Some((name, value)) = arg.split_once('=').filter(|_| is_fts4) else {
                let name = old_word(arg).map_or(String::new(), |(name, _)| unquoted(name));
                made.columns.push(name);
                continue;
            };
            let value = unquoted_start(value);
            match name.to_ascii_lowercase().as_str() {
                "matchinfo" => {
                    if !value.eq_ignore_ascii_case("fts3") {
                        return Err(format!("unrecognized matchinfo: {value}"));
                    }
                    made.has_sizes = false;
                }
                "prefix" => prefixes = value,
                "compress" => pack = Some(value),
                "uncompress" => unpack = Some(value),
                "order" => {
                    made.descends = value.eq_ignore_ascii_case("desc");
                    if !made.descends && !value.eq_ignore_ascii_case("asc") {
                        return Err(format!("unrecognized order: {value}"));
                    }
                }
                "content" => {
                    made.content = match value.as_str() {
                        "" => Content::None,
                        _ => Content::Table(value),
                    }
                }
                "languageid" => made.language = Some(value),
                "notindexed" => left_out.push(value),
                _ => return Err(format!("unrecognized parameter: {arg}")),
            }
        }
        if made.content != Content::Own {
            (pack, unpack) = (None, None);
        }
        if made.columns.is_empty() {
            match made.content {
                Content::Own => made.columns.push("content".to_string()),
                // (The columns would be those of a table without a name.)
                Content::None => return Err("no such table: main.".to_string()),
                Content::Table(_) => {}
            }
        }
        made.read_old_prefixes(&prefixes)
            .ok_or_else(|| format!("error parsing prefix parameter: {prefixes}"))?;
        made.left_out = left_out;
        made.take_columns(Vec::new());
        // (`SQLite` names the last one.)
        let is_missing =
            |name: &&String| !made.columns.iter().any(|c| c.eq_ignore_ascii_case(name));
        let missing = made.left_out.iter().rev().find(is_missing);
        if let Some(name) = missing.filter(|_| !made.columns.is_empty()) {
            return Err(format!("no such column: {name}"));
        }
        made.packs = match (pack, unpack) {
            (Some(pack), Some(unpack)) => Some((pack, unpack)),
            (None, None) => None,
            (pack, _) => {
                let missing = pack.map_or("compress", |_| "uncompress");
                return Err(format!("missing {missing} parameter in fts4 constructor"));
            }
        };
        Ok(made)
    }

    /// A table without columns of its own gets those of the table with its texts.
    pub fn take_columns(&mut self, columns: Vec<String>) {
        if self.columns.is_empty() {
            let is_language = |c: &String| {
                let language = self.language.iter();
                language.into_iter().any(|l| l.eq_ignore_ascii_case(c))
            };
            self.columns = columns.into_iter().filter(|c| !is_language(c)).collect();
        }
        if self.is_indexed.len() < self.columns.len() {
            let is = |column: &String| self.left_out.iter().any(|l| l.eq_ignore_ascii_case(column));
            self.is_indexed = self.columns.iter().map(|column| !is(column)).collect();
        }
    }

    /// `sqlite3Fts3InitTokenizer()`
    fn read_tokenizer(&mut self, text: &str) -> Result<(), String> {
        let mut rest = text;
        while let Some((found, after)) = old_word(rest) {
            self.tokenizer.push(unquoted(found));
            rest = after;
        }
        if self.tokenizer.is_empty() {
            self.tokenizer.push(text.to_string());
        }
        let name = &self.tokenizer[0];
        if !["simple", "porter", "unicode61"].contains(&name.as_str()) {
            return Err(format!("unknown tokenizer: {name}"));
        }
        match Tokenizer::of_fts3(&self.tokenizer) {
            Some(_) => Ok(()),
            None => Err("unknown tokenizer".to_string()),
        }
    }

    /// `fts3PrefixParameter()`
    fn read_old_prefixes(&mut self, value: &str) -> Option<()> {
        if value.is_empty() {
            return Some(());
        }
        let mut rest = value;
        for _ in 0..=value.matches(',').count() {
            let end = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            if end == 0 {
                return None;
            }
            let length = rest[..end].parse::<u64>().ok()?;
            if (1..=LONGEST_PREFIX).contains(&length) {
                self.prefixes.push(usize::try_from(length).ok()?);
            }
            let next = rest[end..].chars().next().map_or(0, char::len_utf8);
            rest = &rest[end + next..];
        }
        Some(())
    }
}

/// What the quotes at the start of `value` have in them, or `value` as it is.
/// (`sqlite3Fts3Dequote()`)
fn unquoted_start(value: &str) -> String {
    match word(value) {
        Some((inner, true, _)) => inner,
        _ => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Content, Definition};
    use crate::vtabs::VTabEngine::{Fts3, Fts4, Fts5};

    fn read(module: crate::vtabs::VTabEngine, args: &[&str]) -> Result<Definition, String> {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
        Definition::read(module, "v", &args)
    }

    #[test]
    fn options_are_read_as_in_sqlite() {
        let made = read(
            Fts5,
            &["'a b'", "c UNINDEXED", "pre='2, 3'", "tok=\"porter ascii\""],
        );
        let made = made.expect("a table");
        assert_eq!(made.columns, ["a b", "c"]);
        assert_eq!(made.is_indexed, [true, false]);
        assert_eq!(made.prefixes, [2, 3]);
        assert_eq!(made.tokenizer, ["porter", "ascii"]);
        let made = read(
            Fts4,
            &[
                "a INT",
                "[b c]",
                "order=DESC",
                "notindexed=a",
                "content=\"t\"",
            ],
        );
        let made = made.expect("a table");
        assert_eq!(made.columns, ["a", "b c"]);
        assert_eq!(made.is_indexed, [false, true]);
        assert!(made.descends && made.content == Content::Table("t".to_string()));
        let made = read(Fts3, &["a", "prefix=2"]).expect("a table");
        assert_eq!(made.columns, ["a", "prefix"]);
    }

    #[test]
    fn mistakes_have_the_texts_of_sqlite() {
        for (module, args, text) in [
            (Fts5, &["a", "b=c"][..], "unrecognized option: \"b\""),
            (Fts5, &["a b"], "unrecognized column option: b"),
            (Fts5, &["a", "A"], "vtable constructor failed: v"),
            (Fts5, &["b UNINDEXED x"], "parse error in \"b UNINDEXED x\""),
            (
                Fts5,
                &["a", "prefix='1 1000'"],
                "prefix length out of range (max 999)",
            ),
            (Fts4, &["a", "b=c"], "unrecognized parameter: b=c"),
            (Fts4, &["a", "tokenize=nix"], "unknown tokenizer: nix"),
            (
                Fts4,
                &["a", "prefix='2,,4'"],
                "error parsing prefix parameter: 2,,4",
            ),
            (Fts4, &["a", "notindexed=b"], "no such column: b"),
            (Fts3, &["a", "docid"], "vtable constructor failed: v"),
        ] {
            assert_eq!(read(module, args).err().as_deref(), Some(text), "{args:?}");
        }
    }
}
