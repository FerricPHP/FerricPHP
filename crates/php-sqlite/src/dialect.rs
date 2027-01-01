// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The SQL of a database as `SQLite` reads it: [`PhpDialect`] is the
//! engine's own `SQLite` dialect with what differs. The engine asks it for
//! the tree of a statement (also when it prepares one again), for the
//! function behind a name, and for the text of a new table.
//!
//! A database has one dialect for all its connections, while functions,
//! collations and settings are a connection's. [`Rules`] holds those; the
//! dialect finds the ones of the connection that is preparing a statement
//! ([`preparing`]), or that runs one, by thread.

use crate::collations;
use crate::compat::quoted;
use crate::ffi::{call_function, step_blocking, CollationFunction, Overloads};
use crate::{fts, pragmas, rawtext, rewrite, texts, views, vtabs};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Weak};
use turso_core as tc;
use turso_core::ast::{Cmd, CreateTableBody, QualifiedName, Stmt};
use turso_core::dialect::{
    reject_postgres_table_sql, Dialect, DialectFacts, NameFacts, ScalarFuncContext, SchemaFacts,
    SQLITE_FACTS,
};
use turso_core::function::{ExtFunc, ExternalFunc};
use turso_core::native_ext::{FunctionArity, ScalarCall, ScalarFunction};
use turso_core::schema::{BTreeTable, Column, Schema, Table, View};
use turso_core::{Catalog, Func, LimboError, NamespaceId, ScalarFunc};

thread_local! {
    /// The rules of each open connection, by the address of the engine's.
    static CONNECTIONS: RefCell<Vec<(usize, Rc<Rules>)>> = const { RefCell::new(Vec::new()) };
    /// The connection that is preparing a statement (0: none).
    static PREPARING: Cell<usize> = const { Cell::new(0) };
    /// The connections on which `LIKE` or `GLOB` isn't the engine's.
    static OTHER_LIKE: Cell<usize> = const { Cell::new(0) };
}

/// The functions of `SQLite` 3.46 by their number of arguments (-1: any).
const FUNCTIONS: [(i32, &str); 5] = [
    (
        -1,
        "bm25 char coalesce concat concat_ws date datetime format highlight json_array \
         json_extract json_insert json_object json_remove json_replace json_set \
         jsonb_array jsonb_extract jsonb_insert jsonb_object jsonb_remove jsonb_replace \
         jsonb_set julianday max min printf rtreecheck snippet strftime time unixepoch",
    ),
    (
        0,
        "changes count cume_dist current_date current_time current_timestamp dense_rank \
         fts5_source_id last_insert_rowid percent_rank pi random rank row_number \
         sqlite_source_id sqlite_version total_changes",
    ),
    (
        1,
        "abs acos acosh asin asinh atan atanh avg ceil ceiling cos cosh count degrees \
         exp first_value floor fts3_tokenizer fts5 group_concat hex json \
         json_array_length json_error_position json_group_array json_pretty json_quote \
         json_type json_valid jsonb jsonb_group_array lag last_value lead length likely \
         ln load_extension log log10 log2 lower ltrim matchinfo max min ntile \
         octet_length offsets optimize quote radians randomblob round rtreedepth rtrim \
         sign sin sinh soundex sqlite_compileoption_get sqlite_compileoption_used sqrt \
         subtype sum tan tanh total trim trunc typeof unhex unicode unlikely upper \
         zeroblob",
    ),
    (
        2,
        "-> ->> atan2 fts3_tokenizer glob group_concat ifnull instr json_array_length \
         json_group_object json_patch json_pretty json_type json_valid \
         jsonb_group_object jsonb_patch lag lead like likelihood load_extension log \
         ltrim match matchinfo mod nth_value nullif pow power round rtreenode rtrim \
         sqlite_log string_agg substr substring timediff trim unhex",
    ),
    (3, "iif lag lead like replace substr substring"),
];

/// Whether `SQLite` has a function `name` with just this number of arguments.
fn is_sqlites(name: &str, argc: i32) -> bool {
    let mut names = FUNCTIONS.iter().filter(|(n, _)| *n == argc);
    names.any(|(_, all)| all.split(' ').any(|n| n.eq_ignore_ascii_case(name)))
}

/// What a connection has of its own.
#[derive(Default)]
pub(crate) struct Rules {
    conn: RefCell<Weak<tc::Connection>>,
    /// The functions registered, by lower-case name.
    pub functions: RefCell<HashMap<String, Overloads>>,
    /// The collations registered.
    collations: RefCell<Vec<(String, Rc<dyn CollationFunction>)>>,
    /// Whether a statement runs: what the engine reads now it prepares again.
    pub running: Cell<bool>,
    /// Whether the text of a virtual table could not be read, as nobody had
    /// locked the file: the statement is prepared again when it is.
    pub unread: Cell<bool>,
    /// The queries that are read.
    pub readings: crate::reading::Readings,
    /// Per-statement canonical value buckets for custom-collation `DISTINCT`.
    distinct_seen: RefCell<HashMap<i64, Vec<String>>>,
    /// Monotonic slot allocator for custom-collation `DISTINCT` rewrites.
    distinct_slot: Cell<i64>,
    /// Views whose explicit column list mismatched their SELECT; checked on use.
    bad_views: RefCell<HashMap<String, String>>,
    /// What [`views`] has in the engine's schema now, and whether it has.
    pub installed: RefCell<views::Installed>,
    pub has_installed: Cell<bool>,
    /// The `INSTEAD OF` trigger that is being made.
    pub made_trigger: RefCell<Option<views::Stored>>,
    /// Whether the engine copies a database now, for `VACUUM`, and the name of
    /// an attached one.
    pub copying: Cell<bool>,
    pub copied: RefCell<Option<String>>,
    /// Whether there was an `ATTACH`.
    pub attaches: Cell<bool>,
    /// `PRAGMA recursive_triggers`.
    pub recursive_triggers: Cell<bool>,
    /// The rows of `RETURNING` of statements on views that run now.
    pub returned: RefCell<Vec<Vec<tc::Value>>>,
    pub returned_count: Cell<usize>,
    /// Cached metadata for FTS3/FTS4/FTS5 and R*Tree virtual tables (by lowercase name).
    vtabs: RefCell<HashMap<(String, String), vtabs::VTabMeta>>,
    /// The virtual tables a statement was about before (by lowercase name),
    /// which `SQLite` has connected (`sqlite3VtabCallConnect()`).
    pub connected: RefCell<HashSet<String>>,
    /// Virtual tables dropped by the current `DROP TABLE` whose shadow tables
    /// must be dropped once Turso drops the virtual table entry.
    pending_vtab_drops: RefCell<Vec<(Option<String>, vtabs::VTabMeta)>>,
    /// `PRAGMA case_sensitive_like`.
    case_sensitive_like: Cell<bool>,
    /// Whether that was set, on or off: then `like()` with two and three arguments is a function
    /// of the connection, and comes before one of the application that takes any number.
    has_own_like: Cell<bool>,
    /// `PRAGMA encoding`. This pretends to support UTF-16, but isn't fully
    /// functional yet: see [`rawtext::DbEncoding`].
    encoding: Cell<rawtext::DbEncoding>,
    /// Whether this connection counts in [`OTHER_LIKE`].
    other_like: Cell<bool>,
    /// `SQLITE_DBCONFIG_DEFENSIVE`: the tables behind a virtual table can't be written to.
    pub defensive: Cell<bool>,
    /// The full-text table of an INSERT without a list of columns, and how many it has.
    pub fills: RefCell<Option<(String, usize)>>,
    /// Whether a database was attached.
    pub attached: Cell<bool>,
    /// Names of attached databases that aren't plain words, and the plain
    /// ones the engine knows them by.
    names: RefCell<Vec<(String, String)>>,
    /// The file the statement the engine read last is going to open.
    pub names_file: Cell<Option<Opens>>,
}

