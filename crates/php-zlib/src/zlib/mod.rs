// Derived from zlib 1.3 zlib.h and zutil.c.
//   zlib.h: Copyright (C) 1995-2023 Jean-loup Gailly and Mark Adler
//   zutil.c: Copyright (C) 1995-2017 Jean-loup Gailly
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Zlib
//! zlib 1.3 in Rust: the part of it PHP reaches (`deflateInit2()`,
//! `deflate()`, `deflateParams()`, `deflateSetDictionary()`,
//! `deflateReset()`, `deflateEnd()`, their inflate counterparts and the
//! check values). Its compressed output, return codes and messages are
//! zlib 1.3's, byte for byte.
//!
//! [`ZStream`] keeps the interface the crate used over the C library: the
//! input and output buffers are passed on every call, and a [`Step`] says
//! what the call did. `unsafe` is only where the output buffer need not be
//! initialized ([`Io::output`]) and in `longest_match()`'s chain walk.

use std::mem::MaybeUninit;

mod checksum;
mod deflate;
mod inflate;
mod inftrees;
#[cfg(test)]
mod oracle_tests;
mod trees;

pub use checksum::{adler32, crc32};
pub(crate) use deflate::State as DeflateState;
pub(crate) use inflate::State as InflateState;

pub(crate) const Z_NO_FLUSH: i32 = 0;
pub(crate) const Z_PARTIAL_FLUSH: i32 = 1;
pub(crate) const Z_FULL_FLUSH: i32 = 3;
pub(crate) const Z_FINISH: i32 = 4;
pub(crate) const Z_BLOCK: i32 = 5;
pub(crate) const Z_TREES: i32 = 6;
pub(crate) const Z_OK: i32 = 0;
pub(crate) const Z_STREAM_END: i32 = 1;
pub(crate) const Z_NEED_DICT: i32 = 2;
pub(crate) const Z_STREAM_ERROR: i32 = -2;
pub(crate) const Z_DATA_ERROR: i32 = -3;
pub(crate) const Z_MEM_ERROR: i32 = -4;
pub(crate) const Z_BUF_ERROR: i32 = -5;
pub(crate) const Z_FILTERED: i32 = 1;
pub(crate) const Z_HUFFMAN_ONLY: i32 = 2;
pub(crate) const Z_RLE: i32 = 3;
pub(crate) const Z_FIXED: i32 = 4;
pub(crate) const Z_DEFLATED: i32 = 8;

/// The zlib version this port follows (`ZLIB_VERSION`).
pub const ZLIB_VERSION: &str = "1.3";

/// `ERR_MSG(err)`: zutil.c's `z_errmsg[Z_NEED_DICT - err]`.
pub(crate) fn err_msg(err: i32) -> &'static str {
    match err {
        Z_NEED_DICT => "need dictionary",
        Z_STREAM_END => "stream end",
        -1 => "file error",
        Z_STREAM_ERROR => "stream error",
        Z_DATA_ERROR => "data error",
        Z_MEM_ERROR => "insufficient memory",
        Z_BUF_ERROR => "buffer error",
        -6 => "incompatible version",
        _ => "",
    }
}

/// `dst.copy_from_slice(src)`, for a `dst` that need not be initialized.
#[inline]
fn write_slice(dst: &mut [MaybeUninit<u8>], src: &[u8]) {
    assert_eq!(dst.len(), src.len());
    // SAFETY: both are `src.len()` bytes long, and a `&mut` and a `&` do not
    // overlap.
    unsafe {
        std::ptr::copy_nonoverlapping(src.as_ptr(), dst.as_mut_ptr().cast(), src.len());
    }
}

/// `src` as bytes.
///
/// # Safety
/// Every byte of `src` is initialized.
#[inline]
unsafe fn assume_init(src: &[MaybeUninit<u8>]) -> &[u8] {
    // SAFETY: `MaybeUninit<u8>` has the layout of `u8`, and the bytes are
    // initialized (contract).
    unsafe { &*(std::ptr::from_ref(src) as *const [u8]) }
}

