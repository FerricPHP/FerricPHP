// Derived from zlib 1.3 trees.c and deflate.h.
//   trees.c: Copyright (C) 1995-2021 Jean-loup Gailly
//   deflate.h: Copyright (C) 1995-2018 Jean-loup Gailly
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Zlib
//! Huffman tree construction and the bit output of deflate blocks
//! (ref: zlib trees.c): the static trees, the dynamic trees built from the
//! symbol frequencies of a block, and the choice between stored, fixed and
//! dynamic encoding for each block.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
// The casts follow C's mix of `unsigned`, `int` and `size_t`; every value
// is bounded by zlib's limits (64 KiB windows, 32-bit stream counters).

use super::deflate::State;

pub(super) const LENGTH_CODES: usize = 29;
pub(super) const LITERALS: usize = 256;
pub(super) const L_CODES: usize = LITERALS + 1 + LENGTH_CODES;
pub(super) const D_CODES: usize = 30;
pub(super) const BL_CODES: usize = 19;
pub(super) const HEAP_SIZE: usize = 2 * L_CODES + 1;
pub(super) const MAX_BITS: usize = 15;
const MAX_BL_BITS: i32 = 7;
const BUF_SIZE: i32 = 16;
const END_BLOCK: usize = 256;
const REP_3_6: usize = 16;
const REPZ_3_10: usize = 17;
const REPZ_11_138: usize = 18;
const DIST_CODE_LEN: usize = 512;
pub(super) const MIN_MATCH: usize = 3;
pub(super) const MAX_MATCH: usize = 258;

const STORED_BLOCK: u32 = 0;
const STATIC_TREES: u32 = 1;
const DYN_TREES: u32 = 2;

/// `Z_FIXED`.
const Z_FIXED: i32 = 4;

const EXTRA_LBITS: [i32; LENGTH_CODES] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const EXTRA_DBITS: [i32; D_CODES] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const EXTRA_BLBITS: [i32; BL_CODES] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 3, 7];
const BL_ORDER: [usize; BL_CODES] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// `ct_data`: `fc` is the frequency while building and the code after;
/// `dl` is the father node while building and the bit length after.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Ct {
    pub fc: u16,
    pub dl: u16,
}

struct Tables {
    ltree: [Ct; L_CODES + 2],
    dtree: [Ct; D_CODES],
    dist_code: [u8; DIST_CODE_LEN],
    length_code: [u8; MAX_MATCH - MIN_MATCH + 1],
    base_length: [i32; LENGTH_CODES],
    base_dist: [i32; D_CODES],
}

const fn bi_reverse(mut code: u32, mut len: i32) -> u32 {
    let mut res = 0;
    loop {
        res |= code & 1;
        code >>= 1;
        res <<= 1;
        len -= 1;
        if len <= 0 {
            break;
        }
    }
    res >> 1
}

