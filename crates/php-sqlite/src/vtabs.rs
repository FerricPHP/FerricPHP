// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Persistent full-text search (`fts3`, `fts4`, `fts5`) and spatial index
//! (`rtree`, `rtree_i32`) virtual table support backed by SQLite shadow tables.

use crate::compat::{quoted, tokens};
use crate::dialect::Rules;
use std::collections::HashMap;
use turso_core as tc;
use turso_core::ast::{
    As, Expr, FromClause, FunctionTail, InsertBody, JoinedSelectTable, LikeOperator, Literal, Name,
    OneSelect, QualifiedName, ResultColumn, Select, SelectTable, Stmt, Type, UnaryOperator,
};
use turso_core::Value;

/// Supported virtual table module kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VTabEngine {
    Fts3,
    Fts4,
    Fts5,
    RTree { i32_coords: bool },
}

impl VTabEngine {
    pub fn from_module(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "fts3" => Some(Self::Fts3),
            "fts4" => Some(Self::Fts4),
            "fts5" => Some(Self::Fts5),
            "rtree" => Some(Self::RTree { i32_coords: false }),
            "rtree_i32" => Some(Self::RTree { i32_coords: true }),
            _ => None,
        }
    }

    pub fn is_fts(self) -> bool {
        matches!(self, Self::Fts3 | Self::Fts4 | Self::Fts5)
    }

    pub fn is_rtree(self) -> bool {
        matches!(self, Self::RTree { .. })
    }
}

/// FTS tokenizer mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tokenizer {
    Simple,
    Unicode61,
    Porter,
}

impl Tokenizer {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Simple => "simple",
            Self::Unicode61 => "unicode61",
            Self::Porter => "porter",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "porter" => Self::Porter,
            "unicode61" => Self::Unicode61,
            _ => Self::Simple,
        }
    }
}

/// Metadata describing an FTS3/4/5 or R*Tree virtual table and its backing
/// B-tree shadow table.
#[derive(Clone, Debug)]
pub(crate) struct VTabMeta {
    pub name: String,
    pub engine: VTabEngine,
    pub tokenizer: Tokenizer,
    /// Visible column names in declaration order.
    pub columns: Vec<String>,
    /// Backing B-tree shadow table name (`<name>_content` or `<name>_rowid`).
    pub backing_table: String,
    /// Backing rowid column (`docid` for FTS3/4, `id` for FTS5, `columns[0]` for R*Tree).
    pub rowid_col: String,
    /// Backing column names corresponding 1-to-1 with `columns`.
    pub backing_cols: Vec<String>,
    /// Whether `<name>_content` is a table of the application: `SQLite` makes
    /// none for a table with a `content` of its own.
    pub foreign_content: bool,
}

impl VTabMeta {
    /// Builds metadata from the module name, table name, and raw module arguments.
    pub fn from_spec(
        table_name: &str,
        module_name: &str,
        raw_args: &[String],
        existing_backing_cols: Option<Vec<String>>,
    ) -> Option<Self> {
        let engine = VTabEngine::from_module(module_name)?;
        let mut tokenizer = match engine {
            VTabEngine::Fts5 => Tokenizer::Unicode61,
            _ => Tokenizer::Simple,
        };
        let mut columns = Vec::new();
        for raw in raw_args {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if engine.is_fts() {
                if let Some((k, v)) = split_option(trimmed) {
                    if k.eq_ignore_ascii_case("tokenize") {
                        let val = unquote_option_val(v).to_ascii_lowercase();
                        if val.contains("porter") {
                            tokenizer = Tokenizer::Porter;
                        } else if val.contains("unicode61") {
                            tokenizer = Tokenizer::Unicode61;
                        } else {
                            tokenizer = Tokenizer::Simple;
                        }
                    }
                    continue;
                }
                if let Some(col) = first_ident(trimmed) {
                    if !columns
                        .iter()
                        .any(|c: &String| c.eq_ignore_ascii_case(&col))
                    {
                        columns.push(col);
                    }
                }
            } else if let Some(col) = first_ident(trimmed.trim_start_matches('+')) {
                if !columns
                    .iter()
                    .any(|c: &String| c.eq_ignore_ascii_case(&col))
                {
                    columns.push(col);
                }
            }
        }
        if engine.is_fts() && columns.is_empty() {
            columns.push("content".to_string());
        }
        if engine.is_rtree() {
            let backing_table = format!("{table_name}_rowid");
            let rowid_col = columns.first().cloned().unwrap_or_else(|| "id".to_string());
            let backing_cols = existing_backing_cols.unwrap_or_else(|| columns.clone());
            return Some(Self {
                name: table_name.to_string(),
                engine,
                tokenizer,
                columns,
                backing_table,
                rowid_col,
                backing_cols,
                foreign_content: false,
            });
        }
        let backing_table = format!("{table_name}_content");
        let default_rowid = match engine {
            VTabEngine::Fts5 => "id".to_string(),
            _ => "docid".to_string(),
        };
        let (rowid_col, backing_cols) = if let Some(existing) = existing_backing_cols {
            if existing.len() >= 1 + columns.len() {
                (existing[0].clone(), existing[1..1 + columns.len()].to_vec())
            } else {
                (
                    default_rowid,
                    (0..columns.len()).map(|i| format!("c{i}")).collect(),
                )
            }
        } else {
            (
                default_rowid,
                (0..columns.len()).map(|i| format!("c{i}")).collect(),
            )
        };
        Some(Self {
            name: table_name.to_string(),
            engine,
            tokenizer,
            columns,
            backing_table,
            rowid_col,
            backing_cols,
            foreign_content: false,
        })
    }

    /// Generates `CREATE TABLE IF NOT EXISTS ...` DDL for the backing shadow table.
    pub fn create_backing_sql(&self, db: Option<&str>) -> String {
        let prefix = db.map_or(String::new(), |d| format!("{}.", quoted(d)));
        let tbl = quoted(&self.backing_table);
        match self.engine {
            VTabEngine::Fts3 | VTabEngine::Fts4 | VTabEngine::Fts5 => {
                let mut cols = vec![format!("{} INTEGER PRIMARY KEY", quoted(&self.rowid_col))];
                for bc in &self.backing_cols {
                    cols.push(quoted(bc));
                }
                format!(
                    "CREATE TABLE IF NOT EXISTS {prefix}{tbl}({})",
                    cols.join(", ")
                )
            }
            VTabEngine::RTree { i32_coords } => {
                let coord_ty = if i32_coords { "INTEGER" } else { "REAL" };
                let mut cols = Vec::with_capacity(self.backing_cols.len());
                for (i, bc) in self.backing_cols.iter().enumerate() {
                    if i == 0 {
                        cols.push(format!("{} INTEGER PRIMARY KEY", quoted(bc)));
                    } else {
                        cols.push(format!("{} {coord_ty}", quoted(bc)));
                    }
                }
                format!(
                    "CREATE TABLE IF NOT EXISTS {prefix}{tbl}({})",
                    cols.join(", ")
                )
            }
        }
    }

    /// All shadow table names associated with this virtual table (including
    /// C-SQLite shadow tables, so `DROP TABLE` cleans up both).
    pub fn shadow_table_names(&self) -> Vec<String> {
        let base = &self.name;
        let mut names = match self.engine {
            VTabEngine::Fts3 | VTabEngine::Fts4 => vec![
                format!("{base}_content"),
                format!("{base}_segments"),
                format!("{base}_segdir"),
                format!("{base}_docsize"),
                format!("{base}_stat"),
            ],
            VTabEngine::Fts5 => vec![
                format!("{base}_content"),
                format!("{base}_data"),
                format!("{base}_idx"),
                format!("{base}_docsize"),
                format!("{base}_config"),
            ],
            VTabEngine::RTree { .. } => vec![
                format!("{base}_rowid"),
                format!("{base}_node"),
                format!("{base}_parent"),
            ],
        };
        if self.foreign_content {
            names.retain(|name| *name != self.backing_table);
        }
        names
    }
}