/// `buf` as an output buffer.
///
/// # Safety
/// Only initialized bytes are written to it.
unsafe fn as_output(buf: &mut [u8]) -> &mut [MaybeUninit<u8>] {
    // SAFETY: `MaybeUninit<u8>` has the layout of `u8`; no byte becomes
    // uninitialized (contract).
    unsafe { &mut *(std::ptr::from_mut(buf) as *mut [MaybeUninit<u8>]) }
}

/// The `next_in`/`avail_in`/`next_out`/`avail_out` fields of a
/// `z_stream` for one call: positions into the caller's buffers. The output
/// need not be initialized; the bytes up to `next_out` are.
pub(crate) struct Io<'a> {
    pub input: &'a [u8],
    pub next_in: usize,
    pub output: &'a mut [MaybeUninit<u8>],
    pub next_out: usize,
}

impl Io<'_> {
    #[inline]
    #[allow(clippy::cast_possible_truncation)]
    pub fn avail_in(&self) -> u32 {
        (self.input.len() - self.next_in) as u32
    }

    #[inline]
    #[allow(clippy::cast_possible_truncation)]
    pub fn avail_out(&self) -> u32 {
        (self.output.len() - self.next_out) as u32
    }
}

/// zlib's `uInt` buffer lengths: a call sees at most 4 GiB - 1 bytes.
fn clamp(len: usize) -> usize {
    len.min(u32::MAX as usize)
}

/// What a single `deflate()`/`inflate()` call did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// The zlib return code (`Z_OK`, `Z_STREAM_END`, …).
    pub status: i32,
    /// Bytes of input consumed.
    pub consumed: usize,
    /// Bytes of output produced.
    pub produced: usize,
}

/// The `z_stream` fields that outlive `deflateEnd()`/`inflateEnd()`,
/// which free the state and leave these.
#[derive(Debug, Clone, Copy, Default)]
struct Ended {
    total_in: u64,
    total_out: u64,
    adler: u32,
    msg: Option<&'static str>,
}

#[derive(Debug)]
enum Inner {
    Deflate(Box<deflate::State>),
    Inflate(Box<inflate::State>),
    /// After `*End()`: the state is freed, as C's is.
    Ended(Ended),
}

/// A deflate or inflate stream (`z_stream` plus its init/end bookkeeping).
#[derive(Debug)]
pub struct ZStream {
    inner: Inner,
}

impl ZStream {
    /// `deflateInit2()`. Returns the zlib error code on failure.
    pub fn deflate_init(
        level: i32,
        window_bits: i32,
        mem_level: i32,
        strategy: i32,
    ) -> Result<Self, i32> {
        let s = deflate::State::new(level, Z_DEFLATED, window_bits, mem_level, strategy)?;
        Ok(ZStream {
            inner: Inner::Deflate(s),
        })
    }

    /// `inflateInit2()`. Returns the zlib error code on failure.
    pub fn inflate_init(window_bits: i32) -> Result<Self, i32> {
        let s = inflate::State::new(window_bits)?;
        Ok(ZStream {
            inner: Inner::Inflate(s),
        })
    }

    /// A stream with no state, as a `z_stream` is before `*Init()` and
    /// after `*End()`: every call on it but `inflate_reinit()` fails.
    pub fn ended() -> Self {
        ZStream {
            inner: Inner::Ended(Ended::default()),
        }
    }

    /// One `deflate()` call.
    pub fn deflate(&mut self, input: &[u8], output: &mut [u8], flush: i32) -> Step {
        debug_assert!(!matches!(self.inner, Inner::Inflate(_)));
        let Inner::Deflate(s) = &mut self.inner else {
            return Step {
                status: Z_STREAM_ERROR,
                consumed: 0,
                produced: 0,
            };
        };
        // SAFETY: `deflate()` writes bytes only.
        s.step(input, unsafe { as_output(output) }, flush)
    }

