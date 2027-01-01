// Derived from SQLite 3.46.1 ext/rtree/rtree.c, which is in the public domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! R*Tree tables (`rtree`, `rtree_i32`) in `SQLite`'s own format.
//!
//! `t_node(nodeno, data)` holds the nodes, `t_rowid(rowid, nodeno, a0..)` the
//! leaf of each entry and its auxiliary columns, `t_parent(nodeno, parentnode)`
//! the parent of each node but the root, which is node 1. A node is its depth
//! (the root's only) and its number of cells, both in two bytes, then the
//! cells: a rowid or the number of a node in eight bytes, and the coordinates
//! in four bytes each, all big-endian.
//!
//! Reading is a virtual table of the engine ([`Module`]). Its writes can't be
//! used: they know only tables this connection created, none in a trigger and
//! no conflict clause. [`crate::rtree_sql`] turns them into statements on
//! `t_rowid` that call [`put`], [`mov`] and [`del`].

use crate::compat::{quoted, tokens};
use crate::dialect::{find, find_all};
use crate::ffi::step_blocking;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::hash::{BuildHasher, RandomState};
use std::num::NonZero;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use turso_core as tc;
use turso_core::ast::{AlterTableBody, Cmd, Name, Stmt};
use turso_core::native_ext::{
    ConstraintInfo, ConstraintUsage, IndexInfo, OrderByInfo, VirtualTable, VirtualTableCursor,
    VirtualTableModule,
};
use turso_core::schema::Table;
use turso_core::types::{IOResult, IOResultOr};
use turso_core::{
    Connection, ErrorAction, LimboError, LoadQuery, LoadStep, NamespaceId, SchemaLoad, Value,
};
use turso_ext::{ConstraintOp, ResultCode};

/// The hidden column that has the number of the table, which is in its type
/// and in the last argument of the module: that isn't told the table's name.
pub(crate) const MARK: &str = "\u{1}rtree";
const MAX_DEPTH: usize = 40;
const MAX_CELLS: usize = 51;

pub(crate) fn is_module(name: &str) -> bool {
    name.eq_ignore_ascii_case("rtree") || name.eq_ignore_ascii_case("rtree_i32")
}

/// An R*Tree table as a statement needs it.
#[derive(Clone, Default)]
pub(crate) struct Target {
    /// See [`MARK`].
    pub number: u64,
    pub name: String,
    pub columns: Vec<String>,
    /// How many of the columns, after the id, are coordinates.
    pub coords: usize,
    /// Whether these are integers.
    pub int: bool,
    /// Whether it has no nodes: see [`is_old`].
    pub is_old: bool,
    /// It is a full-text table, which a trigger writes to in its own way.
    pub fts: Option<Arc<crate::vtabs::VTabMeta>>,
}

thread_local! {
    /// How the engine reads the texts of triggers now.
    static READS: RefCell<Reads> = const { RefCell::new(Reads::Texts) };
    /// The conflict clause of the statement that runs: the statements of the
    /// triggers it fires follow that, not their own.
    static OUTER: std::cell::Cell<Option<Conflict>> = const { std::cell::Cell::new(None) };
    /// How many entries the UPDATE that runs has moved, without those its
    /// triggers move.
    static MOVED: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
}

/// R*Tree tables by their lower-case names: those a trigger in a database can
/// write to, and those one of `temp` can.
type Writable = [HashMap<String, Target>; 2];

/// What for the engine reads the text of a trigger. The statements in it that
/// write to an R*Tree table are rewritten ([`stored`]), and nothing of that may
/// get into the file: `ALTER TABLE` makes its texts from what it reads.
enum Reads {
    /// Nobody has said: the text is read as it is.
    Texts,
    /// To run it.
    ToRun(Writable),
    /// To give a column another name in it: see [`crate::rtree_sql::stand_in`].
    ToRename(Writable),
}

/// The number the last table got.
static LAST: AtomicU64 = AtomicU64::new(0);

/// Whether a column is the hidden one of an R*Tree table.
pub(crate) fn is_mark(column: &tc::schema::Column) -> bool {
    column.name == MARK
}

/// Whether `func` is `rtreecheck()`.
pub(crate) fn reads(func: &tc::function::FuncCtx) -> bool {
    matches!(&func.func, tc::Func::External(own) if own.name == "rtreecheck")
}

/// Whether an R*Tree or a full-text table was seen.
pub(crate) fn any() -> bool {
    LAST.load(Relaxed) > 0 || crate::fts::any()
}

/// The tables for the triggers of the database `of`.
fn writable(conn: &Arc<Connection>, of: usize) -> Writable {
    [of, tc::TEMP_DB_ID].map(|of| {
        // Those of `temp` find a table as a statement does.
        let mut all: HashMap<String, Option<Target>> = HashMap::new();
        find_all(conn, None, |id, _| {
            if id == of || of == tc::TEMP_DB_ID {
                conn.with_schema(id, |schema| {
                    for table in schema.tables(NamespaceId::ROOT) {
                        let name = table.legacy_name_ref().to_ascii_lowercase();
                        all.entry(name).or_insert_with(|| target(table));
                    }
                    for (name, target) in crate::fts::targets(schema) {
                        all.insert(name, Some(target));
                    }
                });
            }
            None::<()>
        });
        let all = all.into_iter();
        all.filter_map(|(name, t)| Some((name, t?))).collect()
    })
}

/// From now on the engine reads the texts of triggers to run those of the
/// database `of`, or, with none, as they are. The program of a statement says
/// it itself ([`crate::rtree_sql::reads_triggers`]): others can be prepared
/// between its preparation and its run.
pub(crate) fn reads_triggers(of: Option<(&Arc<Connection>, usize)>) {
    READS.set(of.map_or(Reads::Texts, |(conn, of)| Reads::ToRun(writable(conn, of))));
}

/// A statement is prepared. `ALTER TABLE .. RENAME COLUMN` makes its texts then.
pub(crate) fn prepares(stmt: Option<&mut Cmd>, conn: impl FnOnce() -> Option<Arc<Connection>>) {
    reads_triggers(None);
    if let Some(Stmt::AlterTable(alter)) = stmt.map(crate::rewrite::statement) {
        if any() && matches!(alter.body, AlterTableBody::RenameColumn { .. }) {
            let database = alter.name.namespace.as_ref().map(Name::as_str);
            let found = conn().and_then(|conn| {
                let table = find(&conn, database, alter.name.name.as_str())?;
                Some(writable(&conn, table.id))
            });
            READS.set(found.map_or(Reads::Texts, Reads::ToRename));
        }
    }
}

/// Looks at a text of the schema: numbers an R*Tree table, and changes the
/// statements of a trigger that write to one, if they are read for that.
pub(crate) fn stored(stmt: &mut Stmt) {
    match stmt {
        Stmt::CreateVirtualTable(t) if is_module(t.module_name.as_str()) => {
            let number = LAST.fetch_add(1, Relaxed) + 1;
            t.args.push(format!("{MARK}{number}"));
        }
        Stmt::CreateTrigger {
            commands,
            when_clause,
            temporary,
            ..
        } => READS.with_borrow(|reads| {
            let (change, writable): (fn(&mut _, Option<Target>), _) = match reads {
                Reads::Texts => return,
                Reads::ToRun(all) => (crate::rtree_sql::command, all),
                Reads::ToRename(all) => (crate::rtree_sql::stand_in, all),
            };
            let writable = &writable[usize::from(*temporary)];
            let of_fts = writable
                .iter()
                .filter_map(|(name, target)| Some((name.clone(), target.fts.as_ref()?.clone())));
            let reading = crate::vtabs::Reading::begin(of_fts.collect());
            if matches!(reads, Reads::ToRun(_)) {
                reading.change_reads(commands, when_clause.as_deref_mut());
            }
            for command in commands {
                let target = crate::rtree_sql::written(command);
                let target = target.and_then(|name| writable.get(&name).cloned());
                change(command, target);
            }
        }),
        _ => {}
    }
}

/// The last step of reading a whole schema: the triggers in it are to be run. A
/// trigger may be read before the table it writes to, so this needs them all.
pub(crate) struct Triggers;

impl LoadStep for Triggers {
    fn next_query(&mut self, load: &mut SchemaLoad) -> tc::Result<Option<LoadQuery>> {
        if !any() {
            return Ok(None);
        }
        let tables = load.schema().tables(NamespaceId::ROOT);
        let targets = tables.filter_map(|t| target(t));
        let targets = targets.map(|t| (t.name.to_ascii_lowercase(), t));
        let targets: HashMap<_, _> = targets.chain(crate::fts::targets(load.schema())).collect();
        // An older text may have been read for another schema.
        let is_ours = |name: &str| {
            name.ends_with("_rowid") || name.ends_with("_content") || targets.contains_key(name)
        };
        let of_fts = targets
            .iter()
            .filter_map(|(name, target)| Some((name.clone(), target.fts.as_ref()?.clone())));
        let of_fts: HashMap<_, _> = of_fts.collect();
        let fts: Vec<String> = of_fts.keys().cloned().collect();
        let names_fts = |sql: &str| {
            let sql = sql.to_ascii_lowercase();
            fts.iter().any(|name| sql.contains(name.as_str()))
        };
        let reading = crate::vtabs::Reading::begin(of_fts);
        for trigger in load.schema_mut()?.triggers_mut(NamespaceId::ROOT) {
            let mut written = trigger
                .commands
                .iter()
                .filter_map(crate::rtree_sql::written);
            if !written.any(|name| is_ours(&name)) && !names_fts(&trigger.sql) {
                continue;
            }
            let read = turso_parser::parser::Parser::new(trigger.sql.as_bytes()).next();
            if let Some(Ok(Cmd::Stmt(Stmt::CreateTrigger {
                mut commands,
                mut when_clause,
                ..
            }))) = read
            {
                reading.change_reads(&mut commands, when_clause.as_deref_mut());
                for command in &mut commands {
                    let target = crate::rtree_sql::written(command);
                    let target = target.and_then(|name| targets.get(&name).cloned());
                    crate::rtree_sql::command(command, target);
                }
                let trigger = Arc::make_mut(trigger);
                (trigger.commands, trigger.when_clause) = (commands, when_clause.map(|w| *w));
            }
        }
        Ok(None)
    }

