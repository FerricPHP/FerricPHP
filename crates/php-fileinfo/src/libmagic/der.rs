// Copyright (c) 2016 Christos Zoulas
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
// Derived from php-src ext/fileinfo/libmagic/der.c (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `der.c`: ASN.1 DER tags for `der` magic entries.

use super::cstd::isdigit;
use super::file::{cstr, Magic, MagicExt, MagicSet, MAXSTRING};

const DER_BAD: u32 = u32::MAX;

const DER_TAG_UTF8_STRING: u32 = 0x0c;
const DER_TAG_PRINTABLE_STRING: u32 = 0x13;
const DER_TAG_IA5_STRING: u32 = 0x16;
const DER_TAG_UTCTIME: u32 = 0x17;
const DER_TAG_LAST: u32 = 0x25;

const DER_TAG: [&str; 37] = [
    "eoc",
    "bool",
    "int",
    "bit_str",
    "octet_str",
    "null",
    "obj_id",
    "obj_desc",
    "ext",
    "real",
    "enum",
    "embed",
    "utf8_str",
    "rel_oid",
    "time",
    "res2",
    "seq",
    "set",
    "num_str",
    "prt_str",
    "t61_str",
    "vid_str",
    "ia5_str",
    "utc_time",
    "gen_time",
    "gr_str",
    "vis_str",
    "gen_str",
    "univ_str",
    "char_str",
    "bmp_str",
    "date",
    "tod",
    "datetime",
    "duration",
    "oid-iri",
    "rel-oid-iri",
];

/// `gettag()`.
fn gettag(c: &[u8], p: &mut usize, l: usize) -> u32 {
    if *p >= l {
        return DER_BAD;
    }
    let mut tag = u32::from(c[*p] & 0x1f);
    *p += 1;
    if tag != 0x1f {
        return tag;
    }
    if *p >= l {
        return DER_BAD;
    }
    while c[*p] >= 0x80 {
        tag = tag.wrapping_mul(128).wrapping_add(u32::from(c[*p]) - 0x80);
        *p += 1;
        if *p >= l {
            return DER_BAD;
        }
    }
    tag
}

/// `getlength()`: the length of a tag's contents, `DER_BAD` past the end.
#[allow(clippy::cast_possible_truncation)]
fn getlength(c: &[u8], p: &mut usize, l: usize) -> u32 {
    if *p >= l {
        return DER_BAD;
    }
    // Digits can either be 0b0 followed by the result, or 0b1 followed by
    // the number of digits of the result.
    let is_onebyte_result = c[*p] & 0x80 == 0;
    let digits = usize::from(c[*p] & 0x7f);
    *p += 1;
    if *p + digits >= l {
        return DER_BAD;
    }
    if is_onebyte_result {
        return digits as u32;
    }
    let mut len: u64 = 0;
    for _ in 0..digits {
        len = (len << 8) | u64::from(c[*p]);
        *p += 1;
    }
    if len > u64::from(u32::MAX) - *p as u64 || *p as u64 + len > l as u64 {
        return DER_BAD;
    }
    len as u32
}

/// `der_tag()`.
fn der_tag(tag: u32) -> Vec<u8> {
    let mut b = if tag < DER_TAG_LAST {
        DER_TAG[tag as usize].as_bytes().to_vec()
    } else {
        format!("{tag:#x}").into_bytes()
    };
    b.truncate(MAXSTRING - 1);
    b
}

/// `der_data()` into a 128-byte buffer that holds `prev` (the tag name).
fn der_data(prev: Vec<u8>, tag: u32, d: &[u8]) -> Vec<u8> {
    let mut out = match tag {
        DER_TAG_PRINTABLE_STRING | DER_TAG_UTF8_STRING | DER_TAG_IA5_STRING => cstr(d).to_vec(),
        DER_TAG_UTCTIME if d.len() >= 12 => {
            let mut v = b"20".to_vec();
            v.extend_from_slice(&[d[0], d[1], b'-', d[2], d[3], b'-', d[4], d[5], b' ']);
            v.extend_from_slice(&[d[6], d[7], b':', d[8], d[9], b':', d[10], d[11]]);
            v.extend_from_slice(b" GMT");
            cstr(&v).to_vec()
        }
        _ => {
            if d.is_empty() {
                return prev;
            }
            let mut v = Vec::new();
            for &x in d.iter().take(63) {
                v.extend_from_slice(format!("{x:02x}").as_bytes());
            }
            v
        }
    };
    out.truncate(MAXSTRING - 1);
    out
}