    /// One `inflate()` call.
    pub fn inflate(&mut self, input: &[u8], output: &mut [u8], flush: i32) -> Step {
        debug_assert!(!matches!(self.inner, Inner::Deflate(_)));
        let Inner::Inflate(s) = &mut self.inner else {
            return Step {
                status: Z_STREAM_ERROR,
                consumed: 0,
                produced: 0,
            };
        };
        // SAFETY: `inflate()` writes bytes only.
        s.step(input, unsafe { as_output(output) }, flush)
    }

    /// `deflateReset()` / `inflateReset()`.
    pub fn reset(&mut self) -> i32 {
        match &mut self.inner {
            Inner::Deflate(s) => s.reset(),
            Inner::Inflate(s) => s.reset(),
            Inner::Ended(_) => Z_STREAM_ERROR,
        }
    }

    /// `deflateParams()`, with no output space (as `gzsetparams()` calls it
    /// after flushing with `Z_BLOCK`).
    pub fn deflate_params(&mut self, level: i32, strategy: i32) -> i32 {
        let Inner::Deflate(s) = &mut self.inner else {
            return Z_STREAM_ERROR;
        };
        let mut no_out: [MaybeUninit<u8>; 0] = [];
        let mut io = Io {
            input: &[],
            next_in: 0,
            output: &mut no_out,
            next_out: 0,
        };
        s.params(&mut io, level, strategy)
    }

    /// `deflateSetDictionary()` / `inflateSetDictionary()`.
    pub fn set_dictionary(&mut self, dict: &[u8]) -> i32 {
        match &mut self.inner {
            Inner::Deflate(s) => s.set_dictionary(dict),
            Inner::Inflate(s) => s.set_dictionary(dict),
            Inner::Ended(_) => Z_STREAM_ERROR,
        }
    }

    /// The `z_stream` fields: the state's, or what `*End()` left.
    fn fields(&self) -> Ended {
        match &self.inner {
            Inner::Deflate(s) => Ended {
                total_in: s.total_in,
                total_out: s.total_out,
                adler: s.adler,
                msg: s.msg,
            },
            Inner::Inflate(s) => Ended {
                total_in: s.total_in,
                total_out: s.total_out,
                adler: s.adler,
                msg: s.msg,
            },
            Inner::Ended(e) => *e,
        }
    }

    /// `deflateEnd()` / `inflateEnd()`: frees the state (and with it the
    /// window and buffers), as C's do; idempotent.
    pub fn end(&mut self) -> i32 {
        let status = match &self.inner {
            Inner::Deflate(s) => s.end(),
            Inner::Inflate(_) => Z_OK,
            Inner::Ended(_) => return Z_STREAM_ERROR,
        };
        self.inner = Inner::Ended(self.fields());
        status
    }

    /// Re-runs `inflateInit2()` on an ended inflate stream.
    pub fn inflate_reinit(&mut self, window_bits: i32) -> i32 {
        self.end();
        match inflate::State::new(window_bits) {
            Ok(s) => {
                self.inner = Inner::Inflate(s);
                Z_OK
            }
            Err(e) => e,
        }
    }

    /// `total_in`.
    pub fn total_in(&self) -> u64 {
        self.fields().total_in
    }

    /// `total_out`.
    pub fn total_out(&self) -> u64 {
        self.fields().total_out
    }

    /// `adler`: the running check value.
    pub fn adler(&self) -> u32 {
        self.fields().adler
    }

    /// `strm->msg`, if one was set.
    pub fn msg(&self) -> Option<String> {
        self.fields().msg.map(str::to_owned)
    }
}