/// A statement that opens a file, as the engine reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Opens {
    Attached,
    VacuumInto,
}

impl Rules {
    /// Whether a collation is one of `SQLite`'s or of the application's.
    pub fn has_collation(&self, name: &str) -> bool {
        collations::is_own(name) || self.collation(name).is_some()
    }

    /// The application's collation of that name.
    pub fn collation(&self, name: &str) -> Option<Rc<dyn crate::ffi::CollationFunction>> {
        let all = self.collations.borrow();
        let named = all.iter().find(|(n, _)| n.eq_ignore_ascii_case(name));
        named.map(|(_, f)| Rc::clone(f))
    }

    /// The names of the application's collations.
    pub fn collation_names(&self) -> Vec<String> {
        let all = self.collations.borrow();
        all.iter().map(|(name, _)| name.clone()).collect()
    }

    /// Whether the full-text and R*Tree tables of the schema were looked at.
    pub fn has_vtabs(&self) -> bool {
        !self.vtabs.borrow().is_empty()
    }

    pub fn has_custom_collations(&self) -> bool {
        !self.collations.borrow().is_empty()
    }

    pub fn set_collation(&self, name: &str, func: Option<Rc<dyn crate::ffi::CollationFunction>>) {
        // Dropping the old one may run code of the application.
        let mut all = self.collations.borrow().clone();
        all.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        all.extend(func.map(|f| (name.to_string(), f)));
        let old = self.collations.replace(all);
        drop(old);
    }

    pub fn next_distinct_slot(&self) -> i64 {
        let n = self.distinct_slot.get() + 1;
        self.distinct_slot.set(n);
        n
    }

    pub fn clear_distinct_seen(&self) {
        if !self.distinct_seen.borrow().is_empty() {
            self.distinct_seen.borrow_mut().clear();
        }
    }

    pub fn canonicalize_text(&self, slot: i64, coll_name: &str, text: &str) -> String {
        let Some(coll) = self.collation(coll_name) else {
            return text.to_string();
        };
        let mut map = self.distinct_seen.borrow_mut();
        let seen = map.entry(slot).or_default();
        for existing in seen.iter() {
            if coll.compare(existing.as_bytes(), text.as_bytes()) == 0 {
                return existing.clone();
            }
        }
        seen.push(text.to_string());
        text.to_string()
    }

    pub fn set_bad_view(&self, name: &str, message: String) {
        self.bad_views
            .borrow_mut()
            .insert(name.to_ascii_lowercase(), message);
    }

    pub fn clear_bad_view(&self, name: &str) {
        self.bad_views
            .borrow_mut()
            .remove(&name.to_ascii_lowercase());
    }

    pub fn bad_view_error(&self, name: &str) -> Option<String> {
        self.bad_views
            .borrow()
            .get(&name.to_ascii_lowercase())
            .cloned()
    }

    pub fn has_bad_views(&self) -> bool {
        !self.bad_views.borrow().is_empty()
    }

    pub fn drop_table_meta(&self, table: &str) {
        let mut all = self.vtabs.borrow_mut();
        all.retain(|_, meta| !meta.name.eq_ignore_ascii_case(table));
    }

    /// Forgets what is known of virtual tables, when other databases have the names.
    pub fn forget_vtabs(&self) {
        self.vtabs.borrow_mut().clear();
    }

    pub fn note_vtab_drop(&self, db: Option<&str>, table: &str) {
        if let Some(meta) = self.vtab_meta(db, table) {
            self.pending_vtab_drops
                .borrow_mut()
                .push((db.map(str::to_string), meta));
        }
    }

    pub fn take_pending_vtab_drops(&self) -> Vec<(Option<String>, vtabs::VTabMeta)> {
        std::mem::take(&mut *self.pending_vtab_drops.borrow_mut())
    }

    /// Whether [`Self::vtab_meta`] was asked for `name` before.
    pub fn has_vtab_meta(&self, name: &str) -> bool {
        let all = self.vtabs.borrow();
        all.values()
            .any(|meta| meta.name.eq_ignore_ascii_case(name))
    }

    /// Whether a full-text table has the function `name` for `compress=` or `uncompress=`.
    pub fn packs_with(&self, name: &str) -> bool {
        let all = self.vtabs.borrow();
        let mut packs = all.values().filter_map(|meta| meta.packs.as_ref());
        packs.any(|(pack, unpack)| {
            [pack, unpack]
                .iter()
                .any(|own| own.eq_ignore_ascii_case(name))
        })
    }

    /// Looks up FTS3/FTS4/FTS5 virtual table metadata, lazily
    /// inspecting `sqlite_schema` (read-only) if the table was created on an
    /// earlier connection.
    pub fn vtab_meta(&self, database: Option<&str>, name: &str) -> Option<vtabs::VTabMeta> {
        let key = name.to_ascii_lowercase();
        if let Some(known) = vtabs::known(&key) {
            return known;
        }
        let place = (
            database.unwrap_or_default().to_ascii_lowercase(),
            key.clone(),
        );
        if let Some(meta) = self.vtabs.borrow().get(&place).cloned() {
            return Some(meta);
        }
        if key.starts_with("pragma_")
            || matches!(
                key.as_str(),
                "json_each"
                    | "json_tree"
                    | "dbstat"
                    | "sqlite_stmt"
                    | "sqlite_schema"
                    | "sqlite_master"
            )
        {
            return None;
        }
        let conn = self.conn.borrow().upgrade()?;
        let is_vtab = |id| {
            conn.with_schema(id, |schema| {
                matches!(
                    schema.get_table(NamespaceId::ROOT, name).as_deref(),
                    Some(Table::Virtual(_))
                )
            })
        };
        // Nearly every table is an ordinary one, and to list the databases
        // means to ask the system for their paths.
        let others = self.attached.get() || conn.has_temp_database();
        if !others && !is_vtab(tc::MAIN_DB_ID) {
            return None;
        }
        let db_resolved = database.map(|d| self.attached_as(d).unwrap_or_else(|| d.to_string()));
        let found = find_all(&conn, db_resolved.as_deref(), |id, db_name| {
            if is_vtab(id) {
                Some((id, db_name.to_string()))
            } else {
                None
            }
        })?;
        let (db_id, db_name) = found;
        let schema_tbl = if db_name.eq_ignore_ascii_case("temp") {
            "sqlite_temp_schema".to_string()
        } else {
            format!("{}.sqlite_schema", quoted(&db_name))
        };
        let esc_name = name.replace('\'', "''");
        let query = format!(
            "SELECT sql FROM {schema_tbl} WHERE type = 'table' AND lower(name) = lower('{esc_name}')"
        );
        let attached =
            (db_id != tc::MAIN_DB_ID).then(|| conn.get_pager_from_database_index(&db_id));
        let attached = attached.and_then(Result::ok);
        let idle = attached.filter(|pager| !pager.holds_read_lock());
        let read = conn.prepare_internal(&query).and_then(|mut stmt| {
            let mut found = None;
            while step_blocking(&mut stmt)? {
                if let Some(tc::Value::Text(t)) = stmt.row().map(|row| row.get_value(0)) {
                    found.get_or_insert(t.to_string());
                }
            }
            Ok(found)
        });
        // The engine leaves it to the statement around this one to end its
        // reading of an attached file. That one may be refused.
        if let Some(pager) = idle.filter(|pager| pager.holds_read_lock()) {
            pager.end_read_tx();
        }
        self.unread.set(self.unread.get() || read.is_err());
        let sql = read.ok()??;
        let (_, tbl, module, args) = vtabs::parse_create_vtab_sql(&sql)?;
        let engine = vtabs::VTabEngine::from_module(&module)?;
        let backing_name = format!("{tbl}_content");
        let existing_cols = conn.with_schema(db_id, |schema| {
            schema
                .get_btree_table(NamespaceId::ROOT, &backing_name)
                .map(|t| column_names(t.columns()))
        });
        let other = conn.with_schema(db_id, |schema| {
            fts::with_other_texts(schema, &tbl, engine, &args)
        });
        let meta =
            other.unwrap_or_else(|| vtabs::VTabMeta::from_spec(&tbl, engine, &args, existing_cols));
        self.vtabs.borrow_mut().insert(place, meta.clone());
        Some(meta)
    }

