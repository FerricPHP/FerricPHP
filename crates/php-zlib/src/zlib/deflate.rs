// Derived from zlib 1.3 deflate.c and deflate.h.
//   deflate.c: Copyright (C) 1995-2023 Jean-loup Gailly and Mark Adler
//   deflate.h: Copyright (C) 1995-2018 Jean-loup Gailly
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Zlib
//! The deflate compressor (ref: zlib deflate.c): the sliding window and
//! hash chains, the stored, fast, lazy, RLE and Huffman-only strategies,
//! the zlib and gzip wrappers and the flush modes. It makes the same
//! choices as zlib 1.3, so its output is byte for byte zlib's.
//!
//! PHP never sets a gzip header (`deflateSetHeader()`), so the header
//! states for extra fields, names and comments are not ported.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
// The casts follow C's mix of `unsigned`, `int` and `size_t`; every value
// is bounded by zlib's limits (64 KiB windows, 32-bit stream counters).

use std::mem::MaybeUninit;

use super::checksum::{adler32, crc32};
use super::trees::{
    dist_code, length_code, Ct, Pending, TreeWork, BL_CODES, D_CODES, HEAP_SIZE, LITERALS,
    MAX_MATCH, MIN_MATCH,
};
use super::{
    clamp, err_msg, write_slice, Io, Step, Z_BLOCK, Z_BUF_ERROR, Z_DATA_ERROR, Z_DEFLATED,
    Z_FINISH, Z_FIXED, Z_FULL_FLUSH, Z_HUFFMAN_ONLY, Z_NO_FLUSH, Z_OK, Z_PARTIAL_FLUSH, Z_RLE,
    Z_STREAM_END, Z_STREAM_ERROR,
};

const INIT_STATE: i32 = 42;
const GZIP_STATE: i32 = 57;
const BUSY_STATE: i32 = 113;
const FINISH_STATE: i32 = 666;

const MAX_MEM_LEVEL: i32 = 9;
const NIL: u32 = 0;
const TOO_FAR: u32 = 4096;
const MIN_LOOKAHEAD: u32 = (MAX_MATCH + MIN_MATCH + 1) as u32;
const WIN_INIT: u64 = MAX_MATCH as u64;
const MAX_STORED: u32 = 65535;
const PRESET_DICT: u32 = 0x20;
/// `OS_CODE` on Unix.
const OS_CODE: u8 = 3;
/// The longest input after which `State::clear_hash_of` empties the hash
/// heads one by one.
const SPARSE_CLEAR_MAX: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockState {
    NeedMore,
    BlockDone,
    FinishStarted,
    FinishDone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Func {
    Stored,
    Fast,
    Slow,
}

struct Config {
    good_length: u16,
    max_lazy: u16,
    nice_length: u16,
    max_chain: u16,
    func: Func,
}

const fn cfg(good: u16, lazy: u16, nice: u16, chain: u16, func: Func) -> Config {
    Config {
        good_length: good,
        max_lazy: lazy,
        nice_length: nice,
        max_chain: chain,
        func,
    }
}

static CONFIGURATION_TABLE: [Config; 10] = [
    cfg(0, 0, 0, 0, Func::Stored),
    cfg(4, 4, 8, 4, Func::Fast),
    cfg(4, 5, 16, 8, Func::Fast),
    cfg(4, 6, 32, 32, Func::Fast),
    cfg(4, 4, 16, 16, Func::Slow),
    cfg(8, 16, 32, 32, Func::Slow),
    cfg(8, 16, 128, 128, Func::Slow),
    cfg(8, 32, 128, 256, Func::Slow),
    cfg(32, 128, 258, 1024, Func::Slow),
    cfg(32, 258, 258, 4096, Func::Slow),
];

/// `RANK()`: `Z_BLOCK` between `Z_NO_FLUSH` and `Z_PARTIAL_FLUSH`.
fn rank(f: i32) -> i32 {
    f * 2 - if f > 4 { 9 } else { 0 }
}

/// [`common_prefix_raw`] 32 bytes at a time.
///
/// # Safety
/// The CPU has AVX2; `a` and `b` have `len` readable bytes, at least 32.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::cast_ptr_alignment)] // unaligned loads
unsafe fn common_prefix_avx2(a: *const u8, b: *const u8, len: usize) -> usize {
    use std::arch::x86_64::{_mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8};
    debug_assert!(len >= 32);
    let mut i = 0;
    loop {
        // SAFETY: `i + 32 <= len`: for the first group by the contract, for
        // every later one because `i` is at most `len - 32`.
        let equal = unsafe {
            _mm256_movemask_epi8(_mm256_cmpeq_epi8(
                _mm256_loadu_si256(a.add(i).cast()),
                _mm256_loadu_si256(b.add(i).cast()),
            ))
        };
        if equal != -1 {
            return i + equal.trailing_ones() as usize;
        }
        if i + 32 == len {
            return len;
        }
        // The last group overlaps the one before it.
        i = (i + 32).min(len - 32);
    }
}

/// [`common_prefix_raw`] 16 bytes at a time, and by [`common_prefix_avx2`]
/// past the first 32: most matches end before them.
///
/// # Safety
/// `a` and `b` have `len` readable bytes, at least 16.
#[cfg(target_arch = "x86_64")]
#[inline]
#[allow(clippy::cast_ptr_alignment)] // unaligned loads
unsafe fn common_prefix_sse2(a: *const u8, b: *const u8, len: usize) -> usize {
    use std::arch::x86_64::{_mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8};
    debug_assert!(len >= 16);
    let mut i = 0;
    loop {
        // SAFETY: SSE2 is part of x86_64, and `i + 16 <= len`: for the first
        // group by the contract, for every later one because `i` is at most
        // `len - 16`.
        let equal = unsafe {
            _mm_movemask_epi8(_mm_cmpeq_epi8(
                _mm_loadu_si128(a.add(i).cast()),
                _mm_loadu_si128(b.add(i).cast()),
            ))
        };
        if equal != 0xffff {
            return i + equal.trailing_ones() as usize;
        }
        if i + 16 == len {
            return len;
        }
        i = (i + 16).min(len - 16);
        if i == 32 && len >= 64 && std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: the CPU has AVX2, and `len - 32 >= 32` bytes are left.
            return i + unsafe { common_prefix_avx2(a.add(i), b.add(i), len - i) };
        }
    }
}

/// The length of the common prefix of the `len` bytes at `a` and at `b`.
///
/// # Safety
/// `a` and `b` have `len` readable bytes.
#[inline]
unsafe fn common_prefix_raw(a: *const u8, b: *const u8, len: usize) -> usize {
    #[cfg(target_arch = "x86_64")]
    if len >= 16 {
        // SAFETY: the contract, and `len >= 16`.
        return unsafe { common_prefix_sse2(a, b, len) };
    }
    // SAFETY: the contract.
    let (a, b) = unsafe {
        (
            std::slice::from_raw_parts(a, len),
            std::slice::from_raw_parts(b, len),
        )
    };
    let (ca, _) = a.as_chunks::<8>();
    let (cb, _) = b.as_chunks::<8>();
    let mut i = 0;
    for (x, y) in ca.iter().zip(cb) {
        let d = u64::from_le_bytes(*x) ^ u64::from_le_bytes(*y);
        if d != 0 {
            return i + (d.trailing_zeros() / 8) as usize;
        }
        i += 8;
    }
    i + a[i..]
        .iter()
        .zip(&b[i..])
        .take_while(|(x, y)| x == y)
        .count()
}

