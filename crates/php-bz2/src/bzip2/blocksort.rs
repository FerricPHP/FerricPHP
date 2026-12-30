// Derived from bzip2 1.0.8 blocksort.c.
//   Copyright (C) 1996-2019 Julian Seward <jseward@acm.org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: bzip2-1.0.6
//! The Burrows-Wheeler block sort: the main sort (radix, then 3-way
//! string quicksort with the quadrant cache) and the fallback
//! exponential radix sort for repetitive blocks.
//!
//! As in C, the block, the main sort's quadrant array and the fallback
//! sort's equivalence classes share one allocation (`arr2`), here a byte
//! buffer: the quadrant entries are its byte pairs from just after the
//! block's overshoot, and the equivalence classes its 4-byte chunks from
//! the start, over the block, which the fallback sort rebuilds when it is
//! done (each chunk holds a native-endian `UInt16` or `UInt32`, as C's
//! casts of the buffer read it). The allocations, and so
//! `memory_get_usage()` with a `bzip2.compress` filter open, are C's.

#![allow(
    clippy::many_single_char_names,
    clippy::needless_range_loop,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use super::assert_h;
use super::compress::EState;

/// `BZ_N_RADIX`.
const N_RADIX: i32 = 2;
/// `BZ_N_QSORT`.
const N_QSORT: i32 = 12;
/// `BZ_N_SHELL`.
const N_SHELL: i32 = 18;
/// `BZ_N_OVERSHOOT`: block bytes repeated past the end so comparisons
/// need no wrap test for this many bytes.
pub(super) const N_OVERSHOOT: usize = (N_RADIX + N_QSORT + N_SHELL + 2) as usize;

// ---- `arr2` read as the `UInt16` and `UInt32` arrays C casts it to ----

/// The main sort's quadrant array: `quadrant[i]` is the `u16` in bytes
/// `2 * i` and `2 * i + 1`.
type Quadrant = [u8];

/// `quadrant[i] = v`.
#[inline]
fn set_quad(quadrant: &mut Quadrant, i: usize, v: u16) {
    quadrant[2 * i..2 * i + 2].copy_from_slice(&v.to_ne_bytes());
}

/// The fallback sort's equivalence classes: `eclass[i]` is the `u32` in
/// entry `i`.
type Eclass = [[u8; 4]];

/// `eclass[i]`.
#[inline]
fn ec_at(eclass: &Eclass, i: usize) -> u32 {
    u32::from_ne_bytes(eclass[i])
}

// ---- Fallback O(N log(N)^2) sorting, for repetitive blocks ----

/// `fallbackSimpleSort()`.
fn fallback_simple_sort(fmap: &mut [u32], eclass: &Eclass, lo: i32, hi: i32) {
    if lo == hi {
        return;
    }

    if hi - lo > 3 {
        let mut i = hi - 4;
        while i >= lo {
            let tmp = fmap[i as usize];
            let ec_tmp = ec_at(eclass, tmp as usize);
            let mut j = i + 4;
            while j <= hi && ec_tmp > ec_at(eclass, fmap[j as usize] as usize) {
                fmap[(j - 4) as usize] = fmap[j as usize];
                j += 4;
            }
            fmap[(j - 4) as usize] = tmp;
            i -= 1;
        }
    }

    let mut i = hi - 1;
    while i >= lo {
        let tmp = fmap[i as usize];
        let ec_tmp = ec_at(eclass, tmp as usize);
        let mut j = i + 1;
        while j <= hi && ec_tmp > ec_at(eclass, fmap[j as usize] as usize) {
            fmap[(j - 1) as usize] = fmap[j as usize];
            j += 1;
        }
        fmap[(j - 1) as usize] = tmp;
        i -= 1;
    }
}

/// `fvswap` / `mvswap`: swaps the runs `[p1, p1 + n)` and `[p2, p2 + n)`.
fn vswap(a: &mut [u32], p1: i32, p2: i32, n: i32) {
    for k in 0..n {
        a.swap((p1 + k) as usize, (p2 + k) as usize);
    }
}

const FALLBACK_QSORT_SMALL_THRESH: i32 = 10;
const FALLBACK_QSORT_STACK_SIZE: usize = 100;