/// Whether the arguments of a module name another table for the texts, or none.
pub(crate) fn has_content_option(module: VTabEngine, args: &[String]) -> bool {
    let is_content = |arg: &String| {
        split_option(arg.trim()).is_some_and(|(key, _)| key.eq_ignore_ascii_case("content"))
    };
    matches!(module, VTabEngine::Fts4 | VTabEngine::Fts5) && args.iter().any(is_content)
}

/// Why a table that `SQLite` made isn't changed: its index is in shadow tables
/// that only `SQLite` keeps up to date. What is written to the table without
/// them can't be found there, and damages the index.
pub(crate) fn only_read(meta: &VTabMeta) -> String {
    let name = &meta.name;
    if meta.engine.is_rtree() {
        return format!("table {name}: it can't be changed, as SQLite made its R*Tree index and a write here would damage it");
    }
    format!("table {name}: it can't be changed, as SQLite made its full-text index and a write here would damage it; a new table filled with INSERT INTO ... SELECT can be written to")
}

/// The virtual table a statement changes, if it is one of these.
fn changed(table: &QualifiedName, rules: &Rules) -> tc::Result<Option<VTabMeta>> {
    let db = table.namespace.as_ref().map(|n| n.as_str());
    let name = table.name.as_str();
    let meta = rules.vtab_meta(db, name);
    match &meta {
        Some(meta) if rules.has_index_of_sqlite(db, name) => {
            Err(tc::LimboError::ParseError(only_read(meta)))
        }
        _ => Ok(meta),
    }
}

/// Parses a `CREATE VIRTUAL TABLE [IF NOT EXISTS] [db.]name USING mod[(args)]`
/// SQL string into `(db, table_name, module_name, args)`.
pub(crate) fn parse_create_vtab_sql(
    sql: &str,
) -> Option<(Option<String>, String, String, Vec<String>)> {
    let bytes = sql.as_bytes();
    let toks = tokens(bytes);
    if toks.len() < 6 {
        return None;
    }
    if !toks[0].is(bytes, "create") || !toks[1].is(bytes, "virtual") || !toks[2].is(bytes, "table")
    {
        return None;
    }
    let mut i = 3;
    if toks.get(i).is_some_and(|t| t.is(bytes, "if"))
        && toks.get(i + 1).is_some_and(|t| t.is(bytes, "not"))
        && toks.get(i + 2).is_some_and(|t| t.is(bytes, "exists"))
    {
        i += 3;
    }
    let (db, table_name) = if toks.get(i + 1).is_some_and(|t| t.is(bytes, ".")) {
        let d = toks.get(i)?.name(bytes);
        let n = toks.get(i + 2)?.name(bytes);
        i += 3;
        (Some(d), n)
    } else {
        let n = toks.get(i)?.name(bytes);
        i += 1;
        (None, n)
    };
    if !toks.get(i).is_some_and(|t| t.is(bytes, "using")) {
        return None;
    }
    let module_name = toks.get(i + 1)?.name(bytes);
    let mut args = Vec::new();
    if let Some(open) = toks.get(i + 2) {
        if open.is(bytes, "(") {
            let start = open.end;
            // Find matching closing paren at top level.
            let mut depth = 1usize;
            let mut arg_start = start;
            let mut k = i + 3;
            while k < toks.len() {
                let t = toks[k];
                if t.is(bytes, "(") {
                    depth += 1;
                } else if t.is(bytes, ")") {
                    depth -= 1;
                    if depth == 0 {
                        let piece = sql[arg_start..t.start].trim();
                        if !piece.is_empty() {
                            args.push(piece.to_string());
                        }
                        break;
                    }
                } else if depth == 1 && t.is(bytes, ",") {
                    let piece = sql[arg_start..t.start].trim();
                    if !piece.is_empty() {
                        args.push(piece.to_string());
                    }
                    arg_start = t.end;
                }
                k += 1;
            }
        }
    }
    Some((db, table_name, module_name, args))
}

fn split_option(arg: &str) -> Option<(&str, &str)> {
    let bytes = arg.as_bytes();
    let mut in_quote: Option<u8> = None;
    let mut depth = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        if let Some(q) = in_quote {
            if b == q {
                in_quote = None;
            }
            continue;
        }
        match b {
            b'\'' | b'"' | b'`' => in_quote = Some(b),
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b'=' if depth == 0 => {
                return Some((arg[..i].trim(), arg[i + 1..].trim()));
            }
            _ => {}
        }
    }
    None
}

fn unquote_option_val(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 {
        let bytes = v.as_bytes();
        if (bytes[0] == b'\'' && bytes[v.len() - 1] == b'\'')
            || (bytes[0] == b'"' && bytes[v.len() - 1] == b'"')
        {
            return v[1..v.len() - 1].to_string();
        }
    }
    v.to_string()
}

fn first_ident(arg: &str) -> Option<String> {
    let bytes = arg.as_bytes();
    let toks = tokens(bytes);
    let first = toks.first()?;
    let name = first.name(bytes);
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// Validates R*Tree arguments when creating the virtual table schema.
pub(crate) fn validate_rtree_columns(cols: &[String]) -> Result<(), String> {
    if cols.len() < 3 || cols.len() > 11 || cols.len() % 2 == 0 {
        return Err(format!(
            "Wrong number of columns for an rtree table: {}",
            cols.len()
        ));
    }
    Ok(())
}

// ============================================================================
// Tokenization & Porter Stemmer
// ============================================================================

/// A token extracted from text, with its byte span in the original string and
/// normalized (lowercased, optionally stemmed) form.
#[derive(Debug, Clone)]
struct SpanToken {
    start: usize,
    end: usize,
    norm: String,
}

fn tokenize_spans(text: &str, tok: Tokenizer) -> Vec<SpanToken> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (idx, ch) in text.char_indices() {
        let is_word = match tok {
            Tokenizer::Unicode61 => ch.is_alphanumeric(),
            Tokenizer::Simple | Tokenizer::Porter => {
                ch.is_ascii_alphanumeric() || ch == '_' || !ch.is_ascii()
            }
        };
        if is_word {
            if start.is_none() {
                start = Some(idx);
            }
        } else if let Some(s) = start.take() {
            let raw = &text[s..idx];
            let norm = normalize_term(raw, tok);
            if !norm.is_empty() {
                out.push(SpanToken {
                    start: s,
                    end: idx,
                    norm,
                });
            }
        }
    }
    if let Some(s) = start {
        let raw = &text[s..];
        let norm = normalize_term(raw, tok);
        if !norm.is_empty() {
            out.push(SpanToken {
                start: s,
                end: text.len(),
                norm,
            });
        }
    }
    out
}

fn normalize_term(raw: &str, tok: Tokenizer) -> String {
    let lower = raw.to_lowercase();
    match tok {
        Tokenizer::Porter => porter_stem(&lower),
        Tokenizer::Simple | Tokenizer::Unicode61 => lower,
    }
}