/// The length of the common prefix of `a` and `b`.
#[inline]
fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    let len = a.len().min(b.len());
    // SAFETY: `a` and `b` each have at least `len` readable bytes.
    unsafe { common_prefix_raw(a.as_ptr(), b.as_ptr(), len) }
}

/// The window of a 32K history (the size PHP uses by default): C's
/// `2 * w_size` bytes, no more, so that `memory_get_usage()` is C's.
/// `longest_match` runs over it as an array of this length.
const BIG_WINDOW: usize = 2 * 32768;

/// The highest position `longest_match` scans from or matches at in a
/// `BIG_WINDOW`: zlib keeps `strstart <= window_size - MIN_LOOKAHEAD`
/// (`longest_match()` asserts it), and every candidate is below
/// `strstart`. A position up to it has `MAX_MATCH` bytes, and two more,
/// after it in the window.
const BIG_LAST: usize = BIG_WINDOW - MIN_LOOKAHEAD as usize;

/// The two window bytes at `i` and `i + 1` as one word (C's
/// `*(ushf*)(window + i)`), with one bounds check.
#[inline]
fn pair(w: &[u8], i: usize) -> u16 {
    let p = &w[i..i + 2];
    u16::from_ne_bytes([p[0], p[1]])
}

/// [`pair`] without the bounds check.
///
/// # Safety
/// `i + 2 <= BIG_WINDOW`.
#[inline]
unsafe fn pair_at(w: &[u8; BIG_WINDOW], i: usize) -> u16 {
    debug_assert!(i + 2 <= BIG_WINDOW);
    // SAFETY: the two bytes are in the window (contract); `[u8; 2]` has no
    // alignment.
    u16::from_ne_bytes(unsafe { *w.as_ptr().add(i).cast::<[u8; 2]>() })
}

/// What one `longest_match()` call reads and returns, so the loop can run
/// over a window of a length known at compile time.
struct MatchArgs {
    cur_match: u32,
    scan: usize,
    best_len: usize,
    chain_length: u32,
    nice_match: i32,
    limit: u32,
    match_start: u32,
}

/// The chain walk of `longest_match()`: returns the best length and sets
/// `a.match_start`. `best_len` is at least 1 here.
///
/// C trusts its chains to descend from `strstart`. Here the test that ends
/// the walk at the limit (`cur_match <= limit`) tests for `cur_match >=
/// scan` as well, in the same comparison, so that no candidate past
/// `BIG_LAST` is ever read and the window needs no bounds check.
#[inline]
fn match_chain(w: &[u8; BIG_WINDOW], prev: &[u16; BIG_WINDOW / 2], a: &mut MatchArgs) -> usize {
    let scan = a.scan;
    let mut chain_length = a.chain_length;
    let mut cur_match = a.cur_match;
    assert!(scan <= BIG_LAST && (cur_match as usize) < scan && (a.limit as usize) < scan);
    // `limit < x && x < scan` is `x - first < span`, wrapping.
    let first = a.limit + 1;
    let span = scan as u32 - first;
    let mut off = (a.best_len - 1).min(MAX_MATCH - 1);
    // As zlib built with UNALIGNED_OK (Ubuntu's is) compares: the two
    // bytes ending at best_len, then the first two, as 16-bit words. The
    // byte-wise build finds the same matches.
    // SAFETY: `scan <= BIG_LAST` and `off < MAX_MATCH`, so the pairs end by
    // `BIG_LAST + MAX_MATCH + 1`, below `BIG_WINDOW` (`MIN_LOOKAHEAD` is
    // `MAX_MATCH + 4`).
    let (mut scan_end, scan_start) = unsafe { (pair_at(w, scan + off), pair_at(w, scan)) };
    loop {
        let m = cur_match as usize;
        // SAFETY: `m < scan <= BIG_LAST` (asserted for the first candidate,
        // tested below for every other), and as above.
        if unsafe { pair_at(w, m + off) == scan_end && pair_at(w, m) == scan_start } {
            // C compares bytes 3 to 258, stopping at the first difference
            // (byte 2 is equal through the hash, and is not compared); the
            // length is the offset of the first difference, at most
            // MAX_MATCH.
            // SAFETY: both positions are at most `BIG_LAST`, so the
            // `MAX_MATCH` bytes from each are in the window.
            let len = 3 + unsafe {
                let p = w.as_ptr();
                common_prefix_raw(p.add(scan + 3), p.add(m + 3), MAX_MATCH - 3)
            };
            if len > off + 1 {
                a.match_start = cur_match;
                off = (len - 1).min(MAX_MATCH - 1);
                if len as i32 >= a.nice_match {
                    break;
                }
                // SAFETY: as for the first `scan_end`.
                scan_end = unsafe { pair_at(w, scan + off) };
            }
        }
        // C loads the next entry, ends at the limit, then ends when the
        // chain count runs out; testing the count first ends the walk at
        // the same candidate (the load has no effect).
        chain_length -= 1;
        if chain_length == 0 {
            break;
        }
        cur_match = u32::from(prev[cur_match as usize & (BIG_WINDOW / 2 - 1)]);
        if cur_match.wrapping_sub(first) >= span {
            break;
        }
    }
    off + 1
}

/// `deflate_state` together with the `z_stream` fields it owns.
#[derive(Debug)]
pub(crate) struct State {
    pub status: i32,
    pub(super) pending: Pending,
    pending_buf_size: usize,
    pub wrap: i32,
    last_flush: i32,
    w_size: u32,
    w_bits: u32,
    w_mask: u32,
    pub window: Vec<u8>,
    window_size: u64,
    prev: Vec<u16>,
    head: Vec<u16>,
    ins_h: u32,
    hash_mask: u32,
    hash_shift: u32,
    block_start: i64,
    match_length: u32,
    prev_match: u32,
    match_available: bool,
    strstart: u32,
    match_start: u32,
    lookahead: u32,
    prev_length: u32,
    max_chain_length: u32,
    max_lazy_match: u32,
    pub level: i32,
    pub strategy: i32,
    good_match: u32,
    nice_match: i32,
    pub(super) dyn_ltree: [Ct; HEAP_SIZE],
    pub(super) dyn_dtree: [Ct; 2 * D_CODES + 1],
    pub(super) bl_tree: [Ct; 2 * BL_CODES + 1],
    pub l_max_code: i32,
    pub d_max_code: i32,
    pub bl_max_code: i32,
    pub(super) tw: TreeWork,
    /// Offset of `sym_buf` in the pending buffer.
    pub sym_buf: usize,
    pub sym_next: usize,
    sym_end: usize,
    pub matches: u32,
    insert: u32,
    high_water: u64,
    // z_stream fields.
    pub total_in: u64,
    pub total_out: u64,
    pub adler: u32,
    pub msg: Option<&'static str>,
}

