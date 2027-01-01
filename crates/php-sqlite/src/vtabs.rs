// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Persistent full-text search (`fts3`, `fts4`, `fts5`) and spatial index
//! (`rtree`, `rtree_i32`) virtual table support backed by SQLite shadow tables.

use crate::compat::{quoted, tokens};
use crate::dialect::Rules;
use crate::fts::definition::{Content, Definition};
use crate::fts::tokenize::Tokenizer;
use crate::fts::unquoted;
use std::collections::HashMap;
use std::rc::Rc;
use turso_core as tc;
use turso_core::ast::{
    As, Expr, FromClause, FunctionTail, InsertBody, JoinConstraint, JoinOperator, JoinType,
    JoinedSelectTable, LikeOperator, Literal, Name, OneSelect, QualifiedName, ResultColumn, Select,
    SelectTable, Stmt, TriggerCmd, UnaryOperator,
};
use turso_core::Value;

/// Supported virtual table module kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VTabEngine {
    Fts3,
    Fts4,
    Fts5,
}

impl VTabEngine {
    pub fn from_module(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "fts3" => Some(Self::Fts3),
            "fts4" => Some(Self::Fts4),
            "fts5" => Some(Self::Fts5),
            _ => None,
        }
    }

    pub fn is_fts(self) -> bool {
        matches!(self, Self::Fts3 | Self::Fts4 | Self::Fts5)
    }
}

thread_local! {
    /// The tokenizer of the last search, by what [`VTabMeta::tokenizer`] says.
    static LAST: std::cell::RefCell<Option<(String, Rc<Tokenizer>)>> =
        const { std::cell::RefCell::new(None) };
}

/// The tokenizer that [`VTabMeta::tokenizer`] names. An unknown one is the usual one.
fn tokenizer_of(given: &Value) -> Rc<Tokenizer> {
    let text = value_as_text(given);
    LAST.with_borrow_mut(|last| {
        if let Some((_, known)) = last.as_ref().filter(|(of, _)| *of == text) {
            return Rc::clone(known);
        }
        let mut args = text.split('\x1f').map(str::to_string);
        let is_fts5 = args.next().as_deref() == Some("5");
        let args: Vec<String> = args.collect();
        let read = |args: &[String]| {
            if is_fts5 {
                Tokenizer::of_fts5(args)
            } else {
                Tokenizer::of_fts3(args)
            }
        };
        let found = read(&args).or_else(|| read(&[]));
        let found = Rc::new(found.unwrap_or(Tokenizer::OldPorter));
        *last = Some((text, Rc::clone(&found)));
        found
    })
}

/// Metadata describing an FTS3/4/5 or R*Tree virtual table and its backing
/// B-tree shadow table.
#[derive(Clone, Debug)]
pub(crate) struct VTabMeta {
    pub name: String,
    pub engine: VTabEngine,
    /// Its tokenizer: 5 for one of FTS5 or 3, its name and its options, with `\x1f` between them.
    pub tokenizer: String,
    /// Visible column names in declaration order.
    pub columns: Vec<String>,
    /// Backing B-tree shadow table name (`<name>_content` or `<name>_rowid`).
    pub backing_table: String,
    /// Backing rowid column (`docid` for FTS3/4, `id` for FTS5, `columns[0]` for R*Tree).
    pub rowid_col: String,
    /// Backing column names corresponding 1-to-1 with `columns`.
    pub backing_cols: Vec<String>,
    /// Which of them no search looks at: `UNINDEXED` and `notindexed=`.
    pub unindexed: Vec<bool>,
    /// Whether the rows are in a table of the application, the `backing_table`, or nowhere.
    pub foreign_content: bool,
}

