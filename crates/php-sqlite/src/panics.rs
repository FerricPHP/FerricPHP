// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What becomes of a panic of the engine: an error of the statement.
//!
//! The engine takes much of a page for granted: where a cell says that its
//! overflow page follows at byte 131,076 of 4,096, it looks there and panics.
//! `SQLite` calls such a page malformed (`SQLITE_CORRUPT`), and the program that
//! asked goes on: it may have a copy of the file, or make it again. So calls
//! of the engine run in [`caught`].

use std::any::Any;
use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe, PanicHookInfo};
use std::sync::Once;
use turso_core::LimboError;

/// What the text of an error starts with that is the engine's own fault, no
/// page's (`SQLITE_INTERNAL`).
pub(crate) const FAULT: &str = "the database engine failed: ";

/// The text of a malformed page.
pub(crate) const MALFORMED: &str = "database disk image is malformed";

/// What the engine says of a row to be deleted that its index lacks.
const NOT_IN_INDEX: &str = "IdxDelete: no matching index entry";

/// What the engine's errors start with that find a page damaged, or an index
/// that doesn't fit its table.
const DAMAGE: [&str; 55] = [
    MALFORMED,
    "Invalid page type",
    "Invalid page number",
    "Invalid overflow page",
    "Invalid varint",
    "Ptrmap page",
    "range ",
    "page ",
    "parent page ",
    "expected interior cell",
    "expected an index page",
    "an index entry does not end",
    "the payload at ",
    "cell payload",
    "payload size is smaller",
    "overflow chain",
    "overflow cell",
    "inconsistent overflow chain",
    "record needs overflow",
    "record header size",
    "Record payload too short",
    "Payload too small",
    "freelist ",
    "cell pointer array index",
    "record body offsets",
    "overflow page ",
    "page_insert_array",
    "Invalid serial type",
    "Data section too small",
    "attempted to read page 0",
    "Failed to deserialize ptrmap entry",
    "Corrupted page",
    "cell pointer ",
    "cell region ",
    "cell offset ",
    "overflow pointer offset",
    "payload range ",
    "Free block",
    "Free list",
    "compute_free_space: ",
    "defragment_page_fast: ",
    "free_cell_range: ",
    "Reserved serial type",
    "Invalid UInt8 value",
    "Invalid BE",
    "Invalid 1-byte",
    "Invalid 2-byte",
    "Invalid 3-byte",
    "Invalid 4-byte",
    "Invalid 6-byte",
    "Invalid 8-byte",
    "Invalid Blob value",
    "Invalid String value",
    "Invalid Text value",
    NOT_IN_INDEX,
];

/// Whether a damage that [`is_damage`] knows is in the record of a row.
pub(crate) fn is_row_damage(message: &str) -> bool {
    // (What OP_Column finds itself. That an overflow page is damaged is found elsewhere.)
    const OF_ROW: [&str; 12] = [
        "column ",
        "record header size",
        "record body offsets",
        "Record ",
        "an index entry does not end",
        "Data section too small",
        "Invalid serial type",
        "Reserved serial type",
        "Payload too small",
        "Invalid varint",
        "Invalid Blob value",
        "Invalid Text value",
    ];
    OF_ROW.iter().any(|begin| message.starts_with(begin))
}

/// Whether `message`, of an error the engine calls corrupt, is about a damaged
/// page. It says corrupt of sound files too where it can't do what `SQLite`
/// does: of text that isn't UTF-8, or a schema that it doesn't understand.
pub(crate) fn is_damage(message: &str) -> bool {
    DAMAGE.iter().any(|start| message.starts_with(start))
        || message.starts_with("column ") && message.contains(" claims bytes ")
}

/// Whether `message` says that an index lacks a row of its table, for which
/// `SQLite` has a code of its own.
pub(crate) fn is_missing_in_index(message: &str) -> bool {
    message.starts_with(NOT_IN_INDEX)
}

/// The files of the engine that take pages, cells and records apart.
const READS_PAGES: [&str; 6] = [
    "/storage/btree.rs",
    "/storage/pager.rs",
    "/storage/sqlite3_ondisk.rs",
    "/types.rs",
    "/vdbe/execute.rs",
    "/schema.rs",
];

/// Where a panic came from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Code of the engine that reads what a page holds.
    Page,
    /// Other code of the engine.
    Engine,
    /// Not the engine.
    Elsewhere,
}

