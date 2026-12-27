// Copyright (c) Christos Zoulas 2017.
// All Rights Reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice immediately at the beginning of the file, without modification,
//    this list of conditions, and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTORS ``AS IS'' AND
// ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE AUTHOR OR CONTRIBUTORS BE LIABLE FOR
// ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
// OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
// HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
// LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
// OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
// SUCH DAMAGE.
//
// Derived from php-src ext/fileinfo/libmagic/buffer.c (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `buffer.c`: the bytes being described, and (for a regular file) its
//! last bytes, read on first use for negative offsets.

use std::cell::OnceCell;
use std::fs::File;
use std::os::unix::fs::FileExt;

use super::file::FILE_BADSIZE;

/// `S_IFMT`.
const S_IFMT: u32 = 0o170_000;
/// `S_IFREG`.
const S_IFREG: u32 = 0o100_000;

/// `struct buffer`.
#[derive(Debug, Clone)]
pub(crate) struct Buffer<'a> {
    /// The open file (`fd`), when the data came from one.
    pub(crate) fd: Option<&'a File>,
    /// `st.st_mode`.
    pub(crate) st_mode: u32,
    /// `st.st_size`.
    pub(crate) st_size: u64,
    /// `fbuf`/`flen`.
    pub(crate) fbuf: &'a [u8],
    /// `ebuf`/`elen` once filled; `None` inside is `FILE_BADSIZE`.
    ebuf: OnceCell<Option<Vec<u8>>>,
}

impl<'a> Buffer<'a> {
    /// `buffer_init()` with the stream's `st_mode` and `st_size`.
    pub(crate) fn new(
        fd: Option<&'a File>,
        (st_mode, st_size): (u32, u64),
        data: &'a [u8],
    ) -> Self {
        Self {
            fd,
            st_mode,
            st_size,
            fbuf: data,
            ebuf: OnceCell::new(),
        }
    }

    /// `buffer_init(bb, -1, NULL, data, len)`: memory only.
    pub(crate) fn memory(data: &'a [u8]) -> Self {
        Self::new(None, (0, 0), data)
    }

    /// `*b` with `fbuf` replaced and `ebuf` cleared (`FILE_INDIRECT`'s
    /// sub-buffer keeps the descriptor and its stat).
    pub(crate) fn sub(&self, data: &'a [u8]) -> Self {
        Self {
            fd: self.fd,
            st_mode: self.st_mode,
            st_size: self.st_size,
            fbuf: data,
            ebuf: OnceCell::new(),
        }
    }

    /// `flen`.
    pub(crate) fn flen(&self) -> usize {
        self.fbuf.len()
    }

    /// `elen`: 0 until filled, `FILE_BADSIZE` when filling failed.
    pub(crate) fn elen(&self) -> usize {
        match self.ebuf.get() {
            None => 0,
            Some(Some(e)) => e.len(),
            Some(None) => FILE_BADSIZE,
        }
    }

    /// `ebuf` (empty until filled).
    pub(crate) fn ebuf(&self) -> &[u8] {
        match self.ebuf.get() {
            Some(Some(e)) => e,
            _ => &[],
        }
    }

    /// `buffer_fill()`: 0, or -1 when the end of the file cannot be read.
    pub(crate) fn fill(&self) -> i32 {
        if let Some(e) = self.ebuf.get() {
            return if e.is_none() { -1 } else { 0 };
        }
        // Nothing to refill, everything is in memory.
        let Some(fd) = self.fd else { return 0 };
        let filled = if self.st_mode & S_IFMT == S_IFREG {
            let elen = usize::try_from(self.st_size).map_or(self.flen(), |s| s.min(self.flen()));
            if elen == 0 {
                // C leaves `elen` at 0: the next call tries again.
                return 0;
            }
            let mut e = vec![0; elen];
            let eoff = self.st_size - elen as u64;
            fd.read_exact_at(&mut e, eoff).ok().map(|()| e)
        } else {
            None
        };
        let bad = filled.is_none();
        let _ = self.ebuf.set(filled);
        if bad {
            -1
        } else {
            0
        }
    }
}
