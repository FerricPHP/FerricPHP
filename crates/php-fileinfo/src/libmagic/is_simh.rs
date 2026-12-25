// Copyright (c) 2023 Christos Zoulas
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice, this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE NETBSD FOUNDATION, INC. AND CONTRIBUTORS
// ``AS IS'' AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED
// TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
// PURPOSE ARE DISCLAIMED.  IN NO EVENT SHALL THE FOUNDATION OR CONTRIBUTORS
// BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Derived from php-src ext/fileinfo/libmagic/is_simh.c (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `is_simh.c`: SIMH tape files, records framed by little-endian lengths.

use super::buffer::Buffer;
use super::file::MagicSet;
use super::funcs::file_puts;
use super::{MAGIC_APPLE, MAGIC_EXTENSION, MAGIC_MIME, MAGIC_MIME_ENCODING};

/// `SIMH_TAPEMARKS`: check only up to this many tapemarks.
const SIMH_TAPEMARKS: usize = 10;

/// `getlen()`: the length word at `*uc`, which is little-endian whatever
/// the host (`NEED_SWAP` holds on big-endian hosts), and whether bits 25
/// to 28 are wrongly set.
fn getlen(buf: &[u8], uc: &mut usize) -> (u32, bool) {
    let mut n = u32::from_le_bytes([buf[*uc], buf[*uc + 1], buf[*uc + 2], buf[*uc + 3]]);
    *uc += 4;
    if n == 0xffff_ffff {
        // End of Medium.
        return (n, false);
    }
    let err = (n & 0x00ff_ffff) != (n & 0x0fff_ffff);
    n &= 0x00ff_ffff; // Keep only the record length.
    if n & 1 != 0 {
        n += 1;
    }
    (n, err)
}

/// `simh_parse()`.
fn simh_parse(buf: &[u8]) -> bool {
    let ue = buf.len();
    let mut uc = 0usize;
    let mut nt = 0usize;
    let mut nr = 0usize;
    while ue - uc >= 4 {
        let (nbytes, err) = getlen(buf, &mut uc);
        if err {
            return false;
        }
        if (nt > 0 || nr > 0) && nbytes == 0xFFFF_FFFF {
            // EOM after at least one record or tapemark.
            break;
        }
        if nbytes == 0 {
            nt += 1; // Count tapemarks.
            if nt == SIMH_TAPEMARKS {
                break;
            }
            continue;
        }
        // Handle a data record. C's pointer may step past the end here;
        // the signed difference below then stops the loop.
        let Some(next) = uc
            .checked_add(nbytes as usize)
            .filter(|&n| n <= ue && ue - n >= 4)
        else {
            uc = uc.saturating_add(nbytes as usize);
            break;
        };
        uc = next;
        let (cbytes, err) = getlen(buf, &mut uc);
        if err || nbytes != cbytes {
            return false;
        }
        nr += 1;
    }
    if nt * 4 == uc {
        return false; // All examined data was tapemarks (0).
    }
    nr != 0
}

/// `file_is_simh()`.
pub(crate) fn file_is_simh(ms: &mut MagicSet, b: &Buffer<'_>) -> i32 {
    let mime = ms.flags & MAGIC_MIME;
    if ms.flags & (MAGIC_APPLE | MAGIC_EXTENSION) != 0 {
        return 0;
    }
    if !simh_parse(b.fbuf) {
        return 0;
    }
    if mime == MAGIC_MIME_ENCODING {
        return 1;
    }
    let out: &[u8] = if mime != 0 {
        b"application/SIMH-tape-data"
    } else {
        b"SIMH tape data"
    };
    if file_puts(ms, out) == -1 {
        return -1;
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records() {
        let mut t = Vec::new();
        t.extend_from_slice(&4u32.to_le_bytes());
        t.extend_from_slice(b"abcd");
        t.extend_from_slice(&4u32.to_le_bytes());
        t.extend_from_slice(&0u32.to_le_bytes());
        assert!(simh_parse(&t));
        assert!(!simh_parse(&[0; 16]));
        t[4] = 0;
        t[8] = 5;
        assert!(!simh_parse(&t));
        assert!(!simh_parse(&[0, 0, 0, 0x10]));
    }
}