    fn row(&mut self, _: &mut SchemaLoad, _: &tc::Row) -> tc::Result<()> {
        Ok(())
    }
}

/// The columns the arguments of the module name, and how many are coordinates.
pub(crate) fn columns(args: &[String]) -> Result<(Vec<String>, usize), String> {
    let error = |what: &str| Err(format!("{what} for an rtree table"));
    if args.len() < 3 {
        return error("Too few columns");
    }
    if args.len() > 100 {
        return error("Too many columns");
    }
    let mut names = Vec::new();
    let mut coords = 0;
    for (i, arg) in args.iter().enumerate() {
        let arg = arg.trim();
        let (auxiliary, arg) = match arg.strip_prefix('+') {
            Some(rest) if i > 0 => (true, rest),
            _ => (false, arg),
        };
        if i > 0 && !auxiliary {
            if names.len() > coords + 1 {
                return Err("Auxiliary rtree columns must be last".to_string());
            }
            coords += 1;
        }
        let first = tokens(arg.as_bytes()).first().copied();
        names.push(first.map_or(String::new(), |t| t.name(arg.as_bytes())));
    }
    match coords {
        0 => error("Too few columns"),
        11.. => error("Too many columns"),
        _ if coords % 2 == 1 => error("Wrong number of columns"),
        _ => Ok((names, coords)),
    }
}

/// The statements that make the tables of a new R*Tree table.
pub(crate) fn create(prefix: &str, name: &str, args: &[String], page: usize) -> Vec<String> {
    let (names, coords) = columns(args).unwrap_or_default();
    let table = |of: &str| format!("{prefix}{}", quoted(&format!("{name}_{of}")));
    let auxiliary: String = (0..names.len().saturating_sub(1 + coords))
        .map(|i| format!(",a{i}"))
        .collect();
    let size = (page - 64).min(4 + MAX_CELLS * (8 + 4 * coords));
    vec![
        format!(
            "CREATE TABLE {}(rowid INTEGER PRIMARY KEY,nodeno{auxiliary})",
            table("rowid")
        ),
        format!(
            "CREATE TABLE {}(nodeno INTEGER PRIMARY KEY,data)",
            table("node")
        ),
        format!(
            "CREATE TABLE {}(nodeno INTEGER PRIMARY KEY,parentnode)",
            table("parent")
        ),
        format!("INSERT INTO {}VALUES(1,zeroblob({size}))", table("node")),
    ]
}

/// Where an R*Tree table is.
#[derive(Clone)]
struct Place {
    number: u64,
    database: String,
    target: Target,
    /// Its database's schema when it was looked up, and `main`'s, which the
    /// engine compares too before it runs a statement on a table in `temp`.
    version: (usize, u32, u32),
}

fn target(table: &Table) -> Option<Target> {
    let Table::Virtual(table) = table else {
        return None;
    };
    let (last, own) = table.columns.split_last()?;
    if !is_mark(last) {
        return None;
    }
    let columns = own.iter().map(|c| c.name.clone());
    Some(Target {
        number: last.ty_str.strip_prefix(['n', 'N'])?.parse().ok()?,
        name: Table::Virtual(Arc::clone(table)).legacy_name(),
        columns: columns.collect(),
        coords: own[1..].iter().filter(|c| !c.ty_str.is_empty()).count(),
        int: own.get(1)?.ty_str.eq_ignore_ascii_case("INT"),
        is_old: false,
        fts: None,
    })
}

/// The name of `table` in lower case, if it is an R*Tree.
pub(crate) fn name_of(table: &Arc<tc::vtab::VirtualTable>) -> Option<String> {
    let is = table.columns.iter().any(is_mark);
    let name = || Table::Virtual(Arc::clone(table)).legacy_name();
    is.then(|| name().to_ascii_lowercase())
}

fn place(conn: &Connection, id: usize, database: &str, table: &Table) -> Option<Place> {
    let mut target = target(table)?;
    let main = conn.with_schema(tc::MAIN_DB_ID, |s| s.schema_version);
    let version = conn.with_schema(id, |s| {
        let nodes = s.get_btree_table(NamespaceId::ROOT, &format!("{}_node", target.name));
        target.is_old = nodes.is_none();
        s.schema_version
    });
    Some(Place {
        database: database.to_string(),
        number: target.number,
        target,
        version: (id, version, main),
    })
}

/// The R*Tree table `name` stands for in a statement.
pub(crate) fn named(
    conn: &Arc<Connection>,
    database: Option<&str>,
    name: &str,
) -> Option<(String, Target)> {
    let place = named_place(conn, database, name)?;
    Some((place.database, place.target))
}

fn named_place(conn: &Arc<Connection>, database: Option<&str>, name: &str) -> Option<Place> {
    find_all(conn, database, |id, database| {
        let table = conn.with_schema(id, |s| s.get_table(NamespaceId::ROOT, name))?;
        Some(place(conn, id, database, &table))
    })?
}

fn places(conn: &Connection, id: usize, database: &str) -> Vec<Place> {
    let tables: Vec<_> = conn.with_schema(id, |s| s.tables(NamespaceId::ROOT).cloned().collect());
    tables
        .iter()
        .filter_map(|t| place(conn, id, database, t))
        .collect()
}

/// Every R*Tree table, or those of one database, as database and name.
pub(crate) fn all(conn: &Arc<Connection>, database: Option<&str>) -> Vec<(String, String)> {
    let mut found = Vec::new();
    find_all(conn, database, |id, database| {
        let places = places(conn, id, database).into_iter();
        found.extend(places.map(|p| (p.database, p.target.name)));
        None::<()>
    });
    found.sort();
    found
}

/// Builds before the tables were in `SQLite`'s format kept the rows in
/// `t_rowid`.
pub(crate) fn is_old(name: &str) -> LimboError {
    LimboError::SqlError(format!(
        "rtree table {name} was made by an older build: read it from {name}_rowid, \
         then drop and create it again"
    ))
}

/// (Not `LimboError::TableLocked`: after that the engine undoes nothing.)
pub(crate) const LOCKED: &str = "database table is locked";

fn locked() -> LimboError {
    LimboError::SqlError(LOCKED.to_string())
}

fn corrupt() -> LimboError {
    LimboError::Corrupt("database disk image is malformed".to_string())
}

/// The statements on the tables of an R*Tree table.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Sql {
    ReadNode,
    WriteNode,
    LastNode,
    DropNode,
    ReadRow,
    NodeOfRow,
    LastRow,
    AddRow,
    MoveRow,
    DropRow,
    Parent,
    SetParent,
    DropParent,
}

/// The tables an R*Tree table keeps its data in.
struct Shadow {
    conn: Arc<Connection>,
    place: Place,
    node_size: usize,
    /// (In a `Mutex`: a cursor has to be `Sync`.)
    statements: Mutex<HashMap<Sql, Kept>>,
}

/// A statement of ours that stays prepared. The engine takes a connection for
/// nested, which ends no transaction, as long as such a statement exists: this
/// one only counts while [`nested`] runs it.
pub(crate) struct Kept(Arc<Connection>, pub tc::Statement);

impl Kept {
    pub fn new(conn: &Arc<Connection>, sql: &str) -> tc::Result<Self> {
        let stmt = conn.prepare_internal(sql)?;
        conn.end_nested();
        Ok(Kept(Arc::clone(conn), stmt))
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        // What the statement takes back when it is dropped next.
        self.0.start_nested();
    }
}

thread_local! {
    /// Those no cursor and no function uses now, with their statements.
    static IDLE: RefCell<Vec<Shadow>> = const { RefCell::new(Vec::new()) };
}

/// Forgets what was kept for a connection.
pub(crate) fn closed(conn: &Arc<Connection>) {
    forget(|s| Arc::ptr_eq(&s.conn, conn));
}

fn forget(gone: impl Fn(&Shadow) -> bool) {
    // (At the end of a thread the list may be gone, and nothing is dropped
    // while it is borrowed.)
    let _ = IDLE.try_with(|idle| {
        let (gone, kept): (Vec<_>, _) = idle.take().into_iter().partition(gone);
        idle.replace(kept);
        drop(gone);
    });
}

/// Runs `f`, whose statements belong to the one that runs.
pub(crate) fn nested<T>(conn: &Connection, f: impl FnOnce() -> T) -> T {
    conn.start_nested();
    let done = f();
    conn.end_nested();
    done
}

