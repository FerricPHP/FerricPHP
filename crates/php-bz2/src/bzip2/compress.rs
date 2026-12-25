// Derived from bzip2 1.0.8 compress.c, the compression half of bzlib.c, and
// bzlib_private.h.
//   Copyright (C) 1996-2019 Julian Seward <jseward@acm.org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: bzip2-1.0.6
//! Compression: the run-length front end and `BZ2_bzCompress()` (bzlib.c),
//! and the back end (compress.c) that turns a sorted block into MTF
//! values, Huffman tables and the bit stream.
//!
//! The state and its three arrays are allocated as C allocates them
//! (`EState`, then `arr1`, `arr2` and `ftab`, each C's size), so a
//! `bzip2.compress` filter's `memory_get_usage()` is C's. As in C, the
//! output bits go into `arr2` just after the block; the MTF values reuse
//! the sorted-order array `arr1`, one per entry here (C stores them as
//! `UInt16`s over it).

#![allow(
    clippy::needless_range_loop,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use super::blocksort::{block_sort, N_OVERSHOOT};
use super::huffman::{assign_codes, make_code_lengths};
use super::tables::update_crc;
use super::{
    assert_h, Io, BZ_FINISH, BZ_FINISH_OK, BZ_FLUSH, BZ_FLUSH_OK, BZ_OK, BZ_PARAM_ERROR, BZ_RUN,
    BZ_RUN_OK, BZ_SEQUENCE_ERROR, BZ_STREAM_END, G_SIZE, MAX_ALPHA_SIZE, MAX_SELECTORS, N_GROUPS,
    N_ITERS, RUNA, RUNB,
};

/// `BZ_M_IDLE`.
const M_IDLE: i32 = 1;
/// `BZ_M_RUNNING`.
const M_RUNNING: i32 = 2;
/// `BZ_M_FLUSHING`.
const M_FLUSHING: i32 = 3;
/// `BZ_M_FINISHING`.
const M_FINISHING: i32 = 4;

/// `BZ_S_OUTPUT`.
const S_OUTPUT: i32 = 1;
/// `BZ_S_INPUT`.
const S_INPUT: i32 = 2;

/// `BZ_LESSER_ICOST`.
const LESSER_ICOST: u8 = 0;
/// `BZ_GREATER_ICOST`.
const GREATER_ICOST: u8 = 15;

/// `EState`: everything on the compression side, with the `bz_stream`
/// counters.
pub(super) struct EState {
    /// The mode (`BZ_M_*`) and whether inputting or outputting
    /// (`BZ_S_*`).
    mode: i32,
    state: i32,
    /// `avail_in` when a flush or finish was requested.
    avail_in_expect: u32,

    /// `arr1` as `ptr`: the sorted order; later the MTF values (`mtfv`).
    /// `arr1`, `arr2` and `ftab` are the only buffers, freed in this
    /// order (`BZ2_bzCompressEnd()`'s) when the state is dropped.
    pub(super) ptr: Vec<u32>,
    /// `arr2`, `(n + BZ_N_OVERSHOOT) * sizeof(UInt32)` bytes: the block
    /// (`block`, with `N_OVERSHOOT` bytes after it), then the main sort's
    /// quadrant cache, or the fallback sort's equivalence classes over
    /// both; after the sort, the output bytes (`zbits`, `num_z` long)
    /// from offset `nblock`.
    pub(super) arr2: Vec<u8>,
    pub(super) ftab: Vec<u32>,
    pub(super) orig_ptr: i32,
    /// `numZ`: the output bytes of the current block.
    num_z: usize,

    /// When to use the fallback sorting algorithm.
    pub(super) work_factor: i32,

    /// The run-length encoding of the input.
    state_in_ch: u32,
    state_in_len: i32,

    /// Input and output limits and current positions.
    pub(super) nblock: i32,
    nblock_max: i32,
    state_out_pos: usize,

    /// The map of bytes used in the block.
    n_in_use: i32,
    in_use: [bool; 256],
    unseq_to_seq: [u8; 256],

    /// The bit stream buffer.
    bs_buff: u32,
    bs_live: i32,