impl State {
    /// `deflateInit2_()`.
    #[allow(clippy::cast_sign_loss)]
    pub fn new(
        level: i32,
        method: i32,
        window_bits: i32,
        mem_level: i32,
        strategy: i32,
    ) -> Result<Box<State>, i32> {
        let mut level = level;
        let mut window_bits = window_bits;
        let mut wrap = 1;
        if level == -1 {
            level = 6;
        }
        if window_bits < 0 {
            wrap = 0;
            if window_bits < -15 {
                return Err(Z_STREAM_ERROR);
            }
            window_bits = -window_bits;
        } else if window_bits > 15 {
            wrap = 2;
            window_bits -= 16;
        }
        if !(1..=MAX_MEM_LEVEL).contains(&mem_level)
            || method != Z_DEFLATED
            || !(8..=15).contains(&window_bits)
            || !(0..=9).contains(&level)
            || !(0..=Z_FIXED).contains(&strategy)
            || (window_bits == 8 && wrap != 1)
        {
            return Err(Z_STREAM_ERROR);
        }
        if window_bits == 8 {
            window_bits = 9;
        }
        let w_bits = window_bits as u32;
        let w_size = 1u32 << w_bits;
        let hash_bits = mem_level as u32 + 7;
        let hash_size = 1u32 << hash_bits;
        let lit_bufsize = 1u32 << (mem_level + 6);
        let pending_buf_size = lit_bufsize as usize * 4;
        let mut s = Box::new(State {
            status: INIT_STATE,
            pending: Pending {
                buf: vec![0; pending_buf_size],
                out: 0,
                len: 0,
                bi_buf: 0,
                bi_valid: 0,
            },
            pending_buf_size,
            wrap,
            last_flush: 0,
            w_size,
            w_bits,
            w_mask: w_size - 1,
            window: vec![0; 2 * w_size as usize],
            window_size: 0,
            prev: vec![0; w_size as usize],
            head: vec![0; hash_size as usize],
            ins_h: 0,
            hash_mask: hash_size - 1,
            hash_shift: hash_bits.div_ceil(MIN_MATCH as u32),
            block_start: 0,
            match_length: 0,
            prev_match: 0,
            match_available: false,
            strstart: 0,
            match_start: 0,
            lookahead: 0,
            prev_length: 0,
            max_chain_length: 0,
            max_lazy_match: 0,
            level,
            strategy,
            good_match: 0,
            nice_match: 0,
            dyn_ltree: [Ct::default(); HEAP_SIZE],
            dyn_dtree: [Ct::default(); 2 * D_CODES + 1],
            bl_tree: [Ct::default(); 2 * BL_CODES + 1],
            l_max_code: 0,
            d_max_code: 0,
            bl_max_code: 0,
            tw: TreeWork::new(),
            sym_buf: lit_bufsize as usize,
            sym_next: 0,
            sym_end: (lit_bufsize as usize - 1) * 3,
            matches: 0,
            insert: 0,
            high_water: 0,
            total_in: 0,
            total_out: 0,
            adler: 0,
            msg: None,
        });
        s.reset();
        Ok(s)
    }

    /// `deflateInit2()` again on a state of the same window and memory level
    /// whose hash heads are all empty ([`clear_hash_of`](Self::clear_hash_of)),
    /// for other wrapper bits and another level: `deflateReset()` without
    /// zeroing the 128 KiB of `head`.
    pub(crate) fn reinit(&mut self, level: i32, window_bits: i32) {
        debug_assert_eq!(window_bits.unsigned_abs() & 15, self.w_bits);
        debug_assert!(self.head.iter().all(|&h| h == 0));
        self.wrap = match window_bits {
            ..0 => 0,
            0..16 => 1,
            16.. => 2,
        };
        self.level = if level == -1 { 6 } else { level };
        self.reset_keep();
        self.lm_reset();
    }

    /// One `deflate()` call into `output`, which need not be initialized:
    /// the first `produced` bytes are on return.
    pub(crate) fn step(
        &mut self,
        input: &[u8],
        output: &mut [MaybeUninit<u8>],
        flush: i32,
    ) -> Step {
        let olen = clamp(output.len());
        let mut io = Io {
            input: &input[..clamp(input.len())],
            next_in: 0,
            output: &mut output[..olen],
            next_out: 0,
        };
        let status = self.deflate(&mut io, flush);
        Step {
            status,
            consumed: io.next_in,
            produced: io.next_out,
        }
    }

    /// `deflateResetKeep()`.
    fn reset_keep(&mut self) {
        self.total_in = 0;
        self.total_out = 0;
        self.msg = None;
        self.pending.len = 0;
        self.pending.out = 0;
        if self.wrap < 0 {
            self.wrap = -self.wrap;
        }
        self.status = if self.wrap == 2 {
            GZIP_STATE
        } else {
            INIT_STATE
        };
        self.adler = u32::from(self.wrap != 2);
        self.last_flush = -2;
        self.tr_init();
    }

    /// `deflateReset()`.
    pub fn reset(&mut self) -> i32 {
        self.reset_keep();
        self.lm_init();
        Z_OK
    }

    fn clear_hash(&mut self) {
        self.head.fill(0);
    }

    /// Empties the hash heads again after `data` was compressed in one call:
    /// for a short input only those of its byte triples, the only ones
    /// `INSERT_STRING()` can have set.
    pub(crate) fn clear_hash_of(&mut self, data: &[u8]) {
        if self.level == 0 || data.len() < MIN_MATCH {
            // deflate_stored() keeps no hash, and an input too short for a
            // match enters none.
            return;
        }
        if data.len() <= SPARSE_CLEAR_MAX {
            let mut h = self.update_hash(u32::from(data[0]), data[1]);
            for &b in &data[2..] {
                h = self.update_hash(h, b);
                self.head[h as usize] = 0;
            }
        } else {
            self.clear_hash();
        }
    }

    /// `lm_init()`.
    fn lm_init(&mut self) {
        self.clear_hash();
        self.lm_reset();
    }

    /// `lm_init()` but for `CLEAR_HASH()`.
    #[allow(clippy::cast_sign_loss)]
    fn lm_reset(&mut self) {
        self.window_size = 2 * u64::from(self.w_size);
        let c = &CONFIGURATION_TABLE[self.level as usize];
        self.max_lazy_match = u32::from(c.max_lazy);
        self.good_match = u32::from(c.good_length);
        self.nice_match = i32::from(c.nice_length);
        self.max_chain_length = u32::from(c.max_chain);
        self.strstart = 0;
        self.block_start = 0;
        self.lookahead = 0;
        self.insert = 0;
        self.match_length = MIN_MATCH as u32 - 1;
        self.prev_length = MIN_MATCH as u32 - 1;
        self.match_available = false;
        self.ins_h = 0;
    }

