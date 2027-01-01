// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Persistent full-text search (`fts3`, `fts4`, `fts5`) and spatial index
//! (`rtree`, `rtree_i32`) virtual table support backed by SQLite shadow tables.

use crate::compat::{quoted, tokens};
use crate::dialect::Rules;
use crate::fts::definition::{Content, Definition, NO_LANGUAGE};
use crate::fts::unquoted;
use crate::rewrite::{visit_command, visit_expr, Visit};
use crate::search_sql::{rewrite_select, Scope};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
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

/// What there is of the rows of a table with `content=''`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Contentless {
    /// Whether the rowids can be listed.
    pub has_ids: bool,
    /// `contentless_delete=1`
    pub deletes: bool,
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
    /// The column for the language of a row, and its name in the backing table. (No statement
    /// sees it that doesn't name it.)
    pub language: Option<(String, String)>,
    /// `compress=` and `uncompress=`
    pub packs: Option<(String, String)>,
    /// Which of them no search looks at: `UNINDEXED` and `notindexed=`.
    pub unindexed: Vec<bool>,
    /// Whether the rows are in a table of the application, the `backing_table`, or nowhere.
    pub foreign_content: bool,
    /// If the texts are nowhere, what there is of them.
    pub contentless: Option<Contentless>,
    /// Whether the rows come from the last to the first: `order=desc`.
    pub descends: bool,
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
            language: made.language.map(|name| (name, "langid".to_string())),
            packs: made.packs,
            unindexed,
            name: table_name.to_string(),
            engine,
            tokenizer,
            columns,
            backing_table,
            rowid_col,
            backing_cols,
            foreign_content: false,
            contentless: None,
            descends: made.descends,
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
        if let Some((name, behind)) = self.language.as_mut().filter(|_| self.foreign_content) {
            behind.clone_from(name);
        }
        if made.content == Content::None {
            let has_ids = self.engine == VTabEngine::Fts5 && made.has_sizes;
            self.contentless = Some(Contentless {
                has_ids,
                deletes: made.deletes,
            });
            self.backing_cols.clone_from(&self.columns);
            self.backing_table = format!("{}_docsize", self.name);
            self.rowid_col = "id".to_string();
        }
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

    /// What `SQLite` says when it has to list the rows and can't.
    pub fn why_not_listed(&self) -> Option<String> {
        self.contentless.filter(|of| !of.has_ids)?;
        Some(match self.engine {
            VTabEngine::Fts5 => format!("{}: table does not support scanning", self.name),
            VTabEngine::Fts3 | VTabEngine::Fts4 => "SQL logic error".to_string(),
        })
    }

    /// The name of the column for the language of a row.
    pub fn language_name(&self) -> &str {
        let own = self.language.as_ref().map(|(name, _)| name.as_str());
        own.unwrap_or(NO_LANGUAGE)
    }

    /// The columns of the backing table but for the rowid: `backing_cols` and the language.
    pub fn all_backing(&self) -> impl Iterator<Item = &String> {
        let language = self.language.iter().map(|(_, behind)| behind);
        self.backing_cols.iter().chain(language)
    }

    /// The SQL for what these have in a row, where `of` is the name of the row and a dot, or empty.
    pub fn values(&self, of: &str) -> Vec<String> {
        let text = |column: &String| match &self.packs {
            Some((_, unpack)) => format!("{}({of}{})", quoted(unpack), quoted(column)),
            None => format!("{of}{}", quoted(column)),
        };
        let language = self.language.iter();
        let language = language.map(|(_, behind)| format!("{of}{}", quoted(behind)));
        self.backing_cols.iter().map(text).chain(language).collect()
    }

    /// The columns that `SELECT *` leaves out.
    pub fn hidden_columns(&self) -> Vec<String> {
        let more: &[&str] = match self.engine {
            VTabEngine::Fts5 => &["rank"],
            VTabEngine::Fts3 | VTabEngine::Fts4 => &["docid", self.language_name()],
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

thread_local! {
    /// The full-text tables of a schema that is read now, by their lower-case names. Nobody else
    /// can ask for it meanwhile.
    static KNOWN: RefCell<Option<HashMap<String, Arc<VTabMeta>>>> = const { RefCell::new(None) };
}

/// As long as it is there, a schema is read whose triggers get the tables behind the full-text
/// tables.
pub(crate) struct Reading;

impl Reading {
    pub fn begin(tables: HashMap<String, Arc<VTabMeta>>) -> Self {
        KNOWN.set(Some(tables));
        Self
    }

    /// The queries of a trigger read the tables behind the full-text tables.
    pub fn change_reads(&self, commands: &mut [TriggerCmd], when: Option<&mut Expr>) {
        struct Queries<'a>(&'a Rules);
        impl Visit for Queries<'_> {
            fn query(&mut self, select: &mut Select) {
                rewrite_select(select, self.0);
            }
        }
        if KNOWN.with_borrow(|all| all.as_ref().is_none_or(HashMap::is_empty)) {
            return;
        }
        let Some(rules) = crate::dialect::current() else {
            return;
        };
        let mut queries = Queries(&rules);
        when.into_iter().for_each(|e| visit_expr(e, &mut queries));
        for command in commands {
            visit_command(command, &mut queries);
        }
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        KNOWN.set(None);
    }
}