/// `fallbackQSort3()`.
fn fallback_qsort3(fmap: &mut [u32], eclass: &Eclass, lo_st: i32, hi_st: i32) {
    let mut stack_lo = [0i32; FALLBACK_QSORT_STACK_SIZE];
    let mut stack_hi = [0i32; FALLBACK_QSORT_STACK_SIZE];
    let mut r: u32 = 0;
    let mut sp = 0usize;
    stack_lo[sp] = lo_st;
    stack_hi[sp] = hi_st;
    sp += 1;

    let ec = |fmap: &[u32], i: i32| ec_at(eclass, fmap[i as usize] as usize);

    while sp > 0 {
        assert_h(sp < FALLBACK_QSORT_STACK_SIZE - 1, 1004);

        sp -= 1;
        let lo = stack_lo[sp];
        let hi = stack_hi[sp];
        if hi - lo < FALLBACK_QSORT_SMALL_THRESH {
            fallback_simple_sort(fmap, eclass, lo, hi);
            continue;
        }

        // Random partitioning (Sedgewick's constants, chapter 35): the
        // median of 3 sometimes fails to avoid bad cases.
        r = ((r * 7621) + 1) % 32768;
        let med = match r % 3 {
            0 => ec(fmap, lo),
            1 => ec(fmap, (lo + hi) >> 1),
            _ => ec(fmap, hi),
        };

        let (mut un_lo, mut lt_lo) = (lo, lo);
        let (mut un_hi, mut gt_hi) = (hi, hi);

        loop {
            while un_lo <= un_hi {
                let n = ec(fmap, un_lo) as i32 - med as i32;
                if n == 0 {
                    fmap.swap(un_lo as usize, lt_lo as usize);
                    lt_lo += 1;
                    un_lo += 1;
                    continue;
                }
                if n > 0 {
                    break;
                }
                un_lo += 1;
            }
            while un_lo <= un_hi {
                let n = ec(fmap, un_hi) as i32 - med as i32;
                if n == 0 {
                    fmap.swap(un_hi as usize, gt_hi as usize);
                    gt_hi -= 1;
                    un_hi -= 1;
                    continue;
                }
                if n < 0 {
                    break;
                }
                un_hi -= 1;
            }
            if un_lo > un_hi {
                break;
            }
            fmap.swap(un_lo as usize, un_hi as usize);
            un_lo += 1;
            un_hi -= 1;
        }

        if gt_hi < lt_lo {
            continue;
        }

        let n = (lt_lo - lo).min(un_lo - lt_lo);
        vswap(fmap, lo, un_lo - n, n);
        let m = (hi - gt_hi).min(gt_hi - un_hi);
        vswap(fmap, un_lo, hi - m + 1, m);

        let n = lo + un_lo - lt_lo - 1;
        let m = hi - (gt_hi - un_hi) + 1;

        if n - lo > hi - m {
            stack_lo[sp] = lo;
            stack_hi[sp] = n;
            sp += 1;
            stack_lo[sp] = m;
            stack_hi[sp] = hi;
            sp += 1;
        } else {
            stack_lo[sp] = m;
            stack_hi[sp] = hi;
            sp += 1;
            stack_lo[sp] = lo;
            stack_hi[sp] = n;
            sp += 1;
        }
    }
}

/// `SET_BH`.
fn set_bh(bhtab: &mut [u32], zz: i32) {
    bhtab[(zz >> 5) as usize] |= 1 << (zz & 31);
}

/// `CLEAR_BH`.
fn clear_bh(bhtab: &mut [u32], zz: i32) {
    bhtab[(zz >> 5) as usize] &= !(1 << (zz & 31));
}

/// `ISSET_BH`.
fn isset_bh(bhtab: &[u32], zz: i32) -> bool {
    bhtab[(zz >> 5) as usize] & (1 << (zz & 31)) != 0
}

/// `WORD_BH`.
fn word_bh(bhtab: &[u32], zz: i32) -> u32 {
    bhtab[(zz >> 5) as usize]
}

/// `UNALIGNED_BH`.
fn unaligned_bh(zz: i32) -> bool {
    zz & 0x01f != 0
}