    #[inline]
    fn update_hash(&self, h: u32, c: u8) -> u32 {
        ((h << self.hash_shift) ^ u32::from(c)) & self.hash_mask
    }

    /// `INSERT_STRING()`: returns the previous head of the hash chain.
    #[inline]
    #[allow(clippy::cast_possible_truncation)]
    fn insert_string(&mut self, s: u32) -> u32 {
        self.ins_h = self.update_hash(self.ins_h, self.window[(s as usize) + MIN_MATCH - 1]);
        let h = self.head[self.ins_h as usize];
        self.prev[(s & self.w_mask) as usize] = h;
        self.head[self.ins_h as usize] = s as u16;
        u32::from(h)
    }

    /// `slide_hash()`.
    #[allow(clippy::cast_possible_truncation)]
    fn slide_hash(&mut self) {
        let wsize = self.w_size;
        for p in &mut self.head {
            let m = u32::from(*p);
            *p = if m >= wsize { (m - wsize) as u16 } else { 0 };
        }
        for p in &mut self.prev {
            let m = u32::from(*p);
            *p = if m >= wsize { (m - wsize) as u16 } else { 0 };
        }
    }

    /// `read_buf()` into the window at `at`.
    fn read_buf(&mut self, io: &mut Io<'_>, at: usize, size: u32) -> u32 {
        let len = io.avail_in().min(size);
        if len == 0 {
            return 0;
        }
        let n = len as usize;
        let src = &io.input[io.next_in..io.next_in + n];
        self.window[at..at + n].copy_from_slice(src);
        self.update_check(src);
        io.next_in += n;
        self.total_in += u64::from(len);
        len
    }

    fn update_check(&mut self, data: &[u8]) {
        if self.wrap == 1 {
            self.adler = adler32(self.adler, data);
        } else if self.wrap == 2 {
            self.adler = crc32(self.adler, data);
        }
    }

    /// `MAX_DIST()`.
    #[inline]
    fn max_dist(&self) -> u32 {
        self.w_size - MIN_LOOKAHEAD
    }

    /// `fill_window()`.
    #[allow(clippy::cast_possible_truncation)]
    fn fill_window(&mut self, io: &mut Io<'_>) {
        let wsize = self.w_size;
        loop {
            let mut more =
                (self.window_size - u64::from(self.lookahead) - u64::from(self.strstart)) as u32;
            if self.strstart >= wsize + self.max_dist() {
                let w = wsize as usize;
                self.window.copy_within(w..w + (wsize - more) as usize, 0);
                self.match_start = self.match_start.wrapping_sub(wsize);
                self.strstart -= wsize;
                self.block_start -= i64::from(wsize);
                if self.insert > self.strstart {
                    self.insert = self.strstart;
                }
                self.slide_hash();
                more += wsize;
            }
            if io.avail_in() == 0 {
                break;
            }
            let at = (self.strstart + self.lookahead) as usize;
            let n = self.read_buf(io, at, more);
            self.lookahead += n;
            if self.lookahead + self.insert >= MIN_MATCH as u32 {
                let mut str = self.strstart - self.insert;
                self.ins_h = u32::from(self.window[str as usize]);
                self.ins_h = self.update_hash(self.ins_h, self.window[str as usize + 1]);
                while self.insert != 0 {
                    self.ins_h =
                        self.update_hash(self.ins_h, self.window[str as usize + MIN_MATCH - 1]);
                    self.prev[(str & self.w_mask) as usize] = self.head[self.ins_h as usize];
                    self.head[self.ins_h as usize] = str as u16;
                    str += 1;
                    self.insert -= 1;
                    if self.lookahead + self.insert < MIN_MATCH as u32 {
                        break;
                    }
                }
            }
            if !(self.lookahead < MIN_LOOKAHEAD && io.avail_in() != 0) {
                break;
            }
        }
        if self.high_water < self.window_size {
            let curr = u64::from(self.strstart) + u64::from(self.lookahead);
            if self.high_water < curr {
                let init = (self.window_size - curr).min(WIN_INIT);
                self.window[curr as usize..(curr + init) as usize].fill(0);
                self.high_water = curr + init;
            } else if self.high_water < curr + WIN_INIT {
                let init =
                    (curr + WIN_INIT - self.high_water).min(self.window_size - self.high_water);
                self.window[self.high_water as usize..(self.high_water + init) as usize].fill(0);
                self.high_water += init;
            }
        }
    }

    /// `deflateSetDictionary()`.
    pub fn set_dictionary(&mut self, dictionary: &[u8]) -> i32 {
        let wrap = self.wrap;
        if wrap == 2 || (wrap == 1 && self.status != INIT_STATE) || self.lookahead != 0 {
            return Z_STREAM_ERROR;
        }
        let dictionary = &dictionary[..dictionary.len().min(u32::MAX as usize)];
        if wrap == 1 {
            self.adler = adler32(self.adler, dictionary);
        }
        self.wrap = 0;
        let mut dict = dictionary;
        if dict.len() >= self.w_size as usize {
            if wrap == 0 {
                self.clear_hash();
                self.strstart = 0;
                self.block_start = 0;
                self.insert = 0;
            }
            dict = &dict[dict.len() - self.w_size as usize..];
        }
        let mut no_out: [MaybeUninit<u8>; 0] = [];
        let mut io = Io {
            input: dict,
            next_in: 0,
            output: &mut no_out,
            next_out: 0,
        };
        self.fill_window(&mut io);
        while self.lookahead >= MIN_MATCH as u32 {
            let mut str = self.strstart;
            let mut n = self.lookahead - (MIN_MATCH as u32 - 1);
            loop {
                self.ins_h =
                    self.update_hash(self.ins_h, self.window[str as usize + MIN_MATCH - 1]);
                self.prev[(str & self.w_mask) as usize] = self.head[self.ins_h as usize];
                #[allow(clippy::cast_possible_truncation)]
                {
                    self.head[self.ins_h as usize] = str as u16;
                }
                str += 1;
                n -= 1;
                if n == 0 {
                    break;
                }
            }
            self.strstart = str;
            self.lookahead = MIN_MATCH as u32 - 1;
            self.fill_window(&mut io);
        }
        self.strstart += self.lookahead;
        self.block_start = i64::from(self.strstart);
        self.insert = self.lookahead;
        self.lookahead = 0;
        self.match_length = MIN_MATCH as u32 - 1;
        self.prev_length = MIN_MATCH as u32 - 1;
        self.match_available = false;
        self.wrap = wrap;
        Z_OK
    }