    /// The block and combined CRCs.
    block_crc: u32,
    combined_crc: u32,

    block_no: i32,
    block_size_100k: i32,

    /// Coding the MTF values.
    n_mtf: i32,
    mtf_freq: [i32; MAX_ALPHA_SIZE],
    selector: [u8; MAX_SELECTORS],
    selector_mtf: [u8; MAX_SELECTORS],
    len: [[u8; MAX_ALPHA_SIZE]; N_GROUPS],
    code: [[i32; MAX_ALPHA_SIZE]; N_GROUPS],
    rfreq: [[i32; MAX_ALPHA_SIZE]; N_GROUPS],
    /// Second dimension: only 3 are needed; 4 makes indexing faster.
    len_pack: [[u32; 4]; MAX_ALPHA_SIZE],

    /// `total_in_lo32`/`hi32` and `total_out_lo32`/`hi32`.
    pub(super) total_in: u64,
    pub(super) total_out: u64,
}

impl EState {
    /// The allocation and set-up half of `BZ2_bzCompressInit()` (the
    /// parameters are checked by the caller). `work_factor` 0 means 30.
    ///
    /// The allocations are C's, in C's order: the state (C's
    /// `sizeof(EState)`, the same page count as this struct; see the
    /// tests), then `arr1`, `arr2` and `ftab`.
    // The selector arrays are C's inline `EState` fields, so the struct is
    // built on the stack before it is boxed.
    #[allow(clippy::large_stack_arrays)]
    pub(super) fn new(block_size_100k: i32, work_factor: i32) -> Box<Self> {
        let n = 100_000 * block_size_100k as usize;
        let mut s = Box::new(EState {
            mode: M_RUNNING,
            state: S_INPUT,
            avail_in_expect: 0,
            ptr: Vec::new(),
            arr2: Vec::new(),
            ftab: Vec::new(),
            orig_ptr: 0,
            num_z: 0,
            work_factor: if work_factor == 0 { 30 } else { work_factor },
            state_in_ch: 0,
            state_in_len: 0,
            nblock: 0,
            nblock_max: 100_000 * block_size_100k - 19,
            state_out_pos: 0,
            n_in_use: 0,
            in_use: [false; 256],
            unseq_to_seq: [0; 256],
            bs_buff: 0,
            bs_live: 0,
            block_crc: 0,
            combined_crc: 0,
            block_no: 0,
            block_size_100k,
            n_mtf: 0,
            mtf_freq: [0; MAX_ALPHA_SIZE],
            selector: [0; MAX_SELECTORS],
            selector_mtf: [0; MAX_SELECTORS],
            len: [[0; MAX_ALPHA_SIZE]; N_GROUPS],
            code: [[0; MAX_ALPHA_SIZE]; N_GROUPS],
            rfreq: [[0; MAX_ALPHA_SIZE]; N_GROUPS],
            len_pack: [[0; 4]; MAX_ALPHA_SIZE],
            total_in: 0,
            total_out: 0,
        });
        s.ptr = vec![0; n];
        s.arr2 = vec![0; (n + N_OVERSHOOT) * std::mem::size_of::<u32>()];
        s.ftab = vec![0; 65537];
        s.init_rl();
        s.prepare_new_block();
        s
    }

    // ---- bzlib.c: the run-length front end ----

    /// `prepare_new_block()`.
    fn prepare_new_block(&mut self) {
        self.nblock = 0;
        self.num_z = 0;
        self.state_out_pos = 0;
        self.block_crc = 0xffff_ffff;
        self.in_use = [false; 256];
        self.block_no += 1;
    }

    /// `init_RL()`.
    fn init_rl(&mut self) {
        self.state_in_ch = 256;
        self.state_in_len = 0;
    }

    /// `isempty_RL()`.
    fn isempty_rl(&self) -> bool {
        !(self.state_in_ch < 256 && self.state_in_len > 0)
    }

    /// Appends one byte to the block.
    #[inline]
    fn put_block(&mut self, b: u8) {
        self.arr2[self.nblock as usize] = b;
        self.nblock += 1;
    }