/// `tr_static_init()`, run at compile time.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
const fn build_tables() -> Tables {
    let mut t = Tables {
        ltree: [Ct { fc: 0, dl: 0 }; L_CODES + 2],
        dtree: [Ct { fc: 0, dl: 0 }; D_CODES],
        dist_code: [0; DIST_CODE_LEN],
        length_code: [0; MAX_MATCH - MIN_MATCH + 1],
        base_length: [0; LENGTH_CODES],
        base_dist: [0; D_CODES],
    };
    let mut length = 0usize;
    let mut code = 0usize;
    while code < LENGTH_CODES - 1 {
        t.base_length[code] = length as i32;
        let mut n = 0;
        while n < (1 << EXTRA_LBITS[code]) {
            t.length_code[length] = code as u8;
            length += 1;
            n += 1;
        }
        code += 1;
    }
    t.length_code[length - 1] = code as u8;
    let mut dist = 0usize;
    code = 0;
    while code < 16 {
        t.base_dist[code] = dist as i32;
        let mut n = 0;
        while n < (1 << EXTRA_DBITS[code]) {
            t.dist_code[dist] = code as u8;
            dist += 1;
            n += 1;
        }
        code += 1;
    }
    dist >>= 7;
    while code < D_CODES {
        t.base_dist[code] = (dist << 7) as i32;
        let mut n = 0;
        while n < (1 << (EXTRA_DBITS[code] - 7)) {
            t.dist_code[256 + dist] = code as u8;
            dist += 1;
            n += 1;
        }
        code += 1;
    }
    let mut bl_count = [0u16; MAX_BITS + 1];
    let mut n = 0;
    while n <= 287 {
        let len = if n <= 143 {
            8
        } else if n <= 255 {
            9
        } else if n <= 279 {
            7
        } else {
            8
        };
        t.ltree[n].dl = len;
        bl_count[len as usize] += 1;
        n += 1;
    }
    // gen_codes(static_ltree, L_CODES+1, bl_count)
    let mut next_code = [0u16; MAX_BITS + 1];
    let mut c = 0u32;
    let mut bits = 1;
    while bits <= MAX_BITS {
        c = (c + bl_count[bits - 1] as u32) << 1;
        next_code[bits] = c as u16;
        bits += 1;
    }
    n = 0;
    while n <= L_CODES + 1 {
        let len = t.ltree[n].dl as usize;
        if len != 0 {
            t.ltree[n].fc = bi_reverse(next_code[len] as u32, len as i32) as u16;
            next_code[len] += 1;
        }
        n += 1;
    }
    n = 0;
    while n < D_CODES {
        t.dtree[n].dl = 5;
        t.dtree[n].fc = bi_reverse(n as u32, 5) as u16;
        n += 1;
    }
    t
}

static T: Tables = build_tables();

/// `static_tree_desc`.
pub(super) struct StaticDesc {
    stree: Option<&'static [Ct]>,
    extra_bits: &'static [i32],
    extra_base: usize,
    elems: usize,
    max_length: i32,
}

pub(super) static STATIC_L_DESC: StaticDesc = StaticDesc {
    stree: Some(&T.ltree),
    extra_bits: &EXTRA_LBITS,
    extra_base: LITERALS + 1,
    elems: L_CODES,
    max_length: MAX_BITS as i32,
};
pub(super) static STATIC_D_DESC: StaticDesc = StaticDesc {
    stree: Some(&T.dtree),
    extra_bits: &EXTRA_DBITS,
    extra_base: 0,
    elems: D_CODES,
    max_length: MAX_BITS as i32,
};
static STATIC_BL_DESC: StaticDesc = StaticDesc {
    stree: None,
    extra_bits: &EXTRA_BLBITS,
    extra_base: 0,
    elems: BL_CODES,
    max_length: MAX_BL_BITS,
};

/// `d_code(dist)`: the distance code of `dist` (distance - 1).
#[inline]
fn d_code(dist: usize) -> usize {
    if dist < 256 {
        T.dist_code[dist] as usize
    } else {
        T.dist_code[256 + (dist >> 7)] as usize
    }
}

/// `length_code` of a match length - `MIN_MATCH`.
#[inline]
pub(super) fn length_code(lc: usize) -> usize {
    T.length_code[lc] as usize
}

/// `d_code` for the inline tally.
#[inline]
pub(super) fn dist_code(dist: usize) -> usize {
    d_code(dist)
}

/// The pending output buffer and its bit buffer (`pending_buf`, `pending`,
/// `pending_out`, `bi_buf`, `bi_valid`). The symbol buffer `sym_buf` lies
/// inside `buf` at `lit_bufsize`, as in C. As in C, bytes are written at
/// `buf[len]`: writes happen only while `out` is 0.
#[derive(Debug)]
pub(super) struct Pending {
    pub buf: Vec<u8>,
    /// `pending_out`, an offset into `buf`.
    pub out: usize,
    /// `pending`: bytes waiting in `buf[out..]`.
    pub len: usize,
    pub bi_buf: u16,
    pub bi_valid: i32,
}

impl Pending {
    #[inline]
    pub fn put_byte(&mut self, c: u8) {
        self.buf[self.len] = c;
        self.len += 1;
    }

    #[inline]
    fn put_short(&mut self, w: u16) {
        let [lo, hi] = w.to_le_bytes();
        self.put_byte(lo);
        self.put_byte(hi);
    }