    /// `deflateParams()`: `io` carries the caller's buffers, as `deflate()`
    /// may be called to flush.
    #[allow(clippy::cast_sign_loss)]
    pub fn params(&mut self, io: &mut Io<'_>, level: i32, strategy: i32) -> i32 {
        let level = if level == -1 { 6 } else { level };
        if !(0..=9).contains(&level) || !(0..=Z_FIXED).contains(&strategy) {
            return Z_STREAM_ERROR;
        }
        let func = CONFIGURATION_TABLE[self.level as usize].func;
        if (strategy != self.strategy || func != CONFIGURATION_TABLE[level as usize].func)
            && self.last_flush != -2
        {
            let err = self.deflate(io, Z_BLOCK);
            if err == Z_STREAM_ERROR {
                return err;
            }
            let in_window = i64::from(self.strstart) - self.block_start;
            if io.avail_in() != 0 || in_window + i64::from(self.lookahead) != 0 {
                return Z_BUF_ERROR;
            }
        }
        if self.level != level {
            if self.level == 0 && self.matches != 0 {
                if self.matches == 1 {
                    self.slide_hash();
                } else {
                    self.clear_hash();
                }
                self.matches = 0;
            }
            self.level = level;
            let c = &CONFIGURATION_TABLE[level as usize];
            self.max_lazy_match = u32::from(c.max_lazy);
            self.good_match = u32::from(c.good_length);
            self.nice_match = i32::from(c.nice_length);
            self.max_chain_length = u32::from(c.max_chain);
        }
        self.strategy = strategy;
        Z_OK
    }

    /// `flush_pending()`.
    fn flush_pending(&mut self, io: &mut Io<'_>) {
        self.tr_flush_bits();
        let len = self.pending.len.min(io.avail_out() as usize);
        if len == 0 {
            return;
        }
        let p = &mut self.pending;
        write_slice(
            &mut io.output[io.next_out..io.next_out + len],
            &p.buf[p.out..p.out + len],
        );
        io.next_out += len;
        p.out += len;
        self.total_out += len as u64;
        p.len -= len;
        if p.len == 0 {
            p.out = 0;
        }
    }

    fn err_return(&mut self, err: i32) -> i32 {
        self.msg = Some(err_msg(err));
        err
    }

    /// `deflate()`.
    #[allow(clippy::too_many_lines)]
    pub fn deflate(&mut self, io: &mut Io<'_>, flush: i32) -> i32 {
        if !(0..=Z_BLOCK).contains(&flush) {
            return Z_STREAM_ERROR;
        }
        if self.status == FINISH_STATE && flush != Z_FINISH {
            return self.err_return(Z_STREAM_ERROR);
        }
        if io.avail_out() == 0 {
            return self.err_return(Z_BUF_ERROR);
        }
        let old_flush = self.last_flush;
        self.last_flush = flush;
        if self.pending.len != 0 {
            self.flush_pending(io);
            if io.avail_out() == 0 {
                self.last_flush = -1;
                return Z_OK;
            }
        } else if io.avail_in() == 0 && rank(flush) <= rank(old_flush) && flush != Z_FINISH {
            return self.err_return(Z_BUF_ERROR);
        }
        if self.status == FINISH_STATE && io.avail_in() != 0 {
            return self.err_return(Z_BUF_ERROR);
        }
        if self.status == INIT_STATE && self.wrap == 0 {
            self.status = BUSY_STATE;
        }
        if self.status == INIT_STATE {
            let mut header = (Z_DEFLATED as u32 + ((self.w_bits - 8) << 4)) << 8;
            let level_flags = if self.strategy >= Z_HUFFMAN_ONLY || self.level < 2 {
                0
            } else if self.level < 6 {
                1
            } else if self.level == 6 {
                2
            } else {
                3
            };
            header |= level_flags << 6;
            if self.strstart != 0 {
                header |= PRESET_DICT;
            }
            header += 31 - (header % 31);
            self.pending.put_short_msb(header);
            if self.strstart != 0 {
                self.pending.put_short_msb(self.adler >> 16);
                self.pending.put_short_msb(self.adler & 0xffff);
            }
            self.adler = 1;
            self.status = BUSY_STATE;
            self.flush_pending(io);
            if self.pending.len != 0 {
                self.last_flush = -1;
                return Z_OK;
            }
        }
        if self.status == GZIP_STATE {
            self.adler = 0;
            let p = &mut self.pending;
            p.put_byte(31);
            p.put_byte(139);
            p.put_byte(8);
            for _ in 0..5 {
                p.put_byte(0);
            }
            p.put_byte(if self.level == 9 {
                2
            } else if self.strategy >= Z_HUFFMAN_ONLY || self.level < 2 {
                4
            } else {
                0
            });
            p.put_byte(OS_CODE);
            self.status = BUSY_STATE;
            self.flush_pending(io);
            if self.pending.len != 0 {
                self.last_flush = -1;
                return Z_OK;
            }
        }
        if io.avail_in() != 0
            || self.lookahead != 0
            || (flush != Z_NO_FLUSH && self.status != FINISH_STATE)
        {
            let bstate = if self.level == 0 {
                self.deflate_stored(io, flush)
            } else if self.strategy == Z_HUFFMAN_ONLY {
                self.deflate_huff(io, flush)
            } else if self.strategy == Z_RLE {
                self.deflate_rle(io, flush)
            } else if CONFIGURATION_TABLE[self.level as usize].func == Func::Fast {
                self.deflate_fast(io, flush)
            } else {
                self.deflate_slow(io, flush)
            };
            if matches!(bstate, BlockState::FinishStarted | BlockState::FinishDone) {
                self.status = FINISH_STATE;
            }
            if matches!(bstate, BlockState::NeedMore | BlockState::FinishStarted) {
                if io.avail_out() == 0 {
                    self.last_flush = -1;
                }
                return Z_OK;
            }
            if bstate == BlockState::BlockDone {
                if flush == Z_PARTIAL_FLUSH {
                    self.tr_align();
                } else if flush != Z_BLOCK {
                    self.tr_stored_block(None, 0, false);
                    if flush == Z_FULL_FLUSH {
                        self.clear_hash();
                        if self.lookahead == 0 {
                            self.strstart = 0;
                            self.block_start = 0;
                            self.insert = 0;
                        }
                    }
                }
                self.flush_pending(io);
                if io.avail_out() == 0 {
                    self.last_flush = -1;
                    return Z_OK;
                }
            }
        }
        if flush != Z_FINISH {
            return Z_OK;
        }
        if self.wrap <= 0 {
            return Z_STREAM_END;
        }
        if self.wrap == 2 {
            let (adler, total) = (self.adler, self.total_in as u32);
            for b in adler.to_le_bytes().into_iter().chain(total.to_le_bytes()) {
                self.pending.put_byte(b);
            }
        } else {
            self.pending.put_short_msb(self.adler >> 16);
            self.pending.put_short_msb(self.adler & 0xffff);
        }
        self.flush_pending(io);
        if self.wrap > 0 {
            self.wrap = -self.wrap;
        }
        if self.pending.len != 0 {
            Z_OK
        } else {
            Z_STREAM_END
        }
    }

    /// `deflateEnd()`.
    pub fn end(&self) -> i32 {
        if self.status == BUSY_STATE {
            Z_DATA_ERROR
        } else {
            Z_OK
        }
    }