thread_local! {
    /// How many calls of [`caught`] this thread is in.
    static DEPTH: Cell<usize> = const { Cell::new(0) };
    /// Where the last panic in such a call came from.
    static PLACE: Cell<Place> = const { Cell::new(Place::Elsewhere) };
}

fn place_of(file: &str) -> Place {
    let file = file.replace('\\', "/");
    // `turso_core-0.9.0` of a registry, or `turso-1a2b3c` of a git repository.
    let Some(at) = file.rfind("/turso") else {
        return Place::Elsewhere;
    };
    if READS_PAGES.iter().any(|f| file[at..].ends_with(f)) {
        Place::Page
    } else {
        Place::Engine
    }
}

/// Keeps the message of a panic that [`caught`] makes an error of from
/// stderr, where C has nothing to say. `RUST_BACKTRACE` brings it back.
fn watch() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info: &PanicHookInfo<'_>| {
            let inside = DEPTH.try_with(Cell::get).unwrap_or(0) > 0;
            let place = info
                .location()
                .map_or(Place::Elsewhere, |l| place_of(l.file()));
            let _ = PLACE.try_with(|p| p.set(place));
            if !inside || place == Place::Elsewhere || std::env::var_os("RUST_BACKTRACE").is_some()
            {
                before(info);
            }
        }));
    });
}

/// The words of a panic.
fn words(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("panic")
}

/// Runs `f`, which calls the engine. A panic in it comes back as the error it
/// stands for: a malformed database when it came from reading a page, a fault
/// of the engine otherwise. An application may delete a file that is called
/// malformed, so nothing else is.
pub(crate) fn caught<R>(f: impl FnOnce() -> R) -> Result<R, LimboError> {
    struct Leave;
    impl Drop for Leave {
        fn drop(&mut self) {
            let _ = DEPTH.try_with(|d| d.set(d.get().saturating_sub(1)));
        }
    }
    watch();
    let _ = PLACE.try_with(|p| p.set(Place::Elsewhere));
    let _ = DEPTH.try_with(|d| d.set(d.get() + 1));
    let leave = Leave;
    // The engine expects to be unwound: it catches panics itself where it
    // resets a statement, its locks aren't poisoned, and what a statement
    // left unfinished is undone when it is reset.
    let result = catch_unwind(AssertUnwindSafe(f));
    drop(leave);
    result.map_err(|payload| {
        if PLACE.try_with(Cell::get) == Ok(Place::Page) {
            LimboError::Corrupt(MALFORMED.into())
        } else {
            LimboError::InternalError(format!("{FAULT}{}", words(&*payload)))
        }
    })
}