pub(crate) fn is_reading() -> bool {
    KNOWN.with_borrow(Option::is_some)
}

/// While a schema is read: its full-text table `name`, if there is one.
pub(crate) fn known(name: &str) -> Option<Option<VTabMeta>> {
    KNOWN.with_borrow(|all| {
        let all = all.as_ref()?;
        Some(all.get(name).map(|meta| VTabMeta::clone(meta)))
    })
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
// AST Rewriting for FTS3 / FTS4 / FTS5 Queries & DML
// ============================================================================

/// Rewrites statements targeting FTS3/FTS4/FTS5 virtual tables to
/// operate on their backing shadow B-tree tables and dialect FTS functions.
pub(crate) fn rewrite_vtab_stmt(stmt: &mut Stmt, rules: &Rules) -> tc::Result<()> {
    rules.fills.take();
    check_behind(stmt, rules)?;
    match stmt {
        Stmt::Insert {
            or_conflict,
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
                *stmt = index_only(
                    &meta,
                    &prefix,
                    Some(rules),
                    Change::Insert(columns, body, replaces(*or_conflict)),
                )?;
                return Ok(());
            }
            tbl_name.name = Name::exact(meta.backing_table.clone());
            changed_values(&meta, columns, body)?;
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
                let database = u
                    .tbl_name
                    .namespace
                    .as_ref()
                    .map(|n| n.as_str().to_string());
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
                change_sets(&meta, &mut u.sets)?;
                if let Some(w) = &mut u.where_clause {
                    let mut scope =
                        Scope::of_target(&alias, &meta, database.as_deref(), Some(rules));
                    scope.rewrite_target(w, rules);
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
                let database = tbl_name.namespace.as_ref().map(|n| n.as_str().to_string());
                let alias = tbl_name
                    .alias
                    .as_ref()
                    .map_or_else(|| meta.name.clone(), |a| a.as_str().to_string());
                tbl_name.name = Name::exact(meta.backing_table.clone());
                if let Some(w) = where_clause {
                    let mut scope =
                        Scope::of_target(&alias, &meta, database.as_deref(), Some(rules));
                    scope.rewrite_target(w, rules);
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
                let one = Expr::Literal(Literal::Numeric("1".to_string()));
                *e = Expr::Unary(UnaryOperator::Negative, Box::new(one));
            }
            Ok(tc::WalkControl::SkipChildren)
        })?;
        out.push(ResultColumn::Expr(e, alias));
    }
    Ok(out)
}