/// `fallbackSort()`: `fmap[0..nblock]` gets the sorted order of the block
/// in the first `nblock` bytes of `arr2` (C's `eclass8`), which holds the
/// `nblock` equivalence classes meanwhile (`eclass`); the block is rebuilt
/// at the end. `bhtab` (C passes `ftab`) needs `2 + nblock / 32` words
/// plus the sentinels.
///
/// Like `main_sort` (and `generate_mtf_values`), kept out of line: run
/// once a block, it gets its own register allocation, which inlined into
/// `compress_block` cost the hot loops spills.
#[allow(clippy::too_many_lines)]
#[inline(never)]
fn fallback_sort(fmap: &mut [u32], arr2: &mut [u8], bhtab: &mut [u32], nblock: i32) {
    let mut ftab = [0i32; 257];
    let mut ftab_copy = [0i32; 256];

    // Initial 1-char radix sort to generate initial fmap and initial BH
    // bits.
    let eclass8 = &arr2[..nblock as usize];
    for &b in eclass8 {
        ftab[usize::from(b)] += 1;
    }
    ftab_copy.copy_from_slice(&ftab[..256]);
    for i in 1..257 {
        ftab[i] += ftab[i - 1];
    }

    for i in 0..nblock {
        let j = usize::from(eclass8[i as usize]);
        let k = ftab[j] - 1;
        ftab[j] = k;
        fmap[k as usize] = i as u32;
    }

    let n_bhtab = 2 + (nblock / 32) as usize;
    bhtab[..n_bhtab].fill(0);
    for &f in &ftab[..256] {
        set_bh(bhtab, f);
    }

    // Inductively refine the buckets: kind of an "exponential radix sort",
    // inspired by the Manber-Myers suffix array construction.
    let eclass: &mut Eclass = arr2.as_chunks_mut::<4>().0;

    // Sentinel bits for block-end detection.
    for i in 0..32 {
        set_bh(bhtab, nblock + 2 * i);
        clear_bh(bhtab, nblock + 2 * i + 1);
    }

    // The log(N) loop.
    let mut h = 1;
    loop {
        let mut j = 0;
        for i in 0..nblock {
            if isset_bh(bhtab, i) {
                j = i;
            }
            let mut k = fmap[i as usize] as i32 - h;
            if k < 0 {
                k += nblock;
            }
            eclass[k as usize] = (j as u32).to_ne_bytes();
        }

        let mut n_not_done = 0;
        let mut r = -1;
        loop {
            // Find the next non-singleton bucket.
            let mut k = r + 1;
            while isset_bh(bhtab, k) && unaligned_bh(k) {
                k += 1;
            }
            if isset_bh(bhtab, k) {
                while word_bh(bhtab, k) == 0xffff_ffff {
                    k += 32;
                }
                while isset_bh(bhtab, k) {
                    k += 1;
                }
            }
            let l = k - 1;
            if l >= nblock {
                break;
            }
            while !isset_bh(bhtab, k) && unaligned_bh(k) {
                k += 1;
            }
            if !isset_bh(bhtab, k) {
                while word_bh(bhtab, k) == 0 {
                    k += 32;
                }
                while !isset_bh(bhtab, k) {
                    k += 1;
                }
            }
            r = k - 1;
            if r >= nblock {
                break;
            }

            // Now [l, r] bracket the current bucket.
            if r > l {
                n_not_done += r - l + 1;
                fallback_qsort3(fmap, eclass, l, r);

                // Scan the bucket and generate header bits.
                let mut cc: i64 = -1;
                for i in l..=r {
                    let cc1 = i64::from(ec_at(eclass, fmap[i as usize] as usize));
                    if cc != cc1 {
                        set_bh(bhtab, i);
                        cc = cc1;
                    }
                }
            }
        }

        h *= 2;
        if h > nblock || n_not_done == 0 {
            break;
        }
    }

    // Reconstruct the original block in eclass8[0 .. nblock-1], since the
    // previous phase destroyed it.
    let eclass8 = arr2;
    let mut j = 0usize;
    for i in 0..nblock as usize {
        while ftab_copy[j] == 0 {
            j += 1;
        }
        ftab_copy[j] -= 1;
        eclass8[fmap[i] as usize] = j as u8;
    }
    assert_h(j < 256, 1005);
}

// ---- The main O(N^2 log(N)) sort, faster for non-repetitive blocks ----

/// The deepest comparison `main_qsort3` asks for: `d` goes up from
/// `N_RADIX` by one at a time, until it is over the threshold.
const MAX_DEPTH: usize = MAIN_QSORT_DEPTH_THRESH as usize + 1;

/// What `main_gt_u` compares: the block's rotations, each byte with its
/// quadrant entry. `new` checks the lengths, for `main_gt_u` to read both
/// without bounds checks.
#[derive(Clone, Copy)]
struct Rotations<'a> {
    /// At least `nblock + N_OVERSHOOT` bytes.
    block: &'a [u8],
    /// At least `nblock + N_OVERSHOOT` entries.
    quadrant: &'a Quadrant,
    /// More than `N_OVERSHOOT`.
    nblock: usize,
}

impl<'a> Rotations<'a> {
    fn new(block: &'a [u8], quadrant: &'a Quadrant, nblock: usize) -> Self {
        assert!(nblock > N_OVERSHOOT);
        assert!(block.len() >= nblock + N_OVERSHOOT);
        assert!(quadrant.len() >= 2 * (nblock + N_OVERSHOOT));
        Rotations {
            block,
            quadrant,
            nblock,
        }
    }

    /// `block[i..i + N]`.
    ///
    /// # Safety
    /// `i + N <= nblock + N_OVERSHOOT`.
    #[inline]
    unsafe fn bytes<const N: usize>(self, i: usize) -> [u8; N] {
        debug_assert!(i + N <= self.nblock + N_OVERSHOOT);
        // SAFETY: the bytes are in the block (contract, and `new`), and a
        // byte array has no alignment.
        unsafe { *self.block.as_ptr().add(i).cast::<[u8; N]>() }
    }

