// Derived from bzip2 1.0.8 decompress.c, the decompression half of bzlib.c,
// and bzlib_private.h.
//   Copyright (C) 1996-2019 Julian Seward <jseward@acm.org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: bzip2-1.0.6
//! Decompression: `BZ2_decompress()` (decompress.c), the bit-stream
//! decoder up to the inverse Burrows-Wheeler vector, and the run-length
//! output stage and `BZ2_bzDecompress()` (bzlib.c).
//!
//! C writes the decoder as a coroutine: a `switch` on the state whose
//! `case` labels sit inside the loops, one at each bit read, with the
//! loop variables saved in the state between calls. Here each label is a
//! match arm of a loop over the state, and the variables are fields; an
//! arm reads its bits, runs C's code up to the next read and names the
//! next state, so a call that runs out of input resumes where C would.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use super::huffman::create_decode_tables;
use super::tables::{update_crc, R_NUMS};
use super::{
    Io, BZ_DATA_ERROR, BZ_DATA_ERROR_MAGIC, BZ_OK, BZ_SEQUENCE_ERROR, BZ_STREAM_END, G_SIZE,
    MAX_ALPHA_SIZE, MAX_SELECTORS, N_GROUPS, RUNA, RUNB,
};

// The states (`BZ_X_*`).
pub(super) const X_IDLE: i32 = 1;
const X_OUTPUT: i32 = 2;
const X_MAGIC_1: i32 = 10;
const X_MAGIC_2: i32 = 11;
const X_MAGIC_3: i32 = 12;
const X_MAGIC_4: i32 = 13;
const X_BLKHDR_1: i32 = 14;
const X_BLKHDR_2: i32 = 15;
const X_BLKHDR_3: i32 = 16;
const X_BLKHDR_4: i32 = 17;
const X_BLKHDR_5: i32 = 18;
const X_BLKHDR_6: i32 = 19;
const X_BCRC_1: i32 = 20;
const X_BCRC_2: i32 = 21;
const X_BCRC_3: i32 = 22;
const X_BCRC_4: i32 = 23;
const X_RANDBIT: i32 = 24;
const X_ORIGPTR_1: i32 = 25;
const X_ORIGPTR_2: i32 = 26;
const X_ORIGPTR_3: i32 = 27;
const X_MAPPING_1: i32 = 28;
const X_MAPPING_2: i32 = 29;
const X_SELECTOR_1: i32 = 30;
const X_SELECTOR_2: i32 = 31;
const X_SELECTOR_3: i32 = 32;
const X_CODING_1: i32 = 33;
const X_CODING_2: i32 = 34;
const X_CODING_3: i32 = 35;
const X_MTF_1: i32 = 36;
const X_MTF_2: i32 = 37;
const X_MTF_3: i32 = 38;
const X_MTF_4: i32 = 39;
const X_MTF_5: i32 = 40;
const X_MTF_6: i32 = 41;
const X_ENDHDR_2: i32 = 42;
const X_ENDHDR_3: i32 = 43;
const X_ENDHDR_4: i32 = 44;
const X_ENDHDR_5: i32 = 45;
const X_ENDHDR_6: i32 = 46;
const X_CCRC_1: i32 = 47;
const X_CCRC_2: i32 = 48;
const X_CCRC_3: i32 = 49;
const X_CCRC_4: i32 = 50;

/// `MTFA_SIZE`.
const MTFA_SIZE: usize = 4096;
/// `MTFL_SIZE`.
const MTFL_SIZE: usize = 16;

/// `DState`: everything on the decompression side, with the `bz_stream`
/// counters.
pub(super) struct DState {
    pub(super) state: i32,

    /// The final run-length decoding.
    state_out_ch: u8,
    state_out_len: i32,
    block_randomised: bool,
    r_n_to_go: i32,
    r_t_pos: usize,

    /// The bit stream buffer.
    bs_buff: u32,
    bs_live: i32,

    block_size_100k: i32,
    small_decompress: bool,
    curr_block_no: i32,

    /// Undoing the Burrows-Wheeler transform.
    orig_ptr: i32,
    t_pos: u32,
    k0: u8,
    unzftab: [i32; 256],
    nblock_used: i32,
    cftab: [i32; 257],
    cftab_copy: [i32; 257],

    /// The fast inverse BWT vector, or the small one's 16 + 4 bit halves:
    /// allocated, C's sizes, when the stream header gives the block size,
    /// and, with the state, the only buffers (freed in this order, as
    /// `BZ2_bzDecompressEnd()` frees them).
    tt: Vec<u32>,
    ll16: Vec<u16>,
    ll4: Vec<u8>,

    /// The stored and calculated CRCs.
    stored_block_crc: u32,
    stored_combined_crc: u32,
    calculated_block_crc: u32,
    calculated_combined_crc: u32,

    /// The map of bytes used in the block.
    n_in_use: i32,
    in_use: [bool; 256],
    in_use16: [bool; 16],
    seq_to_unseq: [u8; 256],

    /// Decoding the MTF values.
    mtfa: [u8; MTFA_SIZE],
    mtfbase: [i32; 256 / MTFL_SIZE],
    selector: [u8; MAX_SELECTORS],
    selector_mtf: [u8; MAX_SELECTORS],
    len: [[u8; MAX_ALPHA_SIZE]; N_GROUPS],
    limit: [[i32; MAX_ALPHA_SIZE]; N_GROUPS],
    base: [[i32; MAX_ALPHA_SIZE]; N_GROUPS],
    perm: [[i32; MAX_ALPHA_SIZE]; N_GROUPS],
    min_lens: [i32; N_GROUPS],

    /// The variables of `BZ2_decompress()` kept between calls (C's save
    /// area; `zt` and the table pointers are not needed).
    i: i32,
    j: i32,
    t: i32,
    alpha_size: i32,
    n_groups: i32,
    n_selectors: i32,
    eob: i32,
    group_no: i32,
    group_pos: i32,
    next_sym: i32,
    nblock_max: i32,
    nblock: i32,
    es: i32,
    n: i32,
    curr: i32,
    zn: i32,
    zvec: i32,
    zj: i32,
    g_sel: usize,
    g_minlen: i32,
    /// `save_nblock`, which the output stage reads: `nblock` as of the
    /// last return through `save_state_and_return`.
    save_nblock: i32,

    /// `total_in_lo32`/`hi32` and `total_out_lo32`/`hi32`.
    pub(super) total_in: u64,
    pub(super) total_out: u64,
}

/// `BZ2_indexIntoF()`.
fn index_into_f(indx: i32, cftab: &[i32; 257]) -> u8 {
    let mut nb = 0;
    let mut na = 256;
    loop {
        let mid = usize::midpoint(nb, na);
        if indx >= cftab[mid] {
            nb = mid;
        } else {
            na = mid;
        }
        if na - nb == 1 {
            break;
        }
    }
    nb as u8
}