    /// `add_pair_to_block()`.
    fn add_pair_to_block(&mut self) {
        let ch = self.state_in_ch as u8;
        for _ in 0..self.state_in_len {
            self.block_crc = update_crc(self.block_crc, ch);
        }
        self.in_use[self.state_in_ch as usize] = true;
        match self.state_in_len {
            1 => self.put_block(ch),
            2 => {
                self.put_block(ch);
                self.put_block(ch);
            }
            3 => {
                self.put_block(ch);
                self.put_block(ch);
                self.put_block(ch);
            }
            _ => {
                self.in_use[(self.state_in_len - 4) as usize] = true;
                self.put_block(ch);
                self.put_block(ch);
                self.put_block(ch);
                self.put_block(ch);
                self.put_block((self.state_in_len - 4) as u8);
            }
        }
    }

    /// `flush_RL()`.
    fn flush_rl(&mut self) {
        if self.state_in_ch < 256 {
            self.add_pair_to_block();
        }
        self.init_rl();
    }

    /// `ADD_CHAR_TO_BLOCK`.
    #[inline]
    fn add_char_to_block(&mut self, zchh: u32) {
        if zchh != self.state_in_ch && self.state_in_len == 1 {
            // Fast track the common case.
            let ch = self.state_in_ch as u8;
            self.block_crc = update_crc(self.block_crc, ch);
            self.in_use[self.state_in_ch as usize] = true;
            self.put_block(ch);
            self.state_in_ch = zchh;
        } else if zchh != self.state_in_ch || self.state_in_len == 255 {
            // General, uncommon cases.
            if self.state_in_ch < 256 {
                self.add_pair_to_block();
            }
            self.state_in_ch = zchh;
            self.state_in_len = 1;
        } else {
            self.state_in_len += 1;
        }
    }

    /// `copy_input_until_stop()`.
    fn copy_input_until_stop(&mut self, io: &mut Io) -> bool {
        let mut progress_in = false;

        if self.mode == M_RUNNING {
            // Fast track the common case.
            while self.nblock < self.nblock_max && io.avail_in() != 0 {
                progress_in = true;
                let b = io.input[io.next_in];
                self.add_char_to_block(u32::from(b));
                io.next_in += 1;
                self.total_in += 1;
            }
        } else {
            // General, uncommon case.
            while self.nblock < self.nblock_max && io.avail_in() != 0 && self.avail_in_expect != 0 {
                progress_in = true;
                let b = io.input[io.next_in];
                self.add_char_to_block(u32::from(b));
                io.next_in += 1;
                self.total_in += 1;
                self.avail_in_expect -= 1;
            }
        }
        progress_in
    }

    /// `copy_output_until_stop()`.
    fn copy_output_until_stop(&mut self, io: &mut Io) -> bool {
        let n = (io.avail_out() as usize).min(self.num_z.saturating_sub(self.state_out_pos));
        if n == 0 {
            return false;
        }
        // `zbits`: the output bytes start just after the block.
        let from = self.nblock as usize + self.state_out_pos;
        io.output[io.next_out..io.next_out + n].copy_from_slice(&self.arr2[from..from + n]);
        self.state_out_pos += n;
        io.next_out += n;
        self.total_out += n as u64;
        true
    }

    /// `handle_compress()`.
    fn handle_compress(&mut self, io: &mut Io) -> bool {
        let mut progress_in = false;
        let mut progress_out = false;

        loop {
            if self.state == S_OUTPUT {
                progress_out |= self.copy_output_until_stop(io);
                if self.state_out_pos < self.num_z {
                    break;
                }
                if self.mode == M_FINISHING && self.avail_in_expect == 0 && self.isempty_rl() {
                    break;
                }
                self.prepare_new_block();
                self.state = S_INPUT;
                if self.mode == M_FLUSHING && self.avail_in_expect == 0 && self.isempty_rl() {
                    break;
                }
            }

            if self.state == S_INPUT {
                progress_in |= self.copy_input_until_stop(io);
                if self.mode != M_RUNNING && self.avail_in_expect == 0 {
                    self.flush_rl();
                    self.compress_block(self.mode == M_FINISHING);
                    self.state = S_OUTPUT;
                } else if self.nblock >= self.nblock_max {
                    self.compress_block(false);
                    self.state = S_OUTPUT;
                } else if io.avail_in() == 0 {
                    break;
                }
            }
        }

        progress_in || progress_out
    }

