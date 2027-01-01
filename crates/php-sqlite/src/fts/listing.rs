// Derived from SQLite 3.45.1 ext/fts5/fts5_vocab.c, ext/fts3/fts3_aux.c and
// ext/fts3/fts3_tokenize_vtab.c, which are in the public domain:
//   The author disclaims copyright to this source code. In place of a legal
//   notice, here is a blessing: May you do good and not evil. May you find
//   forgiveness for yourself and forgive others. May you share freely, never
//   taking more than you give.
// Rust port: Copyright (c) 2027 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Tables that list what an index has: `fts5vocab` and `fts4aux` have its words, and `fts3tokenize`
//! the words that a tokenizer finds in a text.

use super::definition::{Definition, Detail};
use super::search::{integer_of, text_of, text_value, write_waiting};
use super::tokenize::Tokenizer;
use super::{error, nested, tables, trigger_in, trigger_of, unquoted, Result, Shadow};
use crate::dialect::{find_all, rules_of};
use crate::fts3::Counts;
use crate::fts5::expr::Places;
use crate::fts5::{damaged, read_columns, read_places, Entries, Entry, Store as _, STRUCTURE};
use crate::vtabs::{VTabEngine, VTabMeta};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;
use turso_core as tc;
use turso_core::native_ext::{
    ConstraintInfo, ConstraintUsage, IndexInfo, OrderByInfo, VirtualTable, VirtualTableCursor,
    VirtualTableModule,
};
use turso_core::types::IOResultOr;
use turso_core::{Connection, IOResult, LimboError, NamespaceId, Value};
use turso_ext::{ConstraintOp, ResultCode};

/// The names of the modules.
pub(crate) const MODULES: [&str; 3] = ["fts5vocab", "fts4aux", "fts3tokenize"];

/// The constraints that a plan uses, as bits of its number.
const EQUAL: i32 = 1;
const AT_LEAST: i32 = 2;
const AT_MOST: i32 = 4;
/// This one is for the language.
const LANGUAGE: i32 = 8;

const LOGIC: &str = "SQL logic error";

/// What a row of `fts5vocab` is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Each {
    Word,
    Column,
    Instance,
}

/// A table of one of the modules.
#[derive(Debug, Clone)]
enum Listing {
    /// The words of an FTS5 table. Its database has a name only if the listing is in `temp`.
    Words(Each, Option<String>, String),
    /// Those of an FTS3 or FTS4 table.
    OldWords(Option<String>, String),
    Tokens(Tokenizer),
}

/// Whether the module is one of these.
pub(crate) fn is_module(name: &str) -> bool {
    MODULES.iter().any(|known| known.eq_ignore_ascii_case(name))
}

/// What is wrong with the arguments of `CREATE VIRTUAL TABLE name USING module(args)`, if something
/// is.
pub(crate) fn check(module: &str, name: &str, args: &[String], is_temp: bool) -> Result<()> {
    read(module, args, is_temp).map(|_| ()).map_err(|why| {
        // (A tokenizer doesn't say what is wrong with its options.)
        why.unwrap_or_else(|| format!("vtable constructor failed: {name}"))
    })
}

/// The table `name` of one of these modules, with its database.
pub(crate) fn named(
    conn: &Arc<Connection>,
    database: Option<&str>,
    name: &str,
) -> Option<(String, String)> {
    find_all(conn, database, |id, database| {
        let table = conn.with_schema(id, |s| s.get_table(NamespaceId::ROOT, name))?;
        let tc::schema::Table::Virtual(table) = &*table else {
            return None;
        };
        let (module, _) = &**table.created_with.as_ref()?;
        let name = tc::schema::Table::Virtual(Arc::clone(table)).legacy_name();
        is_module(module).then(|| (database.to_string(), name))
    })
}