/// What a step of the MTF decoding loop did.
enum Mtf {
    /// It moved to a state that reads bits.
    Next,
    /// It reached the end-of-block symbol.
    Eob,
}

impl DState {
    /// The set-up half of `BZ2_bzDecompressInit()`: C's one allocation,
    /// the state (C's `sizeof(DState)`, the same page count as this
    /// struct; see the tests).
    // The selector arrays are C's inline `DState` fields, so the struct is
    // built on the stack before it is boxed.
    #[allow(clippy::large_stack_arrays)]
    pub(super) fn new(small: bool) -> Box<Self> {
        Box::new(DState {
            state: X_MAGIC_1,
            state_out_ch: 0,
            state_out_len: 0,
            block_randomised: false,
            r_n_to_go: 0,
            r_t_pos: 0,
            bs_buff: 0,
            bs_live: 0,
            block_size_100k: 0,
            small_decompress: small,
            curr_block_no: 0,
            orig_ptr: 0,
            t_pos: 0,
            k0: 0,
            unzftab: [0; 256],
            nblock_used: 0,
            cftab: [0; 257],
            cftab_copy: [0; 257],
            tt: Vec::new(),
            ll16: Vec::new(),
            ll4: Vec::new(),
            stored_block_crc: 0,
            stored_combined_crc: 0,
            calculated_block_crc: 0,
            calculated_combined_crc: 0,
            n_in_use: 0,
            in_use: [false; 256],
            in_use16: [false; 16],
            seq_to_unseq: [0; 256],
            mtfa: [0; MTFA_SIZE],
            mtfbase: [0; 256 / MTFL_SIZE],
            selector: [0; MAX_SELECTORS],
            selector_mtf: [0; MAX_SELECTORS],
            len: [[0; MAX_ALPHA_SIZE]; N_GROUPS],
            limit: [[0; MAX_ALPHA_SIZE]; N_GROUPS],
            base: [[0; MAX_ALPHA_SIZE]; N_GROUPS],
            perm: [[0; MAX_ALPHA_SIZE]; N_GROUPS],
            min_lens: [0; N_GROUPS],
            i: 0,
            j: 0,
            t: 0,
            alpha_size: 0,
            n_groups: 0,
            n_selectors: 0,
            eob: 0,
            group_no: 0,
            group_pos: 0,
            next_sym: 0,
            nblock_max: 0,
            nblock: 0,
            es: 0,
            n: 0,
            curr: 0,
            zn: 0,
            zvec: 0,
            zj: 0,
            g_sel: 0,
            g_minlen: 0,
            save_nblock: 0,
            total_in: 0,
            total_out: 0,
        })
    }

    /// `GET_BITS`: `n` bits from the stream, `None` when the input ran
    /// out first.
    #[inline]
    fn get_bits(&mut self, io: &mut Io, n: i32) -> Option<u32> {
        loop {
            if self.bs_live >= n {
                let v = (self.bs_buff >> (self.bs_live - n)) & ((1 << n) - 1);
                self.bs_live -= n;
                return Some(v);
            }
            if io.avail_in() == 0 {
                return None;
            }
            self.bs_buff = (self.bs_buff << 8) | u32::from(io.input[io.next_in]);
            self.bs_live += 8;
            io.next_in += 1;
            self.total_in += 1;
        }
    }

    /// `makeMaps_d()`.
    fn make_maps_d(&mut self) {
        self.n_in_use = 0;
        for i in 0..256 {
            if self.in_use[i] {
                self.seq_to_unseq[self.n_in_use as usize] = i as u8;
                self.n_in_use += 1;
            }
        }
    }

    /// The first half of `GET_MTF_VAL`, up to its first bit read: moves
    /// to the next group of 50 symbols when one is used up. `false` for
    /// `BZ_DATA_ERROR`.
    fn mtf_val_start(&mut self) -> bool {
        if self.group_pos == 0 {
            self.group_no += 1;
            if self.group_no >= self.n_selectors {
                return false;
            }
            self.group_pos = G_SIZE as i32;
            self.g_sel = usize::from(self.selector[self.group_no as usize]);
            self.g_minlen = self.min_lens[self.g_sel];
        }
        self.group_pos -= 1;
        self.zn = self.g_minlen;
        true
    }

    /// The rest of `GET_MTF_VAL`, from the test of `zvec` against the
    /// code limit: `Ok(Some(symbol))`, `Ok(None)` when it needs a bit the
    /// input does not have yet (the state is then `label2`), or
    /// `Err(BZ_DATA_ERROR)`.
    fn mtf_val_finish(&mut self, io: &mut Io, label2: i32) -> Result<Option<i32>, i32> {
        loop {
            if self.zn > 20 {
                // the longest code
                return Err(BZ_DATA_ERROR);
            }
            if self.zvec <= self.limit[self.g_sel][self.zn as usize] {
                break;
            }
            self.zn += 1;
            self.state = label2;
            let Some(zj) = self.get_bits(io, 1) else {
                return Ok(None);
            };
            self.zj = zj as i32;
            self.zvec = (self.zvec << 1) | self.zj;
        }
        let idx = self.zvec - self.base[self.g_sel][self.zn as usize];
        if idx < 0 || idx >= MAX_ALPHA_SIZE as i32 {
            return Err(BZ_DATA_ERROR);
        }
        Ok(Some(self.perm[self.g_sel][idx as usize]))
    }

    /// One pass of the RUNA/RUNB `do` loop's body, up to its
    /// `GET_MTF_VAL`.
    fn run_step(&mut self) -> Result<Mtf, i32> {
        // Keeps N (and so es) from overflowing: the most RUNA/RUNB can
        // encode is the block size after the initial RLE, 900k, so 2
        // million rejects no legitimate input.
        if self.n >= 2 * 1024 * 1024 {
            return Err(BZ_DATA_ERROR);
        }
        if self.next_sym == i32::from(RUNA) {
            self.es += self.n;
        } else if self.next_sym == i32::from(RUNB) {
            self.es += 2 * self.n;
        }
        self.n *= 2;
        if !self.mtf_val_start() {
            return Err(BZ_DATA_ERROR);
        }
        self.state = X_MTF_3;
        Ok(Mtf::Next)
    }

    /// Stores the byte `uc` at `nblock`.
    fn put_t(&mut self, uc: u8) {
        if self.small_decompress {
            self.ll16[self.nblock as usize] = u16::from(uc);
        } else {
            self.tt[self.nblock as usize] = u32::from(uc);
        }
        self.nblock += 1;
    }