    /// `putShortMSB()`.
    pub fn put_short_msb(&mut self, b: u32) {
        #[allow(clippy::cast_possible_truncation)]
        {
            self.put_byte((b >> 8) as u8);
            self.put_byte((b & 0xff) as u8);
        }
    }

    /// `send_bits()`.
    #[inline]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn send_bits(&mut self, value: u32, length: i32) {
        let val = u32::from(value as u16);
        if self.bi_valid > BUF_SIZE - length {
            self.bi_buf |= (val << self.bi_valid) as u16;
            self.put_short(self.bi_buf);
            self.bi_buf = (val >> (BUF_SIZE - self.bi_valid)) as u16;
            self.bi_valid += length - BUF_SIZE;
        } else {
            self.bi_buf |= (val << self.bi_valid) as u16;
            self.bi_valid += length;
        }
    }

    #[inline]
    fn send_code(&mut self, c: usize, tree: &[Ct]) {
        self.send_bits(u32::from(tree[c].fc), i32::from(tree[c].dl));
    }

    /// `bi_flush()`.
    pub fn bi_flush(&mut self) {
        if self.bi_valid == 16 {
            self.put_short(self.bi_buf);
            self.bi_buf = 0;
            self.bi_valid = 0;
        } else if self.bi_valid >= 8 {
            #[allow(clippy::cast_possible_truncation)]
            self.put_byte(self.bi_buf as u8);
            self.bi_buf >>= 8;
            self.bi_valid -= 8;
        }
    }

    /// `bi_windup()`.
    fn bi_windup(&mut self) {
        if self.bi_valid > 8 {
            self.put_short(self.bi_buf);
        } else if self.bi_valid > 0 {
            #[allow(clippy::cast_possible_truncation)]
            self.put_byte(self.bi_buf as u8);
        }
        self.bi_buf = 0;
        self.bi_valid = 0;
    }
}

/// The heap and counters `build_tree()` works in.
#[derive(Debug)]
pub(super) struct TreeWork {
    bl_count: [u16; MAX_BITS + 1],
    heap: [i32; 2 * L_CODES + 1],
    heap_len: i32,
    heap_max: i32,
    depth: [u8; 2 * L_CODES + 1],
    pub opt_len: u64,
    pub static_len: u64,
}

impl TreeWork {
    pub fn new() -> Self {
        TreeWork {
            bl_count: [0; MAX_BITS + 1],
            heap: [0; 2 * L_CODES + 1],
            heap_len: 0,
            heap_max: 0,
            depth: [0; 2 * L_CODES + 1],
            opt_len: 0,
            static_len: 0,
        }
    }
}

const SMALLEST: usize = 1;

#[inline]
#[allow(clippy::cast_sign_loss)]
fn smaller(tree: &[Ct], n: i32, m: i32, depth: &[u8]) -> bool {
    let (n, m) = (n as usize, m as usize);
    tree[n].fc < tree[m].fc || (tree[n].fc == tree[m].fc && depth[n] <= depth[m])
}

/// `pqdownheap()`.
#[allow(clippy::cast_sign_loss)]
fn pqdownheap(w: &mut TreeWork, tree: &[Ct], mut k: usize) {
    let v = w.heap[k];
    let mut j = k << 1;
    while j as i32 <= w.heap_len {
        if (j as i32) < w.heap_len && smaller(tree, w.heap[j + 1], w.heap[j], &w.depth) {
            j += 1;
        }
        if smaller(tree, v, w.heap[j], &w.depth) {
            break;
        }
        w.heap[k] = w.heap[j];
        k = j;
        j <<= 1;
    }
    w.heap[k] = v;
}