/// Standard English Porter stemmer (aligned with SQLite's `fts3_porter.c`).
pub(crate) fn porter_stem(word: &str) -> String {
    if word.len() <= 2 || !word.is_ascii() || !word.bytes().all(|b| b.is_ascii_lowercase()) {
        return word.to_string();
    }
    let mut b = word.as_bytes().to_vec();

    fn is_consonant(b: &[u8], i: usize) -> bool {
        match b[i] {
            b'a' | b'e' | b'i' | b'o' | b'u' => false,
            b'y' => i == 0 || !is_consonant(b, i - 1),
            _ => true,
        }
    }

    /// Measure `m`: count of VC sequences in `b[0..len]`.
    fn measure(b: &[u8], len: usize) -> usize {
        let mut n = 0;
        let mut i = 0;
        while i < len && is_consonant(b, i) {
            i += 1;
        }
        while i < len {
            while i < len && !is_consonant(b, i) {
                i += 1;
            }
            if i >= len {
                break;
            }
            while i < len && is_consonant(b, i) {
                i += 1;
            }
            n += 1;
        }
        n
    }

    fn has_vowel(b: &[u8], len: usize) -> bool {
        (0..len).any(|i| !is_consonant(b, i))
    }

    fn double_consonant(b: &[u8]) -> bool {
        let n = b.len();
        n >= 2 && b[n - 1] == b[n - 2] && is_consonant(b, n - 1)
    }

    fn ends_cvc(b: &[u8], len: usize) -> bool {
        len >= 3
            && is_consonant(b, len - 1)
            && !is_consonant(b, len - 2)
            && is_consonant(b, len - 3)
            && !matches!(b[len - 1], b'w' | b'x' | b'y')
    }

    fn replace_suffix(b: &mut Vec<u8>, suffix: &[u8], repl: &[u8], min_m: usize) -> bool {
        if b.ends_with(suffix) {
            let stem_len = b.len() - suffix.len();
            if measure(b, stem_len) > min_m {
                b.truncate(stem_len);
                b.extend_from_slice(repl);
            }
            return true;
        }
        false
    }

    // Step 1a
    if b.ends_with(b"sses") {
        b.truncate(b.len() - 2);
    } else if b.ends_with(b"ies") {
        b.truncate(b.len() - 2);
    } else if !b.ends_with(b"ss") && b.ends_with(b"s") {
        b.pop();
    }

    // Step 1b
    let mut step1b_extra = false;
    if b.ends_with(b"eed") {
        let stem_len = b.len() - 3;
        if measure(&b, stem_len) > 0 {
            b.pop();
        }
    } else if b.ends_with(b"ed") && has_vowel(&b, b.len() - 2) {
        b.truncate(b.len() - 2);
        step1b_extra = true;
    } else if b.ends_with(b"ing") && has_vowel(&b, b.len() - 3) {
        b.truncate(b.len() - 3);
        step1b_extra = true;
    }
    if step1b_extra {
        if b.ends_with(b"at") || b.ends_with(b"bl") || b.ends_with(b"iz") {
            b.push(b'e');
        } else if double_consonant(&b) && !matches!(b.last(), Some(b'l' | b's' | b'z')) {
            b.pop();
        } else if measure(&b, b.len()) == 1 && ends_cvc(&b, b.len()) {
            b.push(b'e');
        }
    }

    // Step 1c
    if b.ends_with(b"y") && has_vowel(&b, b.len() - 1) {
        if let Some(last) = b.last_mut() {
            *last = b'i';
        }
    }

    // Step 2
    const STEP2: &[(&[u8], &[u8])] = &[
        (b"ational", b"ate"),
        (b"tional", b"tion"),
        (b"enci", b"ence"),
        (b"anci", b"ance"),
        (b"izer", b"ize"),
        (b"bli", b"ble"),
        (b"alli", b"al"),
        (b"entli", b"ent"),
        (b"eli", b"e"),
        (b"ousli", b"ous"),
        (b"ization", b"ize"),
        (b"ation", b"ate"),
        (b"ator", b"ate"),
        (b"alism", b"al"),
        (b"iveness", b"ive"),
        (b"fulness", b"ful"),
        (b"ousness", b"ous"),
        (b"aliti", b"al"),
        (b"iviti", b"ive"),
        (b"biliti", b"ble"),
        (b"logi", b"log"),
    ];
    for &(suf, repl) in STEP2 {
        if replace_suffix(&mut b, suf, repl, 0) {
            break;
        }
    }

    // Step 3
    const STEP3: &[(&[u8], &[u8])] = &[
        (b"icate", b"ic"),
        (b"ative", b""),
        (b"alize", b"al"),
        (b"iciti", b"ic"),
        (b"ical", b"ic"),
        (b"ful", b""),
        (b"ness", b""),
    ];
    for &(suf, repl) in STEP3 {
        if replace_suffix(&mut b, suf, repl, 0) {
            break;
        }
    }

    // Step 4
    const STEP4: &[&[u8]] = &[
        b"al", b"ance", b"ence", b"er", b"ic", b"able", b"ible", b"ant", b"ement", b"ment", b"ent",
        b"ou", b"ism", b"ate", b"iti", b"ous", b"ive", b"ize",
    ];
    let mut step4_done = false;
    for &suf in STEP4 {
        if b.ends_with(suf) {
            let stem_len = b.len() - suf.len();
            if measure(&b, stem_len) > 1 {
                b.truncate(stem_len);
            }
            step4_done = true;
            break;
        }
    }
    if !step4_done && b.ends_with(b"ion") && b.len() > 3 {
        let stem_len = b.len() - 3;
        if matches!(b[stem_len - 1], b's' | b't') && measure(&b, stem_len) > 1 {
            b.truncate(stem_len);
        }
    }

    // Step 5a
    if b.ends_with(b"e") {
        let stem_len = b.len() - 1;
        let m = measure(&b, stem_len);
        if m > 1 || (m == 1 && !ends_cvc(&b, stem_len)) {
            b.pop();
        }
    }

    // Step 5b
    if measure(&b, b.len()) > 1 && double_consonant(&b) && b.ends_with(b"l") {
        b.pop();
    }

    String::from_utf8(b).unwrap_or_else(|_| word.to_string())
}

// ============================================================================
// FTS Query Parser & Evaluator
// ============================================================================

#[derive(Debug, Clone)]
enum FtsQuery {
    Term {
        col: Option<String>,
        norm: String,
        prefix: bool,
    },
    Phrase {
        col: Option<String>,
        terms: Vec<String>,
    },
    And(Box<FtsQuery>, Box<FtsQuery>),
    Or(Box<FtsQuery>, Box<FtsQuery>),
    Not(Box<FtsQuery>),
}

#[derive(Debug, Clone)]
enum QTok {
    LParen,
    RParen,
    And,
    Or,
    Not,
    Minus,
    Phrase(Option<String>, String),
    Word(Option<String>, String, bool),
}

fn lex_query(q: &str) -> Vec<QTok> {
    let bytes = q.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        match b {
            b'(' => {
                out.push(QTok::LParen);
                i += 1;
            }
            b')' => {
                out.push(QTok::RParen);
                i += 1;
            }
            b'-' => {
                out.push(QTok::Minus);
                i += 1;
            }
            b'"' => {
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += 1;
                }
                let phrase = q[start..i].to_string();
                if i < bytes.len() {
                    i += 1;
                }
                out.push(QTok::Phrase(None, phrase));
            }
            _ => {
                let start = i;
                while i < bytes.len()
                    && !bytes[i].is_ascii_whitespace()
                    && !matches!(bytes[i], b'(' | b')' | b'"')
                {
                    i += 1;
                }
                let word = &q[start..i];
                if word == "AND" {
                    out.push(QTok::And);
                } else if word == "OR" {
                    out.push(QTok::Or);
                } else if word == "NOT" {
                    out.push(QTok::Not);
                } else if let Some(colon) = word.find(':') {
                    let col = word[..colon].to_ascii_lowercase();
                    let rest = &word[colon + 1..];
                    if rest.is_empty() && bytes.get(i) == Some(&b'"') {
                        i += 1;
                        let pstart = i;
                        while i < bytes.len() && bytes[i] != b'"' {
                            i += 1;
                        }
                        let phrase = q[pstart..i].to_string();
                        if i < bytes.len() {
                            i += 1;
                        }
                        out.push(QTok::Phrase(Some(col), phrase));
                    } else {
                        let (w, prefix) = match rest.strip_suffix('*') {
                            Some(p) => (p, true),
                            None => (rest, false),
                        };
                        out.push(QTok::Word(Some(col), w.to_string(), prefix));
                    }
                } else {
                    let (w, prefix) = match word.strip_suffix('*') {
                        Some(p) => (p, true),
                        None => (word, false),
                    };
                    out.push(QTok::Word(None, w.to_string(), prefix));
                }
            }
        }
    }
    out
}