    /// The database of the table `name` of a statement that doesn't say it.
    pub fn database_of(&self, name: &str) -> Option<String> {
        if vtabs::is_reading() {
            return None;
        }
        let conn = self.connection()?;
        find(&conn, None, name).map(|found| found.database)
    }

    /// The number of the database of the table `name`.
    pub fn database_id_of(&self, database: Option<&str>, name: &str) -> Option<usize> {
        if vtabs::is_reading() {
            return None;
        }
        let conn = self.connection()?;
        let database = database.map(|d| self.attached_as(d).unwrap_or_else(|| d.to_string()));
        find(&conn, database.as_deref(), name).map(|found| found.id)
    }

    /// Whether the virtual table `name` has an index of `SQLite`: ours have only
    /// `<name>_content`. An ordinary table of that name with the same columns
    /// can't be told from it.
    pub fn has_index_of_sqlite(&self, database: Option<&str>, name: &str) -> bool {
        const OF_FTS4: [&str; 6] = [
            "level",
            "idx",
            "start_block",
            "leaves_end_block",
            "end_block",
            "root",
        ];
        let Some(conn) = self.conn.borrow().upgrade() else {
            return false;
        };
        let database = database.map(|d| self.attached_as(d).unwrap_or_else(|| d.to_string()));
        let found = find_all(&conn, database.as_deref(), |id, _| {
            conn.with_schema(id, |schema| {
                let table = schema.get_table(NamespaceId::ROOT, name);
                let is_virtual = matches!(table.as_deref(), Some(Table::Virtual(_)));
                let has = |shadow: &str, columns: &[&str]| {
                    schema
                        .get_btree_table(NamespaceId::ROOT, &format!("{name}_{shadow}"))
                        .is_some_and(|t| column_names(t.columns()) == columns)
                };
                is_virtual.then(|| has("segdir", &OF_FTS4) || has("data", &["id", "block"]))
            })
        });
        found == Some(true)
    }

    /// Why the index of a table that has one can't be written: see [`fts::why_only_read`].
    pub fn why_only_read(&self, database: Option<&str>, meta: &vtabs::VTabMeta) -> Option<String> {
        let conn = self.conn.borrow().upgrade()?;
        let database = database.map(|d| self.attached_as(d).unwrap_or_else(|| d.to_string()));
        find_all(&conn, database.as_deref(), |id, _| {
            let is_here = conn.with_schema(id, |schema| {
                schema.get_table(NamespaceId::ROOT, &meta.name).is_some()
            });
            is_here.then(|| fts::why_only_read(&conn, id, meta))
        })?
    }

    /// Candidate primary-key and unique-index column lists of `table`.
    pub fn unique_keys(&self, database: Option<&str>, table: &str) -> Vec<Vec<String>> {
        let Some(conn) = self.conn.borrow().upgrade() else {
            return Vec::new();
        };
        let Some(obj) = find(&conn, database, table) else {
            return Vec::new();
        };
        let mut keys = Vec::new();
        if let Some(btree) = obj.table.as_ref().and_then(|t| t.btree()) {
            if !btree.primary_key_columns.is_empty() {
                keys.push(
                    btree
                        .primary_key_columns
                        .iter()
                        .map(|(n, _)| n.clone())
                        .collect(),
                );
            }
            conn.with_schema(obj.id, |schema| {
                for idx in schema.get_indices(NamespaceId::ROOT, btree.name.as_str()) {
                    if idx.unique {
                        let cols: Vec<String> =
                            idx.columns.iter().map(|c| c.name.clone()).collect();
                        if !cols.is_empty() {
                            keys.push(cols);
                        }
                    }
                }
            });
        }
        keys
    }

    pub fn has_function(&self, name: &str) -> bool {
        self.functions.borrow().contains_key(name)
    }

    /// Whether `sqlite3FindFunction()` finds a function with just this number
    /// of arguments: one of the application's, or one of `SQLite`'s unless
    /// the application has one for any number.
    pub fn finds(&self, name: &str, argc: i32) -> bool {
        let functions = self.functions.borrow();
        let own = functions.get(&name.to_ascii_lowercase());
        let has = |count: i32| own.is_some_and(|all| all.iter().any(|(n, _)| *n == count));
        has(argc) || (!has(-1) && is_sqlites(name, argc))
    }

    pub fn connection(&self) -> Option<Arc<tc::Connection>> {
        self.conn.borrow().upgrade()
    }

    /// Whether the application has an aggregate of this name.
    pub fn has_aggregate(&self, name: &str, count: usize) -> bool {
        self.function(name, count)
            .and_then(|all| crate::ffi::overload(&all, count))
            .is_some_and(|f| matches!(*f, crate::ffi::UserFunction::Aggregate(_)))
    }

    /// The functions of this name, if one of them takes `count` arguments.
    fn function(&self, name: &str, count: usize) -> Option<Overloads> {
        let functions = self.functions.borrow();
        if functions.is_empty() {
            return None;
        }
        let all = if functions.contains_key(name) {
            functions.get(name)
        } else {
            functions.get(&name.to_ascii_lowercase())
        }?;
        let is_own = self.has_own_like.get()
            && name.eq_ignore_ascii_case("like")
            && matches!(count, 2 | 3)
            && !all.iter().any(|(n, _)| usize::try_from(*n) == Ok(count));
        if is_own {
            return None;
        }
        crate::ffi::overload(all, count).map(|_| Rc::clone(all))
    }

    pub fn set_case_sensitive_like(&self, on: bool) {
        self.case_sensitive_like.set(on);
        self.has_own_like.set(true);
        self.count_like();
    }

    pub fn encoding(&self) -> rawtext::DbEncoding {
        self.encoding.get()
    }

    pub fn set_encoding(&self, enc: rawtext::DbEncoding) {
        self.encoding.set(enc);
    }