impl Shadow {
    fn open(conn: &Arc<Connection>, number: u64) -> tc::Result<Self> {
        let fresh = |s: &Shadow| {
            let (id, version, main) = s.place.version;
            let now = |id| conn.with_schema(id, |s| s.schema_version);
            now(id) == version && now(tc::MAIN_DB_ID) == main
        };
        let mine = |s: &Shadow| Arc::ptr_eq(&s.conn, conn) && s.place.number == number;
        let idle = IDLE.with_borrow_mut(|all| {
            let at = all.iter().position(mine)?;
            Some(all.swap_remove(at))
        });
        if let Some(idle) = idle.filter(fresh) {
            return Ok(idle);
        }
        forget(|s| Arc::ptr_eq(&s.conn, conn) && !fresh(s));
        let place = find_all(conn, None, |id, database| {
            places(conn, id, database)
                .into_iter()
                .find(|p| p.number == number)
        });
        let place = place.ok_or_else(|| LimboError::SqlError("no such table: rtree".into()))?;
        let name = place.target.name.clone();
        if place.target.is_old {
            return Err(is_old(&name));
        }
        let mut shadow = Shadow {
            conn: Arc::clone(conn),
            place,
            node_size: 0,
            statements: Mutex::default(),
        };
        let root = shadow.node(1)?;
        shadow.node_size = root.len();
        if root.len() < 512 - 64 {
            return Err(LimboError::Corrupt(format!(
                "undersize RTree blobs in \"{name}_node\""
            )));
        }
        Ok(shadow)
    }

    /// Keeps the statements for the next use.
    fn close(self) {
        let _ = IDLE.try_with(|idle| idle.borrow_mut().push(self));
    }

    fn text(&self, sql: Sql) -> String {
        let target = &self.place.target;
        let table = |of: &str| {
            let name = quoted(&format!("{}_{of}", target.name));
            format!("{}.{name}", quoted(&self.place.database))
        };
        let (node, row, parent) = (table("node"), table("rowid"), table("parent"));
        match sql {
            Sql::ReadNode => format!("SELECT data FROM {node} WHERE nodeno = ?1"),
            Sql::WriteNode => format!("INSERT OR REPLACE INTO {node} VALUES(?1, ?2)"),
            Sql::LastNode => format!("SELECT max(nodeno) FROM {node}"),
            Sql::DropNode => format!("DELETE FROM {node} WHERE nodeno = ?1"),
            Sql::ReadRow => format!("SELECT * FROM {row} WHERE rowid = ?1"),
            Sql::NodeOfRow => format!("SELECT nodeno FROM {row} WHERE rowid = ?1"),
            Sql::LastRow => format!("SELECT max(rowid) FROM {row}"),
            Sql::AddRow => {
                let count = 1 + target.columns.len() - target.coords;
                format!("INSERT INTO {row} VALUES({})", vec!["?"; count].join(", "))
            }
            Sql::MoveRow => format!("UPDATE {row} SET nodeno = ?2 WHERE rowid = ?1"),
            Sql::DropRow => format!("DELETE FROM {row} WHERE rowid = ?1"),
            Sql::Parent => format!("SELECT parentnode FROM {parent} WHERE nodeno = ?1"),
            Sql::SetParent => format!("INSERT OR REPLACE INTO {parent} VALUES(?1, ?2)"),
            Sql::DropParent => format!("DELETE FROM {parent} WHERE nodeno = ?1"),
        }
    }

    /// Runs a statement; the row it finds, if any.
    fn run(&self, sql: Sql, values: &[Value]) -> tc::Result<Option<Vec<Value>>> {
        let mut all = self
            .statements
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !all.contains_key(&sql) {
            all.insert(sql, Kept::new(&self.conn, &self.text(sql))?);
        }
        let Some(Kept(_, stmt)) = all.get_mut(&sql) else {
            return Ok(None);
        };
        let mut found = None;
        let mut run = || -> tc::Result<()> {
            for (at, value) in (1..).map_while(NonZero::new).zip(values) {
                stmt.bind_at(at, value.clone())?;
            }
            while step_blocking(stmt)? {
                if let Some(row) = stmt.row() {
                    found = Some(row.get_values().cloned().collect());
                }
            }
            Ok(())
        };
        let ran = run();
        let reset = stmt.reset();
        ran.and(reset).map(|()| found)
    }

    fn number(&self, sql: Sql, values: &[Value]) -> tc::Result<Option<i64>> {
        let row = self.run(sql, values)?;
        Ok(row.and_then(|r| r.first().and_then(Value::as_int)))
    }

    fn node(&self, number: i64) -> tc::Result<Vec<u8>> {
        let row = self.run(Sql::ReadNode, &[Value::from_i64(number)])?;
        let data = match row.and_then(|r| r.into_iter().next()) {
            Some(Value::Blob(data)) => data,
            _ => return Err(corrupt()),
        };
        let cells = data.len().saturating_sub(4) / self.cell_size();
        let right_size = self.node_size == 0 || data.len() == self.node_size;
        if data.len() < 4 || !right_size || count(&data) > cells {
            return Err(corrupt());
        }
        Ok(data)
    }

    fn cell_size(&self) -> usize {
        8 + 4 * self.place.target.coords
    }

    fn cell(&self, data: &[u8], at: usize) -> Cell {
        let from = 4 + at * self.cell_size();
        let mut coords = [0.0; 10];
        for (i, c) in coords.iter_mut().enumerate().take(self.place.target.coords) {
            *c = coord(data, from + 8 + 4 * i, self.place.target.int);
        }
        Cell {
            id: id_at(data, from),
            coords,
        }
    }

    fn set_cell(&self, data: &mut [u8], at: usize, cell: &Cell) {
        let from = 4 + at * self.cell_size();
        data[from..from + 8].copy_from_slice(&cell.id.to_be_bytes());
        let coords = &cell.coords[..self.place.target.coords];
        for (to, c) in data[from + 8..].chunks_exact_mut(4).zip(coords) {
            #[expect(clippy::cast_possible_truncation, reason = "it was read from 4 bytes")]
            let bytes = if self.place.target.int {
                (*c as i32).to_be_bytes()
            } else {
                (*c as f32).to_be_bytes()
            };
            to.copy_from_slice(&bytes);
        }
    }
}

fn count(data: &[u8]) -> usize {
    usize::from(u16::from_be_bytes([data[2], data[3]]))
}

fn set_count(data: &mut [u8], cells: usize) {
    let cells = u16::try_from(cells).unwrap_or(u16::MAX);
    data[2..4].copy_from_slice(&cells.to_be_bytes());
}

fn depth(data: &[u8]) -> usize {
    usize::from(u16::from_be_bytes([data[0], data[1]]))
}

fn id_at(data: &[u8], at: usize) -> i64 {
    let bytes = data.get(at..at + 8).and_then(|b| b.try_into().ok());
    i64::from_be_bytes(bytes.unwrap_or_default())
}

fn coord(data: &[u8], at: usize, int: bool) -> f64 {
    let bytes = data.get(at..at + 4).and_then(|b| b.try_into().ok());
    let bytes: [u8; 4] = bytes.unwrap_or_default();
    if int {
        f64::from(i32::from_be_bytes(bytes))
    } else {
        f64::from(f32::from_be_bytes(bytes))
    }
}

/// An entry of a node. (An `f64` holds every `f32` and `i32`.)
#[derive(Clone, Copy)]
struct Cell {
    id: i64,
    coords: [f64; 10],
}

impl Cell {
    fn unite(&mut self, other: &Cell) {
        for (a, b) in self
            .coords
            .chunks_exact_mut(2)
            .zip(other.coords.chunks_exact(2))
        {
            if b[0] < a[0] {
                a[0] = b[0];
            }
            if b[1] > a[1] {
                a[1] = b[1];
            }
        }
    }

    fn contains(&self, other: &Cell) -> bool {
        let mut pairs = self
            .coords
            .chunks_exact(2)
            .zip(other.coords.chunks_exact(2));
        pairs.all(|(a, b)| b[0] >= a[0] && b[1] <= a[1])
    }

    /// C takes the differences of `float` coordinates as `float`.
    fn area(&self, coords: usize, int: bool) -> f64 {
        let pairs = self.coords[..coords].chunks_exact(2).rev();
        pairs.fold(1.0, |area, p| {
            #[expect(clippy::cast_possible_truncation, reason = "they are `f32`")]
            let real = || f64::from(p[1] as f32 - p[0] as f32);
            area * if int { p[1] - p[0] } else { real() }
        })
    }

    fn margin(&self, coords: usize) -> f64 {
        let pairs = self.coords[..coords].chunks_exact(2).rev();
        pairs.fold(0.0, |margin, p| margin + (p[1] - p[0]))
    }

    fn overlap(&self, other: &Cell, coords: usize) -> f64 {
        let mut overlap = 1.0;
        let pairs = self.coords[..coords].chunks_exact(2);
        for (a, b) in pairs.zip(other.coords.chunks_exact(2)) {
            let (from, to) = (a[0].max(b[0]), a[1].min(b[1]));
            if to < from {
                return 0.0;
            }
            overlap *= to - from;
        }
        overlap
    }
}

struct Node {
    parent: Option<i64>,
    data: Vec<u8>,
    dirty: bool,
}