    /// `quadrant[i]`.
    ///
    /// # Safety
    /// `i < nblock + N_OVERSHOOT`.
    #[inline]
    unsafe fn quad(self, i: usize) -> u16 {
        debug_assert!(i < self.nblock + N_OVERSHOOT);
        // SAFETY: as in `bytes`.
        u16::from_ne_bytes(unsafe { *self.quadrant.as_ptr().add(2 * i).cast::<[u8; 2]>() })
    }

    /// The first of 8 entries at which `quadrant[i..]` and `quadrant[j..]`
    /// differ, or 8.
    ///
    /// # Safety
    /// `i + 8` and `j + 8` are at most `nblock + N_OVERSHOOT`.
    #[cfg(target_arch = "x86_64")]
    #[inline]
    #[allow(clippy::cast_ptr_alignment)] // unaligned loads
    unsafe fn quads_differ_at(self, i: usize, j: usize) -> usize {
        use std::arch::x86_64::{_mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8};
        debug_assert!(i.max(j) + 8 <= self.nblock + N_OVERSHOOT);
        // SAFETY: SSE2 is part of x86_64; the 16 bytes from entry `i` and
        // from entry `j` are in the quadrant array (contract, and `new`).
        let equal = unsafe {
            let q = self.quadrant.as_ptr();
            _mm_movemask_epi8(_mm_cmpeq_epi8(
                _mm_loadu_si128(q.add(2 * i).cast()),
                _mm_loadu_si128(q.add(2 * j).cast()),
            ))
        };
        // (The mask has 16 bits: all set, it has 16 trailing ones.)
        equal.trailing_ones() as usize / 2
    }

    /// As above, on other targets.
    ///
    /// # Safety
    /// `i + 8` and `j + 8` are at most `nblock + N_OVERSHOOT`.
    #[cfg(not(target_arch = "x86_64"))]
    #[inline]
    unsafe fn quads_differ_at(self, i: usize, j: usize) -> usize {
        debug_assert!(i.max(j) + 8 <= self.nblock + N_OVERSHOOT);
        // SAFETY: the 16 bytes from entry `i` and from entry `j` are in the
        // quadrant array (contract, and `new`).
        let (a, b) = unsafe {
            let q = self.quadrant.as_ptr();
            (
                *q.add(2 * i).cast::<[u8; 16]>(),
                *q.add(2 * j).cast::<[u8; 16]>(),
            )
        };
        (u128::from_le_bytes(a) ^ u128::from_le_bytes(b)).trailing_zeros() as usize / 16
    }
}

/// `mainGtU()`: whether the rotation from `i1` sorts after the one from
/// `i2`. C compares 12 bytes, then bytes and quadrant entries in turn, 8 of
/// each per round, taking one off the budget for each round that finds no
/// difference. Here each of those steps compares words: the result, and what
/// is left of the budget, are the same.
#[inline]
fn main_gt_u(i1: u32, i2: u32, r: Rotations<'_>, budget: &mut i32) -> bool {
    let (mut i1, mut i2) = (i1 as usize, i2 as usize);
    // A rotation starts in the block, and is compared from `MAX_DEPTH` on at
    // most. The furthest read is then the first round's, up to
    // `nblock + MAX_DEPTH - 1 + 20 == nblock + N_OVERSHOOT`; the later
    // rounds start in the block again.
    assert!(i1.max(i2) < r.nblock + MAX_DEPTH);

    // The first byte alone (most calls end there), then 1..9 and 8..12
    // (byte 8 again, harmlessly) as words.
    // SAFETY: up to byte 12 from a start allowed by the assertion.
    let ([c1], [c2]) = unsafe { (r.bytes::<1>(i1), r.bytes::<1>(i2)) };
    if c1 != c2 {
        return c1 > c2;
    }
    // SAFETY: as above.
    let (a, b) = unsafe { (r.bytes(i1 + 1), r.bytes(i2 + 1)) };
    let (a, b) = (u64::from_be_bytes(a), u64::from_be_bytes(b));
    if a != b {
        return a > b;
    }
    // SAFETY: as above.
    let (a, b) = unsafe { (r.bytes(i1 + 8), r.bytes(i2 + 8)) };
    let (a, b) = (u32::from_be_bytes(a), u32::from_be_bytes(b));
    if a != b {
        return a > b;
    }
    i1 += 12;
    i2 += 12;

    let mut k = r.nblock as i32 + 8;

    loop {
        // SAFETY: byte and entry 8 from here end by `nblock + N_OVERSHOOT`,
        // in the first round as the assertion says, and in the others because
        // `i1` and `i2` were brought below `nblock`: they were at most
        // `nblock + N_OVERSHOOT`, and `nblock` is more than `N_OVERSHOOT`.
        let (b1, b2, quad_at) = unsafe {
            (
                u64::from_le_bytes(r.bytes(i1)),
                u64::from_le_bytes(r.bytes(i2)),
                r.quads_differ_at(i1, i2),
            )
        };
        // The first byte that differs, or 8.
        let byte_at = (b1 ^ b2).trailing_zeros() as usize / 8;
        if byte_at.min(quad_at) < 8 {
            // SAFETY: the entry or byte is one of the 8 above.
            return unsafe {
                if byte_at <= quad_at {
                    let ([c1], [c2]) = (r.bytes::<1>(i1 + byte_at), r.bytes::<1>(i2 + byte_at));
                    c1 > c2
                } else {
                    r.quad(i1 + quad_at) > r.quad(i2 + quad_at)
                }
            };
        }
        i1 += 8;
        i2 += 8;

        if i1 >= r.nblock {
            i1 -= r.nblock;
        }
        if i2 >= r.nblock {
            i2 -= r.nblock;
        }

        k -= 8;
        *budget -= 1;
        if k < 0 {
            break;
        }
    }

    false
}