    /// The end of a RUNA/RUNB run: writes the run.
    fn run_end(&mut self) -> Result<(), i32> {
        self.es += 1;
        let uc = self.seq_to_unseq[usize::from(self.mtfa[self.mtfbase[0] as usize])];
        self.unzftab[usize::from(uc)] += self.es;

        while self.es > 0 {
            if self.nblock >= self.nblock_max {
                return Err(BZ_DATA_ERROR);
            }
            self.put_t(uc);
            self.es -= 1;
        }
        Ok(())
    }

    /// `uc = MTF(nextSym - 1)`: moves entry `nn` of the MTF list to the
    /// front.
    fn mtf_decode(&mut self, nn: usize) -> u8 {
        if nn < 8 {
            // Avoid the general-case expense. The first list is the 16
            // bytes at mtfbase[0] (mtfbase[1] is at least 16 further):
            // shifting the low nn + 1 of its first 8 up one byte moves
            // entries 0..nn to 1..=nn, as C's byte loop does.
            let pp = self.mtfbase[0] as usize;
            let list: &mut [u8; 8] = (&mut self.mtfa[pp..pp + 8]).try_into().expect("8 bytes");
            let w = u64::from_le_bytes(*list);
            let uc = (w >> (8 * nn)) as u8;
            let mask = u64::MAX >> (8 * (7 - nn));
            *list = ((w & !mask) | ((w << 8) & mask) | u64::from(uc)).to_le_bytes();
            uc
        } else if nn < MTFL_SIZE {
            let pp = self.mtfbase[0] as usize;
            let list = &mut self.mtfa[pp..=pp + nn];
            let uc = list[nn];
            list.rotate_right(1);
            debug_assert_eq!(list[0], uc);
            uc
        } else {
            // The general case.
            let mut lno = nn / MTFL_SIZE;
            let off = nn % MTFL_SIZE;
            let mut pp = self.mtfbase[lno] as usize + off;
            let uc = self.mtfa[pp];
            while pp > self.mtfbase[lno] as usize {
                self.mtfa[pp] = self.mtfa[pp - 1];
                pp -= 1;
            }
            self.mtfbase[lno] += 1;
            while lno > 0 {
                self.mtfbase[lno] -= 1;
                self.mtfa[self.mtfbase[lno] as usize] =
                    self.mtfa[self.mtfbase[lno - 1] as usize + MTFL_SIZE - 1];
                lno -= 1;
            }
            self.mtfbase[0] -= 1;
            self.mtfa[self.mtfbase[0] as usize] = uc;
            if self.mtfbase[0] == 0 {
                let mut kk = MTFA_SIZE - 1;
                for ii in (0..256 / MTFL_SIZE).rev() {
                    for jj in (0..MTFL_SIZE).rev() {
                        self.mtfa[kk] = self.mtfa[self.mtfbase[ii] as usize + jj];
                        kk -= 1;
                    }
                    self.mtfbase[ii] = kk as i32 + 1;
                }
            }
            uc
        }
    }

    /// The top of the MTF loop (`while (True) { if (nextSym == EOB) ...`)
    /// with `next_sym` decoded.
    fn mtf_loop_top(&mut self) -> Result<Mtf, i32> {
        if self.next_sym == self.eob {
            return Ok(Mtf::Eob);
        }

        if self.next_sym == i32::from(RUNA) || self.next_sym == i32::from(RUNB) {
            self.es = -1;
            self.n = 1;
            return self.run_step();
        }

        if self.nblock >= self.nblock_max {
            return Err(BZ_DATA_ERROR);
        }
        // A symbol past the alphabet comes only from corrupt code tables
        // (C then reads past mtfbase).
        let nn = (self.next_sym - 1) as u32 as usize;
        if nn >= 256 {
            return Err(BZ_DATA_ERROR);
        }
        let uc = self.mtf_decode(nn);
        let b = self.seq_to_unseq[usize::from(uc)];
        self.unzftab[usize::from(b)] += 1;
        self.put_t(b);

        if !self.mtf_val_start() {
            return Err(BZ_DATA_ERROR);
        }
        self.state = X_MTF_5;
        Ok(Mtf::Next)
    }

    /// `SET_LL4`.
    fn set_ll4(&mut self, i: usize, n: u32) {
        let b = &mut self.ll4[i >> 1];
        if i & 1 == 0 {
            *b = (*b & 0xf0) | n as u8;
        } else {
            *b = (*b & 0x0f) | ((n as u8) << 4);
        }
    }

    /// `GET_LL4`.
    fn get_ll4(&self, i: usize) -> u32 {
        (u32::from(self.ll4[i >> 1]) >> ((i << 2) & 0x4)) & 0xf
    }

    /// `SET_LL`.
    fn set_ll(&mut self, i: usize, n: u32) {
        self.ll16[i] = (n & 0xffff) as u16;
        self.set_ll4(i, n >> 16);
    }

    /// `GET_LL`.
    fn get_ll(&self, i: usize) -> u32 {
        u32::from(self.ll16[i]) | (self.get_ll4(i) << 16)
    }

    /// The block size in bytes: the bound of `t_pos`.
    fn t_limit(&self) -> u32 {
        100_000 * self.block_size_100k as u32
    }

    /// `BZ_GET_FAST`: `None` is C's `return True` (corrupt data).
    #[inline]
    fn get_fast(&mut self) -> Option<u8> {
        if self.t_pos >= self.t_limit() {
            return None;
        }
        self.t_pos = self.tt[self.t_pos as usize];
        let c = (self.t_pos & 0xff) as u8;
        self.t_pos >>= 8;
        Some(c)
    }

    /// `BZ_GET_SMALL`: `None` is C's `return True` (corrupt data).
    #[inline]
    fn get_small(&mut self) -> Option<u8> {
        if self.t_pos >= self.t_limit() {
            return None;
        }
        let c = index_into_f(self.t_pos as i32, &self.cftab);
        self.t_pos = self.get_ll(self.t_pos as usize);
        Some(c)
    }

    /// `BZ_RAND_UPD_MASK` then `BZ_RAND_MASK`.
    #[inline]
    fn rand_mask(&mut self) -> u8 {
        if self.r_n_to_go == 0 {
            self.r_n_to_go = R_NUMS[self.r_t_pos];
            self.r_t_pos += 1;
            if self.r_t_pos == 512 {
                self.r_t_pos = 0;
            }
        }
        self.r_n_to_go -= 1;
        u8::from(self.r_n_to_go == 1)
    }

