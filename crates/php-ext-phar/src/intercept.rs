// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `Phar::interceptFileFuncs()` (`func_interceptors.c`).
//!
//! Like PHP, the interceptors are installed at module startup by wrapping
//! the current handlers of the file functions; each wrapper consults
//! `php_phar::intercept` (which is inert until `interceptFileFuncs()` was
//! called and a phar is executing) and falls back to the original handler.

use php_runtime::Owned;
use std::cell::Cell;
use std::rc::Rc;

use php_ext_streams::bridge;
use php_phar::intercept::{self as ic, InterceptStat, StatKind};
use php_runtime::{Value, ZStr};
use php_streams::stat::StatBuf;
use php_vm::ext::{Args, ModuleBuilder, NativeFn, VmResult};
use php_vm::func::Func;
use php_vm::Vm;

use crate::util::{bytes, executed};

/// The number of intercepted functions: [`PLAIN_FUNCS`], then [`STAT_FUNCS`].
const SLOTS: usize = 22;

thread_local! {
    // The original handler of each intercepted function, in its own slot
    // (`PHAR_G(orig_fopen)` and the others), read on every call.
    static ORIG: [Cell<Option<NativeFn>>; SLOTS] = const { [const { Cell::new(None) }; SLOTS] };
}

fn orig(slot: usize, vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    match ORIG.with(|o| o.get(slot).and_then(Cell::get)) {
        Some(f) => f(vm, a),
        None => Ok(Value::Bool(false)),
    }
}

/// Replaces the handler of `name`, keeping its signature; the original
/// goes to `slot`.
fn wrap(vm: &mut Vm, slot: usize, name: &'static str, handler: NativeFn) {
    let Some(b) = vm.native_function(name) else {
        return;
    };
    ORIG.with(|o| {
        if let Some(s) = o.get(slot) {
            s.set(Some(b.handler));
        }
    });
    let mut nb = (*b).clone();
    nb.handler = handler;
    vm.functions
        .insert(ZStr::from(name), Func::Builtin(Rc::new(nb)));
}

/// The first argument as a path, when it is a string.
fn path_of(a: &Args) -> Option<Vec<u8>> {
    match a.at(0).into_owned() {
        Owned::Str(s) => Some(s.as_bytes().to_vec()),
        _ => None,
    }
}

fn replace_path(a: &mut Args, p: Vec<u8>) {
    if let Some(slot) = a.values.get_mut(0) {
        *slot = bytes(p);
    }
}

macro_rules! path_fn {
    ($fn:ident, $slot:literal, $use_inc:expr) => {
        fn $fn(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
            if php_phar::registry::intercepted() {
                if let Some(p) = path_of(a) {
                    #[allow(clippy::redundant_closure_call)]
                    let use_inc = ($use_inc)(&*a);
                    let ex = executed(vm);
                    let inc = vm.ini_string("include_path").unwrap_or_default();
                    if let Some(np) = ic::relative_path(&p, use_inc, ex.as_deref(), &inc) {
                        replace_path(a, np);
                    }
                }
            }
            orig($slot, vm, a)
        }
    };
}

path_fn!(fopen, 0, |a: &Args| a.has(2)
    && matches!(a.at(2).into_owned(), Owned::Bool(true)));
path_fn!(file_get_contents, 1, |a: &Args| a.has(1)
    && matches!(a.at(1).into_owned(), Owned::Bool(true)));
path_fn!(readfile, 2, |a: &Args| a.has(1)
    && matches!(a.at(1).into_owned(), Owned::Bool(true)));

fn opendir(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    if php_phar::registry::intercepted() {
        if let Some(p) = path_of(a) {
            let ex = executed(vm);
            if let Some(np) = ic::opendir_path(&p, ex.as_deref()) {
                replace_path(a, np);
            }
        }
    }
    orig(3, vm, a)
}

fn is_file(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    if php_phar::registry::intercepted() {
        if let Some(p) = path_of(a) {
            let ex = executed(vm);
            if let Some(b) = ic::is_file(&p, ex.as_deref()) {
                return Ok(Value::Bool(b));
            }
        }
    }
    orig(4, vm, a)
}

fn is_link(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    if php_phar::registry::intercepted() {
        if let Some(p) = path_of(a) {
            let ex = executed(vm);
            if let Some(b) = ic::is_link(&p, ex.as_deref()) {
                return Ok(Value::Bool(b));
            }
        }
    }
    orig(5, vm, a)
}