    /// What the engine may take LIKE and GLOB for.
    pub fn like_rules(&self) -> tc::LikeRules {
        let all = [("like", 2), ("like", 3), ("glob", 2)];
        if all
            .iter()
            .any(|(name, count)| self.function(name, *count).is_some())
        {
            tc::LikeRules::Unknown
        } else if self.case_sensitive_like.get() {
            tc::LikeRules::ExactCase
        } else {
            tc::LikeRules::AnyCase
        }
    }

    /// Counts this connection in [`OTHER_LIKE`], or no longer.
    pub fn count_like(&self) {
        let other = self.case_sensitive_like.get()
            || self.has_function("like")
            || self.has_function("glob");
        if other != self.other_like.replace(other) {
            OTHER_LIKE.with(|n| {
                n.set(if other {
                    n.get() + 1
                } else {
                    n.get().saturating_sub(1)
                });
            });
        }
    }

    /// The name the engine gets for a database attached as `name`, if that
    /// isn't a plain word: the engine puts it into SQL as it is.
    pub fn plain_name(&self, name: &str) -> Option<String> {
        if rewrite::plain_or_quoted(name) == name {
            return None;
        }
        if let Some(known) = self.attached_as(name) {
            return Some(known);
        }
        let mut plain = "attached_".to_string();
        for b in name.to_ascii_lowercase().bytes() {
            use std::fmt::Write as _;
            let _ = write!(plain, "{b:02x}");
        }
        self.names
            .borrow_mut()
            .push((name.to_string(), plain.clone()));
        Some(plain)
    }

    pub fn has_plain_names(&self) -> bool {
        !self.names.borrow().is_empty()
    }

    /// The engine's name for the attached database `name`, if it has another.
    pub fn attached_as(&self, name: &str) -> Option<String> {
        self.names
            .borrow()
            .iter()
            .find(|(given, _)| given.eq_ignore_ascii_case(name))
            .map(|(_, plain)| plain.clone())
    }

    /// `text` with the names of databases as they were given.
    pub fn given_names(&self, text: &str) -> String {
        let mut text = text.to_string();
        for (given, plain) in &*self.names.borrow() {
            text = text.replace(plain, given);
        }
        text
    }

    /// The database a table is in, looked up as `SQLite` does, and its
    /// columns.
    pub fn table(&self, database: Option<&str>, table: &str) -> Option<(String, Vec<String>)> {
        let object = find(&self.conn.borrow().upgrade()?, database, table)?;
        let columns = object.columns.into_iter().map(|(n, _)| n).collect();
        Some((object.database, columns))
    }

    /// A name of the rowid that is no column of the table; `None` without
    /// one. The engine reports a table that isn't there.
    pub fn rowid_name(&self, database: Option<&str>, table: &str) -> Option<&'static str> {
        let database = database.map(|d| self.attached_as(d).unwrap_or_else(|| d.to_string()));
        let Some(object) = find(&self.conn.borrow().upgrade()?, database.as_deref(), table) else {
            return Some("rowid");
        };
        object.rowid?;
        let column = |r: &str| {
            object
                .columns
                .iter()
                .any(|(c, _)| c.eq_ignore_ascii_case(r))
        };
        ["rowid", "_rowid_", "oid"].into_iter().find(|r| !column(r))
    }
}

pub(crate) fn column_names(columns: &[Column]) -> Vec<String> {
    columns.iter().map(|c| c.name.clone()).collect()
}

/// A table or view.
#[derive(Clone)]
pub(crate) struct Object {
    /// Its database, for the engine.
    pub id: usize,
    pub database: String,
    /// The name it was made with.
    pub name: String,
    /// The columns, and whether they are hidden.
    pub columns: Vec<(String, bool)>,
    /// What the rowid is called: its column, or `ROWID`.
    pub rowid: Option<String>,
    pub table: Option<Arc<Table>>,
    pub view: Option<Arc<View>>,
}

/// The numbers and names of the databases of a connection. The engine's own list
/// has the file of each too, and asks the system for its path every time, which
/// is too much for each statement that names a table.
pub(crate) fn databases(conn: &Arc<tc::Connection>) -> Vec<(usize, String)> {
    let mut all = vec![(tc::MAIN_DB_ID, "main".to_string())];
    if conn.has_temp_database() {
        all.push((tc::TEMP_DB_ID, "temp".to_string()));
    }
    for name in conn.attached_database_names() {
        let Ok(id) = conn.get_database_id_by_name(&name) else {
            let listed = conn.list_all_databases().into_iter();
            return listed.map(|(id, name, _)| (id, name)).collect();
        };
        all.push((id, name));
    }
    all
}

/// The first answer of `f` for the databases of a connection, or for the one
/// named: `temp`, `main`, then the attached ones, as `sqlite3FindTable()`.
pub(crate) fn find_all<T>(
    conn: &Arc<tc::Connection>,
    database: Option<&str>,
    mut f: impl FnMut(usize, &str) -> Option<T>,
) -> Option<T> {
    let mut all = databases(conn);
    all.sort_by_key(|(id, _)| if *id < 2 { 1 - *id } else { *id });
    all.iter()
        .filter(|(_, name)| database.is_none_or(|d| d.eq_ignore_ascii_case(name)))
        .find_map(|(id, name)| f(*id, name))
}

pub(crate) fn find(
    conn: &Arc<tc::Connection>,
    database: Option<&str>,
    name: &str,
) -> Option<Object> {
    find_all(conn, database, |id, database| {
        conn.with_schema(id, |schema| {
            let view = schema.get_view(NamespaceId::ROOT, name);
            let table = schema.get_table(NamespaceId::ROOT, name);
            let btree = table.as_ref().and_then(|t| t.btree());
            let columns = match (&view, &table) {
                (Some(view), _) => &view.columns[..],
                (None, Some(table)) => table.columns(),
                (None, None) => return None,
            };
            let rowid = match (&view, &btree) {
                (Some(_), _) => None,
                (None, Some(t)) if !t.has_rowid => None,
                (None, _) => Some(
                    columns
                        .iter()
                        .find(|c| c.is_rowid_alias())
                        .map_or_else(|| "ROWID".to_string(), |c| c.name.clone()),
                ),
            };
            let own = btree.as_ref().map(|t| t.name.as_str().to_string());
            Some(Object {
                id,
                database: database.to_string(),
                name: own
                    .or_else(|| view.as_ref().map(|v| v.name.clone()))
                    .unwrap_or_else(|| name.to_ascii_lowercase()),
                columns: columns
                    .iter()
                    .map(|c| (c.name.clone(), c.hidden()))
                    .collect(),
                rowid,
                table: table.filter(|_| view.is_none()),
                view,
            })
        })
    })
}

/// The [`Rules`] of a connection, known to the dialect as long as this lives.
pub(crate) struct Handle(Rc<Rules>);

impl Handle {
    pub fn new(conn: &Arc<tc::Connection>) -> Self {
        let rules = Rc::new(Rules {
            conn: RefCell::new(Arc::downgrade(conn)),
            ..Rules::default()
        });
        CONNECTIONS.with(|c| {
            c.borrow_mut()
                .push((Arc::as_ptr(conn) as usize, Rc::clone(&rules)));
        });
        Handle(rules)
    }