/// `zlibVersion()`.
pub fn zlib_version() -> &'static str {
    ZLIB_VERSION
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deflate_all(level: i32, wbits: i32, mem: i32, strategy: i32, data: &[u8]) -> Vec<u8> {
        let mut d = ZStream::deflate_init(level, wbits, mem, strategy).unwrap();
        let mut out = vec![0u8; data.len() + data.len() / 10 + 64];
        let st = d.deflate(data, &mut out, Z_FINISH);
        assert_eq!(st.status, Z_STREAM_END);
        out.truncate(st.produced);
        out
    }

    fn inflate_all(wbits: i32, data: &[u8], cap: usize) -> (i32, Vec<u8>) {
        let mut i = ZStream::inflate_init(wbits).unwrap();
        let mut out = vec![0u8; cap];
        let st = i.inflate(data, &mut out, Z_NO_FLUSH);
        out.truncate(st.produced);
        (st.status, out)
    }

    #[test]
    fn roundtrip_raw() {
        let out = deflate_all(-1, -15, 9, 0, b"hello");
        assert_eq!(out, [0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00]);
        let mut i = ZStream::inflate_init(-15).unwrap();
        let mut back = vec![0u8; 16];
        let st2 = i.inflate(&out, &mut back, Z_NO_FLUSH);
        assert_eq!(st2.status, Z_STREAM_END);
        assert_eq!(&back[..st2.produced], b"hello");
        assert_eq!(i.total_in(), out.len() as u64);
    }

    #[test]
    fn known_zlib_and_gzip_output() {
        // gzcompress("hello world") and gzencode("hello world") of zlib 1.3.
        assert_eq!(
            deflate_all(-1, 15, 8, 0, b"hello world"),
            [
                0x78, 0x9c, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0x28, 0xcf, 0x2f, 0xca, 0x49, 0x01,
                0x00, 0x1a, 0x0b, 0x04, 0x5d
            ]
        );
        assert_eq!(
            deflate_all(-1, 31, 8, 0, b"hello world"),
            [
                0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0xcb, 0x48, 0xcd, 0xc9,
                0xc9, 0x57, 0x28, 0xcf, 0x2f, 0xca, 0x49, 0x01, 0x00, 0x85, 0x11, 0x4a, 0x0d, 0x0b,
                0x00, 0x00, 0x00
            ]
        );
    }

    #[test]
    fn bad_data_sets_msg() {
        let mut i = ZStream::inflate_init(15).unwrap();
        let mut out = [0u8; 8];
        let st = i.inflate(b"abc", &mut out, Z_NO_FLUSH);
        assert_eq!(st.status, Z_DATA_ERROR);
        assert_eq!(i.msg().as_deref(), Some("incorrect header check"));
    }

    #[test]
    fn every_level_and_strategy_round_trips() {
        let mut data = Vec::new();
        for i in 0..20_000u32 {
            data.extend_from_slice(format!("{} {} ", i % 97, (i * 31) % 1013).as_bytes());
        }
        for level in -1..=9 {
            for strategy in 0..=4 {
                for wbits in [-15, 15, 31, -9, 9] {
                    let c = deflate_all(level, wbits, 8, strategy, &data);
                    let (st, back) =
                        inflate_all(if wbits > 15 { 47 } else { wbits }, &c, data.len());
                    assert_eq!(
                        st, Z_STREAM_END,
                        "level {level} strategy {strategy} wbits {wbits}"
                    );
                    assert_eq!(
                        back, data,
                        "level {level} strategy {strategy} wbits {wbits}"
                    );
                }
            }
        }
    }

    #[test]
    fn dictionary_round_trip() {
        let dict = b"the quick brown fox jumps over the lazy dog";
        let data = b"the lazy dog jumps over the quick brown fox";
        let mut d = ZStream::deflate_init(6, 15, 8, 0).unwrap();
        assert_eq!(d.set_dictionary(dict), Z_OK);
        let mut out = vec![0u8; 256];
        let st = d.deflate(data, &mut out, Z_FINISH);
        assert_eq!(st.status, Z_STREAM_END);
        out.truncate(st.produced);
        let mut i = ZStream::inflate_init(15).unwrap();
        let mut back = vec![0u8; 256];
        let st = i.inflate(&out, &mut back, Z_NO_FLUSH);
        assert_eq!(st.status, Z_NEED_DICT);
        assert_eq!(i.set_dictionary(b"wrong"), Z_DATA_ERROR);
        assert_eq!(i.set_dictionary(dict), Z_OK);
        let st2 = i.inflate(&out[st.consumed..], &mut back, Z_NO_FLUSH);
        assert_eq!(st2.status, Z_STREAM_END);
        assert_eq!(&back[..st2.produced], data);
    }
}