/// `gen_bitlen()`.
#[allow(
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap
)]
fn gen_bitlen(w: &mut TreeWork, tree: &mut [Ct], max_code: i32, desc: &StaticDesc) {
    let stree = desc.stree;
    let extra = desc.extra_bits;
    let base = desc.extra_base;
    let max_length = desc.max_length;
    let mut overflow = 0;
    w.bl_count = [0; MAX_BITS + 1];
    tree[w.heap[w.heap_max as usize] as usize].dl = 0;
    let mut h = w.heap_max as usize + 1;
    while h < HEAP_SIZE {
        let n = w.heap[h] as usize;
        let mut bits = i32::from(tree[tree[n].dl as usize].dl) + 1;
        if bits > max_length {
            bits = max_length;
            overflow += 1;
        }
        tree[n].dl = bits as u16;
        h += 1;
        if n as i32 > max_code {
            continue;
        }
        w.bl_count[bits as usize] += 1;
        let mut xbits = 0;
        if n >= base {
            xbits = extra[n - base];
        }
        let f = u64::from(tree[n].fc);
        w.opt_len = w.opt_len.wrapping_add(f * (bits + xbits) as u64);
        if let Some(st) = stree {
            w.static_len = w
                .static_len
                .wrapping_add(f * (i32::from(st[n].dl) + xbits) as u64);
        }
    }
    if overflow == 0 {
        return;
    }
    loop {
        let mut bits = (max_length - 1) as usize;
        while w.bl_count[bits] == 0 {
            bits -= 1;
        }
        w.bl_count[bits] -= 1;
        w.bl_count[bits + 1] += 2;
        w.bl_count[max_length as usize] -= 1;
        overflow -= 2;
        if overflow <= 0 {
            break;
        }
    }
    let mut h = HEAP_SIZE;
    let mut bits = max_length as usize;
    while bits != 0 {
        let mut n = w.bl_count[bits];
        while n != 0 {
            h -= 1;
            let m = w.heap[h];
            if m > max_code {
                continue;
            }
            let m = m as usize;
            if u32::from(tree[m].dl) != bits as u32 {
                w.opt_len = w.opt_len.wrapping_add(
                    (bits as u64)
                        .wrapping_sub(u64::from(tree[m].dl))
                        .wrapping_mul(u64::from(tree[m].fc)),
                );
                tree[m].dl = bits as u16;
            }
            n -= 1;
        }
        bits -= 1;
    }
}

/// `gen_codes()`.
#[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
fn gen_codes(tree: &mut [Ct], max_code: i32, bl_count: &[u16; MAX_BITS + 1]) {
    let mut next_code = [0u16; MAX_BITS + 1];
    let mut code = 0u32;
    for bits in 1..=MAX_BITS {
        code = (code + u32::from(bl_count[bits - 1])) << 1;
        next_code[bits] = code as u16;
    }
    if max_code < 0 {
        return;
    }
    for t in &mut tree[..=max_code as usize] {
        let len = t.dl as usize;
        if len == 0 {
            continue;
        }
        t.fc = bi_reverse(u32::from(next_code[len]), len as i32) as u16;
        next_code[len] = next_code[len].wrapping_add(1);
    }
}

/// `build_tree()`: returns the new `max_code`.
#[allow(
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap
)]
fn build_tree(w: &mut TreeWork, tree: &mut [Ct], desc: &StaticDesc) -> i32 {
    let stree = desc.stree;
    let elems = desc.elems;
    let mut max_code: i32 = -1;
    w.heap_len = 0;
    w.heap_max = HEAP_SIZE as i32;
    for n in 0..elems {
        if tree[n].fc != 0 {
            w.heap_len += 1;
            max_code = n as i32;
            w.heap[w.heap_len as usize] = max_code;
            w.depth[n] = 0;
        } else {
            tree[n].dl = 0;
        }
    }
    while w.heap_len < 2 {
        let node = if max_code < 2 {
            max_code += 1;
            max_code
        } else {
            0
        };
        w.heap_len += 1;
        w.heap[w.heap_len as usize] = node;
        let node = node as usize;
        tree[node].fc = 1;
        w.depth[node] = 0;
        w.opt_len = w.opt_len.wrapping_sub(1);
        if let Some(st) = stree {
            w.static_len = w.static_len.wrapping_sub(u64::from(st[node].dl));
        }
    }
    let mut n = (w.heap_len / 2) as usize;
    while n >= 1 {
        pqdownheap(w, tree, n);
        n -= 1;
    }
    let mut node = elems;
    loop {
        // pqremove
        let n = w.heap[SMALLEST];
        w.heap[SMALLEST] = w.heap[w.heap_len as usize];
        w.heap_len -= 1;
        pqdownheap(w, tree, SMALLEST);
        let m = w.heap[SMALLEST];
        w.heap_max -= 1;
        w.heap[w.heap_max as usize] = n;
        w.heap_max -= 1;
        w.heap[w.heap_max as usize] = m;
        let (nu, mu) = (n as usize, m as usize);
        tree[node].fc = tree[nu].fc.wrapping_add(tree[mu].fc);
        w.depth[node] = (if w.depth[nu] >= w.depth[mu] {
            w.depth[nu]
        } else {
            w.depth[mu]
        })
        .wrapping_add(1);
        tree[nu].dl = node as u16;
        tree[mu].dl = node as u16;
        w.heap[SMALLEST] = node as i32;
        node += 1;
        pqdownheap(w, tree, SMALLEST);
        if w.heap_len < 2 {
            break;
        }
    }
    w.heap_max -= 1;
    w.heap[w.heap_max as usize] = w.heap[SMALLEST];
    gen_bitlen(w, tree, max_code, desc);
    let bl_count = w.bl_count;
    gen_codes(tree, max_code, &bl_count);
    max_code
}

