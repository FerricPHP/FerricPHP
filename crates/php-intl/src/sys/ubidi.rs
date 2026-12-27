// Derived from ICU 74.2 icu4c/source/common/ubidiwrt.cpp (doWriteReverse).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 2000-2015, International Business Machines Corporation
//   and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! The reordering `uspoof_getBidiSkeleton()` applies before its skeleton:
//! `ubidi_setPara(text, level)` then `ubidi_writeReordered()` with
//! `UBIDI_KEEP_BASE_COMBINING | UBIDI_DO_MIRRORING`. The levels come from
//! the `unicode-bidi` crate (UAX #9); the writing is `ubidiwrt.cpp`'s,
//! over ICU 74's mirroring and general category data in [`crate::uprops`].

use unicode_bidi::{BidiInfo, Level};

use crate::error::UErrorCode;
use crate::uprops;

/// `ubidi_setPara(text, level)`, then `ubidi_writeReordered()` with
/// `UBIDI_KEEP_BASE_COMBINING | UBIDI_DO_MIRRORING`, as
/// `uspoof_getBidiSkeletonUnicodeString()` does.
///
/// # Errors
/// `U_ILLEGAL_ARGUMENT_ERROR` for a level other than 0 or 1.
pub fn reorder(text: &[u16], level: u8) -> Result<Vec<u16>, UErrorCode> {
    let para_level = match level {
        0 => Level::ltr(),
        1 => Level::rtl(),
        _ => return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR),
    };
    let s = String::from_utf16_lossy(text);
    let info = BidiInfo::new(&s, Some(para_level));
    let mut out = Vec::with_capacity(text.len());
    for para in &info.paragraphs {
        let (levels, runs) = info.visual_runs(para, para.range.clone());
        for run in runs {
            let piece = &s[run.clone()];
            if levels[run.start].is_rtl() {
                write_reverse(piece, &mut out);
            } else {
                for c in piece.chars() {
                    push(&mut out, c);
                }
            }
        }
    }
    Ok(out)
}

/// `doWriteReverse()` with `UBIDI_KEEP_BASE_COMBINING` and
/// `UBIDI_DO_MIRRORING`: from the end of the run, each base character
/// (mirrored) followed by the combining marks that follow it logically.
fn write_reverse(run: &str, out: &mut Vec<u16>) {
    let chars: Vec<char> = run.chars().collect();
    let mut end = chars.len();
    while end > 0 {
        let mut start = end - 1;
        while start > 0 && uprops::is_mark(u32::from(chars[start])) {
            start -= 1;
        }
        let base = u32::from(chars[start]);
        let mirrored = uprops::char_mapping("charMirror", base).unwrap_or(base);
        push(out, char::from_u32(mirrored).unwrap_or(chars[start]));
        for &c in &chars[start + 1..end] {
            push(out, c);
        }
        end = start;
    }
}

fn push(out: &mut Vec<u16>, c: char) {
    let mut buf = [0u16; 2];
    out.extend_from_slice(c.encode_utf16(&mut buf));
}