impl VTabMeta {
    /// What is known of the table from the arguments of its module. (Builds before this one made
    /// tables of arguments that `SQLite` refuses: of those the names count.)
    pub fn from_spec(
        table_name: &str,
        engine: VTabEngine,
        args: &[String],
        existing_backing_cols: Option<Vec<String>>,
    ) -> Self {
        let made = Definition::read(engine, table_name, args).unwrap_or_else(|_| {
            let mut made = Definition::default();
            for arg in args.iter().filter(|arg| !arg.contains('=')) {
                let name = first_ident(arg.trim()).unwrap_or_default();
                let is_there = |c: &String| c.eq_ignore_ascii_case(&name);
                if !name.is_empty() && !made.columns.iter().any(is_there) {
                    made.columns.push(name);
                }
            }
            if made.columns.is_empty() {
                made.columns.push("content".to_string());
            }
            made
        });
        let mut tokenizer = match engine {
            VTabEngine::Fts5 => "5".to_string(),
            VTabEngine::Fts3 | VTabEngine::Fts4 => "3".to_string(),
        };
        for word in &made.tokenizer {
            tokenizer.push('\x1f');
            tokenizer.push_str(word);
        }
        let columns = made.columns;
        let unindexed = (0..columns.len()).map(|i| made.is_indexed.get(i) == Some(&false));
        let unindexed = unindexed.collect();
        let backing_table = format!("{table_name}_content");
        let default_rowid = match engine {
            VTabEngine::Fts5 => "id".to_string(),
            _ => "docid".to_string(),
        };
        // The names that `SQLite` gives them.
        let names = columns.iter().enumerate().map(|(i, name)| match engine {
            VTabEngine::Fts5 => format!("c{i}"),
            VTabEngine::Fts3 | VTabEngine::Fts4 => format!("c{i}{name}"),
        });
        let existing = existing_backing_cols.filter(|all| all.len() > columns.len());
        let (rowid_col, backing_cols) = match existing {
            Some(all) => (all[0].clone(), all[1..=columns.len()].to_vec()),
            None => (default_rowid, names.collect()),
        };
        Self {
            unindexed,
            name: table_name.to_string(),
            engine,
            tokenizer,
            columns,
            backing_table,
            rowid_col,
            backing_cols,
            foreign_content: false,
        }
    }

    /// The table with an index of `SQLite` whose definition is `made` has its texts where that says.
    /// `columns_of` has the columns of a table or view.
    pub fn find_texts(
        &mut self,
        made: &Definition,
        columns_of: impl Fn(&str) -> Option<Vec<String>>,
    ) {
        self.foreign_content = made.content != Content::Own;
        let Content::Table(table) = &made.content else {
            return;
        };
        if self.columns.is_empty() {
            let mut made = made.clone();
            made.take_columns(columns_of(table).unwrap_or_default());
            self.unindexed = made.is_indexed.iter().map(|is| !is).collect();
            self.columns = made.columns;
        }
        self.backing_table.clone_from(table);
        self.backing_cols.clone_from(&self.columns);
        let rowid = made.content_rowid.clone();
        self.rowid_col = rowid.unwrap_or_else(|| "rowid".to_string());
    }

    /// The columns that `SELECT *` leaves out.
    pub fn hidden_columns(&self) -> Vec<String> {
        let more: &[&str] = match self.engine {
            VTabEngine::Fts5 => &["rank"],
            VTabEngine::Fts3 | VTabEngine::Fts4 => &["docid", "__langid"],
        };
        let more = more.iter().map(|name| (*name).to_string());
        std::iter::once(self.name.clone()).chain(more).collect()
    }

