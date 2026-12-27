// Derived from php-src ext/bz2/bz2.c. Similarity metric to original: 7%
//   Copyright © The PHP Group and Contributors. Author: Sterling Hughes <sterling@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `ext/bz2`: `bzcompress()`/`bzdecompress()`, `bzopen()` and the bz2
//! stream functions, the `compress.bzip2://` wrapper and the `bzip2.*`
//! filters. Registered by [`crate::Bz2`].

use php_runtime::Owned;
use std::rc::Rc;

use php_bz2::filter::Bz2FilterFactory;
use php_bz2::wrapper::{bz_error, bzopen_path, bzopen_stream, bzread_length, Bz2Wrapper};
use php_bz2::{BZ_FINISH, BZ_FINISH_OK, BZ_OK, BZ_OUTBUFF_FULL, BZ_STREAM_END};
use php_ext_streams::{bridge, res};
use php_runtime::{Value, ZArray, ZStr};
use php_vm::ext::{Args, ModuleBuilder, VmResult};
use php_vm::Vm;

use crate::bytes;

/// Maps a `php-bz2` failure to PHP (warning + `false`, or an exception).
fn bz2_error(vm: &mut Vm, e: &php_bz2::Error) -> VmResult<Value> {
    use php_bz2::Error as E;
    match e {
        E::Warning(m) => {
            vm.php_warning(m)?;
            Ok(Value::Bool(false))
        }
        E::ValueError(m) => Err(vm.throw("ValueError", m)),
        E::TypeError(m) => Err(vm.throw("TypeError", m)),
        E::Error(m) => Err(vm.throw("Error", m)),
    }
}

/// `_ZSTR_HEADER_SIZE`: a `zend_string`'s bytes start after it.
const ZSTR_HEADER: usize = 24;

/// `MIN(ZSTR_MAX_LEN, UINT_MAX)`: libbz2 counts in 32 bits.
const MAX_LEN: usize = u32::MAX as usize;

/// `ZEND_MM_ALIGNED_SIZE(_ZSTR_STRUCT_SIZE(len))`.
fn zstr_struct(len: usize) -> usize {
    (ZSTR_HEADER + len + 1 + 7) & !7
}

/// Grows `buf`, the buffer of a `zend_string` under construction, to
/// `bytes` bytes, as a fallible `zend_string_*falloc()` does: `false`, with
/// the `memory_limit` violation recorded for `RETURN_OOM()`, when the
/// growth does not fit.
fn grow(buf: &mut Vec<u64>, bytes: usize) -> bool {
    let words = bytes.div_ceil(8);
    let more = words.saturating_sub(buf.len());
    if php_memlimit::fallible(|| buf.try_reserve_exact(more)).is_err() {
        return false;
    }
    buf.resize(words, 0);
    true
}

/// The bytes of a `zend_string` buffer, header included.
fn bytes_of(buf: &mut [u64]) -> &mut [u8] {
    // SAFETY: the words are initialised, `u8` has no alignment or validity
    // requirement, and the slice covers exactly the words' memory.
    unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), buf.len() * 8) }
}

/// `RETURN_OOM()` after a fallible allocation failed.
fn oom(vm: &mut Vm) -> php_vm::Throw {
    let msg =
        php_memlimit::check().map_or_else(|| "Out of memory".to_string(), |over| over.to_string());
    vm.raise_memory_limit(&msg)
}