fn parse_fts_query(q: &str, tok: Tokenizer) -> Option<FtsQuery> {
    let toks = lex_query(q);
    if toks.is_empty() {
        return None;
    }
    let mut pos = 0;
    parse_or(&toks, &mut pos, tok)
}

fn parse_or(toks: &[QTok], pos: &mut usize, tok: Tokenizer) -> Option<FtsQuery> {
    let mut left = parse_and(toks, pos, tok)?;
    while matches!(toks.get(*pos), Some(QTok::Or)) {
        *pos += 1;
        if let Some(right) = parse_and(toks, pos, tok) {
            left = FtsQuery::Or(Box::new(left), Box::new(right));
        }
    }
    Some(left)
}

fn parse_and(toks: &[QTok], pos: &mut usize, tok: Tokenizer) -> Option<FtsQuery> {
    let mut left = parse_not(toks, pos, tok)?;
    while *pos < toks.len() {
        match toks.get(*pos) {
            Some(QTok::RParen | QTok::Or) => break,
            Some(QTok::And) => {
                *pos += 1;
                if let Some(right) = parse_not(toks, pos, tok) {
                    left = FtsQuery::And(Box::new(left), Box::new(right));
                }
            }
            Some(QTok::Not) => {
                *pos += 1;
                if let Some(right) = parse_not(toks, pos, tok) {
                    left = FtsQuery::And(Box::new(left), Box::new(FtsQuery::Not(Box::new(right))));
                }
            }
            _ => {
                if let Some(right) = parse_not(toks, pos, tok) {
                    left = FtsQuery::And(Box::new(left), Box::new(right));
                } else {
                    break;
                }
            }
        }
    }
    Some(left)
}

fn parse_not(toks: &[QTok], pos: &mut usize, tok: Tokenizer) -> Option<FtsQuery> {
    if matches!(toks.get(*pos), Some(QTok::Not | QTok::Minus)) {
        *pos += 1;
        return parse_primary(toks, pos, tok).map(|q| FtsQuery::Not(Box::new(q)));
    }
    parse_primary(toks, pos, tok)
}

fn parse_primary(toks: &[QTok], pos: &mut usize, tok: Tokenizer) -> Option<FtsQuery> {
    match toks.get(*pos)?.clone() {
        QTok::LParen => {
            *pos += 1;
            let inner = parse_or(toks, pos, tok);
            if matches!(toks.get(*pos), Some(QTok::RParen)) {
                *pos += 1;
            }
            inner
        }
        QTok::Phrase(col, phrase) => {
            *pos += 1;
            let terms: Vec<String> = tokenize_spans(&phrase, tok)
                .into_iter()
                .map(|t| t.norm)
                .collect();
            if terms.is_empty() {
                None
            } else {
                Some(FtsQuery::Phrase { col, terms })
            }
        }
        QTok::Word(col, word, prefix) => {
            *pos += 1;
            let spans = tokenize_spans(&word, tok);
            if spans.is_empty() {
                return None;
            }
            if spans.len() == 1 {
                Some(FtsQuery::Term {
                    col,
                    norm: spans[0].norm.clone(),
                    prefix,
                })
            } else {
                let last_idx = spans.len() - 1;
                let mut acc = FtsQuery::Term {
                    col: col.clone(),
                    norm: spans[0].norm.clone(),
                    prefix: false,
                };
                for (idx, s) in spans.into_iter().enumerate().skip(1) {
                    let is_last = idx == last_idx;
                    acc = FtsQuery::And(
                        Box::new(acc),
                        Box::new(FtsQuery::Term {
                            col: col.clone(),
                            norm: s.norm,
                            prefix: prefix && is_last,
                        }),
                    );
                }
                Some(acc)
            }
        }
        _ => None,
    }
}

fn eval_query(q: &FtsQuery, col_names: &[&str], col_tokens: &[Vec<SpanToken>]) -> bool {
    match q {
        FtsQuery::Term { col, norm, prefix } => {
            for (i, toks) in col_tokens.iter().enumerate() {
                if let Some(want) = col {
                    if !col_names
                        .get(i)
                        .is_some_and(|c| c.eq_ignore_ascii_case(want))
                    {
                        continue;
                    }
                }
                if toks.iter().any(|t| {
                    if *prefix {
                        t.norm.starts_with(norm.as_str())
                    } else {
                        t.norm == *norm
                    }
                }) {
                    return true;
                }
            }
            false
        }
        FtsQuery::Phrase { col, terms } => {
            if terms.is_empty() {
                return false;
            }
            for (i, toks) in col_tokens.iter().enumerate() {
                if let Some(want) = col {
                    if !col_names
                        .get(i)
                        .is_some_and(|c| c.eq_ignore_ascii_case(want))
                    {
                        continue;
                    }
                }
                if toks
                    .windows(terms.len())
                    .any(|w| w.iter().zip(terms.iter()).all(|(a, b)| a.norm == *b))
                {
                    return true;
                }
            }
            false
        }
        FtsQuery::And(a, b) => {
            eval_query(a, col_names, col_tokens) && eval_query(b, col_names, col_tokens)
        }
        FtsQuery::Or(a, b) => {
            eval_query(a, col_names, col_tokens) || eval_query(b, col_names, col_tokens)
        }
        FtsQuery::Not(a) => !eval_query(a, col_names, col_tokens),
    }
}

fn collect_positive_terms(q: &FtsQuery, out: &mut Vec<(String, bool)>) {
    match q {
        FtsQuery::Term { norm, prefix, .. } => out.push((norm.clone(), *prefix)),
        FtsQuery::Phrase { terms, .. } => {
            for t in terms {
                out.push((t.clone(), false));
            }
        }
        FtsQuery::And(a, b) | FtsQuery::Or(a, b) => {
            collect_positive_terms(a, out);
            collect_positive_terms(b, out);
        }
        FtsQuery::Not(_) => {}
    }
}

fn value_as_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Text(t) => t.as_str().to_string(),
        other => other.to_string(),
    }
}

/// Scalar `__ferric_fts_match(tokenizer, col_names_csv, query, col0, ...)`.
pub(crate) fn eval_fts_match(args: &[Value]) -> Value {
    if args.len() < 4 {
        return Value::from_i64(0);
    }
    if matches!(args[2], Value::Null) {
        return Value::from_i64(0);
    }
    let tok = Tokenizer::from_str(&value_as_text(&args[0]));
    let col_names_raw = value_as_text(&args[1]);
    let col_names: Vec<&str> = col_names_raw.split('\x1f').collect();
    let query_str = value_as_text(&args[2]);
    let Some(parsed) = parse_fts_query(&query_str, tok) else {
        return Value::from_i64(0);
    };
    let col_tokens: Vec<Vec<SpanToken>> = args[3..]
        .iter()
        .map(|v| tokenize_spans(&value_as_text(v), tok))
        .collect();
    Value::from_i64(i64::from(eval_query(&parsed, &col_names, &col_tokens)))
}