fn read(
    module: &str,
    args: &[String],
    is_temp: bool,
) -> std::result::Result<Listing, Option<String>> {
    let args: Vec<String> = args.iter().map(|arg| unquoted(arg)).collect();
    match module.to_ascii_lowercase().as_str() {
        "fts5vocab" => {
            let (database, table, of) = match &args[..] {
                [table, of] => (None, table, of),
                [database, table, of] if is_temp => (Some(database.clone()), table, of),
                _ => return Err(Some("wrong number of vtable arguments".to_string())),
            };
            let each = each_of(of).ok_or_else(|| {
                let of = of.replace('\'', "''");
                format!("fts5vocab: unknown table type: '{of}'")
            })?;
            Ok(Listing::Words(each, database, table.clone()))
        }
        "fts4aux" => match &args[..] {
            [table] => Ok(Listing::OldWords(None, table.clone())),
            [database, table] if is_temp => {
                Ok(Listing::OldWords(Some(database.clone()), table.clone()))
            }
            _ => Err(Some("invalid arguments to fts4aux constructor".to_string())),
        },
        _ => {
            let name = args.first().map_or("simple", String::as_str);
            if !["simple", "porter", "unicode61"].contains(&name) {
                return Err(Some(format!("unknown tokenizer: {name}")));
            }
            Tokenizer::of_fts3(&args).map(Listing::Tokens).ok_or(None)
        }
    }
}

/// `fts5VocabTableType()`
fn each_of(name: &str) -> Option<Each> {
    match name.to_ascii_lowercase().as_str() {
        "row" => Some(Each::Word),
        "col" => Some(Each::Column),
        "instance" => Some(Each::Instance),
        _ => None,
    }
}

