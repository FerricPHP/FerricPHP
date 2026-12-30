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
const MALFORMED: &str = "database disk image is malformed";

/// What the engine's errors start with that find a page damaged.
const DAMAGE: [&str; 26] = [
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
];

/// Whether `message`, of an error the engine calls corrupt, is about a damaged
/// page. It says corrupt of sound files too where it can't do what `SQLite`
/// does: of text that isn't UTF-8, or a schema that it doesn't understand.
pub(crate) fn is_damage(message: &str) -> bool {
    DAMAGE.iter().any(|start| message.starts_with(start))
        || message.starts_with("column ") && message.contains(" claims bytes ")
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