    /// The statement that makes the table of the rows.
    pub fn create_backing_sql(&self, prefix: &str) -> String {
        let tbl = quoted(&self.backing_table);
        match self.engine {
            VTabEngine::Fts3 | VTabEngine::Fts4 | VTabEngine::Fts5 => {
                let mut cols = vec![format!("{} INTEGER PRIMARY KEY", quoted(&self.rowid_col))];
                for bc in &self.backing_cols {
                    cols.push(quoted(bc));
                }
                format!("CREATE TABLE {prefix}{tbl}({})", cols.join(", "))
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
        };
        if self.foreign_content {
            names.retain(|name| *name != format!("{base}_content"));
        }
        names
    }
}

/// Why a table with an index isn't changed: it is one that we can't write (`why`),
/// and a write to the table alone would damage it.
pub(crate) fn only_read(meta: &VTabMeta, why: &str) -> String {
    let name = &meta.name;
    format!("table {name}: it can't be changed, as {why}, and a write here would damage its full-text index; a new table filled with INSERT INTO ... SELECT can be written to")
}

/// The virtual table a statement changes, if it is one of these.
fn changed(table: &QualifiedName, rules: &Rules) -> tc::Result<Option<VTabMeta>> {
    let db = table.namespace.as_ref().map(|n| n.as_str());
    let name = table.name.as_str();
    if is_behind(db, name, rules) {
        let message = format!("table {name} may not be modified");
        return Err(tc::LimboError::ParseError(message));
    }
    if is_temp_schema(db, name) {
        return Err(refused_schema("modified"));
    }
    let meta = rules.vtab_meta(db, name);
    match &meta {
        Some(known) if rules.has_index_of_sqlite(db, name) => {
            match rules.why_only_read(db, known) {
                Some(why) => Err(tc::LimboError::ParseError(only_read(known, &why))),
                None => Ok(meta),
            }
        }
        _ => Ok(meta),
    }
}

/// Whether the table is one behind a virtual table (`isShadowTableName()`), and the statement is of
/// the application, which has asked for such tables to be left alone.
fn is_behind(db: Option<&str>, name: &str, rules: &Rules) -> bool {
    let is_guarded = rules.defensive.get() && !rules.copying.get();
    let Some((table, of)) = name.rsplit_once('_').filter(|_| is_guarded) else {
        return false;
    };
    let Some(conn) = rules.connection().filter(|conn| !conn.is_nested_stmt()) else {
        return false;
    };
    let is = |name: &&str| name.eq_ignore_ascii_case(of);
    if let Some(meta) = rules.vtab_meta(db, table) {
        let all: &[&str] = match meta.engine {
            VTabEngine::Fts5 => &["config", "content", "data", "docsize", "idx"],
            VTabEngine::Fts3 | VTabEngine::Fts4 => {
                &["content", "docsize", "segdir", "segments", "stat"]
            }
        };
        return all.iter().any(is);
    }
    ["node", "parent", "rowid"].iter().any(|name| is(name))
        && crate::rtree::named(&conn, db, table).is_some()
}

/// Refuses what would change a table behind a virtual one, or take its name.
/// (`sqlite3ReadOnlyShadowTables()`)
fn check_behind(stmt: &Stmt, rules: &Rules) -> tc::Result<()> {
    let of = |name: &'_ QualifiedName| {
        let db = name.namespace.as_ref().map(|n| n.as_str().to_string());
        (db, name.name.as_str().to_string())
    };
    let ((db, name), what) = match stmt {
        Stmt::AlterTable(alter) => (of(&alter.name), "altered"),
        Stmt::DropTable { tbl_name, .. } => (of(tbl_name), "dropped"),
        Stmt::CreateTrigger { tbl_name, .. } => (of(tbl_name), "trigger"),
        Stmt::CreateTable { tbl_name, .. } => (of(tbl_name), ""),
        Stmt::CreateVirtualTable(made) => (of(&made.tbl_name), ""),
        Stmt::CreateView { view_name, .. } => (of(view_name), ""),
        Stmt::CreateIndex { idx_name, .. } => (of(idx_name), ""),
        _ => return Ok(()),
    };
    // (A new name is compared with the tables of all databases.)
    let db = db.as_deref().filter(|_| !what.is_empty());
    if !is_behind(db, &name, rules) {
        return Ok(());
    }
    Err(tc::LimboError::ParseError(match what {
        "" => format!("object name reserved for internal use: {name}"),
        "trigger" => "cannot create triggers on shadow tables".to_string(),
        _ => format!("table {name} may not be {what}"),
    }))
}

/// Whether `db.name` is the schema of the temporary database, which the engine
/// would take for a table of its rows and write to.
fn is_temp_schema(db: Option<&str>, name: &str) -> bool {
    let is = |names: [&str; 2]| names.iter().any(|n| name.eq_ignore_ascii_case(n));
    let temp = db.is_some_and(|d| d.eq_ignore_ascii_case("temp"));
    (temp || db.is_none()) && is(["sqlite_temp_master", "sqlite_temp_schema"])
        || temp && is(["sqlite_master", "sqlite_schema"])
}