/// One of the modules.
#[derive(Debug)]
pub(crate) struct Module(pub &'static str);

impl VirtualTableModule for Module {
    type Table = Table;

    /// (`CREATE VIRTUAL TABLE` has checked the arguments, and what else a file has is refused when
    /// it is read.)
    fn schema(&self, args: &[Value]) -> tc::Result<String> {
        let columns = match self.0 {
            "fts5vocab" => match args
                .last()
                .and_then(|of| each_of(&unquoted(&of.to_string())))
            {
                Some(Each::Column) => "term, col, doc, cnt",
                Some(Each::Instance) => "term, doc, col, offset",
                Some(Each::Word) | None => "term, doc, cnt",
            },
            "fts4aux" => "term, col, documents, occurrences, languageid HIDDEN",
            _ => "input, token, start, \"end\", position",
        };
        Ok(format!("CREATE TABLE x({columns})"))
    }

    fn create(&self, args: &[Value]) -> tc::Result<Table> {
        Ok(Table {
            module: self.0,
            args: args.iter().map(ToString::to_string).collect(),
        })
    }
}

#[derive(Debug)]
pub(crate) struct Table {
    module: &'static str,
    args: Vec<String>,
}

impl VirtualTable for Table {
    type Cursor = Cursor;

    fn open(&self, conn: Arc<Connection>) -> tc::Result<Cursor> {
        self.open_in(conn, tc::MAIN_DB_ID)
    }

    fn open_in(&self, conn: Arc<Connection>, database: usize) -> tc::Result<Cursor> {
        let own = rules_of(Arc::as_ptr(&conn) as usize).and_then(|rules| rules.connection());
        let conn = own.unwrap_or(conn);
        let all = find_all(&conn, None, |id, name| {
            (id == database).then(|| name.to_string())
        });
        let own = all.unwrap_or_else(|| "main".to_string());
        let is_temp = own.eq_ignore_ascii_case("temp");
        let listing = read(self.module, &self.args, is_temp)
            .map_err(|why| error(why.unwrap_or_else(|| LOGIC.to_string())))?;
        let rows: Box<dyn Rows> = match listing {
            Listing::Words(each, of, table) => {
                let of = of.unwrap_or(own);
                Box::new(Words::open(&conn, each, &of, &table)?)
            }
            Listing::OldWords(of, table) => Box::new(OldWords {
                conn: Arc::clone(&conn),
                database: of.unwrap_or(own),
                table,
                reader: None,
                language: 0,
                last: None,
                word: Vec::new(),
                counts: Vec::new(),
                at: 0,
            }),
            Listing::Tokens(tokenizer) => Box::new(Tokens {
                tokenizer,
                input: Value::Null,
                rows: Vec::new(),
                at: 0,
            }),
        };
        let number = LAST.get() + 1;
        LAST.set(number);
        OPEN.with_borrow_mut(|all| all.insert(number, rows));
        Ok(Cursor {
            conn,
            number,
            rowid: 0,
        })
    }

    /// (`fts5VocabBestIndexMethod()`, `fts3auxBestIndexMethod()`, `fts3tokBestIndexMethod()`)
    fn best_index(
        &self,
        constraints: &[ConstraintInfo],
        order_by: &[OrderByInfo],
    ) -> std::result::Result<IndexInfo, ResultCode> {
        let mut usages: Vec<ConstraintUsage> = (constraints.iter())
            .map(|_| ConstraintUsage {
                argv_index: None,
                omit: false,
            })
            .collect();
        let find = |column: u32, ops: &[ConstraintOp]| {
            let is =
                |c: &ConstraintInfo| c.usable && c.column_index == column && ops.contains(&c.op);
            constraints.iter().rposition(is)
        };
        let equal = find(0, &[ConstraintOp::Eq]);
        if self.module == "fts3tokenize" {
            let first = constraints
                .iter()
                .position(|c| c.usable && c.column_index == 0 && c.op == ConstraintOp::Eq);
            if let Some(at) = first {
                usages[at] = ConstraintUsage {
                    argv_index: Some(1),
                    omit: true,
                };
            }
            return Ok(IndexInfo {
                idx_num: first.map_or(0, |_| EQUAL),
                estimated_cost: first.map_or(5e98, |_| 1.0),
                constraint_usages: usages,
                ..IndexInfo::default()
            });
        }
        let is_old = self.module == "fts4aux";
        let (of_word, of_all) = if is_old {
            (5.0, 20_000.0)
        } else {
            (100.0, 1e6)
        };
        let (mut number, mut count, mut cost) = (0, 0, of_all);
        let mut take = |at: Option<usize>, bit: i32| {
            let Some(at) = at else { return false };
            count += 1;
            number |= bit;
            usages[at].argv_index = Some(count);
            true
        };
        if take(equal, EQUAL) {
            cost = of_word;
        } else {
            let first = find(0, &[ConstraintOp::Ge, ConstraintOp::Gt]);
            let last = find(0, &[ConstraintOp::Le, ConstraintOp::Lt]);
            for (at, bit) in [(first, AT_LEAST), (last, AT_MOST)] {
                if take(at, bit) {
                    cost /= 2.0;
                }
            }
        }
        if is_old && take(find(4, &[ConstraintOp::Eq]), LANGUAGE) {
            cost -= 1.0;
        }
        let by_word = matches!(order_by, [by] if by.column_index == 0 && !by.desc);
        Ok(IndexInfo {
            idx_num: number,
            order_by_consumed: by_word,
            estimated_cost: cost,
            constraint_usages: usages,
            ..IndexInfo::default()
        })
    }

    fn rename(&mut self, _: &str) -> tc::Result<()> {
        Ok(())
    }
}

thread_local! {
    /// What the cursors read, by their numbers. (The engine wants a cursor that any thread can
    /// have, and a connection with its statements stays on its own.)
    static OPEN: RefCell<HashMap<u64, Box<dyn Rows>>> = RefCell::default();
    static LAST: Cell<u64> = const { Cell::new(0) };
}

pub(crate) struct Cursor {
    conn: Arc<Connection>,
    number: u64,
    rowid: i64,
}

impl Cursor {
    fn rows<T>(&self, f: impl FnOnce(&mut dyn Rows) -> Result<T>) -> tc::Result<T> {
        // (Nothing is borrowed while statements run.)
        let rows = OPEN.with_borrow_mut(|all| all.remove(&self.number));
        let Some(mut rows) = rows else {
            return Err(LimboError::InternalError("a closed cursor".to_string()));
        };
        let done = nested(&self.conn, || f(&mut *rows));
        OPEN.with_borrow_mut(|all| all.insert(self.number, rows));
        done.map_err(error)
    }
}

impl Drop for Cursor {
    fn drop(&mut self) {
        let gone = OPEN.try_with(|all| all.borrow_mut().remove(&self.number));
        drop(gone);
    }
}

impl VirtualTableCursor for Cursor {
    fn filter(&mut self, args: &[Value], _: Option<&str>, plan: i32) -> IOResultOr<bool> {
        let mut args = args.iter();
        let mut of = |bit: i32| (plan & bit != 0).then(|| args.next()).flatten();
        let (equal, first, last) = (of(EQUAL), of(AT_LEAST), of(AT_MOST));
        let asked = Asked {
            equal,
            first,
            last,
            language: of(LANGUAGE),
        };
        let (is_there, rowid) = self.rows(|rows| rows.begin(&asked))?;
        self.rowid = rowid;
        Ok(IOResult::Done(is_there))
    }

    fn next(&mut self) -> IOResultOr<bool> {
        self.rowid += 1;
        Ok(IOResult::Done(self.rows(|rows| rows.next())?))
    }

    fn column(&mut self, column: usize) -> IOResultOr<Value> {
        Ok(IOResult::Done(self.rows(|rows| Ok(rows.value(column)))?))
    }

    fn rowid(&self) -> i64 {
        self.rowid
    }
}

/// The arguments of a plan.
struct Asked<'a> {
    equal: Option<&'a Value>,
    first: Option<&'a Value>,
    last: Option<&'a Value>,
    language: Option<&'a Value>,
}

