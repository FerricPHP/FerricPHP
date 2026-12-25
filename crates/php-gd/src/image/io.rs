// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A write-only `gdIOCtx` over a [`Write`], for the encoders: each `putC`
//! or `putBuf` is passed on as libgd makes it, as ext/gd's stream context
//! (`_php_image_output_putbuf`) passes it to the PHP stream.

use std::io::Write;

use crate::libgd::gd_io_h::{GdIoCtx, EOF};

/// The context; the first write error ends the output and is kept.
pub(super) struct WriteCtx<'a> {
    out: &'a mut dyn Write,
    written: i64,
    error: Option<std::io::Error>,
}

impl<'a> WriteCtx<'a> {
    pub(super) fn new(out: &'a mut dyn Write) -> Self {
        WriteCtx {
            out,
            written: 0,
            error: None,
        }
    }

    /// The first write error, if any.
    pub(super) fn finish(self) -> std::io::Result<()> {
        self.error.map_or(Ok(()), Err)
    }

    fn write(&mut self, bytes: &[u8]) -> bool {
        if self.error.is_some() {
            return false;
        }
        match self.out.write_all(bytes) {
            Ok(()) => {
                self.written += i64::try_from(bytes.len()).unwrap_or(i64::MAX);
                true
            }
            Err(e) => {
                self.error = Some(e);
                false
            }
        }
    }
}

impl GdIoCtx for WriteCtx<'_> {
    fn get_c(&mut self) -> i32 {
        EOF
    }

    fn get_buf(&mut self, _buf: &mut [u8]) -> i32 {
        0
    }

    fn put_c(&mut self, c: i32) {
        // C stores the int's low byte.
        self.write(&c.to_le_bytes()[..1]);
    }

    fn put_buf(&mut self, buf: &[u8]) -> i32 {
        if self.write(buf) {
            i32::try_from(buf.len()).unwrap_or(i32::MAX)
        } else {
            0
        }
    }

    fn seek(&mut self, _pos: i32) -> i32 {
        0
    }

    fn tell(&mut self) -> i64 {
        self.written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_writes_on() {
        let mut v = Vec::new();
        let mut c = WriteCtx::new(&mut v);
        c.put_c(0x141);
        assert_eq!(c.put_buf(b"bc"), 2);
        assert_eq!(c.tell(), 3);
        assert_eq!(c.get_c(), EOF);
        assert!(c.finish().is_ok());
        assert_eq!(v, b"Abc");
    }
}