    /// `longest_match()`.
    #[allow(clippy::cast_sign_loss, clippy::cast_possible_wrap)]
    fn longest_match(&mut self, mut cur_match: u32) -> u32 {
        let mut chain_length = self.max_chain_length;
        let w = &self.window;
        let scan = self.strstart as usize;
        let mut best_len = self.prev_length as usize;
        let mut nice_match = self.nice_match;
        let limit = if self.strstart > self.max_dist() {
            self.strstart - self.max_dist()
        } else {
            NIL
        };
        // A slice of exactly wmask + 1 entries: indexing it with a value
        // masked by wmask needs no bounds check.
        let wmask = self.w_mask as usize;
        let prev = &self.prev[..=wmask];
        // A 32K window has 32K chain entries: the walk masks with a
        // constant.
        let big = <&[u8; BIG_WINDOW]>::try_from(&w[..]);
        let big_prev = <&[u16; BIG_WINDOW / 2]>::try_from(&self.prev[..]);
        if let (true, Ok(big), Ok(big_prev)) = (best_len > 0, big, big_prev) {
            if self.prev_length >= self.good_match {
                chain_length >>= 2;
            }
            if nice_match as u32 > self.lookahead {
                nice_match = self.lookahead as i32;
            }
            let mut a = MatchArgs {
                cur_match,
                scan,
                best_len,
                chain_length,
                nice_match,
                limit,
                match_start: self.match_start,
            };
            let best = match_chain(big, big_prev, &mut a) as u32;
            self.match_start = a.match_start;
            return best.min(self.lookahead);
        }
        let strend = scan + MAX_MATCH;
        // As zlib built with UNALIGNED_OK (Ubuntu's is) compares: the two
        // bytes ending at best_len, then the first two, as 16-bit words.
        // The byte-wise build finds the same matches.
        let mut scan_end = pair(w, scan + best_len - 1);
        let scan_start = pair(w, scan);
        if self.prev_length >= self.good_match {
            chain_length >>= 2;
        }
        if nice_match as u32 > self.lookahead {
            nice_match = self.lookahead as i32;
        }
        let mut match_start = self.match_start;
        loop {
            let m = cur_match as usize;
            // best_len is 0 after a deflateParams() switch from the RLE or
            // Huffman-only strategy (they leave match_length 0); C then
            // reads match[-1], which is in the window because a chain
            // entry is never NIL (0).
            if pair(w, m + best_len - 1) == scan_end && pair(w, m) == scan_start {
                // C compares bytes 3 to 258, stopping at the first
                // difference (byte 2 is equal through the hash, and is not
                // compared); the length is the offset of the first
                // difference, at most MAX_MATCH. Eight bytes at a time
                // give the same length.
                let len = 3 + common_prefix(&w[scan + 3..strend], &w[m + 3..m + MAX_MATCH]);
                if len > best_len {
                    match_start = cur_match;
                    best_len = len;
                    if len as i32 >= nice_match {
                        break;
                    }
                    scan_end = pair(w, scan + best_len - 1);
                }
            }
            cur_match = u32::from(prev[cur_match as usize & wmask]);
            if cur_match <= limit {
                break;
            }
            chain_length -= 1;
            if chain_length == 0 {
                break;
            }
        }
        self.match_start = match_start;
        #[allow(clippy::cast_possible_truncation)]
        let best_len = best_len as u32;
        if best_len <= self.lookahead {
            best_len
        } else {
            self.lookahead
        }
    }

    /// `FLUSH_BLOCK_ONLY()`.
    #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
    fn flush_block_only(&mut self, io: &mut Io<'_>, last: bool) {
        let buf = if self.block_start >= 0 {
            Some(self.block_start as usize)
        } else {
            None
        };
        let stored_len = (i64::from(self.strstart) - self.block_start) as usize;
        self.tr_flush_block(buf, stored_len, last);
        self.block_start = i64::from(self.strstart);
        self.flush_pending(io);
    }

    /// `_tr_tally_lit()`.
    #[inline]
    fn tally_lit(&mut self, c: u8) -> bool {
        let at = self.sym_buf + self.sym_next;
        let b = &mut self.pending.buf;
        b[at] = 0;
        b[at + 1] = 0;
        b[at + 2] = c;
        self.sym_next += 3;
        let f = &mut self.dyn_ltree[usize::from(c)].fc;
        *f = f.wrapping_add(1);
        self.sym_next == self.sym_end
    }

    /// `_tr_tally_dist()`.
    #[inline]
    #[allow(clippy::cast_possible_truncation)]
    fn tally_dist(&mut self, distance: u32, length: u32) -> bool {
        let len = length as u8;
        let dist = distance as u16;
        let at = self.sym_buf + self.sym_next;
        let b = &mut self.pending.buf;
        b[at] = dist as u8;
        b[at + 1] = (dist >> 8) as u8;
        b[at + 2] = len;
        self.sym_next += 3;
        let dist = usize::from(dist) - 1;
        let f = &mut self.dyn_ltree[length_code(usize::from(len)) + LITERALS + 1].fc;
        *f = f.wrapping_add(1);
        let f = &mut self.dyn_dtree[dist_code(dist)].fc;
        *f = f.wrapping_add(1);
        self.sym_next == self.sym_end
    }

    /// The tail of the compress functions after their loop.
    fn finish_blocks(&mut self, io: &mut Io<'_>, flush: i32) -> BlockState {
        if flush == Z_FINISH {
            self.flush_block_only(io, true);
            if io.avail_out() == 0 {
                return BlockState::FinishStarted;
            }
            return BlockState::FinishDone;
        }
        if self.sym_next != 0 {
            self.flush_block_only(io, false);
            if io.avail_out() == 0 {
                return BlockState::NeedMore;
            }
        }
        BlockState::BlockDone
    }

