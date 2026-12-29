// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
// The result-code texts of `errstr` and the quoting of `escape_q` follow
// SQLite 3.45.1 (`src/main.c` `sqlite3ErrStr`, `src/printf.c` `%q`), which
// its authors dedicated to the public domain.
//! The database engine under `SQLite3` and the PDO `SQLite` driver: Turso
//! (`turso_core`), an in-process reimplementation of `SQLite` in Rust, behind
//! the handles and result codes of the `SQLite` C API that `ext/sqlite3` and
//! `ext/pdo_sqlite` are written against.
//!
//! * [`Connection`] — a database connection (`sqlite3*`);
//! * [`RawStatement`] — a prepared statement (`sqlite3_stmt*`) that keeps its
//!   connection alive;
//! * [`RawBlob`] — an incremental BLOB handle (`sqlite3_blob*`).
//!
//! Every call keeps the `SQLite` contract the extensions rely on: result codes,
//! the last error of the connection (`sqlite3_errcode()` /
//! `sqlite3_errmsg()`), `SQLITE_MISUSE` for calls on finalized or busy
//! objects, a NULL statement for SQL without any statement.
//!
//! User-defined functions, aggregates and collations are Rust trait objects
//! ([`ScalarFunction`], [`AggregateFunction`], [`CollationFunction`])
//! registered as Turso native functions and collations. They need the PHP
//! host (to call user callables). Turso only invokes them synchronously from
//! inside `prepare`/`step`, so every such call is wrapped in [`enter`], which
//! publishes the current call context ([`Cx`]) in a thread-local stack for
//! the duration of the call; handlers fetch it back with [`with_scope`].

use crate::authorize::{self, Stop};
use crate::beside::{apart, Joined};
use crate::compat::{self, Instead};
use crate::dialect::Opens;
use crate::disk::{self, DiskIo, FileState, DB_MAGIC};
use crate::gate::{self, Gate};
use crate::host::Cx;
use crate::panics;
use crate::reading::Reading;
use crate::{collations, dialect, explain, joins, messages, pragmas, rewrite, sorter, texts};
use php_runtime::fiber_local::FiberLocal;
use php_runtime::Value;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::c_int;
use std::fmt::Write as _;
use std::num::NonZero;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use turso_core as tc;
use turso_core::types::IOResultOr;
use turso_core::{IOResult, Insn, LimboError, Numeric, IO as _};

/// `SQLITE_OK`.
pub(crate) const SQLITE_OK: i32 = 0;
/// `SQLITE_ERROR`.
pub(crate) const SQLITE_ERROR: i32 = 1;
/// `SQLITE_INTERNAL`.
const SQLITE_INTERNAL: i32 = 2;
/// `SQLITE_ABORT`.
const SQLITE_ABORT: i32 = 4;
/// `SQLITE_BUSY`.
pub(crate) const SQLITE_BUSY: i32 = 5;
/// `SQLITE_LOCKED`.
pub(crate) const SQLITE_LOCKED: i32 = 6;
/// `SQLITE_NOMEM`.
pub(crate) const SQLITE_NOMEM: i32 = 7;
/// `SQLITE_READONLY`.
const SQLITE_READONLY: i32 = 8;
/// `SQLITE_INTERRUPT`.
pub(crate) const SQLITE_INTERRUPT: i32 = 9;
/// `SQLITE_IOERR`: "disk I/O error".
const SQLITE_IOERR: i32 = 10;
/// `SQLITE_CORRUPT`.
const SQLITE_CORRUPT: i32 = 11;
/// `SQLITE_NOTFOUND`.
pub(crate) const SQLITE_NOTFOUND: i32 = 12;
/// `SQLITE_FULL`: "database or disk is full".
const SQLITE_FULL: i32 = 13;
/// `SQLITE_CANTOPEN`.
const SQLITE_CANTOPEN: i32 = 14;
/// `SQLITE_TOOBIG`.
pub(crate) const SQLITE_TOOBIG: i32 = 18;
/// `SQLITE_CONSTRAINT`.
pub(crate) const SQLITE_CONSTRAINT: i32 = 19;
/// `SQLITE_MISUSE`.
pub(crate) const SQLITE_MISUSE: i32 = 21;
/// `SQLITE_NOLFS`.
pub(crate) const SQLITE_NOLFS: i32 = 22;
/// `SQLITE_AUTH`.
const SQLITE_AUTH: i32 = 23;
/// `SQLITE_RANGE`.
const SQLITE_RANGE: i32 = 25;
/// `SQLITE_NOTADB`.
const SQLITE_NOTADB: i32 = 26;
/// `SQLITE_ROW`.
pub(crate) const SQLITE_ROW: i32 = 100;
/// `SQLITE_DONE`.
pub(crate) const SQLITE_DONE: i32 = 101;
/// `SQLITE_ABORT_ROLLBACK` (`SQLITE_ABORT | (2<<8)`).
const SQLITE_ABORT_ROLLBACK: i32 = SQLITE_ABORT | (2 << 8);

/// `SQLITE_INTEGER`.
pub(crate) const SQLITE_INTEGER: i32 = 1;
/// `SQLITE_FLOAT`.
pub(crate) const SQLITE_FLOAT: i32 = 2;
/// `SQLITE_TEXT`.
pub(crate) const SQLITE_TEXT: i32 = 3;
/// `SQLITE_BLOB`.
pub(crate) const SQLITE_BLOB: i32 = 4;
/// `SQLITE_NULL`.
pub(crate) const SQLITE_NULL: i32 = 5;
/// `SQLITE_UTF8`.
pub(crate) const SQLITE_UTF8: i32 = 1;
/// `SQLITE_DETERMINISTIC` (a function flag).
const SQLITE_DETERMINISTIC: i64 = 0x800;

/// `SQLITE_OPEN_READONLY`.
const SQLITE_OPEN_READONLY: i32 = 0x1;
/// `SQLITE_OPEN_READWRITE`.
const SQLITE_OPEN_READWRITE: i32 = 0x2;
/// `SQLITE_OPEN_CREATE`.
const SQLITE_OPEN_CREATE: i32 = 0x4;
/// `SQLITE_OPEN_URI`.
pub(crate) const SQLITE_OPEN_URI: i32 = 0x40;
/// `SQLITE_OPEN_MEMORY`.
const SQLITE_OPEN_MEMORY: i32 = 0x80;

/// `SQLITE_ATTACH` authorizer action code.
pub(crate) const SQLITE_ATTACH: i32 = 24;
/// `SQLITE_DENY` authorizer result.
pub(crate) const SQLITE_DENY: i32 = 1;
/// `SQLITE_IGNORE` authorizer result.
pub(crate) const SQLITE_IGNORE: i32 = 2;

/// `SQLITE_MAX_LENGTH`, the largest string `sqlite3_mprintf()` builds.
const SQLITE_MAX_LENGTH: usize = 1_000_000_000;

thread_local! {
    /// The active call contexts of each fiber (innermost last): a callback
    /// that suspends its fiber leaves the call it belongs to unfinished
    /// while others begin and end.
    static SCOPES: FiberLocal<Vec<*mut Cx<'static>>> = const { FiberLocal::new(Vec::new()) };
    /// Alive until thread-local teardown reaches it; see [`engine_tls_alive`].
    static ENGINE_TLS_MARK: TlsMark = const { TlsMark };
    /// This thread's connections to file databases ([`checkpoint_open_files`]).
    static LIVE_FILES: RefCell<Vec<std::rc::Weak<Connection>>> = const { RefCell::new(Vec::new()) };
}

/// What a connection has seen of a database file ([`Connection::look`]).
#[derive(Clone, Copy)]
struct Seen {
    /// [`FileState::changes`] when it began to read it last.
    changes: u32,
    /// Whether the file had all that was committed then.
    whole: bool,
}

impl Seen {
    /// Of a file that wasn't looked at yet.
    const NOTHING: Seen = Seen {
        changes: 0,
        whole: false,
    };
}

/// The database `id` in [`Connection::reading`].
fn database_bit(id: usize) -> u64 {
    u32::try_from(id)
        .ok()
        .and_then(|id| 1_u64.checked_shl(id))
        .unwrap_or(0)
}

/// Those of [`LIVE_FILES`] that are open.
fn live_files() -> Vec<Rc<Connection>> {
    LIVE_FILES.with(|l| {
        let l = l.borrow();
        l.iter().filter_map(std::rc::Weak::upgrade).collect()
    })
}

/// The value of [`ENGINE_TLS_MARK`]: it only needs a destructor, so that
/// teardown destroys it.
struct TlsMark;

impl Drop for TlsMark {
    fn drop(&mut self) {}
}

/// Registers the thread-locals the engine uses when a connection closes: its
/// buffer cache (an engine buffer returns itself to it when dropped) and its
/// random numbers (each new log starts with some), then [`ENGINE_TLS_MARK`].
/// Thread-local teardown runs in the reverse order of registration, so it
/// destroys the mark before them.
fn prime_engine_tls() {
    drop(tc::Buffer::new_temporary(1));
    let _ = tc::IO::generate_random_number(&tc::MemoryIO::new());
    let _ = ENGINE_TLS_MARK.try_with(|_| ());
}

/// Whether engine objects can still be dropped. Persistent PDO handles live
/// in a thread-local and are dropped by thread-local teardown at process
/// exit, possibly after the engine's buffer cache is gone, when dropping an
/// engine object would panic. Once teardown has passed the mark, engine
/// objects are leaked instead; the process is ending.
fn engine_tls_alive() -> bool {
    ENGINE_TLS_MARK.try_with(|_| ()).is_ok()
}

/// Runs `f` (which performs database calls that may invoke user callbacks)
/// with `cx` published as the current call context.
pub(crate) fn enter<R>(cx: &mut Cx<'_>, f: impl FnOnce() -> R) -> R {
    struct Pop;
    impl Drop for Pop {
        fn drop(&mut self) {
            SCOPES.with(|s| {
                s.get().borrow_mut().pop();
            });
        }
    }
    let raw: *mut Cx<'_> = cx;
    // Only the lifetime parameter is erased; the pointer is removed from the
    // stack (by `Pop`) before `cx`'s borrow ends.
    let raw = raw.cast::<Cx<'static>>();
    SCOPES.with(|s| s.get().borrow_mut().push(raw));
    let _pop = Pop;
    f()
}

/// Gives a callback handler access to the innermost call context (`None` when
/// a callback runs outside any [`enter`], e.g. from a destructor).
pub(crate) fn with_scope<R>(f: impl for<'s, 'h> FnOnce(Option<&'s mut Cx<'h>>) -> R) -> R {
    let top = SCOPES.with(|s| s.get().borrow().last().copied());
    match top {
        // SAFETY: the pointer was pushed by `enter` from a live `&mut Cx`
        // whose borrow outlives the `enter` call, and it is popped before
        // `enter` returns. `enter`'s closure never touches that `Cx` itself
        // (it is mutably borrowed by `enter`), so this is the only live
        // access path while the engine runs the callback. Nested `enter`
        // calls push reborrows derived from this reference and pop them
        // before control returns here; those of other fibers are on stacks
        // of their own (`FiberLocal`).
        Some(raw) => f(Some(unsafe { &mut *raw })),
        None => f(None),
    }
}

/// The bytes of PHP text up to the first NUL byte, as C code receiving a
/// `char *` sees them.
fn until_nul(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    &bytes[..end]
}

/// PHP bytes as engine text. The engine keeps text as UTF-8, so invalid
/// sequences become U+FFFD.
fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `sqlite3_libversion()`: the `SQLite` version the engine is compatible with.
pub(crate) fn libversion() -> String {
    turso_sqlite::SQLITE_VERSION.to_string()
}

/// `sqlite3_libversion_number()`.
pub(crate) fn libversion_number() -> i32 {
    turso_sqlite::SQLITE_VERSION_NUMBER
}

/// `sqlite3_errstr(rc)` (`sqlite3ErrStr()`).
pub(crate) fn errstr(rc: i32) -> Vec<u8> {
    const MESSAGES: [Option<&str>; 29] = [
        Some("not an error"),
        Some("SQL logic error"),
        None,
        Some("access permission denied"),
        Some("query aborted"),
        Some("database is locked"),
        Some("database table is locked"),
        Some("out of memory"),
        Some("attempt to write a readonly database"),
        Some("interrupted"),
        Some("disk I/O error"),
        Some("database disk image is malformed"),
        Some("unknown operation"),
        Some("database or disk is full"),
        Some("unable to open database file"),
        Some("locking protocol"),
        None,
        Some("database schema has changed"),
        Some("string or blob too big"),
        Some("constraint failed"),
        Some("datatype mismatch"),
        Some("bad parameter or other API misuse"),
        None,
        Some("authorization denied"),
        None,
        Some("column index out of range"),
        Some("file is not a database"),
        Some("notification message"),
        Some("warning message"),
    ];
    let text = match rc {
        SQLITE_ABORT_ROLLBACK => "abort due to ROLLBACK",
        SQLITE_ROW => "another row available",
        SQLITE_DONE => "no more rows available",
        _ => usize::try_from(rc & 0xff)
            .ok()
            .and_then(|i| MESSAGES.get(i).copied().flatten())
            .unwrap_or("unknown error"),
    };
    text.as_bytes().to_vec()
}

/// `sqlite3_errmsg(NULL)` ("out of memory").
pub(crate) fn errmsg_null() -> Vec<u8> {
    errstr(SQLITE_NOMEM)
}

/// `sqlite3_errcode(NULL)` (`SQLITE_NOMEM`).
pub(crate) fn errcode_null() -> i32 {
    SQLITE_NOMEM
}

/// The single quotes in `s`.
fn bytecount_quotes(s: &[u8]) -> usize {
    s.split(|&b| b == b'\'').count() - 1
}

/// `sqlite3_mprintf("%q", s)`: doubles single quotes (stops at NUL). `None`
/// when the result would exceed `SQLITE_MAX_LENGTH`, where `SQLite` gives a
/// NULL pointer.
pub(crate) fn escape_q(s: &[u8]) -> Option<Vec<u8>> {
    let s = until_nul(s);
    let quotes = bytecount_quotes(s);
    // printf.c sizes its buffer as length + quotes + 3 and refuses one
    // larger than the accumulator's limit.
    if s.len() + quotes + 3 > SQLITE_MAX_LENGTH {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() + quotes);
    for &b in s {
        out.push(b);
        if b == b'\'' {
            out.push(b'\'');
        }
    }
    Some(out)
}

/// The engine's refusal of a write on a `query_only` connection, which is
/// how a connection opened read-only on a database that is open read-write
/// elsewhere in the process refuses writes.
const QUERY_ONLY_REFUSALS: [&str; 2] = [
    "Cannot execute write statement in query_only mode",
    "Cannot execute VACUUM in query_only mode",
];

/// The extended code of `unixWrite()` and the like for a file that can't be
/// read or written. One that can't be opened has the engine's code.
fn io_error_code(err: &LimboError) -> Option<i32> {
    use std::io::ErrorKind;
    let LimboError::CompletionError(err) = err else {
        return None;
    };
    let (kind, what) = match err {
        tc::CompletionError::IOError(_, "open") => return None,
        tc::CompletionError::IOError(kind, what) => (*kind, *what),
        #[cfg(unix)]
        tc::CompletionError::RustixIOError(err) => (err.kind(), ""),
        tc::CompletionError::ShortWrite => (ErrorKind::StorageFull, ""),
        _ => return None,
    };
    if kind == ErrorKind::StorageFull {
        return Some(SQLITE_FULL);
    }
    let of = match what {
        "pread" => 1,
        "pwrite" | "pwritev" => 3,
        "sync" => 4,
        "truncate" => 6,
        "metadata" => 7,
        _ => 0,
    };
    Some(SQLITE_IOERR | (of << 8))
}

/// The code and message an engine error leaves on the connection: the
/// extended result code (which `sqlite3_errcode()` masks to the primary
/// one) and `SQLite`'s text. `SQLITE_BUSY`, `SQLITE_INTERRUPT` and
/// `SQLITE_READONLY` carry `SQLite`'s standard texts.
fn error_state(err: LimboError) -> (i32, Option<Vec<u8>>) {
    match &err {
        LimboError::ParseError(m) if QUERY_ONLY_REFUSALS.contains(&m.as_str()) => {
            return (SQLITE_READONLY, None)
        }
        LimboError::Busy
        | LimboError::BusySnapshot
        | LimboError::Interrupt
        | LimboError::ReadOnly => {
            return (err.sqlite_extended_result_code(), None);
        }
        // The engine says what of the page is wrong; SQLite doesn't.
        LimboError::Corrupt(m) if panics::is_damage(m) => return (SQLITE_CORRUPT, None),
        LimboError::InternalError(m) if m.starts_with(panics::FAULT) => {
            return (SQLITE_INTERNAL, Some(m.clone().into_bytes()));
        }
        _ => {}
    }
    if let Some(code) = io_error_code(&err) {
        return (code, None);
    }
    let code = err.sqlite_extended_result_code();
    let msg = err.into_sqlite_error().to_string();
    if msg.starts_with("I/O error: short read on page ") {
        return (SQLITE_CORRUPT, None);
    }
    (code, Some(msg.into_bytes()))
}

/// Runs `stmt` to its next row (`true`) or its end (`false`), driving the
/// engine's I/O. Constraint violations keep their kind, for the extended
/// result code.
pub(crate) fn step_blocking(stmt: &mut tc::Statement) -> Result<bool, LimboError> {
    step_unless(stmt, || false)
}

/// [`step_blocking`], but where the engine waits for another process only
/// `unless` that is of no use.
fn step_unless(stmt: &mut tc::Statement, unless: impl Fn() -> bool) -> Result<bool, LimboError> {
    let done = panics::caught(|| step_to_row(stmt, unless)).unwrap_or_else(|fault| {
        // The engine didn't end this run: the reset undoes what it wrote and
        // gives its locks back.
        let _ = panics::caught(|| stmt.reset_best_effort());
        Err(fault)
    });
    if let Err(e) = &done {
        crate::reading::failed(stmt, e);
    }
    done
}

fn step_to_row(stmt: &mut tc::Statement, unless: impl Fn() -> bool) -> Result<bool, LimboError> {
    loop {
        match stmt.step_with_structured_errors()? {
            tc::StepResult::Row => return Ok(true),
            tc::StepResult::Done => return Ok(false),
            tc::StepResult::Interrupt => return Err(LimboError::Interrupt),
            tc::StepResult::Busy => return Err(LimboError::Busy),
            tc::StepResult::Sleep { duration } => {
                if unless() {
                    return Err(LimboError::Busy);
                }
                if !duration.is_zero() {
                    std::thread::sleep(duration);
                }
            }
            tc::StepResult::IO | tc::StepResult::Yield => {
                stmt._io().step()?;
            }
        }
    }
}

/// Ends the read transaction in which queries have joined others.
fn end_reading(conn: &Arc<tc::Connection>) {
    let _preparing = dialect::preparing(conn);
    for sql in ["BEGIN", "COMMIT"] {
        let _ = conn.execute(sql);
    }
}

/// The databases `stmt` opens, with the version of the schema it was compiled
/// for.
fn databases(stmt: &tc::Statement) -> impl Iterator<Item = (usize, u32)> + '_ {
    let program = stmt.get_program();
    program.insns.iter().filter_map(|insn| match insn {
        Insn::Transaction {
            db, schema_cookie, ..
        } => Some((*db, *schema_cookie)),
        _ => None,
    })
}

/// Goes on with the pages the connection has, after a commit of its own. When
/// the log has more than 1,000 pages, the engine then moves them into the
/// database, and would take that for a change by somebody else: it would drop
/// its pages, and the queries that are open would end there, without an error.
/// `false` when somebody else has written since.
fn keep_pages(conn: &tc::Connection) -> bool {
    let pager = conn.get_pager();
    let Some(wal) = pager.wal() else {
        return true;
    };
    let ours = pager.wal_pos();
    let kept = !wal.mvcc_refresh_if_db_changed() || pager.wal_pos() == ours;
    if !kept {
        pager.clear_page_cache(false);
        pager.set_schema_cookie(None);
    }
    kept
}

/// `sql` from its first statement on: without the whitespace, the comments and
/// the empty statements before it. The engine skips a leading `;` too, so
/// what is asked about a statement must not stop there.
fn skip_space(sql: &[u8]) -> &[u8] {
    let mut i = 0;
    loop {
        while sql
            .get(i)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b';')
        {
            i += 1;
        }
        if sql[i..].starts_with(b"--") {
            i += sql[i..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(sql.len() - i, |n| n + 1);
        } else if sql[i..].starts_with(b"/*") {
            i += sql[i + 2..]
                .windows(2)
                .position(|w| w == b"*/")
                .map_or(sql.len() - i, |n| n + 4);
        } else {
            break;
        }
    }
    &sql[i..]
}

/// `sql` past the keyword `kw` (lowercase) it starts with, after whitespace
/// and comments.
fn after_keyword<'a>(sql: &'a [u8], kw: &[u8]) -> Option<&'a [u8]> {
    let rest = skip_space(sql);
    (rest.len() >= kw.len()
        && rest[..kw.len()].eq_ignore_ascii_case(kw)
        && !rest
            .get(kw.len())
            .is_some_and(|&b| b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80))
    .then(|| &rest[kw.len()..])
}

/// Whether `sql` starts with the keyword `kw` (lowercase), after whitespace
/// and comments.
fn starts_with_keyword(sql: &[u8], kw: &[u8]) -> bool {
    after_keyword(sql, kw).is_some()
}

/// Whether `sql` starts with `BEGIN EXCLUSIVE`.
fn is_begin_exclusive(sql: &[u8]) -> bool {
    after_keyword(sql, b"begin").is_some_and(|rest| starts_with_keyword(rest, b"exclusive"))
}

/// Whether `sql` starts with `BEGIN IMMEDIATE`.
fn is_begin_immediate(sql: &[u8]) -> bool {
    after_keyword(sql, b"begin").is_some_and(|rest| starts_with_keyword(rest, b"immediate"))
}

/// Whether `sql` starts with `BEGIN`.
fn is_begin_tx(sql: &[u8]) -> bool {
    starts_with_keyword(sql, b"begin")
}

/// Whether `sql` ends a transaction (`COMMIT`, `END`, `ROLLBACK [TRANSACTION]`,
/// excluding `ROLLBACK [TRANSACTION] TO <savepoint>`).
fn is_end_tx(sql: &[u8]) -> bool {
    if starts_with_keyword(sql, b"commit") || starts_with_keyword(sql, b"end") {
        return true;
    }
    let Some(rest) = after_keyword(sql, b"rollback") else {
        return false;
    };
    let rest = after_keyword(rest, b"transaction").unwrap_or(rest);
    after_keyword(rest, b"to").is_none()
}

/// Whether `stmt` may write to the database file; `ends_tx` is [`is_end_tx`].
fn writes(stmt: &tc::Statement, ends_tx: bool) -> bool {
    ends_tx || !stmt.get_program().is_readonly()
}

/// Whether `sql` is `PRAGMA [schema.]integrity_check` or `quick_check`.
fn is_integrity_pragma(sql: &[u8]) -> bool {
    let Some(rest) = after_keyword(sql, b"pragma") else {
        return false;
    };
    let toks = compat::tokens(rest);
    let name = match toks.as_slice() {
        [_, dot, n, ..] if dot.is(rest, ".") => n.name(rest),
        [n, ..] => n.name(rest),
        _ => return false,
    };
    name.eq_ignore_ascii_case("integrity_check") || name.eq_ignore_ascii_case("quick_check")
}

/// Whether `sql` is a `SELECT ... FROM ...` without a top-level `ORDER BY`,
/// whose row order `PRAGMA reverse_unordered_selects = 1` reverses.
fn is_unordered_select(sql: &[u8]) -> bool {
    use turso_core::ast::{Cmd, OneSelect, Stmt};
    if !starts_with_keyword(sql, b"select") && !starts_with_keyword(sql, b"with") {
        return false;
    }
    let Some(Ok(Cmd::Stmt(Stmt::Select(select)))) = turso_parser::parser::Parser::new(sql).next()
    else {
        return false;
    };
    if !select.order_by.is_empty() {
        return false;
    }
    matches!(
        select.body.select,
        OneSelect::Select { from: Some(_), .. }
    )
}

/// Formats a `tc::Value` as an inline SQL literal for recursive trigger substitution.
fn sql_literal(val: &tc::Value) -> String {
    match val {
        tc::Value::Null => "NULL".to_string(),
        tc::Value::Numeric(Numeric::Integer(i)) => i.to_string(),
        tc::Value::Numeric(Numeric::Float(f)) => {
            let f = f64::from(*f);
            if f.is_finite() {
                format!("{f:?}")
            } else {
                "NULL".to_string()
            }
        }
        tc::Value::Text(t) => format!("'{}'", t.as_str().replace('\'', "''")),
        tc::Value::Blob(b) => {
            let mut s = String::with_capacity(b.len() * 2 + 3);
            s.push_str("X'");
            for byte in b {
                let _ = write!(s, "{byte:02X}");
            }
            s.push('\'');
            s
        }
    }
}

/// Substitutes `NEW.<col>` or `OLD.<col>` references in an expression with SQL
/// literal AST nodes for `values` (`(col_name, value)` pairs + optional `rowid`).
fn substitute_trigger_expr(
    expr: &mut tc::ast::Expr,
    qualifier: &str,
    rowid: i64,
    cols: &[(String, tc::Value)],
) {
    use tc::ast::{Expr, Literal};
    let to_expr = |v: &tc::Value| -> Expr {
        match v {
            tc::Value::Null => Expr::Literal(Literal::Null),
            tc::Value::Numeric(Numeric::Integer(i)) => Expr::Literal(Literal::Numeric(i.to_string())),
            tc::Value::Numeric(Numeric::Float(f)) => {
                Expr::Literal(Literal::Numeric(format!("{:?}", f64::from(*f))))
            }
            tc::Value::Text(t) => {
                Expr::Literal(Literal::String(format!("'{}'", t.as_str().replace('\'', "''"))))
            }
            tc::Value::Blob(b) => {
                let mut hex = String::with_capacity(b.len() * 2);
                for byte in b {
                    let _ = write!(hex, "{byte:02X}");
                }
                Expr::Literal(Literal::Blob(hex))
            }
        }
    };
    let _ = tc::walk_expr_mut(expr, &mut |e: &mut Expr| {
        if let Expr::Qualified(q, c) = e {
            if q.as_str().eq_ignore_ascii_case(qualifier) {
                let cname = c.as_str();
                if let Some((_, v)) = cols
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(cname))
                {
                    *e = to_expr(v);
                } else if cname.eq_ignore_ascii_case("rowid")
                    || cname.eq_ignore_ascii_case("_rowid_")
                    || cname.eq_ignore_ascii_case("oid")
                {
                    *e = Expr::Literal(Literal::Numeric(rowid.to_string()));
                }
            }
        }
        Ok(tc::WalkControl::Continue)
    });
}

fn substitute_trigger_cmd(
    cmd: &mut tc::ast::TriggerCmd,
    qualifier: &str,
    rowid: i64,
    cols: &[(String, tc::Value)],
) {
    use tc::ast::{OneSelect, ResultColumn, TriggerCmd};
    match cmd {
        TriggerCmd::Insert { select, .. } => {
            match &mut select.body.select {
                OneSelect::Values(rows) => {
                    for row in rows {
                        for e in row {
                            substitute_trigger_expr(e, qualifier, rowid, cols);
                        }
                    }
                }
                OneSelect::Select {
                    columns,
                    where_clause,
                    ..
                } => {
                    for c in columns {
                        if let ResultColumn::Expr(e, _) = c {
                            substitute_trigger_expr(e, qualifier, rowid, cols);
                        }
                    }
                    if let Some(w) = where_clause {
                        substitute_trigger_expr(w, qualifier, rowid, cols);
                    }
                }
            }
        }
        TriggerCmd::Delete { where_clause, .. } => {
            if let Some(w) = where_clause {
                substitute_trigger_expr(w, qualifier, rowid, cols);
            }
        }
        TriggerCmd::Update {
            sets, where_clause, ..
        } => {
            for s in sets {
                substitute_trigger_expr(&mut s.expr, qualifier, rowid, cols);
            }
            if let Some(w) = where_clause {
                substitute_trigger_expr(w, qualifier, rowid, cols);
            }
        }
        TriggerCmd::Select(_) => {}
    }
}

/// Snapshot captured before a DML statement when `PRAGMA recursive_triggers = ON`.
struct RecursiveDml {
    auto_guard: Option<bool>,
    kind: RecursiveDmlKind,
}

enum RecursiveDmlKind {
    ReplaceOnly,
    Insert {
        table: String,
        col_names: Vec<String>,
        prev_rowids: HashSet<i64>,
        direct_count: usize,
    },
    Delete {
        table: String,
        col_names: Vec<String>,
        before_rows: HashMap<i64, Vec<tc::Value>>,
        direct_ids: HashSet<i64>,
    },
}

/// Tracks which connection currently holds a `BEGIN EXCLUSIVE` transaction on
/// each shared in-memory database (`cache=shared`), so another connection
/// contending with it receives `SQLite`'s `"database schema is locked: main"`.
static SHARED_EXCLUSIVE: LazyLock<Mutex<HashMap<String, usize>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn set_shared_exclusive(name: &str, owner: usize) {
    SHARED_EXCLUSIVE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(name.to_string(), owner);
}

fn clear_shared_exclusive(name: &str, owner: usize) {
    let mut map = SHARED_EXCLUSIVE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if map.get(name) == Some(&owner) {
        map.remove(name);
    }
}

fn shared_exclusive_held_by_other(name: &str, me: usize) -> bool {
    SHARED_EXCLUSIVE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(name)
        .is_some_and(|&owner| owner != me)
}

/// `sql` without the `EXPLAIN` or `EXPLAIN QUERY PLAN` it starts with.
fn without_explain(sql: &[u8]) -> &[u8] {
    let Some(rest) = after_keyword(sql, b"explain") else {
        return sql;
    };
    after_keyword(rest, b"query")
        .and_then(|r| after_keyword(r, b"plan"))
        .unwrap_or(rest)
}

/// The text of a quoted SQL string literal.
fn dequote(s: &str) -> String {
    s.strip_prefix('\'')
        .and_then(|t| t.strip_suffix('\''))
        .map_or_else(|| s.to_string(), |t| t.replace("''", "'"))
}

/// PHP's directory, which isn't always the process's.
fn current_dir() -> PathBuf {
    php_support::vcwd::current_dir().unwrap_or_default()
}

/// A file name for the engine, which opens files itself: a relative one
/// counts from PHP's directory, and that isn't always the process's.
fn full_name(name: &str) -> String {
    let full = |name: &str| {
        let full = php_support::vcwd::resolve(Path::new(name));
        full.to_string_lossy().into_owned()
    };
    if name.is_empty() || name == ":memory:" {
        return name.to_string();
    }
    let Some(rest) = name.strip_prefix("file:") else {
        return full(name);
    };
    // A URI. One without a path, or in memory, names no file.
    if rest.is_empty() || rest.starts_with(['/', '?', '#', ':']) || rest.contains("mode=memory") {
        return name.to_string();
    }
    let mut uri = "file:".to_string();
    for c in full(".").trim_end_matches('.').chars() {
        match c {
            '%' => uri.push_str("%25"),
            '?' => uri.push_str("%3f"),
            '#' => uri.push_str("%23"),
            c => uri.push(c),
        }
    }
    uri + rest
}

/// One authorizer call: the action code and its four arguments.
type AuthCall = (i32, [Option<String>; 4]);

/// The text of a file-name or name expression (`codeAttach`: a string
/// literal or a bare name; `NULL` otherwise).
fn name_argument(expr: &turso_core::ast::Expr) -> Option<String> {
    use turso_core::ast::{Expr, Literal};
    match expr {
        Expr::Literal(Literal::String(s)) => Some(dequote(s)),
        Expr::Id(n) | Expr::Name(n) => Some(n.as_str().to_string()),
        _ => None,
    }
}

/// The schema database name of a qualified name (`main` by default) and
/// whether it is `temp`.
fn schema_db(q: &turso_core::ast::QualifiedName) -> (String, bool) {
    let db = q
        .namespace
        .as_ref()
        .map_or_else(|| "main".to_string(), |n| n.as_str().to_string());
    let temp = db.eq_ignore_ascii_case("temp");
    (db, temp)
}

/// The authorizer calls of `DROP TABLE` / `DROP VIEW` (`sqlite3DropTable`).
fn drop_calls(q: &turso_core::ast::QualifiedName, view: bool) -> Vec<AuthCall> {
    const DELETE: i32 = 9;
    const DROP_TABLE: i32 = 11;
    const DROP_TEMP_TABLE: i32 = 13;
    const DROP_TEMP_VIEW: i32 = 15;
    const DROP_VIEW: i32 = 17;
    const READ: i32 = 20;
    const UPDATE: i32 = 23;
    let (db, temp) = schema_db(q);
    let code = match (view, temp) {
        (false, false) => DROP_TABLE,
        (false, true) => DROP_TEMP_TABLE,
        (true, false) => DROP_VIEW,
        (true, true) => DROP_TEMP_VIEW,
    };
    let name = Some(q.name.as_str().to_string());
    let schema = Some(
        if temp {
            "sqlite_temp_master"
        } else {
            "sqlite_master"
        }
        .to_string(),
    );
    let mut calls = vec![
        (DELETE, [schema.clone(), None, Some(db.clone()), None]),
        (code, [name.clone(), None, Some(db.clone()), None]),
        (DELETE, [name, None, Some(db.clone()), None]),
    ];
    if view {
        calls.extend(gone_calls(schema.as_ref(), &db, ["tbl_name", "type"]));
    } else {
        calls.extend([
            (DELETE, [schema.clone(), None, Some(db.clone()), None]),
            (
                READ,
                [
                    schema.clone(),
                    Some("tbl_name".to_string()),
                    Some(db.clone()),
                    None,
                ],
            ),
            (
                READ,
                [
                    schema.clone(),
                    Some("type".to_string()),
                    Some(db.clone()),
                    None,
                ],
            ),
            (
                UPDATE,
                [
                    schema.clone(),
                    Some("rootpage".to_string()),
                    Some(db.clone()),
                    None,
                ],
            ),
            (READ, [schema, Some("rootpage".to_string()), Some(db), None]),
        ]);
    }
    calls
}

/// The calls about the row of `sqlite_schema` a `CREATE TABLE` or `VIEW` fills
/// in (`sqlite3EndTable()`), for the schema table `schema` of `db`.
fn row_calls(schema: Option<&String>, db: &str) -> Vec<AuthCall> {
    const READ: i32 = 20;
    const UPDATE: i32 = 23;
    let call = |code: i32, column: &str| {
        let column = Some(column.to_string());
        (code, [schema.cloned(), column, Some(db.to_string()), None])
    };
    let mut calls: Vec<AuthCall> = ["type", "name", "tbl_name", "rootpage", "sql"]
        .iter()
        .map(|c| call(UPDATE, c))
        .collect();
    calls.push(call(READ, "ROWID"));
    calls
}

/// The calls about the row of `sqlite_schema` a `DROP` deletes, found by the
/// columns `by`.
fn gone_calls(schema: Option<&String>, db: &str, by: [&str; 2]) -> Vec<AuthCall> {
    const DELETE: i32 = 9;
    const READ: i32 = 20;
    let call = |code: i32, column: Option<&str>| {
        let column = column.map(str::to_string);
        (code, [schema.cloned(), column, Some(db.to_string()), None])
    };
    vec![
        call(DELETE, None),
        call(READ, Some(by[0])),
        call(READ, Some(by[1])),
    ]
}

/// Whether `stmt` drops an object the databases don't have, or not in the
/// one it names.
fn drops_nothing(conn: &Arc<tc::Connection>, stmt: &turso_core::ast::Stmt) -> bool {
    use turso_core::ast::Stmt;
    let (Stmt::DropTable { tbl_name: q, .. }
    | Stmt::DropView { view_name: q, .. }
    | Stmt::DropIndex { idx_name: q, .. }
    | Stmt::DropTrigger {
        trigger_name: q, ..
    }) = stmt
    else {
        return false;
    };
    let name = q.name.as_str();
    let given = q.namespace.as_ref().map(|n| n.as_str().to_string());
    let plain = given.as_ref().and_then(|given| {
        let rules = dialect::rules(conn)?;
        rules.attached_as(given)
    });
    let database = plain.or(given);
    let found = dialect::find_all(conn, database.as_deref(), |id, _| {
        conn.with_schema(id, |schema| match stmt {
            Stmt::DropIndex { .. } => schema
                .get_index_by_name(tc::NamespaceId::ROOT, name)
                .map(|_| ()),
            Stmt::DropTrigger { .. } => schema.get_trigger(tc::NamespaceId::ROOT, name).map(|_| ()),
            _ => None,
        })
    });
    found.is_none() && dialect::find(conn, database.as_deref(), name).is_none()
}

/// The authorizer calls `SQLite` makes while compiling the statement
/// at the start of `sql`: the statement's own action, column `SQLITE_READ`
/// calls, and for schema changes, the write to the schema table. With `all`
/// false, only an `ATTACH` is reported.
#[allow(clippy::too_many_lines)] // one arm per statement kind
fn authorizer_calls(
    sql: &[u8],
    all: bool,
    conn: Option<&std::sync::Arc<tc::Connection>>,
) -> Vec<AuthCall> {
    use turso_core::ast::{Cmd, PragmaBody, Stmt};
    const CREATE_INDEX: i32 = 1;
    const CREATE_TABLE: i32 = 2;
    const CREATE_TEMP_INDEX: i32 = 3;
    const CREATE_TEMP_TABLE: i32 = 4;
    const CREATE_TEMP_VIEW: i32 = 6;
    const CREATE_VIEW: i32 = 8;
    const DELETE: i32 = 9;
    const INSERT: i32 = 18;
    const PRAGMA: i32 = 19;
    const READ: i32 = 20;
    const TRANSACTION: i32 = 22;
    const UPDATE: i32 = 23;
    const DETACH: i32 = 25;
    const REINDEX: i32 = 27;
    const SAVEPOINT: i32 = 32;
    if !all && !starts_with_keyword(sql, b"attach") {
        return Vec::new();
    }
    let cmd = match turso_parser::parser::Parser::new(sql).next() {
        Some(Ok(cmd)) => cmd,
        // What the engine's parser refuses may still run in another form.
        Some(Err(_)) => {
            let parse = |blobs| rewrite::parse(&engine_sql(sql, blobs).0, None).ok();
            match parse(true).or_else(|| parse(false)) {
                Some((Some(cmd), _)) => cmd,
                _ => return Vec::new(),
            }
        }
        None => return Vec::new(),
    };
    let (Cmd::Stmt(stmt) | Cmd::Explain(stmt) | Cmd::ExplainQueryPlan { stmt, .. }) = cmd;
    let s = |t: &str| Some(t.to_string());
    let schema_table = |temp: bool| {
        s(if temp {
            "sqlite_temp_master"
        } else {
            "sqlite_master"
        })
    };
    let call = |code: i32, a: Option<String>, b: Option<String>, db: Option<String>| {
        (code, [a, b, db, None])
    };
    let there =
        |db: &str, name: &str| conn.is_some_and(|c| dialect::find(c, Some(db), name).is_some());
    // `SQLite` asks nothing about the drop of what isn't there.
    if conn.is_some_and(|c| drops_nothing(c, &stmt)) {
        return Vec::new();
    }
    match stmt {
        Stmt::Attach { expr, .. } => vec![call(SQLITE_ATTACH, name_argument(&expr), None, None)],
        _ if !all => Vec::new(),
        Stmt::CreateTable {
            temporary,
            tbl_name,
            ..
        } => {
            let (db, temp) = schema_db(&tbl_name);
            let temp = temp || temporary;
            let db = if temporary { "temp".to_string() } else { db };
            let mut calls = vec![
                call(INSERT, schema_table(temp), None, Some(db.clone())),
                call(
                    if temp {
                        CREATE_TEMP_TABLE
                    } else {
                        CREATE_TABLE
                    },
                    s(tbl_name.name.as_str()),
                    None,
                    Some(db.clone()),
                ),
            ];
            if !there(&db, tbl_name.name.as_str()) {
                calls.extend(row_calls(schema_table(temp).as_ref(), &db));
            }
            calls
        }
        Stmt::CreateView {
            temporary,
            view_name,
            ..
        } => {
            let (db, temp) = schema_db(&view_name);
            let temp = temp || temporary;
            let db = if temporary { "temp".to_string() } else { db };
            let mut calls = vec![
                call(INSERT, schema_table(temp), None, Some(db.clone())),
                call(
                    if temp { CREATE_TEMP_VIEW } else { CREATE_VIEW },
                    s(view_name.name.as_str()),
                    None,
                    Some(db.clone()),
                ),
            ];
            if !there(&db, view_name.name.as_str()) {
                calls.extend(row_calls(schema_table(temp).as_ref(), &db));
            }
            calls
        }
        Stmt::CreateIndex {
            idx_name,
            tbl_name,
            columns,
            if_not_exists,
            ..
        } => {
            let (db, temp) = schema_db(&idx_name);
            let known = conn.is_some_and(|c| {
                dialect::find_all(c, Some(&db), |id, _| {
                    c.with_schema(id, |s| {
                        s.get_index_by_name(tc::NamespaceId::ROOT, idx_name.name.as_str())
                            .map(|_| ())
                    })
                })
                .is_some()
            });
            if if_not_exists && known {
                return Vec::new();
            }
            let mut calls = vec![
                call(INSERT, schema_table(temp), None, Some(db.clone())),
                call(
                    if temp {
                        CREATE_TEMP_INDEX
                    } else {
                        CREATE_INDEX
                    },
                    s(idx_name.name.as_str()),
                    s(tbl_name.as_str()),
                    Some(db.clone()),
                ),
            ];
            calls.extend(columns.iter().filter_map(|c| match &*c.expr {
                tc::ast::Expr::Id(n) | tc::ast::Expr::Name(n) => Some(call(
                    READ,
                    s(tbl_name.as_str()),
                    s(n.as_str()),
                    Some(db.clone()),
                )),
                _ => None,
            }));
            calls.push(call(INSERT, schema_table(temp), None, Some(db.clone())));
            calls.push(call(REINDEX, s(idx_name.name.as_str()), None, Some(db)));
            calls
        }
        Stmt::DropTable { tbl_name: q, .. } => drop_calls(&q, false),
        Stmt::DropView { view_name: q, .. } => drop_calls(&q, true),
        Stmt::Pragma { name, body } => {
            let value = body.map(|b| match b {
                PragmaBody::Equals(v) | PragmaBody::Call(v) => {
                    name_argument(&v).unwrap_or_else(|| v.to_string())
                }
            });
            let db = name.namespace.as_ref().map(|n| n.as_str().to_string());
            vec![call(PRAGMA, s(name.name.as_str()), value, db)]
        }
        Stmt::Begin { .. } => vec![call(TRANSACTION, s("BEGIN"), None, None)],
        Stmt::Commit { .. } => vec![call(TRANSACTION, s("COMMIT"), None, None)],
        Stmt::Rollback {
            savepoint_name: Some(n),
            ..
        } => {
            vec![call(SAVEPOINT, s("ROLLBACK"), s(n.as_str()), None)]
        }
        Stmt::Rollback { .. } => vec![call(TRANSACTION, s("ROLLBACK"), None, None)],
        Stmt::Savepoint { name } => vec![call(SAVEPOINT, s("BEGIN"), s(name.as_str()), None)],
        Stmt::Release { name } => vec![call(SAVEPOINT, s("RELEASE"), s(name.as_str()), None)],
        Stmt::CreateTrigger {
            temporary,
            trigger_name,
            tbl_name,
            ..
        } => {
            let (db, temp) = schema_db(&trigger_name);
            let temp = temp || temporary;
            let db = if temporary { "temp".to_string() } else { db };
            let code = if temp { 5 } else { 7 };
            vec![
                call(
                    code,
                    s(trigger_name.name.as_str()),
                    s(tbl_name.name.as_str()),
                    Some(db.clone()),
                ),
                call(INSERT, schema_table(temp), None, Some(db.clone())),
                call(INSERT, schema_table(temp), None, Some(db)),
            ]
        }
        Stmt::DropTrigger {
            trigger_name: q, ..
        } => {
            let (db, temp) = schema_db(&q);
            let table = conn.and_then(|c| {
                c.current_schema()
                    .get_trigger(tc::NamespaceId::ROOT, q.name.as_str())
                    .map(|t| t.table_name.clone())
            });
            let code = if temp { 14 } else { 16 };
            let mut calls = vec![
                call(code, s(q.name.as_str()), table, Some(db.clone())),
                call(DELETE, schema_table(temp), None, Some(db.clone())),
            ];
            let schema = schema_table(temp);
            calls.extend(gone_calls(schema.as_ref(), &db, ["name", "type"]));
            calls
        }
        Stmt::DropIndex { idx_name: q, .. } => {
            let (db, temp) = schema_db(&q);
            let table = conn.and_then(|c| {
                c.current_schema()
                    .get_index_by_name(tc::NamespaceId::ROOT, q.name.as_str())
                    .map(|i| i.table_name.clone())
            });
            let code = if temp { 12 } else { 10 };
            let mut calls = vec![
                call(DELETE, schema_table(temp), None, Some(db.clone())),
                call(code, s(q.name.as_str()), table, Some(db.clone())),
            ];
            let schema = schema_table(temp);
            calls.extend(gone_calls(schema.as_ref(), &db, ["name", "type"]));
            calls.extend(
                [UPDATE, READ].map(|code| call(code, schema.clone(), s("rootpage"), s(&db))),
            );
            calls
        }
        Stmt::AlterTable(a) => {
            let (db, temp) = schema_db(&a.name);
            let column = match &a.body {
                tc::ast::AlterTableBody::DropColumn(name) => s(name.as_str()),
                _ => None,
            };
            vec![
                call(26, s(&db), s(a.name.name.as_str()), column),
                // Its own functions, which find what to change, aren't asked
                // about.
                call(UPDATE, schema_table(temp), s("sql"), Some(db)),
            ]
        }
        Stmt::Reindex { name } => {
            let db = name.as_ref().map(|q| schema_db(q).0);
            let name = name.map(|q| q.name.as_str().to_string());
            vec![call(REINDEX, name, None, db.or_else(|| s("main")))]
        }
        Stmt::Analyze { name } => {
            let db = name.as_ref().map(|q| schema_db(q).0);
            let name = name.map(|q| q.name.as_str().to_string());
            vec![call(28, name, None, db.or_else(|| s("main")))]
        }
        Stmt::CreateVirtualTable(t) => {
            let (db, temp) = schema_db(&t.tbl_name);
            let table = s(t.tbl_name.name.as_str());
            vec![
                call(INSERT, schema_table(temp), None, Some(db.clone())),
                call(29, table, s(t.module_name.as_str()), Some(db)),
            ]
        }
        Stmt::Detach { name } => vec![call(DETACH, name_argument(&name), None, None)],
        _ => Vec::new(),
    }
}

/// A value passed to a user-defined function, already converted the way PHP
/// does (`sqlite3_value_text()` for both TEXT and BLOB).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ArgValue {
    /// `SQLITE_INTEGER`.
    Int(i64),
    /// `SQLITE_FLOAT`.
    Float(f64),
    /// `SQLITE_NULL`.
    Null,
    /// `SQLITE_TEXT` / `SQLITE_BLOB`.
    Text(Vec<u8>),
}

/// The result a user-defined function hands back to the engine.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FnResult {
    /// `sqlite3_result_int64`.
    Int(i64),
    /// `sqlite3_result_double`.
    Float(f64),
    /// `sqlite3_result_null`.
    Null,
    /// `sqlite3_result_text` (transient copy).
    Text(Vec<u8>),
    /// `sqlite3_result_error(ctx, msg, len)` with an explicit length.
    Error(Vec<u8>, i32),
    /// Leave the result untouched (the call then yields NULL).
    Unset,
}

/// Per-group state of an aggregate (`php_sqlite3_agg_context` /
/// `aggregate_context`).
#[derive(Debug, Default)]
pub(crate) struct AggregateState {
    /// The PHP context value (`UNDEF` until first used).
    pub context: Option<Value>,
    /// The row counter.
    pub rows: i64,
}

/// A scalar user-defined function.
pub(crate) trait ScalarFunction {
    /// Called for each invocation.
    fn call(&self, args: Vec<ArgValue>) -> FnResult;
}

/// An aggregate user-defined function.
pub(crate) trait AggregateFunction {
    /// `xStep`.
    fn step(&self, state: &mut AggregateState, args: Vec<ArgValue>) -> FnResult;
    /// `xFinal`.
    fn finalize(&self, state: &mut AggregateState) -> FnResult;
}

/// A collation callback.
pub(crate) trait CollationFunction {
    /// Compares two strings.
    fn compare(&self, a: &[u8], b: &[u8]) -> i32;
}

/// The authorizer callback.
pub(crate) trait AuthorizerFunction {
    /// Whether every action is to be authorized (a user callback is set);
    /// otherwise only `SQLITE_ATTACH` is asked about.
    fn wants_all(&self) -> bool;

    /// Returns `SQLITE_OK`, `SQLITE_DENY` or `SQLITE_IGNORE`.
    fn authorize(&self, action: i32, args: [Option<&[u8]>; 4]) -> i32;
}

/// The two kinds of user-defined functions.
pub(crate) enum UserFunction {
    /// `xFunc`.
    Scalar(Box<dyn ScalarFunction>),
    /// `xStep` + `xFinal`.
    Aggregate(Box<dyn AggregateFunction>),
}

/// A value the engine requires to be `Send + Sync`, used on one thread only.
struct OneThread<T>(T);

// SAFETY: a `OneThread` is only created by a `Connection`, which lives in an
// `Rc` and so never leaves the thread that opened it. The engine runs the
// functions and collations registered on a connection synchronously, from
// `prepare` and `step` called on that connection's statements, so on that
// same thread; the wrapped value is never reached from another one.
unsafe impl<T> Send for OneThread<T> {}
// SAFETY: as for `Send`: the value is only ever used from one thread.
unsafe impl<T> Sync for OneThread<T> {}

/// The functions registered under one name, by their number of arguments
/// (-1: any). `SQLite` keeps each as a function of its own, the engine has
/// one per name: it gets one for all, which calls the one that fits.
pub(crate) type Overloads = Rc<[(c_int, Rc<UserFunction>)]>;

/// The function of `all` for a call with `count` arguments: the one made for
/// that number, or the one that takes any.
pub(crate) fn overload(all: &Overloads, count: usize) -> Option<Rc<UserFunction>> {
    let named = |argc: c_int| all.iter().find(|(n, _)| *n == argc);
    c_int::try_from(count)
        .ok()
        .and_then(named)
        .or_else(|| named(-1))
        .map(|(_, f)| Rc::clone(f))
}

/// The numbers of arguments the functions of `all` take, for the engine. It
/// wants a list for good; each one is made once in the process.
fn arity_of(all: &Overloads) -> tc::native_ext::FunctionArity {
    static LISTS: Mutex<Vec<&'static [usize]>> = Mutex::new(Vec::new());
    let mut counts = Vec::with_capacity(all.len());
    for (argc, _) in all.iter() {
        let Ok(argc) = usize::try_from(*argc) else {
            return tc::native_ext::FunctionArity::Variadic;
        };
        counts.push(argc);
    }
    if let [count] = counts[..] {
        return tc::native_ext::FunctionArity::Exact(count);
    }
    counts.sort_unstable();
    let mut lists = LISTS.lock().unwrap_or_else(PoisonError::into_inner);
    let list = lists.iter().find(|l| ***l == *counts).copied();
    tc::native_ext::FunctionArity::OneOf(list.unwrap_or_else(|| {
        let list: &'static [usize] = Box::leak(counts.into_boxed_slice());
        lists.push(list);
        list
    }))
}

/// Calls the function of `all` that fits, in place of a built-in one.
pub(crate) fn call_function<'a>(
    all: &Overloads,
    args: impl Iterator<Item = &'a tc::Value>,
) -> tc::Result<tc::Value> {
    let args: Vec<ArgValue> = args.map(arg_value).collect();
    let func = overload(all, args.len());
    let r = catch_unwind(AssertUnwindSafe(|| match func.as_deref() {
        Some(UserFunction::Scalar(f)) => apart(|| f.call(args)),
        Some(UserFunction::Aggregate(_)) | None => FnResult::Unset,
    }))
    .unwrap_or_else(|_| FnResult::Error(b"failed to invoke callback".to_vec(), 0));
    result_value(r).map_err(|e| *e)
}

/// A PHP scalar function as a Turso native function.
struct NativeScalar(OneThread<Overloads>);

impl std::fmt::Debug for NativeScalar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NativeScalar")
    }
}

impl tc::native_ext::ScalarFunction for NativeScalar {
    type Call = ScalarCall;

    fn create_call(&self) -> tc::Result<ScalarCall> {
        Ok(ScalarCall(OneThread(Rc::clone(&self.0 .0))))
    }
}

/// One evaluation of a [`NativeScalar`].
struct ScalarCall(OneThread<Overloads>);

impl tc::native_ext::ScalarCall for ScalarCall {
    type Output = tc::Value;

    fn step(
        &mut self,
        _context: &tc::dialect::ScalarFuncContext<'_>,
        args: &[tc::Register],
    ) -> IOResultOr<tc::Value> {
        let func = overload(&self.0 .0, args.len());
        let args = args.iter().map(|r| arg_value(r.get_value())).collect();
        let r = catch_unwind(AssertUnwindSafe(|| match func.as_deref() {
            Some(UserFunction::Scalar(f)) => apart(|| f.call(args)),
            Some(UserFunction::Aggregate(_)) | None => FnResult::Unset,
        }))
        .unwrap_or_else(|_| FnResult::Error(b"failed to invoke callback".to_vec(), 0));
        result_value(r).map(IOResult::Done)
    }
}

/// A PHP aggregate as a Turso native aggregate.
struct NativeAggregate(OneThread<Overloads>);

impl std::fmt::Debug for NativeAggregate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NativeAggregate")
    }
}

impl tc::native_ext::AggregateFunction for NativeAggregate {
    type Accumulator = Accumulator;

    fn create_accumulator(&self) -> tc::Result<Accumulator> {
        Ok(Accumulator {
            all: OneThread(Rc::clone(&self.0 .0)),
            func: OneThread(self.0 .0.first().map(|(_, f)| Rc::clone(f))),
            state: OneThread(AggregateState::default()),
        })
    }
}

/// The state of one group of a [`NativeAggregate`].
struct Accumulator {
    all: OneThread<Overloads>,
    /// The function that fits the rows so far. Without any it is the first
    /// one: the engine does not tell how many arguments the call has.
    func: OneThread<Option<Rc<UserFunction>>>,
    state: OneThread<AggregateState>,
}

impl std::fmt::Debug for Accumulator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Accumulator")
    }
}

impl tc::native_ext::Aggregate for Accumulator {
    fn step(&mut self, args: &[tc::Value]) -> IOResultOr<()> {
        if self.all.0.len() > 1 {
            self.func.0 = overload(&self.all.0, args.len());
        }
        let args = args.iter().map(arg_value).collect();
        let state = &mut self.state.0;
        let r = catch_unwind(AssertUnwindSafe(|| match self.func.0.as_deref() {
            Some(UserFunction::Aggregate(f)) => apart(|| f.step(state, args)),
            Some(UserFunction::Scalar(_)) | None => FnResult::Unset,
        }))
        .unwrap_or(FnResult::Unset);
        result_value(r).map(|_| IOResult::Done(()))
    }

    fn finalize(&mut self) -> IOResultOr<tc::Value> {
        let state = &mut self.state.0;
        let r = catch_unwind(AssertUnwindSafe(|| match self.func.0.as_deref() {
            Some(UserFunction::Aggregate(f)) => apart(|| f.finalize(state)),
            Some(UserFunction::Scalar(_)) | None => FnResult::Unset,
        }))
        .unwrap_or(FnResult::Unset);
        *state = AggregateState::default();
        result_value(r).map(IOResult::Done)
    }
}

/// Converts an engine value into a function argument.
fn arg_value(v: &tc::Value) -> ArgValue {
    match v {
        tc::Value::Null => ArgValue::Null,
        tc::Value::Numeric(Numeric::Integer(i)) => ArgValue::Int(*i),
        tc::Value::Numeric(Numeric::Float(f)) => ArgValue::Float(f64::from(*f)),
        tc::Value::Text(t) => ArgValue::Text(crate::rawtext::decode_str(t.as_str()).into_owned()),
        tc::Value::Blob(b) => ArgValue::Text(b.clone()),
    }
}

/// `bytes` as an engine `TEXT` value, preserving arbitrary non-UTF-8 bytes
/// losslessly via [`crate::rawtext`].
pub(crate) fn text_value(bytes: &[u8]) -> tc::Value {
    tc::Value::build_text(crate::rawtext::encode_bytes(bytes).into_owned())
}

fn has_hash_join(stmt: &tc::Statement) -> bool {
    let insns = &stmt.get_program().insns;
    insns
        .iter()
        .any(|i| matches!(i, tc::Insn::HashBuild { .. }))
}

/// `stmt`, prepared from `sql`, with the rows of its joins in `SQLite`'s order
/// ([`joins::in_order`]).
fn in_order(
    conn: &Arc<tc::Connection>,
    rules: &dialect::Rules,
    sql: &str,
    stmt: tc::Statement,
) -> tc::Statement {
    if !has_hash_join(&stmt) {
        return stmt;
    }
    let Ok((Some(tc::ast::Cmd::Stmt(mut tree)), _)) = rewrite::parse(sql, Some(rules)) else {
        return stmt;
    };
    if !changes_order(&stmt, &mut tree, rules) {
        return stmt;
    }
    let sql = sql.trim_end();
    let sql = sql.strip_suffix(';').unwrap_or(sql);
    // In the text, for the engine prepares it again after a change of the
    // schema.
    conn.prepare(format!("{sql}{};", joins::MARK))
        .unwrap_or(stmt)
}

/// Why `stmt` can't be run.
fn refuses(stmt: &tc::Statement, rules: &dialect::Rules) -> Option<LimboError> {
    collations::refuses(stmt, rules).or_else(|| crate::norowid::refuses(stmt, rules))
}

/// `stmt`, prepared from `sql`; without the indexes if one of them is all that
/// needs a collation the connection doesn't have.
fn without_index(
    conn: &Arc<tc::Connection>,
    rules: &dialect::Rules,
    sql: &str,
    stmt: tc::Statement,
) -> tc::Statement {
    if !collations::only_by_index(&stmt, rules) {
        return stmt;
    }
    let sql = sql.trim_end();
    let sql = sql.strip_suffix(';').unwrap_or(sql);
    let sql = format!("{sql}{};", collations::MARK);
    match conn.prepare(&sql) {
        Ok(other) if collations::refuses(&other, rules).is_none() => {
            in_order(conn, rules, &sql, other)
        }
        _ => stmt,
    }
}

/// [`joins::in_order`] for the tree of `stmt`, but where its `ORDER BY` costs
/// nothing.
fn changes_order(stmt: &tc::Statement, tree: &mut tc::ast::Stmt, rules: &dialect::Rules) -> bool {
    let sorts = |i: &tc::Insn| {
        matches!(
            i,
            tc::Insn::SorterOpen { .. } | tc::Insn::OpenEphemeral { .. }
        )
    };
    let sorted = stmt.get_program().insns.iter().any(sorts);
    (sorted || !joins::is_ordered(tree)) && joins::in_order(tree, rules)
}

/// Where the quoted text or comment that starts at `sql[at]` ends, and
/// whether it was closed; `None` where neither starts.
fn quoted_end(sql: &[u8], at: usize) -> Option<(usize, bool)> {
    let rest = &sql[at..];
    let find = |from: usize, end: &[u8]| {
        rest[from..]
            .windows(end.len())
            .position(|w| w == end)
            .map_or((sql.len(), false), |i| (at + from + i + end.len(), true))
    };
    match rest {
        [b'-', b'-', ..] => Some(find(2, b"\n")),
        [b'/', b'*', ..] => Some(find(2, b"*/")),
        [b'[', ..] => Some(find(1, b"]")),
        [quote @ (b'\'' | b'"' | b'`'), ..] => {
            let mut i = 1;
            while i < rest.len() {
                if rest[i] != *quote {
                    i += 1;
                } else if rest.get(i + 1) == Some(quote) {
                    i += 2;
                } else {
                    return Some((at + i + 1, true));
                }
            }
            Some((sql.len(), false))
        }
        _ => None,
    }
}

/// SQL that is not UTF-8 as text the engine takes, and how its positions map
/// to those in `sql`: from each `(text, sql)` pair on they advance alike.
/// With `blobs` a string literal of other bytes becomes a BLOB literal, for
/// [`text_value`]'s reason; elsewhere such bytes are replaced.
fn engine_sql(sql: &[u8], blobs: bool) -> (String, Vec<(usize, usize)>) {
    let mut text = String::with_capacity(sql.len() + 16);
    let mut map = vec![(0, 0)];
    let mut at = 0;
    while at < sql.len() {
        let (end, closed) = quoted_end(sql, at).unwrap_or_else(|| {
            let end = (at + 1..sql.len()).find(|&i| quoted_end(sql, i).is_some());
            (end.unwrap_or(sql.len()), false)
        });
        let part = &sql[at..end];
        if let Ok(part) = std::str::from_utf8(part) {
            text.push_str(part);
        } else {
            if blobs && closed && part[0] == b'\'' {
                let mut raw = Vec::with_capacity(part.len() - 2);
                let mut bytes = part[1..part.len() - 1].iter();
                while let Some(&b) = bytes.next() {
                    raw.push(b);
                    if b == b'\'' {
                        bytes.next();
                    }
                }
                let encoded = crate::rawtext::encode_bytes(&raw);
                text.push('\'');
                for ch in encoded.chars() {
                    text.push(ch);
                    if ch == '\'' {
                        text.push('\'');
                    }
                }
                text.push('\'');
            } else {
                text.push_str(&String::from_utf8_lossy(part));
            }
            map.push((text.len(), end));
        }
        at = end;
    }
    (text, map)
}

/// The position in the SQL given that `at` in [`engine_sql`]'s text is.
fn sql_position(map: &[(usize, usize)], at: usize) -> usize {
    let i = map.partition_point(|&(text, _)| text <= at);
    map[..i].last().map_or(at, |&(text, sql)| sql + (at - text))
}

/// Converts a function result into an engine value or error.
fn result_value(r: FnResult) -> Result<tc::Value, Box<LimboError>> {
    Ok(match r {
        FnResult::Int(i) => tc::Value::from_i64(i),
        FnResult::Float(f) => tc::Value::Numeric(Numeric::Float(tc::Double::new(f))),
        FnResult::Null | FnResult::Unset => tc::Value::Null,
        FnResult::Text(t) => text_value(&t),
        FnResult::Error(msg, len) => {
            let len = usize::try_from(len).map_or(msg.len(), |n| n.min(msg.len()));
            return Err(Box::new(LimboError::SqlError(text_of(&msg[..len]))));
        }
    })
}

/// The last error of a connection (`db->errCode` and `db->pErr`).
#[derive(Debug, Default)]
struct LastError {
    code: i32,
    message: Option<Vec<u8>>,
}

/// An open database connection.
pub(crate) struct Connection {
    conn: RefCell<Option<Arc<tc::Connection>>>,
    /// Number of calls in progress that may re-enter PHP; closing is refused
    /// while non-zero (closing from inside a callback would pull the
    /// connection from under the running statement).
    busy: Cell<u32>,
    /// Statements and blobs not yet finalized or closed (`sqlite3_close()`
    /// refuses to close while there are any).
    live: Cell<u32>,
    /// The directory in which the authorizer was asked about the file of an
    /// `ATTACH`, if that was so for the statement prepared last.
    asked_in: RefCell<Option<PathBuf>>,
    last: RefCell<LastError>,
    extended: Cell<bool>,
    /// The private database file of a connection opened with an empty name,
    /// deleted on close.
    temp_path: Option<std::path::PathBuf>,
    authorizer: RefCell<Option<Rc<dyn AuthorizerFunction>>>,
    /// The shared in-memory database name (`cache=shared`), if any:
    /// lock conflicts there are `SQLITE_LOCKED` and never wait.
    shared: Option<String>,
    /// The canonical path of a named file database ([`OPEN_FILES`]).
    file: Option<PathBuf>,
    /// What the main database is to `PRAGMA journal_mode`.
    kind: DbKind,
    /// The journal mode (`PAGER_JOURNALMODE_*`) of the main database and of
    /// `temp`, as `PRAGMA journal_mode` reports and sets it.
    journal: Cell<u8>,
    temp_journal: Cell<u8>,
    /// `SQLITE_DBCONFIG_DEFENSIVE` (ext/sqlite3's `sqlite3.defensive`).
    defensive: Cell<bool>,
    /// Whether the `temp` database is open (`db->aDb[1].pBt`): a
    /// `journal_mode` pragma naming no schema sets only open databases.
    temp_open: Cell<bool>,
    /// The functions, collations and settings the SQL depends on.
    rules: dialect::Handle,
    /// Whether the statement prepared last runs as it was written: the
    /// authorizer has nothing against it.
    as_written: Cell<bool>,
    /// Values of pragmas the engine has no use for.
    kept: RefCell<HashMap<&'static str, i64>>,
    /// Whether something was written since the last [`Self::settle`].
    unsettled: Cell<bool>,
    /// The databases of each query that has rows left ([`database_bit`]), and of
    /// each blob that is open. The engine gives up its lock when any other
    /// statement ends, and would end them without an error if it had to forget
    /// its pages.
    reading: RefCell<Vec<u64>>,
    /// What was seen of the file when the engine began to read it last.
    seen: Cell<Seen>,
    /// The same for the attached files.
    seen_attached: RefCell<Vec<(Arc<FileState>, Seen)>>,
    /// What the files of the database are to the engine.
    state: Arc<FileState>,
    /// The level a `synchronous` pragma set: the engine has no `EXTRA`.
    synchronous: Cell<Option<u8>>,
    /// Configured `PRAGMA auto_vacuum` mode (`0` = none, `1` = full, `2` = incremental).
    auto_vacuum_mode: Cell<u8>,
    /// Whether `PRAGMA writable_schema` is on.
    writable_schema: Cell<bool>,
    /// `sqlite3_changes()` after [`Connection::delete_schema`].
    changed: Cell<Option<i64>>,
    /// Configured `sqlite3_busy_timeout` duration in milliseconds.
    busy_ms: Cell<u64>,
    /// Separate descriptor on `file` for cross-process `BEGIN EXCLUSIVE` byte locks.
    lock_fd: RefCell<Option<Arc<dyn tc::io::File>>>,
    /// Whether this connection currently holds the `BEGIN EXCLUSIVE` lock.
    holds_exclusive: Cell<bool>,
    /// Whether this connection currently holds an explicit-transaction rollback read lock.
    holds_tx_read: Cell<bool>,
    /// How many of its queries are open.
    open: Cell<u32>,
    /// `PRAGMA data_version` value for this connection (starts at 1).
    data_version: Cell<u64>,
    /// Last `(in-process write_seq, on-disk change counter)` observed by this connection.
    seen_version: Cell<(u64, u32)>,
    /// `(st_dev, st_ino)` captured when `file` was opened, to detect unlinked files.
    opened_id: Option<(u64, u64)>,
    /// Set while this connection only knows the empty database the engine made
    /// up for a file that was empty ([`Self::read_made`]).
    made_up: Cell<bool>,
    /// Attached schema aliases opened with `mode=ro` (lowercase).
    readonly_attached: RefCell<HashSet<String>>,
    /// The files that are attached, each open as the main database of another
    /// connection ([`Self::open_attached`]).
    attached: RefCell<Vec<Rc<Connection>>>,
    /// Whether this connection was opened read-only (including read-only directory fallback).
    is_readonly: Cell<bool>,
    /// `SQLITE_OPEN_READONLY` if it was opened with that flag, which then holds
    /// for the files it attaches; `mode=ro` in a name is for that file alone.
    attach_flags: i32,
    /// Deferred open error (e.g. `SQLITE_NOTADB`) reported on the first statement,
    /// matching C SQLite's lazy file-header validation.
    deferred_error: Cell<Option<i32>>,
    /// Whether a transaction was open when the last statement began.
    within: Cell<bool>,
    /// Whether a malformed page was met in the open transaction, which can't
    /// write any more nor be committed then (`SQLITE_CorruptRdOnly`).
    met_corrupt: Cell<bool>,
    /// `PRAGMA schema_version = N` override as `(engine_schema_version_at_set, override_val)`.
    schema_version_override: Cell<Option<(u32, i64)>>,
}

/// What a statement does to the schema beside what the engine does.
enum SchemaChange {
    /// `DELETE FROM sqlite_schema`: the query for the objects.
    Delete(String),
    /// `UPDATE` or `INSERT` on `sqlite_schema`.
    Write(String),
    /// Objects whose text `SQLite` keeps as it was written.
    Texts(Box<texts::Change>),
}

/// The result code and the message of an error.
type Failure = (i32, Option<Vec<u8>>);

/// What [`Connection::begin_change`] leaves for [`Connection::end_change`].
struct Begun {
    /// The texts of the schema before the statement, if it edits them.
    before: Vec<texts::Object>,
    /// Whether the transaction is one for this statement alone.
    alone: bool,
    /// What [`collations::held`] said before the statement, if it has a
    /// savepoint in the transaction of the caller.
    within: Option<(usize, usize)>,
}

/// The version of the schema of `main`, and those of the other databases by
/// their number.
type Schemas = (u32, Vec<(usize, u32)>);

/// What the engine gets for a `journal_mode` pragma: its one row.
const JOURNAL_ROW: &str = "SELECT NULL AS journal_mode";

/// What the authorizer leaves of a statement.
enum Asked {
    Run,
    /// It can't be parsed, so nothing was asked about.
    Unread,
    /// `SQLITE_IGNORE` for the whole; the length of the statement.
    Nothing(usize),
    /// `SQLITE_IGNORE` for parts.
    Changed(Box<tc::ast::Stmt>, usize),
}

impl compat::Settings for Connection {
    fn auto_vacuum(&self) -> u8 {
        self.auto_vacuum_mode.get()
    }

    fn set_auto_vacuum(&self, mode: u8) {
        if !self.has_pages() || (self.auto_vacuum_mode.get() > 0 && mode > 0) {
            self.auto_vacuum_mode.set(mode);
        }
    }

    fn next_page_size(&self) -> Option<i64> {
        let size = self.state.next_page_size();
        (size > 0).then(|| i64::from(size))
    }

    fn synchronous(&self) -> Option<u8> {
        self.synchronous.get()
    }

    fn set_synchronous(&self, level: u8) {
        self.synchronous.set(Some(level));
    }

    fn set_writable_schema(&self, on: bool) {
        self.writable_schema.set(on);
    }

    fn writable_schema(&self) -> bool {
        self.writable_schema.get() && !self.defensive.get()
    }

    fn idle_in_memory(&self) -> bool {
        self.kind == DbKind::Memory && self.engine().is_some_and(|c| c.get_auto_commit())
    }

    fn has_pages(&self) -> bool {
        self.pragma_value("main", "page_count").is_ok_and(|n| n > 0)
    }

    fn encoding(&self) -> crate::rawtext::DbEncoding {
        self.rules.encoding()
    }

    fn set_encoding(&self, enc: crate::rawtext::DbEncoding) {
        self.rules.set_encoding(enc);
    }

    fn is_attached(&self, name: &str) -> bool {
        self.attached_file(name).is_some()
    }

    fn kept(&self, pragma: &str) -> Option<i64> {
        self.kept.borrow().get(pragma).copied()
    }

    fn keep(&self, pragma: &'static str, value: i64) {
        self.kept.borrow_mut().insert(pragma, value);
    }

    fn wal(&self) -> bool {
        self.journal.get() == JOURNAL_WAL
    }

    fn in_memory(&self) -> bool {
        self.kind == DbKind::Memory
    }

    fn checks_ignored(&self) -> bool {
        self.engine().is_some_and(|c| c.check_constraints_ignored())
    }

    fn data_version(&self) -> i64 {
        self.current_data_version()
    }

    fn vacuums_itself(&self) -> bool {
        // The engine has no `VACUUM` in WebAssembly. A database without a name,
        // which nobody else sees, keeps its free pages there.
        self.kind == DbKind::File || (cfg!(target_family = "wasm") && self.kind == DbKind::Private)
    }

    fn set_case_sensitive_like(&self, on: bool) {
        self.rules.set_case_sensitive_like(on);
    }

    fn set_secure_delete(&self, mode: i64) {
        self.state.set_secure_delete(mode != 0);
    }

    fn schema_version_override(&self) -> Option<i64> {
        let (base, over) = self.schema_version_override.get()?;
        let cur = self
            .engine()
            .map_or(base, |c| c.with_schema(0, |s| s.schema_version));
        Some(over + i64::from(cur.wrapping_sub(base)))
    }

    fn set_schema_version_override(&self, version: i64) {
        let base = self
            .engine()
            .map_or(0, |c| c.with_schema(0, |s| s.schema_version));
        self.schema_version_override.set(Some((base, version)));
    }

    fn read_schema(&self) -> bool {
        self.engine().is_some_and(|c| {
            c.get_auto_commit() && c.force_reparse_schema_without_publish().is_ok()
        })
    }

    fn has_table(&self, schema: Option<&str>, name: &str) -> bool {
        let Some(conn) = self.engine() else {
            return true;
        };
        if name.to_ascii_lowercase().starts_with("sqlite_") {
            return true;
        }
        let schema = schema.map_or(String::new(), |s| compat::quoted(s) + ".");
        let sql = format!(
            "SELECT 1 FROM {schema}sqlite_schema \
             WHERE type IN ('table', 'view') AND name = '{}' COLLATE NOCASE",
            name.replace('\'', "''")
        );
        conn.prepare(&sql)
            .map_or(true, |mut s| !matches!(step_blocking(&mut s), Ok(false)))
    }
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection")
            .field("open", &self.conn.borrow().is_some())
            .finish_non_exhaustive()
    }
}

/// The error of a failed [`Connection::open`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenError {
    /// The result code of `sqlite3_open_v2()`.
    pub code: i32,
    /// `sqlite3_errmsg()` of the half-open handle.
    pub message: Vec<u8>,
}

impl OpenError {
    fn new(code: i32) -> Self {
        OpenError {
            code,
            message: errstr(code),
        }
    }
}

struct BusyGuard<'a>(&'a Cell<u32>);

impl<'a> BusyGuard<'a> {
    fn new(c: &'a Cell<u32>) -> Self {
        c.set(c.get() + 1);
        BusyGuard(c)
    }
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get().saturating_sub(1));
    }
}

/// `PRAGMA synchronous = OFF` while something is written: the engine syncs the
/// log also then when it begins it anew, and what [`copy_log`] copies. The files
/// leave that out. The engine isn't told another level for it: that would have
/// it compile every statement again.
struct Unsynced {
    before: usize,
}

impl Unsynced {
    fn new(conn: &Connection, writes: bool) -> Self {
        let off = writes && conn.synchronous.get() == Some(0);
        Unsynced {
            before: FileState::leave_syncs(off.then_some(&*conn.state)),
        }
    }
}

impl Drop for Unsynced {
    fn drop(&mut self) {
        FileState::restore_syncs(self.before);
    }
}

/// Where and how a database name opens.
struct Target {
    /// The engine path (`:memory:` for a private in-memory database).
    path: String,
    memory: bool,
    /// The shared in-memory database of this name (`cache=shared`).
    shared: Option<String>,
    readonly: bool,
}

/// Decodes `%XX` escapes of a URI component.
fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                #[allow(clippy::cast_possible_truncation)]
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// `sqlite3JournalModename()`: the journal modes by `PAGER_JOURNALMODE_*`.
const JOURNAL_MODES: [&str; 6] = ["delete", "persist", "off", "truncate", "memory", "wal"];
/// `PAGER_JOURNALMODE_DELETE`.
const JOURNAL_DELETE: u8 = 0;
/// `PAGER_JOURNALMODE_OFF`.
const JOURNAL_OFF: u8 = 2;
/// `PAGER_JOURNALMODE_MEMORY`.
const JOURNAL_MEMORY: u8 = 4;
/// `PAGER_JOURNALMODE_WAL`.
const JOURNAL_WAL: u8 = 5;

/// What a database is to its journal: in memory, a connection's private
/// temporary file (an empty file name), or a named file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DbKind {
    Memory,
    Private,
    File,
}

/// A file database open in this process. The engine runs every database in
/// WAL mode, with a `-wal` file beside it once something was written, where
/// `SQLite` keeps a rollback journal by default, with 1 in header bytes 18
/// and 19 ([`crate::disk`] keeps them so) and nothing beside the file once
/// the last connection has closed. A database
/// is in WAL mode only once a connection asked for it (`PRAGMA
/// journal_mode=WAL`), which its header keeps for the next process.
struct OpenFile {
    /// The canonical path.
    path: PathBuf,
    /// Shared-WAL coordination file in temp space (cached at open so it can
    /// still be cleaned up if the database file is unlinked while open).
    tshm: Option<PathBuf>,
    /// Its connections in this process.
    conns: usize,
    /// Whether it is in WAL mode.
    wal: bool,
    /// What its files are to the engine.
    state: Arc<FileState>,
    /// Monotonic counter incremented when any connection in this process commits a write.
    write_seq: u64,
    /// Connection address holding `BEGIN EXCLUSIVE` in this process, if any.
    exclusive_owner: Option<usize>,
    /// Connections in this process holding an active non-WAL read lock (`conn_id -> refcount`).
    rollback_readers: HashMap<usize, usize>,
}

/// Whether cross-process WAL coordination (`.tshm`, `MAP_SHARED` `mmap`, and
/// `fcntl` byte locks) is enabled. `turso_core` only supports it on 64-bit
/// Unix/Windows, and Emscripten's single-process MEMFS rejects `MAP_SHARED`
/// file mappings.
const MULTIPROCESS_WAL: bool = cfg!(all(
    not(target_family = "wasm"),
    any(unix, target_os = "windows"),
    target_pointer_width = "64"
));

/// Byte offset on the coordination file used for cross-process `BEGIN EXCLUSIVE`
/// locking (`SQLite`'s canonical `PENDING_BYTE`, never holding database data).
pub(crate) const EXCLUSIVE_LOCK_OFFSET: u64 = 0x4000_0000;

pub(crate) fn shared_wal_lock_kind() -> tc::io::SharedWalLockKind {
    if cfg!(target_os = "linux") {
        tc::io::SharedWalLockKind::LinuxOfd
    } else {
        tc::io::SharedWalLockKind::ProcessScopedFcntl
    }
}

/// Whether another process holds the shared lifetime lock on the `.tshm` file.
fn other_process_open(path: &Path) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    let Some(tshm) = disk::tshm_path(path) else {
        return false;
    };
    if !tshm.exists() {
        return false;
    }
    let Ok(io) = tc::PlatformIO::new() else {
        return false;
    };
    let Ok(f) = io.open_file(&tshm.to_string_lossy(), tc::OpenFlags::NoLock, false) else {
        return false;
    };
    let kind = shared_wal_lock_kind();
    match f.shared_wal_try_lock_byte(0, true, kind) {
        Ok(true) => {
            let _ = f.shared_wal_unlock_byte(0, kind);
            false
        }
        Ok(false) => true,
        Err(_) => false,
    }
}

/// The file databases open in this process (the engine shares one database
/// per file between its connections, whatever their thread).
static OPEN_FILES: Mutex<Vec<OpenFile>> = Mutex::new(Vec::new());

fn open_files() -> std::sync::MutexGuard<'static, Vec<OpenFile>> {
    OPEN_FILES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The key of a database file: its canonical path, or its directory's for a
/// file not made yet.
fn file_key(path: &str) -> Option<PathBuf> {
    let p = Path::new(path);
    if let Ok(c) = std::fs::canonicalize(p) {
        return Some(c);
    }
    let name = p.file_name()?;
    let dir = p
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Some(std::fs::canonicalize(dir).ok()?.join(name))
}

/// Whether the header of the database file at `path` says WAL mode (read
/// and write versions 2, bytes 18 and 19).
fn header_says_wal(path: &Path) -> bool {
    let mut h = [0u8; 20];
    std::fs::File::open(path)
        .and_then(|f| f.read_exact_at(&mut h, 0))
        .is_ok()
        && h.starts_with(DB_MAGIC)
        && h[18] == 2
        && h[19] == 2
}

/// `path` with `suffix` appended (`-wal`, `-shm`).
pub(crate) fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// The other connections of this process to the file of `conn`.
fn live_beside(conn: &Connection) -> Vec<Rc<Connection>> {
    LIVE_FILES.with(|live| {
        let live = live.borrow();
        let live = live.iter().filter_map(std::rc::Weak::upgrade);
        live.filter(|c| c.file == conn.file && !std::ptr::eq(Rc::as_ptr(c), conn))
            .collect()
    })
}

/// Copies what is committed from the log of `conn` into its database file. The
/// engine counts what a checkpoint copied only if it synced the file: at `OFF`
/// each one copies the whole log again, and the log never starts anew. So this
/// one syncs, for the engine ([`Unsynced`]). As after a commit in WAL mode, the
/// connection keeps the pages it knows.
fn copy_log(conn: &Arc<tc::Connection>) {
    if conn.has_active_root_statement() {
        // The engine knows which of them are in the way.
        if let Ok(mut stmt) = conn.prepare("PRAGMA wal_checkpoint(PASSIVE)") {
            while let Ok(true) = step_blocking(&mut stmt) {}
        }
        return;
    }
    let pager = conn.get_pager();
    let mode = tc::CheckpointMode::Passive {
        upper_bound_inclusive: None,
    };
    let level = match conn.get_sync_mode() {
        tc::SyncMode::Off => tc::SyncMode::Normal,
        level => level,
    };
    let copied = loop {
        let io = match pager.checkpoint(mode, level, false) {
            Ok(tc::IOResult::Done(_)) => break true,
            Ok(tc::IOResult::IO(io)) => io,
            Err(_) => break false,
        };
        if io.wait(&*pager.io).is_err() {
            break false;
        }
    };
    if !copied {
        pager.cleanup_after_checkpoint_failure();
    }
}

/// `PRAGMA wal_checkpoint(TRUNCATE)`: the log's frames into the database
/// file, and the log emptied.
fn checkpoint_truncate(conn: &Arc<tc::Connection>) {
    if let Ok(mut stmt) = conn.prepare("PRAGMA wal_checkpoint(TRUNCATE)") {
        while let Ok(true) = step_blocking(&mut stmt) {}
    }
}

/// Empties the log of a database that isn't in WAL mode, all of whose frames are
/// in its file. `SQLite` takes a log with something in it for WAL mode: another
/// program would commit to it, and copy that into the file later without a new
/// change counter. The engine begins such a log anew at the next write anyway.
/// Answers whether it is empty: somebody may still read it, or write to it.
fn empty_log(pager: &tc::Pager, state: &FileState) -> bool {
    if pager.begin_read_tx().is_err() {
        return false;
    }
    let (generation, _) = pager.wal_pos();
    let locked = pager.begin_write_tx(tc::WalAutoActions::Restart);
    let mut empty = false;
    if matches!(locked, Ok(tc::IOResult::Done(()))) {
        // It has another number if it was begun anew.
        empty = pager.wal_pos().0 != generation && state.cut_log().unwrap_or(false);
        pager.end_write_tx();
    }
    pager.end_read_tx();
    empty
}

/// The last connection to the file database `path` has closed: it is left
/// as `SQLite` leaves it. The write-ahead log goes (`sqlite3WalClose()`
/// deletes a log it checkpointed whole, and a database not in WAL mode has
/// none), and the header of a database not in WAL mode says so (1 in bytes
/// 18 and 19). A log the engine did not empty keeps its frames and the
/// file stays in WAL mode, as after a crash. A file nothing was written to is
/// left alone.
fn finish_file(
    path: &Path,
    wal: bool,
    state: &FileState,
    cached_tshm: Option<&Path>,
    roots: &[u32],
    resized: Option<disk::Exchange>,
) {
    let tshm = cached_tshm
        .map(Path::to_path_buf)
        .or_else(|| disk::tshm_path(path));
    // Acquire an exclusive lock on byte 0 of the `.tshm` file before removing
    // sidecar files or rewriting the database header. If another process still
    // holds the shared lifetime lock, leave all shared files untouched for it.
    let tshm_guard = if let Some(tshm_path) = tshm.as_deref().filter(|p| p.exists()) {
        let Ok(io) = tc::PlatformIO::new() else {
            return;
        };
        let Ok(f) = io.open_file(&tshm_path.to_string_lossy(), tc::OpenFlags::NoLock, false) else {
            return;
        };
        let kind = shared_wal_lock_kind();
        match f.shared_wal_try_lock_byte(0, true, kind) {
            Ok(true) => Some((f, kind)),
            _ => return,
        }
    } else {
        None
    };

    let mut clean_tshm = true;
    let log = sibling(path, "-wal");
    if state.touched() || tshm_guard.is_some() {
        let emptied = match std::fs::metadata(&log) {
            Ok(m) => m.len() == 0 && std::fs::remove_file(&log).is_ok(),
            Err(_) => true,
        };
        if !emptied {
            clean_tshm = false;
        } else if state.touched() {
            let _ = std::fs::remove_file(sibling(path, "-shm"));
        }
        if emptied && state.touched() && state.may_write() {
            let exchanged = resized.is_some_and(|e| e.write(path).unwrap_or(false));
            // The roots are those of the old file; the new one has no freed bytes.
            if state.secure_delete() && !exchanged {
                disk::secure_zero_file(path, roots);
            }
            if let Ok(f) = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
            {
                let mut h = [0u8; 100];
                if f.read_exact_at(&mut h, 0).is_ok() && h.starts_with(DB_MAGIC) {
                    let len = f.metadata().map_or(0, |m| m.len());
                    if sqlite_header(&mut h, wal, len, state.written()) {
                        let _ = f.write_all_at(&h, 0);
                    }
                }
            }
        }
    }
    if clean_tshm && tshm_guard.is_some() {
        if let Some(tshm_path) = &tshm {
            let _ = std::fs::remove_file(tshm_path);
        }
    }
    if let Some((f, kind)) = tshm_guard {
        let _ = f.shared_wal_unlock_byte(0, kind);
    }
}

/// Makes the header of a database file the engine wrote what `SQLite`
/// writes; whether it changed. The read and write versions (bytes 18 and 19)
/// are 2 in WAL mode and else 1. The change counter (24) of a file that was
/// `written` goes up: another process that has the file open reads its pages
/// again when it did. The suggested cache size (48) is 0, which
/// `SQLite` reads as its default of -2000, where the engine writes -2000.
/// The library version (96) is the one `sqlite3_libversion_number()`
/// reports, valid for the change counter (24, copied to 92), as `SQLite`
/// leaves them after a write: then the page count at 28 is trusted, so it
/// is copied only when it is the file's size.
fn sqlite_header(h: &mut [u8; 100], wal: bool, len: u64, written: bool) -> bool {
    let before = *h;
    if matches!(h[18..20], [1 | 2, 1 | 2]) {
        h[18..20].fill(if wal { 2 } else { 1 });
    }
    if written {
        let counter = u32::from_be_bytes([h[24], h[25], h[26], h[27]]);
        h[24..28].copy_from_slice(&counter.wrapping_add(1).to_be_bytes());
    }
    if h[48..52] == (-2000i32).to_be_bytes() {
        h[48..52].copy_from_slice(&[0; 4]);
    }
    let page = match u16::from_be_bytes([h[16], h[17]]) {
        1 => 65536,
        n => u64::from(n),
    };
    let pages = u64::from(u32::from_be_bytes([h[28], h[29], h[30], h[31]]));
    if pages > 0 && pages * page == len {
        let counter = [h[24], h[25], h[26], h[27]];
        h[92..96].copy_from_slice(&counter);
        h[96..100].copy_from_slice(&libversion_number().to_be_bytes());
    }
    *h != before
}

/// Makes the file of a new database as `SQLite` does, mode 0644 less the
/// umask (`SQLITE_DEFAULT_FILE_PERMISSIONS`), before the engine opens it.
fn make_file(path: &str) {
    let _ = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(path);
}

/// Gives the log the engine opened beside `path` the database file's mode, and
/// its owner if this is root, as `SQLite` makes its journals (`robust_open()`
/// with the main file's permissions, `robustFchown()`).
pub(crate) fn match_log_mode(path: &Path) {
    let (Ok(db), Ok(log)) = (
        std::fs::metadata(path),
        std::fs::metadata(sibling(path, "-wal")),
    ) else {
        return;
    };
    let mode = db.permissions().mode() & 0o777;
    if log.permissions().mode() & 0o777 != mode {
        let _ =
            std::fs::set_permissions(sibling(path, "-wal"), std::fs::Permissions::from_mode(mode));
    }
    if (log.uid(), log.gid()) != (db.uid(), db.gid()) {
        let log = sibling(path, "-wal");
        let _ = std::os::unix::fs::chown(log, Some(db.uid()), Some(db.gid()));
    }
}

/// Checkpoints the file databases still open at the end of a request (a
/// persistent PDO connection): their data is in the database file, as with
/// `SQLite`'s rollback journal, and an empty log is what the process leaves
/// when it ends with the connection open, which it cannot close then
/// (see [`engine_tls_alive`]).
pub fn checkpoint_open_files() {
    let _ = LIVE_FILES.try_with(|l| {
        let conns: Vec<Rc<Connection>> = l
            .borrow()
            .iter()
            .filter_map(std::rc::Weak::upgrade)
            .collect();
        for c in conns {
            if let Some(conn) = c.engine() {
                if conn.get_auto_commit() {
                    let _level = Unsynced::new(&c, true);
                    checkpoint_truncate(&conn);
                }
            }
        }
        l.borrow_mut().retain(|w| w.strong_count() > 0);
    });
}

/// A `PRAGMA [schema.]journal_mode [= mode | (mode)]` statement.
#[derive(Debug, Clone, PartialEq, Eq)]
struct JournalPragma {
    schema: Option<String>,
    mode: Option<String>,
}

/// An identifier without its quotes.
fn unquote(s: &str) -> String {
    let b = s.as_bytes();
    match (b.first(), b.last()) {
        (Some(b'"'), Some(b'"')) | (Some(b'`'), Some(b'`')) if b.len() >= 2 => {
            s[1..s.len() - 1].replace(&s[..1].repeat(2), &s[..1])
        }
        (Some(b'['), Some(b']')) if b.len() >= 2 => s[1..s.len() - 1].to_string(),
        _ => dequote(s),
    }
}

/// The `journal_mode` pragma `sql` starts with, if it is one.
fn journal_pragma(sql: &[u8]) -> Option<JournalPragma> {
    use turso_core::ast::{Cmd, PragmaBody, Stmt};
    if !starts_with_keyword(sql, b"pragma") {
        return None;
    }
    let Some(Ok(Cmd::Stmt(Stmt::Pragma { name, body }))) =
        turso_parser::parser::Parser::new(sql).next()
    else {
        return None;
    };
    if !unquote(name.name.as_str()).eq_ignore_ascii_case("journal_mode") {
        return None;
    }
    let schema = name.namespace.as_ref().map(|n| unquote(n.as_str()));
    // An attached database's is the engine's.
    if schema
        .as_deref()
        .is_some_and(|s| !s.eq_ignore_ascii_case("main") && !s.eq_ignore_ascii_case("temp"))
    {
        return None;
    }
    let mode = body.map(|b| match b {
        PragmaBody::Equals(v) | PragmaBody::Call(v) => {
            unquote(&name_argument(&v).unwrap_or_else(|| v.to_string()))
        }
    });
    Some(JournalPragma { schema, mode })
}

/// Whether `sql` opens the `temp` database, as SQLite does for a pragma
/// naming it (`sqlite3Pragma()`'s `sqlite3OpenTempDatabase()`) and for a
/// temporary table, view or trigger.
fn opens_temp(sql: &[u8]) -> bool {
    use turso_core::ast::{Cmd, Stmt};
    if !starts_with_keyword(sql, b"pragma") && !starts_with_keyword(sql, b"create") {
        return false;
    }
    let Some(Ok(Cmd::Stmt(stmt))) = turso_parser::parser::Parser::new(sql).next() else {
        return false;
    };
    let temp = |q: &turso_core::ast::QualifiedName| schema_db(q).1;
    match stmt {
        Stmt::Pragma { name, .. } => temp(&name),
        Stmt::CreateTable {
            temporary,
            tbl_name: name,
            ..
        }
        | Stmt::CreateView {
            temporary,
            view_name: name,
            ..
        }
        | Stmt::CreateTrigger {
            temporary,
            trigger_name: name,
            ..
        } => temporary || temp(&name),
        _ => false,
    }
}

/// The `PAGER_JOURNALMODE_*` a pragma's argument names (`sqlite3StrNICmp()`
/// over the argument's length: `w` is `wal`, an empty one `delete`), or the
/// query for none or an unknown one.
fn journal_mode_named(mode: Option<&str>) -> Option<u8> {
    let m = mode?;
    let n = m.len();
    JOURNAL_MODES
        .iter()
        .position(|name| name.len() >= n && name.as_bytes()[..n].eq_ignore_ascii_case(m.as_bytes()))
        .and_then(|i| u8::try_from(i).ok())
}

/// Resolves the file name and flags of `sqlite3_open_v2()` (`sqlite3ParseUri`
/// for `file:` names when `SQLITE_OPEN_URI` is set).
fn resolve_target(filename: &str, flags: i32) -> Result<Target, i32> {
    let mut readonly = flags & SQLITE_OPEN_READONLY != 0;
    let mut memory = flags & SQLITE_OPEN_MEMORY != 0;
    let mut shared = false;
    let mut path = filename.to_string();
    if flags & SQLITE_OPEN_URI != 0 && filename.starts_with("file:") {
        let rest = &filename[5..];
        let (body, query) = rest.split_once('?').unwrap_or((rest, ""));
        let body = body.split_once('#').map_or(body, |(b, _)| b);
        let body = match body.strip_prefix("//") {
            Some(after) => {
                let (authority, p) = after.find('/').map_or((after, ""), |i| after.split_at(i));
                if !authority.is_empty() && authority != "localhost" {
                    return Err(SQLITE_ERROR);
                }
                p
            }
            None => body,
        };
        path = String::from_utf8_lossy(&percent_decode(body)).into_owned();
        let query = query.split_once('#').map_or(query, |(q, _)| q);
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            match (key, value) {
                ("mode", "memory") => memory = true,
                ("mode", "ro") => readonly = true,
                ("mode", "rw" | "rwc") => {}
                ("mode", _) => return Err(SQLITE_ERROR),
                ("cache", "shared") => shared = true,
                _ => {}
            }
        }
    }
    if path == ":memory:" {
        memory = true;
    }
    if memory {
        let shared = shared.then(|| path.clone());
        return Ok(Target {
            path: ":memory:".to_string(),
            memory: true,
            shared,
            readonly: false,
        });
    }
    Ok(Target {
        path,
        memory: false,
        shared: None,
        readonly,
    })
}

/// A fresh name for the private database of an empty file name.
fn temp_database_path() -> std::path::PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!("phprust-sqlite-{}-{n}.db", std::process::id()))
}

/// The image `VACUUM INTO` makes of the database of `conn`, in pages of `size`
/// bytes. Its texts have the engine's form ([`crate::rawtext`]).
fn compacted(conn: &Arc<tc::Connection>, size: u32) -> Result<Vec<u8>, LimboError> {
    let mut stmt = conn.prepare(format!("PRAGMA main.page_size = {size}"))?;
    while step_blocking(&mut stmt)? {}
    drop(stmt);
    let tmp = temp_database_path();
    let _ = std::fs::remove_file(&tmp);
    let into = format!(
        "VACUUM INTO '{}'",
        tmp.to_string_lossy().replace('\'', "''")
    );
    let image = conn
        .prepare(&into)
        .and_then(|mut stmt| {
            while step_blocking(&mut stmt)? {}
            Ok(())
        })
        .and_then(|()| {
            std::fs::read(&tmp).map_err(|e| LimboError::InternalError(format!("vacuum: {e}")))
        });
    if let Some(tshm) = disk::tshm_path(&tmp) {
        let _ = std::fs::remove_file(tshm);
    }
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::remove_file(sibling(&tmp, "-wal"));
    image
}

/// What the last connection `conn` to the file at `path` leaves there after
/// `PRAGMA page_size` and `VACUUM`, if they asked for pages of another size.
/// The log is empty. There may be no PHP left that could run the callback of a
/// collation: where an index needs one and the database was written to since
/// the `VACUUM`, the file keeps its page size.
fn resized(conn: &Arc<tc::Connection>, path: &Path, state: &FileState) -> Option<disk::Exchange> {
    let size = state.next_page_size();
    if size == 0 {
        return None;
    }
    let old = std::fs::read(path).ok()?;
    let new = match state.next_image(&old) {
        Some(new) => new,
        None => collations::without_callbacks(|| compacted(conn, size))?.ok()?,
    };
    disk::Exchange::new(old, new, state.syncs())
}

/// Writes all pages of the database file `image` to the log of `conn`, which is
/// in a write transaction, the last one with the commit. The schema cookie goes
/// up as in `sqlite3RunVacuum()`: the tables have other root pages.
fn write_image(conn: &Arc<tc::Connection>, image: &mut [u8]) -> Result<(), LimboError> {
    let corrupt = || LimboError::Corrupt("the vacuumed image is no database".into());
    let size = disk::page_size(image).ok_or_else(corrupt)?;
    let count = u32::try_from(image.len() / size).map_err(|_| corrupt())?;
    let mut cookie = conn.prepare("PRAGMA main.schema_version")?;
    let mut now = 0;
    while step_blocking(&mut cookie)? {
        now = cookie
            .row()
            .and_then(|r| r.get_value(0).as_int())
            .unwrap_or(now);
    }
    drop(cookie);
    let next = u32::try_from(now).unwrap_or(0).wrapping_add(1);
    image[18..20].fill(2);
    image[40..44].copy_from_slice(&next.to_be_bytes());
    let first = conn.wal_state()?.max_frame + 1;
    let mut frame = vec![0; 24 + size];
    for (no, page) in (1..=count).zip(image.chunks_exact(size)) {
        frame[..4].copy_from_slice(&no.to_be_bytes());
        frame[4..8].copy_from_slice(&(if no == count { count } else { 0 }).to_be_bytes());
        frame[24..].copy_from_slice(page);
        conn.wal_insert_frame(first + u64::from(no) - 1, &frame)?;
    }
    Ok(())
}

/// The engine features a `SQLite` database has.
fn database_opts() -> tc::DatabaseOpts {
    tc::DatabaseOpts::new()
        .with_vacuum(true)
        .with_without_rowid(true)
        .with_attach(true)
        // The engine writes a wrong pointer map (`disk::PointerMap`).
        .with_autovacuum(false)
}

/// Brings the log another process left beside the `auto_vacuum` database at
/// `path` into the file ([`disk::needs_recovery`]); whether there was one.
fn recover_log(path: &str) -> bool {
    if !disk::needs_recovery(Path::new(path)) {
        return false;
    }
    let Ok(io) = tc::PlatformIO::new() else {
        return false;
    };
    let options = tc::OpenOptions::new(Arc::new(turso_sqlite::SqliteDialect))
        .flags(tc::OpenFlags::Create)
        .db_opts(database_opts().with_autovacuum(true));
    let conn = tc::Database::open(Arc::new(io), path, options)
        .and_then(|db| db.connect(tc::ConnectOpts::new(tc::SessionRole::Superuser)));
    if let Ok(conn) = &conn {
        checkpoint_truncate(conn);
        let _ = conn.close();
    }
    conn.is_ok()
}

fn is_permission_denied(e: &LimboError) -> bool {
    matches!(
        e,
        LimboError::CompletionError(tc::CompletionError::IOError(
            std::io::ErrorKind::PermissionDenied,
            _,
        ))
    )
}

/// Whether the directory containing `path` is writable by the current user
/// (SQLite opens an existing database file read-only when its directory
/// forbids creating a journal/WAL file).
fn parent_dir_writable(path: &Path) -> bool {
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let Ok(meta) = std::fs::metadata(dir) else {
        return true;
    };
    let mode = meta.mode();
    let self_meta = std::fs::metadata("/proc/self").ok();
    if let Some(me) = self_meta {
        let uid = me.uid();
        if uid == 0 {
            return true;
        }
        if uid == meta.uid() {
            return mode & 0o200 != 0;
        }
        if me.gid() == meta.gid() {
            return mode & 0o020 != 0;
        }
        return mode & 0o002 != 0;
    }
    !meta.permissions().readonly()
}

fn remove_unused_tshm(tshm: &Path) {
    if !MULTIPROCESS_WAL || !tshm.exists() {
        return;
    }
    let Ok(io) = tc::PlatformIO::new() else {
        return;
    };
    let Ok(f) = io.open_file(&tshm.to_string_lossy(), tc::OpenFlags::NoLock, false) else {
        return;
    };
    let kind = shared_wal_lock_kind();
    if let Ok(true) = f.shared_wal_try_lock_byte(0, true, kind) {
        let _ = std::fs::remove_file(tshm);
        let _ = f.shared_wal_unlock_byte(0, kind);
    }
}

/// Empties the `.tshm` file `tshm` if nobody has the database open. A process
/// that was killed leaves in it what it knew of the log, and the engine goes by
/// that where it is newer than the log itself. It is out of date when `SQLite`
/// or a copy wrote to the database since, or the file is another one that got the
/// number of the old one. The first who opens a database finds out from the log
/// alone what is in it, as in `SQLite`.
///
/// It isn't removed: whoever opens the database at the same time may have it
/// open already, and finds it empty then.
fn forget_log_state(tshm: &Path) {
    if !MULTIPROCESS_WAL || !tshm.exists() {
        return;
    }
    let Ok(io) = tc::PlatformIO::new() else {
        return;
    };
    let Ok(f) = io.open_file(&tshm.to_string_lossy(), tc::OpenFlags::NoLock, false) else {
        return;
    };
    let kind = shared_wal_lock_kind();
    if let Ok(true) = f.shared_wal_try_lock_byte(0, true, kind) {
        let _ = f.shared_wal_set_len(0);
        let _ = f.shared_wal_unlock_byte(0, kind);
    }
}

/// Whether an opening failed for something another process does right now: it
/// holds a lock, or begins the log anew and has cut it off while it was read.
fn is_transient(error: &LimboError) -> bool {
    matches!(
        error,
        LimboError::LockingError(_)
            | LimboError::Busy
            | LimboError::CompletionError(tc::CompletionError::ShortReadWalFrame { .. })
    )
}

/// The engine database `sqlite3_open_v2()` opens for `target` (made
/// read-only when its file or directory is). `first`: this process doesn't
/// have the file open.
fn open_engine(
    target: &mut Target,
    flags: i32,
    state: &Arc<FileState>,
    multiprocess: bool,
    first: bool,
) -> Result<(Arc<tc::Database>, Option<Gate>), OpenError> {
    let dialect: Arc<dyn tc::dialect::Dialect> = Arc::new(dialect::PhpDialect::new());
    if let Some(shared) = &target.shared {
        tc::Database::open_shared_memory(shared, dialect)
            .map(|db| (db, None))
            .map_err(|_| OpenError::new(SQLITE_CANTOPEN))
    } else {
        let mut exists = false;
        // Whether the file could be written to, though this opening may not.
        let mut shared = false;
        let io: Arc<dyn tc::IO> = if target.memory {
            Arc::new(tc::MemoryIO::new())
        } else {
            let db_path = Path::new(&target.path);
            exists = db_path.exists();
            if !exists && (target.readonly || flags & SQLITE_OPEN_CREATE == 0) {
                return Err(OpenError::new(SQLITE_CANTOPEN));
            }
            if db_path.is_dir() {
                return Err(OpenError::new(SQLITE_CANTOPEN));
            }
            if exists && std::fs::File::open(db_path).is_err() {
                return Err(OpenError::new(SQLITE_CANTOPEN));
            }
            let writable =
                std::fs::metadata(db_path).map_or(true, |m| !m.permissions().readonly());
            if !writable || (exists && !parent_dir_writable(db_path)) {
                target.readonly = true;
            } else {
                // Without a journal that would have to be rolled back first.
                shared = target.readonly && !disk::has_hot_journal(db_path);
            }
            if !target.readonly {
                make_file(&target.path);
            }
            Arc::new(DiskIo::new(&target.path, state).map_err(|_| OpenError::new(SQLITE_CANTOPEN))?)
        };
        let tshm_file = (!target.memory && multiprocess)
            .then(|| disk::tshm_path(Path::new(&target.path)))
            .flatten();
        let gate = match tshm_file.as_deref().filter(|_| first) {
            Some(tshm) => Gate::enter(
                tshm,
                (!target.readonly || shared).then(|| Path::new(&target.path)),
            )
            .map_err(|gate::Shut| OpenError::new(SQLITE_CANTOPEN))?
            .map(Gate::beside_others),
            None => None,
        };
        let tshm_id = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
        let try_open = |readonly: bool, mp: bool| {
            let before = tshm_file.as_deref().and_then(tshm_id);
            let open_flags = if readonly {
                tc::OpenFlags::ReadOnly
            } else {
                tc::OpenFlags::Create
            };
            let opened = panics::call(|| {
                tc::Database::open(
                    Arc::clone(&io),
                    &target.path,
                    compat::extend(tc::OpenOptions::new(Arc::clone(&dialect)))
                        .flags(open_flags)
                        .db_opts(database_opts().with_multiprocess_wal(mp)),
                )
            });
            if opened.is_ok() && mp {
                if let Some(tshm) = tshm_file.as_deref() {
                    let after = tshm_id(tshm);
                    if (!readonly && after.is_none()) || (before.is_some() && after != before) {
                        // A racing closer unlinked our `.tshm` while we opened it; retry fresh.
                        return Err(LimboError::Busy);
                    }
                }
            }
            opened
        };
        // This process has one engine for the file. One that is read-only is of
        // no use to a connection that writes, and does not see what others
        // commit; the connection refuses writes itself.
        let mut readonly = target.readonly && !shared;
        // A read-only engine makes no `.tshm` file, and can't use an empty one.
        let forget_tshm = || {
            if let Some(tshm) = tshm_file.as_deref() {
                remove_unused_tshm(tshm);
            }
        };
        if let Some(tshm) = tshm_file.as_deref().filter(|_| first) {
            if readonly {
                remove_unused_tshm(tshm);
            } else {
                forget_log_state(tshm);
            }
        }
        let mut res = try_open(readonly, multiprocess);
        if multiprocess {
            // Two processes opening simultaneously can briefly collide on
            // turso_core's transient legacy-WAL probe lock or `.tshm` cleanup;
            // retry briefly before giving up.
            let mut delay_ms = 1u64;
            let mut waited_ms = 0u64;
            while waited_ms < 250 && res.as_ref().is_err_and(is_transient) {
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                waited_ms += delay_ms;
                delay_ms = (delay_ms * 2).min(25);
                // `SQLite` may have the file open for long, and lets others read.
                if target.readonly && !readonly && waited_ms > 30 {
                    readonly = true;
                    forget_tshm();
                }
                res = try_open(readonly, multiprocess);
            }
            if let Err(LimboError::InvalidArgument(_)) = &res {
                // Fallback on filesystems (e.g. NFS/FUSE) that reject shared WAL coordination.
                res = try_open(readonly, false);
            }
        }
        if target.readonly && !readonly && res.is_err() {
            forget_tshm();
            res = try_open(true, multiprocess);
        }
        if !target.memory && exists && !target.readonly {
            if let Err(e) = &res {
                if is_permission_denied(e) {
                    // Existing file in a read-only directory: open read-only so reads succeed
                    // and writes fail with SQLITE_READONLY (8) as SQLite does.
                    target.readonly = true;
                    res = try_open(true, multiprocess);
                    if multiprocess {
                        if let Err(LimboError::InvalidArgument(_)) = &res {
                            res = try_open(true, false);
                        }
                    }
                }
            }
        }
        if res.is_err() {
            forget_tshm();
        }
        res.map(|db| (db, gate)).map_err(|e| match e {
            LimboError::NotADB => OpenError::new(SQLITE_NOTADB),
            LimboError::Corrupt(m) if panics::is_damage(&m) => OpenError::new(SQLITE_CORRUPT),
            // Something of the schema that can't be read at all.
            LimboError::ParseError(message) if collations::any() => OpenError {
                message: message.into_bytes(),
                ..OpenError::new(SQLITE_CANTOPEN)
            },
            _ => OpenError::new(SQLITE_CANTOPEN),
        })
    }
}

impl Connection {
    /// `sqlite3_open_v2(filename, &db, flags, NULL)`.
    pub fn open(filename: &[u8], flags: i32) -> Result<Rc<Connection>, OpenError> {
        prime_engine_tls();
        let name = until_nul(filename);
        let Ok(name) = std::str::from_utf8(name) else {
            return Err(OpenError::new(SQLITE_CANTOPEN));
        };
        let mut target = resolve_target(name, flags).map_err(OpenError::new)?;
        let mut temp_path = None;
        if !target.memory && target.path.is_empty() {
            let p = temp_database_path();
            target.path = p.to_string_lossy().into_owned();
            temp_path = Some(p);
        }
        let kind = if target.memory {
            DbKind::Memory
        } else if temp_path.is_some() {
            DbKind::Private
        } else {
            DbKind::File
        };
        // A file database opens under the registry's lock, which its last
        // close holds while it leaves the file as SQLite does.
        let key = (kind == DbKind::File)
            .then(|| file_key(&target.path))
            .flatten();
        let mut files = key.as_ref().map(|_| open_files());
        let wal = match (&key, &files) {
            (Some(k), Some(f)) => f
                .iter()
                .find(|o| &o.path == k)
                .map_or_else(|| header_says_wal(k), |o| o.wal),
            _ => false,
        };
        let open = match (&key, &files) {
            (Some(k), Some(f)) => f.iter().find(|o| &o.path == k),
            _ => None,
        };
        let state = open.map_or_else(|| FileState::new(wal), |o| Arc::clone(&o.state));
        if open.is_none() && key.is_some() && !target.readonly && recover_log(&target.path) {
            state.touch();
        }
        let mut deferred_error = None;
        let (db, gate) = match open_engine(
            &mut target,
            flags,
            &state,
            MULTIPROCESS_WAL && kind == DbKind::File,
            open.is_none(),
        ) {
            Ok(opened) => opened,
            Err(OpenError {
                code: code @ (SQLITE_NOTADB | SQLITE_CORRUPT),
                ..
            }) if kind == DbKind::File => {
                // C SQLite opens non-database files lazily and reports
                // SQLITE_NOTADB (26) on the first query rather than open(),
                // and so SQLITE_CORRUPT (11) of a schema it can't read.
                deferred_error = Some(code);
                let mut mem = Target {
                    path: ":memory:".to_string(),
                    memory: true,
                    shared: None,
                    readonly: false,
                };
                open_engine(&mut mem, 0, &state, false, true)?
            }
            Err(err) => return Err(err),
        };
        let (key, kind) = if deferred_error.is_some() {
            (None, DbKind::Memory)
        } else {
            (key, kind)
        };
        let conn = panics::call(|| db.connect(tc::ConnectOpts::new(tc::SessionRole::Superuser)))
            .map_err(|_| OpenError::new(SQLITE_CANTOPEN))?;
        drop(gate);
        if target.readonly {
            // The process shares one engine database per file, which may be
            // open read-write already; this connection refuses writes itself.
            conn.set_query_only(true);
            // Nor does it empty the log when it is closed.
            conn.wal_auto_actions_disable();
        }
        let mut init_seq = 1u64;
        if let (Some(k), Some(f)) = (&key, files.as_mut()) {
            match f.iter_mut().find(|o| &o.path == k) {
                Some(o) => {
                    o.conns += 1;
                    init_seq = o.write_seq;
                }
                None => {
                    state.set_new(!conn.get_pager().db_initialized());
                    f.push(OpenFile {
                        path: k.clone(),
                        tshm: disk::tshm_path(k),
                        conns: 1,
                        wal,
                        state: Arc::clone(&state),
                        write_seq: 1,
                        exclusive_owner: None,
                        rollback_readers: HashMap::new(),
                    });
                }
            }
        }
        drop(files);
        if let Some(k) = &key {
            match_log_mode(k);
        }
        let opened_id = key
            .as_deref()
            .and_then(|k| std::fs::metadata(k).ok())
            .map(|m| (m.dev(), m.ino()));
        let changes = state.changes();
        let init_counter = state.change_counter();
        if !target.readonly {
            state.set_writable();
        }
        let journal = match kind {
            DbKind::Memory => JOURNAL_MEMORY,
            DbKind::File if wal => JOURNAL_WAL,
            DbKind::Private | DbKind::File => JOURNAL_DELETE,
        };
        let rules = dialect::Handle::new(&conn);
        let made_up = kind == DbKind::File && !conn.get_pager().db_initialized();
        let c = Rc::new(Connection {
            conn: RefCell::new(Some(conn)),
            busy: Cell::new(0),
            live: Cell::new(0),
            asked_in: RefCell::new(None),
            last: RefCell::new(LastError::default()),
            extended: Cell::new(false),
            temp_path,
            authorizer: RefCell::new(None),
            shared: target.shared,
            file: key,
            kind,
            journal: Cell::new(journal),
            temp_journal: Cell::new(JOURNAL_DELETE),
            defensive: Cell::new(false),
            temp_open: Cell::new(false),
            rules,
            as_written: Cell::new(true),
            kept: RefCell::default(),
            unsettled: Cell::new(false),
            reading: RefCell::default(),
            seen: Cell::new(Seen {
                changes,
                whole: false,
            }),
            seen_attached: RefCell::default(),
            auto_vacuum_mode: Cell::new(state.auto_vacuum()),
            state,
            synchronous: Cell::new(None),
            writable_schema: Cell::new(false),
            changed: Cell::new(None),
            busy_ms: Cell::new(0),
            lock_fd: RefCell::new(None),
            holds_exclusive: Cell::new(false),
            holds_tx_read: Cell::new(false),
            open: Cell::new(0),
            data_version: Cell::new(1),
            seen_version: Cell::new((init_seq, init_counter)),
            opened_id,
            made_up: Cell::new(made_up),
            readonly_attached: RefCell::default(),
            attached: RefCell::default(),
            is_readonly: Cell::new(target.readonly),
            attach_flags: flags & SQLITE_OPEN_READONLY,
            deferred_error: Cell::new(deferred_error),
            within: Cell::new(false),
            met_corrupt: Cell::new(false),
            schema_version_override: Cell::new(None),
        });
        if c.file.is_some() {
            LIVE_FILES.with(|l| {
                let mut l = l.borrow_mut();
                l.retain(|w| w.strong_count() > 0);
                l.push(Rc::downgrade(&c));
            });
        }
        Ok(c)
    }

    /// `sqlite3_db_config(db, SQLITE_DBCONFIG_DEFENSIVE, on, NULL)`.
    pub fn set_defensive(&self, on: bool) {
        self.defensive.set(on);
    }

    /// `OP_JournalMode` for the `journal_mode` pragma `p`: the mode it
    /// leaves, or the error of a change into or out of WAL mode inside a
    /// transaction. A pragma naming no schema sets every database and
    /// reports `main`'s. The engine keeps every database in WAL mode;
    /// [`finish_file`] leaves the file as the mode says.
    fn journal_mode(&self, p: &JournalPragma) -> Result<&'static str, (i32, Vec<u8>)> {
        let mut want = journal_mode_named(p.mode.as_deref());
        if want == Some(JOURNAL_OFF) && self.defensive.get() {
            // Defensive mode refuses OFF: a query.
            want = None;
        }
        let temp = p
            .schema
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("temp"));
        if p.schema.is_none() && want.is_some() && self.temp_open.get() {
            let _ = self.journal_op(true, want)?;
        }
        let e = self.journal_op(temp, want)?;
        Ok(JOURNAL_MODES[usize::from(e)])
    }

    /// One database's `OP_JournalMode` (`temp` or `main`).
    fn journal_op(&self, temp: bool, want: Option<u8>) -> Result<u8, (i32, Vec<u8>)> {
        let (cell, kind) = if temp {
            (&self.temp_journal, DbKind::Private)
        } else {
            (&self.journal, self.kind)
        };
        let old = cell.get();
        let mut new = want.unwrap_or(old);
        // No WAL for a temporary database or one in memory.
        if new == JOURNAL_WAL && kind != DbKind::File {
            new = old;
        }
        if new != old && (old == JOURNAL_WAL || new == JOURNAL_WAL) {
            if !self.get_autocommit() {
                let msg = format!(
                    "cannot change {} wal mode from within a transaction",
                    if new == JOURNAL_WAL { "into" } else { "out of" }
                );
                return Err((SQLITE_ERROR, msg.into_bytes()));
            }
            if self.is_readonly.get() && kind == DbKind::File {
                return Err((SQLITE_READONLY, errstr(SQLITE_READONLY)));
            }
            if let Some(key) = &self.file {
                if let Some(f) = open_files().iter_mut().find(|o| &o.path == key) {
                    f.wal = new == JOURNAL_WAL;
                    f.state.set_wal(f.wal);
                }
            }
        }
        // `sqlite3PagerSetJournalMode()`: a database in memory keeps MEMORY
        // or OFF.
        if kind == DbKind::Memory && new != JOURNAL_MEMORY && new != JOURNAL_OFF {
            new = old;
        }
        cell.set(new);
        Ok(new)
    }

    fn conn_id(&self) -> usize {
        std::ptr::from_ref(self) as usize
    }

    fn ensure_lock_fd(&self) -> Option<Arc<dyn tc::io::File>> {
        if !MULTIPROCESS_WAL {
            return None;
        }
        if let Some(f) = self.lock_fd.borrow().as_ref() {
            return Some(Arc::clone(f));
        }
        let key = self.file.as_deref()?;
        // Lock on the relocated `.tshm` file at `EXCLUSIVE_LOCK_OFFSET` so we
        // never collide with Turso's whole-file legacy-WAL probe on `key`.
        let target = disk::tshm_path(key)
            .filter(|p| p.exists())
            .unwrap_or_else(|| key.to_path_buf());
        let io = tc::PlatformIO::new().ok()?;
        let flags = if self.is_readonly.get() {
            tc::OpenFlags::ReadOnly | tc::OpenFlags::NoLock
        } else {
            tc::OpenFlags::NoLock
        };
        let f = io
            .open_file(&target.to_string_lossy(), flags, false)
            .or_else(|_| {
                io.open_file(
                    &target.to_string_lossy(),
                    tc::OpenFlags::ReadOnly | tc::OpenFlags::NoLock,
                    false,
                )
            })
            .ok()?;
        *self.lock_fd.borrow_mut() = Some(Arc::clone(&f));
        Some(f)
    }

    /// Whether the backing database file was removed or replaced by a different
    /// inode since this connection opened it.
    fn file_removed(&self) -> bool {
        let (Some(key), Some((dev, ino))) = (self.file.as_deref(), self.opened_id) else {
            return false;
        };
        match std::fs::metadata(key) {
            Ok(m) => m.dev() != dev || m.ino() != ino,
            Err(_) => true,
        }
    }

    fn current_version_pair(&self) -> (u64, u32) {
        let seq = self.file.as_deref().map_or(0, |key| {
            open_files()
                .iter()
                .find(|o| o.path == key)
                .map_or(0, |o| o.write_seq)
        });
        (seq, self.state.change_counter())
    }

    /// `PRAGMA data_version`: increments whenever another connection or process
    /// has committed a change since the last observation.
    fn current_data_version(&self) -> i64 {
        let cur = self.current_version_pair();
        if cur != self.seen_version.get() {
            self.data_version.set(self.data_version.get() + 1);
            self.seen_version.set(cur);
        }
        i64::try_from(self.data_version.get()).unwrap_or(1)
    }

    fn add_rollback_reader(&self) {
        let Some(key) = self.file.as_deref() else {
            return;
        };
        let me = self.conn_id();
        let mut files = open_files();
        if let Some(o) = files.iter_mut().find(|o| o.path == key) {
            *o.rollback_readers.entry(me).or_insert(0) += 1;
        }
    }

    fn remove_rollback_reader(&self) {
        let Some(key) = self.file.as_deref() else {
            return;
        };
        let me = self.conn_id();
        let mut files = open_files();
        if let Some(o) = files.iter_mut().find(|o| o.path == key) {
            if let Some(n) = o.rollback_readers.get_mut(&me) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    o.rollback_readers.remove(&me);
                }
            }
        }
    }

    fn other_rollback_reader(&self) -> bool {
        let Some(key) = self.file.as_deref() else {
            return false;
        };
        let me = self.conn_id();
        let files = open_files();
        files.iter().find(|o| o.path == key).is_some_and(|o| {
            !o.wal && o.rollback_readers.keys().any(|&id| id != me)
        })
    }

    fn release_locks(&self) {
        if self.holds_exclusive.replace(false) {
            if let Some(key) = self.file.as_deref() {
                let me = self.conn_id();
                let mut files = open_files();
                if let Some(o) = files.iter_mut().find(|o| o.path == key) {
                    if o.exclusive_owner == Some(me) {
                        o.exclusive_owner = None;
                    }
                }
            }
            if let Some(f) = self.lock_fd.borrow().as_ref() {
                let _ = f.shared_wal_unlock_byte(EXCLUSIVE_LOCK_OFFSET, shared_wal_lock_kind());
            }
        }
        if self.holds_tx_read.replace(false) {
            self.remove_rollback_reader();
        }
    }

    fn retry_busy(&self, mut try_once: impl FnMut() -> bool) -> Result<(), (i32, Option<Vec<u8>>)> {
        if try_once() {
            return Ok(());
        }
        let max_ms = self.busy_ms.get();
        if max_ms == 0 {
            return Err((SQLITE_BUSY, None));
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(max_ms);
        let mut delay_ms = 1u64;
        loop {
            let now = std::time::Instant::now();
            if now >= deadline {
                return Err((SQLITE_BUSY, None));
            }
            let remaining = deadline.saturating_duration_since(now);
            std::thread::sleep(remaining.min(std::time::Duration::from_millis(delay_ms)));
            if try_once() {
                return Ok(());
            }
            delay_ms = (delay_ms * 2).min(25);
        }
    }

    /// Has the engine take over the database another process made in the file,
    /// which was empty when it was opened. Until then the engine goes on with
    /// an empty one that is in no file. A transaction that has read that one
    /// goes on with it too, and cannot write.
    fn read_made(&self, conn: &Arc<tc::Connection>) -> Result<(), LimboError> {
        if !self.made_up.get() {
            return Ok(());
        }
        let reads = |c: &Rc<Connection>| {
            c.file == self.file && c.engine().is_some_and(|c| c.get_pager().holds_read_lock())
        };
        if LIVE_FILES.with(|l| {
            l.borrow()
                .iter()
                .filter_map(std::rc::Weak::upgrade)
                .any(|c| reads(&c))
        }) {
            return Ok(());
        }
        let pager = conn.get_pager();
        if !pager.db_initialized() {
            let size = pager.get_page_size_unchecked().get();
            let mut made = Ok(false);
            let _ = self.retry_busy(|| {
                made = self.state.made(size);
                !matches!(made, Err(LimboError::Busy))
            });
            if !made? {
                return Ok(());
            }
            disk::taking_over(|| loop {
                match pager.maybe_allocate_page1()? {
                    IOResult::Done(()) => return Ok::<_, LimboError>(()),
                    IOResult::IO(io) => io.wait(&*pager.io)?,
                }
            })?;
        }
        if self.state.is_wal() {
            self.journal.set(JOURNAL_WAL);
            if let Some(o) = open_files()
                .iter_mut()
                .find(|o| self.file.as_ref() == Some(&o.path))
            {
                o.wal = true;
            }
        }
        self.made_up.set(false);
        pager.clear_page_cache(false);
        pager.set_schema_cookie(None);
        let mut read = Ok(());
        let _ = self.retry_busy(|| {
            read = conn.maybe_reparse_schema();
            !matches!(read, Err(LimboError::Busy))
        });
        read
    }

    /// Runs `stmt` from its beginning to its first row. When another process
    /// made the database just as this one was to write the first page, `stmt`
    /// begins again, on that database.
    fn start(&self, stmt: &mut tc::Statement) -> Result<bool, LimboError> {
        if !self.made_up.get() {
            return step_blocking(stmt);
        }
        let res = step_unless(stmt, || self.state.overtaken());
        let busy = matches!(res, Err(LimboError::Busy | LimboError::BusySnapshot));
        let Some(conn) = self.engine().filter(|_| busy && self.state.overtaken()) else {
            return res;
        };
        self.read_made(&conn)?;
        if self.made_up.get() {
            return res;
        }
        stmt.reset()?;
        step_blocking(stmt)
    }

    fn acquire_exclusive(&self) -> Result<(), (i32, Option<Vec<u8>>)> {
        if self.kind != DbKind::File || self.holds_exclusive.get() {
            return Ok(());
        }
        let Some(key) = self.file.as_deref() else {
            return Ok(());
        };
        let me = self.conn_id();
        let lock_fd = self.ensure_lock_fd();
        let kind = shared_wal_lock_kind();
        self.retry_busy(|| {
            let mut files = open_files();
            let Some(o) = files.iter_mut().find(|o| o.path == key) else {
                return true;
            };
            if o.exclusive_owner.is_some_and(|id| id != me) {
                return false;
            }
            if !o.wal && o.rollback_readers.keys().any(|&id| id != me) {
                return false;
            }
            if let Some(f) = lock_fd.as_ref() {
                match f.shared_wal_try_lock_byte(EXCLUSIVE_LOCK_OFFSET, true, kind) {
                    Ok(true) => {}
                    Ok(false) => return false,
                    Err(_) => {}
                }
            }
            o.exclusive_owner = Some(me);
            true
        })?;
        self.holds_exclusive.set(true);
        Ok(())
    }

    fn check_not_exclusive(&self) -> Result<(), (i32, Option<Vec<u8>>)> {
        if self.kind != DbKind::File || self.holds_exclusive.get() {
            return Ok(());
        }
        let Some(key) = self.file.as_deref() else {
            return Ok(());
        };
        let me = self.conn_id();
        let lock_fd = self.ensure_lock_fd();
        let kind = shared_wal_lock_kind();
        self.retry_busy(|| {
            let files = open_files();
            if files
                .iter()
                .find(|o| o.path == key)
                .is_some_and(|o| o.exclusive_owner.is_some_and(|id| id != me))
            {
                return false;
            }
            drop(files);
            if let Some(f) = lock_fd.as_ref() {
                match f.shared_wal_try_lock_byte(EXCLUSIVE_LOCK_OFFSET, false, kind) {
                    Ok(true) => {
                        let _ = f.shared_wal_unlock_byte(EXCLUSIVE_LOCK_OFFSET, kind);
                    }
                    Ok(false) => return false,
                    Err(_) => {}
                }
            }
            true
        })
    }

    /// Handles `CREATE TRIGGER ... INSTEAD OF`, `DROP TRIGGER` for an `INSTEAD OF`
    /// trigger, and `INSERT`/`UPDATE`/`DELETE` targeting a view with `INSTEAD OF` triggers.
    /// Returns `Some(Ok(used))` if handled via a no-op prepared statement, or `Some(Err(rc))`.
    fn prepare_instead_of(&self, sql: &[u8]) -> Option<Result<(Option<tc::Statement>, usize), i32>> {
        use turso_core::ast::{Cmd, Stmt, TriggerTime};
        let is_create = starts_with_keyword(sql, b"create");
        let is_drop = starts_with_keyword(sql, b"drop");
        let is_dml = self.rules.has_instead_of_triggers()
            && (starts_with_keyword(sql, b"insert")
                || starts_with_keyword(sql, b"replace")
                || starts_with_keyword(sql, b"update")
                || starts_with_keyword(sql, b"delete"));
        if !is_create && !is_drop && !is_dml {
            return None;
        }
        let mut parser = turso_parser::parser::Parser::new(sql);
        let Ok(Some(Cmd::Stmt(stmt))) = parser.next_cmd() else {
            return None;
        };
        let used = tail_of(sql, parser.offset());
        match stmt {
            Stmt::CreateTrigger {
                if_not_exists,
                trigger_name,
                time: Some(TriggerTime::InsteadOf),
                event,
                tbl_name,
                when_clause,
                commands,
                ..
            } => {
                let conn = self.engine()?;
                let view = tbl_name.name.as_str().to_string();
                let is_view = dialect::find(&conn, None, &view)
                    .is_some_and(|o| o.view.is_some());
                if !is_view {
                    let msg = format!("cannot create INSTEAD OF trigger on table: {view}");
                    self.set_error(SQLITE_ERROR, Some(msg.into_bytes()));
                    return Some(Err(SQLITE_ERROR));
                }
                let tname = trigger_name.name.as_str().to_string();
                let added = self.rules.add_instead_of_trigger(dialect::InsteadOfTrigger {
                    name: tname.clone(),
                    view_name: view,
                    event,
                    when_clause: when_clause.map(|b| *b),
                    commands,
                });
                if !added && !if_not_exists {
                    let msg = format!("trigger {tname} already exists");
                    self.set_error(SQLITE_ERROR, Some(msg.into_bytes()));
                    return Some(Err(SQLITE_ERROR));
                }
                self.set_error(SQLITE_OK, None);
                Some(
                    self.prepare_internal("PRAGMA auto_vacuum=NONE")
                        .map(|s| (Some(s), used)),
                )
            }
            Stmt::DropTrigger { trigger_name, .. } => {
                if self
                    .rules
                    .remove_instead_of_trigger(trigger_name.name.as_str())
                {
                    self.set_error(SQLITE_OK, None);
                    return Some(
                        self.prepare_internal("PRAGMA auto_vacuum=NONE")
                            .map(|s| (Some(s), used)),
                    );
                }
                None
            }
            Stmt::DropTable { tbl_name, .. } => {
                let db = tbl_name.namespace.as_ref().map(|n| n.as_str());
                if self.rules.vtab_meta(db, tbl_name.name.as_str()).is_some() {
                    self.set_error(SQLITE_OK, None);
                    return Some(
                        self.prepare_internal("PRAGMA auto_vacuum=NONE")
                            .map(|s| (Some(s), used)),
                    );
                }
                None
            }
            Stmt::Insert { tbl_name, .. } if is_dml => {
                if self
                    .rules
                    .instead_of_triggers_for(tbl_name.name.as_str(), "insert")
                    .is_empty()
                {
                    return None;
                }
                self.set_error(SQLITE_OK, None);
                Some(
                    self.prepare_internal("PRAGMA auto_vacuum=NONE")
                        .map(|s| (Some(s), used)),
                )
            }
            Stmt::Delete { tbl_name, .. } if is_dml => {
                if self
                    .rules
                    .instead_of_triggers_for(tbl_name.name.as_str(), "delete")
                    .is_empty()
                {
                    return None;
                }
                self.set_error(SQLITE_OK, None);
                Some(
                    self.prepare_internal("PRAGMA auto_vacuum=NONE")
                        .map(|s| (Some(s), used)),
                )
            }
            Stmt::Update(u) if is_dml => {
                if self
                    .rules
                    .instead_of_triggers_for(u.tbl_name.name.as_str(), "update")
                    .is_empty()
                {
                    return None;
                }
                self.set_error(SQLITE_OK, None);
                Some(
                    self.prepare_internal("PRAGMA auto_vacuum=NONE")
                        .map(|s| (Some(s), used)),
                )
            }
            _ => None,
        }
    }

    /// Drops a supported virtual table (`fts3`, `fts4`, `fts5`, `rtree`,
    /// `rtree_i32`) and all its shadow tables cleanly — including on reopened
    /// connections where Turso's `op_vdestroy` lacks the in-memory `syms.vtabs`
    /// entry. Returns `Ok(true)` if handled.
    fn exec_vtab_drop(&self, sql: &[u8]) -> Result<bool, Failure> {
        if !starts_with_keyword(sql, b"drop") {
            return Ok(false);
        }
        use turso_core::ast::{Cmd, Stmt};
        let Some(Ok(Cmd::Stmt(Stmt::DropTable { tbl_name, .. }))) =
            turso_parser::parser::Parser::new(sql).next()
        else {
            return Ok(false);
        };
        let db = tbl_name.namespace.as_ref().map(|n| n.as_str());
        let Some(meta) = self.rules.vtab_meta(db, tbl_name.name.as_str()) else {
            return Ok(false);
        };
        let Some(conn) = self.engine() else {
            return Err((SQLITE_MISUSE, None));
        };
        if conn.get_query_only() || (db.is_none() && self.is_readonly.get()) {
            return Err((SQLITE_READONLY, None));
        }
        let saved_changes = conn.changes();
        let resolved_db = db.map(|d| self.rules.attached_as(d).unwrap_or_else(|| d.to_string()));
        let schema_tbl = match resolved_db.as_deref() {
            Some(d) if d.eq_ignore_ascii_case("temp") => "sqlite_temp_schema".to_string(),
            Some(d) => format!("{}.sqlite_schema", compat::quoted(d)),
            None => "main.sqlite_schema".to_string(),
        };
        let prefix = resolved_db
            .as_deref()
            .map_or(String::new(), |d| format!("{}.", compat::quoted(d)));
        let del_sql = format!(
            "DELETE FROM {schema_tbl} WHERE type = 'table' AND lower(name) = lower(?)"
        );
        let alone = conn.get_auto_commit();
        if alone {
            self.transaction("BEGIN IMMEDIATE")
                .map_err(|e| self.error_in(e, sql))?;
        }
        let mut res: Result<(), LimboError> = (|| {
            conn.start_nested();
            let step_res = (|| {
                let mut stmt = conn.prepare_internal(&del_sql)?;
                if let Some(i) = NonZero::new(1) {
                    stmt.bind_at(i, tc::Value::build_text(meta.name.clone()))?;
                }
                while step_blocking(&mut stmt)? {}
                for shadow in meta.shadow_table_names() {
                    let drop_sql =
                        format!("DROP TABLE IF EXISTS {prefix}{}", compat::quoted(&shadow));
                    let mut ds = conn.prepare_internal(&drop_sql)?;
                    while step_blocking(&mut ds)? {}
                }
                Ok(())
            })();
            conn.end_nested();
            step_res
        })();
        if alone {
            if res.is_ok() {
                res = self.transaction("COMMIT");
            } else {
                let _ = self.transaction("ROLLBACK");
            }
        }
        if let Err(e) = res {
            conn.set_changes(saved_changes);
            return Err(self.error_in(e, sql));
        }
        let _ = conn.force_reparse_schema_without_publish();
        self.rules.drop_table_meta(&meta.name);
        conn.set_changes(saved_changes);
        Ok(true)
    }

    /// Executes `INSTEAD OF` triggers for an `INSERT`/`UPDATE`/`DELETE` on a view.
    /// Returns `Ok(true)` if handled by `INSTEAD OF` triggers.
    fn exec_instead_of(&self, sql: &[u8]) -> Result<bool, Failure> {
        if !self.rules.has_instead_of_triggers() {
            return Ok(false);
        }
        if !starts_with_keyword(sql, b"insert")
            && !starts_with_keyword(sql, b"replace")
            && !starts_with_keyword(sql, b"update")
            && !starts_with_keyword(sql, b"delete")
        {
            return Ok(false);
        }
        let Some(conn) = self.engine() else {
            return Ok(false);
        };
        use turso_core::ast::{Cmd, InsertBody, Stmt};
        let Some(Ok(Cmd::Stmt(stmt))) = turso_parser::parser::Parser::new(sql).next() else {
            return Ok(false);
        };
        let eval_when = |when: &Option<tc::ast::Expr>,
                         old_pairs: &[(String, tc::Value)],
                         new_pairs: &[(String, tc::Value)]|
         -> bool {
            let Some(expr) = when else { return true };
            let mut expr = expr.clone();
            if !old_pairs.is_empty() {
                substitute_trigger_expr(&mut expr, "old", 0, old_pairs);
            }
            if !new_pairs.is_empty() {
                substitute_trigger_expr(&mut expr, "new", 0, new_pairs);
            }
            let q = format!("SELECT ({expr})");
            let Ok(mut s) = conn.prepare_internal(&q) else {
                return false;
            };
            if matches!(step_blocking(&mut s), Ok(true)) {
                if let Some(v) = s.row().map(|r| r.get_value(0)) {
                    return match v {
                        tc::Value::Null => false,
                        tc::Value::Numeric(Numeric::Integer(i)) => *i != 0,
                        tc::Value::Numeric(Numeric::Float(f)) => f64::from(*f) != 0.0,
                        tc::Value::Text(t) => t.as_str().parse::<f64>().unwrap_or(0.0) != 0.0,
                        tc::Value::Blob(_) => false,
                    };
                }
            }
            false
        };
        match stmt {
            Stmt::Insert {
                tbl_name,
                columns,
                body,
                ..
            } => {
                let view = tbl_name.name.as_str().to_string();
                let triggers = self.rules.instead_of_triggers_for(&view, "insert");
                if triggers.is_empty() {
                    return Ok(false);
                }
                if self.is_outdated(&conn) {
                    return Err((SQLITE_BUSY, None));
                }
                let Some(obj) = dialect::find(&conn, None, &view) else {
                    return Ok(false);
                };
                let view_cols: Vec<String> = obj.columns.into_iter().map(|(n, _)| n).collect();
                let target_cols: Vec<String> = if columns.is_empty() {
                    view_cols.clone()
                } else {
                    columns.iter().map(|c| c.as_str().to_string()).collect()
                };
                let mut rows = Vec::new();
                match &body {
                    InsertBody::Select(sel, _) => {
                        let q = sel.to_string();
                        let mut s = conn
                            .prepare(&q)
                            .map_err(|e| self.error_in(e, q.as_bytes()))?;
                        while step_blocking(&mut s)
                            .map_err(|e| self.error_in(e, q.as_bytes()))?
                        {
                            if let Some(r) = s.row() {
                                rows.push(
                                    (0..r.len())
                                        .map(|i| r.get_value(i).clone())
                                        .collect::<Vec<_>>(),
                                );
                            }
                        }
                    }
                    InsertBody::DefaultValues => {
                        rows.push(vec![tc::Value::Null; target_cols.len()]);
                    }
                }
                let guard = self.begin_unique_guard();
                let mut err = None;
                for row_vals in &rows {
                    let mut new_pairs: Vec<(String, tc::Value)> = view_cols
                        .iter()
                        .map(|c| (c.clone(), tc::Value::Null))
                        .collect();
                    for (col, val) in target_cols.iter().zip(row_vals.iter()) {
                        if let Some(slot) = new_pairs
                            .iter_mut()
                            .find(|(n, _)| n.eq_ignore_ascii_case(col))
                        {
                            slot.1 = val.clone();
                        }
                    }
                    for trig in &triggers {
                        if !eval_when(&trig.when_clause, &[], &new_pairs) {
                            continue;
                        }
                        for cmd in &trig.commands {
                            let mut cmd = cmd.clone();
                            substitute_trigger_cmd(&mut cmd, "new", 0, &new_pairs);
                            let cmd_sql = cmd.to_string();
                            let r = conn.prepare(&cmd_sql).and_then(|mut s| {
                                while step_blocking(&mut s)? {}
                                Ok(())
                            });
                            if let Err(e) = r {
                                err = Some(self.error_in(e, cmd_sql.as_bytes()));
                                break;
                            }
                        }
                        if err.is_some() {
                            break;
                        }
                    }
                    if err.is_some() {
                        break;
                    }
                }
                if let Some(auto) = guard {
                    self.finish_unique_guard(auto, err.is_none());
                }
                if let Some(e) = err {
                    return Err(e);
                }
                self.changed.set(i64::try_from(rows.len()).ok());
                self.unsettled.set(true);
                Ok(true)
            }
            Stmt::Delete {
                tbl_name,
                where_clause,
                ..
            } => {
                let view = tbl_name.name.as_str().to_string();
                let triggers = self.rules.instead_of_triggers_for(&view, "delete");
                if triggers.is_empty() {
                    return Ok(false);
                }
                if self.is_outdated(&conn) {
                    return Err((SQLITE_BUSY, None));
                }
                let Some(obj) = dialect::find(&conn, None, &view) else {
                    return Ok(false);
                };
                let view_cols: Vec<String> = obj.columns.into_iter().map(|(n, _)| n).collect();
                let q = match where_clause {
                    Some(w) => format!("SELECT * FROM {} WHERE {w}", compat::quoted(&view)),
                    None => format!("SELECT * FROM {}", compat::quoted(&view)),
                };
                let mut rows = Vec::new();
                let mut s = conn
                    .prepare(&q)
                    .map_err(|e| self.error_in(e, q.as_bytes()))?;
                while step_blocking(&mut s).map_err(|e| self.error_in(e, q.as_bytes()))? {
                    if let Some(r) = s.row() {
                        rows.push(
                            (0..r.len())
                                .map(|i| r.get_value(i).clone())
                                .collect::<Vec<_>>(),
                        );
                    }
                }
                let guard = self.begin_unique_guard();
                let mut err = None;
                for row_vals in &rows {
                    let old_pairs: Vec<(String, tc::Value)> = view_cols
                        .iter()
                        .cloned()
                        .zip(row_vals.iter().cloned())
                        .collect();
                    for trig in &triggers {
                        if !eval_when(&trig.when_clause, &old_pairs, &[]) {
                            continue;
                        }
                        for cmd in &trig.commands {
                            let mut cmd = cmd.clone();
                            substitute_trigger_cmd(&mut cmd, "old", 0, &old_pairs);
                            let cmd_sql = cmd.to_string();
                            let r = conn.prepare(&cmd_sql).and_then(|mut s| {
                                while step_blocking(&mut s)? {}
                                Ok(())
                            });
                            if let Err(e) = r {
                                err = Some(self.error_in(e, cmd_sql.as_bytes()));
                                break;
                            }
                        }
                        if err.is_some() {
                            break;
                        }
                    }
                    if err.is_some() {
                        break;
                    }
                }
                if let Some(auto) = guard {
                    self.finish_unique_guard(auto, err.is_none());
                }
                if let Some(e) = err {
                    return Err(e);
                }
                self.changed.set(i64::try_from(rows.len()).ok());
                self.unsettled.set(true);
                Ok(true)
            }
            Stmt::Update(u) => {
                let view = u.tbl_name.name.as_str().to_string();
                let triggers = self.rules.instead_of_triggers_for(&view, "update");
                if triggers.is_empty() {
                    return Ok(false);
                }
                if self.is_outdated(&conn) {
                    return Err((SQLITE_BUSY, None));
                }
                let Some(obj) = dialect::find(&conn, None, &view) else {
                    return Ok(false);
                };
                let view_cols: Vec<String> = obj.columns.into_iter().map(|(n, _)| n).collect();
                let q = match &u.where_clause {
                    Some(w) => format!("SELECT * FROM {} WHERE {w}", compat::quoted(&view)),
                    None => format!("SELECT * FROM {}", compat::quoted(&view)),
                };
                let mut rows = Vec::new();
                let mut s = conn
                    .prepare(&q)
                    .map_err(|e| self.error_in(e, q.as_bytes()))?;
                while step_blocking(&mut s).map_err(|e| self.error_in(e, q.as_bytes()))? {
                    if let Some(r) = s.row() {
                        rows.push(
                            (0..r.len())
                                .map(|i| r.get_value(i).clone())
                                .collect::<Vec<_>>(),
                        );
                    }
                }
                let guard = self.begin_unique_guard();
                let mut err = None;
                for row_vals in &rows {
                    let old_pairs: Vec<(String, tc::Value)> = view_cols
                        .iter()
                        .cloned()
                        .zip(row_vals.iter().cloned())
                        .collect();
                    let mut new_pairs = old_pairs.clone();
                    for set in &u.sets {
                        let mut expr = (*set.expr).clone();
                        let _ = tc::walk_expr_mut(&mut expr, &mut |e: &mut tc::ast::Expr| {
                            if let tc::ast::Expr::Id(n) | tc::ast::Expr::Name(n) = e {
                                if let Some((_, v)) = old_pairs
                                    .iter()
                                    .find(|(c, _)| c.eq_ignore_ascii_case(n.as_str()))
                                {
                                    *e = match v {
                                        tc::Value::Null => tc::ast::Expr::Literal(tc::ast::Literal::Null),
                                        tc::Value::Numeric(Numeric::Integer(i)) => {
                                            tc::ast::Expr::Literal(tc::ast::Literal::Numeric(i.to_string()))
                                        }
                                        tc::Value::Numeric(Numeric::Float(f)) => {
                                            tc::ast::Expr::Literal(tc::ast::Literal::Numeric(format!("{:?}", f64::from(*f))))
                                        }
                                        tc::Value::Text(t) => tc::ast::Expr::Literal(
                                            tc::ast::Literal::String(format!("'{}'", t.as_str().replace('\'', "''"))),
                                        ),
                                        tc::Value::Blob(_) => tc::ast::Expr::Literal(tc::ast::Literal::Null),
                                    };
                                }
                            }
                            Ok(tc::WalkControl::Continue)
                        });
                        let eq = format!("SELECT ({expr})");
                        if let Ok(mut es) = conn.prepare_internal(&eq) {
                            if matches!(step_blocking(&mut es), Ok(true)) {
                                if let Some(v) = es.row().map(|r| r.get_value(0).clone()) {
                                    for col in &set.col_names {
                                        if let Some(slot) = new_pairs
                                            .iter_mut()
                                            .find(|(c, _)| c.eq_ignore_ascii_case(col.as_str()))
                                        {
                                            slot.1 = v.clone();
                                        }
                                    }
                                }
                            }
                        }
                    }
                    for trig in &triggers {
                        if !eval_when(&trig.when_clause, &old_pairs, &new_pairs) {
                            continue;
                        }
                        for cmd in &trig.commands {
                            let mut cmd = cmd.clone();
                            substitute_trigger_cmd(&mut cmd, "old", 0, &old_pairs);
                            substitute_trigger_cmd(&mut cmd, "new", 0, &new_pairs);
                            let cmd_sql = cmd.to_string();
                            let r = conn.prepare(&cmd_sql).and_then(|mut s| {
                                while step_blocking(&mut s)? {}
                                Ok(())
                            });
                            if let Err(e) = r {
                                err = Some(self.error_in(e, cmd_sql.as_bytes()));
                                break;
                            }
                        }
                        if err.is_some() {
                            break;
                        }
                    }
                    if err.is_some() {
                        break;
                    }
                }
                if let Some(auto) = guard {
                    self.finish_unique_guard(auto, err.is_none());
                }
                if let Some(e) = err {
                    return Err(e);
                }
                self.changed.set(i64::try_from(rows.len()).ok());
                self.unsettled.set(true);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn recursive_triggers_on(&self) -> bool {
        self.kept
            .borrow()
            .get("recursive_triggers")
            .copied()
            .unwrap_or(0)
            != 0
    }

    fn reverse_unordered_on(&self) -> bool {
        self.kept
            .borrow()
            .get("reverse_unordered_selects")
            .copied()
            .unwrap_or(0)
            != 0
    }

    /// Drops Turso's MVCC-only `__turso_internal_seq___turso_internal_autoincrement_*`
    /// backing table right after `CREATE TABLE ... AUTOINCREMENT` so on-disk files
    /// never retain `__turso_internal_*` tables (WAL mode uses `sqlite_sequence`).
    fn cleanup_autoincrement_backing(&self, sql: &[u8]) {
        if !starts_with_keyword(sql, b"create") {
            return;
        }
        let lower = String::from_utf8_lossy(sql).to_ascii_lowercase();
        if !lower.contains("autoincrement") {
            return;
        }
        let Some(conn) = self.engine() else {
            return;
        };
        let saved_changes = conn.changes();
        let mut names = Vec::new();
        if let Ok(mut stmt) = conn.prepare_internal(
            "SELECT name FROM sqlite_schema \
             WHERE type = 'table' AND name LIKE '__turso_internal_seq___turso_internal_autoincrement_%'",
        ) {
            while matches!(step_blocking(&mut stmt), Ok(true)) {
                if let Some(row) = stmt.row() {
                    if let tc::Value::Text(t) = row.get_value(0) {
                        names.push(t.to_string());
                    }
                }
            }
        }
        if names.is_empty() {
            return;
        }
        let alone = conn.get_auto_commit();
        if alone && self.transaction("BEGIN IMMEDIATE").is_err() {
            return;
        }
        conn.start_nested();
        for name in names {
            let drop_sql = format!("DROP TABLE IF EXISTS {}", compat::quoted(&name));
            if let Ok(mut stmt) = conn.prepare_internal(&drop_sql) {
                while matches!(step_blocking(&mut stmt), Ok(true)) {}
            }
        }
        conn.end_nested();
        if alone {
            let _ = self.transaction("COMMIT");
        }
        conn.set_changes(saved_changes);
    }

    /// Creates or drops backing shadow tables for `fts3`, `fts4`, `fts5`,
    /// `rtree`, and `rtree_i32` virtual tables right after `CREATE VIRTUAL
    /// TABLE` or `DROP TABLE` succeeds.
    fn sync_vtab_shadow(&self, sql: &[u8]) {
        let Some(conn) = self.engine() else {
            return;
        };
        if starts_with_keyword(sql, b"create") {
            let text = String::from_utf8_lossy(sql);
            if let Some((db, name, module, args)) = crate::vtabs::parse_create_vtab_sql(&text) {
                if let Some(meta) = crate::vtabs::VTabMeta::from_spec(&name, &module, &args, None) {
                    let saved_changes = conn.changes();
                    let create_sql = meta.create_backing_sql(db.as_deref());
                    let alone = conn.get_auto_commit();
                    if !alone || self.transaction("BEGIN IMMEDIATE").is_ok() {
                        conn.start_nested();
                        if let Ok(mut stmt) = conn.prepare_internal(&create_sql) {
                            while matches!(step_blocking(&mut stmt), Ok(true)) {}
                        }
                        conn.end_nested();
                        if alone {
                            let _ = self.transaction("COMMIT");
                        }
                    }
                    conn.set_changes(saved_changes);
                    self.rules.register_vtab(meta);
                }
            }
        } else if starts_with_keyword(sql, b"drop") {
            let drops = self.rules.take_pending_vtab_drops();
            if drops.is_empty() {
                return;
            }
            let saved_changes = conn.changes();
            let alone = conn.get_auto_commit();
            if !alone || self.transaction("BEGIN IMMEDIATE").is_ok() {
                conn.start_nested();
                for (db, meta) in drops {
                    let prefix = db
                        .as_deref()
                        .map_or(String::new(), |d| format!("{}.", compat::quoted(d)));
                    for shadow in meta.shadow_table_names() {
                        let drop_sql =
                            format!("DROP TABLE IF EXISTS {prefix}{}", compat::quoted(&shadow));
                        if let Ok(mut stmt) = conn.prepare_internal(&drop_sql) {
                            while matches!(step_blocking(&mut stmt), Ok(true)) {}
                        }
                    }
                }
                conn.end_nested();
                if alone {
                    let _ = self.transaction("COMMIT");
                }
            }
            conn.set_changes(saved_changes);
        }
    }

    fn fetch_table_rows(&self, table: &str, col_names: &[String]) -> HashMap<i64, Vec<tc::Value>> {
        let mut map = HashMap::new();
        let Some(conn) = self.engine() else {
            return map;
        };
        let cols_sql = col_names
            .iter()
            .map(|c| compat::quoted(c))
            .collect::<Vec<_>>()
            .join(", ");
        let q = format!("SELECT rowid, {cols_sql} FROM {}", compat::quoted(table));
        if let Ok(mut stmt) = conn.prepare_internal(&q) {
            while matches!(step_blocking(&mut stmt), Ok(true)) {
                if let Some(row) = stmt.row() {
                    if let Some(id) = row.get_value(0).as_int() {
                        let vals = (1..=col_names.len())
                            .map(|i| row.get_value(i).clone())
                            .collect();
                        map.insert(id, vals);
                    }
                }
            }
        }
        map
    }

    fn fetch_matching_rowids(&self, table: &str, where_sql: Option<&str>) -> HashSet<i64> {
        let mut set = HashSet::new();
        let Some(conn) = self.engine() else {
            return set;
        };
        let q = match where_sql {
            Some(w) => format!("SELECT rowid FROM {} WHERE {w}", compat::quoted(table)),
            None => format!("SELECT rowid FROM {}", compat::quoted(table)),
        };
        if let Ok(mut stmt) = conn.prepare_internal(&q) {
            while matches!(step_blocking(&mut stmt), Ok(true)) {
                if let Some(id) = stmt.row().and_then(|r| r.get_value(0).as_int()) {
                    set.insert(id);
                }
            }
        }
        set
    }

    /// Before executing a DML statement under `PRAGMA recursive_triggers = ON`:
    /// 1) For `REPLACE` / `INSERT OR REPLACE` on a table with `DELETE` triggers,
    ///    deletes conflicting rows first so `DELETE` triggers fire.
    /// 2) For `INSERT` / `DELETE` on a table with self-recursive triggers, captures
    ///    the pre-statement snapshot inside an atomic guard transaction.
    fn pre_dml_recursive(&self, sql: &[u8]) -> Result<Option<RecursiveDml>, Failure> {
        if !self.recursive_triggers_on() {
            return Ok(None);
        }
        if !starts_with_keyword(sql, b"insert")
            && !starts_with_keyword(sql, b"replace")
            && !starts_with_keyword(sql, b"delete")
        {
            return Ok(None);
        }
        let Some(conn) = self.engine() else {
            return Ok(None);
        };
        use turso_core::ast::{Cmd, InsertBody, OneSelect, ResolveType, Stmt, TriggerCmd, TriggerEvent};
        let Some(Ok(Cmd::Stmt(stmt))) = turso_parser::parser::Parser::new(sql).next() else {
            return Ok(None);
        };
        match stmt {
            Stmt::Insert {
                or_conflict,
                tbl_name,
                columns,
                body,
                ..
            } => {
                let table = tbl_name.name.as_str().to_string();
                let Some(obj) = dialect::find(&conn, tbl_name.namespace.as_ref().map(|n| n.as_str()), &table) else {
                    return Ok(None);
                };
                let Some(btree) = obj.table.as_ref().and_then(|t| t.btree()) else {
                    return Ok(None);
                };
                let triggers: Vec<Arc<tc::schema::Trigger>> = conn.with_schema(obj.id, |s| {
                    s.get_triggers_for_table(tc::NamespaceId::ROOT, &table)
                        .cloned()
                        .collect()
                });
                let has_del_trigger = triggers
                    .iter()
                    .any(|t| matches!(t.event, TriggerEvent::Delete));
                let is_replace = matches!(or_conflict, Some(ResolveType::Replace));
                let has_self_insert = triggers.iter().any(|t| {
                    matches!(t.event, TriggerEvent::Insert)
                        && t.commands.iter().any(|c| match c {
                            TriggerCmd::Insert { tbl_name: tn, .. } => {
                                tn.as_str().eq_ignore_ascii_case(&table)
                            }
                            _ => false,
                        })
                });
                if !(is_replace && has_del_trigger) && !has_self_insert {
                    return Ok(None);
                }
                let auto_guard = self.begin_unique_guard();
                if is_replace && has_del_trigger {
                    let all_cols: Vec<String> = btree
                        .columns()
                        .iter()
                        .filter_map(|c| c.name.clone())
                        .collect();
                    let target_cols: Vec<String> = if columns.is_empty() {
                        all_cols.clone()
                    } else {
                        columns.iter().map(|c| c.as_str().to_string()).collect()
                    };
                    let mut key_sets = self.rules.unique_keys(None, &table);
                    if let Some(rowid_col) = btree
                        .columns()
                        .iter()
                        .find(|c| c.is_rowid_alias())
                        .and_then(|c| c.name.as_deref())
                    {
                        if !key_sets
                            .iter()
                            .any(|k| k.len() == 1 && k[0].eq_ignore_ascii_case(rowid_col))
                        {
                            key_sets.push(vec![rowid_col.to_string()]);
                        }
                    }
                    if let InsertBody::Select(sel, _) = &body {
                        let query_sql = sel.to_string();
                        let mut incoming = Vec::new();
                        if let Ok(mut s) = conn.prepare_internal(&query_sql) {
                            while matches!(step_blocking(&mut s), Ok(true)) {
                                if let Some(row) = s.row() {
                                    incoming.push(
                                        (0..row.len())
                                            .map(|i| row.get_value(i).clone())
                                            .collect::<Vec<_>>(),
                                    );
                                }
                            }
                        }
                        for row_vals in incoming {
                            for key_cols in &key_sets {
                                let mut preds = Vec::new();
                                let mut ok = true;
                                for kc in key_cols {
                                    let Some(pos) = target_cols
                                        .iter()
                                        .position(|tc| tc.eq_ignore_ascii_case(kc))
                                    else {
                                        ok = false;
                                        break;
                                    };
                                    let Some(v) = row_vals.get(pos) else {
                                        ok = false;
                                        break;
                                    };
                                    if matches!(v, tc::Value::Null) {
                                        ok = false;
                                        break;
                                    }
                                    preds.push(format!("{} = {}", compat::quoted(kc), sql_literal(v)));
                                }
                                if ok && !preds.is_empty() {
                                    let del_sql = format!(
                                        "DELETE FROM {} WHERE {}",
                                        compat::quoted(&table),
                                        preds.join(" AND ")
                                    );
                                    if let Ok(mut ds) = conn.prepare(&del_sql) {
                                        while let Err(e) = step_blocking(&mut ds) {
                                            if let Some(auto) = auto_guard {
                                                self.finish_unique_guard(auto, false);
                                            }
                                            return Err(self.error_in(e, del_sql.as_bytes()));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if !has_self_insert {
                    return Ok(Some(RecursiveDml {
                        auto_guard,
                        kind: RecursiveDmlKind::ReplaceOnly,
                    }));
                }
                let col_names: Vec<String> = btree
                    .columns()
                    .iter()
                    .filter_map(|c| c.name.clone())
                    .collect();
                let prev_rowids = self.fetch_matching_rowids(&table, None);
                let direct_count = match &body {
                    InsertBody::Select(sel, _) => match &sel.body.select {
                        OneSelect::Values(rows) => rows.len(),
                        OneSelect::Select { .. } => 1,
                    },
                    InsertBody::DefaultValues => 1,
                };
                Ok(Some(RecursiveDml {
                    auto_guard,
                    kind: RecursiveDmlKind::Insert {
                        table,
                        col_names,
                        prev_rowids,
                        direct_count,
                    },
                }))
            }
            Stmt::Delete {
                tbl_name,
                where_clause,
                ..
            } => {
                let table = tbl_name.name.as_str().to_string();
                let Some(obj) = dialect::find(&conn, tbl_name.namespace.as_ref().map(|n| n.as_str()), &table) else {
                    return Ok(None);
                };
                let Some(btree) = obj.table.as_ref().and_then(|t| t.btree()) else {
                    return Ok(None);
                };
                let has_self_delete = conn.with_schema(obj.id, |s| {
                    s.get_triggers_for_table(tc::NamespaceId::ROOT, &table)
                        .any(|t| {
                            matches!(t.event, TriggerEvent::Delete)
                                && t.commands.iter().any(|c| match c {
                                    TriggerCmd::Delete { tbl_name: tn, .. } => {
                                        tn.as_str().eq_ignore_ascii_case(&table)
                                    }
                                    _ => false,
                                })
                        })
                });
                if !has_self_delete {
                    return Ok(None);
                }
                let auto_guard = self.begin_unique_guard();
                let col_names: Vec<String> = btree
                    .columns()
                    .iter()
                    .filter_map(|c| c.name.clone())
                    .collect();
                let before_rows = self.fetch_table_rows(&table, &col_names);
                let where_s = where_clause.as_ref().map(std::string::ToString::to_string);
                let direct_ids = self.fetch_matching_rowids(&table, where_s.as_deref());
                Ok(Some(RecursiveDml {
                    auto_guard,
                    kind: RecursiveDmlKind::Delete {
                        table,
                        col_names,
                        before_rows,
                        direct_ids,
                    },
                }))
            }
            _ => Ok(None),
        }
    }

    /// Drives remaining recursive trigger waves after the initial DML ran in Turso
    /// (depth 0 + Turso's depth 1), enforcing SQLite's 1000-level recursion limit.
    fn post_dml_recursive(&self, rec: RecursiveDml, ok: bool) -> Result<(), Failure> {
        const MAX_TRIGGER_DEPTH: usize = 1000;
        let finish = |success: bool| {
            if let Some(auto) = rec.auto_guard {
                self.finish_unique_guard(auto, success);
            }
        };
        if !ok {
            finish(false);
            return Ok(());
        }
        let Some(conn) = self.engine() else {
            finish(true);
            return Ok(());
        };
        use std::collections::VecDeque;
        use turso_core::ast::{TriggerCmd, TriggerEvent};
        let eval_when = |when: &Option<tc::ast::Expr>,
                         qual: &str,
                         rowid: i64,
                         pairs: &[(String, tc::Value)]|
         -> bool {
            let Some(expr) = when else { return true };
            let mut expr = expr.clone();
            substitute_trigger_expr(&mut expr, qual, rowid, pairs);
            let q = format!("SELECT ({expr})");
            let Ok(mut s) = conn.prepare_internal(&q) else {
                return false;
            };
            if matches!(step_blocking(&mut s), Ok(true)) {
                if let Some(v) = s.row().map(|r| r.get_value(0)) {
                    return match v {
                        tc::Value::Null => false,
                        tc::Value::Numeric(Numeric::Integer(i)) => *i != 0,
                        tc::Value::Numeric(Numeric::Float(f)) => f64::from(*f) != 0.0,
                        tc::Value::Text(t) => t.as_str().parse::<f64>().unwrap_or(0.0) != 0.0,
                        tc::Value::Blob(_) => false,
                    };
                }
            }
            false
        };
        let result: Result<(), Failure> = match rec.kind {
            RecursiveDmlKind::ReplaceOnly => Ok(()),
            RecursiveDmlKind::Insert {
                table,
                col_names,
                prev_rowids,
                direct_count,
            } => {
                let triggers: Vec<Arc<tc::schema::Trigger>> = conn.with_schema(0, |s| {
                    s.get_triggers_for_table(tc::NamespaceId::ROOT, &table)
                        .filter(|t| matches!(t.event, TriggerEvent::Insert))
                        .cloned()
                        .collect()
                });
                let after = self.fetch_table_rows(&table, &col_names);
                let mut added: Vec<(i64, Vec<tc::Value>)> = after
                    .into_iter()
                    .filter(|(id, _)| !prev_rowids.contains(id))
                    .collect();
                added.sort_by_key(|(id, _)| *id);
                let mut queue: VecDeque<(i64, Vec<tc::Value>, usize)> = added
                    .into_iter()
                    .skip(direct_count)
                    .map(|(id, vals)| (id, vals, 1))
                    .collect();
                let mut err = None;
                while let Some((rowid, vals, depth)) = queue.pop_front() {
                    if depth >= MAX_TRIGGER_DEPTH {
                        err = Some((
                            SQLITE_ERROR,
                            Some(b"too many levels of trigger recursion".to_vec()),
                        ));
                        break;
                    }
                    let pairs: Vec<(String, tc::Value)> = col_names
                        .iter()
                        .cloned()
                        .zip(vals.into_iter())
                        .collect();
                    for trig in &triggers {
                        if !eval_when(&trig.when_clause, "new", rowid, &pairs) {
                            continue;
                        }
                        for cmd in &trig.commands {
                            let mut cmd = cmd.clone();
                            substitute_trigger_cmd(&mut cmd, "new", rowid, &pairs);
                            let cmd_sql = cmd.to_string();
                            let before_ids = self.fetch_matching_rowids(&table, None);
                            let run_res = conn.prepare(&cmd_sql).and_then(|mut s| {
                                while step_blocking(&mut s)? {}
                                Ok(())
                            });
                            if let Err(e) = run_res {
                                err = Some(self.error_in(e, cmd_sql.as_bytes()));
                                break;
                            }
                            if matches!(cmd, TriggerCmd::Insert { ref tbl_name, .. } if tbl_name.as_str().eq_ignore_ascii_case(&table)) {
                                let after_rows = self.fetch_table_rows(&table, &col_names);
                                let mut newly: Vec<(i64, Vec<tc::Value>)> = after_rows
                                    .into_iter()
                                    .filter(|(id, _)| !before_ids.contains(id))
                                    .collect();
                                newly.sort_by_key(|(id, _)| *id);
                                for (nid, nvals) in newly.into_iter().skip(1) {
                                    queue.push_back((nid, nvals, depth + 2));
                                }
                            }
                        }
                        if err.is_some() {
                            break;
                        }
                    }
                    if err.is_some() {
                        break;
                    }
                }
                err.map_or(Ok(()), Err)
            }
            RecursiveDmlKind::Delete {
                table,
                col_names,
                before_rows,
                direct_ids,
            } => {
                let triggers: Vec<Arc<tc::schema::Trigger>> = conn.with_schema(0, |s| {
                    s.get_triggers_for_table(tc::NamespaceId::ROOT, &table)
                        .filter(|t| matches!(t.event, TriggerEvent::Delete))
                        .cloned()
                        .collect()
                });
                let after_ids = self.fetch_matching_rowids(&table, None);
                let mut queue: VecDeque<(i64, Vec<tc::Value>, usize)> = before_rows
                    .into_iter()
                    .filter(|(id, _)| !after_ids.contains(id) && !direct_ids.contains(id))
                    .map(|(id, vals)| (id, vals, 1))
                    .collect();
                let mut err = None;
                while let Some((rowid, vals, depth)) = queue.pop_front() {
                    if depth >= MAX_TRIGGER_DEPTH {
                        err = Some((
                            SQLITE_ERROR,
                            Some(b"too many levels of trigger recursion".to_vec()),
                        ));
                        break;
                    }
                    let pairs: Vec<(String, tc::Value)> = col_names
                        .iter()
                        .cloned()
                        .zip(vals.into_iter())
                        .collect();
                    for trig in &triggers {
                        if !eval_when(&trig.when_clause, "old", rowid, &pairs) {
                            continue;
                        }
                        for cmd in &trig.commands {
                            let mut cmd = cmd.clone();
                            substitute_trigger_cmd(&mut cmd, "old", rowid, &pairs);
                            let cmd_sql = cmd.to_string();
                            let before_sub = self.fetch_table_rows(&table, &col_names);
                            let sub_direct = match &cmd {
                                TriggerCmd::Delete {
                                    tbl_name,
                                    where_clause,
                                } if tbl_name.as_str().eq_ignore_ascii_case(&table) => {
                                    let ws = where_clause
                                        .as_ref()
                                        .map(std::string::ToString::to_string);
                                    Some(self.fetch_matching_rowids(&table, ws.as_deref()))
                                }
                                _ => None,
                            };
                            let run_res = conn.prepare(&cmd_sql).and_then(|mut s| {
                                while step_blocking(&mut s)? {}
                                Ok(())
                            });
                            if let Err(e) = run_res {
                                err = Some(self.error_in(e, cmd_sql.as_bytes()));
                                break;
                            }
                            if let Some(sub_direct) = sub_direct {
                                let after_sub = self.fetch_matching_rowids(&table, None);
                                for (did, dvals) in before_sub {
                                    if !after_sub.contains(&did) && !sub_direct.contains(&did) {
                                        queue.push_back((did, dvals, depth + 2));
                                    }
                                }
                            }
                        }
                        if err.is_some() {
                            break;
                        }
                    }
                    if err.is_some() {
                        break;
                    }
                }
                err.map_or(Ok(()), Err)
            }
        };
        finish(result.is_ok());
        result
    }

    fn begin_unique_guard(&self) -> Option<bool> {
        let auto = self.get_autocommit();
        let sql = if auto {
            "BEGIN"
        } else {
            "SAVEPOINT __ferric_unique"
        };
        self.transaction(sql).ok().map(|()| auto)
    }

    fn finish_unique_guard(&self, auto: bool, ok: bool) {
        if auto {
            let _ = self.transaction(if ok { "COMMIT" } else { "ROLLBACK" });
        } else if ok {
            let _ = self.transaction("RELEASE __ferric_unique");
        } else {
            let _ = self.transaction("ROLLBACK TO __ferric_unique");
            let _ = self.transaction("RELEASE __ferric_unique");
        }
    }

    fn writes_readonly_attached(&self, sql: &[u8]) -> bool {
        let ro = self.readonly_attached.borrow();
        if ro.is_empty() {
            return false;
        }
        use turso_core::ast::{Cmd, Stmt};
        let Some(Ok(Cmd::Stmt(stmt))) = turso_parser::parser::Parser::new(sql).next() else {
            return false;
        };
        let target = match &stmt {
            Stmt::Insert { tbl_name, .. }
            | Stmt::Delete { tbl_name, .. }
            | Stmt::CreateTable { tbl_name, .. }
            | Stmt::DropTable { tbl_name, .. } => Some(tbl_name),
            Stmt::Update(u) => Some(&u.tbl_name),
            Stmt::CreateIndex { idx_name, .. } | Stmt::DropIndex { idx_name, .. } => {
                Some(idx_name)
            }
            Stmt::CreateView { view_name, .. } | Stmt::DropView { view_name, .. } => {
                Some(view_name)
            }
            Stmt::CreateTrigger { trigger_name, .. } | Stmt::DropTrigger { trigger_name, .. } => {
                Some(trigger_name)
            }
            Stmt::AlterTable(alter) => Some(&alter.name),
            _ => None,
        };
        let Some(q) = target else {
            return false;
        };
        if let Some(ns) = &q.namespace {
            let ns = unquote(ns.as_str()).to_ascii_lowercase();
            return ro.contains(&ns);
        }
        if let Some(conn) = self.engine() {
            if let Some(found) = dialect::find(&conn, None, &unquote(q.name.as_str())) {
                return ro.contains(&found.database.to_ascii_lowercase());
            }
        }
        false
    }

    fn note_attach_or_detach(&self, sql: &[u8]) {
        use turso_core::ast::{Cmd, Stmt};
        if !starts_with_keyword(sql, b"attach") && !starts_with_keyword(sql, b"detach") {
            return;
        }
        let Some(Ok(Cmd::Stmt(stmt))) = turso_parser::parser::Parser::new(sql).next() else {
            return;
        };
        match stmt {
            Stmt::Attach { expr, db_name, .. } => {
                let Some(path) = name_argument(&expr) else {
                    return;
                };
                let Some(alias) = name_argument(&db_name) else {
                    return;
                };
                let ro = resolve_target(&path, SQLITE_OPEN_URI).is_ok_and(|t| t.readonly);
                if ro {
                    let mut set = self.readonly_attached.borrow_mut();
                    set.insert(alias.to_ascii_lowercase());
                    if let Some(plain) = self.rules.attached_as(&alias) {
                        set.insert(plain.to_ascii_lowercase());
                    }
                }
            }
            Stmt::Detach { name } => {
                if let Some(alias) = name_argument(&name) {
                    let mut set = self.readonly_attached.borrow_mut();
                    set.remove(&alias.to_ascii_lowercase());
                    if let Some(plain) = self.rules.attached_as(&alias) {
                        set.remove(&plain.to_ascii_lowercase());
                    }
                }
            }
            _ => {}
        }
    }

    /// Opens the file an `ATTACH` names, before the engine does. The engine
    /// attaches the database this process has open for a file. By itself it
    /// would open the file for this process alone and put it into WAL mode:
    /// nobody else could open it any more.
    fn open_attached(&self, file: &Path, readonly: bool) {
        let key = file_key(&file.to_string_lossy());
        let known = |c: &Rc<Connection>| c.file == key;
        if key.is_none() || self.file == key || self.attached.borrow().iter().any(known) {
            return;
        }
        // Why it can't be opened is what the engine says.
        let flags = if readonly {
            SQLITE_OPEN_READONLY
        } else {
            SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE
        };
        if let Ok(opened) = Self::open(file.as_os_str().as_encoded_bytes(), flags) {
            if opened.file == key {
                self.attached.borrow_mut().push(opened);
            }
        }
    }

    /// Notes which attached files `stmt` has written to, or may have.
    fn wrote_attached(&self, stmt: &tc::Statement) {
        let attached = self.attached.borrow();
        let Some(conn) = self.engine().filter(|_| !attached.is_empty()) else {
            return;
        };
        let all = conn.list_all_databases();
        for insn in &stmt.get_program().prepared().insns {
            let tc::Insn::Transaction { db, tx_mode, .. } = insn else {
                continue;
            };
            let is_write = matches!(
                tx_mode,
                tc::TransactionMode::Write | tc::TransactionMode::Concurrent
            );
            let Some((_, _, file)) = all.iter().find(|a| is_write && a.0 == *db) else {
                continue;
            };
            let key = file_key(file);
            let same = |c: &&Rc<Connection>| key.is_some() && c.file == key;
            if let Some(written) = attached.iter().find(same) {
                written.unsettled.set(true);
            }
        }
    }

    /// Closes the files that are not attached (any more).
    fn close_detached(&self) {
        if self.attached.borrow().is_empty() {
            return;
        }
        let there = self.engine().map(|c| c.list_all_databases());
        let there: Vec<PathBuf> = there
            .iter()
            .flatten()
            .filter_map(|(_, _, file)| file_key(file))
            .collect();
        let (kept, gone): (Vec<_>, Vec<_>) = self
            .attached
            .take()
            .into_iter()
            .partition(|c| c.file.as_ref().is_some_and(|f| there.contains(f)));
        self.attached.replace(kept);
        drop(gone);
    }

    /// Enforces `mode=ro` attached writes, unlinked-file writes, `BEGIN EXCLUSIVE`,
    /// and rollback-mode reader-blocks-writer locks before stepping a statement.
    fn check_access(
        &self,
        sql: &[u8],
        is_readonly_stmt: bool,
    ) -> Result<(), (i32, Option<Vec<u8>>)> {
        let end_tx = is_end_tx(sql);
        self.within.set(!self.get_autocommit());
        if self.met_corrupt.get() && (end_tx || !self.within.get()) {
            self.met_corrupt.set(false);
            if self.within.get() && !starts_with_keyword(sql, b"rollback") {
                let _ = self.transaction("ROLLBACK");
                return Err((SQLITE_CORRUPT, None));
            }
        }
        if self.met_corrupt.get() && !is_readonly_stmt && !is_begin_tx(sql) {
            return Err((SQLITE_CORRUPT, None));
        }
        let begin_excl = is_begin_exclusive(sql);
        let begin_imm = is_begin_immediate(sql);
        if !is_readonly_stmt && !end_tx && self.writes_readonly_attached(sql) {
            return Err((SQLITE_READONLY, None));
        }
        if self.kind != DbKind::File {
            return Ok(());
        }
        if !is_readonly_stmt && !end_tx && !is_begin_tx(sql) && self.file_removed() {
            return Err((SQLITE_READONLY, None));
        }
        if begin_excl {
            return self.acquire_exclusive();
        }
        if !end_tx && !is_begin_tx(sql) {
            self.check_not_exclusive()?;
        } else if begin_imm {
            self.check_not_exclusive()?;
        }
        let wants_write = (!is_readonly_stmt && !end_tx) || begin_imm;
        if wants_write && self.journal.get() != JOURNAL_WAL && self.other_rollback_reader() {
            self.retry_busy(|| !self.other_rollback_reader())?;
        }
        Ok(())
    }

    /// Moves what is committed from the engine's log into the database file,
    /// where `SQLite` has it unless the database is in WAL mode: a copy of
    /// the file has every committed row, and one that is emptied while it
    /// is open stays empty. A reader in the way leaves the rest to the next
    /// commit; the log keeps it.
    fn settle(&self) {
        if let Some(name) = &self.shared {
            if self.engine().is_none_or(|c| c.get_auto_commit()) {
                clear_shared_exclusive(name, std::ptr::from_ref(self) as usize);
            }
        }
        let Some(conn) = self.engine() else {
            self.release_locks();
            return;
        };
        if !conn.get_auto_commit() {
            return;
        }
        self.within.set(false);
        self.release_locks();
        self.keep_reading(&conn);
        let wrote = self.unsettled.replace(false);
        if wrote {
            if !self.settle_attached(&conn) {
                self.unsettled.set(true);
            }
            for file in self.attached.borrow().iter() {
                if !file.is_read() {
                    file.settle();
                } else {
                    file.state.leave_log(true);
                }
            }
            if self.rules.attached.get() {
                for (id, file) in Self::attached_files(&conn) {
                    if let (Some(own), false) = (file.engine(), self.reads(&conn, id)) {
                        file.settle_log(&own);
                    }
                }
            }
        } else if !self.attached.borrow().is_empty() {
            for file in self.attached.borrow().iter() {
                if (file.unsettled.get() || file.state.log_is_left()) && !file.is_read() {
                    file.settle();
                }
            }
        }
        if self.kind != DbKind::File {
            return;
        }
        if wrote || (self.state.log_is_left() && !self.is_read()) {
            self.settle_log(&conn);
        }
        if !wrote {
            return;
        }
        if let Some(key) = self.file.as_deref() {
            let mut files = open_files();
            if let Some(o) = files.iter_mut().find(|o| o.path == key) {
                o.write_seq = o.write_seq.wrapping_add(1);
                let seq = o.write_seq;
                drop(files);
                self.seen_version.set((seq, self.state.change_counter()));
            }
        }
    }

    /// The same for the attached files, once there was a text that isn't UTF-8:
    /// the engine leaves their logs as they are, with such texts in its own
    /// form, also when it closes the files. `false`: a reader is in the way.
    fn settle_attached(&self, conn: &Arc<tc::Connection>) -> bool {
        if !crate::rawtext::in_use() {
            return true;
        }
        let mut done = true;
        let readonly = self.readonly_attached.borrow().clone();
        for (id, name, file) in conn.list_all_databases() {
            let log = sibling(Path::new(&file), "-wal");
            let left = || std::fs::metadata(&log).is_ok_and(|log| log.len() > 0);
            if id == 0
                || name == "temp"
                || file.is_empty()
                || readonly.contains(&name.to_ascii_lowercase())
                || !left()
            {
                continue;
            }
            // A connection that has it as its main database looks after it.
            let key = file_key(&file);
            if key.is_some_and(|key| open_files().iter().any(|o| o.path == key)) {
                continue;
            }
            let name = name.replace('"', "\"\"");
            let sql = format!("PRAGMA \"{name}\".wal_checkpoint(TRUNCATE)");
            if let Ok(mut stmt) = conn.prepare(sql) {
                while let Ok(true) = step_blocking(&mut stmt) {}
            }
            done &= !left();
        }
        done
    }

    /// Whether other queries are open than the `own` of the caller, or one is
    /// running that has called a function of the application.
    fn is_reading(&self, own: u32) -> bool {
        self.open.get() > own || self.rules.running.get()
    }

    /// The engine's connection when `stmt` is a query that has to join the
    /// transaction of others.
    fn joins(&self, stmt: &tc::Statement, own: u32) -> Option<Arc<tc::Connection>> {
        if !self.is_reading(own) {
            return None;
        }
        // A first step may find that the schema of an attached database is
        // another one, which ends the transaction.
        let query = stmt.get_program().is_readonly()
            && stmt.num_columns() > 0
            && (own > 0 || databases(stmt).all(|(db, _)| db == 0));
        self.engine()
            .filter(|conn| query && conn.get_auto_commit() && conn.get_pager().holds_read_lock())
    }

    /// The first step of `stmt`, `beside` other queries than `own` or not.
    fn first_step(
        &self,
        stmt: &mut tc::Statement,
        beside: bool,
        own: Option<&Rc<Reading>>,
    ) -> Result<bool, LimboError> {
        if !beside {
            return self.start(stmt);
        }
        if stmt.get_program().destroys_btree {
            // The engine doesn't count the queries that joined others.
            return Err(LimboError::TableLocked);
        }
        let Some(conn) = self.engine().filter(|conn| conn.get_auto_commit()) else {
            return self.start(stmt);
        };
        // A statement of an older schema ends the transaction before it is
        // compiled again. One that is known to be old is compiled first.
        let old = databases(stmt).any(|(db, cookie)| {
            db == 0 && conn.read_schema_version().is_ok_and(|now| now != cookie)
        });
        if old {
            conn.bump_prepare_context_generation();
        }
        let fits = stmt.get_program().is_compatible_with(&conn);
        let compiled = stmt.metrics().reprepares + u64::from(!fits);
        let res = self.start(stmt);
        if stmt.metrics().reprepares > compiled && self.kind == DbKind::File {
            self.rules.readings.lose(own);
        }
        if self.starts_anew(&conn, &res) {
            stmt.reset()?;
            return self.start(stmt);
        }
        res
    }

    /// Whether a write that ended with `res` is to run again: another process
    /// has written since the open queries began. `SQLite` lets it wait for
    /// their end; here they are what can't go on.
    fn starts_anew<T>(&self, conn: &Arc<tc::Connection>, res: &Result<T, LimboError>) -> bool {
        let stale = matches!(res, Err(LimboError::BusySnapshot));
        if !stale || self.journal.get() == JOURNAL_WAL || !conn.get_auto_commit() {
            return false;
        }
        end_reading(conn);
        self.rules.readings.lose(None);
        true
    }

    /// Keeps the read transaction open as long as a query is, after a
    /// statement that has ended it: a write, or a query without others.
    fn keep_reading(&self, conn: &Arc<tc::Connection>) {
        let pager = conn.get_pager();
        if pager.holds_read_lock() {
            if !conn.has_active_root_statement() {
                end_reading(conn);
            }
            return;
        }
        if !self.is_reading(0) {
            return;
        }
        let _preparing = dialect::preparing(conn);
        let moved = pager.wal_backfill_frame();
        let kept = keep_pages(conn);
        let state = pager.wal_pos();
        // It has a row also when there is no table: a statement without one
        // ends, and the transaction with it.
        if let Ok(mut stmt) = conn.prepare("SELECT EXISTS(SELECT 1 FROM sqlite_schema)") {
            let _ = step_blocking(&mut stmt);
            let _joined = Joined::to(conn.clone());
            drop(stmt);
        }
        let same = pager.wal_pos() == state && pager.wal_backfill_frame() == moved;
        if !kept || !same || !pager.holds_read_lock() {
            self.rules.readings.lose(None);
        }
    }

    /// Whether the log of a database in WAL mode is so long that the engine copies
    /// it into the file after a commit (`PRAGMA wal_autocheckpoint`).
    fn log_is_long(&self, conn: &tc::Connection) -> bool {
        let pager = conn.get_pager();
        let copied = pager.wal_backfill_frame().unwrap_or(0);
        let frames = pager.wal_max_frame().unwrap_or(0).saturating_sub(copied);
        let most = self.kept.borrow().get("wal_autocheckpoint").copied();
        let most = u64::try_from(most.unwrap_or(1000)).unwrap_or(0);
        most > 0 && frames > most
    }

    /// The part of [`Self::settle`] that is about the log.
    fn settle_log(&self, conn: &Arc<tc::Connection>) {
        let pager = conn.get_pager();
        if self.journal.get() == JOURNAL_WAL {
            if self.synchronous.get() == Some(0) && self.log_is_long(conn) {
                let _level = Unsynced::new(self, true);
                let _ = panics::caught(|| copy_log(conn));
            }
            self.state.leave_log(false);
            return;
        }
        if pager.wal_max_frame() == Some(0) {
            self.state.leave_log(false);
            return;
        }
        let _level = Unsynced::new(self, true);
        let _ = panics::caught(|| copy_log(conn));
        // Whoever ends the query that was in the way does it.
        let empty = !self.is_read() && empty_log(&pager, &self.state);
        self.state.leave_log(!empty);
    }

    /// Whether a connection of this thread reads the file of this one: it would
    /// have to forget its pages if the log began anew.
    fn is_read(&self) -> bool {
        live_files().iter().any(|c| {
            let Some(conn) = c.engine() else {
                return false;
            };
            let is_own = |c: &Connection| Arc::ptr_eq(&c.state, &self.state);
            (is_own(c) && c.reads(&conn, tc::MAIN_DB_ID))
                || (c.rules.attached.get()
                    && Self::attached_files(&conn)
                        .iter()
                        .any(|(id, file)| is_own(file) && c.reads(&conn, *id)))
        })
    }

    /// Has the engine read a database again when somebody else changed its file
    /// while it was open: another process committed, emptied it (as Laravel's
    /// `migrate:fresh` does) or replaced it. The engine compares the schema of a
    /// statement with that of the file whenever it runs one, and prepares it
    /// again then, but by the pages it knows, and it only forgets those when its
    /// own log moves. So this comes before each statement is prepared and before
    /// each run, where `SQLite` takes its lock and looks at the file.
    fn read_again(&self) -> Result<(), LimboError> {
        let Some(conn) = self.engine() else {
            return Ok(());
        };
        self.read_made(&conn)?;
        // Who has begun to read goes on with that ([`Self::outdated`]).
        if self.kind == DbKind::File && !self.reads(&conn, tc::MAIN_DB_ID) {
            let seen = Self::look(&conn, tc::MAIN_DB_ID, self, self.seen.get())?;
            self.seen.set(seen);
        }
        if !self.rules.attached.get() {
            return Ok(());
        }
        let files = Self::attached_files(&conn);
        self.seen_attached
            .borrow_mut()
            .retain(|(state, _)| files.iter().any(|(_, f)| Arc::ptr_eq(&f.state, state)));
        for (id, file) in files {
            if self.reads(&conn, id) {
                continue;
            }
            let state = &file.state;
            let known = {
                let mut all = self.seen_attached.borrow_mut();
                let at = all.iter().position(|(known, _)| Arc::ptr_eq(known, state));
                at.map_or(Seen::NOTHING, |at| all.swap_remove(at).1)
            };
            let seen = Self::look(&conn, id, &file, known)?;
            self.seen_attached.borrow_mut().push((Arc::clone(state), seen));
        }
        Ok(())
    }

    /// The attached databases whose files are open in this thread by themselves
    /// too, as whom [`Self::read_again`] can have them read.
    fn attached_files(conn: &Arc<tc::Connection>) -> Vec<(usize, Rc<Connection>)> {
        let open = live_files();
        let all = conn.list_all_databases();
        let files = all.into_iter().filter(|(id, ..)| *id != tc::MAIN_DB_ID);
        let found = files.filter_map(|(id, _, path)| {
            let is = |c: &&Rc<Connection>| c.file.as_deref() == Some(Path::new(&path));
            Some((id, Rc::clone(open.iter().find(is)?)))
        });
        found.collect()
    }

    /// Whether something of `conn`, the engine's connection of this one, is being
    /// read from its database `id`, or written to it.
    fn reads(&self, conn: &tc::Connection, id: usize) -> bool {
        let pager = conn.get_pager_from_database_index(&id);
        pager.is_ok_and(|p| p.holds_read_lock())
            || self.rules.running.get()
            || self
                .reading
                .borrow()
                .iter()
                .any(|all| all & database_bit(id) != 0)
    }

    /// Notes that something that was read is no more.
    fn stops_reading(&self, databases: u64) {
        let mut all = self.reading.borrow_mut();
        if let Some(at) = all.iter().position(|each| *each == databases) {
            all.swap_remove(at);
        }
    }

    /// Looks at the file of the database `id` of `conn`, whose pages are from
    /// when it had `seen` it, and says what it has seen now. `own` is the
    /// connection that has the file open by itself: the schema is read by it.
    fn look(
        conn: &Arc<tc::Connection>,
        id: usize,
        own: &Connection,
        seen: Seen,
    ) -> Result<Seen, LimboError> {
        let (pager, state) = (conn.get_pager_from_database_index(&id)?, &own.state);
        // Frames that are not in the file yet would go into the new one.
        let whole = pager.wal_max_frame() == pager.wal_backfill_frame();
        if whole && state.changed() && state.replaced()? {
            let path = own.file.as_deref();
            if id == tc::MAIN_DB_ID
                && (state.is_blank() || path.is_none_or(|p| !other_process_open(p)))
            {
                checkpoint_truncate(conn);
            }
        }
        let now = Seen {
            changes: state.changes(),
            whole,
        };
        if now.changes == seen.changes {
            return Ok(now);
        }
        pager.clear_page_cache(false);
        pager.set_schema_cookie(None);
        if let Some(main) = own.engine().filter(|c| !own.reads(c, tc::MAIN_DB_ID)) {
            let _preparing = dialect::preparing(&main);
            main.get_pager().clear_page_cache(false);
            main.get_pager().set_schema_cookie(None);
            main.maybe_reparse_schema()?;
        }
        Ok(now)
    }

    /// Whether somebody else has changed the file of the database `id` since
    /// this connection, which had `seen` it, began to read it or to write to it.
    /// `own` is the connection that has the file open by itself.
    fn changed_since(
        &self,
        conn: &tc::Connection,
        id: usize,
        own: &Connection,
        seen: Seen,
    ) -> bool {
        // The rest of the log may have been moved into the file since.
        seen.whole
            && self.reads(conn, id)
            && (own.state.changes() != seen.changes || own.state.changed())
    }

    /// Whether `stmt`, the text `sql`, would write to a file that somebody else
    /// changed since the transaction, or the query that is being read, began to
    /// read it, or would commit to it: what it writes would be put into the pages
    /// as they were. `SQLite` lets nobody commit meanwhile, and in WAL mode it
    /// refuses this write as well (`SQLITE_BUSY_SNAPSHOT`, at once: waiting
    /// doesn't help).
    fn outdated(&self, stmt: &tc::Statement, sql: &[u8]) -> bool {
        let program = stmt.get_program();
        let Some(conn) = self.engine() else {
            return false;
        };
        let commits = !conn.get_auto_commit()
            && [&b"commit"[..], b"end", b"release"]
                .iter()
                .any(|word| starts_with_keyword(sql, word));
        if program.is_readonly() && !commits {
            return false;
        }
        let writes = |id: usize| {
            if commits {
                let pager = conn.get_pager_from_database_index(&id);
                pager.is_ok_and(|p| p.holds_write_lock())
            } else {
                program.prepared().write_databases.get(id)
            }
        };
        if writes(tc::MAIN_DB_ID) && self.is_outdated(&conn) {
            return true;
        }
        self.rules.attached.get()
            && Self::attached_files(&conn).iter().any(|(id, file)| {
                let all = self.seen_attached.borrow();
                let seen = all.iter().find(|(s, _)| Arc::ptr_eq(s, &file.state));
                writes(*id)
                    && seen.is_some_and(|(_, seen)| self.changed_since(&conn, *id, file, *seen))
            })
    }

    /// [`Self::outdated`] for something that writes to the main database.
    fn is_outdated(&self, conn: &tc::Connection) -> bool {
        self.kind == DbKind::File && self.changed_since(conn, tc::MAIN_DB_ID, self, self.seen.get())
    }

    /// Notes that `stmt` has run, for [`Self::settle`].
    fn ran(&self, stmt: &tc::Statement) {
        if !stmt.get_program().is_readonly() {
            self.unsettled.set(true);
            self.wrote_attached(stmt);
        }
    }

    /// Prepares `sql` on the engine connection, past the authorizer (the
    /// statement standing for a `journal_mode` pragma).
    fn prepare_internal(&self, sql: &str) -> Result<tc::Statement, i32> {
        let Some(conn) = self.engine() else {
            return Err(SQLITE_MISUSE);
        };
        let _busy = BusyGuard::new(&self.busy);
        let _preparing = dialect::preparing(&conn);
        panics::call(|| conn.prepare(sql)).map_err(|e| self.fail(e))
    }

    /// The engine connection (`None` once closed).
    fn engine(&self) -> Option<Arc<tc::Connection>> {
        self.conn.borrow().clone()
    }

    /// Runs `f`, which has the engine do something for this connection. A
    /// panic in it ([`panics`]) becomes the connection's error, and leaves no
    /// transaction that `f` began.
    fn caught<R>(&self, f: impl FnOnce() -> R) -> Result<R, i32> {
        let alone = self.get_autocommit();
        panics::caught(f).map_err(|fault| {
            if alone && !self.get_autocommit() {
                let _ = panics::caught(|| self.transaction("ROLLBACK"));
            }
            self.fail(fault)
        })
    }

    /// Records the last error (`sqlite3Error` / `sqlite3ErrorWithMsg`).
    fn set_error(&self, code: i32, message: Option<Vec<u8>>) {
        *self.last.borrow_mut() = LastError { code, message };
    }

    /// Records an engine error and returns its result code.
    fn fail(&self, err: LimboError) -> i32 {
        let (code, message) = self.error_state(err);
        self.set_error(code, message);
        code
    }

    /// [`Self::fail`] for the statement at the start of `sql`: the error in
    /// `SQLite`'s words ([`messages`]).
    fn fail_in(&self, err: LimboError, sql: &[u8]) -> i32 {
        let (code, message) = self.error_in(err, sql);
        self.set_error(code, message);
        code
    }

    fn error_in(&self, err: LimboError, sql: &[u8]) -> (i32, Option<Vec<u8>>) {
        let damage = matches!(&err, LimboError::Corrupt(m) if panics::is_damage(m));
        let (mut code, message) = self.error_state(err);
        if damage && self.within.get() {
            self.met_corrupt.set(true);
            if self.get_autocommit() {
                // The engine gave the transaction up. SQLite leaves it open:
                // what the application writes next must not be committed by
                // itself.
                let _ = self.transaction("BEGIN");
            }
        }
        let Some(message) = message else {
            return (code, None);
        };
        let Ok(mut text) = String::from_utf8(message) else {
            return (code, None);
        };
        if text.starts_with("foreign key mismatch - ") {
            // The engine has it for a broken constraint.
            code = SQLITE_ERROR;
        }
        let sql = String::from_utf8_lossy(sql);
        if let Some(own) = messages::of_sqlite(&text, &sql, self.engine().as_ref()) {
            text = own;
        }
        if self.rules.has_plain_names() {
            text = self.rules.given_names(&text);
        }
        (code, Some(text.into_bytes()))
    }

    /// [`error_state`] on this connection: a lock conflict on a shared
    /// in-memory database is `SQLITE_LOCKED`, as in `SQLite`'s shared cache.
    fn error_state(&self, err: LimboError) -> (i32, Option<Vec<u8>>) {
        let (code, mut message) = error_state(err);
        // The engine finds no function where one with this name takes
        // another number of arguments.
        if let Some(name) = message
            .as_deref()
            .and_then(|m| m.strip_prefix(b"no such function: "))
            .map(text_of)
            .filter(|name| {
                self.rules
                    .functions
                    .borrow()
                    .contains_key(&name.to_ascii_lowercase())
            })
        {
            message = Some(format!("wrong number of arguments to function {name}()").into_bytes());
        }
        if let Some(name) = &self.shared {
            if code & 0xff == SQLITE_BUSY {
                let msg = shared_exclusive_held_by_other(name, std::ptr::from_ref(self) as usize)
                    .then(|| b"database schema is locked: main".to_vec());
                return (SQLITE_LOCKED, msg);
            }
        }
        (code, message)
    }

    /// `sqlite3_close()` (fails with `SQLITE_BUSY` while statements or blobs
    /// are unfinalized). On success the handle becomes closed.
    pub fn close(&self) -> i32 {
        if self.conn.borrow().is_none() {
            return SQLITE_OK;
        }
        if self.busy.get() > 0 {
            return SQLITE_BUSY;
        }
        if self.live.get() > 0 {
            self.set_error(
                SQLITE_BUSY,
                Some(
                    b"unable to close due to unfinalized statements or unfinished backups".to_vec(),
                ),
            );
            return SQLITE_BUSY;
        }
        self.shut();
        SQLITE_OK
    }

    /// Closes the engine connection and removes a private database file.
    /// The last connection to a file database checkpoints it whole first and
    /// leaves it as `SQLite` does ([`finish_file`]).
    fn shut(&self) {
        self.release_locks();
        let _level = Unsynced::new(self, true);
        *self.lock_fd.borrow_mut() = None;
        if let Some(name) = &self.shared {
            clear_shared_exclusive(name, std::ptr::from_ref(self) as usize);
        }
        if let Some(conn) = self.conn.borrow_mut().take() {
            let alive = engine_tls_alive();
            if alive && self.unsettled.get() {
                self.settle_attached(&conn);
            }
            let mut files = self.file.as_ref().map(|_| open_files());
            let last = match (&self.file, files.as_mut()) {
                (Some(key), Some(f)) => f.iter().position(|o| &o.path == key).and_then(|i| {
                    f[i].conns = f[i].conns.saturating_sub(1);
                    (f[i].conns == 0).then(|| f.swap_remove(i))
                }),
                _ => None,
            };
            let mut roots = Vec::new();
            let mut exchange = None;
            // No other process opens the file until this one has tidied up.
            let mut gate = Ok(None);
            if alive {
                if last.as_ref().is_some_and(|o| o.state.touched()) {
                    if let Ok(mut stmt) = conn.prepare_internal(
                        "SELECT rootpage FROM sqlite_schema WHERE rootpage > 0",
                    ) {
                        while matches!(step_blocking(&mut stmt), Ok(true)) {
                            if let Some(p) = stmt
                                .row()
                                .and_then(|r| r.get_value(0).as_int())
                                .and_then(|n| u32::try_from(n).ok())
                            {
                                roots.push(p);
                            }
                        }
                    }
                    checkpoint_truncate(&conn);
                    if let (Some(key), Some(o)) = (&self.file, &last) {
                        exchange = resized(&conn, key, &o.state);
                    }
                }
                if let Some(o) = &last {
                    if let Some(tshm) = o.tshm.as_deref().filter(|_| MULTIPROCESS_WAL) {
                        gate = Gate::enter(tshm, o.state.touched().then_some(o.path.as_path()));
                    }
                }
                let _ = panics::caught(|| {
                    let _ = conn.close();
                    drop(conn);
                });
            } else {
                std::mem::forget(conn);
            }
            if let (Some(key), Some(o)) = (&self.file, &last) {
                if alive && gate.is_ok() {
                    finish_file(key, o.wal, &o.state, o.tshm.as_deref(), &roots, exchange);
                }
            }
            drop(gate);
            drop(files);
        }
        if let Some(p) = &self.temp_path {
            if let Some(tshm) = disk::tshm_path(p) {
                let _ = std::fs::remove_file(tshm);
            }
            let _ = std::fs::remove_file(p);
            let _ = std::fs::remove_file(sibling(p, "-wal"));
        }
        drop(self.attached.take());
    }

    /// `sqlite3_errcode()` (or `sqlite3_errcode(NULL)` once closed).
    pub fn errcode(&self) -> i32 {
        if self.conn.borrow().is_none() {
            return errcode_null();
        }
        let code = self.last.borrow().code;
        if self.extended.get() {
            code
        } else {
            code & 0xff
        }
    }

    /// `sqlite3_extended_errcode()`.
    pub fn extended_errcode(&self) -> i32 {
        if self.conn.borrow().is_none() {
            return errcode_null();
        }
        self.last.borrow().code
    }

    /// `sqlite3_errmsg()`.
    pub fn errmsg(&self) -> Vec<u8> {
        if self.conn.borrow().is_none() {
            return errmsg_null();
        }
        let last = self.last.borrow();
        match &last.message {
            Some(m) if last.code != SQLITE_OK => m.clone(),
            _ => errstr(last.code),
        }
    }

    /// `sqlite3_exec(db, sql, NULL, NULL, &errmsg)`; on failure returns the
    /// result code and the error text (`None` when there was none).
    pub fn exec(&self, sql: &[u8]) -> Result<(), (i32, Option<Vec<u8>>)> {
        self.caught(|| self.run_all(sql))
            .unwrap_or_else(|rc| Err((rc, Some(self.errmsg()))))
    }

    #[allow(clippy::too_many_lines)]
    fn run_all(&self, sql: &[u8]) -> Result<(), (i32, Option<Vec<u8>>)> {
        if self.conn.borrow().is_none() {
            return Err((SQLITE_MISUSE, None));
        }
        let _busy = BusyGuard::new(&self.busy);
        let _preparing = self.engine().as_ref().map(dialect::preparing);
        self.set_error(SQLITE_OK, None);
        let mut rest: &[u8] = until_nul(sql);
        while !rest.is_empty() {
            rest = &rest[compat::empty_statements(rest)..];
            let (mut stmt, used) = match self.prepare_engine(rest) {
                Ok(v) => v,
                Err(rc) => return Err((rc, Some(self.errmsg()))),
            };
            let opens = self.rules.names_file.get().is_some();
            let asked_in = self.asked_in.take();
            let pragma = stmt
                .as_ref()
                .filter(|_| self.as_written.get())
                .and_then(|_| journal_pragma(&rest[..used]));
            let text = &rest[..used];
            let exclusive = stmt.is_some() && is_begin_exclusive(text);
            let change = stmt
                .as_ref()
                .filter(|_| self.as_written.get())
                .and_then(|_| self.schema_change(text));
            if let Some(given) = stmt.as_ref().filter(|_| opens) {
                match self.with_full_name(given, asked_in.as_deref()) {
                    Ok(None) => {}
                    Ok(full) => stmt = full,
                    Err((rc, msg)) => {
                        self.set_error(rc, Some(msg.clone()));
                        return Err((rc, Some(msg)));
                    }
                }
            }
            if stmt.as_ref().is_some_and(|stmt| self.outdated(stmt, text)) {
                self.set_error(SQLITE_BUSY, None);
                return Err((SQLITE_BUSY, Some(self.errmsg())));
            }
            if let Err((rc, msg)) = self.prepare_vacuum(text) {
                self.set_error(rc, msg);
                return Err((rc, Some(self.errmsg())));
            }
            if stmt.is_some() && opens_temp(&rest[..used]) {
                self.temp_open.set(true);
            }
            rest = &rest[used..];
            let Some(mut stmt) = stmt else {
                continue;
            };
            if let Some(p) = pragma {
                drop(stmt);
                if let Err((rc, msg)) = self.journal_mode(&p) {
                    self.set_error(rc, Some(msg.clone()));
                    return Err((rc, Some(msg)));
                }
                while rest.first().is_some_and(u8::is_ascii_whitespace) {
                    rest = &rest[1..];
                }
                continue;
            }
            let _level = Unsynced::new(self, writes(&stmt, is_end_tx(text)));
            let begun = match self.begin_change(change.as_ref()) {
                Ok(begun) => begun,
                Err((rc, msg)) => {
                    self.set_error(rc, Some(msg.clone()));
                    return Err((rc, Some(msg)));
                }
            };
            let rec_dml = match self.pre_dml_recursive(text) {
                Ok(r) => r,
                Err((rc, msg)) => {
                    drop(stmt);
                    if let (Some(change), Some(begun)) = (&change, begun) {
                        let _ = self.end_change(change, &begun, Err((rc, msg.clone())));
                    }
                    self.set_error(rc, msg);
                    return Err((rc, Some(self.errmsg())));
                }
            };
            let had_excl = self.holds_exclusive.get();
            if let Err((rc, msg)) = self.check_access(text, stmt.get_program().is_readonly()) {
                drop(stmt);
                if let Some(r) = rec_dml {
                    let _ = self.post_dml_recursive(r, false);
                }
                if let (Some(change), Some(begun)) = (&change, begun) {
                    let _ = self.end_change(change, &begun, Err((rc, msg.clone())));
                }
                self.close_detached();
                self.set_error(rc, msg);
                return Err((rc, Some(self.errmsg())));
            }
            self.rules.clear_distinct_seen();
            let beside = self.is_reading(0);
            let joined = self.joins(&stmt, 0).map(Joined::to);
            let outer = self.rules.running.replace(true);
            let mut done = match self.exec_vtab_drop(text) {
                Ok(true) => Ok(false),
                Err(e) => Err(e),
                Ok(false) => match self.exec_incremental_vacuum(text) {
                    Some(Ok(_)) => Ok(false),
                    Some(Err(e)) => Err(e),
                    None => match self.exec_instead_of(text) {
                        Ok(true) => Ok(false),
                        Ok(false) => {
                            let done = self.beside_queries(&mut stmt);
                            let done = done.map(|done| done.map(|_| false));
                            let done = done.unwrap_or_else(|| {
                                self.beside_rollback(text, || {
                                    let _open = self.rules.readings.runs(&stmt);
                                    let mut more = self.first_step(&mut stmt, beside, None)?;
                                    while more {
                                        more = step_blocking(&mut stmt)?;
                                    }
                                    Ok(false)
                                })
                            });
                            done.map_err(|e| self.error_in(e, text))
                        }
                        Err(e) => Err(e),
                    },
                },
            };
            drop(joined);
            self.rules.running.set(outer);
            if let Some(name) = collations::missed() {
                let _ = stmt.reset();
                done = Err(self.error_in(collations::unknown(&name), text));
            }
            self.ran(&stmt);
            if done.is_ok() {
                self.note_attach_or_detach(text);
                done = self.convert_made(&stmt, text).map(|()| false);
            } else if !had_excl && self.holds_exclusive.get() && self.get_autocommit() {
                self.release_locks();
            }
            drop(stmt);
            if opens || starts_with_keyword(text, b"detach") {
                self.close_detached();
            }
            if let Some(r) = rec_dml {
                if let Err(err) = self.post_dml_recursive(r, done.is_ok()) {
                    done = Err(err);
                }
            }
            if let (Some(change), Some(begun)) = (&change, begun) {
                done = self.end_change(change, &begun, done);
            }
            if done.is_ok() {
                self.cleanup_autoincrement_backing(text);
                self.sync_vtab_shadow(text);
                self.maybe_auto_vacuum(text);
            }
            if let Err((rc, message)) = done {
                // Some of its rows may be committed (`OR FAIL`).
                self.settle();
                self.set_error(rc, message);
                return Err((rc, Some(self.errmsg())));
            }
            if exclusive {
                if let Some(name) = &self.shared {
                    if !self.get_autocommit() {
                        set_shared_exclusive(name, std::ptr::from_ref(self) as usize);
                    }
                }
            }
            if self.kind == DbKind::File
                && !self.get_autocommit()
                && !is_begin_tx(text)
                && !is_end_tx(text)
                && !self.holds_tx_read.get()
            {
                self.holds_tx_read.set(true);
                self.add_rollback_reader();
            }
            self.settle();
            while rest.first().is_some_and(u8::is_ascii_whitespace) {
                rest = &rest[1..];
            }
        }
        self.set_error(SQLITE_OK, None);
        Ok(())
    }

    /// Compacts the main database to reclaim freelist pages, preserving
    /// `changes()` and `last_insert_rowid()`.
    fn compact_database(&self) -> Result<(), Failure> {
        let Some(conn) = self.engine() else {
            return Err((SQLITE_MISUSE, None));
        };
        let saved_changes = conn.changes();
        let res = if self.kind == DbKind::File {
            self.vacuum_multiprocess_main()
        } else {
            let mut stmt = conn
                .prepare_internal("VACUUM")
                .map_err(|e| self.error_in(e, b"VACUUM"))?;
            loop {
                match step_blocking(&mut stmt) {
                    Ok(true) => {}
                    Ok(false) => break Ok(()),
                    Err(e) => break Err(self.error_in(e, b"VACUUM")),
                }
            }
        };
        conn.set_changes(saved_changes);
        res
    }

    /// Executes `PRAGMA [main.]incremental_vacuum[(N)]`, returning `Some(Ok(n))`
    /// with the number of reclaimed pages (each yielding an empty 0-column row
    /// as C SQLite does), or `None` if `sql` is not `incremental_vacuum`.
    fn exec_incremental_vacuum(&self, sql: &[u8]) -> Option<Result<usize, Failure>> {
        if !starts_with_keyword(sql, b"pragma") {
            return None;
        }
        let toks = compat::tokens(sql);
        let body = match toks.last() {
            Some(t) if t.is(sql, ";") => &toks[..toks.len() - 1],
            _ => &toks[..],
        };
        if body.len() < 2 || !body[0].is(sql, "pragma") {
            return None;
        }
        let rest = match &body[1..] {
            [schema, dot, rest @ ..] if dot.is(sql, ".") => {
                if !schema.name(sql).eq_ignore_ascii_case("main") {
                    return None;
                }
                rest
            }
            other => other,
        };
        let (name, tail) = rest.split_first()?;
        if !name.name(sql).eq_ignore_ascii_case("incremental_vacuum") {
            return None;
        }
        let limit: Option<usize> = match tail {
            [] => None,
            [eq, v] if eq.is(sql, "=") => v.name(sql).parse::<i64>().ok().filter(|n| *n > 0).map(|n| n as usize),
            [open, v, close] if open.is(sql, "(") && close.is(sql, ")") => {
                v.name(sql).parse::<i64>().ok().filter(|n| *n > 0).map(|n| n as usize)
            }
            _ => None,
        };
        if self.auto_vacuum_mode.get() != 2 || !self.get_autocommit() {
            return Some(Ok(0));
        }
        let freelist = self
            .pragma_value("main", "freelist_count")
            .unwrap_or(0)
            .max(0) as usize;
        if freelist == 0 {
            return Some(Ok(0));
        }
        let count = limit.map_or(freelist, |n| freelist.min(n));
        if let Err(err) = self.compact_database() {
            return Some(Err(err));
        }
        Some(Ok(count))
    }

    /// Reclaims freelist pages automatically after a write in `auto_vacuum = FULL`.
    fn maybe_auto_vacuum(&self, sql: &[u8]) {
        if self.auto_vacuum_mode.get() != 1 || !self.get_autocommit() || self.is_readonly.get() {
            return;
        }
        if !starts_with_keyword(sql, b"delete")
            && !starts_with_keyword(sql, b"drop")
            && !starts_with_keyword(sql, b"update")
            && !starts_with_keyword(sql, b"replace")
            && !starts_with_keyword(sql, b"commit")
            && !starts_with_keyword(sql, b"end")
        {
            return;
        }
        if self.pragma_value("main", "freelist_count").unwrap_or(0) > 0 {
            let _ = self.compact_database();
        }
    }

    /// Prepares the first statement of `sql`, returning it (`None` when the
    /// text holds no statement) and the number of bytes it used.
    #[allow(clippy::too_many_lines)]
    fn prepare_engine(&self, sql: &[u8]) -> Result<(Option<tc::Statement>, usize), i32> {
        let Some(conn) = self.engine() else {
            return Err(SQLITE_MISUSE);
        };
        if let Some(code) = self.deferred_error.get() {
            if !skip_space(sql).is_empty() {
                self.set_error(code, None);
                return Err(code);
            }
        }
        self.rules.names_file.set(None);
        let _preparing = dialect::preparing(&conn);
        self.read_again().map_err(|e| self.fail(e))?;
        let asked = self.authorize(sql)?;
        self.changed.set(None);
        // A statement that is not to run as it is has no other effect either.
        self.as_written
            .set(matches!(asked, Asked::Run | Asked::Unread));
        if let Some(handled) = self.prepare_instead_of(sql) {
            return handled;
        }
        let instead = if matches!(asked, Asked::Nothing(_)) {
            None
        } else {
            compat::instead(self, sql).or_else(|| {
                // [`Self::delete_schema`] runs it; this does nothing.
                let deleted = compat::schema_delete(self, sql).map(|(_, used)| used);
                let used = deleted.or_else(|| compat::schema_write(self, sql))?;
                Some((Instead::Sql("PRAGMA auto_vacuum=NONE".to_string()), used))
            })
        };
        match asked {
            Asked::Run => {}
            // The engine doesn't prepare it either; something in its place
            // would run unasked.
            Asked::Unread => {
                if matches!(instead, Some((Instead::Sql(_), _))) {
                    return Err(self.not_authorized());
                }
            }
            Asked::Nothing(used) => {
                self.set_error(SQLITE_OK, None);
                let stmt = self.prepare_internal("PRAGMA auto_vacuum=NONE")?;
                return Ok((Some(stmt), used));
            }
            Asked::Changed(stmt, used) => {
                // What the engine gets in place of the statement would show
                // what is to be hidden.
                if instead.is_some() {
                    return Err(self.not_authorized());
                }
                self.set_error(SQLITE_OK, None);
                let _busy = BusyGuard::new(&self.busy);
                let mut again = stmt.clone();
                let mut plain = stmt.clone();
                let mut stmt = conn.prepare_ast_stmt(*stmt);
                if let Some(first) = stmt.as_ref().ok().filter(|s| has_hash_join(s)) {
                    if changes_order(first, &mut again, &self.rules) {
                        stmt = conn.prepare_ast_stmt(*again).or(stmt);
                    }
                }
                if let Ok(first) = stmt.as_ref() {
                    if collations::only_by_index(first, &self.rules) {
                        collations::not_indexed(&mut plain);
                        stmt = conn.prepare_ast_stmt(*plain).or(stmt);
                    }
                }
                return match stmt {
                    Ok(stmt) => match refuses(&stmt, &self.rules) {
                        Some(e) => Err(self.fail(e)),
                        None => Ok((Some(stmt), used)),
                    },
                    Err(err) => Err(self.fail_in(err, sql)),
                };
            }
        }
        if let Some((instead, used)) = instead {
            self.set_error(SQLITE_OK, None);
            return match instead {
                Instead::Sql(sql) => self.prepare_internal(&sql).map(|s| (Some(s), used)),
                Instead::Error(message) => {
                    self.set_error(SQLITE_ERROR, Some(message.into_bytes()));
                    Err(SQLITE_ERROR)
                }
            };
        }
        let (prepared, used) = {
            let _busy = BusyGuard::new(&self.busy);
            if let Ok(text) = std::str::from_utf8(sql) {
                let stmt = conn.prepare(text);
                let used = stmt.as_ref().map_or(0, |s| tail_of(sql, s.tail_offset()));
                (
                    stmt.map(|s| in_order(&conn, &self.rules, &text[..used], s))
                        .map(|s| without_index(&conn, &self.rules, &text[..used], s)),
                    used,
                )
            } else {
                let (mut text, mut map) = engine_sql(sql, true);
                let mut stmt = conn.prepare(&*text);
                if stmt.is_err() {
                    // A quoted string that is a name, where no BLOB can be.
                    (text, map) = engine_sql(sql, false);
                    stmt = conn.prepare(&*text);
                }
                let end = stmt
                    .as_ref()
                    .map_or(0, |s| tail_of(text.as_bytes(), s.tail_offset()));
                let stmt = stmt
                    .map(|s| in_order(&conn, &self.rules, &text[..end], s))
                    .map(|s| without_index(&conn, &self.rules, &text[..end], s));
                (stmt, sql_position(&map, end))
            }
        };
        match prepared {
            // The engine read an `ATTACH` where [`Self::authorize`] saw none.
            Ok(_)
                if self.rules.names_file.get() == Some(Opens::Attached)
                    && self.authorizer.borrow().is_some()
                    && self.asked_in.borrow().is_none() =>
            {
                Err(self.not_authorized())
            }
            Ok(stmt) => {
                if let Some(e) = refuses(&stmt, &self.rules) {
                    return Err(self.fail(e));
                }
                self.set_error(SQLITE_OK, None);
                Ok((Some(stmt), used))
            }
            Err(LimboError::InvalidArgument(msg))
                if msg == "The supplied SQL string contains no statements" =>
            {
                self.set_error(SQLITE_OK, None);
                Ok((None, sql.len()))
            }
            Err(err) => {
                let nothing = match &err {
                    LimboError::ParseError(m) | LimboError::InvalidArgument(m) => {
                        messages::nothing_to_drop(m, sql)
                    }
                    _ => None,
                };
                let Some((nothing, used)) = nothing else {
                    return Err(self.fail_in(err, sql));
                };
                self.set_error(SQLITE_OK, None);
                self.prepare_internal(&nothing).map(|s| (Some(s), used))
            }
        }
    }

    /// `sqlite3_prepare_v2(db, sql, len, &stmt, NULL)`. An SQL text without
    /// any statement (empty, whitespace, comments) succeeds with a NULL
    /// statement, exactly like the C API.
    pub fn prepare(self: &Rc<Self>, sql: &[u8]) -> Result<RawStatement, i32> {
        self.caught(|| self.prepare_first(sql))
            .and_then(|stmt| stmt)
    }

    fn prepare_first(self: &Rc<Self>, sql: &[u8]) -> Result<RawStatement, i32> {
        let sql = until_nul(sql);
        let empty = compat::empty_statements(sql);
        let text = &sql[empty..];
        let (mut stmt, used) = self.prepare_engine(text)?;
        let opens = self.rules.names_file.get();
        // A `journal_mode` pragma runs here ([`RawStatement::step`]): the
        // engine statement stands for its one row.
        let journal = stmt
            .as_ref()
            .filter(|_| self.as_written.get())
            .and_then(|_| journal_pragma(&text[..used]));
        let change = stmt
            .as_ref()
            .filter(|_| self.as_written.get())
            .and_then(|_| self.schema_change(&text[..used]));
        if stmt.is_some() && opens_temp(&text[..used]) {
            self.temp_open.set(true);
        }
        if journal.is_some() {
            stmt = Some(self.prepare_internal(JOURNAL_ROW)?);
        }
        let sort = if stmt.is_some()
            && self.as_written.get()
            && journal.is_none()
            && change.is_none()
        {
            if let Some((stripped, plan)) = self.prepare_sorted(&text[..used]) {
                stmt = Some(stripped);
                Some(plan)
            } else {
                None
            }
        } else {
            None
        };
        if stmt.is_some() {
            self.live.set(self.live.get() + 1);
        }
        Ok(RawStatement {
            journal,
            asked: RefCell::new((self.asks_all(), self.schemas())),
            change,
            opens_in: opens.map(|_| self.asked_in.take().unwrap_or_default()),
            stmt: RefCell::new(stmt),
            sql: sql[..empty + used].into(),
            empty,
            ends_tx: is_end_tx(text),
            conn: Rc::clone(self),
            stepping: Cell::new(0),
            finalize_pending: Cell::new(false),
            state: Cell::new(StepState::Ready),
            result: RefCell::new(LastError::default()),
            sort: RefCell::new(sort),
            buffered: RefCell::new(None),
            holds_read: Cell::new(false),
            implicit: Cell::new(false),
            reading: Rc::default(),
            reads: Cell::new(0),
        })
    }

    /// If `sql` is a `SELECT` with top-level `ORDER BY ... COLLATE <custom>`,
    /// prepares the stripped query and returns it with its resolved sort plan
    /// so [`RawStatement::step`] can sort rows using `SQLite`'s merge sort.
    fn prepare_sorted(&self, sql: &[u8]) -> Option<(tc::Statement, sorter::ResolvedSortPlan)> {
        if !self.rules.has_custom_collations() {
            return None;
        }
        let plan = sorter::plan(sql, |name| self.rules.collation(name).is_some())?;
        let stripped = self.prepare_internal(&plan.stripped_sql).ok()?;
        let resolved = sorter::resolve(&plan, &stripped)?;
        Some((stripped, resolved))
    }

    /// `sqlite3_changes()`.
    pub fn changes(&self) -> i64 {
        self.changed
            .get()
            .unwrap_or_else(|| self.engine().map_or(0, |c| c.changes()))
    }

    /// What the engine doesn't do to the schema by itself.
    fn schema_change(&self, sql: &[u8]) -> Option<SchemaChange> {
        if let Some((select, _)) = compat::schema_delete(self, sql) {
            return Some(SchemaChange::Delete(select));
        }
        if compat::schema_write(self, sql).is_some() {
            return String::from_utf8(sql.to_vec())
                .ok()
                .map(SchemaChange::Write);
        }
        let mut change = texts::change(sql)?;
        if let Some(database) = &change.database {
            if let Some(plain) = self.rules.attached_as(database) {
                change.database = Some(plain);
            }
        } else if let Some(table) = &change.table {
            // It is where its table is.
            let found = dialect::find(&self.engine()?, None, table);
            change.database = found.map(|o| o.database);
        }
        Some(SchemaChange::Texts(Box::new(change)))
    }

    /// Changes `sqlite_schema` before the statement that stands for it runs.
    /// A statement whose text is written after it gets a transaction with
    /// room for both, which [`Self::end_change`] ends.
    fn begin_change(&self, change: Option<&SchemaChange>) -> Result<Option<Begun>, (i32, Vec<u8>)> {
        match change {
            None => Ok(None),
            Some(SchemaChange::Delete(select)) => self.delete_schema(select).map(|()| None),
            Some(SchemaChange::Write(sql)) => {
                let count = self.write_schema(&[(sql.clone(), Vec::new())]);
                let count = count.map_err(|e| {
                    let (code, message) = self.error_in(e, sql.as_bytes());
                    (code, message.unwrap_or_else(|| errstr(code)))
                })?;
                self.changed.set(Some(count));
                self.unsettled.set(true);
                Ok(None)
            }
            Some(SchemaChange::Texts(change)) => {
                let texts = if change.edits() {
                    self.schema_texts(change.database.as_deref(), false)
                } else {
                    Some(Vec::new())
                };
                Ok(texts.map(|all| {
                    let before: Vec<_> = all.into_iter().map(|(_, object)| object).collect();
                    let alone = self.begin_alone();
                    let within = (!alone && change.edits()).then(|| self.begin_within(&before));
                    Begun {
                        before,
                        alone,
                        within: within.flatten(),
                    }
                }))
            }
        }
    }

    /// Begins a transaction for one statement; false when one is open, or
    /// when the statement has to run without.
    fn begin_alone(&self) -> bool {
        let Some(conn) = self.engine().filter(|c| c.get_auto_commit()) else {
            return false;
        };
        // BEGIN takes no lock: the statement gets those it takes by itself.
        // Beside a statement that still writes, the engine takes a BEGIN, but
        // refuses all that could follow, ROLLBACK too. SAVEPOINT, which begins
        // a transaction as well, it refuses there.
        let begin = if conn.has_active_root_statement() {
            "SAVEPOINT one_statement"
        } else {
            "BEGIN"
        };
        self.transaction(begin).is_ok()
    }

    /// Begins a savepoint for a statement that changes a schema with
    /// collations of the application in a transaction of the caller: should
    /// they not be kept, the statement is undone alone.
    fn begin_within(&self, before: &[texts::Object]) -> Option<(usize, usize)> {
        if !collations::any() || before.iter().all(|[.., sql]| collations::count(sql) == 0) {
            return None;
        }
        self.transaction("SAVEPOINT one_statement").ok()?;
        self.engine().map(|conn| collations::held(&conn))
    }

    /// Ends the savepoint of [`Self::begin_within`]. The schema isn't read
    /// again before the transaction ends, so what the engine knows now has to
    /// have the collations of the texts.
    fn end_within(
        &self,
        change: &SchemaChange,
        begun: &Begun,
        (columns, keys): (usize, usize),
        done: Result<bool, Failure>,
    ) -> Result<bool, Failure> {
        let in_texts = |sql: &String| collations::columns_with_own(sql);
        let kept = || {
            let SchemaChange::Texts(change) = change else {
                return Some(true);
            };
            let texts = self.schema_texts(change.database.as_deref(), false)?;
            let after: usize = texts.iter().map(|(_, [.., sql])| in_texts(sql)).sum();
            let before: usize = begun.before.iter().map(|[.., sql]| in_texts(sql)).sum();
            let now = collations::held(&self.engine()?);
            Some(now == ((columns + after).checked_sub(before)?, keys))
        };
        let done = done.and_then(|row| match kept() {
            Some(true) => Ok(row),
            _ => Err(self.error_in(collations::unsupported(), b"ALTER")),
        });
        if done.is_err() {
            let _ = self.transaction("ROLLBACK TO one_statement");
        }
        let released = self.transaction("RELEASE one_statement");
        done.and_then(|row| match released {
            Ok(()) => Ok(row),
            Err(e) => Err(self.error_in(e, b"RELEASE")),
        })
    }

    /// Ends what [`Self::begin_change`] began, `done` being how the statement
    /// ended: its texts are written, and both are committed at once. A process
    /// that is killed, or another one that reads, sees both or neither.
    fn end_change(
        &self,
        change: &SchemaChange,
        begun: &Begun,
        done: Result<bool, Failure>,
    ) -> Result<bool, Failure> {
        let (read, done) = match done.map(|row| (row, self.write_texts(change, &begun.before))) {
            Ok((row, Ok(read))) => (read, Ok(row)),
            Ok((_, Err(e))) => (false, Err(self.error_in(e, b"ALTER"))),
            Err(e) => (false, Err(e)),
        };
        if !begun.alone {
            return match begun.within {
                Some(held) => self.end_within(change, begun, held, done),
                None => done,
            };
        }
        let done = done.and_then(|row| match self.transaction("COMMIT") {
            Ok(()) => Ok(row),
            Err(e) => Err(self.error_in(e, b"COMMIT")),
        });
        if done.is_err() && !self.get_autocommit() {
            let _ = self.transaction("ROLLBACK");
        } else if read {
            compat::Settings::read_schema(self);
        }
        done
    }

    /// Fails for a change of a schema with collations of an application inside
    /// a transaction: the engine leaves them out of what it changes, and
    /// reads the schema with the right text only afterwards.
    fn keeps_collations(
        &self,
        change: &SchemaChange,
        begun: Option<&Begun>,
    ) -> Result<(), LimboError> {
        let SchemaChange::Texts(change) = change else {
            return Ok(());
        };
        if !collations::any() || !change.edits() {
            return Ok(());
        }
        let undone = begun.is_some_and(|b| b.alone || b.within.is_some());
        let texts = self.schema_texts(change.database.as_deref(), false);
        let mut texts = texts.into_iter().flatten();
        // Of an index it can't keep it would write what stands for it.
        let refused = texts.find_map(|(_, [_, name, sql])| {
            collations::changes_text("ALTER TABLE", &name, &sql)
                .or_else(|| (!undone && collations::count(&sql) > 0).then(collations::unsupported))
        });
        refused.map_or(Ok(()), Err)
    }

    /// Runs `sql`, which begins or ends a transaction: every one this crate
    /// makes itself comes through here.
    fn transaction(&self, sql: &str) -> Result<(), LimboError> {
        if let Some(conn) = self.engine() {
            if sql == "BEGIN IMMEDIATE" && self.is_outdated(&conn) {
                return Err(LimboError::Busy);
            }
            self.beside_rollback(sql.as_bytes(), || {
                let mut stmt = conn.prepare(sql)?;
                while step_blocking(&mut stmt)? {}
                Ok(false)
            })?;
        }
        Ok(())
    }

    /// Takes the first step of `sql`, a statement that [`Self::beside_queries`]
    /// leaves alone. If it is a rollback, the queries that are read note their
    /// places before it: see [`crate::reading`].
    fn beside_rollback(
        &self,
        sql: &[u8],
        step: impl FnOnce() -> Result<bool, LimboError>,
    ) -> Result<bool, LimboError> {
        let readings = &self.rules.readings;
        if !readings.any() {
            return step();
        }
        let Some(rest) = after_keyword(sql, b"rollback") else {
            let pragma = after_keyword(sql, b"pragma").map(skip_space);
            let name = pragma.map(|rest| {
                let end = rest
                    .iter()
                    .position(|b| b.is_ascii_whitespace() || matches!(*b, b'(' | b'=' | b';'))
                    .unwrap_or(rest.len());
                let head = &rest[..end];
                head.rsplit(|&b| b == b'.').next().unwrap_or(head)
            });
            return if name.is_some_and(|name| starts_with_keyword(name, b"wal_checkpoint")) {
                Err(LimboError::TableLocked)
            } else {
                step()
            };
        };
        let Some(conn) = self.engine().filter(|conn| !conn.get_auto_commit()) else {
            return step();
        };
        let rest = after_keyword(rest, b"transaction").unwrap_or(rest);
        let savepoint = after_keyword(rest, b"to");
        if savepoint.is_none() || crate::reading::wrote(&conn) {
            let changed = crate::reading::changed_schema(&conn);
            readings.hold(&conn, savepoint.is_some());
            let done = step()?;
            if changed {
                readings.schema_is_undone(&conn);
            }
            return Ok(done);
        }
        // Nothing was written, and a table isn't written to for the places:
        // that would lock the database. The savepoint is only begun again.
        let savepoint = savepoint.unwrap_or_default();
        let savepoint = after_keyword(savepoint, b"savepoint").unwrap_or(savepoint);
        for word in ["RELEASE", "SAVEPOINT"] {
            let sql = format!("{word} {}", String::from_utf8_lossy(savepoint));
            let mut stmt = conn.prepare(sql)?;
            while step_blocking(&mut stmt)? {}
        }
        Ok(false)
    }

    /// Runs `stmt`, which writes, to its end, and gives its rows, if queries are
    /// read beside it: should it fail, they go on. Nothing if there are none.
    fn beside_queries(
        &self,
        stmt: &mut tc::Statement,
    ) -> Option<Result<Vec<Vec<tc::Value>>, LimboError>> {
        const WORDS: [&[u8]; 10] = [
            b"insert", b"replace", b"update", b"delete", b"with", b"create", b"drop", b"alter",
            b"reindex", b"analyze",
        ];
        let readings = &self.rules.readings;
        let program = stmt.get_program();
        if !readings.any() || program.is_readonly() || program.destroys_btree {
            return None;
        }
        let conn = self.engine()?;
        let sql = skip_space(stmt.get_sql().as_bytes());
        if !WORDS.iter().any(|word| starts_with_keyword(sql, word)) {
            return None;
        }
        // It will be refused, as another connection has written: the end of a
        // savepoint would only take the queries their transaction.
        let pager = conn.get_pager();
        let is_stale = |wal: &Arc<dyn tc::Wal>| wal.get_max_frame_in_wal() != wal.get_max_frame();
        if self.journal.get() == JOURNAL_WAL
            && conn.get_auto_commit()
            && pager.wal().is_some_and(is_stale)
        {
            return None;
        }
        let run = |sql: &str| {
            let mut stmt = conn.prepare(sql)?;
            while step_blocking(&mut stmt)? {}
            Ok(())
        };
        let beside = match crate::reading::Beside::begin(readings, &conn, stmt, run) {
            Ok(beside) => beside?,
            Err(e) => {
                let res = Err(e);
                return (!self.starts_anew(&conn, &res)).then_some(res);
            }
        };
        let mut rows = Vec::new();
        let done = loop {
            match step_blocking(stmt) {
                Ok(true) => {
                    if let Some(row) = stmt.row() {
                        rows.push((0..row.len()).map(|i| row.get_value(i).clone()).collect());
                    }
                }
                Ok(false) => break Ok(rows),
                Err(e) => break Err(e),
            }
        };
        let done = beside.end(readings, &conn, stmt, done, run);
        (!self.starts_anew(&conn, &done)).then_some(done)
    }

    /// The objects of a database that have a text, with their rowids; or the
    /// `last` one only.
    fn schema_texts(
        &self,
        database: Option<&str>,
        last: bool,
    ) -> Option<Vec<(tc::Value, texts::Object)>> {
        let conn = self.engine()?;
        let database = compat::quoted(database.unwrap_or("main"));
        let which = if last {
            "ORDER BY rowid DESC LIMIT 1"
        } else {
            "WHERE sql IS NOT NULL"
        };
        let mut stmt = conn
            .prepare_internal(format!(
                "SELECT type, name, sql, rowid FROM {database}.sqlite_schema {which}"
            ))
            .ok()?;
        let mut all = Vec::new();
        while step_blocking(&mut stmt).ok()? {
            let row = stmt.row()?;
            let object = [0, 1, 2].map(|i| row.get_value(i).to_string());
            all.push((row.get_value(3).clone(), object));
        }
        Some(all)
    }

    /// Puts the texts `SQLite` keeps in place of the engine's, after a
    /// statement that made or changed objects. The engine's say the same, so
    /// they stay where a write isn't possible. True when a view has columns
    /// with other names now, which the engine doesn't know yet.
    fn write_texts(
        &self,
        change: &SchemaChange,
        before: &[texts::Object],
    ) -> Result<bool, LimboError> {
        let SchemaChange::Texts(change) = change else {
            return Ok(false);
        };
        let database = change.database.as_deref();
        // What was made is the last object: a schema of many statements would
        // be read again and again otherwise.
        let Some(now) = self.schema_texts(database, !change.edits()) else {
            return Ok(false);
        };
        let mut lost = false;
        let mut other_names = false;
        let update = format!(
            "UPDATE {}.sqlite_schema SET sql = ?1 WHERE rowid = ?2 AND name = ?3",
            compat::quoted(database.unwrap_or("main"))
        );
        let writes: Vec<(String, Vec<tc::Value>)> = now
            .into_iter()
            .filter_map(|(rowid, [kind, name, sql])| {
                let own = change.text(&kind, &name, &sql, before);
                let old = before.iter().find(|[k, n, _]| *k == kind && *n == name);
                let old = old.map(|[_, _, sql]| sql.as_str());
                let changed = own.as_deref().filter(|own| *own != sql);
                let changed = changed.is_some_and(|own| texts::same_after(own, &sql, old));
                if collations::any() && kind == "table" {
                    // The engine left them out, also of what it knows now.
                    let want = own.as_deref().or(old).map_or(0, collations::count);
                    let missing = want != collations::count(&sql);
                    lost |= missing && !changed;
                    other_names |= missing;
                }
                own.filter(|_| changed).map(|own| {
                    other_names |= kind == "view" && old.is_some() && !texts::same(&own, &sql);
                    let [own, name] = [own, name].map(tc::Value::build_text);
                    (update.clone(), vec![own, rowid, name])
                })
            })
            .collect();
        if lost {
            return Err(collations::unsupported());
        }
        if writes.is_empty() {
            return Ok(false);
        }
        if let Some(conn) = self.engine() {
            let changes = conn.changes();
            let written = self.write_schema(&writes);
            conn.set_changes(changes);
            if collations::any() {
                written?;
            }
        }
        Ok(other_names)
    }

    /// Runs statements on `sqlite_schema`, all or none; the number of rows.
    fn write_schema(&self, statements: &[(String, Vec<tc::Value>)]) -> Result<i64, LimboError> {
        let Some(conn) = self.engine() else {
            return Ok(0);
        };
        let run = |mut stmt: tc::Statement| -> Result<i64, LimboError> {
            while step_blocking(&mut stmt)? {}
            Ok(stmt.n_change())
        };
        let alone = conn.get_auto_commit();
        if alone {
            self.transaction("BEGIN IMMEDIATE")?;
        }
        let mut done = Ok(0);
        for (sql, values) in statements {
            done = done.and_then(|count| {
                let mut stmt = conn.prepare_internal(sql)?;
                for (i, value) in values.iter().enumerate() {
                    if let Some(i) = NonZero::new(i + 1) {
                        stmt.bind_at(i, value.clone())?;
                    }
                }
                Ok(count + run(stmt)?)
            });
        }
        if alone {
            done = done.and_then(|count| self.transaction("COMMIT").map(|()| count));
            if done.is_err() {
                let _ = self.transaction("ROLLBACK");
            }
        }
        done
    }

    /// `DELETE FROM sqlite_schema`, for the objects whose type and name
    /// `select` gives: the engine drops them. As in `SQLite`, no foreign key
    /// is in the way. The tables `SQLite` itself makes stay.
    fn delete_schema(&self, select: &str) -> Result<(), (i32, Vec<u8>)> {
        let Some(conn) = self.engine() else {
            return Err((SQLITE_MISUSE, errstr(SQLITE_MISUSE)));
        };
        let run = |sql: &str| -> Result<Vec<[String; 2]>, LimboError> {
            let mut rows = Vec::new();
            let mut stmt = conn.prepare(sql)?;
            while step_blocking(&mut stmt)? {
                if let Some(row) = stmt.row() {
                    rows.push([0, 1].map(|i| row.get_value(i).to_string()));
                }
            }
            Ok(rows)
        };
        let drop_all = |rows: &[[String; 2]]| -> Result<(), LimboError> {
            for kind in ["trigger", "view", "index", "table"] {
                for [_, name] in rows.iter().filter(|[k, _]| k == kind) {
                    if !name.to_ascii_lowercase().starts_with("sqlite_") {
                        let name = compat::quoted(name);
                        run(&format!("DROP {kind} IF EXISTS main.{name}"))?;
                    }
                }
            }
            Ok(())
        };
        let keys = conn.foreign_keys_enabled();
        let alone = conn.get_auto_commit();
        conn.set_foreign_keys_enabled(false);
        let done = run(select).and_then(|rows| {
            if alone {
                self.transaction("BEGIN")?;
            }
            let mut done = drop_all(&rows);
            if alone {
                done = done.and_then(|()| self.transaction("COMMIT"));
                if done.is_err() {
                    let _ = self.transaction("ROLLBACK");
                }
            }
            done.map(|()| rows.len())
        });
        conn.set_foreign_keys_enabled(keys);
        let count = done.map_err(|e| {
            let (code, message) = self.error_state(e);
            (code, message.unwrap_or_else(|| errstr(code)))
        })?;
        self.changed.set(i64::try_from(count).ok());
        self.unsettled.set(true);
        Ok(())
    }

    /// `sqlite3_last_insert_rowid()`.
    pub fn last_insert_rowid(&self) -> i64 {
        self.engine().map_or(0, |c| c.last_insert_rowid())
    }

    /// `sqlite3_busy_timeout()` (the millisecond count is truncated to a C
    /// `int` like the C extension does implicitly; zero or less turns the
    /// handler off).
    pub fn busy_timeout(&self, ms: i64) -> i32 {
        let Some(conn) = self.engine() else {
            return SQLITE_MISUSE;
        };
        #[allow(clippy::cast_possible_truncation)]
        let ms = ms as c_int;
        let ms = if self.shared.is_some() {
            0
        } else {
            u64::try_from(ms).unwrap_or(0)
        };
        self.busy_ms.set(ms);
        conn.set_busy_timeout(std::time::Duration::from_millis(ms));
        SQLITE_OK
    }

    /// `sqlite3_extended_result_codes()`.
    pub fn extended_result_codes(&self, on: i64) -> i32 {
        if self.conn.borrow().is_none() {
            return SQLITE_MISUSE;
        }
        #[allow(clippy::cast_possible_truncation)]
        let on = on as c_int;
        self.extended.set(on != 0);
        SQLITE_OK
    }

    /// `sqlite3_get_autocommit()`.
    pub fn get_autocommit(&self) -> bool {
        self.engine().is_none_or(|c| c.get_auto_commit())
    }

    /// `sqlite3_load_extension()`. The engine cannot load `SQLite` C
    /// extensions.
    pub fn load_extension(&self, path: &[u8], _c_api_only: bool) -> Result<(), Option<Vec<u8>>> {
        if self.conn.borrow().is_none() {
            return Err(None);
        }
        let mut msg = until_nul(path).to_vec();
        msg.extend_from_slice(b": loading SQLite extensions is not supported");
        Err(Some(msg))
    }

    /// `sqlite3_create_function_v2()`; `None` removes the function.
    pub fn create_function(
        &self,
        name: &[u8],
        nargs: i64,
        flags: i64,
        func: Option<UserFunction>,
    ) -> i32 {
        let Some(conn) = self.engine() else {
            return SQLITE_MISUSE;
        };
        #[allow(clippy::cast_possible_truncation)]
        let argc = nargs as c_int;
        let name = text_of(until_nul(name));
        // sqlite3CreateFunc: a name longer than 255 bytes or an argument
        // count outside -1..=127 is SQLITE_MISUSE.
        if name.is_empty() || name.len() > 255 || !(-1..=127).contains(&argc) {
            return SQLITE_MISUSE;
        }
        let key = name.to_ascii_lowercase();
        let mut functions = self.rules.functions.borrow_mut();
        let mut all = functions.remove(&key).map_or_else(Vec::new, |f| f.to_vec());
        all.retain(|(n, _)| *n != argc);
        if let Some(func) = func {
            // The engine's function is either scalar or an aggregate.
            let scalar = matches!(func, UserFunction::Scalar(_));
            all.retain(|(_, f)| matches!(**f, UserFunction::Scalar(_)) == scalar);
            all.push((argc, Rc::new(func)));
        }
        if all.is_empty() {
            drop(functions);
            self.rules.count_like();
            let removed = Arc::make_mut(&mut conn.syms.write().functions)
                .remove(&key)
                .is_some();
            if removed {
                conn.bump_prepare_context_generation();
            }
            return SQLITE_OK;
        }
        let all: Overloads = all.into();
        functions.insert(key.clone(), Rc::clone(&all));
        drop(functions);
        self.rules.count_like();
        let made = if matches!(*all[0].1, UserFunction::Scalar(_)) {
            tc::ExternalFunc::new_native_scalar(
                key.clone(),
                arity_of(&all),
                flags & SQLITE_DETERMINISTIC != 0,
                NativeScalar(OneThread(all)),
            )
        } else {
            let argc = if all.len() == 1 { all[0].0 } else { -1 };
            tc::ExternalFunc::new_native_aggregate(
                key.clone(),
                argc,
                NativeAggregate(OneThread(all)),
            )
        };
        match made {
            Ok(f) => {
                Arc::make_mut(&mut conn.syms.write().functions).insert(key, Arc::new(f));
                conn.bump_prepare_context_generation();
                SQLITE_OK
            }
            Err(err) => self.fail(err),
        }
    }

    /// `sqlite3_create_collation_v2()`; `None` removes the collation.
    pub fn create_collation(&self, name: &[u8], func: Option<Box<dyn CollationFunction>>) -> i32 {
        let Some(conn) = self.engine() else {
            return SQLITE_MISUSE;
        };
        let name = text_of(until_nul(name));
        let on = func.is_some();
        self.rules.set_collation(&name, func.map(Rc::from));
        if !on {
            conn.unregister_external_collation(&name);
            return SQLITE_OK;
        }
        let known = collations::of(&name);
        Arc::make_mut(&mut conn.syms.write().collations).insert(name.to_ascii_lowercase(), known);
        conn.bump_prepare_context_generation();
        SQLITE_OK
    }

    /// Installs the authorizer (`sqlite3_set_authorizer`). The engine has no
    /// authorizer hook: before a statement is prepared the handler is asked
    /// about the actions [`authorizer_calls`] finds in it (only `ATTACH`,
    /// the check `open_basedir` relies on, unless it wants all).
    pub fn set_authorizer(&self, func: Box<dyn AuthorizerFunction>) {
        if self.conn.borrow().is_none() {
            return;
        }
        *self.authorizer.borrow_mut() = Some(Rc::from(func));
    }

    fn not_authorized(&self) -> i32 {
        self.set_error(SQLITE_AUTH, Some(b"not authorized".to_vec()));
        SQLITE_AUTH
    }

    /// Asks the authorizer about the statement at the start of `sql`; `Err`
    /// with the result code when an action is denied, or is to be ignored
    /// where that isn't possible ([`authorize`]).
    fn authorize(&self, sql: &[u8]) -> Result<Asked, i32> {
        let Some(auth) = self.authorizer.borrow().clone() else {
            return Ok(Asked::Run);
        };
        let Some(conn) = self.engine() else {
            return Ok(Asked::Run);
        };
        let mut ask = |code: i32, args: [Option<&str>; 4]| {
            auth.authorize(code, args.map(|v| v.map(str::as_bytes)))
        };
        // What is asked depends on what there is: it has to be what the engine
        // is going to find.
        conn.maybe_update_schema();
        let mut nothing = false;
        let calls = authorizer_calls(sql, auth.wants_all(), Some(&conn));
        let file = calls.iter().any(|(code, _)| *code == SQLITE_ATTACH);
        *self.asked_in.borrow_mut() = file.then(current_dir);
        for (code, args) in calls {
            match ask(code, args.each_ref().map(Option::as_deref)) {
                SQLITE_DENY => return Err(self.not_authorized()),
                SQLITE_IGNORE => nothing = true,
                _ => {}
            }
        }
        if !auth.wants_all() {
            return Ok(Asked::Run);
        }
        let utf8 = std::str::from_utf8(sql).ok();
        let Some(text) = utf8 else {
            // The engine gets one text or the other, and only as it is.
            let mut read = false;
            for blobs in [true, false] {
                let text = engine_sql(sql, blobs).0;
                let Ok((Some(mut cmd), _)) = rewrite::parse(&text, Some(&self.rules)) else {
                    continue;
                };
                read = true;
                let stmt = rewrite::statement(&mut cmd);
                match authorize::check(stmt, &conn, &self.rules, &mut ask) {
                    Ok(false) if !nothing => {}
                    Err(Stop::Refused(code, message)) => {
                        self.set_error(code, Some(message.into_bytes()));
                        return Err(code);
                    }
                    Ok(_) | Err(Stop::Nothing) => return Err(self.not_authorized()),
                }
            }
            return Ok(if read { Asked::Run } else { Asked::Unread });
        };
        let Ok((Some(mut cmd), used)) = rewrite::parse(text, Some(&self.rules)) else {
            return Ok(Asked::Unread);
        };
        let explained = !matches!(cmd, tc::ast::Cmd::Stmt(_));
        let stmt = rewrite::statement(&mut cmd);
        if nothing {
            return Ok(Asked::Nothing(used));
        }
        match authorize::check(stmt, &conn, &self.rules, &mut ask) {
            Ok(false) => Ok(Asked::Run),
            Ok(true) if !explained => {
                let stmt = std::mem::replace(stmt, tc::ast::Stmt::Commit { name: None });
                Ok(Asked::Changed(Box::new(stmt), used))
            }
            Err(Stop::Nothing) => Ok(Asked::Nothing(used)),
            Err(Stop::Refused(code, message)) => {
                self.set_error(code, Some(message.into_bytes()));
                Err(code)
            }
            Ok(true) => Err(self.not_authorized()),
        }
    }

    /// Brings the texts in the file that `stmt` made, if it is a `VACUUM INTO`,
    /// to the form `SQLite` has them in: the engine writes that file past
    /// [`DiskIo`]. The statement is one of [`Self::with_full_name`].
    fn convert_made(&self, stmt: &tc::Statement, sql: &[u8]) -> Result<(), Failure> {
        use turso_core::ast::{Cmd, Stmt};
        if !crate::rawtext::in_use() || !starts_with_keyword(sql, b"vacuum") {
            return Ok(());
        }
        let sql = turso_sqlite::expanded_sql(stmt);
        let Ok((Some(Cmd::Stmt(Stmt::Vacuum { into, .. })), _)) =
            rewrite::parse(&sql, Some(&self.rules))
        else {
            return Ok(());
        };
        let name = into.as_deref().and_then(name_argument);
        let target = name.and_then(|name| resolve_target(&name, SQLITE_OPEN_URI).ok());
        match target {
            Some(made) if !made.memory && !made.path.is_empty() => {
                disk::file_to_file(Path::new(&made.path)).map_err(|_| (SQLITE_IOERR, None))
            }
            _ => Ok(()),
        }
    }

    /// What is to run in place of `stmt`, an `ATTACH` or a `VACUUM INTO`: the
    /// same with the name of its file in full, as it is now. So the engine
    /// opens the file that was asked about: it would evaluate the name once
    /// more, take a relative one from the process's directory, and one in
    /// double quotes in lower case. `None`: it can run as it is.
    ///
    /// `SQLite` attaches the file of a `VACUUM INTO` when it runs, and asks
    /// the authorizer then (`sqlite3RunVacuum()`). About an `ATTACH` it was
    /// asked before, about its text; if that was in another directory than
    /// `asked_in`, it is asked again.
    fn with_full_name(
        &self,
        stmt: &tc::Statement,
        asked_in: Option<&Path>,
    ) -> Result<Option<tc::Statement>, (i32, Vec<u8>)> {
        use turso_core::ast::{Cmd, Expr, Literal, Stmt};
        let refuse = |why: &str| Err((SQLITE_ERROR, why.as_bytes().to_vec()));
        let denied = Err((SQLITE_AUTH, errstr(SQLITE_AUTH)));
        // With the values of its parameters.
        let sql = turso_sqlite::expanded_sql(stmt);
        let Ok((Some(Cmd::Stmt(mut parsed)), _)) = rewrite::parse(&sql, Some(&self.rules)) else {
            return denied;
        };
        let mut alias = None;
        let (vacuum, expr) = match &mut parsed {
            Stmt::Vacuum {
                into: Some(into), ..
            } => (true, into),
            Stmt::Attach { expr, db_name, .. } => {
                alias = name_argument(db_name);
                (false, expr)
            }
            _ => return denied,
        };
        if vacuum && !self.get_autocommit() {
            return refuse("cannot VACUUM from within a transaction");
        }
        let written = name_argument(expr);
        let moved = asked_in.is_some_and(|dir| dir != current_dir());
        let ask = vacuum || (written.is_some() && moved);
        let name = if let Some(name) = written {
            name
        } else {
            let failed = |rc| (rc, self.errmsg());
            let query = if vacuum {
                format!("SELECT {expr}")
            } else {
                format!("SELECT CAST({expr} AS TEXT)")
            };
            let mut stmt = self.prepare_internal(&query).map_err(failed)?;
            let row = step_blocking(&mut stmt).map_err(|e| failed(self.fail(e)))?;
            match stmt.row().filter(|_| row).map(|r| r.get_value(0)) {
                Some(tc::Value::Text(text)) => text.to_string(),
                _ if vacuum => return refuse("non-text filename"),
                _ => String::new(),
            }
        };
        // It is a C string to `SQLite`.
        let name = name.split('\0').next().unwrap_or_default();
        // Before the authorizer, which may call chdir().
        let mut whole = full_name(name);
        if !vacuum && self.file.is_none() {
            whole = disk::name_for_memory(&whole)
                .map_err(|e| (SQLITE_CANTOPEN, e.to_string().into_bytes()))?;
        }
        let full = Expr::Literal(Literal::String(format!("'{}'", whole.replace('\'', "''"))));
        if let Some(auth) = self.authorizer.borrow().clone().filter(|_| ask) {
            let args = [Some(name.as_bytes()), None, None, None];
            if auth.authorize(SQLITE_ATTACH, args) != SQLITE_OK {
                return if vacuum {
                    denied
                } else {
                    Err((SQLITE_AUTH, b"not authorized".to_vec()))
                };
            }
        }
        if !vacuum && !name.is_empty() && name != ":memory:" {
            if let Ok(target) = resolve_target(name, SQLITE_OPEN_URI | self.attach_flags) {
                if !target.memory && !target.path.is_empty() {
                    let resolved = PathBuf::from(full_name(&target.path));
                    let cant_open = || {
                        Err((
                            SQLITE_CANTOPEN,
                            format!("unable to open database: {name}").into_bytes(),
                        ))
                    };
                    if resolved.is_dir() {
                        return cant_open();
                    }
                    // `mode=rw` makes no file.
                    let no_frag = name.split('#').next().unwrap_or(name);
                    let mut asked = no_frag.split(['?', '&']).skip(1);
                    let create = !name.starts_with("file:") || asked.all(|part| part != "mode=rw");
                    if !resolved.exists() {
                        if target.readonly || !create {
                            return cant_open();
                        }
                        if let Some(parent) = resolved
                            .parent()
                            .filter(|d| !d.as_os_str().is_empty())
                        {
                            if !parent.is_dir() {
                                return cant_open();
                            }
                        }
                    }
                    let used = |alias: String| {
                        let own = ["main", "temp"];
                        own.iter().any(|name| alias.eq_ignore_ascii_case(name))
                            || self.attached_file(&alias).is_some()
                    };
                    // Nor does one whose name is in use, nor inside a transaction.
                    if self.get_autocommit() && !alias.is_some_and(used) {
                        self.open_attached(&resolved, target.readonly);
                    }
                }
            }
        }
        if **expr == full {
            return Ok(None);
        }
        **expr = full;
        self.prepare_internal(&parsed.to_string())
            .map(Some)
            .map_err(|rc| (rc, self.errmsg()))
    }

    /// The file of the attached database `name` (empty: it is in memory).
    fn attached_file(&self, name: &str) -> Option<String> {
        let name = self.rules.attached_as(name).unwrap_or(name.to_string());
        let all = self.engine()?.list_all_databases();
        let found = |(id, known, _): &&(usize, String, String)| {
            *id != 0 && *known != "temp" && known.eq_ignore_ascii_case(&name)
        };
        all.iter().find(found).map(|(_, _, file)| file.clone())
    }

    /// What the engine leaves undone of the `VACUUM` in `sql`, which is about
    /// to run: a database without any page gets its first one, where the
    /// engine only reports an internal error, and an attached database is left
    /// alone where nothing could change.
    fn prepare_vacuum(&self, sql: &[u8]) -> Result<(), Failure> {
        if !starts_with_keyword(sql, b"vacuum") {
            return Ok(());
        }
        let Some(name) = compat::vacuumed(sql, &compat::tokens(sql)) else {
            return Ok(());
        };
        if name.eq_ignore_ascii_case("temp") {
            return Ok(());
        }
        let refuse = |why: String| Err((SQLITE_ERROR, Some(why.into_bytes())));
        if !self.get_autocommit() {
            return refuse("cannot VACUUM from within a transaction".to_string());
        }
        if self.rules.readings.any() {
            return refuse("cannot VACUUM - SQL statements in progress".to_string());
        }
        let texts = collations::any().then(|| self.schema_texts(Some(&name), false));
        let mut texts = texts.flatten().into_iter().flatten();
        let own =
            texts.find_map(|(_, [_, name, sql])| collations::changes_text("VACUUM", &name, &sql));
        if let Some(e) = own {
            return Err(self.error_in(e, sql));
        }
        let main = name.eq_ignore_ascii_case("main");
        let in_memory = if main {
            self.kind == DbKind::Memory
        } else {
            match self.attached_file(&name) {
                Some(file) => file.is_empty(),
                None => return refuse(format!("unknown database {name}")),
            }
        };
        if in_memory {
            return Ok(());
        }
        // SQLite's readers go on in the log, which ours would find empty.
        if main && live_beside(self).iter().any(|c| c.rules.readings.any()) {
            return Err((SQLITE_BUSY, Some(errstr(SQLITE_BUSY))));
        }
        let Some(conn) = self.engine() else {
            return Err((SQLITE_MISUSE, None));
        };
        if conn.get_query_only()
            || (main && self.is_readonly.get())
            || (!main && self.readonly_attached.borrow().contains(&name.to_ascii_lowercase()))
        {
            return Err((SQLITE_READONLY, None));
        }
        let known = self.rules.attached_as(&name);
        let schema = compat::quoted(known.as_deref().unwrap_or(&name));
        let pages = self.pragma_value(&schema, "page_count");
        match pages.map_err(|e| self.error_in(e, sql))? {
            0 => {
                self.check_access(sql, false)?;
                self.write_first_page(&schema)
                    .map_err(|e| self.error_in(e, sql))
            }
            1 if !main => Ok(()),
            _ if main && self.kind == DbKind::File => self.vacuum_multiprocess_main(),
            1 => Ok(()),
            _ if main => Ok(()),
            _ => refuse(format!(
                "VACUUM is only supported for the main database; schema '{name}' is not supported yet"
            )),
        }
    }

    /// Runs `VACUUM` on a file database. `VACUUM INTO` a temporary file makes
    /// the compacted image, whose pages are then one transaction in the log: a
    /// process that dies or a power failure leaves the old database or the new
    /// one. A second connection holds the write lock all the time, so nobody
    /// commits what the image would not have.
    fn vacuum_multiprocess_main(&self) -> Result<(), Failure> {
        let Some(conn) = self.engine() else {
            return Err((SQLITE_MISUSE, None));
        };
        if self.is_readonly.get() || conn.get_query_only() {
            return Err((SQLITE_READONLY, None));
        }
        self.check_access(b"VACUUM", false)?;
        // Verify we can acquire a write lock before doing any work (even if
        // the database is already 1 page with no freelist) so contention
        // reports SQLITE_BUSY like SQLite.
        self.transaction("BEGIN IMMEDIATE")
            .map_err(|e| self.error_in(e, b"VACUUM"))?;
        let _ = self.transaction("ROLLBACK");
        let Some(key) = self.file.as_deref() else {
            return Ok(());
        };
        let freelist = self.pragma_value("\"main\"", "freelist_count").unwrap_or(0);
        let pages = self.pragma_value("\"main\"", "page_count").unwrap_or(0);
        if pages <= 1 && freelist == 0 {
            return Ok(());
        }
        let writer = Connection::open(key.as_os_str().as_encoded_bytes(), 0x2)
            .map_err(|_| (SQLITE_CANTOPEN, None))?;
        writer.busy_timeout(i64::try_from(self.busy_ms.get()).unwrap_or(i64::MAX));
        let Some(log) = writer.engine() else {
            return Err((SQLITE_MISUSE, None));
        };
        log.set_sync_mode(conn.get_sync_mode());
        writer
            .transaction("BEGIN IMMEDIATE")
            .map_err(|e| self.error_in(e, b"VACUUM"))?;
        let size = self.pragma_value("\"main\"", "page_size").unwrap_or(0);
        let size = u32::try_from(size).unwrap_or(0);
        // The engine has pages of one size as long as the file is open: the
        // size a pragma set is for the last close ([`resized`]).
        let wanted = self.kept.borrow().get("page_size").copied();
        let wanted = wanted.and_then(|n| u32::try_from(n).ok()).unwrap_or(size);
        let resizes = self.journal.get() != JOURNAL_WAL && wanted != size;
        // The callbacks of collations can be called now, also where a prepared
        // statement runs this.
        let _preparing = dialect::preparing(&conn);
        let new = (resizes && collations::any()).then(|| compacted(&conn, wanted));
        let written = compacted(&conn, size).and_then(|mut image| {
            // A collation this connection doesn't have: the indexes in the
            // image are in the order of the bytes.
            if let Some(name) = collations::missed() {
                return Err(collations::unknown(&name));
            }
            write_image(&log, &mut image).map(|()| image)
        });
        // Ends the transaction, and takes away frames without a commit.
        let ended = log.wal_insert_end(false);
        let image = written
            .and_then(|image| ended.map(|()| image))
            .map_err(|e| self.error_in(e, b"VACUUM"))?;
        if self.journal.get() != JOURNAL_WAL {
            let new = new.and_then(Result::ok);
            let new = new.and_then(|new| disk::NextImage::new(new, image));
            self.state
                .set_next_page_size(if resizes { wanted } else { 0 }, new);
        }
        checkpoint_truncate(&conn);
        self.state.refresh_version();
        let open: Vec<Rc<Connection>> = LIVE_FILES.with(|l| {
            l.borrow()
                .iter()
                .filter_map(std::rc::Weak::upgrade)
                .collect()
        });
        for c in open
            .iter()
            .filter(|c| c.file == self.file)
            .filter_map(|c| c.engine())
        {
            c.get_pager().clear_page_cache(false);
            c.get_pager().set_schema_cookie(None);
        }
        checkpoint_truncate(&conn);
        self.state.refresh_version();
        let _ = conn.maybe_reparse_schema();
        self.unsettled.set(true);
        Ok(())
    }

    /// The number a pragma of the database `schema` (in quotes) answers.
    fn pragma_value(&self, schema: &str, pragma: &str) -> Result<i64, LimboError> {
        let Some(conn) = self.engine() else {
            return Ok(0);
        };
        let mut stmt = conn.prepare(format!("PRAGMA {schema}.{pragma}"))?;
        let mut value = 0;
        while step_blocking(&mut stmt)? {
            value = stmt
                .row()
                .and_then(|r| r.get_value(0).as_int())
                .unwrap_or(value);
        }
        Ok(value)
    }

    /// Writes the first page of an empty database: its `user_version` is
    /// written as it is, under the lock, as another process may have been
    /// quicker.
    fn write_first_page(&self, schema: &str) -> Result<(), LimboError> {
        self.transaction("BEGIN IMMEDIATE")?;
        let done = self.pragma_value(schema, "user_version").and_then(|n| {
            self.pragma_value(schema, &format!("user_version = {n}"))
                .map(|_| ())
        });
        let done = done.and_then(|()| self.transaction("COMMIT"));
        if done.is_err() && !self.get_autocommit() {
            let _ = self.transaction("ROLLBACK");
        }
        done
    }

    /// Whether the authorizer is asked about every statement.
    fn asks_all(&self) -> bool {
        let authorizer = self.authorizer.borrow();
        authorizer.as_ref().is_some_and(|a| a.wants_all())
    }

    /// The versions of the schemas as this connection knows them.
    fn schemas(&self) -> Schemas {
        let Some(conn) = self.engine() else {
            return Schemas::default();
        };
        let version = |id| conn.with_schema(id, |s| s.schema_version);
        let mut others = Vec::new();
        if self.temp_open.get() || self.rules.attached.get() {
            let all = conn.list_all_databases().into_iter().map(|d| d.0);
            others.extend(all.filter(|id| *id != 0).map(|id| (id, version(id))));
        }
        (version(0), others)
    }

    /// `sqlite3_blob_open()`; on failure returns the result code.
    pub fn blob_open(
        self: &Rc<Self>,
        dbname: &[u8],
        table: &[u8],
        column: &[u8],
        rowid: i64,
        writable: bool,
    ) -> Result<RawBlob, i32> {
        let Some(conn) = self.engine() else {
            return Err(SQLITE_MISUSE);
        };
        self.read_again().map_err(|e| self.fail(e))?;
        let dbname = text_of(until_nul(dbname));
        let table = text_of(until_nul(table));
        if !dbname.eq_ignore_ascii_case("main") {
            self.set_error(
                SQLITE_ERROR,
                Some(format!("no such table: {dbname}.{table}").into_bytes()),
            );
            return Err(SQLITE_ERROR);
        }
        let column = text_of(until_nul(column));
        if self.rules.is_without_rowid(&table) {
            self.set_error(
                SQLITE_ERROR,
                Some(format!("cannot open table without rowid: {table}").into_bytes()),
            );
            return Err(SQLITE_ERROR);
        }
        match panics::call(|| conn.blob_open(&table, &column, rowid, writable)) {
            Ok(blob) => {
                self.set_error(SQLITE_OK, None);
                self.live.set(self.live.get() + 1);
                self.reading.borrow_mut().push(database_bit(tc::MAIN_DB_ID));
                Ok(RawBlob {
                    blob: RefCell::new(Some(blob)),
                    conn: Rc::clone(self),
                })
            }
            Err(err) => {
                let rowid_alias = conn
                    .with_schema_mut(|schema| {
                        schema
                            .get_btree_table(tc::NamespaceId::ROOT, &table)
                            .and_then(|t| t.get_column(&column).map(|(_, c)| c.is_rowid_alias()))
                    })
                    .ok()
                    .flatten()
                    .unwrap_or(false);
                Err(self.blob_open_failed(err, &dbname, &table, &column, rowid_alias))
            }
        }
    }

    /// Records why `blob_open` failed, in the words of `sqlite3_blob_open()`
    /// (`vdbeblob.c`), and returns the result code. Each of its refusals is
    /// `SQLITE_ERROR`. `sqlite3LocateTable()` names the schema it was given
    /// ("no such table: main.t"), and the column comes quoted ("no such
    /// column: \"c\""). An INTEGER PRIMARY KEY column (`rowid_alias`) holds
    /// NULL in the record, so `blobSeekToRow()` reports it as "cannot open
    /// value of type null", where the engine names its type. The engine
    /// reports the other refusals in SQLite's words.
    fn blob_open_failed(
        &self,
        err: LimboError,
        dbname: &str,
        table: &str,
        column: &str,
        rowid_alias: bool,
    ) -> i32 {
        let LimboError::InternalError(msg) = err else {
            return self.fail(err);
        };
        let msg = if msg == format!("no such table: {table}") {
            format!("no such table: {dbname}.{table}")
        } else if msg == format!("no such column: {table}.{column}") {
            format!("no such column: \"{column}\"")
        } else if rowid_alias && msg == "cannot open value of type integer" {
            "cannot open value of type null".to_string()
        } else {
            msg
        };
        self.set_error(SQLITE_ERROR, Some(msg.into_bytes()));
        SQLITE_ERROR
    }

    /// Resolves a schema name (`main`, `temp`, or an attached alias) to the
    /// engine's schema name for [`Self::backup_to`].
    fn resolve_backup_schema(&self, name: &str) -> Option<String> {
        if name.eq_ignore_ascii_case("main") {
            return Some("main".to_string());
        }
        if name.eq_ignore_ascii_case("temp") {
            return Some("temp".to_string());
        }
        let plain = self
            .rules
            .attached_as(name)
            .unwrap_or_else(|| name.to_string());
        let all = self.engine()?.list_all_databases();
        all.into_iter()
            .find(|(id, known, _)| *id != 0 && known.eq_ignore_ascii_case(&plain))
            .map(|(_, known, _)| known)
    }

    /// Copies database `source_name` of `self` into `dest_name` of `dest`,
    /// returning the result code `SQLite3::backup()` reports. The engine has
    /// no backup API, so the copy is made in SQL: within one transaction of
    /// the destination, every table, view, index and trigger there is dropped
    /// and those of the source are created again, with the rows of each
    /// table.
    pub fn backup_to(
        self: &Rc<Self>,
        dest: &Rc<Connection>,
        dest_name: &[u8],
        source_name: &[u8],
    ) -> i32 {
        dest.caught(|| self.copy_to(dest, dest_name, source_name))
            .unwrap_or_else(|rc| rc)
    }

    fn copy_to(
        self: &Rc<Self>,
        dest: &Rc<Connection>,
        dest_name: &[u8],
        source_name: &[u8],
    ) -> i32 {
        if self.conn.borrow().is_none() || dest.conn.borrow().is_none() {
            return SQLITE_MISUSE;
        }
        if let Some(code) = self.deferred_error.get().or_else(|| dest.deferred_error.get()) {
            dest.set_error(code, None);
            return code;
        }
        let src_given = text_of(until_nul(source_name));
        let dst_given = text_of(until_nul(dest_name));
        let Some(src_schema) = self.resolve_backup_schema(&src_given) else {
            let msg = format!("unknown database {src_given}");
            dest.set_error(SQLITE_ERROR, Some(msg.into_bytes()));
            return SQLITE_ERROR;
        };
        let Some(dst_schema) = dest.resolve_backup_schema(&dst_given) else {
            let msg = format!("unknown database {dst_given}");
            dest.set_error(SQLITE_ERROR, Some(msg.into_bytes()));
            return SQLITE_ERROR;
        };
        if Rc::ptr_eq(self, dest) && src_schema.eq_ignore_ascii_case(&dst_schema) {
            dest.set_error(
                SQLITE_ERROR,
                Some(b"source and destination must be distinct".to_vec()),
            );
            return SQLITE_ERROR;
        }
        if dest.live.get() > 0 && !dest.get_autocommit() {
            dest.set_error(
                SQLITE_ERROR,
                Some(b"destination database is in use".to_vec()),
            );
            return SQLITE_ERROR;
        }
        // A source in a write transaction cannot be read consistently.
        if self.engine().is_some_and(|c| {
            matches!(
                c.get_tx_state(),
                tc::connection::TransactionState::Write { .. }
            )
        }) {
            return SQLITE_BUSY;
        }
        // The source is read in one transaction: what others commit meanwhile
        // is in the copy as a whole or not at all.
        let alone = !Rc::ptr_eq(self, dest) && self.get_autocommit();
        if alone {
            if let Err(e) = self.transaction("BEGIN") {
                let rc = self.fail(e);
                dest.set_error(rc, Some(self.errmsg()));
                return rc;
            }
        }
        let copied = backup_copy(self, &src_schema, dest, &dst_schema);
        if alone {
            let _ = self.transaction("ROLLBACK");
        }
        match copied {
            Ok(()) => {
                dest.set_error(SQLITE_OK, None);
                SQLITE_OK
            }
            Err((rc, msg)) => {
                if !dest.get_autocommit() {
                    let _ = dest.exec(b"ROLLBACK");
                }
                dest.set_error(rc, Some(msg));
                rc
            }
        }
    }
}

/// The schema objects of database `schema` of `conn`, as (type, name,
/// table, SQL), tables first.
fn schema_objects(conn: &Rc<Connection>, schema: &str) -> Result<Vec<[Vec<u8>; 4]>, i32> {
    let query = if schema.eq_ignore_ascii_case("main") {
        "SELECT type, name, tbl_name, sql FROM sqlite_schema \
         WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
         ORDER BY type <> 'table', rowid"
            .to_string()
    } else {
        let q = compat::quoted(schema);
        format!(
            "SELECT type, name, tbl_name, sql FROM {q}.sqlite_schema \
             WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
             AND tbl_name NOT LIKE '\\_\\_turso\\_internal\\_%' ESCAPE '\\' \
             ORDER BY type <> 'table', rowid"
        )
    };
    let stmt = conn.prepare(query.as_bytes())?;
    let mut out = Vec::new();
    loop {
        match stmt.step() {
            SQLITE_ROW => {
                let col = |i| stmt.column_text(i).unwrap_or_default();
                out.push([col(0), col(1), col(2), col(3)]);
            }
            SQLITE_DONE => break,
            rc => return Err(rc),
        }
    }
    Ok(out)
}

/// A quoted SQL identifier.
fn quote_ident(name: &[u8]) -> Vec<u8> {
    let mut out = vec![b'"'];
    for &b in name {
        out.push(b);
        if b == b'"' {
            out.push(b'"');
        }
    }
    out.push(b'"');
    out
}

/// Inserts `"{schema}".` before the object name in a `CREATE TABLE/VIEW/INDEX/TRIGGER`
/// statement when copying into an attached database.
fn qualify_create_ddl(sql: &[u8], schema: &str) -> Vec<u8> {
    if schema.eq_ignore_ascii_case("main") {
        return sql.to_vec();
    }
    let toks = compat::tokens(sql);
    let kinds = ["table", "view", "index", "trigger"];
    let Some(at) = toks
        .iter()
        .take(4)
        .position(|t| kinds.iter().any(|k| t.is(sql, k)))
    else {
        return sql.to_vec();
    };
    let mut name_idx = at + 1;
    if toks.get(name_idx).is_some_and(|t| t.is(sql, "if"))
        && toks.get(name_idx + 1).is_some_and(|t| t.is(sql, "not"))
        && toks.get(name_idx + 2).is_some_and(|t| t.is(sql, "exists"))
    {
        name_idx += 3;
    }
    let Some(name_tok) = toks.get(name_idx) else {
        return sql.to_vec();
    };
    if toks.get(name_idx + 1).is_some_and(|t| t.is(sql, ".")) {
        return sql.to_vec();
    }
    let prefix = format!("{}.", compat::quoted(schema));
    let mut out = Vec::with_capacity(sql.len() + prefix.len());
    out.extend_from_slice(&sql[..name_tok.start]);
    out.extend_from_slice(prefix.as_bytes());
    out.extend_from_slice(&sql[name_tok.start..]);
    out
}

/// The body of [`Connection::backup_to`]; on failure the result code and
/// the message of the connection that failed.
fn backup_copy(
    src: &Rc<Connection>,
    src_schema: &str,
    dest: &Rc<Connection>,
    dst_schema: &str,
) -> Result<(), (i32, Vec<u8>)> {
    let on_src = |rc: i32| (rc, src.errmsg());
    let on_dest = |rc: i32| (rc, dest.errmsg());
    let exec = |sql: &[u8]| {
        dest.exec(sql)
            .map_err(|(rc, m)| (rc, m.unwrap_or_default()))
    };
    let src_qual = |name: &[u8]| -> Vec<u8> {
        let mut out = quote_ident(src_schema.as_bytes());
        out.push(b'.');
        out.extend(quote_ident(name));
        out
    };
    let dst_qual = |name: &[u8]| -> Vec<u8> {
        let mut out = quote_ident(dst_schema.as_bytes());
        out.push(b'.');
        out.extend(quote_ident(name));
        out
    };
    let source = schema_objects(src, src_schema).map_err(on_src)?;
    exec(b"BEGIN")?;
    for [kind, name, _, _] in schema_objects(dest, dst_schema).map_err(on_dest)? {
        if kind == b"table" || kind == b"view" {
            let mut sql = b"DROP ".to_vec();
            sql.extend_from_slice(if kind == b"table" {
                b"TABLE "
            } else {
                b"VIEW "
            });
            sql.extend(dst_qual(&name));
            exec(&sql)?;
        }
    }
    for [kind, name, _, sql] in &source {
        if kind.as_slice() != b"table" {
            continue;
        }
        exec(&qualify_create_ddl(sql, dst_schema))?;
        let mut select = b"SELECT * FROM ".to_vec();
        select.extend(src_qual(name));
        let rows = src.prepare(&select).map_err(on_src)?;
        let n = rows.column_count();
        let mut insert = b"INSERT INTO ".to_vec();
        insert.extend(dst_qual(name));
        insert.extend_from_slice(b" VALUES (");
        for i in 0..n {
            if i > 0 {
                insert.push(b',');
            }
            insert.push(b'?');
        }
        insert.push(b')');
        let ins = dest.prepare(&insert).map_err(on_dest)?;
        loop {
            match rows.step() {
                SQLITE_ROW => {}
                SQLITE_DONE => break,
                rc => return Err(on_src(rc)),
            }
            ins.reset();
            for i in 0..n {
                let idx = i64::from(i) + 1;
                let rc = match rows.column_type(i) {
                    SQLITE_INTEGER => ins.bind_int(idx, rows.column_int64(i)),
                    SQLITE_FLOAT => ins.bind_double(idx, rows.column_double(i)),
                    SQLITE_TEXT => ins.bind_text(idx, &rows.column_text(i).unwrap_or_default()),
                    SQLITE_BLOB => ins.bind_blob(idx, &rows.column_blob(i).unwrap_or_default()),
                    _ => ins.bind_null(idx),
                };
                if rc != SQLITE_OK {
                    return Err(on_dest(rc));
                }
            }
            let rc = ins.step();
            if rc != SQLITE_DONE {
                return Err(on_dest(rc));
            }
        }
    }
    for [kind, _, _, sql] in &source {
        if kind.as_slice() != b"table" {
            exec(&qualify_create_ddl(sql, dst_schema))?;
        }
    }
    exec(b"COMMIT")
}

impl Drop for Connection {
    fn drop(&mut self) {
        // Every statement and blob holds an `Rc` to this connection, so none
        // is alive any more (`sqlite3_close_v2()`).
        self.shut();
    }
}

/// Where the statement stands (the VDBE's `eVdbeState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepState {
    /// Prepared or reset, not stepped since.
    Ready,
    /// Stepped, with a row available.
    Row,
    /// Run to completion or failed.
    Halted,
}

/// The offset where the statement at the start of `sql` ends, from the
/// engine's consumed-bytes position: just past its `;`, without the white
/// space, comments and empty statements after it, which the engine consumes
/// too. What is left out here must hold no statement: it would run again.
fn tail_of(sql: &[u8], consumed: usize) -> usize {
    let text = &sql[..consumed.min(sql.len())];
    let comment = |w: &[u8]| w == b"--" || w == b"/*";
    if !text.windows(2).any(comment) && text.iter().filter(|b| **b == b';').nth(1).is_none() {
        let trimmed = text.trim_ascii_end();
        return if trimmed.ends_with(b";") {
            trimmed.len()
        } else {
            text.len()
        };
    }
    // The first `;` after the last token of anything else: a trigger has
    // more of them inside.
    let (mut at, mut end) = (0, text.len());
    loop {
        let part = &text[at..];
        let tokens = compat::tokens(part);
        let Some(last) = tokens.last() else {
            return end;
        };
        if !last.is(part, ";") {
            return text.len();
        }
        at += last.end;
        if tokens.len() > 1 {
            end = at;
        }
    }
}

/// Buffered rows served by [`RawStatement::step`] for normalized `EXPLAIN` /
/// `EXPLAIN QUERY PLAN` output and `SQLite`-compatible custom-collation sorts.
struct BufferedRows {
    rows: Vec<Vec<tc::Value>>,
    cursor: usize,
}

/// A prepared statement. A NULL statement (SQL without any statement) is
/// represented too; it behaves like the C API with a NULL pointer.
pub(crate) struct RawStatement {
    stmt: RefCell<Option<tc::Statement>>,
    /// The `journal_mode` pragma the statement is, run by [`Self::step`].
    journal: Option<JournalPragma>,
    /// Whether the authorizer was asked about it, and the schemas then.
    asked: RefCell<(bool, Schemas)>,
    /// What to do to the schema when it runs.
    change: Option<SchemaChange>,
    /// For an `ATTACH` or a `VACUUM INTO`, the directory in which it was asked
    /// about.
    opens_in: Option<PathBuf>,
    /// The statement's text as given, through its tail (`p->zSql`): the
    /// engine keeps it trimmed, and as UTF-8.
    sql: Box<[u8]>,
    /// The length of the empty statements before it in `sql`.
    empty: usize,
    /// [`is_end_tx`] of it.
    ends_tx: bool,
    conn: Rc<Connection>,
    stepping: Cell<u32>,
    finalize_pending: Cell<bool>,
    state: Cell<StepState>,
    /// The outcome of the last run (`p->rc`, `p->zErrMsg`), reported again
    /// by `reset` and `finalize`.
    result: RefCell<LastError>,
    /// External-collation `ORDER BY` plan when sorted in `SQLite` merge order.
    sort: RefCell<Option<sorter::ResolvedSortPlan>>,
    /// Materialized rows for the current execution (normalized `EXPLAIN` or
    /// custom-collation `ORDER BY`).
    buffered: RefCell<Option<BufferedRows>>,
    /// Whether this statement currently holds a rollback-mode reader count on `conn`.
    holds_read: Cell<bool>,
    /// Whether it began outside of a transaction of the application.
    implicit: Cell<bool>,
    /// What rollbacks have to know of it while it is read.
    reading: Rc<Reading>,
    /// The databases it reads while it is open ([`Connection::reading`]).
    reads: Cell<u64>,
}

impl std::fmt::Debug for RawStatement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RawStatement")
            .field("null", &self.is_null())
            .finish_non_exhaustive()
    }
}

impl RawStatement {
    /// The statement's text without the empty statements before it.
    fn text(&self) -> &[u8] {
        &self.sql[self.empty..]
    }

    /// Runs `f` on the engine statement, unless it is NULL or borrowed (a
    /// callback reaching back into the statement it runs from).
    fn with<R>(&self, f: impl FnOnce(&mut tc::Statement) -> R) -> Option<R> {
        let mut guard = self.stmt.try_borrow_mut().ok()?;
        guard.as_mut().map(f)
    }

    /// Runs `f` on the current row, if any.
    fn with_value<R>(&self, col: i32, f: impl FnOnce(&tc::Value) -> R) -> Option<R> {
        if self.state.get() != StepState::Row {
            return None;
        }
        let col = usize::try_from(col).ok()?;
        if let Some(buf) = self.buffered.borrow().as_ref() {
            let row = buf.rows.get(buf.cursor)?;
            let v = row.get(col)?;
            return Some(f(v));
        }
        let guard = self.stmt.try_borrow().ok()?;
        let row = guard.as_ref()?.row()?;
        if col >= row.len() {
            return None;
        }
        let v = row.get_value(col);
        Some(f(v))
    }

    /// Whether the statement pointer is NULL (never prepared or finalized).
    pub fn is_null(&self) -> bool {
        self.stmt.try_borrow().is_ok_and(|s| s.is_none())
    }

    /// Prepares the statement again when the schema changed, as `SQLite` does:
    /// that asks the authorizer again. (The engine does so by itself, but from
    /// the statement as the authorizer left it then.)
    fn ask_again(&self) -> Result<(), i32> {
        let all = self.conn.asks_all();
        if !all && !self.asked.borrow().0 {
            return Ok(());
        }
        if let Some(conn) = self.conn.engine() {
            conn.maybe_update_schema();
        }
        let schemas = self.conn.schemas();
        if self.asked.borrow().1 == schemas {
            return Ok(());
        }
        let prepared = self.prepare_again(self.isexplain()).and_then(|()| {
            // What runs beside it was decided on when it was made.
            let beside = self.journal.is_some() || self.change.is_some();
            if beside && !self.conn.as_written.get() {
                return Err(self.conn.not_authorized());
            }
            Ok(())
        });
        if let Err(code) = prepared {
            self.state.set(StepState::Halted);
            *self.result.borrow_mut() = LastError {
                code,
                message: Some(self.conn.errmsg()),
            };
            return Err(code);
        }
        *self.asked.borrow_mut() = (all, schemas);
        Ok(())
    }

    /// Puts the statement prepared now in the `EXPLAIN` mode `mode` in place of
    /// this one, with its bindings (`sqlite3Reprepare()`).
    fn prepare_again(&self, mode: i32) -> Result<(), i32> {
        let mut text = match mode {
            1 => b"EXPLAIN ".to_vec(),
            2 => b"EXPLAIN QUERY PLAN ".to_vec(),
            _ => Vec::new(),
        };
        text.extend_from_slice(without_explain(self.text()));
        let Some(mut fresh) = self.conn.prepare_engine(&text)?.0 else {
            return Err(SQLITE_ERROR);
        };
        let mut new_sort = None;
        if self.journal.is_some() && mode == 0 {
            // See [`Connection::prepare`].
            fresh = self.conn.prepare_internal(JOURNAL_ROW)?;
        } else if mode == 0
            && self.conn.as_written.get()
            && self.journal.is_none()
            && self.change.is_none()
        {
            if let Some((stripped, plan)) = self.conn.prepare_sorted(without_explain(self.text())) {
                fresh = stripped;
                new_sort = Some(plan);
            }
        }
        let Ok(mut guard) = self.stmt.try_borrow_mut() else {
            return Err(SQLITE_MISUSE);
        };
        let Some(old) = guard.as_mut() else {
            return Err(SQLITE_MISUSE);
        };
        for i in 1..=old.parameters_count().min(fresh.parameters_count()) {
            if let Some(i) = NonZero::new(i) {
                let _ = fresh.bind_at(i, old.parameter_value(i));
            }
        }
        *guard = Some(fresh);
        *self.sort.borrow_mut() = new_sort;
        *self.buffered.borrow_mut() = None;
        self.state.set(StepState::Ready);
        Ok(())
    }

    /// `sqlite3_step()`.
    pub fn step(&self) -> i32 {
        if self.is_null() {
            return SQLITE_MISUSE;
        }
        let stepping = self.stepping.get();
        let running = self.conn.rules.running.get();
        self.conn.caught(|| self.step_once()).unwrap_or_else(|rc| {
            self.stepping.set(stepping);
            self.conn.rules.running.set(running);
            self.failed(rc, Some(self.conn.errmsg()))
        })
    }

    #[allow(clippy::too_many_lines)]
    fn step_once(&self) -> i32 {
        if self.state.get() != StepState::Row {
            if let Err(e) = self.conn.read_again() {
                let (code, message) = self.conn.error_in(e, self.text());
                return self.failed(code, message);
            }
            if let Err(code) = self.ask_again() {
                return code;
            }
            if self.conn.made_up.get() {
                let conn = self.conn.engine();
                let made = conn.map_or(Ok(()), |c| self.conn.read_made(&c));
                if let Err(e) = made {
                    let (code, message) = self.conn.error_state(e);
                    return self.failed(code, message);
                }
            }
        }
        let Ok(mut guard) = self.stmt.try_borrow_mut() else {
            return SQLITE_MISUSE;
        };
        let Some(stmt) = guard.as_mut() else {
            return SQLITE_MISUSE;
        };
        if self.state.get() == StepState::Row && self.reading.is_lost() {
            let joined = self.joins(stmt).map(Joined::to);
            if let Some(again) = self.reading.again(stmt) {
                *stmt = again;
            } else {
                let _ = stmt.reset();
                drop((guard, joined));
                self.conn.rules.readings.ends(&self.reading);
                self.closes();
                return self.failed(SQLITE_ABORT_ROLLBACK, Some(errstr(SQLITE_ABORT_ROLLBACK)));
            }
        }
        // A halted statement is reset before it runs again (SQLite's
        // auto-reset).
        if self.state.get() == StepState::Halted {
            let _ = stmt.reset();
            *self.buffered.borrow_mut() = None;
            self.state.set(StepState::Ready);
        }
        if self.state.get() == StepState::Ready && self.conn.outdated(stmt, self.text()) {
            drop(guard);
            return self.failed(SQLITE_BUSY, None);
        }
        // Advancing through already-buffered rows (normalized EXPLAIN or
        // SQLite-compatible custom-collation ORDER BY).
        if self.state.get() == StepState::Row {
            if let Some(buf) = self.buffered.borrow_mut().as_mut() {
                drop(guard);
                buf.cursor += 1;
                if buf.cursor < buf.rows.len() {
                    self.conn.set_error(SQLITE_ROW, None);
                    return SQLITE_ROW;
                }
                self.state.set(StepState::Halted);
                self.closes();
                *self.result.borrow_mut() = LastError::default();
                self.conn.set_error(SQLITE_DONE, None);
                self.conn.settle();
                return SQLITE_DONE;
            }
        }
        if let (Some(p), StepState::Ready) = (&self.journal, self.state.get()) {
            let row = self.conn.journal_mode(p).and_then(|mode| {
                self.conn
                    .prepare_internal(&format!("SELECT '{mode}' AS journal_mode"))
                    .map_err(|rc| (rc, self.conn.errmsg()))
            });
            match row {
                Ok(s) => *stmt = s,
                Err((code, message)) => {
                    drop(guard);
                    self.state.set(StepState::Halted);
                    *self.result.borrow_mut() = LastError {
                        code,
                        message: Some(message.clone()),
                    };
                    self.conn.set_error(code, Some(message));
                    return code;
                }
            }
        }
        let mut full = None;
        if let (Some(dir), StepState::Ready) = (&self.opens_in, self.state.get()) {
            match self.conn.with_full_name(stmt, Some(dir)) {
                Ok(other) => full = other,
                Err((code, message)) => {
                    drop(guard);
                    return self.failed(code, Some(message));
                }
            }
        }
        if self.state.get() == StepState::Ready {
            match self.conn.exec_vtab_drop(self.text()) {
                Ok(true) => {
                    drop(guard);
                    self.state.set(StepState::Halted);
                    *self.result.borrow_mut() = LastError::default();
                    self.conn.set_error(SQLITE_DONE, None);
                    self.conn.settle();
                    return SQLITE_DONE;
                }
                Err((code, message)) => {
                    drop(guard);
                    return self.failed(code, message);
                }
                Ok(false) => {}
            }
            if let Some(iv) = self.conn.exec_incremental_vacuum(self.text()) {
                drop(guard);
                match iv {
                    Ok(0) => {
                        self.state.set(StepState::Halted);
                        *self.result.borrow_mut() = LastError::default();
                        self.conn.set_error(SQLITE_DONE, None);
                        self.conn.settle();
                        return SQLITE_DONE;
                    }
                    Ok(n) => {
                        *self.buffered.borrow_mut() = Some(BufferedRows {
                            rows: vec![Vec::new(); n],
                            cursor: 0,
                        });
                        self.state.set(StepState::Row);
                        *self.result.borrow_mut() = LastError::default();
                        self.conn.set_error(SQLITE_ROW, None);
                        self.conn.settle();
                        return SQLITE_ROW;
                    }
                    Err((code, message)) => return self.failed(code, message),
                }
            }
            match self.conn.exec_instead_of(self.text()) {
                Ok(true) => {
                    drop(guard);
                    self.state.set(StepState::Halted);
                    *self.result.borrow_mut() = LastError::default();
                    self.conn.set_error(SQLITE_DONE, None);
                    self.conn.settle();
                    return SQLITE_DONE;
                }
                Err((code, message)) => {
                    drop(guard);
                    return self.failed(code, message);
                }
                Ok(false) => {}
            }
            if let Err((code, message)) = self.conn.prepare_vacuum(self.text()) {
                drop(guard);
                return self.failed(code, message);
            }
        }
        let stmt = full.as_mut().unwrap_or(stmt);
        // The engine may prepare it again now.
        let engine = match self.state.get() {
            StepState::Ready => self.conn.engine(),
            _ if collations::any() => self.conn.engine(),
            _ => None,
        };
        let _preparing = engine.as_ref().map(dialect::preparing);
        let _level = Unsynced::new(&self.conn, writes(stmt, self.ends_tx));
        let mut begun = None;
        if let (Some(change), StepState::Ready) = (&self.change, self.state.get()) {
            match self.conn.begin_change(Some(change)) {
                Ok(b) => {
                    begun = b;
                    if let Err(e) = self.conn.keeps_collations(change, begun.as_ref()) {
                        drop(guard);
                        let failure = self.conn.error_in(e, self.text());
                        let (code, message) = match &begun {
                            Some(b) => self.conn.end_change(change, b, Err(failure.clone())),
                            None => Err(failure.clone()),
                        }
                        .err()
                        .unwrap_or(failure);
                        return self.failed(code, message);
                    }
                }
                Err((code, message)) => {
                    drop(guard);
                    return self.failed(code, Some(message));
                }
            }
        }
        let had_excl = self.conn.holds_exclusive.get();
        let rec_dml = if self.state.get() == StepState::Ready {
            match self.conn.pre_dml_recursive(self.text()) {
                Ok(r) => r,
                Err((code, message)) => {
                    if let (Some(change), Some(begun)) = (&self.change, begun) {
                        let _ = self.conn.end_change(change, &begun, Err((code, message.clone())));
                    }
                    drop(guard);
                    return self.failed(code, message);
                }
            }
        } else {
            None
        };
        if self.state.get() == StepState::Ready {
            self.conn.rules.clear_distinct_seen();
            if let Err((code, message)) = self
                .conn
                .check_access(self.text(), stmt.get_program().is_readonly())
            {
                if let Some(r) = rec_dml {
                    let _ = self.conn.post_dml_recursive(r, false);
                }
                if let (Some(change), Some(begun)) = (&self.change, begun) {
                    let _ = self.conn.end_change(change, &begun, Err((code, message.clone())));
                }
                drop(guard);
                self.conn.close_detached();
                return self.failed(code, message);
            }
        }
        let _busy = BusyGuard::new(&self.conn.busy);
        self.stepping.set(self.stepping.get() + 1);
        let query_mode = stmt.get_query_mode();
        let sort_plan = if self.state.get() == StepState::Ready
            && matches!(query_mode, tc::QueryMode::Normal)
        {
            self.sort.borrow().clone()
        } else {
            None
        };
        let reverse_unordered = self.state.get() == StepState::Ready
            && matches!(query_mode, tc::QueryMode::Normal)
            && sort_plan.is_none()
            && self.conn.reverse_unordered_on()
            && is_unordered_select(self.text());
        let buffer_explain = self.state.get() == StepState::Ready
            && matches!(
                query_mode,
                tc::QueryMode::Explain | tc::QueryMode::ExplainQueryPlan { .. }
            );
        let beside = self.conn.is_reading(0);
        let joined = self.joins(stmt).map(Joined::to);
        let outer = self.conn.rules.running.replace(true);
        let mut res = if buffer_explain || sort_plan.is_some() || reverse_unordered {
            let mut rows: Vec<Vec<tc::Value>> = Vec::new();
            let drain = loop {
                match step_blocking(stmt) {
                    Ok(true) => {
                        if let Some(row) = stmt.row() {
                            rows.push((0..row.len()).map(|i| row.get_value(i).clone()).collect());
                        }
                    }
                    Ok(false) => break Ok(()),
                    Err(e) => break Err(e),
                }
            };
            match drain {
                Ok(()) => {
                    let final_rows = if buffer_explain {
                        match query_mode {
                            tc::QueryMode::Explain => {
                                if let Some(engine) = self.conn.engine() {
                                    explain::normalize_explain(&engine, rows)
                                } else {
                                    rows
                                }
                            }
                            tc::QueryMode::ExplainQueryPlan { .. } => explain::normalize_eqp(rows),
                            tc::QueryMode::Normal => rows,
                        }
                    } else if let Some(plan) = &sort_plan {
                        sorter::sort_rows(
                            rows,
                            plan,
                            |name| self.conn.rules.collation(name),
                            || with_scope(|cx| cx.is_some_and(|c| c.has_exception())),
                        )
                    } else {
                        if reverse_unordered {
                            rows.reverse();
                        }
                        rows
                    };
                    if final_rows.is_empty() {
                        *self.buffered.borrow_mut() = None;
                        Ok(false)
                    } else {
                        *self.buffered.borrow_mut() = Some(BufferedRows {
                            rows: final_rows,
                            cursor: 0,
                        });
                        Ok(true)
                    }
                }
                Err(e) => Err(e),
            }
        } else {
            let ready = self.state.get() == StepState::Ready;
            let readings = &self.conn.rules.readings;
            let written = if ready {
                self.conn.beside_queries(stmt)
            } else {
                None
            };
            let mut res = if let Some(done) = written {
                done.map(|rows| {
                    let any = !rows.is_empty() && begun.is_none();
                    if any {
                        *self.buffered.borrow_mut() = Some(BufferedRows { rows, cursor: 0 });
                    }
                    any
                })
            } else {
                let res = if ready {
                    readings.begins(&self.reading, stmt);
                    self.conn.beside_rollback(self.text(), || {
                        self.conn.first_step(stmt, beside, Some(&self.reading))
                    })
                } else {
                    step_blocking(stmt)
                };
                if matches!(res, Ok(true)) {
                    if ready {
                        readings.begins(&self.reading, stmt);
                    }
                    self.reading.gives();
                } else {
                    readings.ends(&self.reading);
                }
                res
            };
            while begun.is_some() && matches!(res, Ok(true)) {
                // It has no rows for the caller, and its transaction ends here.
                res = step_blocking(stmt);
            }
            if let Err(ref err) = res {
                if self.state.get() == StepState::Ready
                    && is_integrity_pragma(self.text())
                    && (matches!(err, LimboError::Corrupt(_))
                        || err.sqlite_extended_result_code() & 0xff == SQLITE_CORRUPT)
                {
                    *self.buffered.borrow_mut() = Some(BufferedRows {
                        rows: vec![vec![tc::Value::build_text(err.to_string())]],
                        cursor: 0,
                    });
                    res = Ok(true);
                }
            }
            res
        };
        self.conn.rules.running.set(outer);
        if let Some(name) = collations::missed() {
            let _ = stmt.reset();
            res = Err(collations::unknown(&name));
        }
        drop(joined);
        self.stepping.set(self.stepping.get() - 1);
        self.conn.ran(stmt);
        if res.is_ok() {
            self.conn.note_attach_or_detach(self.text());
        } else if !had_excl && self.conn.holds_exclusive.get() && self.conn.get_autocommit() {
            self.conn.release_locks();
        }
        let mut res = res
            .map_err(|e| self.conn.error_in(e, self.text()))
            .and_then(|row| self.conn.convert_made(stmt, self.text()).map(|()| row));
        if let (Some(change), Some(begun)) = (&self.change, begun) {
            if res.is_err() {
                let _ = stmt.reset();
            }
            res = self.conn.end_change(change, &begun, res);
        }
        drop(guard);
        if self.opens_in.is_some() || starts_with_keyword(self.text(), b"detach") {
            self.conn.close_detached();
        }
        if let Some(r) = rec_dml {
            if let Err(err) = self.conn.post_dml_recursive(r, res.is_ok()) {
                res = Err(err);
            }
        }
        if matches!(res, Ok(false)) {
            self.conn.cleanup_autoincrement_backing(self.text());
            self.conn.sync_vtab_shadow(self.text());
            self.conn.maybe_auto_vacuum(self.text());
            self.closes();
            if is_begin_exclusive(self.text()) {
                if let Some(name) = &self.conn.shared {
                    if !self.conn.get_autocommit() {
                        set_shared_exclusive(name, std::ptr::from_ref(&*self.conn) as usize);
                    }
                }
            }
            if self.conn.kind == DbKind::File
                && !self.conn.get_autocommit()
                && !is_begin_tx(self.text())
                && !self.ends_tx
                && !self.conn.holds_tx_read.get()
            {
                self.conn.holds_tx_read.set(true);
                self.conn.add_rollback_reader();
            }
            self.conn.settle();
        }
        let rc = match res {
            Ok(true) => {
                self.opens();
                if self.conn.kind == DbKind::File
                    && !self.conn.get_autocommit()
                    && !self.conn.holds_tx_read.get()
                {
                    self.conn.holds_tx_read.set(true);
                    self.conn.add_rollback_reader();
                }
                self.state.set(StepState::Row);
                self.conn.set_error(SQLITE_ROW, None);
                SQLITE_ROW
            }
            Ok(false) => {
                self.state.set(StepState::Halted);
                *self.result.borrow_mut() = LastError::default();
                self.conn.set_error(SQLITE_DONE, None);
                SQLITE_DONE
            }
            Err((code, message)) => {
                self.closes();
                if let Some(conn) = self.conn.engine().filter(|conn| conn.get_auto_commit()) {
                    self.conn.keep_reading(&conn);
                }
                self.failed(code, message)
            }
        };
        if self.stepping.get() == 0 && self.finalize_pending.get() {
            self.finalize();
        }
        rc
    }

    /// Ends the current run with an error.
    fn failed(&self, code: i32, message: Option<Vec<u8>>) -> i32 {
        self.state.set(StepState::Halted);
        *self.result.borrow_mut() = LastError {
            code,
            message: message.clone(),
        };
        self.conn.set_error(code, message);
        code
    }

    /// Ends the current run (`sqlite3VdbeReset`): the outcome of the run
    /// becomes the connection's last error and is returned.
    fn end_run(&self) -> i32 {
        if self.state.get() == StepState::Ready {
            return SQLITE_OK;
        }
        let last = std::mem::take(&mut *self.result.borrow_mut());
        let rc = last.code;
        self.conn.set_error(last.code, last.message);
        self.state.set(StepState::Ready);
        rc
    }

    /// The engine's connection when the statement must not end the transaction
    /// it runs in: another query is open, or it began before the `BEGIN` of the
    /// application. The engine would end that one, with what it wrote.
    fn joins(&self, stmt: &tc::Statement) -> Option<Arc<tc::Connection>> {
        if self.implicit.get() && !self.conn.get_autocommit() {
            return self.conn.engine();
        }
        self.conn.joins(stmt, u32::from(self.holds_read.get()))
    }

    /// Notes that the query is open.
    fn opens(&self) {
        if !self.holds_read.replace(true) {
            self.implicit.set(self.conn.get_autocommit());
            self.conn.open.set(self.conn.open.get() + 1);
            self.conn.add_rollback_reader();
            let stmt = self.stmt.borrow();
            let reads = stmt.iter().flat_map(databases);
            let reads = reads.fold(0, |all, (db, _)| all | database_bit(db));
            self.reads.set(reads);
            self.conn.reading.borrow_mut().push(reads);
        }
    }

    /// Notes that the query, if it was open, isn't any more.
    fn closes(&self) {
        if self.holds_read.replace(false) {
            self.implicit.set(false);
            self.conn.open.set(self.conn.open.get() - 1);
            self.conn.remove_rollback_reader();
            self.conn.stops_reading(self.reads.take());
        }
    }

    /// `sqlite3_reset()`.
    pub fn reset(&self) -> i32 {
        if self.is_null() {
            return SQLITE_OK;
        }
        if self.stepping.get() > 0 {
            return SQLITE_MISUSE;
        }
        let _busy = BusyGuard::new(&self.conn.busy);
        *self.buffered.borrow_mut() = None;
        self.conn.rules.readings.ends(&self.reading);
        let res = self.with(|stmt| {
            let _joined = self.joins(stmt).map(Joined::to);
            panics::call(|| stmt.reset())
        });
        self.closes();
        let Some(res) = res else {
            return SQLITE_MISUSE;
        };
        let rc = self.end_run();
        self.conn.settle();
        match res {
            Err(err) if rc == SQLITE_OK => self.conn.fail(err),
            Ok(()) | Err(_) => rc,
        }
    }

    /// `sqlite3_finalize()`; the statement becomes NULL.
    pub fn finalize(&self) {
        if self.is_null() {
            return;
        }
        if self.stepping.get() > 0 {
            self.finalize_pending.set(true);
            return;
        }
        let Ok(mut guard) = self.stmt.try_borrow_mut() else {
            self.finalize_pending.set(true);
            return;
        };
        let stmt = guard.take();
        drop(guard);
        self.conn.rules.readings.ends(&self.reading);
        *self.buffered.borrow_mut() = None;
        self.finalize_pending.set(false);
        if let Some(mut stmt) = stmt {
            let _busy = BusyGuard::new(&self.conn.busy);
            let joined = self.joins(&stmt).map(Joined::to);
            let _ = panics::caught(|| {
                stmt.reset_best_effort();
                drop(stmt);
            });
            drop(joined);
            self.closes();
            self.end_run();
            self.conn.settle();
            self.conn.live.set(self.conn.live.get().saturating_sub(1));
        }
    }

    /// `sqlite3_clear_bindings()`.
    pub fn clear_bindings(&self) -> i32 {
        self.with(tc::Statement::clear_bindings)
            .map_or(SQLITE_MISUSE, |()| SQLITE_OK)
    }

    /// Binds `value` to parameter `idx` (`vdbeUnbind` checks included).
    fn bind(&self, idx: i64, value: tc::Value) -> i32 {
        if self.is_null() {
            return SQLITE_MISUSE;
        }
        if self.state.get() != StepState::Ready {
            self.conn.set_error(SQLITE_MISUSE, None);
            return SQLITE_MISUSE;
        }
        let count = self.bind_parameter_count();
        #[allow(clippy::cast_possible_truncation)]
        let idx = idx as c_int;
        let Some(index) = usize::try_from(idx)
            .ok()
            .filter(|&i| i <= usize::try_from(count).unwrap_or(0))
            .and_then(NonZero::new)
        else {
            self.conn.set_error(SQLITE_RANGE, None);
            return SQLITE_RANGE;
        };
        match self.with(|s| s.bind_at(index, value)) {
            Some(Ok(())) => SQLITE_OK,
            Some(Err(err)) => self.conn.fail(err),
            None => SQLITE_MISUSE,
        }
    }

    /// `sqlite3_bind_null()`.
    pub fn bind_null(&self, idx: i64) -> i32 {
        self.bind(idx, tc::Value::Null)
    }

    /// `sqlite3_bind_int64()`.
    pub fn bind_int(&self, idx: i64, v: i64) -> i32 {
        self.bind(idx, tc::Value::from_i64(v))
    }

    /// `sqlite3_bind_double()`.
    pub fn bind_double(&self, idx: i64, v: f64) -> i32 {
        self.bind(idx, tc::Value::Numeric(Numeric::Float(tc::Double::new(v))))
    }

    /// `sqlite3_bind_text(..., SQLITE_TRANSIENT)`.
    pub fn bind_text(&self, idx: i64, v: &[u8]) -> i32 {
        self.bind(idx, text_value(v))
    }

    /// `sqlite3_bind_blob(..., SQLITE_TRANSIENT)`.
    pub fn bind_blob(&self, idx: i64, v: &[u8]) -> i32 {
        if let Ok(value) = tc::Value::from_slice(v) {
            self.bind(idx, value)
        } else {
            self.conn.set_error(SQLITE_NOMEM, None);
            SQLITE_NOMEM
        }
    }

    /// `sqlite3_bind_parameter_count()`.
    pub fn bind_parameter_count(&self) -> i32 {
        self.with(|s| c_int::try_from(s.parameters_count()).unwrap_or(c_int::MAX))
            .unwrap_or(0)
    }

    /// `sqlite3_bind_parameter_index()` (0 when unknown).
    pub fn bind_parameter_index(&self, name: &[u8]) -> i32 {
        let name = text_of(until_nul(name));
        self.with(|s| {
            s.parameter_index(&name)
                .map_or(0, |i| c_int::try_from(i.get()).unwrap_or(0))
        })
        .unwrap_or(0)
    }

    /// `sqlite3_column_count()`.
    pub fn column_count(&self) -> i32 {
        self.with(|s| c_int::try_from(s.num_columns()).unwrap_or(c_int::MAX))
            .unwrap_or(0)
    }

    /// `sqlite3_data_count()`.
    pub fn data_count(&self) -> i32 {
        if self.state.get() == StepState::Row {
            self.column_count()
        } else {
            0
        }
    }

    /// `sqlite3_column_type()` (`SQLITE_NULL` out of range).
    pub fn column_type(&self, col: i32) -> i32 {
        self.with_value(col, |v| match v {
            tc::Value::Null => SQLITE_NULL,
            tc::Value::Numeric(Numeric::Integer(_)) => SQLITE_INTEGER,
            tc::Value::Numeric(Numeric::Float(_)) => SQLITE_FLOAT,
            tc::Value::Text(_) => SQLITE_TEXT,
            tc::Value::Blob(_) => SQLITE_BLOB,
        })
        .unwrap_or(SQLITE_NULL)
    }

    /// `sqlite3_column_int64()`.
    pub fn column_int64(&self, col: i32) -> i64 {
        self.with_value(col, |v| match v {
            tc::Value::Numeric(n) => numeric_int(*n),
            tc::Value::Text(t) => numeric_int(Numeric::from(t.as_str())),
            tc::Value::Blob(b) => numeric_int(Numeric::from(&*String::from_utf8_lossy(b))),
            tc::Value::Null => 0,
        })
        .unwrap_or(0)
    }

    /// `sqlite3_column_double()`.
    pub fn column_double(&self, col: i32) -> f64 {
        self.with_value(col, |v| match v {
            tc::Value::Numeric(n) => numeric_float(*n),
            tc::Value::Text(t) => numeric_float(Numeric::from(t.as_str())),
            tc::Value::Blob(b) => numeric_float(Numeric::from(&*String::from_utf8_lossy(b))),
            tc::Value::Null => 0.0,
        })
        .unwrap_or(0.0)
    }

    /// `sqlite3_column_text()` + `sqlite3_column_bytes()` (`None` for a NULL
    /// pointer).
    pub fn column_text(&self, col: i32) -> Option<Vec<u8>> {
        self.with_value(col, |v| match v {
            tc::Value::Null => None,
            tc::Value::Text(t) => Some(crate::rawtext::decode_str(t.as_str()).into_owned()),
            tc::Value::Blob(b) => Some(b.clone()),
            tc::Value::Numeric(_) => Some(v.to_string().into_bytes()),
        })
        .flatten()
    }

    /// `sqlite3_column_blob()` + `sqlite3_column_bytes()` (`None` for a NULL
    /// pointer, which includes zero-length BLOBs).
    pub fn column_blob(&self, col: i32) -> Option<Vec<u8>> {
        self.with_value(col, |v| {
            let bytes = match v {
                tc::Value::Null => return None,
                tc::Value::Text(t) => crate::rawtext::decode_str(t.as_str()).into_owned(),
                tc::Value::Blob(b) => b.clone(),
                tc::Value::Numeric(_) => v.to_string().into_bytes(),
            };
            (!bytes.is_empty()).then_some(bytes)
        })
        .flatten()
    }

    /// The column number `col` names, if it is in range.
    fn column_index(&self, col: i32) -> Option<usize> {
        let col = usize::try_from(col).ok()?;
        (col < usize::try_from(self.column_count()).unwrap_or(0)).then_some(col)
    }

    /// `sqlite3_column_name()`.
    pub fn column_name(&self, col: i32) -> Option<Vec<u8>> {
        let col = self.column_index(col)?;
        let name = self.with(|s| s.get_column_name(col).as_bytes().to_vec())?;
        if name == b"busy_timeout" && starts_with_keyword(self.text(), b"pragma") {
            return Some(b"timeout".to_vec());
        }
        Some(name)
    }

    /// `sqlite3_column_decltype()`.
    pub fn column_decltype(&self, col: i32) -> Option<Vec<u8>> {
        let col = self.column_index(col)?;
        if self.isexplain() != 0 {
            return None;
        }
        self.with(|s| self.decltype(s, col))
            .flatten()
            .or_else(|| self.of_query(col, |s| self.decltype(s, 0)))
            .map(String::into_bytes)
    }

    /// The type of a column as its table has it. The engine writes the
    /// parentheses anew: `DECIMAL(10, 2)` has its blank from the table's text.
    fn decltype(&self, s: &tc::Statement, col: usize) -> Option<String> {
        let kind = s.get_column_decltype(col)?;
        let written = || {
            let origin = s.get_column_origin(col)?;
            let conn = self.conn.engine()?;
            let database = compat::quoted(&origin.database);
            let sql = pragmas::table_text(&conn, &database, &origin.table).ok()?;
            let mut all = texts::types(&sql).into_iter();
            let own = |n: &str| n.eq_ignore_ascii_case(&origin.column);
            all.find(|(name, _)| own(name)).map(|(_, kind)| kind)
        };
        let own = kind.contains(',').then(written).flatten();
        Some(own.filter(|k| !k.is_empty()).unwrap_or(kind))
    }

    /// `sqlite3_column_table_name()`.
    pub fn column_table_name(&self, col: i32) -> Option<Vec<u8>> {
        /// The engine has one name for the tables of all schemas.
        fn name(s: &tc::Statement, col: usize) -> Option<Vec<u8>> {
            let name = s.get_column_table_name(col)?;
            if name != "sqlite_schema" {
                return Some(name.as_bytes().to_vec());
            }
            let temp = s
                .get_column_origin(col)
                .is_some_and(|o| o.database == "temp");
            let name = if temp {
                "sqlite_temp_master"
            } else {
                "sqlite_master"
            };
            Some(name.as_bytes().to_vec())
        }
        let col = self.column_index(col)?;
        if starts_with_keyword(self.text(), b"pragma") {
            // Its rows are of a query that stands for it.
            return None;
        }
        self.with(|s| name(s, col))
            .flatten()
            .or_else(|| self.of_query(col, |s| name(s, 0)))
    }

    /// What `f` says of the first column of the query column `col` is, as in
    /// `SELECT (SELECT a FROM t)`: `SQLite` takes its origin from there.
    fn of_query<R>(&self, col: usize, f: impl FnOnce(&tc::Statement) -> Option<R>) -> Option<R> {
        if !self.sql.contains(&b'(') || self.isexplain() != 0 {
            return None;
        }
        let query = rewrite::scalar_query(std::str::from_utf8(self.text()).ok()?, col)?;
        let conn = self.conn.engine()?;
        let _preparing = dialect::preparing(&conn);
        f(&panics::call(|| conn.prepare(query)).ok()?)
    }

    /// `sqlite3_sql()`.
    pub fn sql(&self) -> Vec<u8> {
        if self.is_null() {
            return Vec::new();
        }
        self.sql.to_vec()
    }

    /// `sqlite3_expanded_sql()`: the text as given, with the bound values in
    /// place of the parameters. The engine expands its trimmed copy, so the
    /// whitespace around it comes from the text as given.
    pub fn expanded_sql(&self) -> Vec<u8> {
        self.with(|s| {
            // As [`in_order`] and [`without_index`] left it.
            let given = |sql: &str| {
                let end = sql.strip_suffix(';').unwrap_or(sql);
                let one = end.strip_suffix(joins::MARK);
                let one = one.map(|s| s.strip_suffix(';').unwrap_or(s));
                let two = one.unwrap_or(end).strip_suffix(collations::MARK);
                two.or(one).unwrap_or(sql).to_string()
            };
            let expanded = given(&turso_sqlite::expanded_sql(s));
            let trimmed = given(s.get_sql());
            match std::str::from_utf8(self.text())
                .ok()
                .and_then(|raw| raw.find(&trimmed).map(|at| (raw, at)))
            {
                Some((raw, at)) => {
                    let mut out = raw.as_bytes()[..at].to_vec();
                    out.extend_from_slice(expanded.as_bytes());
                    out.extend_from_slice(&raw.as_bytes()[at + trimmed.len()..]);
                    out
                }
                None => expanded.into_bytes(),
            }
        })
        .unwrap_or_default()
    }

    /// `sqlite3_stmt_readonly()`.
    pub fn readonly(&self) -> bool {
        if starts_with_keyword(self.text(), b"vacuum") {
            let name = compat::vacuumed(self.text(), &compat::tokens(self.text()));
            return name.is_some_and(|n| n.eq_ignore_ascii_case("temp"));
        }
        if self.journal.is_some() {
            return false;
        }
        self.with(|s| s.get_program().is_readonly()).unwrap_or(true)
    }

    /// `sqlite3_stmt_busy()`.
    pub fn busy(&self) -> bool {
        !self.is_null() && self.state.get() == StepState::Row
    }

    /// `sqlite3_stmt_isexplain()`.
    pub fn isexplain(&self) -> i32 {
        self.with(|s| match s.get_query_mode() {
            tc::QueryMode::Normal => 0,
            tc::QueryMode::Explain => 1,
            tc::QueryMode::ExplainQueryPlan { .. } => 2,
        })
        .unwrap_or(0)
    }

    /// `sqlite3_stmt_explain()`: the statement is prepared again in `mode`
    /// (0 as written, 1 `EXPLAIN`, 2 `EXPLAIN QUERY PLAN`) and keeps its
    /// bindings, as `sqlite3Reprepare()` does; an `EXPLAIN` the text starts
    /// with no longer counts, as the parser ignores it when re-preparing. The
    /// engine fixes the mode of a statement when it prepares it, so the text
    /// prepared again starts with the keywords of the mode. Only a statement
    /// that is not running may change (`SQLITE_BUSY`).
    pub fn explain(&self, mode: i32) -> i32 {
        if self.is_null() {
            return SQLITE_MISUSE;
        }
        if mode == self.isexplain() {
            return SQLITE_OK;
        }
        if !(0..=2).contains(&mode) {
            return SQLITE_ERROR;
        }
        if self.state.get() != StepState::Ready || self.stepping.get() > 0 {
            return SQLITE_BUSY;
        }
        match self.prepare_again(mode) {
            Ok(()) => SQLITE_OK,
            Err(code) => code,
        }
    }

    /// `sqlite3_errcode(sqlite3_db_handle(stmt))`.
    pub fn db_errcode(&self) -> i32 {
        if self.is_null() {
            return errcode_null();
        }
        self.conn.errcode()
    }

    /// `sqlite3_errmsg(sqlite3_db_handle(stmt))`.
    pub fn db_errmsg(&self) -> Vec<u8> {
        if self.is_null() {
            return errmsg_null();
        }
        self.conn.errmsg()
    }
}

impl Drop for RawStatement {
    fn drop(&mut self) {
        self.conn.rules.readings.ends(&self.reading);
        if let Some(stmt) = self.stmt.get_mut().take() {
            if engine_tls_alive() {
                let joined = self.joins(&stmt).map(Joined::to);
                let _ = panics::caught(|| drop(stmt));
                drop(joined);
                self.closes();
                self.conn.settle();
            } else {
                std::mem::forget(stmt);
            }
            self.conn.live.set(self.conn.live.get().saturating_sub(1));
        }
    }
}

/// `sqlite3VdbeIntValue()` of a number: a REAL is truncated toward zero,
/// saturating (`doubleToInt64`).
#[allow(clippy::cast_possible_truncation)]
fn numeric_int(n: Numeric) -> i64 {
    match n {
        Numeric::Integer(i) => i,
        Numeric::Float(f) => f64::from(f) as i64,
    }
}

/// `sqlite3VdbeRealValue()` of a number.
#[allow(clippy::cast_precision_loss)]
fn numeric_float(n: Numeric) -> f64 {
    match n {
        Numeric::Integer(i) => i as f64,
        Numeric::Float(f) => f64::from(f),
    }
}

/// An open BLOB handle.
pub(crate) struct RawBlob {
    blob: RefCell<Option<tc::Blob>>,
    conn: Rc<Connection>,
}

impl std::fmt::Debug for RawBlob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RawBlob")
            .field("open", &self.blob.borrow().is_some())
            .finish_non_exhaustive()
    }
}

impl RawBlob {
    /// `sqlite3_blob_bytes()`.
    pub fn bytes(&self) -> usize {
        self.blob.borrow().as_ref().map_or(0, tc::Blob::bytes)
    }

    /// `sqlite3_blob_read(blob, buf, len, offset)`.
    pub fn read(&self, buf: &mut [u8], offset: usize) -> i32 {
        let mut guard = self.blob.borrow_mut();
        let Some(blob) = guard.as_mut() else {
            return SQLITE_MISUSE;
        };
        if offset
            .checked_add(buf.len())
            .is_none_or(|end| end > blob.bytes())
        {
            self.conn.set_error(SQLITE_ERROR, None);
            return SQLITE_ERROR;
        }
        match panics::call(|| blob.read(offset, buf)) {
            Ok(()) => SQLITE_OK,
            Err(err) => self.conn.fail(err),
        }
    }

    /// `sqlite3_blob_write(blob, buf, len, offset)`.
    pub fn write(&self, buf: &[u8], offset: usize) -> i32 {
        let mut guard = self.blob.borrow_mut();
        let Some(blob) = guard.as_mut() else {
            return SQLITE_MISUSE;
        };
        if offset
            .checked_add(buf.len())
            .is_none_or(|end| end > blob.bytes())
        {
            self.conn.set_error(SQLITE_ERROR, None);
            return SQLITE_ERROR;
        }
        // It writes into the page as it was when it was opened.
        if self
            .conn
            .engine()
            .is_some_and(|conn| self.conn.is_outdated(&conn))
        {
            self.conn.set_error(SQLITE_BUSY, None);
            return SQLITE_BUSY;
        }
        match panics::call(|| blob.write(offset, buf)) {
            Ok(()) => SQLITE_OK,
            Err(err) => self.conn.fail(err),
        }
    }

    /// `sqlite3_blob_close()`.
    pub fn close(&self) {
        let blob = self.blob.borrow_mut().take();
        if let Some(blob) = blob {
            if engine_tls_alive() {
                let _ = panics::caught(|| blob.close());
            } else {
                std::mem::forget(blob);
            }
            self.conn.stops_reading(database_bit(tc::MAIN_DB_ID));
            self.conn.live.set(self.conn.live.get().saturating_sub(1));
        }
    }
}

impl Drop for RawBlob {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> Rc<Connection> {
        Connection::open(b":memory:", 0x2 | SQLITE_OPEN_CREATE).expect("open")
    }

    fn mode_of(db: &Rc<Connection>, sql: &str) -> Result<Vec<u8>, i32> {
        let s = db.prepare(sql.as_bytes())?;
        match s.step() {
            SQLITE_ROW => Ok(s.column_text(0).unwrap_or_default()),
            rc => Err(rc),
        }
    }

    /// The rows of a query, their columns joined with commas.
    fn rows_of(db: &Rc<Connection>, sql: &str) -> String {
        let s = db.prepare(sql.as_bytes()).expect(sql);
        let mut rows = Vec::new();
        while s.step() == SQLITE_ROW {
            let columns = (0..s.column_count()).map(|i| s.column_text(i));
            let texts: Vec<String> = columns
                .map(|c| c.map_or("-".into(), |c| c.escape_ascii().to_string()))
                .collect();
            rows.push(texts.join(","));
        }
        assert_eq!(db.errcode(), SQLITE_DONE, "{sql}");
        rows.join(" ")
    }

    /// What a process knew of the log when it was killed is no part of another
    /// database that got the number of its file.
    #[test]
    fn what_a_killed_process_knew_of_the_log_is_forgotten() {
        let name = format!("php_sqlite_left_{}.db", std::process::id());
        let path = std::env::temp_dir().join(name);
        let name = path.to_string_lossy().into_owned();
        let open = |flags| Connection::open(name.as_bytes(), flags).expect("open");
        let run = |db: &Rc<Connection>, sql: &str| assert_eq!(db.exec(sql.as_bytes()), Ok(()));
        let old = open(0x6);
        run(&old, "pragma page_size = 1024; create table old(a)");
        run(&old, "begin; insert into old values(1)");
        let tshm = disk::tshm_path(&path).expect("a name");
        let left = std::fs::read(&tshm).expect("a file");
        run(&old, "rollback");
        drop(old);
        std::fs::write(&path, b"").expect("emptied");
        std::fs::write(&tshm, &left).expect("left");

        let new = open(0x6);
        run(&new, "pragma page_size = 4096; create table t(a)");
        run(&new, "insert into t values(1), (2)");
        drop(new);
        // Nor of one that is only read.
        std::fs::write(&tshm, &left).expect("left");
        let read = open(SQLITE_OPEN_READONLY);
        assert_eq!(rows_of(&read, "select a from t"), "1 2");
        assert_eq!(rows_of(&read, "pragma integrity_check"), "ok");
        drop(read);
        let _ = std::fs::remove_file(&path);
        assert!(!tshm.exists());
    }

    /// The file is `SQLite`'s: two indexes of `t` and the key of `w`, a table
    /// without rowid, name a collation the columns don't have.
    #[test]
    fn what_is_sorted_by_another_collation_is_not_written() {
        struct Ci;
        impl CollationFunction for Ci {
            fn compare(&self, a: &[u8], b: &[u8]) -> i32 {
                a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()) as i32
            }
        }
        let own = include_bytes!("../tests/gaps/collation_in_indexes.db");
        let name = format!("collation_in_indexes_{}.db", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, own).unwrap();
        let file = path.to_str().unwrap().as_bytes();
        let db = Connection::open(file, 0x2).unwrap();
        db.create_collation(b"ci", Some(Box::new(Ci)));
        assert_eq!(rows_of(&db, "SELECT count(*) FROM t"), "5");
        let read_only = "can only be read: its index";
        let changes = "is not possible in this database: the";
        for (sql, why) in [
            ("INSERT INTO t(a) VALUES ('d')", read_only),
            ("REPLACE INTO t(id, a) VALUES (1, 'd')", read_only),
            ("UPDATE t SET a = 'd' WHERE id = 1", read_only),
            ("DELETE FROM t WHERE id = 1", read_only),
            ("REINDEX", read_only),
            ("PRAGMA integrity_check", read_only),
            ("VACUUM", changes),
            ("ALTER TABLE u ADD COLUMN z", changes),
            ("SELECT * FROM w", "table w can't be used: its PRIMARY KEY"),
            (
                "INSERT INTO w VALUES ('d', 1)",
                "table w can't be used: its PRIMARY KEY",
            ),
            (
                "CREATE INDEX j ON t(a COLLATE ci)",
                "not supported in indexes",
            ),
            (
                "CREATE TABLE v(a, PRIMARY KEY (a COLLATE NOCASE)) WITHOUT ROWID",
                "is not supported",
            ),
            (
                "CREATE TABLE v(a, UNIQUE (a), UNIQUE (a COLLATE NOCASE))",
                "two keys that differ only by collation is not supported",
            ),
        ] {
            let rc = db
                .prepare(sql.as_bytes())
                .map_or_else(|rc| rc, |s| s.step());
            assert_eq!(rc, SQLITE_ERROR, "{sql}");
            let message = String::from_utf8_lossy(&db.errmsg()).into_owned();
            assert!(message.contains(why), "{sql}: {message}");
            // Nothing of it is left open.
            assert!(db.get_autocommit(), "{sql}");
        }
        assert_eq!(std::fs::read(&path).unwrap(), own);
        for sql in [
            "DROP INDEX i",
            "DROP INDEX k",
            "INSERT INTO t(a) VALUES ('d')",
        ] {
            assert_eq!(
                db.prepare(sql.as_bytes()).unwrap().step(),
                SQLITE_DONE,
                "{sql}"
            );
        }
        assert_eq!(rows_of(&db, "SELECT count(*) FROM t"), "6");
        // Without the collation the index of UNIQUE (b, a COLLATE ci) is left
        // alone; what has to compare by it fails.
        drop(db);
        let db = Connection::open(file, 0x2).unwrap();
        let sql = "SELECT id FROM t WHERE a = 'd'";
        let query = db.prepare(sql.as_bytes()).unwrap();
        assert_eq!(query.step(), SQLITE_ROW);
        assert_eq!(query.expanded_sql(), sql.as_bytes());
        drop(query);
        assert_eq!(rows_of(&db, "SELECT id FROM t WHERE b = 'x'"), "1 4");
        for sql in [
            "SELECT count(*) FROM t",
            "SELECT id FROM t ORDER BY a COLLATE ci",
            "DELETE FROM t WHERE id = 1",
            "UPDATE t SET b = 'y'",
        ] {
            assert!(db.prepare(sql.as_bytes()).is_err(), "{sql}");
            let message = String::from_utf8_lossy(&db.errmsg()).into_owned();
            assert_eq!(message, "no such collation sequence: ci", "{sql}");
        }
        drop(db);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    }

    #[test]
    fn joins_without_an_index_keep_the_order_of_the_first_table() {
        let db = open();
        db.exec(
            b"create table a(id integer primary key, k); create table b(id integer primary key, k);
              insert into a(k) values(3), (1), (2), (9), (null), (1);
              insert into b(k) values(1), (2), (null), (1), (3);",
        )
        .expect("tables");
        for (from, want) in [
            (
                "a left join b on a.k = b.k",
                "1,5 2,1 2,4 3,2 4,- 5,- 6,1 6,4",
            ),
            (
                "a left join b on (b.k = a.k)",
                "1,5 2,1 2,4 3,2 4,- 5,- 6,1 6,4",
            ),
            ("a join b on a.k = b.k and b.id > 1", "3,2 2,4 6,4 1,5"),
            (
                "a, b where a.k = b.k -- no index",
                "1,5 2,1 2,4 3,2 6,1 6,4",
            ),
        ] {
            let sql = format!("select a.id, b.id from {from}");
            assert_eq!(rows_of(&db, &sql), want, "{sql}");
            let s = db.prepare(sql.as_bytes()).expect("prepare");
            assert_eq!(s.sql(), sql.as_bytes());
            assert_eq!(s.expanded_sql(), sql.as_bytes());
        }
        let others = "select id from a where not exists (select 1 from b where b.k = a.k)";
        assert_eq!(rows_of(&db, others), "4 5");
        assert_eq!(
            rows_of(&db, "select count(*) from a full join b on a.k = b.k"),
            "9"
        );
    }

    #[test]
    fn casts_to_text_keep_bytes_where_no_sql_reads_them() {
        struct Same;
        impl ScalarFunction for Same {
            fn call(&self, args: Vec<ArgValue>) -> FnResult {
                let same = matches!(&args[..], [ArgValue::Text(a), ArgValue::Text(b)] if a == b);
                FnResult::Int(i64::from(same))
            }
        }
        let db = open();
        db.exec(b"create table t(id integer primary key, b, c integer)")
            .expect("table");
        db.exec(b"insert into t(b, c) values(cast(x'61ff' as text), cast('12' as text))")
            .expect("row");
        for name in [&b"regexp"[..], b"glob"] {
            let made = db.create_function(name, 2, 0, Some(UserFunction::Scalar(Box::new(Same))));
            assert_eq!(made, SQLITE_OK);
        }
        for (sql, want) in [
            (
                "select cast(x'ff' as text) regexp cast(x'ff' as text), cast(x'fe' as text) not glob cast(x'ff' as text)",
                "1,1",
            ),
            (
                "select cast(x'ff62' as text), hex(cast(x'e9' as varchar(3)))",
                "\\xffb,E9",
            ),
            ("select b, c, typeof(c) from t", "a\\xff,12,integer"),
            (
                "select typeof(cast(12 as text)), length(cast(x'c3a9ff' as text))",
                "text,2",
            ),
            ("select cast(id as text) as t from t where t = 1", "1"),
            (
                "select cast(id as text) from t where cast(id as text) = 1",
                "1",
            ),
            (
                "select cast(b as text) from t union select 'a' order by 1",
                "a a\\xff",
            ),
        ] {
            assert_eq!(rows_of(&db, sql), want, "{sql}");
        }
    }

    #[test]
    fn journal_pragmas_are_recognised_as_sqlite_parses_them() {
        let p = |m: Option<&str>| JournalPragma {
            schema: None,
            mode: m.map(str::to_string),
        };
        assert_eq!(journal_pragma(b"PRAGMA journal_mode"), Some(p(None)));
        assert_eq!(
            journal_pragma(b" /* c */ pragma Journal_Mode = 'WAL'; select 1"),
            Some(p(Some("WAL")))
        );
        assert_eq!(
            journal_pragma(b"PRAGMA journal_mode(\"delete\")"),
            Some(p(Some("delete")))
        );
        assert_eq!(
            journal_pragma(b"PRAGMA main.journal_mode=off").map(|j| j.schema),
            Some(Some("main".to_string()))
        );
        assert_eq!(journal_pragma(b"PRAGMA aux.journal_mode"), None);
        assert_eq!(journal_pragma(b"PRAGMA journal_size_limit"), None);
        assert_eq!(journal_pragma(b"SELECT 1"), None);
        assert_eq!(journal_mode_named(Some("w")), Some(JOURNAL_WAL));
        assert_eq!(journal_mode_named(Some("")), Some(JOURNAL_DELETE));
        assert_eq!(journal_mode_named(Some("PERS")), Some(1));
        assert_eq!(journal_mode_named(Some("wall")), None);
        assert_eq!(journal_mode_named(None), None);
    }

    #[test]
    fn sql_of_other_bytes_keeps_them_and_its_positions() {
        let sql = b"select 'a''\xe9', \"\xe9\" -- '\xe9\n; select 'b'";
        let (text, map) = engine_sql(sql, true);
        assert_eq!(
            text,
            "select 'a''\u{f00e9}', \"\u{fffd}\" -- '\u{fffd}\n; select 'b'"
        );
        let next = text.find("; select").expect("second statement") + 1;
        assert_eq!(&sql[sql_position(&map, next)..], b" select 'b'");
        let (text, _) = engine_sql(b"select 1 as '\xe9'", false);
        assert_eq!(text, "select 1 as '\u{fffd}'");
        // A string that is not closed is left for the engine to refuse.
        assert_eq!(engine_sql(b"select '\xe9", true).0, "select '\u{fffd}");
    }

    #[test]
    fn a_file_database_closes_as_sqlite_leaves_it() {
        let dir = std::env::temp_dir().join(format!("ffi_journal_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("j.db");
        let name = path.to_string_lossy().into_owned();
        let db = Connection::open(name.as_bytes(), 0x2 | SQLITE_OPEN_CREATE).expect("open");
        assert_eq!(
            db.exec(b"CREATE TABLE t(a); INSERT INTO t VALUES (1)"),
            Ok(())
        );
        assert_eq!(mode_of(&db, "PRAGMA journal_mode"), Ok(b"delete".to_vec()));
        assert_eq!(db.close(), SQLITE_OK);
        let header = std::fs::read(&path).expect("read");
        assert_eq!(&header[18..20], &[1, 1]);
        assert!(!sibling(&path, "-wal").exists());
        assert_eq!(
            std::fs::metadata(&path).expect("stat").permissions().mode() & 0o022,
            0
        );
        let db = Connection::open(name.as_bytes(), 0x2).expect("reopen");
        assert_eq!(mode_of(&db, "PRAGMA journal_mode=WAL"), Ok(b"wal".to_vec()));
        assert_eq!(db.exec(b"BEGIN"), Ok(()));
        assert_eq!(
            mode_of(&db, "PRAGMA journal_mode=delete"),
            Err(SQLITE_ERROR)
        );
        assert_eq!(
            db.errmsg(),
            b"cannot change out of wal mode from within a transaction"
        );
        assert_eq!(db.exec(b"COMMIT"), Ok(()));
        assert_eq!(db.close(), SQLITE_OK);
        assert_eq!(&std::fs::read(&path).expect("read")[18..20], &[2, 2]);
        assert!(!sibling(&path, "-wal").exists());
        let db = Connection::open(name.as_bytes(), 0x2).expect("reopen");
        assert_eq!(mode_of(&db, "PRAGMA journal_mode"), Ok(b"wal".to_vec()));
        assert_eq!(db.close(), SQLITE_OK);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A `journal_mode` pragma naming no schema sets `temp` only once it is
    /// open: a pragma naming it opens it, as a temporary table does
    /// (php8.5's output for `new SQLite3("")`).
    #[test]
    fn a_pragma_without_schema_sets_temp_once_it_is_open() {
        let db = Connection::open(b"", 0x2 | SQLITE_OPEN_CREATE).expect("open");
        let modes: Vec<Vec<u8>> = [
            "PRAGMA journal_mode=persist",
            "PRAGMA temp.journal_mode",
            "PRAGMA journal_mode=truncate",
            "PRAGMA temp.journal_mode",
        ]
        .iter()
        .map(|q| mode_of(&db, q).expect("pragma"))
        .collect();
        assert_eq!(
            modes,
            [&b"persist"[..], b"delete", b"truncate", b"truncate"]
        );
        let db = Connection::open(b"", 0x2 | SQLITE_OPEN_CREATE).expect("open");
        assert_eq!(db.exec(b"CREATE TEMP TABLE x(a)"), Ok(()));
        assert_eq!(
            mode_of(&db, "PRAGMA journal_mode=persist"),
            Ok(b"persist".to_vec())
        );
        assert_eq!(
            mode_of(&db, "PRAGMA temp.journal_mode"),
            Ok(b"persist".to_vec())
        );
    }

    /// The header of the file the engine left (C's a.db differs from it in
    /// bytes 18, 19, 27, 48 to 51 and 92 to 99).
    #[test]
    fn the_header_is_made_sqlite_s() {
        let mut h = [0u8; 100];
        h[..16].copy_from_slice(DB_MAGIC);
        h[16..18].copy_from_slice(&4096u16.to_be_bytes());
        h[18] = 2;
        h[19] = 2;
        h[24..28].copy_from_slice(&1u32.to_be_bytes());
        h[28..32].copy_from_slice(&2u32.to_be_bytes());
        h[48..52].copy_from_slice(&(-2000i32).to_be_bytes());
        h[92..96].copy_from_slice(&3_047_000u32.to_be_bytes());
        h[96..100].copy_from_slice(&3_047_000u32.to_be_bytes());
        let mut w = h;
        assert!(sqlite_header(&mut h, false, 8192, false));
        assert_eq!(&h[18..20], &[1, 1]);
        assert_eq!(&h[48..52], &[0; 4]);
        assert_eq!(&h[92..96], &1u32.to_be_bytes());
        assert_eq!(&h[96..100], &libversion_number().to_be_bytes());
        assert!(!sqlite_header(&mut h, false, 8192, false));
        // Another process reads a file that was written to again.
        assert!(sqlite_header(&mut h, false, 8192, true));
        assert_eq!(&h[24..28], &2u32.to_be_bytes());
        assert_eq!(&h[92..96], &2u32.to_be_bytes());
        // WAL mode stays; a page count that is not the file's is not vouched for.
        assert!(sqlite_header(&mut w, true, 4096, false));
        assert_eq!(&w[18..20], &[2, 2]);
        assert_eq!(&w[92..96], &3_047_000u32.to_be_bytes());
    }

    #[test]
    fn errstr_is_sqlite_s() {
        assert_eq!(errstr(SQLITE_OK), b"not an error");
        assert_eq!(errstr(SQLITE_ERROR), b"SQL logic error");
        assert_eq!(errstr(2), b"unknown error");
        assert_eq!(errstr(SQLITE_CANTOPEN), b"unable to open database file");
        assert_eq!(errstr(SQLITE_NOLFS), b"unknown error");
        assert_eq!(errstr(SQLITE_RANGE), b"column index out of range");
        assert_eq!(errstr(28), b"warning message");
        assert_eq!(errstr(29), b"unknown error");
        assert_eq!(errstr(SQLITE_ROW), b"another row available");
        assert_eq!(errstr(SQLITE_DONE), b"no more rows available");
        assert_eq!(errstr(SQLITE_ABORT_ROLLBACK), b"abort due to ROLLBACK");
        assert_eq!(errstr(SQLITE_CONSTRAINT | (8 << 8)), b"constraint failed");
        assert_eq!(errstr(-1), b"unknown error"); // -1 & 0xff is past the table
    }

    #[test]
    fn a_file_that_cannot_be_written_has_sqlites_code() {
        use std::io::ErrorKind;
        let of = |kind, what| {
            let e = tc::CompletionError::IOError(kind, what);
            error_state(LimboError::CompletionError(e))
        };
        assert_eq!(of(ErrorKind::StorageFull, "pwritev"), (SQLITE_FULL, None));
        assert_eq!(of(ErrorKind::StorageFull, "truncate"), (SQLITE_FULL, None));
        // SQLITE_IOERR_WRITE, _READ, _FSYNC and SQLITE_IOERR.
        assert_eq!(of(ErrorKind::FileTooLarge, "pwrite"), (778, None));
        assert_eq!(of(ErrorKind::QuotaExceeded, "pwritev"), (778, None));
        assert_eq!(of(ErrorKind::Other, "pread"), (266, None));
        assert_eq!(of(ErrorKind::Other, "sync"), (1034, None));
        assert_eq!(of(ErrorKind::Other, "remove_file"), (SQLITE_IOERR, None));
        assert_eq!(of(ErrorKind::NotFound, "open").0, SQLITE_CANTOPEN);
        let short = LimboError::CompletionError(tc::CompletionError::ShortWrite);
        assert_eq!(error_state(short), (SQLITE_FULL, None));
        assert_eq!(errstr(778), b"disk I/O error");
        assert_eq!(errstr(SQLITE_FULL), b"database or disk is full");
    }

    #[test]
    fn escape_q_doubles_quotes_and_stops_at_nul() {
        assert_eq!(escape_q(b"it's").as_deref(), Some(&b"it''s"[..]));
        assert_eq!(escape_q(b"a\0'b").as_deref(), Some(&b"a"[..]));
        assert_eq!(escape_q(b"").as_deref(), Some(&b""[..]));
    }

    #[test]
    fn a_statement_ends_at_its_own_semicolon() {
        for (sql, rest) in [
            ("select 1; ", " "),
            ("select 1; -- two", " -- two"),
            ("select 1; ; ", " ; "),
            ("select 1 -- two", ""),
            ("select ';' /* ; */", ""),
            ("/* x */ ; insert into t values(3);", ""),
            ("; -- a\n; select 1 /* b */; -- c\n ; ", " -- c\n ; "),
            (
                "create trigger r after insert on t begin -- c\n select 1; select 2; end; -- d",
                " -- d",
            ),
        ] {
            let end = tail_of(sql.as_bytes(), sql.len());
            assert_eq!(&sql[end..], rest, "{sql}");
        }
    }

    #[test]
    fn statements_run_and_report_sqlite_codes() {
        let db = open();
        assert_eq!(
            db.exec(b"CREATE TABLE t(a INTEGER, b TEXT); INSERT INTO t VALUES (1, 'x')"),
            Ok(())
        );
        let s = db.prepare(b"SELECT a, b FROM t").expect("prepare");
        assert_eq!(s.column_count(), 2);
        assert_eq!(s.column_name(1).as_deref(), Some(&b"b"[..]));
        assert_eq!(s.step(), SQLITE_ROW);
        assert_eq!(s.column_type(0), SQLITE_INTEGER);
        assert_eq!(s.column_int64(0), 1);
        assert_eq!(s.column_text(1).as_deref(), Some(&b"x"[..]));
        assert_eq!(s.step(), SQLITE_DONE);
        assert_eq!(db.errcode(), SQLITE_DONE);
        assert!(db.prepare(b"  -- nothing").expect("empty").is_null());
        let err = db.prepare(b"SELECT * FROM missing").expect_err("no table");
        assert_eq!(err, SQLITE_ERROR);
        assert_eq!(db.errmsg(), b"no such table: missing");
    }

    /// The process ends before each write in turn that gives the file pages of
    /// another size: the next one finds all rows, in the old pages or the new.
    #[test]
    fn an_index_with_a_collation_stays_in_order_when_the_page_size_changes() {
        struct Lower;
        impl CollationFunction for Lower {
            fn compare(&self, a: &[u8], b: &[u8]) -> i32 {
                a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()) as i32
            }
        }
        let name = format!("page_size_collation_{}.db", std::process::id());
        let path = std::env::temp_dir().join(name);
        let open = || {
            let name = path.to_string_lossy().into_owned();
            let db = Connection::open(name.as_bytes(), 0x6).expect("open");
            let made = db.create_collation(b"ci", Some(Box::new(Lower)));
            assert_eq!(made, SQLITE_OK);
            db
        };
        // What was written after the VACUUM isn't in the image made then, and
        // no callback can be called at the end: the pages stay as they are.
        for (sql, size, rows) in [
            ("", 1024, "A b C d"),
            ("pragma user_version = 0", 1024, "A b C d"),
            (
                "delete from t where a = 'b'; insert into t values('e'), ('B')",
                4096,
                "A B C d e",
            ),
        ] {
            let _ = std::fs::remove_file(&path);
            let db = open();
            let made = "create table t(a collate ci unique);
                insert into t values('b'), ('A'), ('C'), ('d'); pragma page_size = 1024; vacuum";
            db.exec(made.as_bytes()).expect("vacuum");
            db.exec(sql.as_bytes()).expect(sql);
            db.close();
            let file = std::fs::read(&path).expect("read");
            assert_eq!(disk::page_size(&file), Some(size), "{sql}");
            let db = open();
            assert_eq!(rows_of(&db, "pragma integrity_check"), "ok", "{sql}");
            assert_eq!(rows_of(&db, "select a from t order by a"), rows, "{sql}");
            assert_eq!(
                rows_of(&db, "select count(*) from t where a = 'B'"),
                "1",
                "{sql}"
            );
            db.close();
        }
        let _ = std::fs::remove_file(&path);
    }

    /// What this thread wrote to files since it began, in bytes.
    #[cfg(target_os = "linux")]
    fn written() -> u64 {
        let io = std::fs::read_to_string("/proc/thread-self/io").expect("io");
        let line = io.lines().find_map(|l| l.strip_prefix("wchar: "));
        line.expect("wchar").parse().expect("a number")
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_commit_without_sync_writes_its_own_pages_only() {
        let path = std::env::temp_dir().join(format!("php_sqlite_unsynced_{}", std::process::id()));
        let log = sibling(&path, "-wal");
        for mode in ["delete", "wal"] {
            let _ = std::fs::remove_file(&path);
            let db = Connection::open(path.to_str().expect("path").as_bytes(), 0x6).ok();
            let db = db.expect("open");
            let run = |sql: &str| db.exec(sql.as_bytes()).expect(sql);
            assert_eq!(rows_of(&db, &format!("pragma journal_mode = {mode}")), mode);
            run("pragma synchronous = off; create table t(id integer primary key, a)");
            // 1,250 pages: more than the 1,000 after which a commit copies the
            // log into the file in WAL mode.
            run(
                "with n(i) as (select 1 union all select i + 1 from n where i < 5000)
                insert into t(a) select hex(zeroblob(480)) from n",
            );
            run("insert into t(a) values('first')");
            let counter = |at: usize| {
                let file = std::fs::read(&path).expect("read");
                u32::from_be_bytes(file[at..at + 4].try_into().expect("4 bytes"))
            };
            let (before, count) = (written(), counter(24));
            for _ in 0..10 {
                run("insert into t(a) values('one more')");
            }
            let each = (written() - before) / 10;
            assert!(each < 50_000, "{mode}: {each} bytes a commit");
            let size = std::fs::metadata(&log).map_or(0, |m| m.len());
            if mode == "delete" {
                // As SQLite does, for the processes that have the file open.
                assert_eq!(counter(24), count + 10);
                assert!(size < 50_000, "{size} bytes of log");
            }
            assert_eq!(rows_of(&db, "pragma synchronous"), "0", "{mode}");
            assert_eq!(rows_of(&db, "select * from pragma_synchronous"), "0");
            assert_eq!(rows_of(&db, "select count(*) from t"), "5011", "{mode}");
            assert_eq!(rows_of(&db, "pragma integrity_check"), "ok", "{mode}");
            db.close();
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_statement_without_sync_is_compiled_once() {
        let path = std::env::temp_dir().join(format!("php_sqlite_once_{}", std::process::id()));
        for mode in ["delete", "wal"] {
            let _ = std::fs::remove_file(&path);
            let db = Connection::open(path.to_str().expect("path").as_bytes(), 0x6).expect("open");
            assert_eq!(rows_of(&db, &format!("pragma journal_mode = {mode}")), mode);
            db.exec(b"pragma synchronous = off; create table t(a)")
                .expect("exec");
            let insert = db.prepare(b"insert into t values (1)").expect("prepare");
            let select = db.prepare(b"select a from t").expect("prepare");
            for _ in 0..3 {
                assert_eq!((insert.step(), insert.reset()), (SQLITE_DONE, SQLITE_OK));
                assert_eq!((select.step(), select.reset()), (SQLITE_ROW, SQLITE_OK));
                // The engine compiles one again that doesn't fit.
                let engine = db.engine().expect("engine");
                for stmt in [&insert, &select] {
                    let stmt = stmt.stmt.borrow();
                    let program = stmt.as_ref().expect("statement").get_program();
                    assert!(program.is_compatible_with(&engine), "{mode}");
                }
            }
            assert_eq!(rows_of(&db, "pragma synchronous"), "0", "{mode}");
            insert.finalize();
            select.finalize();
            db.close();
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_process_that_dies_while_the_page_size_changes() {
        let dir = std::env::temp_dir().join(format!("php_sqlite_resize_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let (made, file) = (dir.join("made.db"), dir.join("a.db"));
        let open = |path: &Path| {
            Connection::open(
                path.as_os_str().as_encoded_bytes(),
                0x2 | SQLITE_OPEN_CREATE,
            )
            .expect("open")
        };
        let db = open(&made);
        let rows: Vec<String> = (0..300)
            .map(|i| format!("({i}, '{}')", "x".repeat(i * 9 % 5000)))
            .collect();
        let sql = format!(
            "create table t(a, b); create index i on t(b); insert into t values {}",
            rows.join(",")
        );
        assert_eq!(db.exec(sql.as_bytes()), Ok(()));
        drop(db);
        let old = std::fs::read(&made).expect("read");
        for size in [512, 65536] {
            let db = open(&made);
            let new = compacted(&db.engine().expect("engine"), size).expect("vacuum into");
            drop(db);
            let exchange = disk::Exchange::new(old.clone(), new, true).expect("databases");
            let mut sizes = Vec::new();
            for writes in 0.. {
                std::fs::write(&file, &old).expect("write");
                let mut left = writes;
                let ended = exchange.write_while(&file, &mut || {
                    left -= 1;
                    left >= 0
                });
                let db = open(&file);
                let answer = |sql: &str| {
                    let s = db.prepare(sql.as_bytes()).expect("prepare");
                    assert_eq!(s.step(), SQLITE_ROW, "{sql} after {writes} writes");
                    text_of(&s.column_text(0).unwrap_or_default())
                };
                assert_eq!(answer("pragma integrity_check"), "ok", "{writes} writes");
                let all = answer("select count(*) || ' ' || sum(length(b)) from t");
                assert_eq!(all, "300 403650", "{writes} writes");
                sizes.push(answer("pragma page_size"));
                drop(db);
                // An empty one, made before the first write, says nothing.
                let journal = std::fs::read(sibling(&file, "-journal")).unwrap_or_default();
                assert_eq!(journal, b"", "{writes} writes");
                std::fs::remove_file(&file).expect("remove");
                if let Ok(done) = ended {
                    assert!(done);
                    break;
                }
            }
            assert!(sizes.len() > 7, "{sizes:?}");
            assert_eq!(sizes.pop(), Some(size.to_string()));
            assert!(sizes.iter().all(|s| s == "4096"), "{sizes:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A database file that was empty when it was opened, and has one of another
    /// process by the first statement, the first write or the end.
    #[test]
    fn what_another_process_made_in_an_empty_file_is_not_written_over() {
        let name = format!("empty_at_open_{}.db", std::process::id());
        let path = std::env::temp_dir().join(name);
        let journal = sibling(&path, "-journal");
        let file = path.to_str().unwrap().as_bytes();
        let open = || {
            let _ = std::fs::remove_file(&path);
            Connection::open(file, 0x2 | SQLITE_OPEN_CREATE).unwrap()
        };
        let bytes = || std::fs::read(&path).unwrap();
        let made = b"CREATE TABLE a(b); CREATE TABLE c(d); INSERT INTO a VALUES(1)";
        assert_eq!(open().exec(made), Ok(()));
        let theirs = bytes();
        let tables = "SELECT count(*) FROM sqlite_schema WHERE type = 'table'";

        // Closed without a statement, and with a pragma that writes nothing.
        for sql in ["", "PRAGMA journal_mode"] {
            let db = open();
            assert_eq!(db.exec(sql.as_bytes()), Ok(()));
            std::fs::write(&path, &theirs).unwrap();
            drop(db);
            assert!(bytes() == theirs, "{sql}");
        }

        // A transaction that has read the empty database can't write.
        let db = open();
        assert_eq!(db.exec(b"BEGIN"), Ok(()));
        assert_eq!(rows_of(&db, tables), "0");
        std::fs::write(&path, &theirs).unwrap();
        assert_eq!(rows_of(&db, tables), "0");
        assert_eq!(db.exec(b"CREATE TABLE x(a)").unwrap_err().0, SQLITE_BUSY);
        assert!(bytes() == theirs);
        assert_eq!(db.exec(b"ROLLBACK"), Ok(()));
        assert_eq!(rows_of(&db, tables), "2");
        assert_eq!(db.exec(b"CREATE TABLE x(a)"), Ok(()));
        drop(db);
        assert_eq!(rows_of(&Connection::open(file, 0x2).unwrap(), tables), "3");

        // Who reads an empty file as SQLite does is waited for.
        let db = open();
        let io = tc::PlatformIO::new().unwrap();
        let name = path.to_str().unwrap();
        let other = io.open_file(name, tc::OpenFlags::NoLock, false).unwrap();
        let (byte, kind) = (0x4000_0002, shared_wal_lock_kind());
        if let Ok(locked) = other.shared_wal_try_lock_byte(byte, false, kind) {
            assert!(locked);
            assert_eq!(db.exec(b"CREATE TABLE x(a)").unwrap_err().0, SQLITE_BUSY);
            assert_eq!(bytes(), b"");
            other.shared_wal_unlock_byte(byte, kind).unwrap();
        }
        // One that died left it half made: that is for the next one to open it.
        std::fs::write(&path, &theirs).unwrap();
        std::fs::write(&journal, b"\xd9").unwrap();
        for sql in ["SELECT 1 FROM sqlite_schema", "CREATE TABLE x(a)"] {
            assert_eq!(db.exec(sql.as_bytes()).unwrap_err().0, SQLITE_BUSY);
        }
        assert!(bytes() == theirs);
        std::fs::remove_file(&journal).unwrap();
        assert_eq!(rows_of(&db, tables), "2");
        drop((db, other));

        // What the engine can't take over, also after a write that was refused:
        // reserved bytes, another page size, a pointer map, no database.
        let with = |at: usize, byte: u8| {
            let mut other = theirs.clone();
            other[at] = byte;
            (other, SQLITE_CORRUPT)
        };
        for (content, code) in [
            with(20, 8),
            with(16, 0x20),
            with(55, 2),
            (b"text".to_vec(), SQLITE_NOTADB),
        ] {
            let db = open();
            assert_eq!(db.exec(b"BEGIN"), Ok(()));
            assert_eq!(rows_of(&db, tables), "0");
            std::fs::write(&path, &content).unwrap();
            assert_eq!(db.exec(b"CREATE TABLE x(a)").unwrap_err().0, SQLITE_BUSY);
            assert_eq!(db.errmsg(), b"database is locked");
            assert_eq!(db.exec(b"COMMIT"), Ok(()));
            for sql in ["SELECT 1 FROM sqlite_schema", "CREATE TABLE x(a)"] {
                assert_eq!(db.exec(sql.as_bytes()).unwrap_err().0, code, "{sql}");
            }
            drop(db);
            assert!(bytes() == content);
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn vacuum_of_an_empty_file_writes_its_first_page() {
        let dir = std::env::temp_dir().join(format!("php_sqlite_vacuum_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let size = |name: &str| std::fs::metadata(path(name)).map_or(0, |m| m.len());
        let open = |name: &str| {
            Connection::open(path(name).as_bytes(), 0x2 | SQLITE_OPEN_CREATE).expect("open")
        };
        let db = open("a.db");
        assert_eq!(db.exec(b"pragma user_version = 7"), Ok(()));
        drop(db);
        let db = open("b.db");
        assert_eq!(db.exec(b"pragma page_size = 8192; vacuum"), Ok(()));
        assert!(db.get_autocommit());
        assert_eq!(db.exec(b"attach ':memory:' as x"), Ok(()));
        assert_eq!(db.exec(b"detach x"), Ok(()));
        drop(db);
        assert_eq!(size("b.db"), 8192);
        let db = open("c.db");
        let attach = |name: &str, db: &str| format!("attach '{}' as {name}", path(db));
        assert_eq!(db.exec(attach("o", "d.db").as_bytes()), Ok(()));
        assert_eq!(db.exec(attach("\"p q\"", "a.db").as_bytes()), Ok(()));
        assert_eq!(
            db.exec(b"attach ':memory:' as m; create table m.t(a)"),
            Ok(())
        );
        assert_eq!(
            db.exec(b"vacuum o; vacuum \"p q\"; vacuum m; vacuum temp"),
            Ok(())
        );
        assert_eq!(db.exec(b"begin; vacuum temp"), Ok(()));
        for sql in ["vacuum", "vacuum o", "vacuum m"] {
            assert!(db.exec(sql.as_bytes()).is_err(), "{sql}");
            let message = String::from_utf8_lossy(&db.errmsg()).into_owned();
            assert_eq!(message, "cannot VACUUM from within a transaction", "{sql}");
        }
        assert_eq!(
            db.exec(b"commit; create table o.t(a); insert into o.t values (1)"),
            Ok(())
        );
        // What the engine can't do is refused.
        assert!(db.exec(b"vacuum o").is_err());
        assert!(db.get_autocommit());
        assert!(db.exec(b"vacuum nosuch").is_err());
        assert_eq!(db.errmsg(), b"unknown database nosuch");
        drop(db);
        assert_eq!(size("i.db"), 0);
        let db = open("a.db");
        let version = db.prepare(b"pragma user_version").expect("prepare");
        assert_eq!(version.step(), SQLITE_ROW);
        assert_eq!(version.column_int64(0), 7);
        version.finalize();
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn drop_if_exists_in_an_unknown_database() {
        let db = open();
        for (sql, reads) in [
            ("drop table if exists x.t", false),
            ("DROP INDEX IF EXISTS [x].\"t\" ;", false),
            ("drop view if exists x.t", false),
            ("drop trigger if exists x.t", true),
        ] {
            let stmt = db.prepare(sql.as_bytes()).expect(sql);
            assert_eq!(stmt.readonly(), reads, "{sql}");
            assert_eq!(stmt.sql(), sql.as_bytes());
            assert_eq!(stmt.step(), SQLITE_DONE, "{sql}");
        }
        let all = b"drop table if exists x.t; create table made(a)";
        assert_eq!(db.exec(all), Ok(()));
        assert_eq!(db.exec(b"drop table made"), Ok(()));
        for (sql, message) in [
            ("drop table x.t", "no such table: x.t"),
            ("drop index \"a b\".[c d]", "no such index: a b.c d"),
            ("drop view main.v", "no such view: main.v"),
            ("explain drop trigger x.t", "no such trigger: x.t"),
            ("alter table x.t rename to u", "no such table: x.t"),
            ("create temp table x.t(a)", "unknown database x"),
            (
                "create temp table main.t(a)",
                "temporary table name must be unqualified",
            ),
            ("create table if not exists x.t(a)", "unknown database x"),
        ] {
            assert!(db.prepare(sql.as_bytes()).is_err(), "{sql}");
            assert_eq!(String::from_utf8_lossy(&db.errmsg()), message, "{sql}");
        }
    }

    #[test]
    fn a_create_beside_other_statements_leaves_no_transaction() {
        let db = open();
        db.exec(b"create table t(a); insert into t values (1), (2)")
            .expect("exec");
        let reads = db.prepare(b"select a from t").expect("prepare");
        assert_eq!(reads.step(), SQLITE_ROW);
        assert_eq!(db.exec(b"create  index i on t(a  )"), Ok(()));
        assert!(db.get_autocommit());
        assert_eq!(reads.step(), SQLITE_ROW);
        reads.finalize();
        let writes = db
            .prepare(b"insert into t values (3), (4) returning a")
            .expect("prepare");
        assert_eq!(writes.step(), SQLITE_ROW);
        // The engine refuses it; `SQLite` doesn't.
        assert!(db.exec(b"create  index j on t(a  )").is_err());
        assert!(db.get_autocommit());
        let made = db.prepare(b"create  view v as select  1").expect("prepare");
        assert_ne!(made.step(), SQLITE_DONE);
        assert!(db.get_autocommit());
        assert_eq!(writes.step(), SQLITE_ROW);
        assert_eq!(writes.step(), SQLITE_DONE);
        assert_eq!(db.exec(b"begin; commit; create  index j on t(a  )"), Ok(()));
        assert!(db.get_autocommit());
    }

    /// Runs `sql` as another process does: what it commits goes into the file.
    fn another_process(path: &str, sql: &str) {
        let copy = format!("{path}.copy");
        std::fs::copy(path, &copy).expect("copy");
        let changed = Connection::open(copy.as_bytes(), 0x2).expect("open");
        changed.exec(sql.as_bytes()).expect("exec");
        assert_eq!(changed.close(), SQLITE_OK);
        std::fs::write(path, std::fs::read(&copy).expect("read")).expect("write");
    }

    #[test]
    fn a_file_that_changes_while_it_is_read_is_not_written_to() {
        let dir = std::env::temp_dir().join(format!("php_sqlite_changed_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("a.db").to_string_lossy().into_owned();
        let open = |path: &str| Connection::open(path.as_bytes(), 0x2 | 0x4).expect("open");
        let db = open(&path);
        db.exec(b"create table t(a unique); insert into t values (1), (2), (3)")
            .expect("exec");
        let reads = db.prepare(b"select a from t").expect("prepare");
        let writes = db.prepare(b"insert into t values (9)").expect("prepare");
        for (begin, commit, added) in [("", "", 10), ("begin", "commit", 11)] {
            db.exec(begin.as_bytes()).expect("begin");
            assert_eq!(reads.step(), SQLITE_ROW);
            another_process(&path, &format!("insert into t values ({added})"));
            assert_eq!(writes.step(), SQLITE_BUSY);
            assert_eq!(writes.reset(), SQLITE_BUSY);
            let refused = db.exec(b"insert into t values (9)");
            assert_eq!(refused.map_err(|e| e.0), Err(SQLITE_BUSY));
            // The query goes on with what it began to read.
            assert_eq!(reads.step(), SQLITE_ROW);
            assert_eq!(reads.step(), SQLITE_ROW);
            assert_eq!(reads.reset(), SQLITE_OK);
            db.exec(commit.as_bytes()).expect("commit");
            assert_eq!(writes.step(), SQLITE_DONE);
            assert_eq!(writes.reset(), SQLITE_OK);
            db.exec(b"delete from t where a = 9").expect("exec");
        }
        reads.finalize();
        writes.finalize();
        assert_eq!(rows_of(&db, "select a from t order by a"), "1 2 3 10 11");
        assert_eq!(rows_of(&db, "pragma integrity_check"), "ok");
        assert_eq!(db.close(), SQLITE_OK);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn beside_a_changed_file_the_rest_goes_on() {
        let dir = std::env::temp_dir().join(format!("php_sqlite_beside_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("a.db").to_string_lossy().into_owned();
        let db = Connection::open(path.as_bytes(), 0x2 | 0x4).expect("open");
        // A new file is empty, and that is no change.
        db.exec(b"begin; select * from sqlite_master; create table t(a); commit")
            .expect("exec");
        db.exec(b"insert into t values (1), (2), (3)")
            .expect("exec");
        db.exec(b"create table b(x); insert into b values ('abc')")
            .expect("exec");
        db.exec(b"create temp table own(a)").expect("exec");
        // `SQLite` would commit to a log with something in it, not to the file.
        let log = std::fs::metadata(format!("{path}-wal"));
        assert_eq!(log.map_or(0, |log| log.len()), 0);
        let busy = |sql: &str| db.exec(sql.as_bytes()).map_err(|e| e.0) == Err(SQLITE_BUSY);

        // Another query beside the one that is open leaves it its rows.
        let reads = db.prepare(b"select a from t").expect("prepare");
        assert_eq!(reads.step(), SQLITE_ROW);
        another_process(&path, "insert into t values (10)");
        assert_eq!(rows_of(&db, "select 'one'"), "one");
        assert_eq!(rows_of(&db, "select x from b"), "abc");
        assert_eq!(reads.step(), SQLITE_ROW);
        assert_eq!(reads.step(), SQLITE_ROW);
        // What is written elsewhere isn't refused.
        assert!(busy("insert into t values (9)"));
        assert_eq!(db.exec(b"insert into own values (1)"), Ok(()));
        reads.finalize();
        assert_eq!(rows_of(&db, "select a from t"), "1 2 3 10");

        // An open blob would write its old page.
        let blob = db.blob_open(b"main", b"b", b"x", 1, true).expect("blob");
        another_process(&path, "insert into b values ('def')");
        assert_eq!(blob.write(b"x", 0), SQLITE_BUSY);
        blob.close();
        assert_eq!(rows_of(&db, "select x from b"), "abc def");

        // A transaction that has written can only be rolled back.
        db.exec(b"begin; insert into t values (20)").expect("exec");
        another_process(&path, "insert into t values (11)");
        assert!(busy("insert into t values (21)"));
        assert!(busy("commit"));
        assert!(!db.get_autocommit());
        db.exec(b"rollback; insert into t values (22)")
            .expect("exec");
        assert_eq!(rows_of(&db, "select a from t"), "1 2 3 10 11 22");
        assert_eq!(rows_of(&db, "pragma integrity_check"), "ok");
        assert_eq!(db.close(), SQLITE_OK);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `SQLite` takes a log with something in it for WAL mode.
    #[test]
    fn the_log_is_empty_after_a_commit() {
        let dir = std::env::temp_dir().join(format!("php_sqlite_emptied_{}", std::process::id()));
        for level in ["full", "off"] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("mkdir");
            let path = dir.join("a.db").to_string_lossy().into_owned();
            let open = || {
                let db = Connection::open(path.as_bytes(), 0x2 | 0x4).expect("open");
                db.exec(format!("pragma synchronous = {level}").as_bytes())
                    .expect("exec");
                db
            };
            let log = || std::fs::metadata(format!("{path}-wal")).map_or(0, |log| log.len());
            let insert = |db: &Rc<Connection>| db.exec(b"insert into t values (1)").expect("exec");
            let count = |db: &Rc<Connection>| rows_of(db, "select count(*) from t");
            let (db, second) = (open(), open());
            db.exec(b"create table t(a); create table s(b)")
                .expect("exec");
            for _ in 0..20 {
                insert(&db);
                assert_eq!(log(), 0, "{level}");
                insert(&second);
                assert_eq!(log(), 0, "{level}");
            }
            assert_eq!(count(&db), "40");
            another_process(&path, "insert into t values (1)");
            assert_eq!((count(&db), count(&second)), ("41".into(), "41".into()));

            // Beside a query it keeps what is written, from its start.
            let reads = db.prepare(b"select a from t").expect("prepare");
            assert_eq!(reads.step(), SQLITE_ROW);
            insert(&db);
            assert!((4096..5 * 4120).contains(&log()), "{level}: {}", log());
            // Nor does another connection empty it.
            assert_eq!(count(&second), "42");
            assert_ne!(log(), 0, "{level}");
            assert_eq!(reads.step(), SQLITE_ROW);
            reads.finalize();
            assert_eq!(log(), 0, "{level}");
            insert(&second);
            another_process(&path, "insert into t values (1)");
            assert_eq!((count(&db), count(&second)), ("44".into(), "44".into()));
            assert_eq!(rows_of(&db, "pragma integrity_check"), "ok");
            assert_eq!((db.close(), second.close()), (SQLITE_OK, SQLITE_OK));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bind_checks_range_and_busy() {
        let db = open();
        let s = db.prepare(b"SELECT ?1 + 1").expect("prepare");
        assert_eq!(s.bind_parameter_count(), 1);
        assert_eq!(s.bind_int(2, 5), SQLITE_RANGE);
        assert_eq!(s.bind_int(1, 41), SQLITE_OK);
        assert_eq!(s.step(), SQLITE_ROW);
        assert_eq!(s.column_int64(0), 42);
        assert_eq!(s.bind_int(1, 1), SQLITE_MISUSE);
        assert_eq!(s.reset(), SQLITE_OK);
        assert_eq!(s.bind_int(1, 1), SQLITE_OK);
    }

    #[test]
    fn close_is_refused_while_statements_live() {
        let db = open();
        let s = db.prepare(b"SELECT 1").expect("prepare");
        assert_eq!(db.close(), SQLITE_BUSY);
        s.finalize();
        assert_eq!(db.close(), SQLITE_OK);
        assert_eq!(db.errcode(), SQLITE_NOMEM);
    }

    /// `sqlite3_blob_open()`'s refusals, as php8.5's `SQLite3::openBlob()`
    /// reports them.
    #[test]
    fn blob_open_fails_in_sqlite_s_words() {
        let db = open();
        assert_eq!(
            db.exec(
                b"CREATE TABLE t (id INTEGER PRIMARY KEY, b BLOB, n, i, r, s TEXT UNIQUE); \
                  INSERT INTO t VALUES (1, x'41', NULL, 5, 1.5, 'u'); \
                  CREATE VIEW v AS SELECT * FROM t; \
                  CREATE TABLE w (k PRIMARY KEY, b) WITHOUT ROWID"
            ),
            Ok(())
        );
        let fails = |db_name: &str, table: &str, column: &str, rowid, writable, message: &str| {
            let err = db
                .blob_open(
                    db_name.as_bytes(),
                    table.as_bytes(),
                    column.as_bytes(),
                    rowid,
                    writable,
                )
                .err();
            assert_eq!(err, Some(SQLITE_ERROR), "{table}.{column}");
            assert_eq!(db.errcode(), SQLITE_ERROR, "{table}.{column}");
            assert_eq!(db.errmsg(), message.as_bytes(), "{table}.{column}");
        };
        for (table, column, rowid, message) in [
            ("t", "id", 1, "cannot open value of type null"),
            ("t", "n", 1, "cannot open value of type null"),
            ("t", "i", 1, "cannot open value of type integer"),
            ("t", "r", 1, "cannot open value of type real"),
            ("t", "b", 9, "no such rowid: 9"),
            ("nope", "b", 1, "no such table: main.nope"),
            ("t", "nope", 1, "no such column: \"nope\""),
            ("v", "b", 1, "cannot open view: v"),
            ("w", "b", 1, "cannot open table without rowid: w"),
        ] {
            fails("main", table, column, rowid, false, message);
        }
        fails("MAIN", "nope", "b", 1, false, "no such table: MAIN.nope");
        fails("foo", "t", "b", 1, false, "no such table: foo.t");
        fails(
            "main",
            "t",
            "s",
            1,
            true,
            "cannot open indexed column for writing",
        );
        assert!(db.blob_open(b"main", b"T", b"B", 1, false).is_ok());
    }

    /// `sqlite3_sql()` is the text as given through its tail: whitespace
    /// before it and after it (when no `;` ends it) is kept, and so is
    /// `sqlite3_expanded_sql()`'s.
    #[test]
    fn sql_is_the_text_as_given() {
        let db = open();
        let s = db.prepare(b"  SELECT 1 ;  SELECT 2").expect("prepare");
        assert_eq!(s.sql(), b"  SELECT 1 ;");
        let s = db.prepare(b"SELECT :a  ").expect("prepare");
        assert_eq!(s.sql(), b"SELECT :a  ");
        assert_eq!(s.bind_text(1, b"x"), SQLITE_OK);
        assert_eq!(s.expanded_sql(), b"SELECT 'x'  ");
        let s = db.prepare(b"\tSELECT ?1 + ?2 ;").expect("prepare");
        assert_eq!(s.bind_int(1, 1), SQLITE_OK);
        assert_eq!(s.expanded_sql(), b"\tSELECT 1 + NULL ;");
        assert_eq!(db.prepare(b"  ").expect("empty").sql(), b"");
    }

    /// `sqlite3_stmt_explain()` prepares the statement again in the mode and
    /// keeps its bindings; an `EXPLAIN` in the text stops counting, and a
    /// statement with a row pending is busy.
    #[test]
    fn explain_mode_changes_and_keeps_bindings() {
        let db = open();
        let s = db.prepare(b"EXPLAIN SELECT 1").expect("prepare");
        assert_eq!(s.isexplain(), 1);
        assert_eq!(s.explain(0), SQLITE_OK);
        assert_eq!(s.isexplain(), 0);
        assert_eq!(s.step(), SQLITE_ROW);
        assert_eq!(s.column_int64(0), 1);
        assert_eq!(s.sql(), b"EXPLAIN SELECT 1");
        let s = db.prepare(b"explain query plan SELECT 1").expect("prepare");
        assert_eq!(s.isexplain(), 2);
        let s = db.prepare(b"SELECT ?1 + 1").expect("prepare");
        assert_eq!(s.bind_int(1, 41), SQLITE_OK);
        assert_eq!(s.explain(3), SQLITE_ERROR);
        assert_eq!(s.explain(1), SQLITE_OK);
        assert_eq!(s.isexplain(), 1);
        assert_eq!(s.column_name(1).as_deref(), Some(&b"opcode"[..]));
        assert_eq!(s.step(), SQLITE_ROW);
        assert_eq!(s.column_text(1).as_deref(), Some(&b"Init"[..]));
        assert_eq!(s.explain(0), SQLITE_BUSY);
        assert_eq!(s.reset(), SQLITE_OK);
        assert_eq!(s.explain(2), SQLITE_OK);
        assert_eq!(s.column_name(3).as_deref(), Some(&b"detail"[..]));
        assert_eq!(s.explain(0), SQLITE_OK);
        assert_eq!(s.step(), SQLITE_ROW);
        assert_eq!(s.column_int64(0), 42);
        assert_eq!(s.explain(1), SQLITE_BUSY);
        assert_eq!(s.sql(), b"SELECT ?1 + 1");
    }

    /// Non-UTF-8 text in an indexed column stays intact and properly ordered
    /// when written through an attached file as well as a direct connection.
    #[test]
    fn a_text_that_is_not_utf_8_is_safe_in_an_attached_file() {
        let name = format!("php_sqlite_attached_{}.db", std::process::id());
        let path = std::env::temp_dir().join(name);
        let name = path.to_string_lossy().into_owned();
        let open = || Connection::open(name.as_bytes(), 0x6).expect("open");
        let made = "create table t(a unique, b); insert into t values('caf#', 1), ('a', 2)";
        open().exec(made.as_bytes()).expect("made");
        let mut file = std::fs::read(&path).expect("read");
        let at: Vec<usize> = (0..file.len() - 3)
            .filter(|&i| &file[i..i + 4] == b"caf#")
            .collect();
        assert_eq!(at.len(), 2, "the row and the index");
        for i in at {
            file[i + 3] = 0xe9;
        }
        std::fs::write(&path, &file).expect("written");

        let memory = Connection::open(b":memory:", 0x6).expect("open");
        let attach = format!("attach '{name}' as f");
        assert_eq!(memory.exec(attach.as_bytes()), Ok(()));
        let other = open();
        assert_eq!(memory.exec(b"insert into f.t values('cafz', 3)"), Ok(()));
        assert_eq!(other.exec(b"insert into t values('cafy', 4)"), Ok(()));
        assert_eq!(
            rows_of(&memory, "select hex(a), b from f.t order by a"),
            "61,2 63616679,4 6361667A,3 636166E9,1"
        );
        assert_eq!(
            rows_of(&other, "select hex(a), b from t order by a"),
            "61,2 63616679,4 6361667A,3 636166E9,1"
        );
        drop((memory, other));
        let _ = std::fs::remove_file(&path);
    }
}