/// The rows of a cursor.
trait Rows {
    /// Goes to the first row. Returns whether there is one, and its rowid.
    fn begin(&mut self, asked: &Asked) -> Result<(bool, i64)>;
    fn next(&mut self) -> Result<bool>;
    fn value(&self, column: usize) -> Value;
}

/// The words of an FTS5 table. (`Fts5VocabCursor`)
struct Words {
    conn: Arc<Connection>,
    shadow: Shadow,
    each: Each,
    detail: Detail,
    columns: Vec<String>,
    entries: Option<Entries>,
    /// The entry that comes next, or the one of an [`Each::Instance`].
    entry: Option<Entry>,
    last: Option<Vec<u8>>,
    word: Vec<u8>,
    /// Of each column how many rows have the word, and how often.
    counts: Vec<(i64, i64)>,
    column: usize,
    places: Vec<i64>,
    place: usize,
    /// How many rows the connection had changed when the structure of the index was seen last, and
    /// what that was.
    changes: i64,
    structure: Option<Vec<u8>>,
}

impl Words {
    /// (`fts5VocabOpenMethod()`)
    fn open(conn: &Arc<Connection>, each: Each, database: &str, table: &str) -> tc::Result<Self> {
        let found = find_all(conn, Some(database), |id, database| {
            conn.with_schema(id, |schema| {
                let is = |(m, _): &(VTabMeta, Vec<String>)| {
                    m.engine == VTabEngine::Fts5 && m.name.eq_ignore_ascii_case(table)
                };
                let (meta, args) = tables(schema).into_iter().find(is)?;
                let made = Definition::read(meta.engine, &meta.name, &args).ok()?;
                let trigger = trigger_in(&trigger_of(&meta.name), id);
                let shadow = Shadow::new(conn, (id, database), &meta);
                Some((shadow, made.detail, meta.columns, trigger))
            })
        });
        let Some((shadow, detail, columns, trigger)) = found else {
            return Err(error(format!("no such fts5 table: {database}.{table}")));
        };
        write_waiting(conn, &trigger)?;
        Ok(Self {
            conn: Arc::clone(conn),
            shadow,
            each,
            detail,
            counts: vec![(0, 0); columns.len()],
            columns,
            entries: None,
            entry: None,
            last: None,
            word: Vec::new(),
            column: 0,
            places: Vec::new(),
            place: 0,
            changes: 0,
            structure: None,
        })
    }