/// `bzcompress()`: compresses into a `zend_string_falloc()`ed buffer of
/// `len + len / 100 + 600` bytes, which the result keeps (C does not
/// shrink it), with libbz2's own (uncounted) state.
fn bzcompress(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let data = a.str(0);
    let block = if a.has(1) { a.int(1) } else { 4 };
    let work = if a.has(2) { a.int(2) } else { 0 };
    if !(1..=9).contains(&block) {
        return Err(a.value_error(vm, 2, "must be between 1 and 9"));
    }
    if !(0..=250).contains(&work) {
        return Err(a.value_error(vm, 3, "must be between 0 and 250"));
    }
    let src = data.as_bytes();
    let Some(dest_len) = src
        .len()
        .checked_add(src.len() / 100 + 600)
        .filter(|&l| l <= MAX_LEN)
    else {
        return Err(a.value_error(
            vm,
            1,
            &format!("must have a length less than or equal to {MAX_LEN}"),
        ));
    };
    // zend_string_falloc(dest_len, 0, true).
    let mut dest = Vec::new();
    if !grow(&mut dest, ZSTR_HEADER + dest_len + 1) {
        return Err(oom(vm));
    }
    // BZ2_bzBuffToBuffCompress(); libbz2 malloc()s its state.
    let code = match php_bz2::BzStream::compress_init(
        i32::try_from(block).unwrap_or(4),
        i32::try_from(work).unwrap_or(0),
        false,
    ) {
        Ok(mut z) => {
            let out = &mut bytes_of(&mut dest)[ZSTR_HEADER..ZSTR_HEADER + dest_len];
            let step = z.compress(src, out, BZ_FINISH);
            z.end();
            match step.status {
                BZ_STREAM_END => {
                    return Ok(Value::Str(ZStr::from_block_buffer(dest, step.produced)));
                }
                BZ_FINISH_OK => BZ_OUTBUFF_FULL,
                st => st,
            }
        }
        Err(code) => code,
    };
    drop(dest);
    Ok(Value::Int(i64::from(code)))
}

/// `bzdecompress()`: decompresses into a buffer of twice the input's size,
/// grown by the input's size each time it fills, then cut to the result,
/// with `zend_string_safe_falloc()`'s and `zend_string_safe_frealloc()`'s
/// sizes (`n * m + ZEND_MM_ALIGNED_SIZE(_ZSTR_STRUCT_SIZE(l))`), so the
/// result, its growth and the peak are C's.
fn bzdecompress(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let data = a.str(0);
    let small = a.bool(1);
    let src = data.as_bytes();
    let n = src.len();
    if n > MAX_LEN {
        return Err(a.value_error(
            vm,
            1,
            &format!("must have a length less than or equal to {MAX_LEN}"),
        ));
    }
    // libbz2 malloc()s its state (bzalloc NULL).
    let Ok(mut z) = php_bz2::BzStream::decompress_init(small, false) else {
        return Ok(Value::Bool(false));
    };
    // In most cases bz2 offers at least 2:1 compression:
    // zend_string_safe_falloc(n, 2, 1, 0).
    let mut dest = Vec::new();
    if !grow(&mut dest, 2 * n + zstr_struct(1)) {
        z.end();
        return Err(oom(vm));
    }
    let mut avail = 2 * n;
    let (mut pos, mut size) = (0usize, 0usize);
    let status = loop {
        let out = &mut bytes_of(&mut dest)[ZSTR_HEADER + size..ZSTR_HEADER + size + avail];
        let step = z.decompress(&src[pos..], out);
        pos += step.consumed;
        size += step.produced;
        if !(step.status == BZ_OK && pos < n) {
            break step.status;
        }
        // Compression is better than 2:1: room for `n` more bytes,
        // zend_string_safe_frealloc(dest, 1, n + 1, size, 0).
        avail = n;
        if !grow(&mut dest, n + 1 + zstr_struct(size)) {
            z.end();
            return Err(oom(vm));
        }
    };
    let r = if status == BZ_STREAM_END || status == BZ_OK {
        // zend_string_safe_frealloc(dest, 1, size, 1, 0).
        let words = (size + zstr_struct(1)).div_ceil(8);
        dest.truncate(words);
        dest.shrink_to(words);
        Value::Str(ZStr::from_block_buffer(dest, size))
    } else {
        drop(dest);
        Value::Int(i64::from(status))
    };
    z.end();
    Ok(r)
}