/// Knuth's increments (they work better than Incerpi-Sedgewick here, the
/// number of elements being usually small, typically <= 20).
static INCS: [i32; 14] = [
    1, 4, 13, 40, 121, 364, 1093, 3280, 9841, 29524, 88573, 265_720, 797_161, 2_391_484,
];

/// One insertion of `mainSimpleSort()`, which C writes out three times.
#[inline]
fn simple_insert(
    ptr: &mut [u32],
    r: Rotations<'_>,
    i: i32,
    h: i32,
    lo: i32,
    d: i32,
    budget: &mut i32,
) {
    let v = ptr[i as usize];
    let mut j = i;
    while main_gt_u(
        ptr[(j - h) as usize].wrapping_add(d as u32),
        v.wrapping_add(d as u32),
        r,
        budget,
    ) {
        ptr[j as usize] = ptr[(j - h) as usize];
        j -= h;
        if j <= (lo + h - 1) {
            break;
        }
    }
    ptr[j as usize] = v;
}

/// `mainSimpleSort()`: Shell sort of `ptr[lo..=hi]` comparing from depth
/// `d`.
fn main_simple_sort(ptr: &mut [u32], r: Rotations<'_>, lo: i32, hi: i32, d: i32, budget: &mut i32) {
    let big_n = hi - lo + 1;
    if big_n < 2 {
        return;
    }

    let mut hp: i32 = 0;
    while INCS[hp as usize] < big_n {
        hp += 1;
    }
    hp -= 1;

    while hp >= 0 {
        let h = INCS[hp as usize];

        let mut i = lo + h;
        // C's loop is unrolled three times, with the budget checked after
        // each third insertion; `copy` counts the copies. (One call site:
        // the insertion is then inlined, which three copies defeat.)
        let mut copy = 0;
        while i <= hi {
            simple_insert(ptr, r, i, h, lo, d, budget);
            i += 1;
            copy += 1;
            if copy == 3 {
                if *budget < 0 {
                    return;
                }
                copy = 0;
            }
        }
        hp -= 1;
    }
}

/// `mmed3()`.
fn mmed3(mut a: u8, mut b: u8, c: u8) -> u8 {
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    if b > c {
        b = c;
        if a > b {
            b = a;
        }
    }
    b
}

const MAIN_QSORT_SMALL_THRESH: i32 = 20;
const MAIN_QSORT_DEPTH_THRESH: i32 = N_RADIX + N_QSORT;
const MAIN_QSORT_STACK_SIZE: usize = 100;