/// The `search` region `der` entries read (`None` for C's `NULL`).
fn region<'s>(ms: &MagicSet, s: &'s [u8]) -> Option<&'s [u8]> {
    ms.search_s.map(|st| s.get(st..).unwrap_or_default())
}

/// `der_offs()`: the offset after the tag at the search position, or -1.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
pub(crate) fn der_offs(ms: &mut MagicSet, m: &Magic, s: &[u8]) -> i32 {
    let nbytes = s.len();
    let Some(b) = region(ms, s) else { return -1 };
    let len = if ms.search_s_len != 0 {
        ms.search_s_len
    } else {
        nbytes
    }
    .min(b.len());
    let mut offs = 0;
    if gettag(b, &mut offs, len) == DER_BAD {
        return -1;
    }
    let tlen = getlength(b, &mut offs, len);
    if tlen == DER_BAD {
        return -1;
    }
    let offs = offs
        .wrapping_add(ms.offset as i32 as isize as usize)
        .wrapping_add(m.offset() as isize as usize);
    let cl = usize::from(m.cont_level());
    if cl != 0 {
        if offs.wrapping_add(tlen as usize) > nbytes {
            return -1;
        }
        ms.c[cl - 1].off = offs.wrapping_add(tlen as usize) as i32;
    }
    offs as i32
}

/// `der_cmp()`: whether the tag at the search position matches the
/// entry's `tag[len][=value]`; -1 at the end of the data.
pub(crate) fn der_cmp(ms: &mut MagicSet, m: &Magic, s: &[u8]) -> i32 {
    let Some(b) = region(ms, s) else { return -1 };
    let len = ms.search_s_len.min(b.len());
    let mut offs = 0;
    let tag = gettag(b, &mut offs, len);
    if tag == DER_BAD {
        return -1;
    }
    let tlen = getlength(b, &mut offs, len);
    if tlen == DER_BAD {
        return -1;
    }
    let buf = der_tag(tag);
    let pat = m.value_s();
    if !pat.starts_with(&buf) {
        return 0;
    }
    let mut i = buf.len();
    let at = |i: usize| pat.get(i).copied().unwrap_or(0);
    loop {
        match at(i) {
            0 => return 1,
            b'=' => {
                i += 1;
                break;
            }
            c if !isdigit(c) => return 0,
            _ => {
                let mut slen: usize = 0;
                while isdigit(at(i)) {
                    slen = slen
                        .wrapping_mul(10)
                        .wrapping_add(usize::from(at(i) - b'0'));
                    i += 1;
                }
                if tlen as usize != slen {
                    return 0;
                }
            }
        }
    }
    let end = (offs + tlen as usize).min(b.len());
    let data = der_data(buf, tag, &b[offs.min(end)..end]);
    let want = &pat[i.min(pat.len())..];
    if data != want && want != b"x" {
        return 0;
    }
    ms.ms_value[..data.len()].copy_from_slice(&data);
    ms.ms_value[data.len()] = 0;
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_and_lengths() {
        let d = [0x30, 0x82, 0x01, 0x00];
        let mut p = 0;
        assert_eq!(gettag(&d, &mut p, 4), 0x10);
        assert_eq!(getlength(&d, &mut p, 4), DER_BAD);
        // C wants a byte past a one-byte length's content.
        let d = [0x30, 0x03, 1, 2, 3];
        let mut p = 0;
        assert_eq!(gettag(&d, &mut p, 5), 0x10);
        assert_eq!(getlength(&d, &mut p, 5), DER_BAD);
        let d = [0x30, 0x03, 1, 2, 3, 0];
        let mut p = 0;
        assert_eq!(gettag(&d, &mut p, 6), 0x10);
        assert_eq!(getlength(&d, &mut p, 6), 3);
        assert_eq!(der_tag(0x10), b"seq");
        assert_eq!(der_tag(0x40), b"0x40");
        assert_eq!(der_data(b"int".to_vec(), 2, &[1, 0xab]), b"01ab");
        assert_eq!(der_data(b"null".to_vec(), 5, &[]), b"null");
    }
}