    /// These are the rules of `conn` from now on, which has databases attached
    /// by the `names`; those there were.
    pub fn moved(
        &self,
        conn: &Arc<tc::Connection>,
        names: Vec<(String, String)>,
    ) -> Vec<(String, String)> {
        self.0.conn.replace(Arc::downgrade(conn));
        let before = self.0.names.replace(names);
        CONNECTIONS.with(|c| {
            for (key, rules) in c.borrow_mut().iter_mut() {
                if Rc::ptr_eq(rules, &self.0) {
                    *key = Arc::as_ptr(conn) as usize;
                }
            }
        });
        before
    }
}

impl std::ops::Deref for Handle {
    type Target = Rules;

    fn deref(&self) -> &Rules {
        &self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = CONNECTIONS.try_with(|c| {
            if let Ok(mut c) = c.try_borrow_mut() {
                c.retain(|(_, r)| !Rc::ptr_eq(r, &self.0));
            }
        });
        if self.0.other_like.get() {
            let _ = OTHER_LIKE.try_with(|n| n.set(n.get().saturating_sub(1)));
        }
    }
}

pub(crate) fn rules_of(address: usize) -> Option<Rc<Rules>> {
    CONNECTIONS.with(|c| {
        let c = c.try_borrow().ok()?;
        // The address of a connection that is closed may be in use again.
        c.iter()
            .rev()
            .find(|(a, _)| *a == address)
            .map(|(_, r)| Rc::clone(r))
    })
}

/// The rules of an engine connection of this thread.
pub(crate) fn rules(conn: &Arc<tc::Connection>) -> Option<Rc<Rules>> {
    rules_of(Arc::as_ptr(conn) as usize)
}

/// While this lives, the dialect answers by the rules of one connection.
pub(crate) struct Preparing(usize);

/// Says that `conn` prepares a statement now, or may prepare one again.
pub(crate) fn preparing(conn: &Arc<tc::Connection>) -> Preparing {
    Preparing(PREPARING.with(|p| p.replace(Arc::as_ptr(conn) as usize)))
}

impl Drop for Preparing {
    fn drop(&mut self) {
        PREPARING.with(|p| p.set(self.0));
    }
}

/// The rules of the connection that prepares or runs a statement.
pub(crate) fn current() -> Option<Rc<Rules>> {
    match PREPARING.with(Cell::get) {
        0 => None,
        address => rules_of(address),
    }
}

/// Functions the engine has beside `SQLite`'s. A name an application may use
/// for a function of its own, or look for, isn't there without one.
const NOT_IN_SQLITE: [&str; 21] = [
    "age",
    "date_add",
    "date_part",
    "date_trunc",
    "dur_ms",
    "dur_s",
    "gen_random_uuid",
    "make_date",
    "make_timestamp",
    "now",
    "regexp",
    "regexp_like",
    "regexp_replace",
    "regexp_substr",
    "to_timestamp",
    "uuid4",
    "uuid4_str",
    "uuid7",
    "uuid7_str",
    "uuid_blob",
    "uuid_str",
];

/// `sqlite3_compileoption_get()`: what holds for the engine and this crate.
pub(crate) const COMPILE_OPTIONS: [&str; 10] = [
    "ENABLE_COLUMN_METADATA",
    "ENABLE_DBSTAT_VTAB",
    "ENABLE_FTS3",
    "ENABLE_FTS4",
    "ENABLE_FTS5",
    "ENABLE_MATH_FUNCTIONS",
    "ENABLE_RTREE",
    "ENABLE_UPDATE_DELETE_LIMIT",
    "OMIT_LOAD_EXTENSION",
    "THREADSAFE=1",
];

/// `sqlite3_compileoption_used()`.
fn compile_option_used(name: &str) -> bool {
    let name = match name.get(..7) {
        Some(p) if p.eq_ignore_ascii_case("SQLITE_") => &name[7..],
        _ => name,
    };
    COMPILE_OPTIONS.iter().any(|o| {
        o.get(..name.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(name))
            && !o[name.len()..]
                .starts_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'))
    })
}

/// Turso's `SQLite` dialect, with the differences of this crate.
pub(crate) struct PhpDialect(turso_sqlite::SqliteDialect);

impl PhpDialect {
    pub const fn new() -> Self {
        PhpDialect(turso_sqlite::SqliteDialect)
    }
}

#[turso_macros::delegate(to = self.0)]
impl Dialect for PhpDialect {
    fn parse(&self, sql: &str) -> tc::Result<(Option<Cmd>, usize)> {
        let rules = current();
        if let Some(rules) = rules.as_ref().filter(|r| r.running.get()) {
            if let Some(name) = collations::lacking_in_schema(rules) {
                return Err(collations::unknown(&name));
            }
        }
        let mut read = rewrite::parse(sql, rules.as_deref())?;
        if let (Some(cmd), Some(rules)) = (&mut read.0, &rules) {
            let text = sql.get(..read.1).unwrap_or(sql);
            views::rewrite(rewrite::statement(cmd), text, rules)?;
        }
        crate::rtree::prepares(read.0.as_mut(), || rules.as_ref()?.connection());
        let opens = match &read.0 {
            Some(Cmd::Stmt(Stmt::Attach { .. })) => Opens::Attached,
            Some(Cmd::Stmt(Stmt::Vacuum { into: Some(_), .. })) => Opens::VacuumInto,
            _ => return Ok(read),
        };
        if let Some(rules) = rules {
            rules.names_file.set(Some(opens));
        }
        Ok(read)
    }

    fn compile_trigger_body(
        &self,
        trigger: &tc::schema::Trigger,
        builder: &mut tc::trigger_body::TriggerBodyBuilder<'_>,
    ) -> tc::Result<()> {
        if fts::any() {
            if let Some(trigger) = fts::with_database(trigger, builder.table_database_id()) {
                return self.0.compile_trigger_body(&trigger, builder);
            }
        }
        self.0.compile_trigger_body(trigger, builder)
    }

    fn facts(&self) -> &DialectFacts {
        const FACTS: DialectFacts = DialectFacts {
            names: NameFacts {
                // As the SQLite that C's extensions have on most systems.
                views_have_a_row_id: true,
                row_id_of_two_tables_is_missing: true,
                ..SQLITE_FACTS.names
            },
            schema: SchemaFacts {
                // Only the engine's MVCC mode reads that table, and no database is in it.
                autoincrement_has_backing_table: false,
                // What needs a malformed schema is refused (ffi.rs).
                keeps_unsound_schemas: true,
                ..SQLITE_FACTS.schema
            },
            ..SQLITE_FACTS
        };
        &FACTS
    }

    fn parse_internal(&self, sql: &str) -> tc::Result<(Option<Cmd>, usize)> {
        let mut read = rewrite::parse_stored(sql).map_err(|error| {
            // (For "malformed database schema": such a statement has no other who says it.)
            let text = error.to_string();
            match crate::messages::of_sqlite(&text, sql, None) {
                Some(own) => LimboError::ParseError(own),
                None => error,
            }
        })?;
        views::read_stored(read.0.as_mut(), sql);
        if let Some(Cmd::Stmt(stmt)) = &mut read.0 {
            crate::rtree::stored(stmt);
        }
        Ok(read)
    }

    fn parse_index_sql(&self, sql: &str) -> tc::Result<Option<Cmd>> {
        Ok(self.parse_internal(sql)?.0)
    }