/// `mainQSort3()`: the 3-way string quicksort of Sedgewick and Bentley's
/// "Fast Algorithms for Sorting and Searching Strings".
#[allow(clippy::too_many_lines)]
fn main_qsort3(
    ptr: &mut [u32],
    r: Rotations<'_>,
    lo_st: i32,
    hi_st: i32,
    d_st: i32,
    budget: &mut i32,
) {
    // (stackLo, stackHi, stackD) side by side.
    let mut stack = [(0i32, 0i32, 0i32); MAIN_QSORT_STACK_SIZE];
    stack[0] = (lo_st, hi_st, d_st);
    let mut sp = 1usize;

    while sp > 0 {
        assert_h(sp < MAIN_QSORT_STACK_SIZE - 2, 1001);

        sp -= 1;
        let (lo, hi, d) = stack[sp];
        if hi - lo < MAIN_QSORT_SMALL_THRESH || d > MAIN_QSORT_DEPTH_THRESH {
            main_simple_sort(ptr, r, lo, hi, d, budget);
            if *budget < 0 {
                return;
            }
            continue;
        }

        // `block[ptr[i] + d]`.
        let blk = &r.block[d as usize..];
        let at = |ptr: &[u32], i: usize| blk[ptr[i] as usize];
        let (lo_u, hi_u) = (lo as usize, hi as usize);
        let med = mmed3(
            at(ptr, lo_u),
            at(ptr, hi_u),
            at(ptr, usize::midpoint(lo_u, hi_u)),
        );

        // C's unHi and gtHi plus one, so that they stay unsigned.
        let (mut un_lo, mut lt_lo) = (lo_u, lo_u);
        let (mut un_hi1, mut gt_hi1) = (hi_u + 1, hi_u + 1);

        loop {
            while un_lo < un_hi1 {
                let c = at(ptr, un_lo);
                if c == med {
                    ptr.swap(un_lo, lt_lo);
                    lt_lo += 1;
                    un_lo += 1;
                    continue;
                }
                if c > med {
                    break;
                }
                un_lo += 1;
            }
            while un_lo < un_hi1 {
                let c = at(ptr, un_hi1 - 1);
                if c == med {
                    ptr.swap(un_hi1 - 1, gt_hi1 - 1);
                    gt_hi1 -= 1;
                    un_hi1 -= 1;
                    continue;
                }
                if c < med {
                    break;
                }
                un_hi1 -= 1;
            }
            if un_lo >= un_hi1 {
                break;
            }
            ptr.swap(un_lo, un_hi1 - 1);
            un_lo += 1;
            un_hi1 -= 1;
        }
        let (un_lo, lt_lo) = (un_lo as i32, lt_lo as i32);
        let (un_hi, gt_hi) = (un_hi1 as i32 - 1, gt_hi1 as i32 - 1);

        if gt_hi < lt_lo {
            stack[sp] = (lo, hi, d + 1);
            sp += 1;
            continue;
        }

        let n = (lt_lo - lo).min(un_lo - lt_lo);
        vswap(ptr, lo, un_lo - n, n);
        let m = (hi - gt_hi).min(gt_hi - un_hi);
        vswap(ptr, un_lo, hi - m + 1, m);

        let n = lo + un_lo - lt_lo - 1;
        let m = hi - (gt_hi - un_hi) + 1;

        // (nextLo, nextHi, nextD), largest first.
        let mut next = [(lo, n, d), (m, hi, d), (n + 1, m - 1, d + 1)];
        let size = |t: (i32, i32, i32)| t.1 - t.0;
        if size(next[0]) < size(next[1]) {
            next.swap(0, 1);
        }
        if size(next[1]) < size(next[2]) {
            next.swap(1, 2);
        }
        if size(next[0]) < size(next[1]) {
            next.swap(0, 1);
        }

        for t in next {
            stack[sp] = t;
            sp += 1;
        }
    }
}

/// `SETMASK`.
const SETMASK: u32 = 1 << 21;
/// `CLEARMASK`.
const CLEARMASK: u32 = !SETMASK;