    /// The end of the block's symbols: checks the counts, builds the
    /// inverse BWT vector and starts the output (`Ok(true)`), or
    /// `Ok(false)` for C's `return True` on a corrupt first pointer (which
    /// leaves the save area as it was).
    fn finish_block(&mut self) -> Result<bool, i32> {
        // Now nblock is known, so origPtr can be checked better.
        if self.orig_ptr < 0 || self.orig_ptr >= self.nblock {
            return Err(BZ_DATA_ERROR);
        }

        // Set up cftab to facilitate generation of T^(-1).
        // Check: unzftab entries in range.
        if self.unzftab.iter().any(|&u| u < 0 || u > self.nblock) {
            return Err(BZ_DATA_ERROR);
        }
        // Actually generate cftab.
        self.cftab[0] = 0;
        self.cftab[1..=256].copy_from_slice(&self.unzftab);
        for i in 1..=256 {
            self.cftab[i] += self.cftab[i - 1];
        }
        // Check: cftab entries in range (== nblock is legitimate).
        if self.cftab.iter().any(|&c| c < 0 || c > self.nblock) {
            return Err(BZ_DATA_ERROR);
        }
        // Check: cftab entries non-descending.
        if self.cftab.windows(2).any(|w| w[0] > w[1]) {
            return Err(BZ_DATA_ERROR);
        }

        self.state_out_len = 0;
        self.state_out_ch = 0;
        self.calculated_block_crc = 0xffff_ffff;
        self.state = X_OUTPUT;

        let nblock = self.nblock as usize;
        if self.small_decompress {
            // A copy of cftab, used in generating T.
            self.cftab_copy = self.cftab;

            // Compute the T vector.
            for i in 0..nblock {
                let uc = usize::from(self.ll16[i] as u8);
                self.set_ll(i, self.cftab_copy[uc] as u32);
                self.cftab_copy[uc] += 1;
            }

            // Compute T^(-1) by pointer reversal on T.
            let mut i = self.orig_ptr as usize;
            let mut j = self.get_ll(i) as usize;
            loop {
                let tmp = self.get_ll(j) as usize;
                self.set_ll(j, i as u32);
                i = j;
                j = tmp;
                if i == self.orig_ptr as usize {
                    break;
                }
            }

            self.t_pos = self.orig_ptr as u32;
            self.nblock_used = 0;
            if self.block_randomised {
                self.r_n_to_go = 0;
                self.r_t_pos = 0;
                let Some(k0) = self.get_small() else {
                    return Ok(false);
                };
                self.nblock_used += 1;
                self.k0 = k0 ^ self.rand_mask();
            } else {
                let Some(k0) = self.get_small() else {
                    return Ok(false);
                };
                self.k0 = k0;
                self.nblock_used += 1;
            }
        } else {
            // Compute the T^(-1) vector.
            let tt = &mut self.tt[..nblock];
            let cftab = &mut self.cftab;
            for i in 0..nblock {
                let uc = (tt[i] & 0xff) as usize;
                let at = cftab[uc] as usize;
                tt[at] |= (i as u32) << 8;
                cftab[uc] += 1;
            }

            self.t_pos = self.tt[self.orig_ptr as usize] >> 8;
            self.nblock_used = 0;
            if self.block_randomised {
                self.r_n_to_go = 0;
                self.r_t_pos = 0;
                let Some(k0) = self.get_fast() else {
                    return Ok(false);
                };
                self.nblock_used += 1;
                self.k0 = k0 ^ self.rand_mask();
            } else {
                let Some(k0) = self.get_fast() else {
                    return Ok(false);
                };
                self.k0 = k0;
                self.nblock_used += 1;
            }
        }
        Ok(true)
    }

    /// Allocates the inverse BWT vectors for the block size just read.
    fn alloc_block(&mut self) {
        let n = self.block_size_100k as usize * 100_000;
        if self.small_decompress {
            self.ll16 = vec![0; n];
            self.ll4 = vec![0; n.div_ceil(2)];
        } else {
            self.tt = vec![0; n];
        }
    }

    /// `BZ2_decompress()`.
    fn decode(&mut self, io: &mut Io) -> i32 {
        if self.state == X_MAGIC_1 {
            // Initialise the save area.
            self.i = 0;
            self.j = 0;
            self.t = 0;
            self.alpha_size = 0;
            self.n_groups = 0;
            self.n_selectors = 0;
            self.eob = 0;
            self.group_no = 0;
            self.group_pos = 0;
            self.next_sym = 0;
            self.nblock_max = 0;
            self.nblock = 0;
            self.es = 0;
            self.n = 0;
            self.curr = 0;
            self.zn = 0;
            self.zvec = 0;
            self.zj = 0;
            self.g_sel = 0;
            self.g_minlen = 0;
            self.save_nblock = 0;
        }
        match self.decode_states(io) {
            Ok(r) => {
                // save_state_and_return
                self.save_nblock = self.nblock;
                r
            }
            // C's `return True` from inside BZ_GET_FAST/BZ_GET_SMALL.
            Err(r) => r,
        }
    }

