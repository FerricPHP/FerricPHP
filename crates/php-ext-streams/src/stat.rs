// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `ext/standard/filestat.c`: the stat family, permissions, ownership,
//! `touch()` and disk space.

use php_runtime::{HashTable, Owned, Value, ZArray, ZStr};
use php_streams::filestat::{self as lib, FsType, Principal, StatResult};
use php_streams::stat::StatBuf;
use php_vm::ext::{file_fn, Args, ModuleBuilder, VmResult};
use php_vm::Vm;

use crate::bridge;
use crate::files::arg_error;
use crate::res::path_arg;

/// The array of `stat()` (`php_stat`'s `FS_STAT`): the thirteen values by
/// number, then by name.
fn stat_array(sb: &StatBuf) -> Value {
    const NAMES: [&str; 13] = [
        "dev", "ino", "mode", "nlink", "uid", "gid", "rdev", "size", "atime", "mtime", "ctime",
        "blksize", "blocks",
    ];
    let vals = sb.values();
    let mut t = HashTable::with_capacity_mixed(2 * vals.len());
    for (i, v) in (0i64..).zip(vals) {
        t.insert(i, Value::Int(v));
    }
    for (name, v) in NAMES.iter().zip(vals) {
        t.insert(ZStr::intern_permanent(name), Value::Int(v));
    }
    Value::Array(ZArray::from_table(t))
}

/// A stat function of a path without a null byte, where no wrapper,
/// `open_basedir` or warning comes in ([`lib::plain_stat`]).
fn plain_stat(vm: &Vm, path: &[u8], ty: FsType) -> Option<Value> {
    bridge::sync_settings(vm);
    Some(match lib::plain_stat(path, ty)? {
        StatResult::Bool(b) => Value::Bool(b),
        StatResult::Int(i) => Value::Int(i),
        StatResult::Stat(sb) => stat_array(&sb),
        StatResult::Str(_) => return None,
    })
}

/// The [`php_vm::ext::FileInPlaceFn`] of the functions here and of
/// `realpath()`. A path with a null byte throws, a file that is not there
/// may warn, a stream wrapper runs its own code and `open_basedir` warns:
/// the framed call's, all of them.
fn in_place(vm: &Vm, op: u8, path: &ZStr) -> Option<Value> {
    let path = path.as_bytes();
    if php_streams::util::has_nul(path) {
        return None;
    }
    let ty = match op {
        file_fn::REALPATH => {
            bridge::sync_settings(vm);
            return crate::files::plain_realpath(path);
        }
        file_fn::EXISTS => FsType::Exists,
        file_fn::IS_FILE => FsType::IsFile,
        file_fn::IS_DIR => FsType::IsDir,
        file_fn::IS_LINK => FsType::IsLink,
        file_fn::IS_READABLE => FsType::IsR,
        file_fn::IS_WRITABLE => FsType::IsW,
        file_fn::FILESIZE => FsType::Size,
        file_fn::FILEMTIME => FsType::Mtime,
        file_fn::STAT => FsType::Stat,
        file_fn::LSTAT => FsType::Lstat,
        _ => return None,
    };
    plain_stat(vm, path, ty)
}

fn stat_fn(vm: &mut Vm, a: &Args, ty: FsType) -> VmResult<Value> {
    // (Lent by the call, as a rule.)
    let made;
    let path = if let Some(path) = a.values.first().and_then(Value::as_str) {
        path
    } else {
        made = a.zstr(0);
        &made
    };
    if php_streams::util::has_nul(path.as_bytes()) {
        return Err(a.value_error(vm, 1, "must not contain any null bytes"));
    }
    if let Some(v) = plain_stat(vm, path.as_bytes(), ty) {
        return Ok(v);
    }
    let r = bridge::run(vm, || lib::php_stat(path.as_bytes(), ty))?;
    Ok(bridge::from_lib(&r.to_value()))
}

macro_rules! stat_fns {
    ($($name:ident => $ty:ident),* $(,)?) => {
        $(fn $name(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
            stat_fn(vm, a, FsType::$ty)
        })*
    };
}

stat_fns! {
    fileperms => Perms, fileinode => Inode, filesize => Size, fileowner => Owner,
    filegroup => Group, fileatime => Atime, filemtime => Mtime, filectime => Ctime,
    filetype => Type, is_writable => IsW, is_readable => IsR, is_executable => IsX,
    is_file => IsFile, is_dir => IsDir, is_link => IsLink, file_exists => Exists,
    lstat => Lstat, stat => Stat,
}