    /// `BZ2_bzCompress()`.
    pub(super) fn compress(&mut self, io: &mut Io, action: i32) -> i32 {
        loop {
            match self.mode {
                M_IDLE => return BZ_SEQUENCE_ERROR,
                M_RUNNING => match action {
                    BZ_RUN => {
                        let progress = self.handle_compress(io);
                        return if progress { BZ_RUN_OK } else { BZ_PARAM_ERROR };
                    }
                    BZ_FLUSH => {
                        self.avail_in_expect = io.avail_in();
                        self.mode = M_FLUSHING;
                    }
                    BZ_FINISH => {
                        self.avail_in_expect = io.avail_in();
                        self.mode = M_FINISHING;
                    }
                    _ => return BZ_PARAM_ERROR,
                },
                M_FLUSHING => {
                    if action != BZ_FLUSH || self.avail_in_expect != io.avail_in() {
                        return BZ_SEQUENCE_ERROR;
                    }
                    self.handle_compress(io);
                    if self.avail_in_expect > 0
                        || !self.isempty_rl()
                        || self.state_out_pos < self.num_z
                    {
                        return BZ_FLUSH_OK;
                    }
                    self.mode = M_RUNNING;
                    return BZ_RUN_OK;
                }
                M_FINISHING => {
                    if action != BZ_FINISH || self.avail_in_expect != io.avail_in() {
                        return BZ_SEQUENCE_ERROR;
                    }
                    if !self.handle_compress(io) {
                        return BZ_SEQUENCE_ERROR;
                    }
                    if self.avail_in_expect > 0
                        || !self.isempty_rl()
                        || self.state_out_pos < self.num_z
                    {
                        return BZ_FINISH_OK;
                    }
                    self.mode = M_IDLE;
                    return BZ_STREAM_END;
                }
                // Not reached.
                _ => return BZ_OK,
            }
        }
    }

    // ---- compress.c: bit stream output ----

    /// `BZ2_bsInitWrite()`.
    fn bs_init_write(&mut self) {
        self.bs_live = 0;
        self.bs_buff = 0;
    }

    /// `s->zbits[s->numZ] = byte; s->numZ++`: `zbits` is `arr2` from
    /// `nblock` on.
    #[inline]
    fn put_z(&mut self, byte: u8) {
        self.arr2[self.nblock as usize + self.num_z] = byte;
        self.num_z += 1;
    }

    /// `bsFinishWrite()`.
    fn bs_finish_write(&mut self) {
        while self.bs_live > 0 {
            self.put_z((self.bs_buff >> 24) as u8);
            self.bs_buff <<= 8;
            self.bs_live -= 8;
        }
    }

    /// `bsW()`: writes the low `n` bits of `v`.
    #[inline]
    fn bs_w(&mut self, n: i32, v: u32) {
        // bsNEEDW
        while self.bs_live >= 8 {
            self.put_z((self.bs_buff >> 24) as u8);
            self.bs_buff <<= 8;
            self.bs_live -= 8;
        }
        self.bs_buff |= v << (32 - self.bs_live - n);
        self.bs_live += n;
    }

    /// `bsPutUInt32()`.
    fn bs_put_u32(&mut self, u: u32) {
        self.bs_w(8, (u >> 24) & 0xff);
        self.bs_w(8, (u >> 16) & 0xff);
        self.bs_w(8, (u >> 8) & 0xff);
        self.bs_w(8, u & 0xff);
    }

    /// `bsPutUChar()`.
    fn bs_put_u8(&mut self, c: u8) {
        self.bs_w(8, u32::from(c));
    }

    // ---- compress.c: the back end proper ----

    /// `makeMaps_e()`.
    fn make_maps_e(&mut self) {
        self.n_in_use = 0;
        for i in 0..256 {
            if self.in_use[i] {
                self.unseq_to_seq[i] = self.n_in_use as u8;
                self.n_in_use += 1;
            }
        }
    }