/// An R*Tree while an entry is added or removed.
struct Tree<'a> {
    shadow: &'a Shadow,
    nodes: BTreeMap<i64, Node>,
    depth: usize,
    /// The nodes that had too few entries left, with their height.
    removed: Vec<(usize, Node)>,
    /// The leaves of entries that changed.
    leaves: BTreeMap<i64, i64>,
}

impl<'a> Tree<'a> {
    fn open(shadow: &'a Shadow) -> tc::Result<Self> {
        let mut tree = Tree {
            shadow,
            nodes: BTreeMap::new(),
            depth: 0,
            removed: Vec::new(),
            leaves: BTreeMap::new(),
        };
        tree.load(1, None)?;
        tree.depth = depth(&tree.at(1)?.data);
        if tree.depth > MAX_DEPTH {
            return Err(corrupt());
        }
        Ok(tree)
    }

    fn load(&mut self, number: i64, parent: Option<i64>) -> tc::Result<()> {
        if let Some(node) = self.nodes.get_mut(&number) {
            node.parent = node.parent.or(parent);
            return Ok(());
        }
        let data = self.shadow.node(number)?;
        let node = Node {
            parent,
            data,
            dirty: false,
        };
        self.nodes.insert(number, node);
        Ok(())
    }

    fn at(&self, number: i64) -> tc::Result<&Node> {
        self.nodes.get(&number).ok_or_else(corrupt)
    }

    fn change(&mut self, number: i64) -> tc::Result<&mut Node> {
        let node = self.nodes.get_mut(&number).ok_or_else(corrupt)?;
        node.dirty = true;
        Ok(node)
    }

    fn cells(&self, number: i64) -> tc::Result<Vec<Cell>> {
        let data = &self.at(number)?.data;
        Ok((0..count(data))
            .map(|i| self.shadow.cell(data, i))
            .collect())
    }

    fn index(&self, number: i64, id: i64) -> tc::Result<usize> {
        let data = &self.at(number)?.data;
        let size = self.shadow.cell_size();
        let found = (0..count(data)).find(|i| id_at(data, 4 + i * size) == id);
        found.ok_or_else(corrupt)
    }

    fn overwrite(&mut self, number: i64, at: usize, cell: &Cell) -> tc::Result<()> {
        let shadow = self.shadow;
        shadow.set_cell(&mut self.change(number)?.data, at, cell);
        Ok(())
    }

    fn capacity(&self) -> usize {
        (self.shadow.node_size - 4) / self.shadow.cell_size()
    }

    /// Adds a cell to a node that has room.
    fn append(&mut self, number: i64, cell: &Cell) -> tc::Result<bool> {
        let at = count(&self.at(number)?.data);
        if at >= self.capacity() {
            return Ok(false);
        }
        self.overwrite(number, at, cell)?;
        set_count(&mut self.change(number)?.data, at + 1);
        Ok(true)
    }

    /// `ChooseLeaf()`: the node of that height to put a cell into.
    fn choose(&mut self, cell: &Cell, height: usize) -> tc::Result<i64> {
        let (coords, int) = (
            self.shadow.place.target.coords,
            self.shadow.place.target.int,
        );
        let mut number = 1;
        for _ in height..self.depth {
            let cells = self.cells(number)?;
            let mut best: Option<(f64, i64)> = None;
            for c in cells.iter().filter(|c| c.contains(cell)) {
                let area = c.area(coords, int);
                if best.is_none_or(|(least, _)| area < least) {
                    best = Some((area, c.id));
                }
            }
            if best.is_none() {
                let mut least = (0.0, 0.0);
                for (i, c) in cells.iter().enumerate() {
                    let area = c.area(coords, int);
                    let mut united = *c;
                    united.unite(cell);
                    let growth = united.area(coords, int) - area;
                    #[expect(clippy::float_cmp, reason = "as C compares them")]
                    if i == 0 || growth < least.0 || (growth == least.0 && area < least.1) {
                        least = (growth, area);
                        best = Some((area, c.id));
                    }
                }
            }
            let (_, child) = best.ok_or_else(corrupt)?;
            self.load(child, Some(number))?;
            number = child;
        }
        Ok(number)
    }

    /// `AdjustTree()`: the boxes above a node contain what was added to it.
    fn adjust(&mut self, mut number: i64, cell: &Cell) -> tc::Result<()> {
        for _ in 0..=100 {
            let Some(parent) = self.at(number)?.parent else {
                return Ok(());
            };
            let at = self.index(parent, number)?;
            let mut united = self.shadow.cell(&self.at(parent)?.data, at);
            if !united.contains(cell) {
                united.unite(cell);
                self.overwrite(parent, at, &united)?;
            }
            number = parent;
        }
        Err(corrupt())
    }

    /// `rtreeInsertCell()`
    fn insert(&mut self, number: i64, cell: &Cell, height: usize) -> tc::Result<()> {
        if height > 0 {
            if let Some(child) = self.nodes.get_mut(&cell.id) {
                child.parent = Some(number);
            }
        }
        if !self.append(number, cell)? {
            return self.split(number, cell, height);
        }
        self.adjust(number, cell)?;
        self.map(cell.id, number, height)
    }

    /// `updateMapping()`
    fn map(&mut self, id: i64, number: i64, height: usize) -> tc::Result<()> {
        if height == 0 {
            self.leaves.insert(id, number);
            return Ok(());
        }
        if let Some(child) = self.nodes.get_mut(&id) {
            child.parent = Some(number);
        }
        let values = [Value::from_i64(id), Value::from_i64(number)];
        self.shadow.run(Sql::SetParent, &values).map(|_| ())
    }

    fn add_node(&mut self, parent: Option<i64>, cells: &[Cell]) -> tc::Result<i64> {
        let mut data = vec![0; self.shadow.node_size];
        for (i, cell) in cells.iter().enumerate() {
            self.shadow.set_cell(&mut data, i, cell);
        }
        set_count(&mut data, cells.len());
        let number = 1 + self.shadow.number(Sql::LastNode, &[])?.unwrap_or(0);
        self.write(number, &data)?;
        let node = Node {
            parent,
            data,
            dirty: false,
        };
        self.nodes.insert(number, node);
        Ok(number)
    }

    fn write(&self, number: i64, data: &[u8]) -> tc::Result<()> {
        let values = [Value::from_i64(number), Value::Blob(data.to_vec())];
        self.shadow.run(Sql::WriteNode, &values).map(|_| ())
    }

    /// `SplitNode()`
    fn split(&mut self, number: i64, cell: &Cell, height: usize) -> tc::Result<()> {
        let mut cells = self.cells(number)?;
        cells.push(*cell);
        let parent = self.at(number)?.parent;
        let (left, right) = self.halves(&cells);
        let united = |cells: &[Cell]| {
            let mut all = cells[0];
            cells.iter().for_each(|c| all.unite(c));
            all
        };
        let (mut left_box, mut right_box) = (united(&left), united(&right));
        let is_root = number == 1;
        let (left_node, right_node, above);
        if is_root {
            right_node = self.add_node(Some(1), &right)?;
            left_node = self.add_node(Some(1), &left)?;
            above = 1;
            self.depth += 1;
            let to = u16::try_from(self.depth).unwrap_or(u16::MAX);
            let root = &mut self.change(1)?.data;
            root.fill(0);
            root[..2].copy_from_slice(&to.to_be_bytes());
        } else {
            above = parent.ok_or_else(corrupt)?;
            right_node = self.add_node(parent, &right)?;
            left_node = number;
            self.change(number)?.data.fill(0);
            for c in &left {
                self.append(number, c)?;
            }
        }
        (left_box.id, right_box.id) = (left_node, right_node);
        if is_root {
            self.insert(above, &left_box, height + 1)?;
        } else {
            let at = self.index(above, left_node)?;
            self.overwrite(above, at, &left_box)?;
            self.adjust(above, &left_box)?;
        }
        let above = self.at(right_node)?.parent.unwrap_or(above);
        self.insert(above, &right_box, height + 1)?;
        for c in &right {
            self.map(c.id, right_node, height)?;
        }
        for c in left.iter().filter(|c| is_root || c.id == cell.id) {
            self.map(c.id, left_node, height)?;
        }
        Ok(())
    }

    /// `splitNodeStartree()`
    fn halves(&self, cells: &[Cell]) -> (Vec<Cell>, Vec<Cell>) {
        let (coords, int) = (
            self.shadow.place.target.coords,
            self.shadow.place.target.int,
        );
        let least = self.capacity() / 3;
        let mut best: Option<(f64, Vec<Cell>, usize)> = None;
        for dimension in 0..coords / 2 {
            let mut sorted = cells.to_vec();
            sort(&mut sorted, 2 * dimension);
            let mut margin = 0.0;
            let mut split = (0.0, 0.0, 0);
            for at in least..=cells.len() - least {
                let (mut left, mut right) = (sorted[0], sorted[sorted.len() - 1]);
                for (i, c) in sorted.iter().enumerate().take(sorted.len() - 1).skip(1) {
                    if i < at { &mut left } else { &mut right }.unite(c);
                }
                margin += left.margin(coords);
                margin += right.margin(coords);
                let overlap = left.overlap(&right, coords);
                let area = left.area(coords, int) + right.area(coords, int);
                #[expect(clippy::float_cmp, reason = "as C compares them")]
                if at == least || overlap < split.0 || (overlap == split.0 && area < split.1) {
                    split = (overlap, area, at);
                }
            }
            if best.as_ref().is_none_or(|(least, ..)| margin < *least) {
                best = Some((margin, sorted, split.2));
            }
        }
        let (_, mut left, at) = best.unwrap_or_default();
        let right = left.split_off(at);
        (left, right)
    }