/// `scan_tree()`.
#[allow(clippy::cast_sign_loss)]
fn scan_tree(bl_tree: &mut [Ct], tree: &mut [Ct], max_code: i32) {
    let mut prevlen: i32 = -1;
    let mut nextlen = i32::from(tree[0].dl);
    let mut count = 0;
    let mut max_count = 7;
    let mut min_count = 4;
    if nextlen == 0 {
        max_count = 138;
        min_count = 3;
    }
    tree[(max_code + 1) as usize].dl = 0xffff;
    for n in 0..=max_code as usize {
        let curlen = nextlen;
        nextlen = i32::from(tree[n + 1].dl);
        count += 1;
        if count < max_count && curlen == nextlen {
            continue;
        }
        if count < min_count {
            bl_tree[curlen as usize].fc = bl_tree[curlen as usize].fc.wrapping_add(count);
        } else if curlen != 0 {
            if curlen != prevlen {
                bl_tree[curlen as usize].fc = bl_tree[curlen as usize].fc.wrapping_add(1);
            }
            bl_tree[REP_3_6].fc = bl_tree[REP_3_6].fc.wrapping_add(1);
        } else if count <= 10 {
            bl_tree[REPZ_3_10].fc = bl_tree[REPZ_3_10].fc.wrapping_add(1);
        } else {
            bl_tree[REPZ_11_138].fc = bl_tree[REPZ_11_138].fc.wrapping_add(1);
        }
        count = 0;
        prevlen = curlen;
        if nextlen == 0 {
            max_count = 138;
            min_count = 3;
        } else if curlen == nextlen {
            max_count = 6;
            min_count = 3;
        } else {
            max_count = 7;
            min_count = 4;
        }
    }
}

/// `send_tree()`.
#[allow(clippy::cast_sign_loss)]
fn send_tree(p: &mut Pending, bl_tree: &[Ct], tree: &[Ct], max_code: i32) {
    let mut prevlen: i32 = -1;
    let mut nextlen = i32::from(tree[0].dl);
    let mut count: i32 = 0;
    let mut max_count = 7;
    let mut min_count = 4;
    if nextlen == 0 {
        max_count = 138;
        min_count = 3;
    }
    for n in 0..=max_code as usize {
        let curlen = nextlen;
        nextlen = i32::from(tree[n + 1].dl);
        count += 1;
        if count < max_count && curlen == nextlen {
            continue;
        }
        if count < min_count {
            loop {
                p.send_code(curlen as usize, bl_tree);
                count -= 1;
                if count == 0 {
                    break;
                }
            }
        } else if curlen != 0 {
            if curlen != prevlen {
                p.send_code(curlen as usize, bl_tree);
                count -= 1;
            }
            p.send_code(REP_3_6, bl_tree);
            p.send_bits((count - 3) as u32, 2);
        } else if count <= 10 {
            p.send_code(REPZ_3_10, bl_tree);
            p.send_bits((count - 3) as u32, 3);
        } else {
            p.send_code(REPZ_11_138, bl_tree);
            p.send_bits((count - 11) as u32, 7);
        }
        count = 0;
        prevlen = curlen;
        if nextlen == 0 {
            max_count = 138;
            min_count = 3;
        } else if curlen == nextlen {
            max_count = 6;
            min_count = 3;
        } else {
            max_count = 7;
            min_count = 4;
        }
    }
}