    /// Writes the pending zero run as RUNA/RUNB symbols.
    fn put_zero_run(&mut self, wr: &mut usize, mut z_pend: i32) {
        z_pend -= 1;
        loop {
            let sym = if z_pend & 1 != 0 { RUNB } else { RUNA };
            self.ptr[*wr] = u32::from(sym);
            *wr += 1;
            self.mtf_freq[usize::from(sym)] += 1;
            if z_pend < 2 {
                break;
            }
            z_pend = (z_pend - 2) / 2;
        }
    }

    /// `generateMTFValues()`: after sorting, `ptr[0..nblock]` holds the
    /// sorted order and `arr2[0..nblock]` the block; the MTF values are
    /// written over `ptr`, never past the entry being read.
    // Out of line, as the sorts are (see `fallback_sort`).
    #[inline(never)]
    fn generate_mtf_values(&mut self) {
        let mut yy = [0u8; 256];

        self.make_maps_e();
        let eob = self.n_in_use + 1;

        self.mtf_freq[..=eob as usize].fill(0);

        let mut wr = 0usize;
        let mut z_pend = 0;
        for (i, y) in yy.iter_mut().enumerate().take(self.n_in_use as usize) {
            *y = i as u8;
        }

        let nblock = self.nblock;
        for i in 0..nblock as usize {
            let mut j = self.ptr[i] as i32 - 1;
            if j < 0 {
                j += nblock;
            }
            let ll_i = self.unseq_to_seq[usize::from(self.arr2[j as usize])];

            if yy[0] == ll_i {
                z_pend += 1;
            } else {
                if z_pend > 0 {
                    self.put_zero_run(&mut wr, z_pend);
                    z_pend = 0;
                }
                let mut rtmp = yy[1];
                yy[1] = yy[0];
                let mut ryy_j = 1;
                while ll_i != rtmp {
                    ryy_j += 1;
                    std::mem::swap(&mut rtmp, &mut yy[ryy_j]);
                }
                yy[0] = rtmp;
                self.ptr[wr] = ryy_j as u32 + 1;
                wr += 1;
                self.mtf_freq[ryy_j + 1] += 1;
            }
        }

        if z_pend > 0 {
            self.put_zero_run(&mut wr, z_pend);
        }

        self.ptr[wr] = eob as u32;
        wr += 1;
        self.mtf_freq[eob as usize] += 1;

        self.n_mtf = wr as i32;
    }