    fn read_entry(&mut self) -> Result<()> {
        let mut store = &self.shadow;
        self.entry = match &mut self.entries {
            Some(entries) => entries.next(&mut store)?,
            None => None,
        };
        // (After the words are the beginnings of words.)
        let is_word = |entry: &Entry| entry.word.first() == Some(&b'0');
        self.entry = self.entry.take().filter(is_word);
        Ok(())
    }

    /// Whether a word comes after the last one that was asked for.
    fn is_after(&self, word: &[u8]) -> bool {
        self.last.as_ref().is_some_and(|last| word > &last[..])
    }

    /// (`sqlite3Fts5StructureTest()`)
    fn test_structure(&mut self) -> Result<()> {
        let changes = self.conn.total_changes();
        if changes == self.changes {
            return Ok(());
        }
        self.changes = changes;
        let mut store = &self.shadow;
        if store.block(STRUCTURE)? == self.structure {
            return Ok(());
        }
        Err(super::ABORT.to_string())
    }

    /// Takes the entry as the place of an instance. (`fts5VocabInstanceNewTerm()`)
    fn new_instance(&mut self) -> Result<bool> {
        let Some(entry) = &self.entry else {
            return Ok(false);
        };
        self.word = entry.word[1..].to_vec();
        if self.is_after(&self.word) {
            self.entry = None;
            return Ok(false);
        }
        (self.places, self.place) = (self.places_of(entry)?, 0);
        Ok(true)
    }

    fn places_of(&self, entry: &Entry) -> Result<Vec<i64>> {
        let mut places = Places::default();
        match self.detail {
            Detail::Full => read_places(&entry.places, &mut places)?,
            Detail::Columns => read_columns(&entry.places, &mut places)?,
            Detail::None => {}
        }
        places.end_row(entry.rowid);
        Ok(if places.len() > 0 {
            places.row(0).1.to_vec()
        } else {
            Vec::new()
        })
    }

    /// (`fts5VocabInstanceNext()`)
    fn next_instance(&mut self) -> Result<bool> {
        self.place += 1;
        while self.detail == Detail::None || self.place >= self.places.len() {
            self.read_entry()?;
            if !self.new_instance()? {
                return Ok(false);
            }
            if self.detail == Detail::None || !self.places.is_empty() {
                break;
            }
        }
        Ok(true)
    }

    fn count(&mut self, entry: &Entry) -> Result<()> {
        let places = self.places_of(entry)?;
        if self.each == Each::Word {
            self.counts[0].0 += 1;
            if self.detail == Detail::Full {
                self.counts[0].1 += places.len() as i64;
            }
            return Ok(());
        }
        if self.detail == Detail::None {
            self.counts[0].0 += 1;
            return Ok(());
        }
        let mut before = None;
        for place in places {
            let column = usize::try_from(place >> 32).unwrap_or(usize::MAX);
            let Some((rows, all)) = self.counts.get_mut(column) else {
                return damaged();
            };
            if before != Some(column) {
                *rows += 1;
                before = Some(column);
            }
            if self.detail == Detail::Full {
                *all += 1;
            }
        }
        Ok(())
    }

    /// Goes to the next column that has the word.
    fn find_column(&mut self) -> bool {
        let rest = &self.counts[self.column.min(self.counts.len())..];
        match rest.iter().position(|(rows, _)| *rows > 0) {
            Some(more) => {
                self.column += more;
                true
            }
            None => false,
        }
    }

