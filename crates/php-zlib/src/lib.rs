// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! PHP's `ext/zlib` for phprust.
//!
//! Compression runs on [`zlib`], a Rust port of the zlib 1.3 that PHP
//! links, so every compressed byte matches PHP's output. `unsafe` code is in
//! three places: `dup()` and `strerror()` for gzFile streams (the private
//! `ffi` module), output buffers that are not zeroed first ([`codec`],
//! [`zlib`]), and `longest_match()`'s chain walk ([`zlib`]).
//!
//! * [`codec`] — `gzcompress()`/`gzuncompress()`, `gzdeflate()`/`gzinflate()`,
//!   `gzencode()`/`gzdecode()`, `zlib_encode()`/`zlib_decode()`.
//! * [`context`] — `deflate_init()`/`deflate_add()`,
//!   `inflate_init()`/`inflate_add()`, `inflate_get_status()`,
//!   `inflate_get_read_len()`.
//! * [`gz`] — [`gz::GzStream`], zlib's `gzFile` semantics over any
//!   `Read + Write + Seek` (the `compress.zlib://` wrapper and
//!   `gzopen()`/`gzread()`/`gzwrite()`/`gzseek()`/…).
//! * [`filter`] — the `zlib.inflate` / `zlib.deflate` stream filters for
//!   `php-streams`.
//! * [`output`] — `ob_gzhandler()`, `zlib.output_compression` and
//!   `zlib_get_coding_type()`.
//! * [`constants`] — every `ZLIB_*` constant.
//!
//! Failures are reported as [`Error`]: warnings carry the message without
//! the `function(): ` prefix (the VM adds it), exceptions carry PHP's full
//! message.

mod conv;
mod ffi;
pub mod zlib;

pub mod codec;
pub mod constants;
pub mod context;
pub mod error;
pub mod filter;
pub mod gz;
pub mod output;
pub mod wrapper;

pub use codec::{
    gzcompress, gzcompress_zstr, gzdecode, gzdecode_zstr, gzdeflate, gzdeflate_zstr, gzencode,
    gzencode_zstr, gzinflate, gzinflate_zstr, gzuncompress, gzuncompress_zstr, zlib_decode,
    zlib_decode_zstr, zlib_encode, zlib_encode_zstr,
};
pub use constants::{constants, z_error, zlib_vernum, zlib_version, ConstValue};
pub use context::{DeflateContext, InflateContext};
pub use error::{Error, Result};

// The unit tests measure what PHP's allocator is charged, as the binaries
// count it.
#[cfg(test)]
php_memlimit::install_global_allocator!();