/// Scalar `__ferric_fts_snippet(tokenizer, query, start_mark, end_mark, ellipsis, col_idx, ntokens, col0, ...)`.
pub(crate) fn eval_fts_snippet(args: &[Value]) -> Value {
    if args.len() < 8 {
        return Value::build_text(String::new());
    }
    let tok = Tokenizer::from_str(&value_as_text(&args[0]));
    let query_str = value_as_text(&args[1]);
    let start_mark = value_as_text(&args[2]);
    let end_mark = value_as_text(&args[3]);
    let ellipsis = value_as_text(&args[4]);
    let col_idx = args[5].as_int().unwrap_or(-1);
    let ntokens = args[6].as_int().unwrap_or(-15).unsigned_abs() as usize;
    let max_tokens = if ntokens == 0 { 15 } else { ntokens };
    let cols: Vec<String> = args[7..].iter().map(value_as_text).collect();

    let mut positive_terms = Vec::new();
    if let Some(parsed) = parse_fts_query(&query_str, tok) {
        collect_positive_terms(&parsed, &mut positive_terms);
    }

    let term_matches = |span: &SpanToken| -> bool {
        positive_terms.iter().any(|(norm, prefix)| {
            if *prefix {
                span.norm.starts_with(norm.as_str())
            } else {
                span.norm == *norm
            }
        })
    };

    // Choose target column: explicit `col_idx` if >= 0, otherwise first column with a match.
    let chosen_idx = if col_idx >= 0 && (col_idx as usize) < cols.len() {
        col_idx as usize
    } else {
        cols.iter()
            .enumerate()
            .find_map(|(i, text)| {
                let spans = tokenize_spans(text, tok);
                spans.iter().any(term_matches).then_some(i)
            })
            .unwrap_or(0)
    };
    let Some(text) = cols.get(chosen_idx) else {
        return Value::build_text(String::new());
    };
    let spans = tokenize_spans(text, tok);
    if spans.is_empty() {
        return Value::build_text(text.clone());
    }

    // Determine window of tokens to include.
    let (win_start, win_end) = if spans.len() <= max_tokens {
        (0, spans.len())
    } else {
        let first_match = spans.iter().position(term_matches).unwrap_or(0);
        let half = max_tokens / 2;
        let ws = first_match.saturating_sub(half);
        let we = (ws + max_tokens).min(spans.len());
        let ws = we.saturating_sub(max_tokens);
        (ws, we)
    };

    let mut out = String::new();
    if win_start > 0 {
        out.push_str(&ellipsis);
    }
    let slice_start = if win_start == 0 {
        0
    } else {
        spans[win_start].start
    };
    let slice_end = if win_end == spans.len() {
        text.len()
    } else {
        spans[win_end - 1].end
    };
    let mut cursor = slice_start;
    for sp in &spans[win_start..win_end] {
        if sp.start > cursor {
            out.push_str(&text[cursor..sp.start]);
        }
        if term_matches(sp) {
            out.push_str(&start_mark);
            out.push_str(&text[sp.start..sp.end]);
            out.push_str(&end_mark);
        } else {
            out.push_str(&text[sp.start..sp.end]);
        }
        cursor = sp.end;
    }
    if cursor < slice_end {
        out.push_str(&text[cursor..slice_end]);
    }
    if win_end < spans.len() {
        out.push_str(&ellipsis);
    }
    Value::build_text(out)
}

/// Scalar `__ferric_fts_highlight(tokenizer, query, col_idx, start_mark, end_mark, col0, ...)`.
pub(crate) fn eval_fts_highlight(args: &[Value]) -> Value {
    if args.len() < 6 {
        return Value::build_text(String::new());
    }
    let mut sn_args = Vec::with_capacity(args.len() + 2);
    sn_args.push(args[0].clone()); // tokenizer
    sn_args.push(args[1].clone()); // query
    sn_args.push(args[3].clone()); // start_mark
    sn_args.push(args[4].clone()); // end_mark
    sn_args.push(Value::build_text(String::new())); // ellipsis
    sn_args.push(args[2].clone()); // col_idx
    sn_args.push(Value::from_i64(i64::MAX / 4)); // all tokens
    sn_args.extend_from_slice(&args[5..]);
    eval_fts_snippet(&sn_args)
}

/// Scalar `__ferric_fts_bm25(tokenizer, query, col0, ...)` — negative relevance score.
pub(crate) fn eval_fts_bm25(args: &[Value]) -> Value {
    if args.len() < 3 {
        return Value::from_f64(0.0);
    }
    let tok = Tokenizer::from_str(&value_as_text(&args[0]));
    let query_str = value_as_text(&args[1]);
    let mut positive_terms = Vec::new();
    if let Some(parsed) = parse_fts_query(&query_str, tok) {
        collect_positive_terms(&parsed, &mut positive_terms);
    }
    let mut hits = 0usize;
    let mut total = 0usize;
    for v in &args[2..] {
        let spans = tokenize_spans(&value_as_text(v), tok);
        total += spans.len();
        for sp in &spans {
            if positive_terms.iter().any(|(n, p)| {
                if *p {
                    sp.norm.starts_with(n.as_str())
                } else {
                    sp.norm == *n
                }
            }) {
                hits += 1;
            }
        }
    }
    let denom = (total as f64) + 1.0;
    Value::from_f64(-((hits as f64) / denom))
}

// ============================================================================
// AST Rewriting for FTS3 / FTS4 / FTS5 / R*Tree Queries & DML
// ============================================================================