/// `compress_block()`: the symbols of `sym_buf` (at `sym_off` in the
/// pending buffer) in the given trees.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn compress_block(p: &mut Pending, sym_off: usize, sym_next: usize, ltree: &[Ct], dtree: &[Ct]) {
    let mut sx = 0;
    if sym_next != 0 {
        loop {
            let mut dist = usize::from(p.buf[sym_off + sx]);
            dist += usize::from(p.buf[sym_off + sx + 1]) << 8;
            let mut lc = usize::from(p.buf[sym_off + sx + 2]);
            sx += 3;
            if dist == 0 {
                p.send_code(lc, ltree);
            } else {
                let code = T.length_code[lc] as usize;
                p.send_code(code + LITERALS + 1, ltree);
                let extra = EXTRA_LBITS[code];
                if extra != 0 {
                    lc -= T.base_length[code] as usize;
                    p.send_bits(lc as u32, extra);
                }
                dist -= 1;
                let code = d_code(dist);
                p.send_code(code, dtree);
                let extra = EXTRA_DBITS[code];
                if extra != 0 {
                    dist -= T.base_dist[code] as usize;
                    p.send_bits(dist as u32, extra);
                }
            }
            if sx >= sym_next {
                break;
            }
        }
    }
    p.send_code(END_BLOCK, ltree);
}

impl State {
    /// `init_block()`.
    pub(super) fn init_block(&mut self) {
        for t in &mut self.dyn_ltree[..L_CODES] {
            t.fc = 0;
        }
        for t in &mut self.dyn_dtree[..D_CODES] {
            t.fc = 0;
        }
        for t in &mut self.bl_tree[..BL_CODES] {
            t.fc = 0;
        }
        self.dyn_ltree[END_BLOCK].fc = 1;
        self.tw.opt_len = 0;
        self.tw.static_len = 0;
        self.sym_next = 0;
        self.matches = 0;
    }

    /// `_tr_init()`.
    pub(super) fn tr_init(&mut self) {
        self.pending.bi_buf = 0;
        self.pending.bi_valid = 0;
        self.init_block();
    }

    /// `_tr_stored_block()`: `buf` is an offset into the window, or `None`
    /// for a block whose data the caller copies itself.
    #[allow(clippy::cast_possible_truncation)]
    pub(super) fn tr_stored_block(&mut self, buf: Option<usize>, stored_len: usize, last: bool) {
        let p = &mut self.pending;
        p.send_bits((STORED_BLOCK << 1) + u32::from(last), 3);
        p.bi_windup();
        p.put_short(stored_len as u16);
        p.put_short(!(stored_len as u16));
        if let Some(off) = buf {
            if stored_len != 0 {
                let at = p.len;
                p.buf[at..at + stored_len].copy_from_slice(&self.window[off..off + stored_len]);
            }
        }
        p.len += stored_len;
    }

    /// `_tr_flush_bits()`.
    pub(super) fn tr_flush_bits(&mut self) {
        self.pending.bi_flush();
    }

    /// `_tr_align()`.
    pub(super) fn tr_align(&mut self) {
        let p = &mut self.pending;
        p.send_bits(STATIC_TREES << 1, 3);
        p.send_code(END_BLOCK, &T.ltree);
        p.bi_flush();
    }

    /// `build_bl_tree()`.
    #[allow(clippy::cast_sign_loss)]
    fn build_bl_tree(&mut self) -> i32 {
        scan_tree(&mut self.bl_tree, &mut self.dyn_ltree, self.l_max_code);
        scan_tree(&mut self.bl_tree, &mut self.dyn_dtree, self.d_max_code);
        self.bl_max_code = build_tree(&mut self.tw, &mut self.bl_tree, &STATIC_BL_DESC);
        let mut max_blindex = BL_CODES as i32 - 1;
        while max_blindex >= 3 {
            if self.bl_tree[BL_ORDER[max_blindex as usize]].dl != 0 {
                break;
            }
            max_blindex -= 1;
        }
        self.tw.opt_len = self
            .tw
            .opt_len
            .wrapping_add(3 * (max_blindex as u64 + 1) + 5 + 5 + 4);
        max_blindex
    }