/// `phar_fancy_stat()`.
fn fancy_stat(sb: &StatBuf, kind: StatKind) -> Value {
    use php_streams::stat::mode as m;
    let uid = i64::from(php_streams::sys::uid());
    let gid = i64::from(php_streams::sys::gid());
    let (mut r, mut w, mut x) = (0o004, 0o002, 0o001);
    if sb.uid == uid {
        (r, w, x) = (0o400, 0o200, 0o100);
    } else if sb.gid == gid {
        (r, w, x) = (0o040, 0o020, 0o010);
    }
    match kind {
        StatKind::Perms => Value::Int(sb.mode),
        StatKind::Inode => Value::Int(sb.ino),
        StatKind::Size => Value::Int(sb.size),
        StatKind::Owner => Value::Int(sb.uid),
        StatKind::Group => Value::Int(sb.gid),
        StatKind::Atime => Value::Int(sb.atime),
        StatKind::Mtime => Value::Int(sb.mtime),
        StatKind::Ctime => Value::Int(sb.ctime),
        StatKind::Type => {
            let t = match sb.mode & m::S_IFMT {
                x if x == m::S_IFDIR => "dir",
                x if x == m::S_IFLNK => "link",
                _ => "file",
            };
            bytes(t)
        }
        StatKind::IsWritable => Value::Bool(sb.mode & w != 0),
        StatKind::IsReadable => Value::Bool(sb.mode & r != 0),
        StatKind::IsExecutable => Value::Bool(sb.mode & x != 0),
        StatKind::Exists => Value::Bool(true),
        StatKind::IsDir => Value::Bool(sb.mode & m::S_IFMT == m::S_IFDIR),
        StatKind::Lstat | StatKind::Stat => bridge::from_lib(&sb.to_value()),
    }
}

fn stat_common(slot: usize, kind: StatKind, vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    if php_phar::registry::intercepted() {
        if let Some(p) = path_of(a) {
            let ex = executed(vm);
            match ic::file_stat(&p, kind, ex.as_deref()) {
                InterceptStat::Skip => {}
                InterceptStat::Bool(b) => return Ok(Value::Bool(b)),
                InterceptStat::Stat(sb) => return Ok(fancy_stat(&sb, kind)),
                InterceptStat::Warn(w) => {
                    vm.php_warning(&w)?;
                    return Ok(Value::Bool(false));
                }
            }
        }
    }
    orig(slot, vm, a)
}

macro_rules! stat_fns {
    ($($fn:ident => ($name:literal, $kind:ident, $slot:literal)),* $(,)?) => {
        $(fn $fn(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
            stat_common($slot, StatKind::$kind, vm, a)
        })*

        const STAT_FUNCS: &[(usize, &str, NativeFn)] = &[$(($slot, $name, $fn)),*];
    };
}

stat_fns! {
    file_exists => ("file_exists", Exists, 6),
    fileperms => ("fileperms", Perms, 7),
    fileinode => ("fileinode", Inode, 8),
    filesize => ("filesize", Size, 9),
    fileowner => ("fileowner", Owner, 10),
    filegroup => ("filegroup", Group, 11),
    fileatime => ("fileatime", Atime, 12),
    filemtime => ("filemtime", Mtime, 13),
    filectime => ("filectime", Ctime, 14),
    filetype => ("filetype", Type, 15),
    is_writable => ("is_writable", IsWritable, 16),
    is_readable => ("is_readable", IsReadable, 17),
    is_executable => ("is_executable", IsExecutable, 18),
    is_dir => ("is_dir", IsDir, 19),
    lstat => ("lstat", Lstat, 20),
    stat => ("stat", Stat, 21),
}

/// The intercepted functions besides [`STAT_FUNCS`], with their slots.
const PLAIN_FUNCS: [(usize, &str, NativeFn); 6] = [
    (0, "fopen", fopen),
    (1, "file_get_contents", file_get_contents),
    (2, "readfile", readfile),
    (3, "opendir", opendir),
    (4, "is_file", is_file),
    (5, "is_link", is_link),
];

/// Installs the interceptors (module startup).
pub fn install(m: &mut ModuleBuilder<'_>) {
    let vm = m.vm();
    for (slot, name, f) in PLAIN_FUNCS.into_iter().chain(STAT_FUNCS.iter().copied()) {
        wrap(vm, slot, name, f);
    }
    debug_assert_eq!(ic::INTERCEPTED_FUNCTIONS.len(), SLOTS);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every intercepted function keeps its original handler in a slot of
    /// its own, and every name `php_phar` intercepts has one.
    #[test]
    fn each_interceptor_has_its_own_slot() {
        let mut seen = [false; SLOTS];
        for &(slot, name, _) in PLAIN_FUNCS.iter().chain(STAT_FUNCS) {
            assert!(!seen[slot], "slot {slot} taken twice ({name})");
            seen[slot] = true;
            assert!(ic::INTERCEPTED_FUNCTIONS.contains(&name), "{name}");
        }
        assert!(seen.iter().all(|&s| s));
    }
}