    /// `rtreeDeleteRowid()`, without the row of `t_rowid`.
    fn delete(&mut self, id: i64) -> tc::Result<()> {
        let Some(leaf) = self.shadow.number(Sql::NodeOfRow, &[Value::from_i64(id)])? else {
            return Ok(());
        };
        self.load(leaf, None)?;
        let at = self.index(leaf, id)?;
        self.delete_cell(leaf, at, 0)?;
        self.leaves.remove(&id);
        if self.depth > 0 && count(&self.at(1)?.data) == 1 {
            let child = self.cells(1)?[0].id;
            self.load(child, Some(1))?;
            self.remove(child, self.depth - 1)?;
            self.depth -= 1;
            let to = u16::try_from(self.depth).unwrap_or(0);
            self.change(1)?.data[..2].copy_from_slice(&to.to_be_bytes());
        }
        while let Some((height, node)) = self.removed.pop() {
            for i in 0..count(&node.data) {
                let cell = self.shadow.cell(&node.data, i);
                let number = self.choose(&cell, height)?;
                self.insert(number, &cell, height)?;
            }
        }
        Ok(())
    }

    /// `fixLeafParent()`: loads the nodes above one.
    fn load_parents(&mut self, mut number: i64) -> tc::Result<()> {
        for _ in 0..=MAX_DEPTH {
            if number == 1 {
                return Ok(());
            }
            let parent = match self.at(number)?.parent {
                Some(parent) => parent,
                None => {
                    let found = self
                        .shadow
                        .number(Sql::Parent, &[Value::from_i64(number)])?;
                    found.ok_or_else(corrupt)?
                }
            };
            self.load(parent, None)?;
            if let Some(node) = self.nodes.get_mut(&number) {
                node.parent = Some(parent);
            }
            number = parent;
        }
        Err(corrupt())
    }

    fn delete_cell(&mut self, number: i64, at: usize, height: usize) -> tc::Result<()> {
        self.load_parents(number)?;
        let size = self.shadow.cell_size();
        let data = &mut self.change(number)?.data;
        let cells = count(data);
        data.copy_within(4 + (at + 1) * size..4 + cells * size, 4 + at * size);
        set_count(data, cells - 1);
        if number == 1 {
            Ok(())
        } else if cells - 1 < self.capacity() / 3 {
            self.remove(number, height)
        } else {
            self.fix_boxes(number)
        }
    }

    /// `removeNode()`
    fn remove(&mut self, number: i64, height: usize) -> tc::Result<()> {
        let parent = self.at(number)?.parent.ok_or_else(corrupt)?;
        let at = self.index(parent, number)?;
        self.delete_cell(parent, at, height + 1)?;
        self.shadow.run(Sql::DropNode, &[Value::from_i64(number)])?;
        self.shadow
            .run(Sql::DropParent, &[Value::from_i64(number)])?;
        let node = self.nodes.remove(&number).ok_or_else(corrupt)?;
        self.removed.push((height, node));
        Ok(())
    }

    /// `fixBoundingBox()`
    fn fix_boxes(&mut self, mut number: i64) -> tc::Result<()> {
        while let Some(parent) = self.at(number)?.parent {
            let cells = self.cells(number)?;
            let mut united = *cells.first().ok_or_else(corrupt)?;
            cells.iter().for_each(|c| united.unite(c));
            united.id = number;
            let at = self.index(parent, number)?;
            self.overwrite(parent, at, &united)?;
            number = parent;
        }
        Ok(())
    }

    /// Writes what changed, and with `row` the auxiliary columns of the entry
    /// `new`; its leaf. That comes last, as in C: `last_insert_rowid()` is its
    /// number after an UPDATE.
    fn finish(self, new: Option<i64>, row: Option<&[Value]>) -> tc::Result<i64> {
        let shadow = self.shadow;
        for (id, leaf) in self.leaves.iter().filter(|(id, _)| Some(**id) != new) {
            let values = [Value::from_i64(*id), Value::from_i64(*leaf)];
            shadow.run(Sql::MoveRow, &values)?;
            if shadow.conn.changes() != 1 {
                // It is added later, by a statement that reads `t_rowid` too.
                return Err(locked());
            }
        }
        let leaf = new.and_then(|id| self.leaves.get(&id).copied());
        if let (Some(id), Some(leaf), Some(row)) = (new, leaf, row) {
            let mut values = vec![Value::from_i64(id), Value::from_i64(leaf)];
            values.extend_from_slice(row);
            shadow.run(Sql::AddRow, &values)?;
        }
        let changed = self.nodes.iter().filter(|(_, n)| n.dirty);
        let (last, others): (Vec<_>, _) = changed.partition(|(number, _)| Some(**number) == leaf);
        for (number, node) in others.iter().chain(&last) {
            self.write(**number, &node.data)?;
        }
        Ok(leaf.unwrap_or(0))
    }
}

/// `SortByDimension()`: a merge sort, where equal cells of the right half go
/// first.
fn sort(cells: &mut [Cell], by: usize) {
    if cells.len() < 2 {
        return;
    }
    let half = cells.len() / 2;
    sort(&mut cells[..half], by);
    sort(&mut cells[half..], by);
    let (left, right) = (cells[..half].to_vec(), cells[half..].to_vec());
    let (mut l, mut r) = (left.iter().peekable(), right.iter().peekable());
    let key = |c: &Cell| (c.coords[by], c.coords[by + 1]);
    for to in cells {
        let next = match (l.peek(), r.peek()) {
            (Some(a), Some(b)) if key(a) < key(b) => l.next(),
            (Some(_), None) => l.next(),
            _ => r.next(),
        };
        if let Some(cell) = next {
            *to = *cell;
        }
    }
}

/// What a write does with an id that is there, or with a minimum above its
/// maximum.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Conflict {
    Abort,
    Ignore,
    Replace,
    Fail,
    Rollback,
}

impl Conflict {
    /// The error that ends the statement, or the transaction, or neither.
    fn error(self, message: String) -> LimboError {
        let error = LimboError::Constraint(message);
        match self {
            Self::Fail => LimboError::Raise(ErrorAction::Fail, Box::new(error)),
            Self::Rollback => LimboError::Raise(ErrorAction::Rollback, Box::new(error)),
            Self::Abort | Self::Ignore | Self::Replace => error,
        }
    }
}

thread_local! {
    /// What [`put`] was called with, and the rowid and the node it chose:
    /// [`new`] reads them for the row of `t_rowid`.
    static NEW: RefCell<(i64, i64, Vec<Value>)> =
        const { RefCell::new((0, 0, Vec::new())) };
    /// The cursors that are on a row, by connection and table.
    static READING: RefCell<Vec<(usize, u64)>> =
        const { RefCell::new(Vec::new()) };
}

fn int_of(value: &Value) -> i64 {
    let value = value.exec_cast("INTEGER").ok();
    value.and_then(|v| v.as_int()).unwrap_or(0)
}

/// The cell a row stands for, with its coordinates in 32 bits: a minimum
/// rounded down, a maximum up.
#[expect(
    clippy::cast_possible_truncation,
    reason = "that is what the format holds"
)]
fn cell_of(place: &Place, row: &[Value]) -> tc::Result<Cell> {
    let mut cell = Cell {
        id: 0,
        coords: [0.0; 10],
    };
    let target = &place.target;
    for i in 0..target.coords {
        let value = row.get(1 + i).unwrap_or(&Value::Null);
        cell.coords[i] = if place.target.int {
            f64::from(int_of(value) as i32)
        } else {
            let d = match value.exec_cast("REAL")? {
                Value::Null => 0.0,
                real => real.as_float(),
            };
            let (toward, away) = (1.0 - 1.0 / 8_388_608.0, 1.0 + 1.0 / 8_388_608.0);
            let near = f64::from(d as f32);
            let factor = match (i % 2 == 0, d < 0.0) {
                (true, _) if near <= d => 1.0,
                (false, _) if near >= d => 1.0,
                (true, true) | (false, false) => away,
                _ => toward,
            };
            f64::from((d * factor) as f32)
        };
        if i % 2 == 1 && cell.coords[i - 1] > cell.coords[i] {
            return Err(LimboError::Constraint(format!(
                "rtree constraint failed: {}.({}<={})",
                target.name,
                target.columns[i],
                target.columns[i + 1]
            )));
        }
    }
    Ok(cell)
}

/// Runs `f` on the tables of an R*Tree table, inside the statement that called
/// the function: that one ends the transaction.
fn change<T>(
    conn: &Arc<Connection>,
    number: &Value,
    f: impl FnOnce(&Shadow) -> tc::Result<T>,
) -> tc::Result<T> {
    let number = u64::try_from(int_of(number)).unwrap_or(0);
    let key = (Arc::as_ptr(conn) as usize, number);
    if READING.with_borrow(|r| r.contains(&key)) {
        return Err(locked());
    }
    nested(conn, || {
        let shadow = Shadow::open(conn, number)?;
        let done = f(&shadow);
        shadow.close();
        done
    })
}