/// `mainSort()`: `ptr[0..nblock]` gets the sorted order; abandoned (with
/// `*budget < 0`) when the block is too repetitive.
#[allow(clippy::too_many_lines)]
#[inline(never)]
fn main_sort(
    ptr: &mut [u32],
    block: &mut [u8],
    quadrant: &mut Quadrant,
    ftab: &mut [u32],
    nblock: i32,
    budget: &mut i32,
) {
    let mut running_order = [0i32; 256];
    let mut big_done = [false; 256];
    let mut copy_start = [0i32; 256];
    let mut copy_end = [0i32; 256];

    // Set up the 2-byte frequency table.
    ftab[..=65536].fill(0);

    let nb = nblock as usize;
    quadrant[..2 * nb].fill(0);
    let mut j = i32::from(block[0]) << 8;
    for i in (0..nb).rev() {
        j = (j >> 8) | (i32::from(block[i]) << 8);
        ftab[j as usize] += 1;
    }

    // (Emphasises the close relationship of block and quadrant.)
    for i in 0..N_OVERSHOOT {
        block[nb + i] = block[i];
    }
    quadrant[2 * nb..2 * (nb + N_OVERSHOOT)].fill(0);

    // Complete the initial radix sort.
    for i in 1..=65536 {
        ftab[i] += ftab[i - 1];
    }

    let mut s: u16 = u16::from(block[0]) << 8;
    for i in (0..nblock as usize).rev() {
        s = (s >> 8) | (u16::from(block[i]) << 8);
        let j = ftab[usize::from(s)] - 1;
        ftab[usize::from(s)] = j;
        ptr[j as usize] = i as u32;
    }

    // Now ftab contains the first location of every small bucket.
    // Calculate the running order, from smallest to largest big bucket.
    for (i, r) in running_order.iter_mut().enumerate() {
        *r = i as i32;
    }

    {
        let big_freq =
            |ftab: &[u32], b: i32| ftab[((b + 1) << 8) as usize] - ftab[(b << 8) as usize];
        let mut h = 1;
        loop {
            h = 3 * h + 1;
            if h > 256 {
                break;
            }
        }
        loop {
            h /= 3;
            for i in h..=255 {
                let vv = running_order[i as usize];
                let mut j = i;
                while big_freq(ftab, running_order[(j - h) as usize]) > big_freq(ftab, vv) {
                    running_order[j as usize] = running_order[(j - h) as usize];
                    j -= h;
                    if j <= (h - 1) {
                        break;
                    }
                }
                running_order[j as usize] = vv;
            }
            if h == 1 {
                break;
            }
        }
    }

    // The main sorting loop.
    for i in 0..=255 {
        // Process big buckets, starting with the least full. Basically
        // this is a 3-step process in which mainQSort3 sorts the small
        // buckets [ss, j], with a big effort to avoid the calls.
        let ss = running_order[i];

        // Step 1: complete the big bucket [ss] by quicksorting any
        // unsorted small buckets [ss, j], for j != ss. Hopefully previous
        // pointer-scanning phases have already completed many of them.
        for j in 0..=255 {
            if j != ss {
                let sb = ((ss << 8) + j) as usize;
                if ftab[sb] & SETMASK == 0 {
                    let lo = (ftab[sb] & CLEARMASK) as i32;
                    let hi = (ftab[sb + 1] & CLEARMASK) as i32 - 1;
                    if hi > lo {
                        let r = Rotations::new(block, quadrant, nb);
                        main_qsort3(ptr, r, lo, hi, N_RADIX, budget);
                        if *budget < 0 {
                            return;
                        }
                    }
                }
                ftab[sb] |= SETMASK;
            }
        }

        assert_h(!big_done[ss as usize], 1006);

        // Step 2: scan this big bucket [ss] to synthesise the sorted
        // order of the small buckets [t, ss] for all t, including,
        // magically, [ss, ss] too. This avoids Real Work in subsequent
        // Step 1's.
        for j in 0..=255 {
            copy_start[j] = (ftab[(j << 8) + ss as usize] & CLEARMASK) as i32;
            copy_end[j] = (ftab[(j << 8) + ss as usize + 1] & CLEARMASK) as i32 - 1;
        }
        let ssu = ss as usize;
        let mut j = (ftab[ssu << 8] & CLEARMASK) as i32;
        while j < copy_start[ssu] {
            let mut k = ptr[j as usize] as i32 - 1;
            if k < 0 {
                k += nblock;
            }
            let c1 = usize::from(block[k as usize]);
            if !big_done[c1] {
                ptr[copy_start[c1] as usize] = k as u32;
                copy_start[c1] += 1;
            }
            j += 1;
        }
        let mut j = (ftab[(ssu + 1) << 8] & CLEARMASK) as i32 - 1;
        while j > copy_end[ssu] {
            let mut k = ptr[j as usize] as i32 - 1;
            if k < 0 {
                k += nblock;
            }
            let c1 = usize::from(block[k as usize]);
            if !big_done[c1] {
                ptr[copy_end[c1] as usize] = k as u32;
                copy_end[c1] -= 1;
            }
            j -= 1;
        }

        // The second case, missing in 1.0.0 and 1.0.1, is shown by about
        // 48.5 million bytes of character 251.
        assert_h(
            (copy_start[ssu] - 1 == copy_end[ssu])
                || (copy_start[ssu] == 0 && copy_end[ssu] == nblock - 1),
            1007,
        );

        for j in 0..=255 {
            ftab[(j << 8) + ssu] |= SETMASK;
        }

        // Step 3: the [ss] big bucket is done. Record it, and update the
        // quadrant descriptors (in the overshoot area too). The last
        // bucket needs no update.
        //
        // At all times, for 0 <= i < nblock and 0 <= j <= nblock, when
        // block[i] == block[j], quadrant[i] < quadrant[j] means the string
        // at i sorts first, quadrant[i] > quadrant[j] that the one at j
        // does, and equal values that the order is not known yet.
        big_done[ssu] = true;

        if i < 255 {
            let bb_start = (ftab[ssu << 8] & CLEARMASK) as i32;
            let bb_size = (ftab[(ssu + 1) << 8] & CLEARMASK) as i32 - bb_start;
            let mut shifts = 0;

            while (bb_size >> shifts) > 65534 {
                shifts += 1;
            }

            for j in (0..bb_size).rev() {
                let a2update = ptr[(bb_start + j) as usize] as usize;
                let q_val = (j >> shifts) as u16;
                set_quad(quadrant, a2update, q_val);
                if a2update < N_OVERSHOOT {
                    set_quad(quadrant, a2update + nblock as usize, q_val);
                }
            }
            assert_h(((bb_size - 1) >> shifts) <= 65535, 1002);
        }
    }
}