/// [`caught`] for a call that has errors of its own.
pub(crate) fn call<R>(f: impl FnOnce() -> Result<R, LimboError>) -> Result<R, LimboError> {
    caught(f).and_then(|result| result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_is_an_error() {
        assert!(matches!(caught(|| 7), Ok(7)));
        let failed = caught(|| -> i32 { panic!("no {}", "page") });
        assert!(
            matches!(&failed, Err(LimboError::InternalError(m)) if m == "the database engine failed: no page"),
            "{failed:?}"
        );
        assert_eq!(DEPTH.with(Cell::get), 0);
    }

    #[test]
    fn a_sound_file_isn_t_called_malformed() {
        for sound in [
            "TEXT value contains invalid UTF-8",
            "Only utf8 text_encoding is supported by tursodb: got=2",
            "malformed database schema (t) - near \"x\": syntax error",
            "another file",
            "column byte length does not fit in i64",
            "file is not a database",
            "invalid page size in database header: 7",
            "Invalid read_version: 9",
            "Invalid text_encoding: 4",
            "malformed sqlite_sequence: expected 2 columns, got 1",
            "Unresolved label: 3",
            "HashEntry: truncated entry",
            "storage-backed table schema is not CREATE TABLE",
        ] {
            assert!(!is_damage(sound), "{sound}");
        }
        assert!(is_damage("Invalid page type: 255"));
        assert!(is_damage(
            "range 38600.. out of bounds for buffer size 4096"
        ));
        assert!(is_damage(
            "cell pointer array index 2044 out of bounds for page size 4096"
        ));
        assert!(is_damage(
            "column 1 claims bytes 9..300 beyond payload size 12"
        ));
        assert!(is_damage(MALFORMED));
    }

    /// Dev builds of the engine panic at most of these, so that no script
    /// shows them there.
    #[test]
    fn what_the_engine_says_of_a_damaged_page_is_known() {
        for damage in [
            MALFORMED,
            // storage/btree.rs
            "Corrupted page: cell index 3 is out of bounds for page with 2 cells",
            "Free block extends beyond page end",
            "Free block header extends beyond page",
            "Free list not in ascending order",
            "column 1 claims bytes 9..80 beyond payload size 12",
            "compute_free_space: freeblock too small: cur_freeblock_ptr=9 size=1",
            "defragment_page_fast: expected at least one freeblock",
            "expected interior cell, got TableLeafCell",
            "free_cell_range: minimum cell size is 4",
            "freelist leaf page 7 is in use by a b-tree",
            "inconsistent overflow chain observed during payload read",
            "overflow chain ends after 1 pages but the record needs at least 2",
            "overflow page 3 requested but chain holds only 1",
            "page 5 is its own ancestor in the b-tree",
            "page has overlapping or misplaced cells at offset 90",
            "page_insert_array: payload underflow",
            "parent page 5 is a leaf page, expected interior page",
            "payload size is smaller than local payload bytes",
            "record body offsets overflow usize",
            "record header size 700 out of bounds (payload 9)",
            "record needs overflow pages but has none",
            // storage/pager.rs, storage/database.rs
            "Failed to deserialize ptrmap entry for page 4 from ptrmap page 2",
            "Invalid page number 0 for free operation",
            "Ptrmap page 2 has unexpected internal offset 1",
            "attempted to read page 0 (page numbers start at 1)",
            "cell payload 9..80 is outside the page",
            "cell pointer 65535 out of bounds for page size 4096",
            "cell pointer array index 32767 out of bounds for page size 4096",
            "cell region 9..5000 out of bounds for page size 4096",
            "overflow cell too small: 2 bytes, need at least 4",
            "overflow pointer offset 5000 out of bounds for page size 4096",
            "range 38600.. out of bounds for buffer size 4096",
            // storage/sqlite3_ondisk.rs, types.rs, vdbe/mod.rs
            "Data section too small for indicated serial type size",
            "Invalid 1-byte int",
            "Invalid 2-byte int",
            "Invalid 3-byte int",
            "Invalid 4-byte int",
            "Invalid 6-byte int",
            "Invalid 8-byte float",
            "Invalid 8-byte int",
            "Invalid BEFloat64 value",
            "Invalid BEInt16 value",
            "Invalid Blob value",
            "Invalid String value, length 3 < expected length 9",
            "Invalid Text value",
            "Invalid UInt8 value",
            "Invalid overflow page number",
            "Invalid page type: 255",
            "Invalid serial type for integer",
            "Invalid serial type: 10",
            "Invalid varint",
            "Payload too small for indicated header size",
            "Record payload too short: claimed header size 9 but payload only 3 bytes",
            "Reserved serial type: 10",
            "cell offset 5000 out of bounds for page size 4096",
            "payload range 9..5000 out of bounds for page size 4096",
            // vdbe/execute.rs
            "IdxDelete: no matching index entry found for key [] while seeking",
            "IdxDelete: no matching index entry found for key while verifying: []",
        ] {
            assert!(is_damage(damage), "{damage}");
        }
    }

    #[test]
    fn only_what_reads_pages_calls_a_file_malformed() {
        let engine = "/home/x/.cargo/registry/src/index/turso_core-0.9.0-pre.10/";
        for (file, place) in [
            ("storage/pager.rs", Place::Page),
            ("vdbe/execute.rs", Place::Page),
            ("storage/wal.rs", Place::Engine),
            ("storage/shared_wal_coordination.rs", Place::Engine),
        ] {
            assert!(place_of(&format!("{engine}{file}")) == place, "{file}");
        }
        let checkout = "/home/x/.cargo/git/checkouts/turso-1a2b3c4d5e6f7a8b/9c0d1e2/core/";
        assert!(place_of(&format!("{checkout}storage/btree.rs")) == Place::Page);
        assert!(place_of(&format!("{checkout}storage/wal.rs")) == Place::Engine);
        assert!(place_of("crates/php-sqlite/src/types.rs") == Place::Elsewhere);
    }
}