fn bzopen(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let mode = a.str(1);
    let m = mode.as_bytes();
    if m.len() != 1 || (m[0] != b'r' && m[0] != b'w') {
        return Err(a.value_error(vm, 2, "must be either \"r\" or \"w\""));
    }
    let stream = match a.at(0).into_owned() {
        Owned::Str(file) => {
            let r = bridge::run(vm, || bzopen_path(file.as_bytes(), m, None))?;
            match r {
                Ok(s) => s,
                Err(e) => return bz2_error(vm, &e),
            }
        }
        Owned::Resource(r) => {
            let cell = res::stream_of_resource(vm, a, &r)?;
            let r = res::with_stream(vm, &cell, |s| bzopen_stream(s, m))?;
            match r {
                Some(Ok(s)) => s,
                Some(Err(e)) => return bz2_error(vm, &e),
                None => None,
            }
        }
        other => {
            let given = bridge::given_type(&Value::from(other));
            return Err(a.type_error(
                vm,
                1,
                &format!("must be of type string or file-resource, {given} given"),
            ));
        }
    };
    Ok(stream.map_or(Value::Bool(false), |s| res::new_stream(s, None)))
}

fn bzread(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let cell = res::stream_arg(vm, a, 0)?;
    let len = if a.has(1) { a.int(1) } else { 1024 };
    let len = match bzread_length(len) {
        Ok(l) => l,
        Err(e) => return bz2_error(vm, &e),
    };
    let r = res::with_stream(vm, &cell, |s| s.read_vec(len))?.flatten();
    Ok(r.map_or(Value::Bool(false), bytes))
}

/// `php_bz2_error()`: `(errno, errstr)` of the bz2 stream argument.
fn error_info(vm: &mut Vm, a: &Args, func: &str) -> VmResult<Result<(i64, &'static str), Value>> {
    let cell = res::stream_arg(vm, a, 0)?;
    let r = res::with_stream(vm, &cell, |s| bz_error(func, s))?;
    match r {
        Some(Ok(info)) => Ok(Ok(info)),
        Some(Err(e)) => bz2_error(vm, &e).map(Err),
        None => Ok(Err(Value::Bool(false))),
    }
}

fn bzerrno(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(match error_info(vm, a, "bzerrno")? {
        Ok((n, _)) => Value::Int(n),
        Err(v) => v,
    })
}

fn bzerrstr(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(match error_info(vm, a, "bzerrstr")? {
        Ok((_, s)) => bytes(s),
        Err(v) => v,
    })
}

fn bzerror(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(match error_info(vm, a, "bzerror")? {
        Ok((n, s)) => {
            let mut arr = ZArray::new();
            arr.make_mut().insert(ZStr::from("errno"), Value::Int(n));
            arr.make_mut().insert(ZStr::from("errstr"), bytes(s));
            Value::Array(arr)
        }
        Err(v) => v,
    })
}

/// Registers `ext/bz2`, its functions in the order of bz2.stub.php
/// (`get_extension_funcs()`, the function table): `bzopen`, `bzread`, the
/// stream aliases `bzwrite`, `bzflush`, `bzclose`, then the rest.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    php_streams::wrapper::register_global(b"compress.bzip2", Rc::new(Bz2Wrapper));
    php_streams::wrapper::register_filter_global("bzip2.*", Rc::new(Bz2FilterFactory));
    m.function_static("bzopen($file, string $mode)", bzopen)
        .function_static("bzread($bz, int $length = 1024): string|false", bzread);
    for (sig, target) in [
        (
            "bzwrite($bz, string $data, ?int $length = null): int|false",
            "fwrite",
        ),
        ("bzflush($bz): bool", "fflush"),
        ("bzclose($bz): bool", "fclose"),
    ] {
        crate::falias(m, sig, target);
    }
    m.function_static("bzerrno($bz): int", bzerrno)
        .function_static("bzerrstr($bz): string", bzerrstr)
        .function_static("bzerror($bz): array", bzerror)
        .function_static(
            "bzcompress(string $data, int $block_size = 4, int $work_factor = 0): string|int",
            bzcompress,
        )
        .function_static(
            "bzdecompress(string $data, bool $use_less_memory = false): string|int|false",
            bzdecompress,
        );
}
