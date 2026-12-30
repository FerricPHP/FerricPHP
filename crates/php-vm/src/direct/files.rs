// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Direct leaf builtins: the functions of a file's name (`realpath()`,
//! `file_exists()`, `is_file()`, `stat()`, ...).
//!
//! The streams extension knows the wrappers, `open_basedir` and the stat and
//! realpath caches, so each function asks the hook it installs
//! ([`crate::ext::FileInPlaceFn`]) about a path given as a string. Anything
//! else (a value to convert, a null byte, a file whose absence warns, a
//! relative path for the stat family) is the framed call's.

use crate::ext::{file_fn, file_in_place};
use crate::vm::Vm;
use php_runtime::Value;

use super::Entry;

macro_rules! file_fns {
    ($($name:ident => $op:ident),* $(,)?) => {
        $(fn $name(vm: &Vm, args: &[&Value]) -> Option<Value> {
            match args {
                [path] => file_in_place(vm, file_fn::$op, path.as_str()?),
                _ => None,
            }
        })*
    };
}

file_fns! {
    realpath => REALPATH, file_exists => EXISTS, is_file => IS_FILE, is_dir => IS_DIR,
    is_link => IS_LINK, is_readable => IS_READABLE, is_writable => IS_WRITABLE,
    filesize => FILESIZE, filemtime => FILEMTIME, stat => STAT, lstat => LSTAT,
}

/// This group's functions.
pub(super) const ENTRIES: &[Entry] = &[
    (b"realpath", realpath),
    (b"file_exists", file_exists),
    (b"is_file", is_file),
    (b"is_dir", is_dir),
    (b"is_link", is_link),
    (b"is_readable", is_readable),
    (b"is_writable", is_writable),
    (b"is_writeable", is_writable),
    (b"filesize", filesize),
    (b"filemtime", filemtime),
    (b"stat", stat),
    (b"lstat", lstat),
];
