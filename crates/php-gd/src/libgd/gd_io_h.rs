// Derived from php-src ext/gd/libgd/gd_io.h (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! The gdIOCtx abstraction: a byte source/sink every libgd format reader and
//! writer goes through.
//!
//! C's `gdIOCtx` is a struct of function pointers plus a `data` pointer; here
//! it is a trait, and each context (dynamic memory buffer, file, source/sink)
//! is a type implementing it. C's `gd_free` member is the implementor's
//! `Drop`. Readers and writers take `ctx: &mut dyn GdIoCtx`.

/// C's `EOF`, which `get_c` returns at end of input.
pub(crate) const EOF: i32 = -1;

/// gdIOCtx: the I/O context. Each method is the function pointer of the same
/// name in C (`getC`, `getBuf`, `putC`, `putBuf`, `seek`, `tell`).
pub(crate) trait GdIoCtx {
    /// `getC`: the next byte (0..=255), or [`EOF`] at end of input.
    fn get_c(&mut self) -> i32;
    /// `getBuf`: reads up to `buf.len()` bytes into `buf`; returns the count
    /// read, 0 or `EOF` (-1) at end of input, as the C context does.
    fn get_buf(&mut self, buf: &mut [u8]) -> i32;
    /// `putC`: writes one byte (C passes an int and stores its low byte).
    fn put_c(&mut self, c: i32);
    /// `putBuf`: writes `buf`; returns the count written (C's int result).
    fn put_buf(&mut self, buf: &[u8]) -> i32;
    /// `seek`: moves to absolute position `pos`; 1 on success, 0 on failure.
    fn seek(&mut self, pos: i32) -> i32;
    /// `tell`: the current position (C's `long`).
    fn tell(&mut self) -> i64;
}