    /// The `switch` of `BZ2_decompress()`. `Err` returns skip the save.
    #[allow(clippy::too_many_lines)]
    fn decode_states(&mut self, io: &mut Io) -> Result<i32, i32> {
        macro_rules! get {
            ($s:expr, $n:expr) => {
                match $s.get_bits(io, $n) {
                    Some(v) => v,
                    None => return Ok(BZ_OK),
                }
            };
        }
        macro_rules! check {
            ($r:expr) => {
                match $r {
                    Ok(v) => v,
                    Err(code) => return Ok(code),
                }
            };
        }

        loop {
            match self.state {
                X_MAGIC_1 => {
                    if get!(self, 8) != u32::from(b'B') {
                        return Ok(BZ_DATA_ERROR_MAGIC);
                    }
                    self.state = X_MAGIC_2;
                }
                X_MAGIC_2 => {
                    if get!(self, 8) != u32::from(b'Z') {
                        return Ok(BZ_DATA_ERROR_MAGIC);
                    }
                    self.state = X_MAGIC_3;
                }
                X_MAGIC_3 => {
                    if get!(self, 8) != u32::from(b'h') {
                        return Ok(BZ_DATA_ERROR_MAGIC);
                    }
                    self.state = X_MAGIC_4;
                }
                X_MAGIC_4 => {
                    self.block_size_100k = get!(self, 8) as i32;
                    if self.block_size_100k < i32::from(b'1')
                        || self.block_size_100k > i32::from(b'9')
                    {
                        return Ok(BZ_DATA_ERROR_MAGIC);
                    }
                    self.block_size_100k -= i32::from(b'0');
                    self.alloc_block();
                    self.state = X_BLKHDR_1;
                }
                X_BLKHDR_1 => {
                    let uc = get!(self, 8);
                    if uc == 0x17 {
                        self.state = X_ENDHDR_2;
                        continue;
                    }
                    if uc != 0x31 {
                        return Ok(BZ_DATA_ERROR);
                    }
                    self.state = X_BLKHDR_2;
                }
                X_BLKHDR_2 | X_BLKHDR_3 | X_BLKHDR_4 | X_BLKHDR_5 | X_BLKHDR_6 => {
                    const WANT: [u32; 5] = [0x41, 0x59, 0x26, 0x53, 0x59];
                    let k = (self.state - X_BLKHDR_2) as usize;
                    if get!(self, 8) != WANT[k] {
                        return Ok(BZ_DATA_ERROR);
                    }
                    if self.state == X_BLKHDR_6 {
                        self.curr_block_no += 1;
                        self.stored_block_crc = 0;
                        self.state = X_BCRC_1;
                    } else {
                        self.state += 1;
                    }
                }
                X_BCRC_1 | X_BCRC_2 | X_BCRC_3 | X_BCRC_4 => {
                    let uc = get!(self, 8);
                    self.stored_block_crc = (self.stored_block_crc << 8) | uc;
                    self.state += 1; // X_BCRC_4 + 1 == X_RANDBIT
                }
                X_RANDBIT => {
                    self.block_randomised = get!(self, 1) != 0;
                    self.orig_ptr = 0;
                    self.state = X_ORIGPTR_1;
                }
                X_ORIGPTR_1 | X_ORIGPTR_2 | X_ORIGPTR_3 => {
                    let uc = get!(self, 8);
                    self.orig_ptr = (self.orig_ptr << 8) | uc as i32;
                    if self.state != X_ORIGPTR_3 {
                        self.state += 1;
                        continue;
                    }
                    if self.orig_ptr < 0 {
                        return Ok(BZ_DATA_ERROR);
                    }
                    if self.orig_ptr > 10 + 100_000 * self.block_size_100k {
                        return Ok(BZ_DATA_ERROR);
                    }
                    // Receive the mapping table.
                    self.i = 0;
                    self.state = X_MAPPING_1;
                }
                X_MAPPING_1 => {
                    let uc = get!(self, 1);
                    self.in_use16[self.i as usize] = uc == 1;
                    self.i += 1;
                    if self.i < 16 {
                        continue;
                    }
                    self.in_use = [false; 256];
                    self.i = 0;
                    if let Some(code) = self.next_mapping_row() {
                        return Ok(code);
                    }
                }
                X_MAPPING_2 => {
                    let uc = get!(self, 1);
                    if uc == 1 {
                        self.in_use[(self.i * 16 + self.j) as usize] = true;
                    }
                    self.j += 1;
                    if self.j < 16 {
                        continue;
                    }
                    self.i += 1;
                    if let Some(code) = self.next_mapping_row() {
                        return Ok(code);
                    }
                }
                X_SELECTOR_1 => {
                    self.n_groups = get!(self, 3) as i32;
                    if self.n_groups < 2 || self.n_groups > N_GROUPS as i32 {
                        return Ok(BZ_DATA_ERROR);
                    }
                    self.state = X_SELECTOR_2;
                }
                X_SELECTOR_2 => {
                    self.n_selectors = get!(self, 15) as i32;
                    if self.n_selectors < 1 {
                        return Ok(BZ_DATA_ERROR);
                    }
                    self.i = 0;
                    self.j = 0;
                    self.state = X_SELECTOR_3;
                }
                X_SELECTOR_3 => {
                    let uc = get!(self, 1);
                    if uc != 0 {
                        self.j += 1;
                        if self.j >= self.n_groups {
                            return Ok(BZ_DATA_ERROR);
                        }
                        continue;
                    }
                    // More than BZ_MAX_SELECTORS can never be used, but some
                    // implementations "round up" their number: ignore them.
                    if (self.i as usize) < MAX_SELECTORS {
                        self.selector_mtf[self.i as usize] = self.j as u8;
                    }
                    self.i += 1;
                    if self.i < self.n_selectors {
                        self.j = 0;
                        continue;
                    }
                    if self.n_selectors > MAX_SELECTORS as i32 {
                        self.n_selectors = MAX_SELECTORS as i32;
                    }

                    // Undo the MTF values for the selectors.
                    let mut pos = [0u8; N_GROUPS];
                    for (v, p) in pos.iter_mut().enumerate().take(self.n_groups as usize) {
                        *p = v as u8;
                    }
                    for i in 0..self.n_selectors as usize {
                        let mut v = usize::from(self.selector_mtf[i]);
                        let tmp = pos[v];
                        while v > 0 {
                            pos[v] = pos[v - 1];
                            v -= 1;
                        }
                        pos[0] = tmp;
                        self.selector[i] = tmp;
                    }

                    // Now the coding tables.
                    self.t = 0;
                    self.state = X_CODING_1;
                }
                X_CODING_1 => {
                    self.curr = get!(self, 5) as i32;
                    self.i = 0;
                    if self.curr < 1 || self.curr > 20 {
                        return Ok(BZ_DATA_ERROR);
                    }
                    self.state = X_CODING_2;
                }
                X_CODING_2 => {
                    let uc = get!(self, 1);
                    if uc != 0 {
                        self.state = X_CODING_3;
                        continue;
                    }
                    self.len[self.t as usize][self.i as usize] = self.curr as u8;
                    self.i += 1;
                    if self.i < self.alpha_size {
                        if self.curr < 1 || self.curr > 20 {
                            return Ok(BZ_DATA_ERROR);
                        }
                        continue;
                    }
                    self.t += 1;
                    if self.t < self.n_groups {
                        self.state = X_CODING_1;
                        continue;
                    }
                    if let Some(code) = self.start_mtf() {
                        return Ok(code);
                    }
                }
                X_CODING_3 => {
                    let uc = get!(self, 1);
                    if uc == 0 {
                        self.curr += 1;
                    } else {
                        self.curr -= 1;
                    }
                    if self.curr < 1 || self.curr > 20 {
                        return Ok(BZ_DATA_ERROR);
                    }
                    self.state = X_CODING_2;
                }
                X_MTF_1 | X_MTF_3 | X_MTF_5 => {
                    if io.avail_in() >= 3 {
                        // Returns with less than 3 bytes left, or done.
                        if let Some(r) = self.mtf_fast(io)? {
                            return Ok(r);
                        }
                        continue;
                    }
                    self.zvec = get!(self, self.zn) as i32;
                    let label2 = self.state + 1;
                    let Some(sym) = check!(self.mtf_val_finish(io, label2)) else {
                        return Ok(BZ_OK);
                    };
                    if let Some(r) = self.after_mtf_val(sym, label2)? {
                        return Ok(r);
                    }
                }
                X_MTF_2 | X_MTF_4 | X_MTF_6 => {
                    self.zj = get!(self, 1) as i32;
                    self.zvec = (self.zvec << 1) | self.zj;
                    let label2 = self.state;
                    let Some(sym) = check!(self.mtf_val_finish(io, label2)) else {
                        return Ok(BZ_OK);
                    };
                    if let Some(r) = self.after_mtf_val(sym, label2)? {
                        return Ok(r);
                    }
                }
                X_ENDHDR_2 | X_ENDHDR_3 | X_ENDHDR_4 | X_ENDHDR_5 | X_ENDHDR_6 => {
                    const WANT: [u32; 5] = [0x72, 0x45, 0x38, 0x50, 0x90];
                    let k = (self.state - X_ENDHDR_2) as usize;
                    if get!(self, 8) != WANT[k] {
                        return Ok(BZ_DATA_ERROR);
                    }
                    if self.state == X_ENDHDR_6 {
                        self.stored_combined_crc = 0;
                    }
                    self.state += 1; // X_ENDHDR_6 + 1 == X_CCRC_1
                }
                X_CCRC_1 | X_CCRC_2 | X_CCRC_3 | X_CCRC_4 => {
                    let uc = get!(self, 8);
                    self.stored_combined_crc = (self.stored_combined_crc << 8) | uc;
                    if self.state == X_CCRC_4 {
                        self.state = X_IDLE;
                        return Ok(BZ_STREAM_END);
                    }
                    self.state += 1;
                }
                // AssertH(False, 4001): the callers never get here.
                _ => return Ok(BZ_SEQUENCE_ERROR),
            }
        }
    }