fn clearstatcache(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let clear = a.bool(0);
    let f = if a.has(1) {
        Some(path_arg(vm, a, 1)?)
    } else {
        None
    };
    lib::clearstatcache(clear, f.as_deref());
    Ok(Value::Null)
}

fn principal(a: &Args, n: usize) -> Principal {
    match a.at(n).into_owned() {
        Owned::Int(i) => Principal::Id(i),
        v => Principal::Name(
            Value::from(v)
                .as_str()
                .map(|s| s.as_bytes().to_vec())
                .unwrap_or_default(),
        ),
    }
}

fn chown_fn(vm: &mut Vm, a: &Args, f: fn(&[u8], &Principal) -> bool) -> VmResult<Value> {
    let path = path_arg(vm, a, 0)?;
    let who = principal(a, 1);
    let r = bridge::run(vm, || f(&path, &who))?;
    Ok(Value::Bool(r))
}

fn chown(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    chown_fn(vm, a, lib::chown)
}

fn chgrp(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    chown_fn(vm, a, lib::chgrp)
}

fn lchown(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    chown_fn(vm, a, lib::lchown)
}

fn lchgrp(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    chown_fn(vm, a, lib::lchgrp)
}

fn chmod(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let path = path_arg(vm, a, 0)?;
    let mode = a.int(1);
    let r = bridge::run(vm, || lib::chmod(&path, mode))?;
    Ok(Value::Bool(r))
}

fn touch(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let path = path_arg(vm, a, 0)?;
    let mtime = a.opt(1).map(|_| a.int(1));
    let atime = a.opt(2).map(|_| a.int(2));
    match bridge::run(vm, || lib::touch(&path, mtime, atime))? {
        Ok(b) => Ok(Value::Bool(b)),
        Err(e) => Err(arg_error(vm, a, &e)),
    }
}

fn disk_fn(vm: &mut Vm, a: &Args, total: bool) -> VmResult<Value> {
    let path = path_arg(vm, a, 0)?;
    let r = bridge::run(vm, || lib::disk_space(&path, total))?;
    Ok(r.map_or(Value::Bool(false), Value::Float))
}

fn disk_free_space(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    disk_fn(vm, a, false)
}

fn disk_total_space(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    disk_fn(vm, a, true)
}

/// Registers the functions of this module.
pub fn register(m: &mut ModuleBuilder<'_>) {
    php_vm::ext::set_file_in_place_hook(in_place);
    for (name, ret, f) in [
        ("fileatime", "int|false", fileatime as php_vm::ext::NativeFn),
        ("filectime", "int|false", filectime),
        ("filegroup", "int|false", filegroup),
        ("fileinode", "int|false", fileinode),
        ("filemtime", "int|false", filemtime),
        ("fileowner", "int|false", fileowner),
        ("fileperms", "int|false", fileperms),
        ("filesize", "int|false", filesize),
        ("filetype", "string|false", filetype),
        ("file_exists", "bool", file_exists),
        ("is_writable", "bool", is_writable),
        ("is_writeable", "bool", is_writable),
        ("is_readable", "bool", is_readable),
        ("is_executable", "bool", is_executable),
        ("is_file", "bool", is_file),
        ("is_dir", "bool", is_dir),
        ("is_link", "bool", is_link),
        ("stat", "array|false", stat),
        ("lstat", "array|false", lstat),
    ] {
        m.function(&format!("{name}(string $filename): {ret}"), f);
    }
    m.function_static("chown(string $filename, string|int $user): bool", chown)
        .function_static("chgrp(string $filename, string|int $group): bool", chgrp)
        .function_static("lchown(string $filename, string|int $user): bool", lchown)
        .function_static("lchgrp(string $filename, string|int $group): bool", lchgrp)
        .function_static("chmod(string $filename, int $permissions): bool", chmod)
        .function_static(
            "touch(string $filename, ?int $mtime = null, ?int $atime = null): bool",
            touch,
        )
        .function_static(
            "clearstatcache(bool $clear_realpath_cache = false, string $filename = \"\"): void",
            clearstatcache,
        )
        .function_static(
            "disk_total_space(string $directory): float|false",
            disk_total_space,
        )
        .function_static(
            "disk_free_space(string $directory): float|false",
            disk_free_space,
        )
        .function_static(
            "diskfreespace(string $directory): float|false",
            disk_free_space,
        );
}