    /// `deflate_stored()`.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::too_many_lines
    )]
    fn deflate_stored(&mut self, io: &mut Io<'_>, flush: i32) -> BlockState {
        let mut min_block = (self.pending_buf_size as u32 - 5).min(self.w_size);
        let mut len;
        let mut left;
        let mut have;
        let mut last = false;
        let mut used = io.avail_in();
        loop {
            len = MAX_STORED;
            have = (self.pending.bi_valid as u32 + 42) >> 3;
            if io.avail_out() < have {
                break;
            }
            have = io.avail_out() - have;
            left = (i64::from(self.strstart) - self.block_start) as u32;
            if u64::from(len) > u64::from(left) + u64::from(io.avail_in()) {
                len = left + io.avail_in();
            }
            if len > have {
                len = have;
            }
            if len < min_block
                && ((len == 0 && flush != Z_FINISH)
                    || flush == Z_NO_FLUSH
                    || len != left + io.avail_in())
            {
                break;
            }
            last = flush == Z_FINISH && len == left + io.avail_in();
            self.tr_stored_block(None, 0, last);
            let p = &mut self.pending;
            let at = p.len;
            p.buf[at - 4] = len as u8;
            p.buf[at - 3] = (len >> 8) as u8;
            p.buf[at - 2] = !len as u8;
            p.buf[at - 1] = (!len >> 8) as u8;
            self.flush_pending(io);
            if left != 0 {
                if left > len {
                    left = len;
                }
                let bs = self.block_start as usize;
                let l = left as usize;
                write_slice(
                    &mut io.output[io.next_out..io.next_out + l],
                    &self.window[bs..bs + l],
                );
                io.next_out += l;
                self.total_out += u64::from(left);
                self.block_start += i64::from(left);
                len -= left;
            }
            if len != 0 {
                let n = len as usize;
                let src = &io.input[io.next_in..io.next_in + n];
                write_slice(&mut io.output[io.next_out..io.next_out + n], src);
                self.update_check(&io.input[io.next_in..io.next_in + n]);
                io.next_in += n;
                self.total_in += u64::from(len);
                io.next_out += n;
                self.total_out += u64::from(len);
            }
            if last {
                break;
            }
        }
        used -= io.avail_in();
        if used != 0 {
            let wsize = self.w_size;
            if used >= wsize {
                self.matches = 2;
                let w = wsize as usize;
                self.window[..w].copy_from_slice(&io.input[io.next_in - w..io.next_in]);
                self.strstart = wsize;
                self.insert = self.strstart;
            } else {
                if self.window_size - u64::from(self.strstart) <= u64::from(used) {
                    self.strstart -= wsize;
                    let w = wsize as usize;
                    self.window.copy_within(w..w + self.strstart as usize, 0);
                    if self.matches < 2 {
                        self.matches += 1;
                    }
                    if self.insert > self.strstart {
                        self.insert = self.strstart;
                    }
                }
                let ss = self.strstart as usize;
                let u = used as usize;
                self.window[ss..ss + u].copy_from_slice(&io.input[io.next_in - u..io.next_in]);
                self.strstart += used;
                self.insert += used.min(wsize - self.insert);
            }
            self.block_start = i64::from(self.strstart);
        }
        if self.high_water < u64::from(self.strstart) {
            self.high_water = u64::from(self.strstart);
        }
        if last {
            return BlockState::FinishDone;
        }
        if flush != Z_NO_FLUSH
            && flush != Z_FINISH
            && io.avail_in() == 0
            && i64::from(self.strstart) == self.block_start
        {
            return BlockState::BlockDone;
        }
        have = (self.window_size - u64::from(self.strstart)) as u32;
        if io.avail_in() > have && self.block_start >= i64::from(self.w_size) {
            self.block_start -= i64::from(self.w_size);
            self.strstart -= self.w_size;
            let w = self.w_size as usize;
            self.window.copy_within(w..w + self.strstart as usize, 0);
            if self.matches < 2 {
                self.matches += 1;
            }
            have += self.w_size;
            if self.insert > self.strstart {
                self.insert = self.strstart;
            }
        }
        if have > io.avail_in() {
            have = io.avail_in();
        }
        if have != 0 {
            let at = self.strstart as usize;
            self.read_buf(io, at, have);
            self.strstart += have;
            self.insert += have.min(self.w_size - self.insert);
        }
        if self.high_water < u64::from(self.strstart) {
            self.high_water = u64::from(self.strstart);
        }
        have = (self.pending.bi_valid as u32 + 42) >> 3;
        have = (self.pending_buf_size as u32 - have).min(MAX_STORED);
        min_block = have.min(self.w_size);
        left = (i64::from(self.strstart) - self.block_start) as u32;
        if left >= min_block
            || ((left != 0 || flush == Z_FINISH)
                && flush != Z_NO_FLUSH
                && io.avail_in() == 0
                && left <= have)
        {
            len = left.min(have);
            last = flush == Z_FINISH && io.avail_in() == 0 && len == left;
            self.tr_stored_block(Some(self.block_start as usize), len as usize, last);
            self.block_start += i64::from(len);
            self.flush_pending(io);
        }
        if last {
            BlockState::FinishStarted
        } else {
            BlockState::NeedMore
        }
    }

    /// `deflate_fast()`.
    fn deflate_fast(&mut self, io: &mut Io<'_>, flush: i32) -> BlockState {
        loop {
            if self.lookahead < MIN_LOOKAHEAD {
                self.fill_window(io);
                if self.lookahead < MIN_LOOKAHEAD && flush == Z_NO_FLUSH {
                    return BlockState::NeedMore;
                }
                if self.lookahead == 0 {
                    break;
                }
            }
            let mut hash_head = NIL;
            if self.lookahead >= MIN_MATCH as u32 {
                hash_head = self.insert_string(self.strstart);
            }
            if hash_head != NIL && self.strstart - hash_head <= self.max_dist() {
                self.match_length = self.longest_match(hash_head);
            }
            let bflush;
            if self.match_length >= MIN_MATCH as u32 {
                bflush = self.tally_dist(
                    self.strstart - self.match_start,
                    self.match_length - MIN_MATCH as u32,
                );
                self.lookahead -= self.match_length;
                if self.match_length <= self.max_lazy_match && self.lookahead >= MIN_MATCH as u32 {
                    self.match_length -= 1;
                    loop {
                        self.strstart += 1;
                        self.insert_string(self.strstart);
                        self.match_length -= 1;
                        if self.match_length == 0 {
                            break;
                        }
                    }
                    self.strstart += 1;
                } else {
                    self.strstart += self.match_length;
                    self.match_length = 0;
                    self.ins_h = u32::from(self.window[self.strstart as usize]);
                    self.ins_h =
                        self.update_hash(self.ins_h, self.window[self.strstart as usize + 1]);
                }
            } else {
                bflush = self.tally_lit(self.window[self.strstart as usize]);
                self.lookahead -= 1;
                self.strstart += 1;
            }
            if bflush {
                self.flush_block_only(io, false);
                if io.avail_out() == 0 {
                    return BlockState::NeedMore;
                }
            }
        }
        self.insert = self.strstart.min(MIN_MATCH as u32 - 1);
        self.finish_blocks(io, flush)
    }

    /// `deflate_slow()`.
    fn deflate_slow(&mut self, io: &mut Io<'_>, flush: i32) -> BlockState {
        loop {
            if self.lookahead < MIN_LOOKAHEAD {
                self.fill_window(io);
                if self.lookahead < MIN_LOOKAHEAD && flush == Z_NO_FLUSH {
                    return BlockState::NeedMore;
                }
                if self.lookahead == 0 {
                    break;
                }
            }
            let mut hash_head = NIL;
            if self.lookahead >= MIN_MATCH as u32 {
                hash_head = self.insert_string(self.strstart);
            }
            self.prev_length = self.match_length;
            self.prev_match = self.match_start;
            self.match_length = MIN_MATCH as u32 - 1;
            if hash_head != NIL
                && self.prev_length < self.max_lazy_match
                && self.strstart - hash_head <= self.max_dist()
            {
                self.match_length = self.longest_match(hash_head);
                if self.match_length <= 5
                    && (self.strategy == super::Z_FILTERED
                        || (self.match_length == MIN_MATCH as u32
                            && self.strstart - self.match_start > TOO_FAR))
                {
                    self.match_length = MIN_MATCH as u32 - 1;
                }
            }
            if self.prev_length >= MIN_MATCH as u32 && self.match_length <= self.prev_length {
                let max_insert = self.strstart + self.lookahead - MIN_MATCH as u32;
                let bflush = self.tally_dist(
                    self.strstart - 1 - self.prev_match,
                    self.prev_length - MIN_MATCH as u32,
                );
                self.lookahead -= self.prev_length - 1;
                self.prev_length -= 2;
                loop {
                    self.strstart += 1;
                    if self.strstart <= max_insert {
                        self.insert_string(self.strstart);
                    }
                    self.prev_length -= 1;
                    if self.prev_length == 0 {
                        break;
                    }
                }
                self.match_available = false;
                self.match_length = MIN_MATCH as u32 - 1;
                self.strstart += 1;
                if bflush {
                    self.flush_block_only(io, false);
                    if io.avail_out() == 0 {
                        return BlockState::NeedMore;
                    }
                }
            } else if self.match_available {
                let bflush = self.tally_lit(self.window[self.strstart as usize - 1]);
                if bflush {
                    self.flush_block_only(io, false);
                }
                self.strstart += 1;
                self.lookahead -= 1;
                if io.avail_out() == 0 {
                    return BlockState::NeedMore;
                }
            } else {
                self.match_available = true;
                self.strstart += 1;
                self.lookahead -= 1;
            }
        }
        if self.match_available {
            self.tally_lit(self.window[self.strstart as usize - 1]);
            self.match_available = false;
        }
        self.insert = self.strstart.min(MIN_MATCH as u32 - 1);
        self.finish_blocks(io, flush)
    }

    /// `deflate_rle()`.
    #[allow(clippy::cast_possible_truncation)]
    fn deflate_rle(&mut self, io: &mut Io<'_>, flush: i32) -> BlockState {
        loop {
            if self.lookahead <= MAX_MATCH as u32 {
                self.fill_window(io);
                if self.lookahead <= MAX_MATCH as u32 && flush == Z_NO_FLUSH {
                    return BlockState::NeedMore;
                }
                if self.lookahead == 0 {
                    break;
                }
            }
            self.match_length = 0;
            if self.lookahead >= MIN_MATCH as u32 && self.strstart > 0 {
                let w = &self.window;
                let mut scan = self.strstart as usize - 1;
                let prev = w[scan];
                if prev == w[scan + 1] && prev == w[scan + 2] && prev == w[scan + 3] {
                    scan += 3;
                    let strend = self.strstart as usize + MAX_MATCH;
                    'run: loop {
                        for _ in 0..8 {
                            scan += 1;
                            if prev != w[scan] {
                                break 'run;
                            }
                        }
                        if scan >= strend {
                            break;
                        }
                    }
                    self.match_length = (MAX_MATCH - (strend - scan)) as u32;
                    if self.match_length > self.lookahead {
                        self.match_length = self.lookahead;
                    }
                }
            }
            let bflush;
            if self.match_length >= MIN_MATCH as u32 {
                bflush = self.tally_dist(1, self.match_length - MIN_MATCH as u32);
                self.lookahead -= self.match_length;
                self.strstart += self.match_length;
                self.match_length = 0;
            } else {
                bflush = self.tally_lit(self.window[self.strstart as usize]);
                self.lookahead -= 1;
                self.strstart += 1;
            }
            if bflush {
                self.flush_block_only(io, false);
                if io.avail_out() == 0 {
                    return BlockState::NeedMore;
                }
            }
        }
        self.insert = 0;
        self.finish_blocks(io, flush)
    }

    /// `deflate_huff()`.
    fn deflate_huff(&mut self, io: &mut Io<'_>, flush: i32) -> BlockState {
        loop {
            if self.lookahead == 0 {
                self.fill_window(io);
                if self.lookahead == 0 {
                    if flush == Z_NO_FLUSH {
                        return BlockState::NeedMore;
                    }
                    break;
                }
            }
            self.match_length = 0;
            let bflush = self.tally_lit(self.window[self.strstart as usize]);
            self.lookahead -= 1;
            self.strstart += 1;
            if bflush {
                self.flush_block_only(io, false);
                if io.avail_out() == 0 {
                    return BlockState::NeedMore;
                }
            }
        }
        self.insert = 0;
        self.finish_blocks(io, flush)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every length, with the first difference at every place or nowhere,
    /// and with a second difference after it.
    #[test]
    fn common_prefix_finds_the_first_difference() {
        let base: Vec<u8> = (0..320usize).map(|i| (i * 37 + 13) as u8).collect();
        for len in 0..=MAX_MATCH {
            for (at_a, at_b) in [(0, 0), (1, 8), (7, 3)] {
                let a = &base[at_a..at_a + len];
                let mut padded = vec![0; at_b];
                padded.extend_from_slice(a);
                let b = &mut padded[at_b..];
                assert_eq!(common_prefix(a, b), len);
                for i in 0..len {
                    b[i] ^= 0x80;
                    assert_eq!(common_prefix(a, b), i, "len {len}");
                    b[len - 1] ^= 1;
                    assert_eq!(common_prefix(a, b), i, "len {len}");
                    b[len - 1] ^= 1;
                    b[i] ^= 0x80;
                }
            }
        }
    }

    /// A reused state writes what a new one does, whatever it compressed
    /// before, and its hash heads are empty again afterwards.
    #[test]
    fn reused_state_matches_a_new_one() {
        let payloads: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"ab".to_vec(),
            b"abc".to_vec(),
            b"abcdabcd".to_vec(),
            b"The quick brown fox jumps over the lazy dog. ".repeat(20),
            (0..SPARSE_CLEAR_MAX)
                .map(|i| (i * 29 % 251) as u8)
                .collect(),
            (0..=SPARSE_CLEAR_MAX)
                .map(|i| (i * 31 % 253) as u8)
                .collect(),
            // The window slides.
            b"repetitive pattern 0123456789abcdef ".repeat(5000),
            vec![0; 70_000],
        ];
        let mut out = vec![MaybeUninit::uninit(); 200_000];
        let mut run = |s: &mut State, data: &[u8]| {
            let st = s.step(data, &mut out, Z_FINISH);
            assert_eq!(st.status, Z_STREAM_END);
            // SAFETY: `step` wrote the bytes it produced.
            unsafe { super::super::assume_init(&out[..st.produced]) }.to_vec()
        };
        let mut reused = State::new(6, Z_DEFLATED, 15, MAX_MEM_LEVEL, 0).unwrap();
        for window_bits in [-15, 15, 31] {
            for level in -1..=9 {
                for (i, data) in payloads.iter().enumerate() {
                    let mut new =
                        State::new(level, Z_DEFLATED, window_bits, MAX_MEM_LEVEL, 0).unwrap();
                    let expected = run(&mut new, data);
                    reused.reinit(level, window_bits);
                    let got = run(&mut reused, data);
                    assert!(
                        got == expected,
                        "payload {i} level {level} window bits {window_bits}"
                    );
                    reused.clear_hash_of(data);
                    assert!(reused.head.iter().all(|&h| h == 0));
                }
            }
        }
    }
}
