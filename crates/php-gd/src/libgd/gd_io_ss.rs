// io_ss.c
//
// Implements the Source/Sink interface.
//
// As will all I/O modules, most functions are for local use only (called
// via function pointers in the I/O context).
//
// The Source/Sink model is the primary 'user' interface for alternate data
// sources; the IOCtx interface is intended (at least in version 1.5) to be
// used internally until it settles down a bit.
//
// This module just layers the Source/Sink interface on top of the IOCtx; no
// support is provided for tell/seek, so GD2 writing is not possible, and
// retrieving parts of GD2 files is also not possible.
//
// A new SS context does not need to be created with both a Source and a Sink.
//
// Written/Modified 1999, Philip Warner.
//
// Derived from php-src ext/gd/libgd/gd_io_ss.c and gd.h (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! The source/sink I/O context.
//!
//! C's `gdSource`/`gdSink` are a function pointer plus a `void *context`;
//! here each is a closure, which carries its context itself. A source
//! returns the bytes fetched, 0 at EOF, -1 on error; a sink returns the
//! bytes written or -1.

use super::gd_io_h::{GdIoCtx, EOF};

/// gdSource: `int (*source)(void *context, char *buffer, int len)`.
pub(crate) type GdSource<'a> = dyn FnMut(&mut [u8]) -> i32 + 'a;

/// gdSink: `int (*sink)(void *context, const char *buffer, int len)`.
pub(crate) type GdSink<'a> = dyn FnMut(&[u8]) -> i32 + 'a;

/// ssIOCtx
pub(crate) struct SsCtx<'a> {
    src: Option<&'a mut GdSource<'a>>,
    snk: Option<&'a mut GdSink<'a>>,
}

/// gdNewSSCtx
pub(crate) fn gd_new_ss_ctx<'a>(
    src: Option<&'a mut GdSource<'a>>,
    snk: Option<&'a mut GdSink<'a>>,
) -> SsCtx<'a> {
    SsCtx { src, snk }
}

impl GdIoCtx for SsCtx<'_> {
    /// sourceGetchar
    fn get_c(&mut self) -> i32 {
        let mut buf = [0u8; 1];
        if self.get_buf(&mut buf) == 1 {
            i32::from(buf[0])
        } else {
            EOF
        }
    }

    /// sourceGetbuf: the source's 0 (EOF) and -1 (error) both read as 0.
    fn get_buf(&mut self, buf: &mut [u8]) -> i32 {
        // C calls through a NULL source and crashes; no source reads as EOF.
        let Some(src) = self.src.as_mut() else {
            return 0;
        };
        let res = src(buf);
        res.max(0)
    }

    /// sinkPutchar
    fn put_c(&mut self, c: i32) {
        self.put_buf(&[c as u8]);
    }

    /// sinkPutbuf: a sink result <= 0 reads as 0.
    fn put_buf(&mut self, buf: &[u8]) -> i32 {
        let Some(snk) = self.snk.as_mut() else {
            return 0;
        };
        let res = snk(buf);
        res.max(0)
    }

    /// C leaves `seek` NULL (no seeking on a source/sink); it fails here.
    fn seek(&mut self, _pos: i32) -> i32 {
        0
    }

    /// C leaves `tell` NULL; -1 here, as ftell reports an unseekable stream.
    fn tell(&mut self) -> i64 {
        -1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_and_sink() {
        let input = b"ab".to_vec();
        let mut at = 0;
        let mut source = |buf: &mut [u8]| -> i32 {
            if at >= input.len() {
                return -1;
            }
            buf[0] = input[at];
            at += 1;
            1
        };
        let mut out = Vec::new();
        let mut sink = |buf: &[u8]| -> i32 {
            out.extend_from_slice(buf);
            i32::try_from(buf.len()).unwrap_or(-1)
        };
        {
            let mut ctx = gd_new_ss_ctx(Some(&mut source), Some(&mut sink));
            assert_eq!(ctx.get_c(), i32::from(b'a'));
            assert_eq!(ctx.get_c(), i32::from(b'b'));
            assert_eq!(ctx.get_c(), EOF);
            ctx.put_c(0x178);
            assert_eq!(ctx.put_buf(b"yz"), 2);
            assert_eq!(ctx.seek(0), 0);
        }
        assert_eq!(out, b"xyz");
    }
}
