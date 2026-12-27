// io_file.c
//
// Implements the file interface.
//
// As will all I/O modules, most functions are for local use only (called
// via function pointers in the I/O context).
//
// Most functions are just 'wrappers' for standard file functions.
//
// Written/Modified 1999, Philip Warner.
//
// Derived from php-src ext/gd/libgd/gd_io_file.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! The file I/O context: gdNewFileCtx over a stdio `FILE *`.
//!
//! C's context calls `getc`/`fread`/`putc`/`fwrite`/`fseek`/`ftell`, which
//! are buffered by stdio. This context keeps the same behaviour over any
//! `Read + Write + Seek` handle (normally `&mut std::fs::File`): reads and
//! writes go through a buffer, a seek or a tell accounts for it, and the
//! pending output is flushed when the context is dropped (C's caller flushes
//! at `fclose`; gdFreeFileCtx itself never closes the file).

use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};

use super::gd_io_h::{GdIoCtx, EOF};

/// stdio's BUFSIZ on glibc.
const BUF_SIZE: usize = 8192;

/// fileIOCtx
pub(crate) struct FileCtx<F: Read + Write + Seek> {
    f: F,
    /// Read-ahead: `rbuf[rpos..]` is input not yet handed out.
    rbuf: Vec<u8>,
    rpos: usize,
    /// Output not yet written to `f`.
    wbuf: Vec<u8>,
}

/// gdNewFileCtx
pub(crate) fn gd_new_file_ctx<F: Read + Write + Seek>(f: F) -> FileCtx<F> {
    FileCtx {
        f,
        rbuf: Vec::new(),
        rpos: 0,
        wbuf: Vec::new(),
    }
}

impl<F: Read + Write + Seek> FileCtx<F> {
    /// Writes out buffered output; false on a write error.
    fn flush_out(&mut self) -> bool {
        if self.wbuf.is_empty() {
            return true;
        }
        let ok = self.f.write_all(&self.wbuf).is_ok();
        self.wbuf.clear();
        ok
    }

    /// Gives back unread read-ahead (moves the handle to the logical
    /// position) before writing or seeking, as stdio does.
    fn drop_read_ahead(&mut self) {
        let unread = self.rbuf.len() - self.rpos;
        if unread > 0 {
            if let Ok(back) = i64::try_from(unread) {
                let _ = self.f.seek(SeekFrom::Current(-back));
            }
        }
        self.rbuf.clear();
        self.rpos = 0;
    }

    /// Refills the read-ahead; false at end of file or on error.
    fn fill(&mut self) -> bool {
        if !self.flush_out() {
            return false;
        }
        self.rbuf.resize(BUF_SIZE, 0);
        self.rpos = 0;
        loop {
            match self.f.read(&mut self.rbuf) {
                Ok(n) => {
                    self.rbuf.truncate(n);
                    return n > 0;
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    self.rbuf.clear();
                    return false;
                }
            }
        }
    }

    /// The handle itself.
    pub(crate) fn get_mut(&mut self) -> &mut F {
        &mut self.f
    }
}

impl<F: Read + Write + Seek> Drop for FileCtx<F> {
    fn drop(&mut self) {
        let _ = self.flush_out();
        let _ = self.f.flush();
    }
}

impl<F: Read + Write + Seek> GdIoCtx for FileCtx<F> {
    /// fileGetchar: getc
    fn get_c(&mut self) -> i32 {
        if self.rpos >= self.rbuf.len() && !self.fill() {
            return EOF;
        }
        let b = self.rbuf[self.rpos];
        self.rpos += 1;
        i32::from(b)
    }

    /// fileGetbuf: fread(buf, 1, size, f)
    fn get_buf(&mut self, buf: &mut [u8]) -> i32 {
        let mut done = 0;
        while done < buf.len() {
            if self.rpos >= self.rbuf.len() && !self.fill() {
                break;
            }
            let n = (self.rbuf.len() - self.rpos).min(buf.len() - done);
            buf[done..done + n].copy_from_slice(&self.rbuf[self.rpos..self.rpos + n]);
            self.rpos += n;
            done += n;
        }
        i32::try_from(done).unwrap_or(i32::MAX)
    }

    /// filePutchar: putc
    fn put_c(&mut self, c: i32) {
        self.drop_read_ahead();
        self.wbuf.push(c as u8);
        if self.wbuf.len() >= BUF_SIZE {
            self.flush_out();
        }
    }

    /// filePutbuf: fwrite(buf, 1, size, f)
    fn put_buf(&mut self, buf: &[u8]) -> i32 {
        self.drop_read_ahead();
        self.wbuf.extend_from_slice(buf);
        if self.wbuf.len() >= BUF_SIZE && !self.flush_out() {
            return 0;
        }
        i32::try_from(buf.len()).unwrap_or(i32::MAX)
    }

    /// `fileSeek`: `fseek(f, pos, SEEK_SET) == 0`
    fn seek(&mut self, pos: i32) -> i32 {
        let flushed = self.flush_out();
        self.rbuf.clear();
        self.rpos = 0;
        let Ok(pos) = u64::try_from(pos) else {
            // fseek to a negative offset fails with EINVAL.
            return 0;
        };
        i32::from(flushed && self.f.seek(SeekFrom::Start(pos)).is_ok())
    }

    /// fileTell: ftell
    fn tell(&mut self) -> i64 {
        let Ok(at) = self.f.stream_position() else {
            return -1;
        };
        let at = i64::try_from(at).unwrap_or(i64::MAX);
        let unread = i64::try_from(self.rbuf.len() - self.rpos).unwrap_or(0);
        let pending = i64::try_from(self.wbuf.len()).unwrap_or(0);
        at - unread + pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn read_write_seek_tell() {
        let mut cur = Cursor::new(Vec::new());
        {
            let mut ctx = gd_new_file_ctx(&mut cur);
            ctx.put_buf(b"hello");
            ctx.put_c(i32::from(b'!'));
            assert_eq!(ctx.tell(), 6);
            assert_eq!(ctx.seek(1), 1);
            assert_eq!(ctx.get_c(), i32::from(b'e'));
            assert_eq!(ctx.tell(), 2);
            ctx.put_c(i32::from(b'L'));
            assert_eq!(ctx.seek(0), 1);
            let mut buf = [0u8; 10];
            assert_eq!(ctx.get_buf(&mut buf), 6);
            assert_eq!(&buf[..6], b"heLlo!");
            assert_eq!(ctx.get_c(), EOF);
            assert_eq!(ctx.seek(-3), 0);
        }
        assert_eq!(cur.into_inner(), b"heLlo!");
    }
}