/// `tabIsReadOnly()`'s and its like's error of [`is_temp_schema`].
fn refused_schema(what: &str) -> tc::LimboError {
    tc::LimboError::ParseError(format!("table sqlite_temp_master may not be {what}"))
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

// ============================================================================
// Tokenization
// ============================================================================

/// A token extracted from text, with its byte span in the original string and
/// normalized (lowercased, optionally stemmed) form.
#[derive(Debug, Clone)]
struct SpanToken {
    start: usize,
    end: usize,
    norm: String,
}

fn tokenize_spans(text: &str, tok: &Tokenizer) -> Vec<SpanToken> {
    let mut out = Vec::new();
    tok.words(text.as_bytes(), &mut |word, start, end| {
        out.push(SpanToken {
            start,
            end,
            norm: String::from_utf8_lossy(word).into_owned(),
        });
    });
    out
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

fn parse_fts_query(q: &str, tok: &Tokenizer) -> Option<FtsQuery> {
    let toks = lex_query(q);
    if toks.is_empty() {
        return None;
    }
    let mut pos = 0;
    parse_or(&toks, &mut pos, tok)
}

fn parse_or(toks: &[QTok], pos: &mut usize, tok: &Tokenizer) -> Option<FtsQuery> {
    let mut left = parse_and(toks, pos, tok)?;
    while matches!(toks.get(*pos), Some(QTok::Or)) {
        *pos += 1;
        if let Some(right) = parse_and(toks, pos, tok) {
            left = FtsQuery::Or(Box::new(left), Box::new(right));
        }
    }
    Some(left)
}

fn parse_and(toks: &[QTok], pos: &mut usize, tok: &Tokenizer) -> Option<FtsQuery> {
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

fn parse_not(toks: &[QTok], pos: &mut usize, tok: &Tokenizer) -> Option<FtsQuery> {
    if matches!(toks.get(*pos), Some(QTok::Not | QTok::Minus)) {
        *pos += 1;
        return parse_primary(toks, pos, tok).map(|q| FtsQuery::Not(Box::new(q)));
    }
    parse_primary(toks, pos, tok)
}

fn parse_primary(toks: &[QTok], pos: &mut usize, tok: &Tokenizer) -> Option<FtsQuery> {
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
    let tok = &*tokenizer_of(&args[0]);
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
    let tok = &*tokenizer_of(&args[0]);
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
    let tok = &*tokenizer_of(&args[0]);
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
// AST Rewriting for FTS3 / FTS4 / FTS5 Queries & DML
// ============================================================================

/// The function in place of one of FTS5's with another number of arguments than
/// it takes: fails when it is called.
pub(crate) const WRONG_ARGS: &str = "__ferric_fts_wrong_args";

/// Rewrites statements targeting FTS3/FTS4/FTS5 virtual tables to
/// operate on their backing shadow B-tree tables and dialect FTS functions.
pub(crate) fn rewrite_vtab_stmt(stmt: &mut Stmt, rules: &Rules) -> tc::Result<()> {
    rules.fills.take();
    check_behind(stmt, rules)?;
    match stmt {
        Stmt::Insert {
            tbl_name,
            columns,
            body,
            returning,
            ..
        } => {
            // Rewrite any SELECT inside INSERT body first.
            if let InsertBody::Select(sel, _) = body {
                rewrite_select(sel, rules);
            }
            let Some(meta) = changed(tbl_name, rules)? else {
                return Ok(());
            };
            check_columns(&meta, columns)?;
            if matches!(body, InsertBody::Select(_, Some(_))) {
                let message = format!("UPSERT not implemented for virtual table \"{}\"", meta.name);
                return Err(tc::LimboError::ParseError(message));
            }
            if columns.is_empty() {
                let all = (meta.name.clone(), meta.columns.len());
                rules.fills.replace(Some(all));
            }
            if meta.foreign_content || crate::fts::is_command(&meta, columns) {
                no_returning("INSERT", returning)?;
                let prefix = prefix_of(&meta, tbl_name, rules);
                *stmt = index_only(&meta, &prefix, Some(rules), Change::Insert(columns, body))?;
                return Ok(());
            }
            tbl_name.name = Name::exact(meta.backing_table.clone());
            name_columns(&meta, columns);
            *returning = returned(std::mem::take(returning), &meta)?;
        }
        Stmt::Update(u) => {
            if let Some(with) = &mut u.with {
                for cte in &mut with.ctes {
                    rewrite_select(&mut cte.select, rules);
                }
            }
            if let Some(meta) = changed(&u.tbl_name, rules)? {
                no_returning("UPDATE", &u.returning)?;
                let alias = u
                    .tbl_name
                    .alias
                    .as_ref()
                    .map_or_else(|| meta.name.clone(), |a| a.as_str().to_string());
                u.tbl_name.name = Name::exact(meta.backing_table.clone());
                for set in &mut u.sets {
                    keep_rowid(set, &meta);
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
                if meta.foreign_content {
                    let prefix = prefix_of(&meta, &u.tbl_name, rules);
                    if u.from.is_some() {
                        let message = "SQL logic error".to_string();
                        return Err(tc::LimboError::SqlError(message));
                    }
                    let change = Change::Update(&u.sets, u.where_clause.take());
                    let mut made = index_only(&meta, &prefix, Some(rules), change)?;
                    give_with(&mut made, u.with.take());
                    *stmt = made;
                }
            }
        }
        Stmt::Delete {
            with,
            tbl_name,
            where_clause,
            returning,
            ..
        } => {
            if let Some(with) = with {
                for cte in &mut with.ctes {
                    rewrite_select(&mut cte.select, rules);
                }
            }
            if let Some(meta) = changed(tbl_name, rules)? {
                no_returning("DELETE", returning)?;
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
                if meta.foreign_content {
                    let prefix = prefix_of(&meta, tbl_name, rules);
                    let change = Change::Delete(where_clause.take());
                    let mut made = index_only(&meta, &prefix, Some(rules), change)?;
                    give_with(&mut made, with.take());
                    *stmt = made;
                }
            }
        }
        Stmt::AlterTable(alter) => {
            let db = alter.name.namespace.as_ref().map(|n| n.as_str());
            if is_temp_schema(db, alter.name.name.as_str()) {
                return Err(refused_schema("altered"));
            }
            changed(&alter.name, rules)?;
        }
        Stmt::CreateIndex {
            idx_name, tbl_name, ..
        } => {
            let db = idx_name.namespace.as_ref().map(|n| n.as_str());
            if is_temp_schema(db, tbl_name.as_str()) {
                return Err(refused_schema("indexed"));
            }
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

fn no_returning(what: &str, clause: &[ResultColumn]) -> tc::Result<()> {
    if clause.is_empty() {
        return Ok(());
    }
    let message = format!("{what} RETURNING is not available on virtual tables");
    Err(tc::LimboError::ParseError(message))
}

/// The RETURNING clause of an INSERT. `SQLite` computes it before the table has the row, so its
/// rowid is -1.
fn returned(clause: Vec<ResultColumn>, meta: &VTabMeta) -> tc::Result<Vec<ResultColumn>> {
    let name = |name: String| Some(As::As(Name::exact(name)));
    let mut out = Vec::new();
    for column in clause {
        let ResultColumn::Expr(mut e, alias) = column else {
            for (column, behind) in meta.columns.iter().zip(&meta.backing_cols) {
                let value = Box::new(Expr::Id(Name::exact(behind.clone())));
                out.push(ResultColumn::Expr(value, name(column.clone())));
            }
            continue;
        };
        let alias = alias.or_else(|| {
            name(match &*e {
                Expr::Id(n) | Expr::Qualified(_, n) => n.as_str().to_string(),
                e => e.to_string(),
            })
        });
        tc::walk_expr_mut(&mut e, &mut |e: &mut Expr| {
            let (Expr::Id(n) | Expr::Name(n) | Expr::Qualified(_, n)) = &*e else {
                return Ok(tc::WalkControl::Continue);
            };
            let is = |other: &str| other.eq_ignore_ascii_case(n.as_str());
            let at = meta.columns.iter().position(|c| is(c));
            if let Some(behind) = at.and_then(|at| meta.backing_cols.get(at)) {
                *e = Expr::Id(Name::exact(behind.clone()));
            } else if ["rowid", "_rowid_", "oid"].iter().any(|n| is(n)) {
                *e = *int_lit(-1);
            }
            Ok(tc::WalkControl::SkipChildren)
        })?;
        out.push(ResultColumn::Expr(e, alias));
    }
    Ok(out)
}

/// An UPDATE of FTS3 and FTS4 that gives a row another `rowid` leaves it: only `docid` counts
/// (`sqlite3Fts3UpdateMethod()`).
fn keep_rowid(set: &mut tc::ast::Set, meta: &VTabMeta) {
    let is_rowid = |name: &Name| {
        let names = ["rowid", "_rowid_", "oid"];
        names.iter().any(|n| n.eq_ignore_ascii_case(name.as_str()))
    };
    if meta.engine != VTabEngine::Fts5 && matches!(&set.col_names[..], [name] if is_rowid(name)) {
        *set.expr = Expr::Id(Name::exact("docid".to_string()));
    }
}

/// Gives the columns of an INSERT the names that they have in the table behind.
fn name_columns(meta: &VTabMeta, columns: &mut Vec<Name>) {
    if columns.is_empty() {
        let all = meta.backing_cols.iter();
        columns.extend(all.map(|c| Name::exact(c.clone())));
    } else {
        columns.iter_mut().for_each(|c| remap_col_name(c, meta));
    }
}

/// A statement of a trigger that writes to the full-text table `meta`, as one on the table behind.
pub(crate) fn trigger_command(stmt: &mut TriggerCmd, meta: &VTabMeta) -> tc::Result<()> {
    let rules = crate::dialect::current();
    let table = |name: &mut Name| *name = Name::exact(meta.backing_table.clone());
    let condition = |w: &mut Expr| {
        if let Some(rules) = &rules {
            let mut scope = VTabScope::single(meta.name.clone(), meta.clone(), true);
            rewrite_vtab_expr(w, &mut scope, rules);
        }
        remap_expr_cols(w, &meta.name, meta);
    };
    match stmt {
        TriggerCmd::Insert {
            tbl_name,
            col_names,
            select,
            ..
        } => {
            if meta.foreign_content || crate::fts::is_command(meta, col_names) {
                let mut body = InsertBody::Select(select.clone(), None);
                let change = Change::Insert(col_names, &mut body);
                *stmt = in_trigger(index_only(meta, "", None, change)?)?;
                return Ok(());
            }
            table(tbl_name);
            name_columns(meta, col_names);
        }
        TriggerCmd::Update {
            tbl_name,
            sets,
            where_clause,
            ..
        } => {
            table(tbl_name);
            for set in sets.iter_mut() {
                keep_rowid(set, meta);
                for col in &mut set.col_names {
                    remap_col_name(col, meta);
                }
                remap_expr_cols(&mut set.expr, &meta.name, meta);
            }
            where_clause.iter_mut().for_each(|w| condition(w));
            if meta.foreign_content {
                let change = Change::Update(sets, where_clause.take());
                *stmt = in_trigger(index_only(meta, "", None, change)?)?;
            }
        }
        TriggerCmd::Delete {
            tbl_name,
            where_clause,
        } => {
            table(tbl_name);
            where_clause.iter_mut().for_each(|w| condition(w));
            if meta.foreign_content {
                let change = Change::Delete(where_clause.take());
                *stmt = in_trigger(index_only(meta, "", None, change)?)?;
            }
        }
        TriggerCmd::Select(_) => {}
    }
    Ok(())
}

/// The names of an INSERT are those of its columns.
fn check_columns(meta: &VTabMeta, columns: &[Name]) -> tc::Result<()> {
    let hidden: &[&str] = match meta.engine {
        VTabEngine::Fts5 => &["rank"],
        VTabEngine::Fts3 | VTabEngine::Fts4 => &["docid", "__langid"],
    };
    let is_known = |name: &&Name| {
        let is = |other: &str| other.eq_ignore_ascii_case(name.as_str());
        is(&meta.name)
            || meta.columns.iter().any(|c| is(c))
            || ["rowid", "_rowid_", "oid"].into_iter().any(is)
            || hidden.iter().any(|h| is(h))
    };
    match columns.iter().find(|name| !is_known(name)) {
        Some(unknown) => Err(tc::LimboError::ParseError(format!(
            "table {} has no column named {}",
            meta.name,
            unknown.as_str()
        ))),
        None => Ok(()),
    }
}

/// The database of a table and a dot. (Another database can have a table with the name of the one
/// that has the texts.)
fn prefix_of(meta: &VTabMeta, table: &QualifiedName, rules: &Rules) -> String {
    let db = table.namespace.as_ref().map(|n| n.as_str().to_string());
    let db = db.or_else(|| rules.database_of(&meta.name));
    db.map_or(String::new(), |db| format!("{}.", quoted(&db)))
}

fn give_with(stmt: &mut Stmt, with: Option<tc::ast::With>) {
    if let Stmt::Insert {
        body: InsertBody::Select(select, _),
        ..
    } = stmt
    {
        select.with = with;
    }
}

/// A statement of [`index_only`] in a trigger.
fn in_trigger(stmt: Stmt) -> tc::Result<TriggerCmd> {
    match stmt {
        Stmt::Insert {
            tbl_name,
            columns,
            body: InsertBody::Select(select, _),
            ..
        } => Ok(TriggerCmd::Insert {
            or_conflict: None,
            tbl_name: tbl_name.name,
            col_names: columns,
            select,
            upsert: None,
            returning: Vec::new(),
        }),
        _ => Err(tc::LimboError::SqlError("SQL logic error".to_string())),
    }
}

/// What a statement does with the rows of a table.
enum Change<'a> {
    Insert(&'a [Name], &'a mut InsertBody),
    Update(&'a [tc::ast::Set], Option<Box<Expr>>),
    Delete(Option<Box<Expr>>),
}

/// A statement that changes the index and no row: one on a table with `content=`, or
/// `INSERT INTO v(v, rank) VALUES('merge', 8)`. A function gets each row and says no, so nothing is
/// added to a table that is there for every index. It has the `rules` of its connection if it isn't
/// in a trigger.
fn index_only(
    meta: &VTabMeta,
    prefix: &str,
    rules: Option<&Rules>,
    change: Change,
) -> tc::Result<Stmt> {
    let (table, id) = match meta.engine {
        VTabEngine::Fts5 => ("data", "id"),
        VTabEngine::Fts3 | VTabEngine::Fts4 => ("segments", "blockid"),
    };
    let into = quoted(&format!("{}_{table}", meta.name));
    let into = format!("INSERT INTO {prefix}{into}({id}) SELECT NULL FROM");
    // (For one in a trigger the number of the database comes when that is compiled.)
    let db = prefix.strip_suffix('.').map(|db| unquoted(db));
    let db = rules.and_then(|rules| rules.database_id_of(db.as_deref(), &meta.name));
    let mut trigger = crate::fts::trigger_of(&meta.name);
    if let Some(db) = db {
        trigger = crate::fts::trigger_in(&trigger, db);
    }
    let trigger = trigger.replace('\'', "''");
    let first = format!("'{trigger}',{}", i32::from(rules.is_some()));
    let backing = quoted(&meta.backing_table);
    let old = |name: &String| format!(",{backing}.{}", quoted(name));
    let old: String = (std::iter::once(&meta.rowid_col).chain(&meta.backing_cols))
        .map(old)
        .collect();
    let row = crate::fts::ROW;
    let (mut made, condition) = match change {
        Change::Insert(columns, body) => return inserted(meta, &into, &first, columns, body),
        Change::Delete(condition) => {
            let sql = format!("{into} {prefix}{backing} WHERE {row}({first},1{old})");
            (crate::rtree_sql::template(&sql, None)?, condition)
        }
        Change::Update(sets, condition) => {
            let sql = format!("{into} {prefix}{backing} WHERE {row}({first},2{old}{old})");
            let mut made = crate::rtree_sql::template(&sql, None)?;
            let args = condition_of(&mut made).and_then(|w| match &mut **w {
                Expr::FunctionCall { args, .. } => Some(args),
                _ => None,
            });
            if let Some(args) = args {
                // After the three numbers are the old row and the new one.
                let new = 3 + 1 + meta.backing_cols.len();
                set_values(meta, sets, &mut args[new..])?;
            }
            (made, condition)
        }
    };
    if let (Some(own), Some(condition)) = (condition_of(&mut made), condition) {
        let call = std::mem::replace(own, int_lit(0));
        let condition = Box::new(Expr::Parenthesized(vec![condition]));
        *own = Box::new(Expr::Binary(condition, tc::ast::Operator::And, call));
    }
    Ok(made)
}

/// The condition of the query of a statement of [`index_only`].
fn condition_of(stmt: &mut Stmt) -> Option<&mut Box<Expr>> {
    let Stmt::Insert {
        body: InsertBody::Select(select, _),
        ..
    } = stmt
    else {
        return None;
    };
    match &mut select.body.select {
        OneSelect::Select { where_clause, .. } => where_clause.as_mut(),
        OneSelect::Values(_) => None,
    }
}

/// Puts what an UPDATE sets in place of the old values of a row.
fn set_values(meta: &VTabMeta, sets: &[tc::ast::Set], row: &mut [Box<Expr>]) -> tc::Result<()> {
    for set in sets {
        let values = match &*set.expr {
            Expr::Parenthesized(list) if set.col_names.len() > 1 => list.clone(),
            _ => vec![set.expr.clone()],
        };
        if values.len() != set.col_names.len() {
            return Err(tc::LimboError::ParseError(format!(
                "{} columns assigned {} values",
                set.col_names.len(),
                values.len()
            )));
        }
        for (name, value) in set.col_names.iter().zip(values) {
            let name = name.as_str();
            let of = (std::iter::once(&meta.rowid_col).chain(&meta.backing_cols))
                .position(|column| column.eq_ignore_ascii_case(name));
            let Some(cell) = of.and_then(|at| row.get_mut(at)) else {
                let message = format!("no such column: {name}");
                return Err(tc::LimboError::ParseError(message));
            };
            *cell = value;
        }
    }
    Ok(())
}

/// The INSERT of [`index_only`].
fn inserted(
    meta: &VTabMeta,
    into: &str,
    first: &str,
    columns: &[Name],
    body: &mut InsertBody,
) -> tc::Result<Stmt> {
    use tc::ast::check::ColumnCount;
    let count = if columns.is_empty() {
        meta.columns.len()
    } else {
        columns.len()
    };
    let source = match body {
        InsertBody::Select(source, _) => {
            if let ColumnCount::Fixed(given) = source.body.select.column_count() {
                if given != count {
                    return Err(tc::LimboError::ParseError(if columns.is_empty() {
                        let name = &meta.name;
                        format!("table {name} has {count} columns but {given} values were supplied")
                    } else {
                        format!("{given} values for {count} columns")
                    }));
                }
            }
            source.clone()
        }
        InsertBody::DefaultValues => {
            let nulls = vec!["NULL"; count].join(",");
            let values = crate::rtree_sql::template(&format!("VALUES({nulls})"), None)?;
            let Stmt::Select(values) = values else {
                return Err(tc::LimboError::SqlError("SQL logic error".to_string()));
            };
            values
        }
    };
    let of = |names: &[&str]| {
        let is = |c: &Name| {
            names
                .iter()
                .any(|name| c.as_str().eq_ignore_ascii_case(name))
        };
        let at = columns.iter().rposition(is);
        at.map_or("NULL".to_string(), |at| format!("c{at}"))
    };
    let mut row = of(&["rowid", "_rowid_", "oid", "docid"]);
    for (i, column) in meta.columns.iter().enumerate() {
        row.push(',');
        row.push_str(&if columns.is_empty() {
            format!("c{i}")
        } else {
            of(&[column])
        });
    }
    let call = if crate::fts::is_command(meta, columns) {
        let (command, value) = (of(&[&meta.name]), of(&["rank"]));
        format!("{}({first},{command},{value},{row})", crate::fts::COMMAND)
    } else {
        format!("{}({first},0,{row})", crate::fts::ROW)
    };
    let rows = crate::rtree_sql::rows_of(count);
    crate::rtree_sql::template(&format!("{into} ({rows}) WHERE {call}"), Some(source))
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
    if let Some(from) = from {
        collect_from_vtabs(from, rules, &mut scope);
        if !scope.tables.is_empty() {
            expand_stars(columns, from, &scope);
        }
    }
    let has_star = columns.iter().any(|c| match c {
        ResultColumn::Star => true,
        ResultColumn::TableStar(name) => {
            let mut all = scope.tables.iter();
            all.any(|b| b.alias.eq_ignore_ascii_case(name.as_str()))
        }
        ResultColumn::Expr(..) => false,
    });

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

/// Writes the columns of full-text tables in place of `*`, which has no `rowid`. Nothing is done
/// where a table has no name, or a join makes one column of two.
fn expand_stars(columns: &mut Vec<ResultColumn>, from: &FromClause, scope: &VTabScope) {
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
    let name_of = |table: &SelectTable| match table {
        SelectTable::Table(_, Some(As::As(name) | As::Elided(name)), _)
        | SelectTable::Select {
            alias: Some(As::As(name) | As::Elided(name)),
            ..
        } => Some(name.clone()),
        SelectTable::Table(name, None, _) => Some(name.name.clone()),
        _ => None,
    };
    let tables = std::iter::once(&from.select).chain(from.joins.iter().map(|join| &join.table));
    let Some(names) = tables.map(|t| name_of(t)).collect::<Option<Vec<Name>>>() else {
        return;
    };
    let of_table = |name: &Name| -> Vec<ResultColumn> {
        let is = |b: &&VTabBinding| b.alias.eq_ignore_ascii_case(name.as_str());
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
    let mut namespace = qname.namespace.clone();
    if meta.foreign_content && namespace.is_none() {
        // (Another database can have a table of this name too.)
        namespace = rules.database_of(&meta.name).map(Name::exact);
    }
    let sub_from = FromClause {
        select: Box::new(SelectTable::Table(
            QualifiedName {
                namespace,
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
        set_operation_input: false,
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

/// The same for a search: NULL for a column that isn't in the index.
fn searched_exprs(b: &VTabBinding) -> Vec<Box<Expr>> {
    let all = fts_col_exprs(b).into_iter().zip(&b.meta.unindexed);
    let value = all.map(|(e, is_left_out)| match is_left_out {
        true => Box::new(Expr::Literal(Literal::Null)),
        false => e,
    });
    value.collect()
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
                args.push(str_lit(&meta.tokenizer));
                if let Some(sc) = single_col {
                    args.push(str_lit(&sc));
                    args.push(rhs.clone());
                    args.push(lhs.clone());
                } else {
                    args.push(str_lit(&meta.columns.join("\x1f")));
                    args.push(rhs.clone());
                    args.extend(searched_exprs(&binding));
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
                // (`fts5SnippetFunction()`, `fts5HighlightFunction()`.)
                let takes = match fname.as_str() {
                    "snippet" => 6,
                    "highlight" => 4,
                    _ => args.len(),
                };
                if matches!(meta.engine, VTabEngine::Fts5) && args.len() != takes {
                    *args = vec![str_lit(&fname)];
                    *name = Name::exact(WRONG_ARGS.to_string());
                    return;
                }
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
                            str_lit(&meta.tokenizer),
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
                            str_lit(&meta.tokenizer),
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
                        let mut new_args = vec![str_lit(&meta.tokenizer), Box::new(query_expr)];
                        new_args.extend(searched_exprs(&binding));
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
    fn fts_match_and_snippet_work() {
        let matched = eval_fts_match(&[
            Value::build_text("5\x1fporter".to_string()),
            Value::build_text("a\x1fb".to_string()),
            Value::build_text("run".to_string()),
            Value::build_text("running dogs".to_string()),
            Value::build_text("x".to_string()),
        ]);
        assert_eq!(matched.as_int(), Some(1));

        let snip = eval_fts_snippet(&[
            Value::build_text("5\x1fporter".to_string()),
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
                Value::build_text("5".to_string()),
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
        let meta = VTabMeta::from_spec(&name, VTabEngine::Fts4, &args, None);
        assert_eq!(meta.tokenizer, "3\x1fporter");
        assert_eq!(meta.columns, vec!["a", "b"]);
        assert_eq!(meta.backing_table, "g_content");
    }
}