/// An UPDATE of FTS3 and FTS4 that gives a row another `rowid` leaves it: only `docid` counts
/// (`sqlite3Fts3UpdateMethod()`). Nothing keeps a language in a table without `languageid=`.
fn keep_rowid(set: &mut tc::ast::Set, meta: &VTabMeta) {
    let is_rowid = |name: &Name| {
        let names = ["rowid", "_rowid_", "oid"];
        let is = |n: &str| n.eq_ignore_ascii_case(name.as_str());
        names.into_iter().any(is) || (meta.language.is_none() && is(NO_LANGUAGE))
    };
    if meta.engine != VTabEngine::Fts5 && matches!(&set.col_names[..], [name] if is_rowid(name)) {
        set.col_names = vec![Name::exact("docid".to_string())];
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
            let mut scope = Scope::of_target(&meta.name, meta, None, None);
            scope.rewrite_target(w, rules);
        }
        remap_expr_cols(w, &meta.name, meta);
    };
    match stmt {
        TriggerCmd::Insert {
            or_conflict,
            tbl_name,
            col_names,
            select,
            ..
        } => {
            if meta.foreign_content || crate::fts::is_command(meta, col_names) {
                let mut body = InsertBody::Select(select.clone(), None);
                let change = Change::Insert(col_names, &mut body, replaces(*or_conflict));
                *stmt = in_trigger(index_only(meta, "", None, change)?)?;
                return Ok(());
            }
            table(tbl_name);
            let mut body = InsertBody::Select(select.clone(), None);
            changed_values(meta, col_names, &mut body)?;
            if let InsertBody::Select(changed, _) = body {
                *select = changed;
            }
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
            change_sets(meta, sets)?;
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
        VTabEngine::Fts3 | VTabEngine::Fts4 => &["docid", meta.language_name()],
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

fn replaces(or_conflict: Option<tc::ast::ResolveType>) -> bool {
    or_conflict == Some(tc::ast::ResolveType::Replace)
}

/// What a statement does with the rows of a table.
enum Change<'a> {
    /// The last is whether it is a REPLACE.
    Insert(&'a [Name], &'a mut InsertBody, bool),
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
    if let (Some(why), false) = (meta.why_not_listed(), matches!(change, Change::Insert(..))) {
        let sql = format!(
            "{into} (SELECT 1) WHERE {}",
            crate::fts::search::failure(&why)
        );
        return crate::rtree_sql::template(&sql, None);
    }
    let source = if meta.contentless.is_some() {
        let nulls = meta
            .all_backing()
            .map(|c| format!(", NULL AS {}", quoted(c)));
        let nulls: String = nulls.collect();
        format!("(SELECT id{nulls} FROM {prefix}{backing}) AS {backing}")
    } else {
        format!("{prefix}{backing}")
    };
    let old = |name: &String| format!(",{backing}.{}", quoted(name));
    let old: String = (std::iter::once(&meta.rowid_col).chain(meta.all_backing()))
        .map(old)
        .collect();
    let row = crate::fts::ROW;
    let (mut made, condition) = match change {
        Change::Insert(columns, body, replaces) => {
            let replaces = replaces && meta.contentless.is_some_and(|of| of.deletes);
            return inserted(meta, (&into, &first), columns, body, replaces);
        }
        Change::Delete(condition) => {
            let sql = format!("{into} {source} WHERE {row}({first},1{old})");
            (crate::rtree_sql::template(&sql, None)?, condition)
        }
        Change::Update(sets, condition) => {
            let is_set = |column: &String| {
                let mut names = sets.iter().flat_map(|set| &set.col_names);
                names.any(|name| name.as_str().eq_ignore_ascii_case(column))
            };
            let is_partial =
                meta.contentless.is_some_and(|of| of.deletes) && !meta.columns.iter().all(is_set);
            let what = if is_partial { 4 } else { 2 };
            let sql = format!("{into} {source} WHERE {row}({first},{what}{old}{old})");
            let mut made = crate::rtree_sql::template(&sql, None)?;
            let args = condition_of(&mut made).and_then(|w| match &mut **w {
                Expr::FunctionCall { args, .. } => Some(args),
                _ => None,
            });
            if let Some(args) = args {
                // After the three numbers are the old row and the new one.
                let new = 3 + 1 + meta.all_backing().count();
                set_values(meta, sets, &mut args[new..])?;
            }
            (made, condition)
        }
    };
    if let (Some(own), Some(condition)) = (condition_of(&mut made), condition) {
        let none = Expr::Literal(Literal::Null);
        let call = std::mem::replace(own, Box::new(none));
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
            let of = (std::iter::once(&meta.rowid_col).chain(meta.all_backing()))
                .position(|column| column.eq_ignore_ascii_case(name));
            let Some(cell) = of.and_then(|at| row.get_mut(at)) else {
                let message = format!("no such column: {name}");
                return Err(tc::LimboError::ParseError(message));
            };
            let is_language = (meta.language.as_ref())
                .is_some_and(|(_, behind)| behind.eq_ignore_ascii_case(name));
            *cell = if is_language {
                Box::new(crate::search_sql::call(crate::fts::LANGUAGE, vec![value]))
            } else {
                value
            };
        }
    }
    Ok(())
}

