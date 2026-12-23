// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Raw declarations for the parts of libmagic (`<magic.h>`, file 5.45) and
//! libc that this crate uses.  Everything here is `unsafe` to call; the
//! safe wrappers live in [`crate::magic`] and [`crate::capture`].

#![allow(non_camel_case_types, clippy::upper_case_acronyms, unsafe_code)]

use std::ffi::{c_char, c_int, c_void};

/// Opaque `struct magic_set`.
#[repr(C)]
pub struct magic_set {
    _private: [u8; 0],
}

/// `magic_t`.
pub type magic_t = *mut magic_set;

// libmagic is bound lazily (see `build.rs`): the generated stubs define the
// functions below and load the library on the first call, keeping it out of every
// start-up.
include!(concat!(env!("OUT_DIR"), "/lazy_magic.rs"));

unsafe extern "C" {
    // `safe fn`: takes no pointer and accepts every argument value.
    pub fn magic_open(flags: c_int) -> magic_t;
    pub fn magic_close(ms: magic_t);
    pub fn magic_descriptor(ms: magic_t, fd: c_int) -> *const c_char;
    pub fn magic_buffer(ms: magic_t, buf: *const c_void, len: usize) -> *const c_char;
    pub fn magic_error(ms: magic_t) -> *const c_char;
    pub fn magic_getflags(ms: magic_t) -> c_int;
    pub fn magic_setflags(ms: magic_t, flags: c_int) -> c_int;
    pub safe fn magic_version() -> c_int;
    pub fn magic_load(ms: magic_t, path: *const c_char) -> c_int;
    pub fn magic_getpath(magicfile: *const c_char, action: c_int) -> *const c_char;
    pub fn magic_load_buffers(
        ms: magic_t,
        bufs: *mut *mut c_void,
        sizes: *mut usize,
        nbufs: usize,
    ) -> c_int;
    pub fn magic_errno(ms: magic_t) -> c_int;
    pub fn magic_getparam(ms: magic_t, param: c_int, value: *mut c_void) -> c_int;
    pub fn magic_setparam(ms: magic_t, param: c_int, value: *const c_void) -> c_int;
}

#[cfg(not(target_env = "gnu"))]
unsafe extern "C" {
    pub fn dup(fd: c_int) -> c_int;
    pub fn dup2(oldfd: c_int, newfd: c_int) -> c_int;
    pub fn close(fd: c_int) -> c_int;
}

/// Opaque stdio `FILE`.
#[cfg(target_env = "gnu")]
#[repr(C)]
pub struct FILE {
    _private: [u8; 0],
}

/// glibc's `cookie_write_function_t`.
#[cfg(target_env = "gnu")]
pub type cookie_write_t = unsafe extern "C" fn(*mut c_void, *const c_char, usize) -> isize;

/// glibc's `cookie_io_functions_t` (`<stdio.h>`, `_GNU_SOURCE`).
#[cfg(target_env = "gnu")]
#[repr(C)]
pub struct cookie_io_functions_t {
    pub read: Option<unsafe extern "C" fn(*mut c_void, *mut c_char, usize) -> isize>,
    pub write: Option<cookie_write_t>,
    pub seek: Option<unsafe extern "C" fn(*mut c_void, *mut i64, c_int) -> c_int>,
    pub close: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
}

/// `_IONBF`.
#[cfg(target_env = "gnu")]
pub const IONBF: c_int = 2;

#[cfg(target_env = "gnu")]
unsafe extern "C" {
    /// glibc's `stderr` stream pointer (assignable there, unlike musl's).
    pub static mut stderr: *mut FILE;
    pub fn fopencookie(
        cookie: *mut c_void,
        mode: *const c_char,
        funcs: cookie_io_functions_t,
    ) -> *mut FILE;
    pub fn setvbuf(stream: *mut FILE, buf: *mut c_char, mode: c_int, size: usize) -> c_int;
    #[cfg(test)]
    pub fn fputs(s: *const c_char, stream: *mut FILE) -> c_int;
}