    fn parse_table_sql(&self, _: &Schema, sql: &str, root_page: i64) -> tc::Result<BTreeTable> {
        reject_postgres_table_sql(sql)?;
        match collations::table(sql, root_page, self.ident_rules())? {
            Some(table) => Ok(table),
            None => BTreeTable::from_stored_sql(self, sql, root_page, false),
        }
    }

    fn parse_table_sql_ast(&self, sql: &str) -> tc::Result<Stmt> {
        reject_postgres_table_sql(sql)?;
        tc::dialect::parse_table_sql_ast(self, sql)
    }

    fn table_sql_for_replay(&self, sql: &str) -> tc::Result<String> {
        reject_postgres_table_sql(sql)?;
        tc::dialect::table_sql_for_replay(self, sql)
    }

    /// `SQLite` keeps the text as it was given, comments and all.
    fn format_table_sql(
        &self,
        input: &str,
        tbl_name: &QualifiedName,
        body: &CreateTableBody,
    ) -> tc::Result<String> {
        let text = texts::created_table(input);
        if let Some(text) = text.as_ref().filter(|text| texts::makes(text, body)) {
            return Ok(text.clone());
        }
        let own = self.0.format_table_sql(input, tbl_name, body)?;
        if let Some(text) = text.filter(|text| texts::same(text, &own)) {
            return Ok(text);
        }
        if collations::count(input) > 0 {
            return Err(collations::unsupported());
        }
        Ok(own)
    }

    fn catalog(&self) -> &dyn Catalog {
        &views::PhpCatalog
    }

    fn tables(&self) -> tc::Result<&'static [(Arc<str>, Arc<Table>)]> {
        pragmas::tables()
    }

    fn resolve_function(&self, name: &str, arg_count: usize) -> tc::Result<Option<Func>> {
        let rules = current();
        if rules
            .as_ref()
            .is_some_and(|r| r.function(name, arg_count).is_some())
        {
            return Ok(None);
        }
        if let Some(name) = crate::rtree::resolve(name, arg_count) {
            return Ok(Some(own(name)));
        }
        for known in fts::FUNCTIONS {
            if name.eq_ignore_ascii_case(known) {
                return Ok(Some(own(known)));
            }
        }
        if name.eq_ignore_ascii_case(views::KEEP)
            && current().is_some_and(|r| r.has_installed.get())
        {
            return Ok(Some(own(views::KEEP)));
        }
        // (`sqlite3_overload_function()`)
        let is_of_search = match name.to_ascii_lowercase().as_str() {
            "offsets" | "optimize" => arg_count == 1,
            "matchinfo" => matches!(arg_count, 1 | 2),
            "snippet" | "highlight" | "bm25" => true,
            _ => false,
        };
        if is_of_search && rules.as_ref().is_none_or(|r| !r.has_function(name)) {
            return Ok(Some(own(&format!("{}{}", fts::OUTSIDE, name))));
        }
        let of_ours = match arg_count {
            1 => [
                "sqlite_compileoption_used",
                "sqlite_compileoption_get",
                "__ferric_cast_text",
                "__ferric_blob_to_text",
                "__ferric_text_to_blob",
            ]
            .into_iter()
            .find(|n| name.eq_ignore_ascii_case(n)),
            2 => ["match", "__ferric_concat"]
                .into_iter()
                .find(|n| name.eq_ignore_ascii_case(n)),
            3 => ["match", "__ferric_canon"]
                .into_iter()
                .find(|n| name.eq_ignore_ascii_case(n)),
            _ => None,
        };
        if let Some(name) = of_ours {
            return Ok(Some(own(name)));
        }
        let own = rules.as_ref().is_some_and(|r| r.has_function(name));
        if rules.is_some() && !own && NOT_IN_SQLITE.iter().any(|n| name.eq_ignore_ascii_case(n)) {
            return Err(LimboError::ParseError(format!("no such function: {name}")));
        }
        self.0.resolve_function(name, arg_count)
    }

    fn call_scalar(
        &self,
        context: &ScalarFuncContext<'_>,
        func: &ScalarFunc,
        args: &[tc::Register],
    ) -> tc::Result<tc::Value> {
        if matches!(func, ScalarFunc::Like | ScalarFunc::Glob) {
            if let Some(value) = like(context.connection, func, args)? {
                return Ok(value);
            }
            return self.0.call_scalar(context, func, args);
        }
        // Handle `hex()`, `length()`, and `octet_length()` with raw-byte PUA
        // escapes and `PRAGMA encoding = 'UTF-16le' | 'UTF-16be'`.
        if args.len() == 1 {
            if let tc::Value::Text(t) = args[0].get_value() {
                let s = t.as_str();
                match func {
                    ScalarFunc::Hex => {
                        let enc = rules(context.connection)
                            .map_or(rawtext::DbEncoding::Utf8, |r| r.encoding());
                        if enc != rawtext::DbEncoding::Utf8
                            || rawtext::has_sentinel_bytes(s.as_bytes())
                        {
                            return Ok(tc::Value::build_text(rawtext::hex_of_text(s, enc)));
                        }
                    }
                    ScalarFunc::Length if rawtext::has_sentinel_bytes(s.as_bytes()) => {
                        return Ok(tc::Value::from_i64(rawtext::char_len(s)));
                    }
                    ScalarFunc::OctetLength if rawtext::has_sentinel_bytes(s.as_bytes()) => {
                        return Ok(tc::Value::from_i64(
                            i64::try_from(rawtext::decode_str(s).len()).unwrap_or(i64::MAX),
                        ));
                    }
                    _ => {}
                }
            }
        }
        // Coerce non-UTF-8 BLOB arguments of string functions losslessly into
        // PUA-encoded TEXT so Turso doesn't replace invalid bytes with U+FFFD.
        let coerces_blob = matches!(
            func,
            ScalarFunc::Replace
                | ScalarFunc::Trim
                | ScalarFunc::LTrim
                | ScalarFunc::RTrim
                | ScalarFunc::Upper
                | ScalarFunc::Lower
                | ScalarFunc::Printf
                | ScalarFunc::Instr
                | ScalarFunc::Concat
                | ScalarFunc::ConcatWs
        );
        let converted: Option<Vec<tc::Register>> = if coerces_blob
            && args.iter().any(|r| {
                matches!(r.get_value(), tc::Value::Blob(b) if std::str::from_utf8(b).is_err() || rawtext::has_sentinel_bytes(b))
            }) {
            Some(
                args.iter()
                    .map(|r| match r.get_value() {
                        tc::Value::Blob(b)
                            if std::str::from_utf8(b).is_err() || rawtext::has_sentinel_bytes(b) =>
                        {
                            tc::Register::Value(tc::Value::build_text(
                                rawtext::encode_bytes(b).into_owned(),
                            ))
                        }
                        other => tc::Register::Value(other.clone()),
                    })
                    .collect(),
            )
        } else {
            None
        };
        let args = converted.as_deref().unwrap_or(args);
        let is_raw = |r: &tc::Register| match r.get_value() {
            tc::Value::Text(t) => rawtext::has_sentinel_bytes(t.as_str().as_bytes()),
            _ => false,
        };
        let raw = args.iter().any(is_raw);
        if raw {
            if let Some(value) = raw_scalar(func, args) {
                return Ok(value);
            }
        }
        self.0.call_scalar(context, func, args)
    }
}