    /// `send_all_trees()`.
    #[allow(clippy::cast_sign_loss)]
    fn send_all_trees(&mut self, lcodes: i32, dcodes: i32, blcodes: i32) {
        let p = &mut self.pending;
        p.send_bits((lcodes - 257) as u32, 5);
        p.send_bits((dcodes - 1) as u32, 5);
        p.send_bits((blcodes - 4) as u32, 4);
        for &o in &BL_ORDER[..blcodes as usize] {
            p.send_bits(u32::from(self.bl_tree[o].dl), 3);
        }
        send_tree(p, &self.bl_tree, &self.dyn_ltree, lcodes - 1);
        send_tree(p, &self.bl_tree, &self.dyn_dtree, dcodes - 1);
    }

    /// `_tr_flush_block()`: `buf` is the window offset of the block's data,
    /// or `None` when it has slid out of the window.
    pub(super) fn tr_flush_block(&mut self, buf: Option<usize>, stored_len: usize, last: bool) {
        let mut max_blindex = 0;
        let mut opt_lenb;
        let static_lenb;
        if self.level > 0 {
            self.l_max_code = build_tree(&mut self.tw, &mut self.dyn_ltree, &STATIC_L_DESC);
            self.d_max_code = build_tree(&mut self.tw, &mut self.dyn_dtree, &STATIC_D_DESC);
            max_blindex = self.build_bl_tree();
            opt_lenb = self.tw.opt_len.wrapping_add(3 + 7) >> 3;
            static_lenb = self.tw.static_len.wrapping_add(3 + 7) >> 3;
            if static_lenb <= opt_lenb || self.strategy == Z_FIXED {
                opt_lenb = static_lenb;
            }
        } else {
            opt_lenb = stored_len as u64 + 5;
            static_lenb = opt_lenb;
        }
        if stored_len as u64 + 4 <= opt_lenb && buf.is_some() {
            self.tr_stored_block(buf, stored_len, last);
        } else if static_lenb == opt_lenb {
            let sym_off = self.sym_buf;
            let sym_next = self.sym_next;
            let p = &mut self.pending;
            p.send_bits((STATIC_TREES << 1) + u32::from(last), 3);
            compress_block(p, sym_off, sym_next, &T.ltree, &T.dtree);
        } else {
            self.pending
                .send_bits((DYN_TREES << 1) + u32::from(last), 3);
            self.send_all_trees(self.l_max_code + 1, self.d_max_code + 1, max_blindex + 1);
            let sym_off = self.sym_buf;
            let sym_next = self.sym_next;
            compress_block(
                &mut self.pending,
                sym_off,
                sym_next,
                &self.dyn_ltree,
                &self.dyn_dtree,
            );
        }
        self.init_block();
        if last {
            self.pending.bi_windup();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_tables_match_zlib_trees_h() {
        // A few entries of zlib's generated trees.h.
        assert_eq!(T.ltree[0], Ct { fc: 12, dl: 8 });
        assert_eq!(T.ltree[143], Ct { fc: 253, dl: 8 });
        assert_eq!(T.ltree[144], Ct { fc: 19, dl: 9 });
        assert_eq!(T.ltree[256], Ct { fc: 0, dl: 7 });
        assert_eq!(T.ltree[287], Ct { fc: 227, dl: 8 });
        assert_eq!(T.dtree[1], Ct { fc: 16, dl: 5 });
        assert_eq!(T.dist_code[..8], [0, 1, 2, 3, 4, 4, 5, 5]);
        assert_eq!(T.dist_code[511], 29);
        assert_eq!(T.length_code[255], 28);
        assert_eq!(T.length_code[254], 27);
        assert_eq!(T.base_length[28], 0);
        assert_eq!(T.base_length[27], 224);
        assert_eq!(T.base_dist[29], 24576);
    }
}