/// Adds an entry; `None` when the conflict clause skips the row. The row
/// `old` is the one an UPDATE changes: then the row of `t_rowid` is added too.
fn store(
    shadow: &Shadow,
    conflict: Conflict,
    old: Option<i64>,
    row: &[Value],
) -> tc::Result<Option<(i64, i64)>> {
    let mut cell = match cell_of(&shadow.place, row) {
        Err(LimboError::Constraint(_)) if conflict == Conflict::Ignore => return Ok(None),
        Err(LimboError::Constraint(message)) => return Err(conflict.error(message)),
        cell => cell?,
    };
    let given = row
        .first()
        .filter(|id| !matches!(id, Value::Null))
        .map(int_of);
    if let Some(id) = given.filter(|id| Some(*id) != old) {
        if shadow
            .number(Sql::NodeOfRow, &[Value::from_i64(id)])?
            .is_some()
        {
            match conflict {
                Conflict::Ignore => return Ok(None),
                Conflict::Replace => take(shadow, id, true)?,
                Conflict::Abort | Conflict::Fail | Conflict::Rollback => {
                    let target = &shadow.place.target;
                    return Err(conflict.error(format!(
                        "UNIQUE constraint failed: {}.{}",
                        target.name, target.columns[0]
                    )));
                }
            }
        }
    }
    if let Some(old) = old {
        take(shadow, old, true)?;
    }
    cell.id = match given {
        Some(id) => id,
        None => new_id(shadow)?,
    };
    let mut tree = Tree::open(shadow)?;
    let leaf = tree.choose(&cell, 0)?;
    tree.insert(leaf, &cell, 0)?;
    let row = old.map(|_| &row[1 + shadow.place.target.coords..]);
    let leaf = tree.finish(Some(cell.id), row)?;
    Ok(Some((cell.id, leaf)))
}

/// The id of an entry that was given none: the next one, or any that is free
/// when the last is taken, as for the rowid of a table.
fn new_id(shadow: &Shadow) -> tc::Result<i64> {
    let last = shadow.number(Sql::LastRow, &[])?.unwrap_or(0);
    if let Some(next) = last.checked_add(1) {
        return Ok(next);
    }
    for i in 0..100 {
        let id = (RandomState::new().hash_one(i) >> 2).cast_signed() + 1;
        if shadow
            .number(Sql::NodeOfRow, &[Value::from_i64(id)])?
            .is_none()
        {
            return Ok(id);
        }
    }
    Err(LimboError::DatabaseFull)
}

/// Removes an entry.
fn take(shadow: &Shadow, id: i64, with_row: bool) -> tc::Result<()> {
    let mut tree = Tree::open(shadow)?;
    tree.delete(id)?;
    tree.finish(None, None)?;
    if with_row {
        shadow.run(Sql::DropRow, &[Value::from_i64(id)])?;
    }
    Ok(())
}

/// What is added to the number of the conflict clause in a trigger.
pub(crate) const IN_TRIGGER: i64 = 8;

fn conflict_of(value: &Value) -> Conflict {
    OUTER.get().unwrap_or(match int_of(value) % IN_TRIGGER {
        1 => Conflict::Ignore,
        2 => Conflict::Replace,
        3 => Conflict::Fail,
        4 => Conflict::Rollback,
        _ => Conflict::Abort,
    })
}

/// While a statement of the user runs; a function of the user's may run others
/// within it.
pub(crate) struct Running(Option<Conflict>, i64);

impl Running {
    /// `or` is the word after OR in it.
    pub fn new(or: Option<&[u8]>) -> Self {
        let or = or.map(|or| match or.to_ascii_lowercase().as_slice() {
            b"ignore" => Conflict::Ignore,
            b"replace" => Conflict::Replace,
            b"fail" => Conflict::Fail,
            b"rollback" => Conflict::Rollback,
            _ => Conflict::Abort,
        });
        Running(OUTER.replace(or), MOVED.replace(0))
    }

    /// `changes()` after an UPDATE of an R*Tree table: also what another entry
    /// replaced after it was moved, whose row the engine doesn't find any more.
    pub fn changes(&self) -> Option<i64> {
        Some(MOVED.get()).filter(|moved| *moved > 0)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        OUTER.set(self.0);
        MOVED.set(self.1);
    }
}

/// The functions of a statement [`crate::rtree_sql`] made, and those of
/// `SQLite`. The names in `resolve` have to be these.
pub(crate) fn call(
    conn: &Arc<Connection>,
    name: &str,
    args: &[Value],
) -> Option<tc::Result<Value>> {
    let yes = |yes: bool| Value::from_i64(i64::from(yes));
    Some(match (name, args) {
        // (number, conflict, column..): whether a row of `t_rowid` is to be added
        ("__ferric_rtree_put", [number, conflict, row @ ..]) => change(conn, number, |shadow| {
            let stored = store(shadow, conflict_of(conflict), None, row)?;
            let (id, leaf) = stored.unwrap_or_default();
            NEW.set((id, leaf, row.to_vec()));
            Ok(yes(stored.is_some()))
        }),
        // (number, conflict, old rowid, column..): the new rowid
        ("__ferric_rtree_mov", [number, conflict, old, row @ ..]) => {
            change(conn, number, |shadow| {
                let stored = store(shadow, conflict_of(conflict), Some(int_of(old)), row)?;
                if stored.is_some() && int_of(conflict) < IN_TRIGGER {
                    MOVED.set(MOVED.get() + 1);
                }
                Ok(stored.map_or(Value::Null, |(id, _)| Value::from_i64(id)))
            })
        }
        // (number, rowid): the rowid, whose row of `t_rowid` is still there
        ("__ferric_rtree_del", [number, id]) => change(conn, number, |shadow| {
            take(shadow, int_of(id), false)?;
            Ok(id.clone())
        }),
        // (what, column): the column keeps the engine from calling it before
        ("__ferric_rtree_new", [at, _]) => {
            Ok(NEW.with_borrow(|(id, leaf, row)| match int_of(at) {
                -2 => Value::from_i64(*leaf),
                -1 => Value::from_i64(*id),
                i => usize::try_from(i)
                    .ok()
                    .and_then(|i| row.get(i))
                    .cloned()
                    .unwrap_or(Value::Null),
            }))
        }
        ("__ferric_rtree_triggers", of) => {
            let of = of
                .first()
                .map(int_of)
                .and_then(|id| usize::try_from(id).ok());
            reads_triggers(of.map(|id| (conn, id)));
            Ok(Value::Null)
        }
        ("__ferric_rtree_no", [why]) => Err(LimboError::ParseError(why.to_string())),
        ("rtreenode", [dimensions, node]) => Ok(node_text(int_of(dimensions), node)),
        ("rtreedepth", [Value::Blob(node)]) if node.len() >= 2 => {
            Ok(Value::from_i64(depth(node).try_into().unwrap_or(0)))
        }
        ("rtreedepth", _) => Err(LimboError::SqlError(
            "Invalid argument to rtreedepth()".to_string(),
        )),
        ("rtreecheck", [table]) => check(conn, "main", &table.to_string()).map(report),
        ("rtreecheck", [database, table]) => {
            check(conn, &database.to_string(), &table.to_string()).map(report)
        }
        ("rtreecheck", _) => Err(LimboError::SqlError(
            "wrong number of arguments to function rtreecheck()".to_string(),
        )),
        _ => return None,
    })
}

/// The name [`call`] knows a function by.
pub(crate) fn resolve(name: &str, args: usize) -> Option<&'static str> {
    const NAMES: [(&str, Option<usize>); 8] = [
        ("__ferric_rtree_put", None),
        ("__ferric_rtree_mov", None),
        ("__ferric_rtree_del", Some(2)),
        ("__ferric_rtree_new", Some(2)),
        ("__ferric_rtree_no", Some(1)),
        ("rtreenode", Some(2)),
        ("rtreedepth", Some(1)),
        ("rtreecheck", None),
    ];
    let found = NAMES
        .iter()
        .find(|(n, count)| name.eq_ignore_ascii_case(n) && count.is_none_or(|count| count == args));
    found.map(|(n, _)| *n)
}