/// The INSERT of [`index_only`].
fn inserted(
    meta: &VTabMeta,
    (into, first): (&str, &str),
    columns: &[Name],
    body: &mut InsertBody,
    replaces: bool,
) -> tc::Result<Stmt> {
    let (source, count) = source_of(meta, columns, body)?;
    let of = |names: &[&str]| place_in(columns, names);
    let mut row = of(&["rowid", "_rowid_", "oid", "docid"]);
    for (i, column) in meta.columns.iter().enumerate() {
        row.push(',');
        row.push_str(&if columns.is_empty() {
            format!("c{i}")
        } else {
            of(&[column])
        });
    }
    if let Some((language, _)) = &meta.language {
        let call = format!(",{}({})", crate::fts::LANGUAGE, of(&[language]));
        row.push_str(&call);
    }
    let call = if crate::fts::is_command(meta, columns) {
        let (command, value) = (of(&[&meta.name]), of(&["rank"]));
        format!("{}({first},{command},{value},{row})", crate::fts::COMMAND)
    } else {
        let what = if replaces { 3 } else { 0 };
        format!("{}({first},{what},{row})", crate::fts::ROW)
    };
    let rows = crate::rtree_sql::rows_of(count);
    crate::rtree_sql::template(&format!("{into} ({rows}) WHERE {call}"), Some(source))
}

/// The column of the rows of an INSERT that has the value for one of `names`.
fn place_in(columns: &[Name], names: &[&str]) -> String {
    let is = |c: &Name| {
        let mut names = names.iter();
        names.any(|name| c.as_str().eq_ignore_ascii_case(name))
    };
    let at = columns.iter().rposition(is);
    at.map_or("NULL".to_string(), |at| format!("c{at}"))
}

/// An INSERT has the values for the table behind: the texts go through the function of
/// `compress=`, and the language is a number, also if the statement doesn't name one.
fn changed_values(
    meta: &VTabMeta,
    columns: &mut Vec<Name>,
    body: &mut InsertBody,
) -> tc::Result<()> {
    let is_language = |c: &Name| c.as_str().eq_ignore_ascii_case(meta.language_name());
    let has_no_language = meta.engine == VTabEngine::Fts5 || !columns.iter().any(is_language);
    if meta.packs.is_none() && meta.language.is_none() && has_no_language {
        return Ok(());
    }
    let (source, count) = source_of(meta, columns, body)?;
    let mut names = Vec::new();
    let mut values = Vec::new();
    let rowid = place_in(columns, &["rowid", "_rowid_", "oid", "docid"]);
    if rowid != "NULL" {
        names.push(meta.rowid_col.clone());
        values.push(rowid);
    }
    for (i, (column, behind)) in meta.columns.iter().zip(&meta.backing_cols).enumerate() {
        let value = if columns.is_empty() {
            format!("c{i}")
        } else {
            place_in(columns, &[column])
        };
        names.push(behind.clone());
        values.push(match &meta.packs {
            Some((pack, _)) => format!("{}({value})", quoted(pack)),
            None => value,
        });
    }
    let language = format!(
        "{}({})",
        crate::fts::LANGUAGE,
        place_in(columns, &[meta.language_name()])
    );
    // (A negative one is refused, whether the table has the option or not.)
    let mut condition = String::new();
    match &meta.language {
        Some((_, behind)) => {
            names.push(behind.clone());
            values.push(language);
        }
        None => condition = format!(" WHERE {language} IS NOT NULL"),
    }
    let sql = format!(
        "SELECT {} FROM ({}){condition}",
        values.join(","),
        crate::rtree_sql::rows_of(count)
    );
    if let Stmt::Select(select) = crate::rtree_sql::template(&sql, Some(source))? {
        *body = InsertBody::Select(select, None);
        *columns = names.into_iter().map(Name::exact).collect();
    }
    Ok(())
}