    /// `sendMTFValues()`.
    #[allow(clippy::too_many_lines)]
    fn send_mtf_values(&mut self) {
        let mut cost = [0u16; N_GROUPS];
        let mut fave = [0i32; N_GROUPS];

        let alpha_size = (self.n_in_use + 2) as usize;
        for t in 0..N_GROUPS {
            self.len[t][..alpha_size].fill(GREATER_ICOST);
        }

        // Decide how many coding tables to use.
        assert_h(self.n_mtf > 0, 3001);
        let n_groups: usize = if self.n_mtf < 200 {
            2
        } else if self.n_mtf < 600 {
            3
        } else if self.n_mtf < 1200 {
            4
        } else if self.n_mtf < 2400 {
            5
        } else {
            6
        };
        let n_mtf = self.n_mtf as usize;

        // Generate an initial set of coding tables.
        {
            let mut n_part = n_groups;
            let mut rem_f = self.n_mtf;
            let mut gs: i32 = 0;
            while n_part > 0 {
                let t_freq = rem_f / n_part as i32;
                let mut ge = gs - 1;
                let mut a_freq = 0;
                while a_freq < t_freq && ge < alpha_size as i32 - 1 {
                    ge += 1;
                    a_freq += self.mtf_freq[ge as usize];
                }

                if ge > gs && n_part != n_groups && n_part != 1 && (n_groups - n_part) % 2 == 1 {
                    a_freq -= self.mtf_freq[ge as usize];
                    ge -= 1;
                }

                for v in 0..alpha_size as i32 {
                    self.len[n_part - 1][v as usize] = if v >= gs && v <= ge {
                        LESSER_ICOST
                    } else {
                        GREATER_ICOST
                    };
                }

                n_part -= 1;
                gs = ge + 1;
                rem_f -= a_freq;
            }
        }

        // Iterate up to BZ_N_ITERS times to improve the tables.
        let mut n_selectors = 0usize;
        for _iter in 0..N_ITERS {
            fave[..n_groups].fill(0);

            for t in 0..n_groups {
                self.rfreq[t][..alpha_size].fill(0);
            }

            // An auxiliary length table fast-tracks the common case
            // (n_groups == 6).
            if n_groups == 6 {
                for v in 0..alpha_size {
                    self.len_pack[v][0] =
                        (u32::from(self.len[1][v]) << 16) | u32::from(self.len[0][v]);
                    self.len_pack[v][1] =
                        (u32::from(self.len[3][v]) << 16) | u32::from(self.len[2][v]);
                    self.len_pack[v][2] =
                        (u32::from(self.len[5][v]) << 16) | u32::from(self.len[4][v]);
                }
            }

            n_selectors = 0;
            let mut gs = 0usize;
            loop {
                // Set the group start and end marks.
                if gs >= n_mtf {
                    break;
                }
                let ge = (gs + G_SIZE - 1).min(n_mtf - 1);

                // The cost of this group as coded by each of the tables.
                cost[..n_groups].fill(0);

                if n_groups == 6 && ge - gs + 1 == 50 {
                    // Fast track the common case.
                    let (mut cost01, mut cost23, mut cost45) = (0u32, 0u32, 0u32);
                    for &icv in &self.ptr[gs..gs + 50] {
                        let lp = &self.len_pack[icv as usize];
                        cost01 = cost01.wrapping_add(lp[0]);
                        cost23 = cost23.wrapping_add(lp[1]);
                        cost45 = cost45.wrapping_add(lp[2]);
                    }
                    cost[0] = (cost01 & 0xffff) as u16;
                    cost[1] = (cost01 >> 16) as u16;
                    cost[2] = (cost23 & 0xffff) as u16;
                    cost[3] = (cost23 >> 16) as u16;
                    cost[4] = (cost45 & 0xffff) as u16;
                    cost[5] = (cost45 >> 16) as u16;
                } else {
                    // Slow version which handles all situations.
                    for &icv in &self.ptr[gs..=ge] {
                        for t in 0..n_groups {
                            cost[t] = cost[t].wrapping_add(u16::from(self.len[t][icv as usize]));
                        }
                    }
                }

                // The best table for this group, recorded in the selector
                // table.
                let mut bc: i32 = 999_999_999;
                let mut bt: i32 = -1;
                for (t, &c) in cost.iter().enumerate().take(n_groups) {
                    if i32::from(c) < bc {
                        bc = i32::from(c);
                        bt = t as i32;
                    }
                }
                fave[bt as usize] += 1;
                self.selector[n_selectors] = bt as u8;
                n_selectors += 1;

                // Increment the symbol frequencies for the selected table.
                let rf = &mut self.rfreq[bt as usize];
                for &icv in &self.ptr[gs..=ge] {
                    rf[icv as usize] += 1;
                }

                gs = ge + 1;
            }

            // Recompute the tables from the accumulated frequencies
            // (maxLen 17 since 1.0.3; see huffman.c).
            for t in 0..n_groups {
                make_code_lengths(&mut self.len[t], &self.rfreq[t], alpha_size, 17);
            }
        }

        assert_h(n_groups < 8, 3002);
        // C also checks nSelectors < 32768, which BZ_MAX_SELECTORS implies.
        assert_h(n_selectors <= MAX_SELECTORS, 3003);

        // Compute MTF values for the selectors.
        {
            let mut pos = [0u8; N_GROUPS];
            for (i, p) in pos.iter_mut().enumerate().take(n_groups) {
                *p = i as u8;
            }
            for i in 0..n_selectors {
                let ll_i = self.selector[i];
                let mut j = 0;
                let mut tmp = pos[j];
                while ll_i != tmp {
                    j += 1;
                    std::mem::swap(&mut tmp, &mut pos[j]);
                }
                pos[0] = tmp;
                self.selector_mtf[i] = j as u8;
            }
        }

        // Assign actual codes for the tables.
        for t in 0..n_groups {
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
            assert_h(max_len <= 17, 3004);
            assert_h(min_len >= 1, 3005);
            assign_codes(
                &mut self.code[t],
                &self.len[t],
                min_len,
                max_len,
                alpha_size,
            );
        }

        // Transmit the mapping table.
        {
            let mut in_use16 = [false; 16];
            for (i, u) in in_use16.iter_mut().enumerate() {
                *u = self.in_use[i * 16..i * 16 + 16].iter().any(|&b| b);
            }

            for &u in &in_use16 {
                self.bs_w(1, u32::from(u));
            }

            for (i, &u) in in_use16.iter().enumerate() {
                if u {
                    for j in 0..16 {
                        self.bs_w(1, u32::from(self.in_use[i * 16 + j]));
                    }
                }
            }
        }

        // Now the selectors.
        self.bs_w(3, n_groups as u32);
        self.bs_w(15, n_selectors as u32);
        for i in 0..n_selectors {
            for _ in 0..self.selector_mtf[i] {
                self.bs_w(1, 1);
            }
            self.bs_w(1, 0);
        }

        // Now the coding tables.
        for t in 0..n_groups {
            let mut curr = i32::from(self.len[t][0]);
            self.bs_w(5, curr as u32);
            for i in 0..alpha_size {
                let l = i32::from(self.len[t][i]);
                while curr < l {
                    self.bs_w(2, 2);
                    curr += 1; // 10
                }
                while curr > l {
                    self.bs_w(2, 3);
                    curr -= 1; // 11
                }
                self.bs_w(1, 0);
            }
        }

        // And finally, the block data proper.
        let mut sel_ctr = 0usize;
        let mut gs = 0usize;
        loop {
            if gs >= n_mtf {
                break;
            }
            let ge = (gs + G_SIZE - 1).min(n_mtf - 1);
            let sel = usize::from(self.selector[sel_ctr]);
            assert_h(sel < n_groups, 3006);

            for i in gs..=ge {
                let v = self.ptr[i] as usize;
                let (l, c) = (self.len[sel][v], self.code[sel][v]);
                self.bs_w(i32::from(l), c as u32);
            }

            gs = ge + 1;
            sel_ctr += 1;
        }
        assert_h(sel_ctr == n_selectors, 3007);
    }