    /// Moves `i` to the next row of 16 bytes marked in use and to state
    /// `X_MAPPING_2`, or, after the last, builds the maps and moves to
    /// `X_SELECTOR_1`. `Some(code)` on an error.
    fn next_mapping_row(&mut self) -> Option<i32> {
        while self.i < 16 && !self.in_use16[self.i as usize] {
            self.i += 1;
        }
        if self.i < 16 {
            self.j = 0;
            self.state = X_MAPPING_2;
            return None;
        }
        self.make_maps_d();
        if self.n_in_use == 0 {
            return Some(BZ_DATA_ERROR);
        }
        self.alpha_size = self.n_in_use + 2;
        // Now the selectors.
        self.state = X_SELECTOR_1;
        None
    }

    /// After the coding tables: builds the decoding tables, starts the MTF
    /// list and moves to the first symbol's read. `Some(code)` on an
    /// error.
    fn start_mtf(&mut self) -> Option<i32> {
        let alpha_size = self.alpha_size as usize;
        // Create the Huffman decoding tables.
        for t in 0..self.n_groups as usize {
            let mut min_len = 32;
            let mut max_len = 0;
            for &l in &self.len[t][..alpha_size] {
                let l = i32::from(l);
                if l > max_len {
                    max_len = l;
                }
                if l < min_len {
                    min_len = l;
                }
            }
            create_decode_tables(
                &mut self.limit[t],
                &mut self.base[t],
                &mut self.perm[t],
                &self.len[t],
                min_len,
                max_len,
                alpha_size,
            );
            self.min_lens[t] = min_len;
        }

        // Now the MTF values.
        self.eob = self.n_in_use + 1;
        self.nblock_max = 100_000 * self.block_size_100k;
        self.group_no = -1;
        self.group_pos = 0;

        self.unzftab = [0; 256];

        // MTF init.
        let mut kk = MTFA_SIZE - 1;
        for ii in (0..256 / MTFL_SIZE).rev() {
            for jj in (0..MTFL_SIZE).rev() {
                self.mtfa[kk] = (ii * MTFL_SIZE + jj) as u8;
                kk -= 1;
            }
            self.mtfbase[ii] = kk as i32 + 1;
        }

        self.nblock = 0;
        if !self.mtf_val_start() {
            return Some(BZ_DATA_ERROR);
        }
        self.state = X_MTF_1;
        None
    }

    /// Continues after a `GET_MTF_VAL` that ended in state `label2`
    /// (`X_MTF_2`, `_4` or `_6`) with `sym`. `Ok(Some(code))` returns
    /// `code`; `Err` is the unsaved `return True`.
    fn after_mtf_val(&mut self, sym: i32, label2: i32) -> Result<Option<i32>, i32> {
        self.next_sym = sym;
        let step = if label2 == X_MTF_4 {
            // Inside the RUNA/RUNB loop: `while (nextSym == BZ_RUNA ||
            // nextSym == BZ_RUNB)`.
            if sym == i32::from(RUNA) || sym == i32::from(RUNB) {
                self.run_step()
            } else {
                match self.run_end() {
                    Ok(()) => self.mtf_loop_top(),
                    Err(code) => Err(code),
                }
            }
        } else {
            self.mtf_loop_top()
        };
        match step {
            Ok(Mtf::Next) => Ok(None),
            Ok(Mtf::Eob) => self.block_end(),
            Err(code) => Ok(Some(code)),
        }
    }

    /// `nextSym == EOB`: the rest of the block, as [`Self::after_mtf_val`]
    /// returns it.
    fn block_end(&mut self) -> Result<Option<i32>, i32> {
        match self.finish_block() {
            Ok(true) => Ok(Some(BZ_OK)),
            // C's BZ_GET_* `return True` inside BZ2_decompress returns
            // True (1) without the save.
            Ok(false) => Err(1),
            Err(code) => Ok(Some(code)),
        }
    }

