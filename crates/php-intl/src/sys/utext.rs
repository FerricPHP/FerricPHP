// Derived from ICU 74.2 icu4c/source/common/utext.cpp (the UTF-8 provider:
// utf8TextAccess, utf8TextMapIndexToUTF16) and common/unicode/utf8.h
// (U8_NEXT_OR_FFFD, U8_PREV_OR_FFFD).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 2005-2016, International Business Machines Corporation
//   and others. All Rights Reserved.
//   Copyright (C) 1999-2015, International Business Machines Corporation
//   and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's UTF-8 `UText` as the code point break iterator walks it: native
//! indexes are byte offsets, an ill-formed sequence reads as U+FFFD (one
//! maximal subpart at a time), and an index inside a character moves back
//! to its start.

use std::sync::Arc;

use crate::error::UErrorCode;

/// `U_SENTINEL`: no code point (an end of the text).
const SENTINEL: i32 = -1;

/// UTF-8 bytes with an iteration index.
#[derive(Debug)]
pub struct Utf8Text {
    bytes: Arc<[u8]>,
    index: usize,
}

/// The code point at `i` of `b` and its length (`U8_NEXT_OR_FFFD`).
fn decode_next(b: &[u8], i: usize) -> (u32, usize) {
    let lead = b[i];
    if lead < 0x80 {
        return (u32::from(lead), 1);
    }
    let (len, mut cp, lo, hi) = match lead {
        0xC2..=0xDF => (2, u32::from(lead & 0x1F), 0x80, 0xBF),
        0xE0 => (3, u32::from(lead & 0x0F), 0xA0, 0xBF),
        0xE1..=0xEC | 0xEE..=0xEF => (3, u32::from(lead & 0x0F), 0x80, 0xBF),
        0xED => (3, u32::from(lead & 0x0F), 0x80, 0x9F),
        0xF0 => (4, u32::from(lead & 0x07), 0x90, 0xBF),
        0xF1..=0xF3 => (4, u32::from(lead & 0x07), 0x80, 0xBF),
        0xF4 => (4, u32::from(lead & 0x07), 0x80, 0x8F),
        _ => return (0xFFFD, 1),
    };
    let mut got = 1;
    while got < len {
        let Some(&trail) = b.get(i + got) else {
            return (0xFFFD, got);
        };
        let (min, max) = if got == 1 { (lo, hi) } else { (0x80, 0xBF) };
        if !(min..=max).contains(&trail) {
            return (0xFFFD, got);
        }
        cp = (cp << 6) | u32::from(trail & 0x3F);
        got += 1;
    }
    (cp, len)
}

/// The start of the code point that ends at `i` (`U8_PREV_OR_FFFD`).
fn prev_start(b: &[u8], i: usize) -> usize {
    for k in 2..=4 {
        if let Some(s) = i.checked_sub(k) {
            if b[s] >= 0xC0 && decode_next(b, s).1 == k {
                return s;
            }
        }
    }
    i - 1
}

/// The start of the code point containing byte `i` (`i` itself at a
/// boundary or in an ill-formed sequence).
fn snap(b: &[u8], i: usize) -> usize {
    if i >= b.len() || b[i] & 0xC0 != 0x80 {
        return i;
    }
    for k in 1..=3 {
        if let Some(s) = i.checked_sub(k) {
            if b[s] >= 0xC0 {
                return if decode_next(b, s).1 > k { s } else { i };
            }
        }
    }
    i
}

fn cp_i32(cp: u32) -> i32 {
    i32::try_from(cp).unwrap_or(SENTINEL)
}

impl Utf8Text {
    /// `utext_openUTF8()`.
    ///
    /// # Errors
    /// None; the `Result` keeps the shape of the ICU call.
    pub fn open(bytes: Arc<[u8]>) -> Result<Self, UErrorCode> {
        Ok(Self { bytes, index: 0 })
    }

    /// The underlying bytes.
    #[must_use]
    pub fn bytes(&self) -> &Arc<[u8]> {
        &self.bytes
    }

    /// `utext_nativeLength()`.
    #[must_use]
    pub fn native_length(&self) -> i64 {
        i64::try_from(self.bytes.len()).unwrap_or(i64::MAX)
    }

    /// `utext_getNativeIndex()`.
    #[must_use]
    pub fn native_index(&self) -> i64 {
        i64::try_from(self.index).unwrap_or(i64::MAX)
    }

    /// `utext_setNativeIndex()`: pinned to the text, and moved back to the
    /// start of the character it falls in.
    pub fn set_native_index(&mut self, i: i64) {
        let i = usize::try_from(i.max(0))
            .unwrap_or(usize::MAX)
            .min(self.bytes.len());
        self.index = snap(&self.bytes, i);
    }

    /// `utext_next32()`.
    pub fn next32(&mut self) -> i32 {
        if self.index >= self.bytes.len() {
            return SENTINEL;
        }
        let (cp, n) = decode_next(&self.bytes, self.index);
        self.index += n;
        cp_i32(cp)
    }

    /// `utext_previous32()`.
    pub fn previous32(&mut self) -> i32 {
        if self.index == 0 {
            return SENTINEL;
        }
        let s = prev_start(&self.bytes, self.index);
        self.index = s;
        cp_i32(decode_next(&self.bytes, s).0)
    }

    /// `utext_next32From()`.
    pub fn next32_from(&mut self, i: i64) -> i32 {
        self.set_native_index(i);
        self.next32()
    }

    /// `utext_previous32From()`.
    pub fn previous32_from(&mut self, i: i64) -> i32 {
        self.set_native_index(i);
        self.previous32()
    }

    /// `utext_moveIndex32()`: false when an end of the text stopped the
    /// move.
    pub fn move_index32(&mut self, n: i32) -> bool {
        if n >= 0 {
            for _ in 0..n {
                if self.next32() == SENTINEL {
                    return false;
                }
            }
        } else {
            for _ in 0..n.unsigned_abs() {
                if self.previous32() == SENTINEL {
                    return false;
                }
            }
        }
        true
    }

    /// `utext_current32()`.
    #[must_use]
    pub fn current32(&mut self) -> i32 {
        if self.index >= self.bytes.len() {
            return SENTINEL;
        }
        cp_i32(decode_next(&self.bytes, self.index).0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_utf8_as_icu_does() {
        let mut t = Utf8Text::open(Arc::from("aé\u{1F600}".as_bytes())).unwrap();
        assert_eq!(t.next32(), 0x61);
        assert_eq!(t.next32(), 0xE9);
        assert_eq!(t.next32(), 0x1F600);
        assert_eq!(t.next32(), SENTINEL);
        assert_eq!(t.native_index(), 7);
        assert_eq!(t.previous32(), 0x1F600);
        assert_eq!(t.native_index(), 3);
        t.set_native_index(5);
        assert_eq!(t.native_index(), 3);
        assert!(t.move_index32(-2));
        assert_eq!(t.native_index(), 0);
        assert!(!t.move_index32(-1));
    }

    #[test]
    fn ill_formed_bytes_read_as_fffd() {
        let mut t = Utf8Text::open(Arc::from(&b"\xE2\x82x\xFF"[..])).unwrap();
        assert_eq!(t.next32(), 0xFFFD);
        assert_eq!(t.native_index(), 2);
        assert_eq!(t.next32(), 0x78);
        assert_eq!(t.next32(), 0xFFFD);
        assert_eq!(t.next32(), SENTINEL);
    }
}