/// `%g`
fn general(value: f64) -> String {
    if value == 0.0 || !value.is_finite() {
        return if value == 0.0 {
            "0"
        } else if value > 0.0 {
            "Inf"
        } else {
            "-Inf"
        }
        .to_string();
    }
    let text = format!("{value:.5e}");
    let (digits, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let short = |t: &str| match t.contains('.') {
        true => t.trim_end_matches('0').trim_end_matches('.').to_string(),
        false => t.to_string(),
    };
    if (-4..6).contains(&exponent) {
        let places = usize::try_from(5 - exponent).unwrap_or(0);
        return short(&format!("{value:.places$}"));
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{}e{sign}{:02}", short(digits), exponent.abs())
}

fn node_text(dimensions: i64, node: &Value) -> Value {
    let (Value::Blob(data), Ok(dimensions @ 1..=5)) = (node, usize::try_from(dimensions)) else {
        return Value::Null;
    };
    let size = 8 + 8 * dimensions;
    if data.len() < 4 || data.len() < count(data) * size {
        return Value::Null;
    }
    let mut out = String::new();
    for i in 0..count(data) {
        let from = 4 + i * size;
        let space = if i > 0 { " " } else { "" };
        let _ = write!(out, "{space}{{{}", id_at(data, from));
        for c in 0..2 * dimensions {
            let _ = write!(out, " {}", general(coord(data, from + 8 + 4 * c, false)));
        }
        out.push('}');
    }
    Value::build_text(out)
}

fn report(report: Vec<String>) -> Value {
    Value::build_text(match report.is_empty() {
        true => "ok".to_string(),
        false => report.join("\n"),
    })
}

/// `rtreecheck()`: what is wrong with a table.
pub(crate) fn check(
    conn: &Arc<Connection>,
    database: &str,
    table: &str,
) -> tc::Result<Vec<String>> {
    let Some(place) = named_place(conn, Some(database), table) else {
        return Err(LimboError::SqlError("SQL logic error".to_string()));
    };
    nested(conn, || check_place(conn, &place))
}

fn check_place(conn: &Arc<Connection>, place: &Place) -> tc::Result<Vec<String>> {
    let shadow = match Shadow::open(conn, place.number) {
        Err(LimboError::Corrupt(_)) => return Err(corrupt()),
        shadow => shadow?,
    };
    let mut check = Check {
        shadow: &shadow,
        report: Vec::new(),
        leaves: 0,
        nodes: 0,
    };
    check.node(0, None, 1)?;
    for (of, expected) in [("rowid", check.leaves), ("parent", check.nodes)] {
        let table = quoted(&format!("{}_{of}", place.target.name));
        let sql = format!("SELECT count(*) FROM {}.{table}", quoted(&place.database));
        let mut stmt = conn.prepare_internal(&sql)?;
        let mut actual = 0;
        while step_blocking(&mut stmt)? {
            actual = stmt
                .row()
                .and_then(|r| r.get_value(0).as_int())
                .unwrap_or(0);
        }
        if actual != expected {
            check.say(format!(
                "Wrong number of entries in %_{of} table - expected {expected}, actual {actual}"
            ));
        }
    }
    let report = check.report;
    shadow.close();
    Ok(report)
}

struct Check<'a> {
    shadow: &'a Shadow,
    report: Vec<String>,
    leaves: i64,
    nodes: i64,
}

impl Check<'_> {
    fn say(&mut self, what: String) {
        if self.report.len() < 100 {
            self.report.push(what);
        }
    }

    fn node(&mut self, level: usize, parent: Option<&Cell>, number: i64) -> tc::Result<()> {
        let row = self.shadow.run(Sql::ReadNode, &[Value::from_i64(number)])?;
        let data = match row.and_then(|r| r.into_iter().next()) {
            Some(Value::Blob(data)) => data,
            Some(_) => Vec::new(),
            None => {
                self.say(format!("Node {number} missing from database"));
                return Ok(());
            }
        };
        let bytes = data.len();
        if bytes < 4 {
            self.say(format!("Node {number} is too small ({bytes} bytes)"));
            return Ok(());
        }
        let level = if parent.is_none() {
            depth(&data)
        } else {
            level
        };
        if level > MAX_DEPTH {
            self.say(format!("Rtree depth out of range ({level})"));
            return Ok(());
        }
        let cells = count(&data);
        if 4 + cells * self.shadow.cell_size() > bytes {
            self.say(format!(
                "Node {number} is too small for cell count of {cells} ({bytes} bytes)"
            ));
            return Ok(());
        }
        for i in 0..cells {
            let cell = self.shadow.cell(&data, i);
            for d in 0..self.shadow.place.target.coords / 2 {
                let of = |c: &Cell| (c.coords[2 * d], c.coords[2 * d + 1]);
                let (from, to) = of(&cell);
                let what = format!("Dimension {d} of cell {i} on node {number} is corrupt");
                if from > to {
                    self.say(what.clone());
                }
                if parent
                    .map(of)
                    .is_some_and(|(least, most)| from < least || to > most)
                {
                    self.say(what + " relative to parent");
                }
            }
            let (sql, table) = if level > 0 {
                (Sql::Parent, "%_parent")
            } else {
                (Sql::NodeOfRow, "%_rowid")
            };
            let id = cell.id;
            match self.shadow.run(sql, &[Value::from_i64(id)])? {
                None => self.say(format!(
                    "Mapping ({id} -> {number}) missing from {table} table"
                )),
                Some(row) => {
                    let found = row.first().map_or(0, int_of);
                    if found != number {
                        self.say(format!(
                            "Found ({id} -> {found}) in {table} table, \
                             expected ({id} -> {number})"
                        ));
                    }
                }
            }
            if level > 0 {
                self.node(level - 1, Some(&cell), id)?;
                self.nodes += 1;
            } else {
                self.leaves += 1;
            }
        }
        Ok(())
    }
}

/// The module `rtree`, or `rtree_i32`: what a statement reads a table through.
#[derive(Debug)]
pub(crate) struct Module {
    pub int: bool,
}

/// The arguments of the module, without the number, and that.
fn arguments(args: &[Value]) -> (Vec<String>, Option<u64>) {
    let mut args: Vec<String> = args.iter().map(ToString::to_string).collect();
    let number = args.last().and_then(|a| a.strip_prefix(MARK)?.parse().ok());
    if number.is_some() {
        args.pop();
    }
    (args, number)
}

impl VirtualTableModule for Module {
    type Table = Rows;

    fn schema(&self, args: &[Value]) -> tc::Result<String> {
        let (args, number) = arguments(args);
        let (names, coords) = columns(&args).map_err(LimboError::SqlError)?;
        let mut sql = String::from("CREATE TABLE x(");
        for (i, name) in names.iter().enumerate() {
            let declared = match i {
                0 => " INT",
                _ if i > coords => "",
                _ if self.int => " INT",
                _ => " REAL",
            };
            let _ = write!(sql, "{}{declared},", quoted(name));
        }
        let number = number.unwrap_or(0);
        Ok(format!("{sql}{} n{number} HIDDEN)", quoted(MARK)))
    }

    fn create(&self, args: &[Value]) -> tc::Result<Rows> {
        let (args, number) = arguments(args);
        let hidden = u32::try_from(args.len()).unwrap_or(0);
        Ok(Rows(number.unwrap_or(0), hidden))
    }

    fn innocuous(&self) -> bool {
        true
    }
}

/// The number of the table, and which column is the hidden one.
#[derive(Debug)]
pub(crate) struct Rows(u64, u32);

impl VirtualTable for Rows {
    type Cursor = Cursor;

    fn open(&self, conn: Arc<Connection>) -> tc::Result<Cursor> {
        Ok(Cursor {
            key: (Arc::as_ptr(&conn) as usize, self.0),
            shadow: Some(nested(&conn, || Shadow::open(&conn, self.0))?),
            number_only: false,
            bounds: Vec::new(),
            path: Vec::new(),
            on: None,
            row: Mutex::new(None),
        })
    }

    /// `rtreeBestIndex()`. Nothing is `omit`: the engine checks every row, and
    /// the bounds only leave out nodes and rows that can't match.
    fn best_index(
        &self,
        constraints: &[ConstraintInfo],
        _order_by: &[OrderByInfo],
    ) -> Result<IndexInfo, ResultCode> {
        let unused = || ConstraintUsage {
            argv_index: None,
            omit: false,
        };
        let mut usages: Vec<_> = constraints.iter().map(|_| unused()).collect();
        let hidden = |c: &ConstraintInfo| c.usable && c.column_index == self.1;
        if let Some(i) = constraints.iter().position(hidden) {
            usages[i] = ConstraintUsage {
                argv_index: Some(1),
                omit: true,
            };
            return Ok(IndexInfo {
                idx_num: 3,
                estimated_cost: 1.0,
                estimated_rows: 1,
                constraint_usages: usages,
                ..IndexInfo::default()
            });
        }
        let by_id =
            |c: &ConstraintInfo| c.usable && c.column_index == 0 && c.op == ConstraintOp::Eq;
        if let Some(i) = constraints.iter().position(by_id) {
            usages[i].argv_index = Some(1);
            return Ok(IndexInfo {
                idx_num: 1,
                estimated_cost: 30.0,
                estimated_rows: 1,
                constraint_usages: usages,
                ..IndexInfo::default()
            });
        }
        let mut plan = String::new();
        let mut used = 0;
        for (c, usage) in constraints.iter().zip(&mut usages) {
            let op = match c.op {
                ConstraintOp::Eq => 'A',
                ConstraintOp::Le => 'B',
                ConstraintOp::Lt => 'C',
                ConstraintOp::Ge => 'D',
                ConstraintOp::Gt => 'E',
                _ => continue,
            };
            // (An auxiliary column is told from a coordinate by the cursor.)
            if c.usable && (1..=10).contains(&c.column_index) {
                used += 1;
                plan.push(op);
                plan.push(char::from(
                    b'0' + u8::try_from(c.column_index - 1).unwrap_or(0),
                ));
                usage.argv_index = Some(used);
            }
        }
        let rows = 1_048_576_u32 >> used.min(20);
        Ok(IndexInfo {
            idx_num: 2,
            idx_str: Some(plan),
            estimated_cost: 6.0 * f64::from(rows),
            estimated_rows: rows,
            constraint_usages: usages,
            ..IndexInfo::default()
        })
    }

