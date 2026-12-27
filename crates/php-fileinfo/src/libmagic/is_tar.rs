// Copyright (c) Ian F. Darwin 1986-1995.
// Software written by Ian F. Darwin and others;
// maintained 1995-present by Christos Zoulas and others.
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
// Copyright (c) Ian F. Darwin 1986-1995.
// Software written by Ian F. Darwin and others;
// maintained 1995-present by Christos Zoulas and others.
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
// Derived from php-src ext/fileinfo/libmagic/is_tar.c, ext/fileinfo/libmagic/tar.h (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `is_tar.c`: tar archives, by the header checksum.

use super::buffer::Buffer;
use super::cstd::isspace;
use super::file::MagicSet;
use super::funcs::file_puts;
use super::{MAGIC_APPLE, MAGIC_EXTENSION, MAGIC_MIME, MAGIC_MIME_ENCODING};

/// `RECORDSIZE`.
const RECORDSIZE: usize = 512;
/// `header.name` (`NAMSIZ` bytes).
const NAME: std::ops::Range<usize> = 0..100;
/// `header.chksum`.
const CHKSUM: std::ops::Range<usize> = 148..156;
/// `header.magic`.
const MAGIC: std::ops::Range<usize> = 257..265;
/// `TMAGIC`: 5 chars and a NUL.
const TMAGIC: &[u8] = b"ustar\0";
/// `GNUTMAGIC`: 7 chars and a NUL.
const GNUTMAGIC: &[u8] = b"ustar  \0";

/// `tartype[]`: equal to the messages of `Magdir/archive`.
const TARTYPE: [&[u8]; 3] = [
    b"tar archive",
    b"POSIX tar archive",
    b"POSIX tar archive (GNU)",
];

/// `file_is_tar()`.
pub(crate) fn file_is_tar(ms: &mut MagicSet, b: &Buffer<'_>) -> i32 {
    // Do the tar test first, because if the first file in the tar archive
    // starts with a dot, we can confuse it with an nroff file.
    let mime = ms.flags & MAGIC_MIME;
    if ms.flags & (MAGIC_APPLE | MAGIC_EXTENSION) != 0 {
        return 0;
    }
    let tar = is_tar(b.fbuf);
    if !(1..=3).contains(&tar) {
        return 0;
    }
    if mime == MAGIC_MIME_ENCODING {
        return 1;
    }
    let out: &[u8] = if mime != 0 {
        b"application/x-tar"
    } else {
        TARTYPE[tar.unsigned_abs() as usize - 1]
    };
    if file_puts(ms, out) == -1 {
        return -1;
    }
    1
}

/// `strncmp(a, b, n) == 0`.
fn strneq(a: &[u8], b: &[u8], n: usize) -> bool {
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return false;
        }
        if x == 0 {
            return true;
        }
    }
    true
}

/// `is_tar()`: 0 bad checksum, 1 old UNIX tar, 2 POSIX tar, 3 GNU tar.
fn is_tar(buf: &[u8]) -> i32 {
    const GPKG_MATCH: &[u8] = b"/gpkg-1\0";
    if buf.len() < RECORDSIZE {
        return 0;
    }
    let header = &buf[..RECORDSIZE];
    // If the file looks like a Gentoo GLEP 78 binary package (GPKG), don't
    // waste time on further checks and fall back to magic rules.
    let name = &header[NAME];
    if let Some(nul) = name.iter().position(|&c| c == 0) {
        if nul >= GPKG_MATCH.len() && name[nul + 1 - GPKG_MATCH.len()..=nul] == *GPKG_MATCH {
            return 0;
        }
    }
    let recsum = from_oct(&header[CHKSUM]);
    let mut sum: i32 = header.iter().map(|&c| i32::from(c)).sum();
    // Adjust checksum to count the "chksum" field as blanks.
    for &c in &header[CHKSUM] {
        sum -= i32::from(c);
    }
    sum += i32::from(b' ') * 8;
    if sum != recsum {
        return 0; // Not a tar archive.
    }
    if strneq(&header[MAGIC], GNUTMAGIC, 8) {
        return 3; // GNU Unix Standard tar archive.
    }
    if strneq(&header[MAGIC], TMAGIC, 8) {
        return 2; // Unix Standard tar archive.
    }
    1 // Old fashioned tar archive.
}

/// `from_oct()`: -1 when the field is all blank or not octal.
fn from_oct(field: &[u8]) -> i32 {
    let mut w = 0;
    let digs = field.len();
    while w < digs && isspace(field[w]) {
        w += 1;
    }
    if w == digs {
        return -1; // All blank field.
    }
    let mut value: i32 = 0;
    while w < digs && (b'0'..=b'7').contains(&field[w]) {
        value = (value << 3) | i32::from(field[w] - b'0');
        w += 1;
    }
    if w < digs && field[w] != 0 && !isspace(field[w]) {
        return -1; // Ended on non-(space/NUL).
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum() {
        let mut h = vec![0u8; 512];
        h[..5].copy_from_slice(b"a.txt");
        h[257..265].copy_from_slice(b"ustar\x0000");
        h[148..156].copy_from_slice(b"        ");
        let sum: u32 = h.iter().map(|&c| u32::from(c)).sum();
        let s = format!("{sum:06o}\0 ");
        h[148..156].copy_from_slice(s.as_bytes());
        assert_eq!(is_tar(&h), 2);
        h[0] = b'b';
        assert_eq!(is_tar(&h), 0);
        assert_eq!(from_oct(b"  "), -1);
        assert_eq!(from_oct(b"0017 \0"), 15);
    }
}