    fn advance(&mut self) -> Result<bool> {
        if self.each == Each::Instance {
            return self.next_instance();
        }
        self.column += 1;
        if self.each == Each::Column && self.find_column() {
            return Ok(true);
        }
        let Some(mut entry) = self.entry.take() else {
            return Ok(false);
        };
        if self.is_after(&entry.word[1..]) {
            return Ok(false);
        }
        self.word = entry.word[1..].to_vec();
        self.counts.fill((0, 0));
        loop {
            self.count(&entry)?;
            self.read_entry()?;
            let is_same = |next: &Entry| next.word == entry.word;
            if !self.entry.as_ref().is_some_and(is_same) {
                break;
            }
            entry = self.entry.take().unwrap_or_default();
        }
        self.column = 0;
        if self.each == Each::Column && !self.find_column() {
            return damaged();
        }
        Ok(true)
    }
}

impl Rows for Words {
    /// (`fts5VocabFilterMethod()`)
    fn begin(&mut self, asked: &Asked) -> Result<(bool, i64)> {
        let first = asked.equal.or(asked.first);
        let mut word = vec![b'0'];
        word.extend(first.and_then(text_of).unwrap_or_default());
        self.last = match asked.equal {
            // (No word is empty.)
            Some(equal) => Some(text_of(equal).unwrap_or_default()),
            None => asked.last.map(|last| text_of(last).unwrap_or_default()),
        };
        let mut store = &self.shadow;
        self.structure = store.block(STRUCTURE)?;
        self.changes = self.conn.total_changes();
        self.entries = Some(Entries::from(&mut store, self.detail, &word)?);
        self.read_entry()?;
        self.column = self.counts.len();
        self.counts.fill((0, 0));
        if self.each != Each::Instance {
            return Ok((self.advance()?, 1));
        }
        let mut is_there = self.new_instance()?;
        if self.detail == Detail::None {
            return Ok((is_there, 0));
        }
        if is_there && self.places.is_empty() {
            is_there = self.next_instance()?;
        }
        Ok((is_there, 1))
    }

    fn next(&mut self) -> Result<bool> {
        self.test_structure()?;
        self.advance()
    }

    /// (`fts5VocabColumnMethod()`)
    fn value(&self, column: usize) -> Value {
        let count = |n: i64| {
            if n > 0 {
                Value::from_i64(n)
            } else {
                Value::Null
            }
        };
        let name = |at: i64| {
            let name = usize::try_from(at).ok().and_then(|at| self.columns.get(at));
            name.map_or(Value::Null, |name| {
                text_value(Some(name.as_bytes().to_vec()))
            })
        };
        let (rows, all) = self.counts.get(self.column).copied().unwrap_or((0, 0));
        match (self.each, column) {
            (_, 0) => text_value(Some(self.word.clone())),
            (Each::Word, 1) | (Each::Column, 2) => count(rows),
            (Each::Word, _) | (Each::Column, 3) => count(all),
            (Each::Column, _) if self.detail == Detail::None => Value::Null,
            (Each::Column, _) => name(self.column as i64),
            (Each::Instance, 1) => {
                Value::from_i64(self.entry.as_ref().map_or(0, |entry| entry.rowid))
            }
            (Each::Instance, _) => match (self.places.get(self.place), column) {
                (None, _) => Value::Null,
                (Some(place), 2) => name(place >> 32),
                (Some(place), _) if self.detail == Detail::Full => {
                    Value::from_i64(place & 0x7fff_ffff)
                }
                (Some(_), _) => Value::Null,
            },
        }
    }
}

/// The words of an FTS3 or FTS4 table. (`Fts3auxCursor`)
struct OldWords {
    conn: Arc<Connection>,
    database: String,
    table: String,
    reader: Option<Counts>,
    language: i64,
    last: Option<Vec<u8>>,
    word: Vec<u8>,
    /// How many rows have the word, and how often; then the same of each column.
    counts: Vec<(i64, i64)>,
    at: usize,
}

/// A text up to its first zero byte, as C has it.
fn until_zero(value: &Value) -> Vec<u8> {
    let mut text = text_of(value).unwrap_or_default();
    let end = text.iter().position(|b| *b == 0).unwrap_or(text.len());
    text.truncate(end);
    text
}