/// `BZ2_blockSort()`: sorts the block's rotations into `s.ptr` and sets
/// `s.orig_ptr`.
pub(super) fn block_sort(s: &mut EState) {
    let nblock = s.nblock;

    if nblock < 10000 {
        fallback_sort(&mut s.ptr, &mut s.arr2, &mut s.ftab, nblock);
    } else {
        // Calculate the location for quadrant, remembering to get the
        // alignment right (C assumes that the block, the first section of
        // arr2, is at least 2-byte aligned).
        let mut i = nblock as usize + N_OVERSHOOT;
        if i & 1 != 0 {
            i += 1;
        }
        let (block, quadrant) = s.arr2.split_at_mut(i);

        // (wfact - 1) / 3 puts the default-factor-30 transition point at
        // very roughly the same place as v0.1 and v0.9.0; the output is
        // the same whichever sort runs.
        let wfact = s.work_factor.clamp(1, 100);
        let budget_init = nblock * ((wfact - 1) / 3);
        let mut budget = budget_init;

        main_sort(
            &mut s.ptr,
            block,
            quadrant,
            &mut s.ftab,
            nblock,
            &mut budget,
        );
        if budget < 0 {
            fallback_sort(&mut s.ptr, &mut s.arr2, &mut s.ftab, nblock);
        }
    }

    s.orig_ptr = -1;
    for i in 0..nblock as usize {
        if s.ptr[i] == 0 {
            s.orig_ptr = i as i32;
            break;
        }
    }

    assert_h(s.orig_ptr != -1, 1003);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `mainGtU()` as C has it, a byte and an entry at a time.
    fn main_gt_u_ref(
        mut i1: usize,
        mut i2: usize,
        block: &[u8],
        quadrant: &[u16],
        nblock: usize,
        budget: &mut i32,
    ) -> bool {
        for _ in 0..12 {
            if block[i1] != block[i2] {
                return block[i1] > block[i2];
            }
            i1 += 1;
            i2 += 1;
        }
        let mut k = nblock as i32 + 8;
        loop {
            for _ in 0..8 {
                if block[i1] != block[i2] {
                    return block[i1] > block[i2];
                }
                if quadrant[i1] != quadrant[i2] {
                    return quadrant[i1] > quadrant[i2];
                }
                i1 += 1;
                i2 += 1;
            }
            if i1 >= nblock {
                i1 -= nblock;
            }
            if i2 >= nblock {
                i2 -= nblock;
            }
            k -= 8;
            *budget -= 1;
            if k < 0 {
                return false;
            }
        }
    }

    /// Every pair of starts, at every depth, over `block` and `quadrant`,
    /// which get their overshoot here.
    fn compare_all(what: &str, mut block: Vec<u8>, mut quadrant: Vec<u16>) {
        let nblock = block.len();
        block.extend_from_within(..N_OVERSHOOT);
        quadrant.extend_from_within(..N_OVERSHOOT);
        let raw: Vec<u8> = quadrant.iter().flat_map(|q| q.to_ne_bytes()).collect();
        let r = Rotations::new(&block, &raw, nblock);
        let end = nblock + MAX_DEPTH;
        for i1 in 0..end {
            for i2 in 0..end {
                let (mut left, mut left_ref) = (1000, 1000);
                let got = main_gt_u(i1 as u32, i2 as u32, r, &mut left);
                let expected = main_gt_u_ref(i1, i2, &block, &quadrant, nblock, &mut left_ref);
                assert_eq!(
                    (got, left),
                    (expected, left_ref),
                    "{what}: {i1}, {i2} of {nblock}"
                );
            }
        }
    }

    #[test]
    fn main_gt_u_compares_as_c_does() {
        let mut x = 0x9e37_79b9_u32;
        let mut noise = move || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x >> 8
        };
        // The shortest block, and lengths with every remainder by 8.
        for n in (N_OVERSHOOT + 1..N_OVERSHOOT + 10).chain([100, 131]) {
            compare_all("one byte", vec![b'z'; n], vec![0; n]);
            compare_all(
                "one byte, some quadrants",
                vec![b'z'; n],
                (0..n)
                    .map(|_| u16::from(noise() % 20 == 0) * (noise() as u16))
                    .collect(),
            );
            compare_all(
                "a period of 3",
                b"abc".iter().copied().cycle().take(n).collect(),
                vec![7; n],
            );
            compare_all(
                "one odd byte",
                (0..n).map(|i| u8::from(i == n - 3) * 0xff).collect(),
                (0..n).map(|i| u16::from(i == n / 2) * 0x0100).collect(),
            );
            compare_all(
                "few bytes, few quadrants",
                (0..n).map(|_| u8::from(noise() % 9 == 0) + 0x7f).collect(),
                (0..n)
                    .map(|_| (noise() % 12 / 11 * 0x00ff) as u16)
                    .collect(),
            );
            compare_all(
                "random",
                (0..n).map(|_| noise() as u8).collect(),
                (0..n).map(|_| noise() as u16).collect(),
            );
        }
    }
}