/// A scalar function of this crate, by its name: [`call`] runs it.
#[derive(Debug, Clone)]
struct Own(Arc<str>, Kind);

/// Those that are called for each row of ordinary queries.
#[derive(Clone, Copy, Debug)]
enum Kind {
    CastText,
    BlobToText,
    TextToBlob,
    Concat,
    Other,
}

/// What the functions of these kinds make of their arguments.
fn of_kind(kind: Kind, args: &[tc::Register]) -> Option<tc::Value> {
    use tc::Value;
    Some(match (kind, args) {
        (Kind::CastText, [v]) => match v.get_value() {
            Value::Blob(b) => Value::build_text(rawtext::encode_bytes(b).into_owned()),
            known @ (Value::Null | Value::Text(_)) => known.clone(),
            other => Value::build_text(other.to_string()),
        },
        (Kind::BlobToText, [v]) => match v.get_value() {
            Value::Blob(b) => Value::build_text(rawtext::encode_bytes(b).into_owned()),
            other => other.clone(),
        },
        (Kind::TextToBlob, [v]) => match v.get_value() {
            Value::Text(t) if rawtext::has_sentinel_bytes(t.as_str().as_bytes()) => {
                Value::Blob(rawtext::decode_str(t.as_str()).into_owned())
            }
            other => other.clone(),
        },
        (Kind::Concat, [a, b]) => concat(a.get_value(), b.get_value()),
        _ => return None,
    })
}

/// `a || b`
fn concat(a: &tc::Value, b: &tc::Value) -> tc::Value {
    use std::fmt::Write;
    use tc::Value;
    if matches!(a, Value::Null) || matches!(b, Value::Null) {
        return Value::Null;
    }
    let known = |v: &Value| match v {
        Value::Text(t) => t.as_str().len(),
        Value::Blob(b) => b.len(),
        _ => 20,
    };
    let mut out = String::with_capacity(known(a) + known(b));
    let mut is_raw = false;
    let mut ends = [0; 2];
    for (v, end) in [a, b].into_iter().zip(&mut ends) {
        match v {
            Value::Text(t) => out.push_str(t.as_str()),
            Value::Blob(bytes) => out.push_str(&rawtext::encode_bytes(bytes)),
            other => {
                let _ = write!(out, "{other}");
            }
        }
        *end = out.len();
        is_raw |= !matches!(v, Value::Numeric(_));
    }
    // Bytes that are no character on either side may be one together.
    if is_raw && rawtext::has_sentinel_bytes(out.as_bytes()) {
        let (a, b) = out.split_at(ends[0]);
        let both = [rawtext::decode_str(a), rawtext::decode_str(b)].concat();
        return Value::build_text(rawtext::encode_bytes(&both).into_owned());
    }
    Value::build_text(out)
}

impl ScalarFunction for Own {
    type Call = Self;

    fn create_call(&self) -> tc::Result<Self> {
        Ok(self.clone())
    }

    fn at_once(
        &self,
        context: &ScalarFuncContext<'_>,
        args: &[tc::Register],
    ) -> Option<tc::Result<tc::Value>> {
        let known = of_kind(self.1, args).map(Ok);
        known.or_else(|| {
            let args: Vec<tc::Value> = args.iter().map(|r| r.get_value().clone()).collect();
            Some(call(context.connection, &self.0, &args))
        })
    }
}

impl ScalarCall for Own {
    type Output = tc::Value;

    fn step(
        &mut self,
        context: &ScalarFuncContext<'_>,
        args: &[tc::Register],
    ) -> tc::types::IOResultOr<tc::Value> {
        let args: Vec<tc::Value> = args.iter().map(|r| r.get_value().clone()).collect();
        Ok(tc::IOResult::Done(call(
            context.connection,
            &self.0,
            &args,
        )?))
    }
}

/// The function `name` of this crate as the engine calls it.
pub(crate) fn own(name: &str) -> Func {
    let kind = match name {
        "__ferric_cast_text" => Kind::CastText,
        "__ferric_blob_to_text" => Kind::BlobToText,
        "__ferric_text_to_blob" => Kind::TextToBlob,
        "__ferric_concat" => Kind::Concat,
        _ => Kind::Other,
    };
    Func::External(Arc::new(ExternalFunc {
        name: name.to_string(),
        func: ExtFunc::NativeScalar {
            arity: FunctionArity::Variadic,
            // (Those of R*Tree tables write, so none may run twice for a row.)
            deterministic: !name.contains("rtree"),
            return_type: None,
            function: Arc::new(Own(Arc::from(name), kind)),
        },
    }))
}

/// Calls the function `name` of this crate ([`own`]).
fn call(conn: &tc::Connection, name: &str, args: &[tc::Value]) -> tc::Result<tc::Value> {
    if name.contains("rtree") {
        let own = rules_of(std::ptr::from_ref(conn) as usize).and_then(|r| r.connection());
        if let Some(done) = own.and_then(|conn| crate::rtree::call(&conn, name, args)) {
            return done;
        }
    }
    if fts::FUNCTIONS.contains(&name) {
        let own = rules_of(std::ptr::from_ref(conn) as usize).and_then(|r| r.connection());
        if let Some(done) = own.and_then(|conn| fts::call(&conn, name, args)) {
            return done;
        }
    }
    match (name, args) {
        (views::KEEP, row) => {
            if let Some(rules) = current() {
                rules.returned.borrow_mut().push(row.to_vec());
                rules.returned_count.set(rules.returned_count.get() + 1);
            }
            Ok(tc::Value::Null)
        }
        (name, _) if name.starts_with(fts::OUTSIDE) => Err(LimboError::SqlError(format!(
            "unable to use function {} in the requested context",
            &name[fts::OUTSIDE.len()..]
        ))),
        ("match", _) => Err(LimboError::SqlError(
            "unable to use function MATCH in the requested context".to_string(),
        )),
        ("__ferric_canon", [slot, coll, val]) => {
            let slot = slot.as_int().unwrap_or(0);
            let coll = coll.to_string();
            match val {
                tc::Value::Text(t) => {
                    let out = rules_of(std::ptr::from_ref(conn) as usize).map_or_else(
                        || t.to_string(),
                        |r| r.canonicalize_text(slot, &coll, t.as_str()),
                    );
                    Ok(tc::Value::build_text(out))
                }
                other => Ok(other.clone()),
            }
        }
        ("sqlite_compileoption_used" | "sqlite_compileoption_get", [tc::Value::Null]) => {
            Ok(tc::Value::Null)
        }
        ("sqlite_compileoption_used", [option]) => Ok(tc::Value::from_i64(i64::from(
            compile_option_used(&option.to_string()),
        ))),
        ("sqlite_compileoption_get", [n]) => Ok(n
            .to_string()
            .parse::<usize>()
            .ok()
            .and_then(|n| COMPILE_OPTIONS.get(n))
            .map_or(tc::Value::Null, |o| tc::Value::build_text((*o).to_string()))),
        _ => Err(LimboError::ParseError(format!("no such function: {name}"))),
    }
}