    /// The MTF loop from `BZ_X_MTF_1`, `_3` or `_5` (`zn` set) for as
    /// long as the input holds every bit the next symbol can need (20, so
    /// 3 bytes): the steps of the state machine (`decode_states`,
    /// `mtf_val_finish`, `after_mtf_val`) with their variables in locals,
    /// stored back on every exit. Returns as [`Self::after_mtf_val`];
    /// `Ok(None)` (input low) leaves the state machine at the next
    /// symbol's `BZ_X_MTF_*`.
    #[inline(never)]
    #[allow(clippy::too_many_lines)]
    fn mtf_fast(&mut self, io: &mut Io) -> Result<Option<i32>, i32> {
        let input = io.input;
        let start_in = io.next_in;
        let mut next_in = start_in;
        let mut bs_buff = self.bs_buff;
        let mut bs_live = self.bs_live;
        let mut state = self.state;
        let mut zn = self.zn;
        let mut zvec = self.zvec;
        let mut zj = self.zj;
        let mut group_no = self.group_no;
        let mut group_pos = self.group_pos;
        let mut g_sel = self.g_sel;
        let mut g_minlen = self.g_minlen;
        let mut next_sym = self.next_sym;
        let mut nblock = self.nblock;
        let mut es = self.es;
        let mut n = self.n;
        let nblock_max = self.nblock_max;
        let n_selectors = self.n_selectors;
        let eob = self.eob;
        let small = self.small_decompress;

        macro_rules! save {
            () => {
                self.total_in += (next_in - start_in) as u64;
                io.next_in = next_in;
                self.bs_buff = bs_buff;
                self.bs_live = bs_live;
                self.state = state;
                self.zn = zn;
                self.zvec = zvec;
                self.zj = zj;
                self.group_no = group_no;
                self.group_pos = group_pos;
                self.g_sel = g_sel;
                self.g_minlen = g_minlen;
                self.next_sym = next_sym;
                self.nblock = nblock;
                self.es = es;
                self.n = n;
            };
        }
        // RETURN(code): save_state_and_return.
        macro_rules! ret {
            ($code:expr) => {{
                save!();
                return Ok(Some($code));
            }};
        }
        // GET_BITS, which cannot run out here.
        macro_rules! bits {
            ($k:expr) => {{
                while bs_live < $k {
                    bs_buff = (bs_buff << 8) | u32::from(input[next_in]);
                    bs_live += 8;
                    next_in += 1;
                }
                let v = (bs_buff >> (bs_live - $k)) & ((1u32 << $k) - 1);
                bs_live -= $k;
                v
            }};
        }
        // The start of GET_MTF_VAL ([`Self::mtf_val_start`]).
        macro_rules! val_start {
            () => {
                if group_pos == 0 {
                    group_no += 1;
                    if group_no >= n_selectors {
                        ret!(BZ_DATA_ERROR);
                    }
                    group_pos = G_SIZE as i32;
                    g_sel = usize::from(self.selector[group_no as usize]);
                    g_minlen = self.min_lens[g_sel];
                }
                group_pos -= 1;
                zn = g_minlen;
            };
        }
        // One pass of the RUNA/RUNB loop ([`Self::run_step`]).
        macro_rules! run_step {
            () => {
                if n >= 2 * 1024 * 1024 {
                    ret!(BZ_DATA_ERROR);
                }
                if next_sym == i32::from(RUNA) {
                    es += n;
                } else {
                    es += 2 * n;
                }
                n *= 2;
                val_start!();
                state = X_MTF_3;
            };
        }
        macro_rules! put {
            ($b:expr) => {
                if small {
                    self.ll16[nblock as usize] = u16::from($b);
                } else {
                    self.tt[nblock as usize] = u32::from($b);
                }
                nblock += 1;
            };
        }

        loop {
            if input.len() - next_in < 3 {
                save!();
                return Ok(None);
            }
            // GET_MTF_VAL from its GET_BITS(label1, zvec, zn).
            let label2 = state + 1;
            zvec = bits!(zn) as i32;
            let limit = &self.limit[g_sel];
            loop {
                if zn > 20 {
                    // the longest code
                    ret!(BZ_DATA_ERROR);
                }
                if zvec <= limit[zn as usize] {
                    break;
                }
                zn += 1;
                state = label2;
                zj = bits!(1) as i32;
                zvec = (zvec << 1) | zj;
            }
            let idx = zvec - self.base[g_sel][zn as usize];
            if !(0..MAX_ALPHA_SIZE as i32).contains(&idx) {
                ret!(BZ_DATA_ERROR);
            }
            next_sym = self.perm[g_sel][idx as usize];
            let is_run = next_sym == i32::from(RUNA) || next_sym == i32::from(RUNB);

            if label2 == X_MTF_4 {
                // `while (nextSym == BZ_RUNA || nextSym == BZ_RUNB)`.
                if is_run {
                    run_step!();
                    continue;
                }
                // The end of the run ([`Self::run_end`]).
                es += 1;
                let uc = self.seq_to_unseq[usize::from(self.mtfa[self.mtfbase[0] as usize])];
                self.unzftab[usize::from(uc)] += es;
                while es > 0 {
                    if nblock >= nblock_max {
                        ret!(BZ_DATA_ERROR);
                    }
                    put!(uc);
                    es -= 1;
                }
            }

            // The top of the loop ([`Self::mtf_loop_top`]).
            if next_sym == eob {
                save!();
                return self.block_end();
            }
            if is_run {
                es = -1;
                n = 1;
                run_step!();
                continue;
            }
            if nblock >= nblock_max {
                ret!(BZ_DATA_ERROR);
            }
            let nn = (next_sym - 1) as u32 as usize;
            if nn >= 256 {
                ret!(BZ_DATA_ERROR);
            }
            let uc = self.mtf_decode(nn);
            let b = self.seq_to_unseq[usize::from(uc)];
            self.unzftab[usize::from(b)] += 1;
            put!(b);
            val_start!();
            state = X_MTF_5;
        }
    }

    // ---- bzlib.c: the output stage ----

    /// Writes one output byte and adds it to the block CRC.
    #[inline]
    fn out_byte(&mut self, io: &mut Io, ch: u8) {
        io.output[io.next_out] = ch;
        io.next_out += 1;
        self.calculated_block_crc = update_crc(self.calculated_block_crc, ch);
        self.total_out += 1;
    }