    /// `BZ2_compressBlock()`.
    fn compress_block(&mut self, is_last_block: bool) {
        if self.nblock > 0 {
            self.block_crc = !self.block_crc;
            self.combined_crc = self.combined_crc.rotate_left(1);
            self.combined_crc ^= self.block_crc;
            if self.block_no > 1 {
                self.num_z = 0;
            }

            block_sort(self);
        }

        // If this is the first block, create the stream header.
        if self.block_no == 1 {
            self.bs_init_write();
            self.bs_put_u8(b'B');
            self.bs_put_u8(b'Z');
            self.bs_put_u8(b'h');
            self.bs_put_u8(b'0' + self.block_size_100k as u8);
        }

        if self.nblock > 0 {
            for b in [0x31, 0x41, 0x59, 0x26, 0x53, 0x59] {
                self.bs_put_u8(b);
            }

            // Now the block's CRC, so it is in a known place.
            self.bs_put_u32(self.block_crc);

            // One bit for (non-)randomisation: since 0.9.5 the sort makes
            // randomising unnecessary, so it is always "no" (decoders still
            // handle randomised blocks of older versions).
            self.bs_w(1, 0);

            self.bs_w(24, self.orig_ptr as u32);
            self.generate_mtf_values();
            self.send_mtf_values();
        }

        // If this is the last block, add the stream trailer.
        if is_last_block {
            for b in [0x17, 0x72, 0x45, 0x38, 0x50, 0x90] {
                self.bs_put_u8(b);
            }
            self.bs_put_u32(self.combined_crc);
            self.bs_finish_write();
        }
    }
}