/// `likeFunc()` where it isn't the engine's: `like()` or `glob()` is the
/// application's, letters have a case, or a text isn't UTF-8. `None` for others,
/// after one look at each text: nearly all are ASCII and have their answer here.
fn like(
    conn: &Arc<tc::Connection>,
    func: &ScalarFunc,
    args: &[tc::Register],
) -> tc::Result<Option<tc::Value>> {
    let like = matches!(func, ScalarFunc::Like);
    let mut any_case = like;
    if OTHER_LIKE.with(Cell::get) > 0 {
        if let Some(rules) = rules(conn) {
            if let Some(all) = rules.function(if like { "like" } else { "glob" }, args.len()) {
                return call_function(&all, args.iter().map(tc::Register::get_value)).map(Some);
            }
            any_case = like && !rules.case_sensitive_like.get();
        }
    }
    let engines = any_case == like;
    if let ([pattern, text], true) = (args, engines) {
        if let (tc::Value::Text(pattern), tc::Value::Text(text)) =
            (pattern.get_value(), text.get_value())
        {
            let (pattern, text) = (pattern.as_str(), text.as_str());
            let found = if like {
                tc::Value::exec_like_ascii(pattern, text)?
            } else {
                tc::Value::exec_glob_ascii(pattern, text)?
            };
            if let Some(found) = found {
                return Ok(Some(tc::Value::from_i64(found.into())));
            }
        }
    }
    let is_raw = |r: &tc::Register| match r.get_value() {
        tc::Value::Text(t) => rawtext::has_sentinel_bytes(t.as_str().as_bytes()),
        tc::Value::Blob(b) => std::str::from_utf8(b).is_err() || rawtext::has_sentinel_bytes(b),
        _ => false,
    };
    if engines && !args.iter().any(is_raw) {
        return Ok(None);
    }
    like_of_characters(args, like, any_case).map(Some)
}

/// `likeFunc()`, character by character as `SQLite` reads them.
#[cold]
fn like_of_characters(args: &[tc::Register], like: bool, any_case: bool) -> tc::Result<tc::Value> {
    /// `SQLITE_MAX_LIKE_PATTERN_LENGTH`.
    const MAX_PATTERN: usize = 50_000;
    let error = |m: &str| Err(LimboError::SqlError(m.to_string()));
    let bytes = |i: usize| match args.get(i)?.get_value() {
        tc::Value::Null => None,
        tc::Value::Text(t) => Some(rawtext::decode_str(t.as_str()).into_owned()),
        tc::Value::Blob(b) => Some(b.clone()),
        v @ tc::Value::Numeric(_) => Some(v.to_string().into_bytes()),
    };
    let pattern = bytes(0);
    if pattern.as_ref().is_some_and(|p| p.len() > MAX_PATTERN) {
        return error("LIKE or GLOB pattern too complex");
    }
    let kind = if like {
        let escape = match args.len() {
            0..=2 => None,
            _ => match bytes(2).map(|e| rawtext::code_points(&e)).as_deref() {
                None => return Ok(tc::Value::Null),
                Some([c]) => Some(*c),
                Some(_) => return error("ESCAPE expression must be a single character"),
            },
        };
        rawtext::Pattern::Like { any_case, escape }
    } else {
        rawtext::Pattern::Glob
    };
    let (Some(pattern), Some(text)) = (pattern, bytes(1)) else {
        return Ok(tc::Value::Null);
    };
    let [pattern, text] = [pattern, text].map(|raw| rawtext::code_points(&raw));
    let found = rawtext::matches(&pattern, &text, kind);
    Ok(tc::Value::from_i64(found.into()))
}

/// The functions that go by the characters of a text, for one whose bytes are
/// not UTF-8. `None` for others, and for arguments that the engine converts.
fn raw_scalar(func: &ScalarFunc, args: &[tc::Register]) -> Option<tc::Value> {
    let raw = |i: usize| match args.get(i)?.get_value() {
        tc::Value::Text(t) => Some(rawtext::decode_str(t.as_str())),
        _ => None,
    };
    let text = |raw: &[u8]| tc::Value::build_text(rawtext::encode_bytes(raw).into_owned());
    Some(match (func, args.len()) {
        (ScalarFunc::Substr | ScalarFunc::Substring, 2 | 3) => {
            let length = match args.get(2) {
                Some(length) => Some(length.get_value().as_int()?),
                None => None,
            };
            text(rawtext::substr(
                &raw(0)?,
                args[1].get_value().as_int()?,
                length,
            ))
        }
        (ScalarFunc::Instr, 2) => tc::Value::from_i64(rawtext::instr(&raw(0)?, &raw(1)?)),
        (ScalarFunc::Replace, 3) => text(&rawtext::replace(&raw(0)?, &raw(1)?, &raw(2)?)),
        (ScalarFunc::Unicode, 1) => match rawtext::code_points(&raw(0)?).first() {
            Some(&c) => tc::Value::from_i64(i64::from(c)),
            None => tc::Value::Null,
        },
        (ScalarFunc::Trim, 2) => text(rawtext::trim(&raw(0)?, &raw(1)?, true, true)),
        (ScalarFunc::LTrim, 2) => text(rawtext::trim(&raw(0)?, &raw(1)?, true, false)),
        (ScalarFunc::RTrim, 2) => text(rawtext::trim(&raw(0)?, &raw(1)?, false, true)),
        _ => return None,
    })
}

/// `PRAGMA`'s table-valued function `name` for one object of a database.
pub(crate) fn pragma_query(name: &str, arg: Option<&str>, schema: Option<&str>) -> String {
    let literal = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let columns = pragmas::columns(name)
        .iter()
        .map(|c| format!("{0} AS {0}", quoted(c)))
        .collect::<Vec<_>>()
        .join(", ");
    let args = match (arg, schema) {
        (None, None) => String::new(),
        (Some(arg), None) => literal(arg),
        (arg, Some(schema)) => {
            let arg = arg.map_or("NULL".to_string(), literal);
            format!("{arg}, {}", literal(schema))
        }
    };
    format!("SELECT {columns} FROM pragma_{name}({args})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn like_with_case() {
        // php8.5 after `pragma case_sensitive_like = 1`.
        for (text, pattern, escape, want) in [
            ("a", "A", None, false),
            ("a", "a", None, true),
            ("abcabd", "%ab_", None, true),
            ("abc", "%c%", None, true),
            ("abc", "a%b", None, false),
            ("", "%", None, true),
            ("", "_", None, false),
            ("a%c", "a!%c", Some("!"), true),
            ("abc", "a!%c", Some("!"), false),
            ("a", "a!", Some("!"), false),
            ("é", "_", None, true),
        ] {
            let args: Vec<tc::Register> = [Some(pattern), Some(text), escape]
                .into_iter()
                .flatten()
                .map(|t| tc::Register::Value(tc::Value::build_text(t)))
                .collect();
            assert_eq!(
                like_of_characters(&args, true, false).expect("LIKE"),
                tc::Value::from_i64(want.into()),
                "{text} {pattern}"
            );
        }
    }

    #[test]
    fn compile_options() {
        assert!(compile_option_used("THREADSAFE"));
        assert!(compile_option_used("sqlite_threadsafe=1"));
        assert!(!compile_option_used("THREADS"));
        assert!(compile_option_used("ENABLE_FTS5"));
        assert!(!compile_option_used("ENABLE_GEOPOLY"));
        assert!(COMPILE_OPTIONS.windows(2).all(|w| w[0] < w[1]));
    }
}