    fn readonly(&self) -> bool {
        true
    }
}

#[derive(Clone, Copy)]
enum Bound {
    Never,
    Least(f64),
    Above(f64),
    Most(f64),
    Below(f64),
    Is(f64),
}

/// A node on the way from the root to the current leaf.
struct Step {
    data: Vec<u8>,
    next: usize,
    level: usize,
}

pub(crate) struct Cursor {
    key: (usize, u64),
    /// Whether it has the one row that is asked for with a condition on the
    /// hidden column, for a statement that needs the number.
    number_only: bool,
    shadow: Option<Shadow>,
    /// The coordinates that are compared.
    bounds: Vec<(usize, Bound)>,
    path: Vec<Step>,
    on: Option<Cell>,
    /// The row of `t_rowid`, once an auxiliary column of it was read.
    row: Mutex<Option<Vec<Value>>>,
}

impl Cursor {
    fn stand_on(&mut self, cell: Option<Cell>) {
        let _ = READING.try_with(|all| {
            let mut all = all.borrow_mut();
            let at = all.iter().position(|k| *k == self.key);
            match (self.on.is_some(), cell.is_some()) {
                (false, true) => all.push(self.key),
                (true, false) => {
                    at.map(|i| all.swap_remove(i));
                }
                _ => {}
            }
        });
        self.on = cell;
        *self.row.get_mut().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn fits(&self, cell: &Cell, leaf: bool) -> bool {
        self.bounds.iter().all(|(i, bound)| {
            // Of a node, the box counts: whether an entry in it can fit.
            let (least, most) = match leaf {
                true => (cell.coords[*i], cell.coords[*i]),
                false => (cell.coords[*i & !1], cell.coords[*i | 1]),
            };
            match *bound {
                Bound::Never => false,
                Bound::Least(v) => most >= v,
                Bound::Above(v) if leaf => most > v,
                Bound::Above(v) => most >= v,
                Bound::Most(v) => least <= v,
                Bound::Below(v) if leaf => least < v,
                Bound::Below(v) => least <= v,
                Bound::Is(v) => least <= v && v <= most,
            }
        })
    }

    fn advance(&mut self) -> tc::Result<bool> {
        let Some(shadow) = self.shadow.take() else {
            return Ok(false);
        };
        let found = nested(&shadow.conn, || self.search(&shadow));
        self.shadow = Some(shadow);
        let found = found?;
        self.stand_on(found);
        Ok(found.is_some())
    }

    /// `rtreeStepToLeaf()`: depth first, the cells of a node in their order.
    fn search(&mut self, shadow: &Shadow) -> tc::Result<Option<Cell>> {
        while let Some(step) = self.path.last_mut() {
            if step.next >= count(&step.data) {
                self.path.pop();
                continue;
            }
            let cell = shadow.cell(&step.data, step.next);
            step.next += 1;
            let level = step.level;
            if !self.fits(&cell, level == 0) {
                continue;
            }
            if level == 0 {
                return Ok(Some(cell));
            }
            let data = shadow.node(cell.id)?;
            self.path.push(Step {
                data,
                next: 0,
                level: level - 1,
            });
        }
        Ok(None)
    }
}

/// `rtreeFilter()`: what a comparison with a value asks of a coordinate.
fn bound(op: char, value: &Value) -> Option<Bound> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "the bounds are relaxed for these"
    )]
    let (number, exact) = match value {
        Value::Numeric(tc::Numeric::Integer(i)) => (*i as f64, i.unsigned_abs() < 1 << 48),
        Value::Numeric(_) => (value.as_float(), true),
        Value::Text(t) => match t.as_str().trim().parse::<f64>() {
            Ok(n) if !n.is_nan() => (n, false),
            _ if matches!(op, 'B' | 'C') => return None,
            _ => return Some(Bound::Never),
        },
        Value::Blob(_) if matches!(op, 'B' | 'C') => return None,
        Value::Blob(_) | Value::Null => return Some(Bound::Never),
    };
    Some(match op {
        'A' => Bound::Is(number),
        'C' if exact => Bound::Below(number),
        'B' | 'C' => Bound::Most(number),
        'E' if exact => Bound::Above(number),
        _ => Bound::Least(number),
    })
}

impl VirtualTableCursor for Cursor {
    fn filter(&mut self, args: &[Value], plan: Option<&str>, by: i32) -> IOResultOr<bool> {
        self.stand_on(None);
        self.path.clear();
        self.bounds.clear();
        self.number_only = by == 3;
        let Some(shadow) = &self.shadow else {
            return Ok(IOResult::Done(false));
        };
        if self.number_only {
            return Ok(IOResult::Done(true));
        }
        let conn = Arc::clone(&shadow.conn);
        if by == 1 {
            let id = args
                .first()
                .filter(|v| !matches!(v, Value::Null))
                .map(int_of);
            let leaf = match id {
                Some(id) => nested(&conn, || {
                    shadow.number(Sql::NodeOfRow, &[Value::from_i64(id)])
                })?,
                None => None,
            };
            if let (Some(id), Some(leaf)) = (id, leaf) {
                let data = nested(&conn, || shadow.node(leaf))?;
                let cell = (0..count(&data))
                    .map(|i| shadow.cell(&data, i))
                    .find(|c| c.id == id);
                let cell = cell.ok_or_else(corrupt)?;
                self.stand_on(Some(cell));
            }
            return Ok(IOResult::Done(self.on.is_some()));
        }
        let coords = shadow.place.target.coords;
        let plan: Vec<char> = plan.unwrap_or("").chars().collect();
        for (c, value) in plan.chunks_exact(2).zip(args) {
            let column = usize::from(u8::try_from(c[1]).unwrap_or(b'0') - b'0');
            if let Some(bound) = bound(c[0], value).filter(|_| column < coords) {
                self.bounds.push((column, bound));
            }
        }
        let data = nested(&conn, || shadow.node(1))?;
        let level = depth(&data);
        if level > MAX_DEPTH {
            return Err(corrupt().into());
        }
        self.path.push(Step {
            data,
            next: 0,
            level,
        });
        Ok(IOResult::Done(self.advance()?))
    }

    fn next(&mut self) -> IOResultOr<bool> {
        Ok(IOResult::Done(self.advance()?))
    }

    fn column(&mut self, column: usize) -> IOResultOr<Value> {
        let Some(shadow) = &self.shadow else {
            return Ok(IOResult::Done(Value::Null));
        };
        if column == shadow.place.target.columns.len() {
            return Ok(IOResult::Done(Value::from_i64(self.key.1.cast_signed())));
        }
        let Some(cell) = self.on else {
            return Ok(IOResult::Done(Value::Null));
        };
        let place = &shadow.place;
        #[expect(clippy::cast_possible_truncation, reason = "an `i32`")]
        let value = match column {
            0 => Value::from_i64(cell.id),
            i if i > place.target.coords => {
                let row = self.row.get_mut().unwrap_or_else(PoisonError::into_inner);
                if row.is_none() {
                    let id = [Value::from_i64(cell.id)];
                    *row = nested(&shadow.conn, || shadow.run(Sql::ReadRow, &id))?;
                }
                let value = row
                    .as_ref()
                    .and_then(|r| r.get(i - place.target.coords + 1));
                value.cloned().unwrap_or(Value::Null)
            }
            i if place.target.int => Value::from_i64(cell.coords[i - 1] as i64),
            i => Value::from_f64(cell.coords[i - 1]),
        };
        Ok(IOResult::Done(value))
    }

    fn rowid(&self) -> i64 {
        self.on.map_or(0, |c| c.id)
    }
}

impl Drop for Cursor {
    fn drop(&mut self) {
        self.stand_on(None);
        if let Some(shadow) = self.shadow.take() {
            shadow.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_are_checked_as_c_does() {
        let of = |args: &str| {
            let args: Vec<String> = args.split(',').map(str::to_string).collect();
            columns(&args)
        };
        assert_eq!(of("id, x0 , x1").map(|c| c.1), Ok(2));
        assert_eq!(
            of("id,x0,x1,+a,+\"b c\" text").map(|c| c.0[4].clone()),
            Ok("b c".into())
        );
        let error = |args| of(args).err().unwrap_or_default();
        assert_eq!(error("id,x0"), "Too few columns for an rtree table");
        assert_eq!(error("id,+a,+b"), "Too few columns for an rtree table");
        assert_eq!(
            error("id,x0,x1,y0"),
            "Wrong number of columns for an rtree table"
        );
        assert_eq!(
            error("id,x0,x1,+a,y0"),
            "Auxiliary rtree columns must be last"
        );
        assert_eq!(
            error("i,a,b,c,d,e,f,g,h,j,k,l,m"),
            "Too many columns for an rtree table"
        );
    }

    #[test]
    fn numbers_are_printed_as_percent_g() {
        let of = [
            0.0,
            1.0,
            -2.5,
            100_000.0,
            1e6,
            1_234_567.0,
            0.0001,
            0.00001,
            1.0 / 3.0,
        ];
        let texts: Vec<String> = of.into_iter().map(general).collect();
        let c = "0 1 -2.5 100000 1e+06 1.23457e+06 0.0001 1e-05 0.333333";
        assert_eq!(texts.join(" "), c);
    }
}