/// Rewrites statements targeting FTS3/FTS4/FTS5 or R*Tree virtual tables to
/// operate on their backing shadow B-tree tables and dialect FTS functions.
pub(crate) fn rewrite_vtab_stmt(stmt: &mut Stmt, rules: &Rules) -> tc::Result<()> {
    match stmt {
        Stmt::Insert {
            tbl_name,
            columns,
            body,
            ..
        } => {
            // Rewrite any SELECT inside INSERT body first.
            if let InsertBody::Select(sel, _) = body {
                rewrite_select(sel, rules);
            }
            let Some(meta) = changed(tbl_name, rules)? else {
                return Ok(());
            };
            tbl_name.name = Name::exact(meta.backing_table.clone());
            if columns.is_empty() {
                *columns = meta
                    .backing_cols
                    .iter()
                    .map(|c| Name::exact(c.clone()))
                    .collect();
            } else {
                for col in columns.iter_mut() {
                    let cname = col.as_str();
                    if meta.engine.is_fts()
                        && (cname.eq_ignore_ascii_case("rowid")
                            || cname.eq_ignore_ascii_case("_rowid_")
                            || cname.eq_ignore_ascii_case("oid")
                            || cname.eq_ignore_ascii_case("docid"))
                    {
                        *col = Name::exact(meta.rowid_col.clone());
                    } else if let Some(idx) = meta
                        .columns
                        .iter()
                        .position(|c| c.eq_ignore_ascii_case(cname))
                    {
                        if let Some(bc) = meta.backing_cols.get(idx) {
                            *col = Name::exact(bc.clone());
                        }
                    }
                }
            }
            // For floating-point R*Tree, cast coordinate literals/expressions to REAL
            // so integer values like `9` become `9.0`.
            if matches!(meta.engine, VTabEngine::RTree { i32_coords: false }) {
                if let InsertBody::Select(sel, _) = body {
                    if let OneSelect::Values(rows) = &mut sel.body.select {
                        for row in rows.iter_mut() {
                            for (i, expr) in row.iter_mut().enumerate() {
                                let is_id = columns.get(i).is_some_and(|c| {
                                    c.as_str().eq_ignore_ascii_case(&meta.rowid_col)
                                });
                                if !is_id {
                                    let orig = std::mem::replace(
                                        expr,
                                        Box::new(Expr::Literal(Literal::Null)),
                                    );
                                    *expr = Box::new(Expr::Cast {
                                        expr: orig,
                                        type_name: Some(Type {
                                            name: "REAL".to_string(),
                                            size: None,
                                            array_dimensions: 0,
                                        }),
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
        Stmt::Update(u) => {
            if let Some(with) = &mut u.with {
                for cte in &mut with.ctes {
                    rewrite_select(&mut cte.select, rules);
                }
            }
            if let Some(meta) = changed(&u.tbl_name, rules)? {
                let alias = u
                    .tbl_name
                    .alias
                    .as_ref()
                    .map_or_else(|| meta.name.clone(), |a| a.as_str().to_string());
                u.tbl_name.name = Name::exact(meta.backing_table.clone());
                for set in &mut u.sets {
                    for col in &mut set.col_names {
                        remap_col_name(col, &meta);
                    }
                    remap_expr_cols(&mut set.expr, &alias, &meta);
                }
                if let Some(w) = &mut u.where_clause {
                    let mut ctx = VTabScope::single(alias.clone(), meta.clone(), true);
                    rewrite_vtab_expr(w, &mut ctx, rules);
                    remap_expr_cols(w, &alias, &meta);
                }
            }
        }
        Stmt::Delete {
            with,
            tbl_name,
            where_clause,
            ..
        } => {
            if let Some(with) = with {
                for cte in &mut with.ctes {
                    rewrite_select(&mut cte.select, rules);
                }
            }
            if let Some(meta) = changed(tbl_name, rules)? {
                let alias = tbl_name
                    .alias
                    .as_ref()
                    .map_or_else(|| meta.name.clone(), |a| a.as_str().to_string());
                tbl_name.name = Name::exact(meta.backing_table.clone());
                if let Some(w) = where_clause {
                    let mut ctx = VTabScope::single(alias.clone(), meta.clone(), true);
                    rewrite_vtab_expr(w, &mut ctx, rules);
                    remap_expr_cols(w, &alias, &meta);
                }
            }
        }
        Stmt::AlterTable(alter) => {
            changed(&alter.name, rules)?;
        }
        Stmt::Select(sel) => rewrite_select(sel, rules),
        Stmt::CreateTable { body, .. } => {
            if let tc::ast::CreateTableBody::AsSelect(sel) = body {
                rewrite_select(sel, rules);
            }
        }
        Stmt::CreateView { select, .. } => rewrite_select(select, rules),
        _ => {}
    }
    Ok(())
}

fn remap_col_name(col: &mut Name, meta: &VTabMeta) {
    let cname = col.as_str();
    if meta.engine.is_fts()
        && (cname.eq_ignore_ascii_case("rowid")
            || cname.eq_ignore_ascii_case("_rowid_")
            || cname.eq_ignore_ascii_case("oid")
            || cname.eq_ignore_ascii_case("docid"))
    {
        *col = Name::exact(meta.rowid_col.clone());
    } else if let Some(idx) = meta
        .columns
        .iter()
        .position(|c| c.eq_ignore_ascii_case(cname))
    {
        if let Some(bc) = meta.backing_cols.get(idx) {
            *col = Name::exact(bc.clone());
        }
    }
}

fn remap_expr_cols(expr: &mut Expr, alias: &str, meta: &VTabMeta) {
    match expr {
        Expr::Id(n) | Expr::Name(n) => remap_col_name(n, meta),
        Expr::Qualified(t, c) if t.as_str().eq_ignore_ascii_case(alias) => {
            *t = Name::exact(meta.backing_table.clone());
            remap_col_name(c, meta);
        }
        Expr::Binary(a, _, b) => {
            remap_expr_cols(a, alias, meta);
            remap_expr_cols(b, alias, meta);
        }
        Expr::Unary(_, a)
        | Expr::NotNull(a)
        | Expr::IsNull(a)
        | Expr::Collate(a, _)
        | Expr::Cast { expr: a, .. } => remap_expr_cols(a, alias, meta),
        Expr::Parenthesized(list) | Expr::FunctionCall { args: list, .. } => {
            for e in list {
                remap_expr_cols(e, alias, meta);
            }
        }
        Expr::Between {
            lhs, start, end, ..
        } => {
            remap_expr_cols(lhs, alias, meta);
            remap_expr_cols(start, alias, meta);
            remap_expr_cols(end, alias, meta);
        }
        Expr::InList { lhs, rhs, .. } => {
            remap_expr_cols(lhs, alias, meta);
            for e in rhs {
                remap_expr_cols(e, alias, meta);
            }
        }
        Expr::Like {
            lhs, rhs, escape, ..
        } => {
            remap_expr_cols(lhs, alias, meta);
            remap_expr_cols(rhs, alias, meta);
            if let Some(e) = escape {
                remap_expr_cols(e, alias, meta);
            }
        }
        Expr::Case {
            base,
            when_then_pairs,
            else_expr,
        } => {
            if let Some(b) = base {
                remap_expr_cols(b, alias, meta);
            }
            for (w, t) in when_then_pairs {
                remap_expr_cols(w, alias, meta);
                remap_expr_cols(t, alias, meta);
            }
            if let Some(e) = else_expr {
                remap_expr_cols(e, alias, meta);
            }
        }
        _ => {}
    }
}

struct VTabBinding {
    alias: String,
    meta: VTabMeta,
    use_backing_cols: bool,
}

struct VTabScope {
    tables: Vec<VTabBinding>,
    /// Match query expressions seen in WHERE/ON for each table alias (lowercase).
    match_queries: HashMap<String, Expr>,
}

impl VTabScope {
    fn new() -> Self {
        Self {
            tables: Vec::new(),
            match_queries: HashMap::new(),
        }
    }

    fn single(alias: String, meta: VTabMeta, use_backing_cols: bool) -> Self {
        Self {
            tables: vec![VTabBinding {
                alias,
                meta,
                use_backing_cols,
            }],
            match_queries: HashMap::new(),
        }
    }

    fn find_table(&self, name: &str) -> Option<&VTabBinding> {
        self.tables
            .iter()
            .find(|b| b.alias.eq_ignore_ascii_case(name) || b.meta.name.eq_ignore_ascii_case(name))
    }

    fn find_fts_by_col(&self, col: &str) -> Option<&VTabBinding> {
        self.tables.iter().find(|b| {
            b.meta.engine.is_fts() && b.meta.columns.iter().any(|c| c.eq_ignore_ascii_case(col))
        })
    }
}

fn rewrite_select(sel: &mut Select, rules: &Rules) {
    if let Some(with) = &mut sel.with {
        for cte in &mut with.ctes {
            rewrite_select(&mut cte.select, rules);
        }
    }
    rewrite_one_select(&mut sel.body.select, rules);
    for comp in &mut sel.body.compounds {
        rewrite_one_select(&mut comp.select, rules);
    }
}

fn rewrite_one_select(one: &mut OneSelect, rules: &Rules) {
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

    // First recurse into subqueries in FROM, and collect virtual table bindings.
    let mut scope = VTabScope::new();
    let has_star = columns
        .iter()
        .any(|c| matches!(c, ResultColumn::Star | ResultColumn::TableStar(_)));

    if let Some(from) = from {
        collect_from_vtabs(from, rules, &mut scope);
    }

    // Rewrite expressions (WHERE first so MATCH query is captured for snippet()/highlight()/bm25() in SELECT list!).
    if let Some(w) = where_clause {
        rewrite_vtab_expr(w, &mut scope, rules);
    }
    if let Some(from) = from {
        for join in &mut from.joins {
            if let Some(tc::ast::JoinConstraint::On(on)) = &mut join.constraint {
                rewrite_vtab_expr(on, &mut scope, rules);
            }
        }
    }
    for col in columns.iter_mut() {
        if let ResultColumn::Expr(e, _) = col {
            rewrite_vtab_expr(e, &mut scope, rules);
        }
    }
    if let Some(gb) = group_by {
        for e in &mut gb.exprs {
            rewrite_vtab_expr(e, &mut scope, rules);
        }
        if let Some(h) = &mut gb.having {
            rewrite_vtab_expr(h, &mut scope, rules);
        }
    }

    // Finally replace FROM table references with shadow tables / subqueries.
    if !scope.tables.is_empty() {
        if let Some(from) = from {
            rewrite_from_vtabs(from, rules, has_star);
        }
    }
}

fn collect_from_vtabs(from: &mut FromClause, rules: &Rules, scope: &mut VTabScope) {
    collect_select_table(&mut from.select, rules, scope);
    for JoinedSelectTable { table, .. } in &mut from.joins {
        collect_select_table(table, rules, scope);
    }
}

fn collect_select_table(tbl: &mut SelectTable, rules: &Rules, scope: &mut VTabScope) {
    match tbl {
        SelectTable::Table(qname, alias, _) => {
            let db = qname.namespace.as_ref().map(|n| n.as_str());
            if let Some(meta) = rules.vtab_meta(db, qname.name.as_str()) {
                let alias_str = match alias {
                    Some(As::As(n) | As::Elided(n)) => n.as_str().to_string(),
                    _ => meta.name.clone(),
                };
                scope.tables.push(VTabBinding {
                    alias: alias_str,
                    meta,
                    use_backing_cols: false,
                });
            }
        }
        SelectTable::Select { select: sub, .. } => rewrite_select(sub, rules),
        SelectTable::Sub(sub_from, _) => {
            let mut inner_scope = VTabScope::new();
            collect_from_vtabs(sub_from, rules, &mut inner_scope);
            if !inner_scope.tables.is_empty() {
                rewrite_from_vtabs(sub_from, rules, false);
            }
        }
        _ => {}
    }
}

fn rewrite_from_vtabs(from: &mut FromClause, rules: &Rules, has_star: bool) {
    rewrite_select_table(&mut from.select, rules, has_star);
    for JoinedSelectTable { table, .. } in &mut from.joins {
        rewrite_select_table(table, rules, has_star);
    }
}

fn rewrite_select_table(tbl: &mut SelectTable, rules: &Rules, has_star: bool) {
    let SelectTable::Table(qname, alias, _) = tbl else {
        return;
    };
    let db = qname.namespace.as_ref().map(|n| n.as_str());
    let Some(meta) = rules.vtab_meta(db, qname.name.as_str()) else {
        return;
    };
    let alias_name = match alias {
        Some(As::As(n) | As::Elided(n)) => n.clone(),
        _ => Name::exact(meta.name.clone()),
    };
    if meta.engine.is_rtree() {
        // Backing table already has the exact R*Tree column names!
        qname.name = Name::exact(meta.backing_table.clone());
        *alias = Some(As::As(alias_name));
        return;
    }
    // For FTS3/4/5: wrap `<backing_table>` in a subquery aliasing `c0 AS a, ...`.
    let mut cols: Vec<ResultColumn> = Vec::new();
    for (vis, back) in meta.columns.iter().zip(meta.backing_cols.iter()) {
        cols.push(ResultColumn::Expr(
            Box::new(Expr::Id(Name::exact(back.clone()))),
            Some(As::As(Name::exact(vis.clone()))),
        ));
    }
    if !has_star {
        cols.push(ResultColumn::Expr(
            Box::new(Expr::Id(Name::exact(meta.rowid_col.clone()))),
            Some(As::As(Name::exact("rowid".to_string()))),
        ));
        if !meta.columns.iter().any(|c| c.eq_ignore_ascii_case("docid")) {
            cols.push(ResultColumn::Expr(
                Box::new(Expr::Id(Name::exact(meta.rowid_col.clone()))),
                Some(As::As(Name::exact("docid".to_string()))),
            ));
        }
    }
    let sub_from = FromClause {
        select: Box::new(SelectTable::Table(
            QualifiedName {
                namespace: qname.namespace.clone(),
                name: Name::exact(meta.backing_table.clone()),
                alias: None,
            },
            None,
            None,
        )),
        joins: Vec::new(),
    };
    let sub_select = Select {
        with: None,
        body: tc::ast::SelectBody {
            select: OneSelect::Select {
                distinctness: None,
                columns: cols,
                from: Some(sub_from),
                where_clause: None,
                group_by: None,
                window_clause: Vec::new(),
            },
            compounds: Vec::new(),
        },
        order_by: Vec::new(),
        limit: None,
    };
    *tbl = SelectTable::Select {
        select: sub_select,
        alias: Some(As::As(alias_name)),
        lateral: false,
    };
}

fn str_lit(s: &str) -> Box<Expr> {
    Box::new(Expr::Literal(Literal::String(format!(
        "'{}'",
        s.replace('\'', "''")
    ))))
}

fn int_lit(n: i64) -> Box<Expr> {
    if n < 0 {
        Box::new(Expr::Unary(
            UnaryOperator::Negative,
            Box::new(Expr::Literal(Literal::Numeric(
                n.unsigned_abs().to_string(),
            ))),
        ))
    } else {
        Box::new(Expr::Literal(Literal::Numeric(n.to_string())))
    }
}

fn fts_col_exprs(b: &VTabBinding) -> Vec<Box<Expr>> {
    if b.use_backing_cols {
        b.meta
            .backing_cols
            .iter()
            .map(|c| Box::new(Expr::Id(Name::exact(c.clone()))))
            .collect()
    } else {
        b.meta
            .columns
            .iter()
            .map(|c| {
                Box::new(Expr::Qualified(
                    Name::exact(b.alias.clone()),
                    Name::exact(c.clone()),
                ))
            })
            .collect()
    }
}

fn rewrite_vtab_expr(expr: &mut Expr, scope: &mut VTabScope, rules: &Rules) {
    match expr {
        Expr::Like {
            lhs,
            not,
            op: LikeOperator::Match,
            rhs,
            escape: None,
        } => {
            rewrite_vtab_expr(lhs, scope, rules);
            rewrite_vtab_expr(rhs, scope, rules);
            // Case 1: `tbl MATCH query`
            let matched_binding = match lhs.as_ref() {
                Expr::Id(n) | Expr::Name(n) => scope
                    .find_table(n.as_str())
                    .filter(|b| b.meta.engine.is_fts())
                    .map(|b| (b.alias.clone(), b.meta.clone(), b.use_backing_cols, None)),
                _ => None,
            }
            // Case 2: `col MATCH query` or `tbl.col MATCH query`
            .or_else(|| match lhs.as_ref() {
                Expr::Id(n) | Expr::Name(n) => scope.find_fts_by_col(n.as_str()).map(|b| {
                    (
                        b.alias.clone(),
                        b.meta.clone(),
                        b.use_backing_cols,
                        Some(n.as_str().to_string()),
                    )
                }),
                Expr::Qualified(t, c) => scope
                    .find_table(t.as_str())
                    .filter(|b| b.meta.engine.is_fts())
                    .map(|b| {
                        (
                            b.alias.clone(),
                            b.meta.clone(),
                            b.use_backing_cols,
                            Some(c.as_str().to_string()),
                        )
                    }),
                _ => None,
            });

            if let Some((alias, meta, use_backing, single_col)) = matched_binding {
                scope
                    .match_queries
                    .insert(alias.to_ascii_lowercase(), (**rhs).clone());
                let binding = VTabBinding {
                    alias,
                    meta: meta.clone(),
                    use_backing_cols: use_backing,
                };
                let mut args = Vec::new();
                args.push(str_lit(meta.tokenizer.as_str()));
                if let Some(sc) = single_col {
                    args.push(str_lit(&sc));
                    args.push(rhs.clone());
                    args.push(lhs.clone());
                } else {
                    args.push(str_lit(&meta.columns.join("\x1f")));
                    args.push(rhs.clone());
                    args.extend(fts_col_exprs(&binding));
                }
                let call = Expr::FunctionCall {
                    schema_expr: tc::ast::SchemaExprCall(None),
                    name: Name::exact("__ferric_fts_match".to_string()),
                    distinctness: None,
                    args,
                    order_by: Vec::new(),
                    within_group: Vec::new(),
                    filter_over: FunctionTail {
                        filter_clause: None,
                        over_clause: None,
                    },
                };
                *expr = if *not {
                    Expr::Unary(UnaryOperator::Not, Box::new(call))
                } else {
                    call
                };
            }
        }
        Expr::FunctionCall { name, args, .. } => {
            for a in args.iter_mut() {
                rewrite_vtab_expr(a, scope, rules);
            }
            let fname = name.as_str().to_ascii_lowercase();
            let first_tbl = args.first().and_then(|a| match a.as_ref() {
                Expr::Id(n) | Expr::Name(n) => scope
                    .find_table(n.as_str())
                    .filter(|b| b.meta.engine.is_fts())
                    .map(|b| (b.alias.clone(), b.meta.clone(), b.use_backing_cols)),
                _ => None,
            });
            if let Some((alias, meta, use_backing)) = first_tbl {
                let query_expr = scope
                    .match_queries
                    .get(&alias.to_ascii_lowercase())
                    .cloned()
                    .unwrap_or_else(|| Expr::Literal(Literal::String("''".to_string())));
                let binding = VTabBinding {
                    alias,
                    meta: meta.clone(),
                    use_backing_cols: use_backing,
                };
                match fname.as_str() {
                    "snippet" => {
                        let (start_m, end_m, ellipsis, col_idx, ntokens) = match meta.engine {
                            VTabEngine::Fts5 if args.len() >= 6 => (
                                args[2].clone(),
                                args[3].clone(),
                                args[4].clone(),
                                args[1].clone(),
                                args[5].clone(),
                            ),
                            _ => (
                                args.get(1).cloned().unwrap_or_else(|| str_lit("<b>")),
                                args.get(2).cloned().unwrap_or_else(|| str_lit("</b>")),
                                args.get(3)
                                    .cloned()
                                    .unwrap_or_else(|| str_lit("<b>...</b>")),
                                args.get(4).cloned().unwrap_or_else(|| int_lit(-1)),
                                args.get(5).cloned().unwrap_or_else(|| int_lit(-15)),
                            ),
                        };
                        let mut new_args = vec![
                            str_lit(meta.tokenizer.as_str()),
                            Box::new(query_expr),
                            start_m,
                            end_m,
                            ellipsis,
                            col_idx,
                            ntokens,
                        ];
                        new_args.extend(fts_col_exprs(&binding));
                        *name = Name::exact("__ferric_fts_snippet".to_string());
                        *args = new_args;
                    }
                    "highlight" if args.len() >= 4 => {
                        let mut new_args = vec![
                            str_lit(meta.tokenizer.as_str()),
                            Box::new(query_expr),
                            args[1].clone(),
                            args[2].clone(),
                            args[3].clone(),
                        ];
                        new_args.extend(fts_col_exprs(&binding));
                        *name = Name::exact("__ferric_fts_highlight".to_string());
                        *args = new_args;
                    }
                    "bm25" => {
                        let mut new_args =
                            vec![str_lit(meta.tokenizer.as_str()), Box::new(query_expr)];
                        new_args.extend(fts_col_exprs(&binding));
                        *name = Name::exact("__ferric_fts_bm25".to_string());
                        *args = new_args;
                    }
                    _ => {}
                }
            }
        }
        Expr::Binary(a, _, b) => {
            rewrite_vtab_expr(a, scope, rules);
            rewrite_vtab_expr(b, scope, rules);
        }
        Expr::Unary(_, a)
        | Expr::NotNull(a)
        | Expr::IsNull(a)
        | Expr::Collate(a, _)
        | Expr::Cast { expr: a, .. } => rewrite_vtab_expr(a, scope, rules),
        Expr::Parenthesized(list) => {
            for e in list {
                rewrite_vtab_expr(e, scope, rules);
            }
        }
        Expr::Between {
            lhs, start, end, ..
        } => {
            rewrite_vtab_expr(lhs, scope, rules);
            rewrite_vtab_expr(start, scope, rules);
            rewrite_vtab_expr(end, scope, rules);
        }
        Expr::InList { lhs, rhs, .. } => {
            rewrite_vtab_expr(lhs, scope, rules);
            for e in rhs {
                rewrite_vtab_expr(e, scope, rules);
            }
        }
        Expr::InSelect { lhs, rhs, .. } => {
            rewrite_vtab_expr(lhs, scope, rules);
            rewrite_select(rhs, rules);
        }
        Expr::Subquery(sub) | Expr::Exists(sub) => rewrite_select(sub, rules),
        Expr::Like {
            lhs, rhs, escape, ..
        } => {
            rewrite_vtab_expr(lhs, scope, rules);
            rewrite_vtab_expr(rhs, scope, rules);
            if let Some(e) = escape {
                rewrite_vtab_expr(e, scope, rules);
            }
        }
        Expr::Case {
            base,
            when_then_pairs,
            else_expr,
        } => {
            if let Some(b) = base {
                rewrite_vtab_expr(b, scope, rules);
            }
            for (w, t) in when_then_pairs {
                rewrite_vtab_expr(w, scope, rules);
                rewrite_vtab_expr(t, scope, rules);
            }
            if let Some(e) = else_expr {
                rewrite_vtab_expr(e, scope, rules);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porter_stems_common_words() {
        assert_eq!(porter_stem("running"), "run");
        assert_eq!(porter_stem("dogs"), "dog");
        assert_eq!(porter_stem("caresses"), "caress");
        assert_eq!(porter_stem("ponies"), "poni");
        assert_eq!(porter_stem("connected"), "connect");
    }

    #[test]
    fn fts_match_and_snippet_work() {
        let matched = eval_fts_match(&[
            Value::build_text("porter".to_string()),
            Value::build_text("a\x1fb".to_string()),
            Value::build_text("run".to_string()),
            Value::build_text("running dogs".to_string()),
            Value::build_text("x".to_string()),
        ]);
        assert_eq!(matched.as_int(), Some(1));

        let snip = eval_fts_snippet(&[
            Value::build_text("porter".to_string()),
            Value::build_text("run".to_string()),
            Value::build_text("<b>".to_string()),
            Value::build_text("</b>".to_string()),
            Value::build_text("<b>...</b>".to_string()),
            Value::from_i64(-1),
            Value::from_i64(-15),
            Value::build_text("running dogs".to_string()),
            Value::build_text("x".to_string()),
        ]);
        assert_eq!(value_as_text(&snip), "<b>running</b> dogs");
    }

    #[test]
    fn fts_boolean_phrase_and_prefix_queries() {
        let run = |q: &str, text: &str| {
            eval_fts_match(&[
                Value::build_text("unicode61".to_string()),
                Value::build_text("a".to_string()),
                Value::build_text(q.to_string()),
                Value::build_text(text.to_string()),
            ])
            .as_int()
        };
        assert_eq!(run("hello world", "hello brave world"), Some(1));
        assert_eq!(run("\"hello world\"", "hello brave world"), Some(0));
        assert_eq!(run("\"hello world\"", "say hello world!"), Some(1));
        assert_eq!(run("hel*", "hello world"), Some(1));
        assert_eq!(run("hello NOT world", "hello world"), Some(0));
        assert_eq!(run("hello OR missing", "hello world"), Some(1));
    }

    #[test]
    fn parses_create_vtab_sql() {
        let (db, name, module, args) =
            parse_create_vtab_sql("create virtual table g using fts4(a, b, tokenize=porter)")
                .expect("parsed");
        assert_eq!(db, None);
        assert_eq!(name, "g");
        assert_eq!(module, "fts4");
        assert_eq!(args, vec!["a", "b", "tokenize=porter"]);
        let meta = VTabMeta::from_spec(&name, &module, &args, None).expect("meta");
        assert_eq!(meta.tokenizer, Tokenizer::Porter);
        assert_eq!(meta.columns, vec!["a", "b"]);
        assert_eq!(meta.backing_table, "g_content");
    }
}