impl OldWords {
    fn advance(&mut self) -> Result<bool> {
        self.at += 1;
        let rest = &self.counts[self.at.min(self.counts.len())..];
        if let Some(more) = rest.iter().position(|(rows, _)| *rows > 0) {
            self.at += more;
            return Ok(true);
        }
        let Some((word, counts)) = self.reader.as_mut().map_or(Ok(None), Counts::next)? else {
            return Ok(false);
        };
        if self.last.as_ref().is_some_and(|last| word > *last) {
            return Ok(false);
        }
        (self.word, self.counts, self.at) = (word, counts, 0);
        Ok(true)
    }
}

impl Rows for OldWords {
    /// (`fts3auxFilterMethod()`)
    fn begin(&mut self, asked: &Asked) -> Result<(bool, i64)> {
        let first = asked.equal.or(asked.first).map(until_zero);
        self.last = asked.equal.or(asked.last).map(until_zero);
        self.language = asked
            .language
            .map_or(0, |value| i64::from(integer_of(value) as i32).max(0));
        self.counts.clear();
        let found = find_all(&self.conn, Some(&self.database), |id, database| {
            Some((id, database.to_string()))
        });
        let Some((id, database)) = found else {
            return Err(LOGIC.to_string());
        };
        // (Only the names of the tables count.)
        let table = format!("{}_segdir", self.table);
        let of_schema = |s: &tc::schema::Schema| s.get_btree_table(NamespaceId::ROOT, &table);
        if self.conn.with_schema(id, of_schema).is_none() {
            return Err(LOGIC.to_string());
        }
        let meta = VTabMeta::from_spec(&self.table, VTabEngine::Fts4, &[], None);
        let shadow = Shadow::new(&self.conn, (id, &database), &meta);
        let first = first.unwrap_or_default();
        self.reader = Some(Counts::new(shadow, self.language, &first)?);
        Ok((self.advance()?, 1))
    }

    fn next(&mut self) -> Result<bool> {
        self.advance()
    }

    fn value(&self, column: usize) -> Value {
        let (rows, all) = self.counts.get(self.at).copied().unwrap_or((0, 0));
        match column {
            0 => text_value(Some(self.word.clone())),
            1 if self.at == 0 => Value::build_text("*"),
            1 => Value::from_i64(self.at as i64 - 1),
            2 => Value::from_i64(rows),
            3 => Value::from_i64(all),
            _ => Value::from_i64(self.language),
        }
    }
}

/// The words that a tokenizer finds. (`Fts3tokCursor`)
struct Tokens {
    tokenizer: Tokenizer,
    input: Value,
    /// Each word, and where it begins and ends.
    rows: Vec<(Vec<u8>, usize, usize)>,
    at: usize,
}

impl Rows for Tokens {
    fn begin(&mut self, asked: &Asked) -> Result<(bool, i64)> {
        (self.rows, self.at) = (Vec::new(), 0);
        let Some(input) = asked.equal else {
            return Err(LOGIC.to_string());
        };
        let text = text_of(input).unwrap_or_default();
        self.input = text_value(Some(text.clone()));
        self.tokenizer.words(&text, &mut |word, start, end| {
            self.rows.push((word.to_vec(), start, end));
        });
        Ok((!self.rows.is_empty(), 1))
    }

    fn next(&mut self) -> Result<bool> {
        self.at += 1;
        Ok(self.at < self.rows.len())
    }

    fn value(&self, column: usize) -> Value {
        let Some((word, start, end)) = self.rows.get(self.at) else {
            return Value::Null;
        };
        match column {
            0 => self.input.clone(),
            1 => text_value(Some(word.clone())),
            2 => Value::from_i64(*start as i64),
            3 => Value::from_i64(*end as i64),
            _ => Value::from_i64(self.at as i64),
        }
    }
}