/// The same for what an UPDATE sets. As `SQLite` writes the whole row again, all texts go through
/// both functions.
fn change_sets(meta: &VTabMeta, sets: &mut Vec<tc::ast::Set>) -> tc::Result<()> {
    if meta.packs.is_none() && meta.language.is_none() {
        return Ok(());
    }
    let function = |name: &Name| {
        let is = |other: &String| other.eq_ignore_ascii_case(name.as_str());
        if meta.language.as_ref().is_some_and(|(_, behind)| is(behind)) {
            return Some(crate::fts::LANGUAGE);
        }
        let (pack, _) = meta.packs.as_ref()?;
        meta.backing_cols.iter().any(is).then_some(pack.as_str())
    };
    let wrapped = |e: &mut Box<Expr>, name: &Name| {
        if let Some(function) = function(name) {
            let value = std::mem::replace(e, Box::new(Expr::Literal(Literal::Null)));
            *e = Box::new(crate::search_sql::call(function, vec![value]));
        }
    };
    let mut is_set = Vec::new();
    for set in sets.iter_mut() {
        is_set.extend(
            set.col_names
                .iter()
                .map(|n| n.as_str().to_ascii_lowercase()),
        );
        match (&set.col_names[..], &mut *set.expr) {
            ([name], _) => wrapped(&mut set.expr, name),
            (names, Expr::Parenthesized(values)) => {
                values
                    .iter_mut()
                    .zip(names)
                    .for_each(|(e, n)| wrapped(e, n));
            }
            (names, Expr::Subquery(select)) => {
                let compounds = select.body.compounds.iter_mut().map(|c| &mut c.select);
                for one in std::iter::once(&mut select.body.select).chain(compounds) {
                    let values: Vec<&mut Box<Expr>> = match one {
                        OneSelect::Select { columns, .. } => columns
                            .iter_mut()
                            .filter_map(|column| match column {
                                ResultColumn::Expr(e, _) => Some(e),
                                _ => None,
                            })
                            .collect(),
                        OneSelect::Values(rows) => rows.iter_mut().flatten().collect(),
                    };
                    values
                        .into_iter()
                        .zip(names)
                        .for_each(|(e, n)| wrapped(e, n));
                }
            }
            _ => {}
        }
    }
    let Some((pack, unpack)) = &meta.packs else {
        return Ok(());
    };
    for column in &meta.backing_cols {
        if is_set.iter().any(|name| name.eq_ignore_ascii_case(column)) {
            continue;
        }
        let own = vec![Box::new(Expr::Id(Name::exact(column.clone())))];
        let own = vec![Box::new(crate::search_sql::call(unpack, own))];
        sets.push(tc::ast::Set {
            col_names: vec![Name::exact(column.clone())],
            expr: Box::new(crate::search_sql::call(pack, own)),
        });
    }
    Ok(())
}

/// The rows of an INSERT, and how many columns they have.
fn source_of(meta: &VTabMeta, columns: &[Name], body: &InsertBody) -> tc::Result<(Select, usize)> {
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
    Ok((source, count))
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
    } else if let Some((name, behind)) = &meta.language {
        if name.eq_ignore_ascii_case(cname) {
            *col = Name::exact(behind.clone());
        }
    }
}

/// A name in an expression as the value that the table behind has for it.
fn remap_value(expr: &mut Expr, meta: &VTabMeta) {
    let (Expr::Id(name) | Expr::Name(name) | Expr::Qualified(_, name)) = expr else {
        return;
    };
    let is_text = (meta.columns.iter()).any(|c| c.eq_ignore_ascii_case(name.as_str()));
    remap_col_name(name, meta);
    if let Some((_, unpack)) = meta.packs.as_ref().filter(|_| is_text) {
        let value = std::mem::replace(expr, Expr::Literal(Literal::Null));
        *expr = crate::search_sql::call(unpack, vec![Box::new(value)]);
    }
}

fn remap_expr_cols(expr: &mut Expr, alias: &str, meta: &VTabMeta) {
    match expr {
        Expr::Id(_) | Expr::Name(_) => remap_value(expr, meta),
        Expr::Qualified(t, _) if t.as_str().eq_ignore_ascii_case(alias) => {
            *t = Name::exact(meta.backing_table.clone());
            remap_value(expr, meta);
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

#[cfg(test)]
mod tests {
    use super::*;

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
