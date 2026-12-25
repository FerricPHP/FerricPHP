// Derived from zlib 1.3 inftrees.c and inftrees.h.
//   inftrees.c: Copyright (C) 1995-2023 Mark Adler
//   inftrees.h: Copyright (C) 1995-2005, 2010 Mark Adler
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Zlib
//! Building the decoding tables of a canonical Huffman code
//! (ref: zlib inftrees.c).
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
// The casts follow C's mix of `unsigned`, `int` and `size_t`; every value
// is bounded by zlib's limits (64 KiB windows, 32-bit stream counters).

/// A decoding table entry: `op` is 0 for a literal, `0000tttt` for a link
/// to a `tttt`-bit sub-table, `0001eeee` for a length or distance base
/// with `eeee` extra bits, 96 for end of block and 64 for an invalid code.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Code {
    pub op: u8,
    pub bits: u8,
    pub val: u16,
}

pub(super) const ENOUGH_LENS: usize = 852;
pub(super) const ENOUGH_DISTS: usize = 592;
pub(super) const ENOUGH: usize = ENOUGH_LENS + ENOUGH_DISTS;

const MAXBITS: usize = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CodeType {
    Codes,
    Lens,
    Dists,
}

static LBASE: [u16; 31] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258, 0, 0,
];
static LEXT: [u16; 31] = [
    16, 16, 16, 16, 16, 16, 16, 16, 17, 17, 17, 17, 18, 18, 18, 18, 19, 19, 19, 19, 20, 20, 20, 20,
    21, 21, 21, 21, 16, 198, 203,
];
static DBASE: [u16; 32] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577, 0, 0,
];
static DEXT: [u16; 32] = [
    16, 16, 16, 16, 17, 17, 18, 18, 19, 19, 20, 20, 21, 21, 22, 22, 23, 23, 24, 24, 25, 25, 26, 26,
    27, 27, 28, 28, 29, 29, 64, 64,
];

/// `inflate_table()`: builds the table for `lens[..codes]` into `table`
/// at `*next`, advancing `*next` past it. `*bits` is the requested root
/// index size on entry and the actual one on return. Returns 0 on
/// success, -1 for an over-subscribed or incomplete code, 1 when the
/// table would not fit.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::too_many_lines
)]
pub(super) fn inflate_table(
    ty: CodeType,
    lens: &[u16],
    codes: usize,
    table: &mut [Code],
    next: &mut usize,
    bits: &mut u32,
    work: &mut [u16],
) -> i32 {
    let mut count = [0u16; MAXBITS + 1];
    let mut offs = [0u16; MAXBITS + 1];
    for &l in &lens[..codes] {
        count[l as usize] += 1;
    }
    let mut root = *bits as usize;
    let mut max = MAXBITS;
    while max >= 1 {
        if count[max] != 0 {
            break;
        }
        max -= 1;
    }
    if root > max {
        root = max;
    }
    let start = *next;
    if max == 0 {
        let here = Code {
            op: 64,
            bits: 1,
            val: 0,
        };
        table[start] = here;
        table[start + 1] = here;
        *next = start + 2;
        *bits = 1;
        return 0;
    }
    let mut min = 1;
    while min < max {
        if count[min] != 0 {
            break;
        }
        min += 1;
    }
    if root < min {
        root = min;
    }
    let mut left: i32 = 1;
    for &c in &count[1..=MAXBITS] {
        left <<= 1;
        left -= i32::from(c);
        if left < 0 {
            return -1;
        }
    }
    if left > 0 && (ty == CodeType::Codes || max != 1) {
        return -1;
    }
    offs[1] = 0;
    for len in 1..MAXBITS {
        offs[len + 1] = offs[len] + count[len];
    }
    for (sym, &l) in lens[..codes].iter().enumerate() {
        if l != 0 {
            work[offs[l as usize] as usize] = sym as u16;
            offs[l as usize] += 1;
        }
    }
    let (base, extra, matchv): (&[u16], &[u16], u32) = match ty {
        CodeType::Codes => (&[], &[], 20),
        CodeType::Lens => (&LBASE, &LEXT, 257),
        CodeType::Dists => (&DBASE, &DEXT, 0),
    };
    let mut huff: u32 = 0;
    let mut sym: usize = 0;
    let mut len = min;
    let mut pos = start;
    let mut curr = root;
    let mut drop = 0usize;
    let mut low: u32 = u32::MAX;
    let mut used: u32 = 1 << root;
    let mask = used - 1;
    if (ty == CodeType::Lens && used as usize > ENOUGH_LENS)
        || (ty == CodeType::Dists && used as usize > ENOUGH_DISTS)
    {
        return 1;
    }
    loop {
        let w = u32::from(work[sym]);
        let here = if w + 1 < matchv {
            Code {
                op: 0,
                bits: (len - drop) as u8,
                val: w as u16,
            }
        } else if w >= matchv {
            Code {
                op: extra[(w - matchv) as usize] as u8,
                bits: (len - drop) as u8,
                val: base[(w - matchv) as usize],
            }
        } else {
            Code {
                op: 32 + 64,
                bits: (len - drop) as u8,
                val: 0,
            }
        };
        let incr: u32 = 1 << (len - drop);
        let mut fill: u32 = 1 << curr;
        let min_fill = fill;
        loop {
            fill -= incr;
            table[pos + ((huff >> drop) + fill) as usize] = here;
            if fill == 0 {
                break;
            }
        }
        let mut incr: u32 = 1 << (len - 1);
        while huff & incr != 0 {
            incr >>= 1;
        }
        if incr != 0 {
            huff &= incr - 1;
            huff += incr;
        } else {
            huff = 0;
        }
        sym += 1;
        count[len] -= 1;
        if count[len] == 0 {
            if len == max {
                break;
            }
            len = lens[work[sym] as usize] as usize;
        }
        if len > root && (huff & mask) != low {
            if drop == 0 {
                drop = root;
            }
            pos += min_fill as usize;
            curr = len - drop;
            let mut left: i32 = 1 << curr;
            while curr + drop < max {
                left -= i32::from(count[curr + drop]);
                if left <= 0 {
                    break;
                }
                curr += 1;
                left <<= 1;
            }
            used += 1 << curr;
            if (ty == CodeType::Lens && used as usize > ENOUGH_LENS)
                || (ty == CodeType::Dists && used as usize > ENOUGH_DISTS)
            {
                return 1;
            }
            low = huff & mask;
            let e = &mut table[start + low as usize];
            e.op = curr as u8;
            e.bits = root as u8;
            e.val = (pos - start) as u16;
        }
    }
    if huff != 0 {
        table[pos + huff as usize] = Code {
            op: 64,
            bits: (len - drop) as u8,
            val: 0,
        };
    }
    *next = start + used as usize;
    *bits = root as u32;
    0
}