    /// `unRLE_obuf_to_output_FAST()`: `true` when the data is corrupt.
    #[inline(never)]
    #[allow(clippy::too_many_lines)]
    fn unrle_fast(&mut self, io: &mut Io) -> bool {
        if self.block_randomised {
            return self.unrle_randomised(io, Self::get_fast);
        }

        // Restore.
        let mut c_crc = self.calculated_block_crc;
        let mut c_ch = self.state_out_ch;
        let mut c_len = self.state_out_len;
        let c_used = self.nblock_used;
        let mut c_k0 = self.k0;
        let c_t_pos = self.t_pos;
        let out_init = io.next_out;
        let out_len = io.output.len();
        let mut dst = io.output[out_init..].iter_mut();
        // tt is the block size long, so `get` fails exactly when C's
        // `c_tPos >= 100000 * blockSize100k` does.
        let tt = &self.tt[..];
        debug_assert_eq!(tt.len(), self.t_limit() as usize);

        // `s_save_nblockPP - c_nblock_used`: each BZ_GET_FAST_C takes one.
        let pp = self.save_nblock + 1;
        let mut left = pp - c_used;
        let mut t_pos = c_t_pos as usize;

        // BZ_GET_FAST_C; `return true` without the save, as C.
        macro_rules! get_fast_c {
            () => {{
                let Some(&v) = tt.get(t_pos) else {
                    return true;
                };
                t_pos = (v >> 8) as usize;
                left -= 1;
                (v & 0xff) as u8
            }};
        }
        // The output of one byte of the run, or `return_notr` (with
        // `c_len` 1 for `put!('outer, 1)`) when the output is full.
        macro_rules! put {
            ($out:lifetime) => {
                let Some(b) = dst.next() else {
                    break $out;
                };
                *b = c_ch;
                c_crc = update_crc(c_crc, c_ch);
            };
            ($out:lifetime, 1) => {
                let Some(b) = dst.next() else {
                    c_len = 1;
                    break $out;
                };
                *b = c_ch;
                c_crc = update_crc(c_crc, c_ch);
            };
        }

        'outer: loop {
            // Try to finish the existing run.
            if c_len > 0 {
                while c_len > 1 {
                    put!('outer);
                    c_len -= 1;
                }
                // s_state_out_len_eq_one:
                put!('outer, 1);
            }
            // New runs. C's single-byte runs go back to
            // `s_state_out_len_eq_one` and so on to here, not to the top.
            //
            // Only caused by a corrupt data stream? (In the loop `left`
            // cannot go negative: each take there follows a test for 0.)
            if left < 0 {
                return true;
            }
            loop {
                // Can a new run be started?
                if left == 0 {
                    c_len = 0;
                    break 'outer;
                }
                c_ch = c_k0;
                let k1 = get_fast_c!();
                if k1 != c_k0 || left == 0 {
                    if k1 != c_k0 {
                        c_k0 = k1;
                    }
                    // s_state_out_len_eq_one, with c_len 0 or 1.
                    put!('outer, 1);
                    continue;
                }

                c_len = 2;
                let k1 = get_fast_c!();
                if left == 0 {
                    continue 'outer;
                }
                if k1 != c_k0 {
                    c_k0 = k1;
                    continue 'outer;
                }

                c_len = 3;
                let k1 = get_fast_c!();
                if left == 0 {
                    continue 'outer;
                }
                if k1 != c_k0 {
                    c_k0 = k1;
                    continue 'outer;
                }

                let k1 = get_fast_c!();
                c_len = i32::from(k1) + 4;
                c_k0 = get_fast_c!();
                continue 'outer;
            }
        }

        // return_notr:
        let out = out_len - dst.len();
        self.total_out += (out - out_init) as u64;

        // Save.
        self.calculated_block_crc = c_crc;
        self.state_out_ch = c_ch;
        self.state_out_len = c_len;
        self.nblock_used = pp - left;
        self.k0 = c_k0;
        self.t_pos = t_pos as u32;
        io.next_out = out;
        false
    }

    /// `unRLE_obuf_to_output_SMALL()`: `true` when the data is corrupt.
    fn unrle_small(&mut self, io: &mut Io) -> bool {
        if self.block_randomised {
            self.unrle_randomised(io, Self::get_small)
        } else {
            self.unrle_plain_small(io)
        }
    }

    /// The randomised loops of both output functions (identical in C but
    /// for the `BZ_GET_*` macro).
    fn unrle_randomised(&mut self, io: &mut Io, get: fn(&mut Self) -> Option<u8>) -> bool {
        let pp = self.save_nblock + 1;
        macro_rules! next {
            () => {{
                let Some(k) = get(self) else {
                    return true;
                };
                let k = k ^ self.rand_mask();
                self.nblock_used += 1;
                k
            }};
        }
        loop {
            // Try to finish the existing run.
            loop {
                if io.avail_out() == 0 {
                    return false;
                }
                if self.state_out_len == 0 {
                    break;
                }
                self.out_byte(io, self.state_out_ch);
                self.state_out_len -= 1;
            }

            // Can a new run be started?
            if self.nblock_used == pp {
                return false;
            }

            // Only caused by a corrupt data stream?
            if self.nblock_used > pp {
                return true;
            }

            self.state_out_len = 1;
            self.state_out_ch = self.k0;
            let k1 = next!();
            if self.nblock_used == pp {
                continue;
            }
            if k1 != self.k0 {
                self.k0 = k1;
                continue;
            }

            self.state_out_len = 2;
            let k1 = next!();
            if self.nblock_used == pp {
                continue;
            }
            if k1 != self.k0 {
                self.k0 = k1;
                continue;
            }

            self.state_out_len = 3;
            let k1 = next!();
            if self.nblock_used == pp {
                continue;
            }
            if k1 != self.k0 {
                self.k0 = k1;
                continue;
            }

            let k1 = next!();
            self.state_out_len = i32::from(k1) + 4;
            self.k0 = next!();
        }
    }

    /// The non-randomised loop of `unRLE_obuf_to_output_SMALL()`.
    fn unrle_plain_small(&mut self, io: &mut Io) -> bool {
        let pp = self.save_nblock + 1;
        macro_rules! next {
            () => {{
                let Some(k) = self.get_small() else {
                    return true;
                };
                self.nblock_used += 1;
                k
            }};
        }
        loop {
            // Try to finish the existing run.
            loop {
                if io.avail_out() == 0 {
                    return false;
                }
                if self.state_out_len == 0 {
                    break;
                }
                self.out_byte(io, self.state_out_ch);
                self.state_out_len -= 1;
            }

            // Can a new run be started?
            if self.nblock_used == pp {
                return false;
            }

            // Only caused by a corrupt data stream?
            if self.nblock_used > pp {
                return true;
            }

            self.state_out_len = 1;
            self.state_out_ch = self.k0;
            let k1 = next!();
            if self.nblock_used == pp {
                continue;
            }
            if k1 != self.k0 {
                self.k0 = k1;
                continue;
            }

            self.state_out_len = 2;
            let k1 = next!();
            if self.nblock_used == pp {
                continue;
            }
            if k1 != self.k0 {
                self.k0 = k1;
                continue;
            }

            self.state_out_len = 3;
            let k1 = next!();
            if self.nblock_used == pp {
                continue;
            }
            if k1 != self.k0 {
                self.k0 = k1;
                continue;
            }

            let k1 = next!();
            self.state_out_len = i32::from(k1) + 4;
            self.k0 = next!();
        }
    }

    /// `BZ2_bzDecompress()`.
    pub(super) fn decompress(&mut self, io: &mut Io) -> i32 {
        loop {
            if self.state == X_IDLE {
                return BZ_SEQUENCE_ERROR;
            }
            if self.state == X_OUTPUT {
                let corrupt = if self.small_decompress {
                    self.unrle_small(io)
                } else {
                    self.unrle_fast(io)
                };
                if corrupt {
                    return BZ_DATA_ERROR;
                }
                if self.nblock_used == self.save_nblock + 1 && self.state_out_len == 0 {
                    self.calculated_block_crc = !self.calculated_block_crc;
                    if self.calculated_block_crc != self.stored_block_crc {
                        return BZ_DATA_ERROR;
                    }
                    self.calculated_combined_crc = self.calculated_combined_crc.rotate_left(1);
                    self.calculated_combined_crc ^= self.calculated_block_crc;
                    self.state = X_BLKHDR_1;
                } else {
                    return BZ_OK;
                }
            }
            if self.state >= X_MAGIC_1 {
                let r = self.decode(io);
                if r == BZ_STREAM_END {
                    if self.calculated_combined_crc != self.stored_combined_crc {
                        return BZ_DATA_ERROR;
                    }
                    return r;
                }
                if self.state != X_OUTPUT {
                    return r;
                }
            }
        }
    }
}
