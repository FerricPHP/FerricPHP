// Derived from zlib 1.3 inflate.c, inflate.h and inffast.c.
//   inflate.c: Copyright (C) 1995-2022 Mark Adler
//   inflate.h: Copyright (C) 1995-2019 Mark Adler
//   inffast.c: Copyright (C) 1995-2017 Mark Adler
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Zlib
//! The inflate decompressor (ref: zlib inflate.c, inffast.c): the zlib
//! and gzip wrappers with their checks, stored, fixed and dynamic blocks,
//! the sliding window kept between calls, preset dictionaries, and the
//! fast decoding loop used while enough input and output are available.
//! Error messages, return codes and the bytes consumed and produced at
//! each call are zlib's.
//!
//! PHP never asks for the gzip header (`inflateGetHeader()`), so header
//! fields are checked and skipped, not stored. Allocation cannot fail
//! (Rust aborts instead), so the `MEM` mode is gone, and `inflateSync()`
//! is not called, so `SYNC` is too.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
// The casts follow C's mix of `unsigned`, `int` and `size_t`; every value
// is bounded by zlib's limits (64 KiB windows, 32-bit stream counters).

use std::mem::MaybeUninit;
use std::sync::OnceLock;

use super::checksum::{adler32, crc32};
use super::inftrees::{inflate_table, Code, CodeType, ENOUGH};
use super::{
    assume_init, clamp, write_slice, Io, Step, Z_BLOCK, Z_BUF_ERROR, Z_DATA_ERROR, Z_DEFLATED,
    Z_FINISH, Z_NEED_DICT, Z_OK, Z_STREAM_END, Z_STREAM_ERROR, Z_TREES,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Mode {
    Head,
    Flags,
    Time,
    Os,
    Exlen,
    Extra,
    Name,
    Comment,
    Hcrc,
    DictId,
    Dict,
    Type,
    TypeDo,
    Stored,
    Copy_,
    Copy,
    Table,
    LenLens,
    CodeLens,
    Len_,
    Len,
    LenExt,
    Dist,
    DistExt,
    Match,
    Lit,
    Check,
    Length,
    Done,
    Bad,
}

/// Which table a code pointer points into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tbl {
    Codes(usize),
    LenFix,
    DistFix,
}

struct Fixed {
    len: [Code; 512],
    dist: [Code; 32],
}

/// `fixedtables()`: built once, as with `BUILDFIXED`.
fn fixed() -> &'static Fixed {
    static FIXED: OnceLock<Fixed> = OnceLock::new();
    FIXED.get_or_init(|| {
        let mut lens = [0u16; 320];
        let mut work = [0u16; 288];
        for (sym, l) in lens.iter_mut().enumerate().take(288) {
            *l = match sym {
                144..=255 => 9,
                256..=279 => 7,
                _ => 8,
            };
        }
        let mut len = [Code::default(); 512];
        let mut next = 0;
        let mut bits = 9;
        inflate_table(
            CodeType::Lens,
            &lens,
            288,
            &mut len,
            &mut next,
            &mut bits,
            &mut work,
        );
        let mut dist = [Code::default(); 32];
        lens[..32].fill(5);
        let mut next = 0;
        let mut bits = 5;
        inflate_table(
            CodeType::Dists,
            &lens,
            32,
            &mut dist,
            &mut next,
            &mut bits,
            &mut work,
        );
        Fixed { len, dist }
    })
}

static ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// `inflate_state` together with the `z_stream` fields it owns: one
/// allocation, the code table inside it, as C's `codes[ENOUGH]` is, so
/// that `memory_get_usage()` is C's (the window comes with the first
/// output, as C's does).
#[derive(Debug)]
pub(crate) struct State {
    mode: Mode,
    last: bool,
    wrap: i32,
    havedict: bool,
    flags: i32,
    dmax: u32,
    check: u32,
    total: u64,
    wbits: u32,
    wsize: u32,
    whave: u32,
    wnext: u32,
    window: Vec<u8>,
    hold: u64,
    bits: u32,
    length: u32,
    offset: u32,
    extra: u32,
    lencode: Tbl,
    distcode: Tbl,
    lenbits: u32,
    distbits: u32,
    ncode: u32,
    nlen: u32,
    ndist: u32,
    have: u32,
    next: usize,
    lens: [u16; 320],
    work: [u16; 288],
    codes: [Code; ENOUGH],
    sane: bool,
    back: i32,
    was: u32,
    // z_stream fields.
    pub total_in: u64,
    pub total_out: u64,
    pub adler: u32,
    pub msg: Option<&'static str>,
}

impl State {
    /// `inflateInit2_()`.
    pub fn new(window_bits: i32) -> Result<Box<State>, i32> {
        let mut s = Box::new(State {
            mode: Mode::Head,
            last: false,
            wrap: 0,
            havedict: false,
            flags: -1,
            dmax: 32768,
            check: 0,
            total: 0,
            wbits: 0,
            wsize: 0,
            whave: 0,
            wnext: 0,
            window: Vec::new(),
            hold: 0,
            bits: 0,
            length: 0,
            offset: 0,
            extra: 0,
            lencode: Tbl::Codes(0),
            distcode: Tbl::Codes(0),
            lenbits: 0,
            distbits: 0,
            ncode: 0,
            nlen: 0,
            ndist: 0,
            have: 0,
            next: 0,
            lens: [0; 320],
            work: [0; 288],
            codes: [Code::default(); ENOUGH],
            sane: true,
            back: -1,
            was: 0,
            total_in: 0,
            total_out: 0,
            adler: 0,
            msg: None,
        });
        let ret = s.reset2(window_bits);
        if ret == Z_OK {
            Ok(s)
        } else {
            Err(ret)
        }
    }

    /// The window, which otherwise comes with the first output.
    pub(crate) fn reserve_window(&mut self) {
        if self.window.is_empty() {
            self.window = vec![0; 1 << self.wbits];
        }
    }

    /// One `inflate()` call into `output`, which need not be initialized:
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
        let status = self.inflate(&mut io, flush);
        Step {
            status,
            consumed: io.next_in,
            produced: io.next_out,
        }
    }

    /// `inflateResetKeep()`.
    fn reset_keep(&mut self) {
        self.total_in = 0;
        self.total_out = 0;
        self.total = 0;
        self.msg = None;
        if self.wrap != 0 {
            #[allow(clippy::cast_sign_loss)]
            {
                self.adler = (self.wrap & 1) as u32;
            }
        }
        self.mode = Mode::Head;
        self.last = false;
        self.havedict = false;
        self.flags = -1;
        self.dmax = 32768;
        self.hold = 0;
        self.bits = 0;
        self.lencode = Tbl::Codes(0);
        self.distcode = Tbl::Codes(0);
        self.next = 0;
        self.sane = true;
        self.back = -1;
    }

    /// `inflateReset()`.
    pub fn reset(&mut self) -> i32 {
        self.wsize = 0;
        self.whave = 0;
        self.wnext = 0;
        self.reset_keep();
        Z_OK
    }

    /// `inflateReset2()`.
    #[allow(clippy::cast_sign_loss)]
    pub(crate) fn reset2(&mut self, window_bits: i32) -> i32 {
        let mut window_bits = window_bits;
        let wrap;
        if window_bits < 0 {
            if window_bits < -15 {
                return Z_STREAM_ERROR;
            }
            wrap = 0;
            window_bits = -window_bits;
        } else {
            wrap = (window_bits >> 4) + 5;
            if window_bits < 48 {
                window_bits &= 15;
            }
        }
        if window_bits != 0 && !(8..=15).contains(&window_bits) {
            return Z_STREAM_ERROR;
        }
        if !self.window.is_empty() && self.wbits != window_bits as u32 {
            self.window = Vec::new();
        }
        self.wrap = wrap;
        self.wbits = window_bits as u32;
        self.reset()
    }

    fn table(&self, t: Tbl) -> &[Code] {
        match t {
            Tbl::Codes(off) => &self.codes[off..],
            Tbl::LenFix => &fixed().len,
            Tbl::DistFix => &fixed().dist,
        }
    }

    /// `updatewindow()`: `end` is the output written so far, of which the
    /// last `copy` bytes are new.
    fn update_window(&mut self, end: &[u8], copy: u32) {
        self.reserve_window();
        if self.wsize == 0 {
            self.wsize = 1 << self.wbits;
            self.wnext = 0;
            self.whave = 0;
        }
        let e = end.len();
        let wsize = self.wsize as usize;
        let mut copy = copy as usize;
        if copy >= wsize {
            self.window[..wsize].copy_from_slice(&end[e - wsize..]);
            self.wnext = 0;
            self.whave = self.wsize;
        } else {
            let wnext = self.wnext as usize;
            let dist = (wsize - wnext).min(copy);
            self.window[wnext..wnext + dist].copy_from_slice(&end[e - copy..e - copy + dist]);
            copy -= dist;
            #[allow(clippy::cast_possible_truncation)]
            if copy != 0 {
                self.window[..copy].copy_from_slice(&end[e - copy..]);
                self.wnext = copy as u32;
                self.whave = self.wsize;
            } else {
                self.wnext += dist as u32;
                if self.wnext == self.wsize {
                    self.wnext = 0;
                }
                if self.whave < self.wsize {
                    self.whave += dist as u32;
                }
            }
        }
    }

    fn update_check(&self, check: u32, data: &[u8]) -> u32 {
        if self.flags != 0 {
            crc32(check, data)
        } else {
            adler32(check, data)
        }
    }

    /// `inflateSetDictionary()`.
    pub fn set_dictionary(&mut self, dictionary: &[u8]) -> i32 {
        if self.wrap != 0 && self.mode != Mode::Dict {
            return Z_STREAM_ERROR;
        }
        let dictionary = &dictionary[..dictionary.len().min(u32::MAX as usize)];
        if self.mode == Mode::Dict && adler32(1, dictionary) != self.check {
            return Z_DATA_ERROR;
        }
        #[allow(clippy::cast_possible_truncation)]
        self.update_window(dictionary, dictionary.len() as u32);
        self.havedict = true;
        Z_OK
    }

    /// `inflate()`.
    #[allow(
        clippy::too_many_lines,
        clippy::cast_lossless,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap
    )]
    pub fn inflate(&mut self, io: &mut Io<'_>, flush: i32) -> i32 {
        if self.mode == Mode::Type {
            self.mode = Mode::TypeDo;
        }
        // LOAD()
        let input: &[u8] = io.input;
        let mut next = io.next_in;
        let mut have = io.avail_in();
        let mut put = io.next_out;
        let mut left = io.avail_out();
        let mut hold = self.hold;
        let mut bits = self.bits;
        let inn = have;
        let mut out = left;
        let mut ret = Z_OK;
        let mut hbuf = [0u8; 4];

        'leave: {
            macro_rules! pullbyte {
                () => {{
                    if have == 0 {
                        break 'leave;
                    }
                    have -= 1;
                    hold += u64::from(input[next]) << bits;
                    next += 1;
                    bits += 8;
                }};
            }
            macro_rules! needbits {
                ($n:expr) => {{
                    while bits < ($n) as u32 {
                        pullbyte!();
                    }
                }};
            }
            macro_rules! getbits {
                ($n:expr) => {
                    (hold as u32) & ((1u32 << ($n)) - 1)
                };
            }
            macro_rules! dropbits {
                ($n:expr) => {{
                    hold >>= ($n);
                    bits -= ($n) as u32;
                }};
            }
            macro_rules! initbits {
                () => {{
                    hold = 0;
                    bits = 0;
                }};
            }
            macro_rules! bytebits {
                () => {{
                    hold >>= bits & 7;
                    bits -= bits & 7;
                }};
            }
            macro_rules! crc2 {
                ($word:expr) => {{
                    let w = $word;
                    hbuf[0] = w as u8;
                    hbuf[1] = (w >> 8) as u8;
                    self.check = crc32(self.check, &hbuf[..2]);
                }};
            }
            macro_rules! crc4 {
                ($word:expr) => {{
                    let w = $word;
                    hbuf[0] = w as u8;
                    hbuf[1] = (w >> 8) as u8;
                    hbuf[2] = (w >> 16) as u8;
                    hbuf[3] = (w >> 24) as u8;
                    self.check = crc32(self.check, &hbuf[..4]);
                }};
            }
            macro_rules! bad {
                ($m:expr) => {{
                    self.msg = Some($m);
                    self.mode = Mode::Bad;
                    continue;
                }};
            }

            loop {
                match self.mode {
                    Mode::Head => {
                        if self.wrap == 0 {
                            self.mode = Mode::TypeDo;
                            continue;
                        }
                        needbits!(16);
                        if (self.wrap & 2) != 0 && hold == 0x8b1f {
                            if self.wbits == 0 {
                                self.wbits = 15;
                            }
                            self.check = 0;
                            crc2!(hold);
                            initbits!();
                            self.mode = Mode::Flags;
                            continue;
                        }
                        if (self.wrap & 1) == 0
                            || ((getbits!(8) << 8) + (hold >> 8) as u32) % 31 != 0
                        {
                            bad!("incorrect header check");
                        }
                        if getbits!(4) != Z_DEFLATED as u32 {
                            bad!("unknown compression method");
                        }
                        dropbits!(4);
                        let len = getbits!(4) + 8;
                        if self.wbits == 0 {
                            self.wbits = len;
                        }
                        if len > 15 || len > self.wbits {
                            bad!("invalid window size");
                        }
                        self.dmax = 1 << len;
                        self.flags = 0;
                        self.check = 1;
                        self.adler = 1;
                        self.mode = if hold & 0x200 != 0 {
                            Mode::DictId
                        } else {
                            Mode::Type
                        };
                        initbits!();
                    }
                    Mode::Flags => {
                        needbits!(16);
                        self.flags = hold as i32;
                        if (self.flags & 0xff) != Z_DEFLATED {
                            bad!("unknown compression method");
                        }
                        if self.flags & 0xe000 != 0 {
                            bad!("unknown header flags set");
                        }
                        if (self.flags & 0x0200) != 0 && (self.wrap & 4) != 0 {
                            crc2!(hold);
                        }
                        initbits!();
                        self.mode = Mode::Time;
                    }
                    Mode::Time => {
                        needbits!(32);
                        if (self.flags & 0x0200) != 0 && (self.wrap & 4) != 0 {
                            crc4!(hold);
                        }
                        initbits!();
                        self.mode = Mode::Os;
                    }
                    Mode::Os => {
                        needbits!(16);
                        if (self.flags & 0x0200) != 0 && (self.wrap & 4) != 0 {
                            crc2!(hold);
                        }
                        initbits!();
                        self.mode = Mode::Exlen;
                    }
                    Mode::Exlen => {
                        if self.flags & 0x0400 != 0 {
                            needbits!(16);
                            self.length = hold as u32;
                            if (self.flags & 0x0200) != 0 && (self.wrap & 4) != 0 {
                                crc2!(hold);
                            }
                            initbits!();
                        }
                        self.mode = Mode::Extra;
                    }
                    Mode::Extra => {
                        if self.flags & 0x0400 != 0 {
                            let copy = self.length.min(have);
                            if copy != 0 {
                                let c = copy as usize;
                                if (self.flags & 0x0200) != 0 && (self.wrap & 4) != 0 {
                                    self.check = crc32(self.check, &input[next..next + c]);
                                }
                                have -= copy;
                                next += c;
                                self.length -= copy;
                            }
                            if self.length != 0 {
                                break 'leave;
                            }
                        }
                        self.length = 0;
                        self.mode = Mode::Name;
                    }
                    Mode::Name | Mode::Comment => {
                        let flag = if self.mode == Mode::Name {
                            0x0800
                        } else {
                            0x1000
                        };
                        if self.flags & flag != 0 {
                            if have == 0 {
                                break 'leave;
                            }
                            let mut copy = 0usize;
                            let mut len;
                            loop {
                                len = input[next + copy];
                                copy += 1;
                                if !(len != 0 && (copy as u32) < have) {
                                    break;
                                }
                            }
                            if (self.flags & 0x0200) != 0 && (self.wrap & 4) != 0 {
                                self.check = crc32(self.check, &input[next..next + copy]);
                            }
                            have -= copy as u32;
                            next += copy;
                            if len != 0 {
                                break 'leave;
                            }
                        }
                        self.length = 0;
                        self.mode = if self.mode == Mode::Name {
                            Mode::Comment
                        } else {
                            Mode::Hcrc
                        };
                    }
                    Mode::Hcrc => {
                        if self.flags & 0x0200 != 0 {
                            needbits!(16);
                            if (self.wrap & 4) != 0 && hold != u64::from(self.check & 0xffff) {
                                bad!("header crc mismatch");
                            }
                            initbits!();
                        }
                        self.check = 0;
                        self.adler = 0;
                        self.mode = Mode::Type;
                    }
                    Mode::DictId => {
                        needbits!(32);
                        self.check = (hold as u32).swap_bytes();
                        self.adler = self.check;
                        initbits!();
                        self.mode = Mode::Dict;
                    }
                    Mode::Dict => {
                        if !self.havedict {
                            // RESTORE()
                            io.next_in = next;
                            io.next_out = put;
                            self.hold = hold;
                            self.bits = bits;
                            return Z_NEED_DICT;
                        }
                        self.check = 1;
                        self.adler = 1;
                        self.mode = Mode::Type;
                    }
                    Mode::Type | Mode::TypeDo => {
                        if self.mode == Mode::Type && (flush == Z_BLOCK || flush == Z_TREES) {
                            break 'leave;
                        }
                        if self.last {
                            bytebits!();
                            self.mode = Mode::Check;
                            continue;
                        }
                        needbits!(3);
                        self.last = getbits!(1) != 0;
                        dropbits!(1);
                        match getbits!(2) {
                            0 => self.mode = Mode::Stored,
                            1 => {
                                self.lencode = Tbl::LenFix;
                                self.lenbits = 9;
                                self.distcode = Tbl::DistFix;
                                self.distbits = 5;
                                self.mode = Mode::Len_;
                                if flush == Z_TREES {
                                    dropbits!(2);
                                    break 'leave;
                                }
                            }
                            2 => self.mode = Mode::Table,
                            _ => {
                                self.msg = Some("invalid block type");
                                self.mode = Mode::Bad;
                            }
                        }
                        dropbits!(2);
                    }
                    Mode::Stored => {
                        bytebits!();
                        needbits!(32);
                        if (hold & 0xffff) != ((hold >> 16) ^ 0xffff) {
                            bad!("invalid stored block lengths");
                        }
                        self.length = (hold as u32) & 0xffff;
                        initbits!();
                        self.mode = Mode::Copy_;
                        if flush == Z_TREES {
                            break 'leave;
                        }
                    }
                    Mode::Copy_ => self.mode = Mode::Copy,
                    Mode::Copy => {
                        let mut copy = self.length;
                        if copy != 0 {
                            copy = copy.min(have).min(left);
                            if copy == 0 {
                                break 'leave;
                            }
                            let c = copy as usize;
                            write_slice(&mut io.output[put..put + c], &input[next..next + c]);
                            have -= copy;
                            next += c;
                            left -= copy;
                            put += c;
                            self.length -= copy;
                            continue;
                        }
                        self.mode = Mode::Type;
                    }
                    Mode::Table => {
                        needbits!(14);
                        self.nlen = getbits!(5) + 257;
                        dropbits!(5);
                        self.ndist = getbits!(5) + 1;
                        dropbits!(5);
                        self.ncode = getbits!(4) + 4;
                        dropbits!(4);
                        if self.nlen > 286 || self.ndist > 30 {
                            bad!("too many length or distance symbols");
                        }
                        self.have = 0;
                        self.mode = Mode::LenLens;
                    }
                    Mode::LenLens => {
                        while self.have < self.ncode {
                            needbits!(3);
                            self.lens[ORDER[self.have as usize]] = getbits!(3) as u16;
                            self.have += 1;
                            dropbits!(3);
                        }
                        while self.have < 19 {
                            self.lens[ORDER[self.have as usize]] = 0;
                            self.have += 1;
                        }
                        self.next = 0;
                        self.lencode = Tbl::Codes(0);
                        self.lenbits = 7;
                        let r = inflate_table(
                            CodeType::Codes,
                            &self.lens,
                            19,
                            &mut self.codes[..],
                            &mut self.next,
                            &mut self.lenbits,
                            &mut self.work,
                        );
                        if r != 0 {
                            bad!("invalid code lengths set");
                        }
                        self.have = 0;
                        self.mode = Mode::CodeLens;
                    }
                    Mode::CodeLens => {
                        while self.have < self.nlen + self.ndist {
                            let mut here;
                            loop {
                                here = self.codes[getbits!(self.lenbits) as usize];
                                if u32::from(here.bits) <= bits {
                                    break;
                                }
                                pullbyte!();
                            }
                            if here.val < 16 {
                                dropbits!(here.bits);
                                self.lens[self.have as usize] = here.val;
                                self.have += 1;
                            } else {
                                let len;
                                let mut copy;
                                if here.val == 16 {
                                    needbits!(u32::from(here.bits) + 2);
                                    dropbits!(here.bits);
                                    if self.have == 0 {
                                        self.msg = Some("invalid bit length repeat");
                                        self.mode = Mode::Bad;
                                        break;
                                    }
                                    len = self.lens[self.have as usize - 1];
                                    copy = 3 + getbits!(2);
                                    dropbits!(2);
                                } else if here.val == 17 {
                                    needbits!(u32::from(here.bits) + 3);
                                    dropbits!(here.bits);
                                    len = 0;
                                    copy = 3 + getbits!(3);
                                    dropbits!(3);
                                } else {
                                    needbits!(u32::from(here.bits) + 7);
                                    dropbits!(here.bits);
                                    len = 0;
                                    copy = 11 + getbits!(7);
                                    dropbits!(7);
                                }
                                if self.have + copy > self.nlen + self.ndist {
                                    self.msg = Some("invalid bit length repeat");
                                    self.mode = Mode::Bad;
                                    break;
                                }
                                while copy > 0 {
                                    self.lens[self.have as usize] = len;
                                    self.have += 1;
                                    copy -= 1;
                                }
                            }
                        }
                        if self.mode == Mode::Bad {
                            continue;
                        }
                        if self.lens[256] == 0 {
                            bad!("invalid code -- missing end-of-block");
                        }
                        self.next = 0;
                        self.lencode = Tbl::Codes(0);
                        self.lenbits = 9;
                        let r = inflate_table(
                            CodeType::Lens,
                            &self.lens,
                            self.nlen as usize,
                            &mut self.codes[..],
                            &mut self.next,
                            &mut self.lenbits,
                            &mut self.work,
                        );
                        if r != 0 {
                            bad!("invalid literal/lengths set");
                        }
                        self.distcode = Tbl::Codes(self.next);
                        self.distbits = 6;
                        let nlen = self.nlen as usize;
                        let r = inflate_table(
                            CodeType::Dists,
                            &self.lens[nlen..],
                            self.ndist as usize,
                            &mut self.codes[..],
                            &mut self.next,
                            &mut self.distbits,
                            &mut self.work,
                        );
                        if r != 0 {
                            bad!("invalid distances set");
                        }
                        self.mode = Mode::Len_;
                        if flush == Z_TREES {
                            break 'leave;
                        }
                    }
                    Mode::Len_ => self.mode = Mode::Len,
                    Mode::Len => {
                        if have >= 8 && left >= 258 && bits <= 32 {
                            self.inflate_fast(
                                input,
                                &mut next,
                                &mut have,
                                &mut io.output[..],
                                &mut put,
                                &mut left,
                                &mut hold,
                                &mut bits,
                                out,
                            );
                            if self.mode == Mode::Type {
                                self.back = -1;
                            }
                            continue;
                        }
                        self.back = 0;
                        let lencode = self.lencode;
                        let mut here;
                        loop {
                            here = self.table(lencode)[getbits!(self.lenbits) as usize];
                            if u32::from(here.bits) <= bits {
                                break;
                            }
                            pullbyte!();
                        }
                        if here.op != 0 && (here.op & 0xf0) == 0 {
                            let last = here;
                            loop {
                                here = self.table(lencode)[usize::from(last.val)
                                    + (getbits!(u32::from(last.bits) + u32::from(last.op))
                                        >> last.bits)
                                        as usize];
                                if u32::from(last.bits) + u32::from(here.bits) <= bits {
                                    break;
                                }
                                pullbyte!();
                            }
                            dropbits!(last.bits);
                            self.back += i32::from(last.bits);
                        }
                        dropbits!(here.bits);
                        self.back += i32::from(here.bits);
                        self.length = u32::from(here.val);
                        if here.op == 0 {
                            self.mode = Mode::Lit;
                            continue;
                        }
                        if here.op & 32 != 0 {
                            self.back = -1;
                            self.mode = Mode::Type;
                            continue;
                        }
                        if here.op & 64 != 0 {
                            bad!("invalid literal/length code");
                        }
                        self.extra = u32::from(here.op) & 15;
                        self.mode = Mode::LenExt;
                    }
                    Mode::LenExt => {
                        if self.extra != 0 {
                            needbits!(self.extra);
                            self.length += getbits!(self.extra);
                            dropbits!(self.extra);
                            self.back += self.extra as i32;
                        }
                        self.was = self.length;
                        self.mode = Mode::Dist;
                    }
                    Mode::Dist => {
                        let distcode = self.distcode;
                        let mut here;
                        loop {
                            here = self.table(distcode)[getbits!(self.distbits) as usize];
                            if u32::from(here.bits) <= bits {
                                break;
                            }
                            pullbyte!();
                        }
                        if (here.op & 0xf0) == 0 {
                            let last = here;
                            loop {
                                here = self.table(distcode)[usize::from(last.val)
                                    + (getbits!(u32::from(last.bits) + u32::from(last.op))
                                        >> last.bits)
                                        as usize];
                                if u32::from(last.bits) + u32::from(here.bits) <= bits {
                                    break;
                                }
                                pullbyte!();
                            }
                            dropbits!(last.bits);
                            self.back += i32::from(last.bits);
                        }
                        dropbits!(here.bits);
                        self.back += i32::from(here.bits);
                        if here.op & 64 != 0 {
                            bad!("invalid distance code");
                        }
                        self.offset = u32::from(here.val);
                        self.extra = u32::from(here.op) & 15;
                        self.mode = Mode::DistExt;
                    }
                    Mode::DistExt => {
                        if self.extra != 0 {
                            needbits!(self.extra);
                            self.offset += getbits!(self.extra);
                            dropbits!(self.extra);
                            self.back += self.extra as i32;
                        }
                        self.mode = Mode::Match;
                    }
                    Mode::Match => {
                        if left == 0 {
                            break 'leave;
                        }
                        let mut copy = out - left;
                        let output = &mut io.output[..];
                        if self.offset > copy {
                            copy = self.offset - copy;
                            if copy > self.whave && self.sane {
                                bad!("invalid distance too far back");
                            }
                            let from = if copy > self.wnext {
                                copy -= self.wnext;
                                (self.wsize - copy) as usize
                            } else {
                                (self.wnext - copy) as usize
                            };
                            if copy > self.length {
                                copy = self.length;
                            }
                            if copy > left {
                                copy = left;
                            }
                            left -= copy;
                            self.length -= copy;
                            let c = copy as usize;
                            write_slice(&mut output[put..put + c], &self.window[from..from + c]);
                            put += c;
                        } else {
                            let from = put - self.offset as usize;
                            copy = self.length;
                            if copy > left {
                                copy = left;
                            }
                            left -= copy;
                            self.length -= copy;
                            copy_overlap(output, &mut put, from, copy as usize);
                        }
                        if self.length == 0 {
                            self.mode = Mode::Len;
                        }
                    }
                    Mode::Lit => {
                        if left == 0 {
                            break 'leave;
                        }
                        io.output[put].write(self.length as u8);
                        put += 1;
                        left -= 1;
                        self.mode = Mode::Len;
                    }
                    Mode::Check => {
                        if self.wrap != 0 {
                            needbits!(32);
                            out -= left;
                            self.total_out += u64::from(out);
                            self.total += u64::from(out);
                            if (self.wrap & 4) != 0 && out != 0 {
                                let o = out as usize;
                                // SAFETY: this call wrote the `o` bytes.
                                let written = unsafe { assume_init(&io.output[put - o..put]) };
                                self.check = self.update_check(self.check, written);
                                self.adler = self.check;
                            }
                            out = left;
                            let got = if self.flags != 0 {
                                hold as u32
                            } else {
                                (hold as u32).swap_bytes()
                            };
                            if (self.wrap & 4) != 0 && got != self.check {
                                bad!("incorrect data check");
                            }
                            initbits!();
                        }
                        self.mode = Mode::Length;
                    }
                    Mode::Length => {
                        if self.wrap != 0 && self.flags != 0 {
                            needbits!(32);
                            if (self.wrap & 4) != 0 && hold != (self.total & 0xffff_ffff) {
                                bad!("incorrect length check");
                            }
                            initbits!();
                        }
                        self.mode = Mode::Done;
                    }
                    Mode::Done => {
                        ret = Z_STREAM_END;
                        break 'leave;
                    }
                    Mode::Bad => {
                        ret = Z_DATA_ERROR;
                        break 'leave;
                    }
                }
            }
        }
        // inf_leave: RESTORE()
        io.next_in = next;
        io.next_out = put;
        self.hold = hold;
        self.bits = bits;
        let avail_out = left;
        if self.wsize != 0
            || (out != avail_out
                && self.mode < Mode::Bad
                && (self.mode < Mode::Check || flush != Z_FINISH))
        {
            // SAFETY: this call wrote every byte up to `put`: `io` starts at
            // `next_out` 0.
            let end = unsafe { assume_init(&io.output[..put]) };
            self.update_window(end, out - avail_out);
        }
        let inn = inn - have;
        let out = out - avail_out;
        self.total_in += u64::from(inn);
        self.total_out += u64::from(out);
        self.total += u64::from(out);
        if (self.wrap & 4) != 0 && out != 0 {
            let o = out as usize;
            // SAFETY: this call wrote the `o` bytes.
            let written = unsafe { assume_init(&io.output[put - o..put]) };
            self.check = self.update_check(self.check, written);
            self.adler = self.check;
        }
        if ((inn == 0 && out == 0) || flush == Z_FINISH) && ret == Z_OK {
            ret = Z_BUF_ERROR;
        }
        ret
    }

    /// `inflate_fast()`: decodes while at least 8 bytes of input and 258
    /// of output are left.
    #[allow(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::cast_possible_truncation
    )]
    fn inflate_fast(
        &mut self,
        input: &[u8],
        next: &mut usize,
        have: &mut u32,
        output: &mut [MaybeUninit<u8>],
        put: &mut usize,
        left: &mut u32,
        hold_io: &mut u64,
        bits_io: &mut u32,
        start: u32,
    ) {
        let mut inp = *next;
        let input_end = inp + *have as usize;
        let input = &input[..input_end];
        let last = input_end - 7;
        let mut out = *put;
        // The start of this inflate() call's output.
        let beg = out - (start - *left) as usize;
        let end = out + (*left as usize - 257);
        let wsize = self.wsize as usize;
        let whave = self.whave as usize;
        let wnext = self.wnext as usize;
        let mut bits = *bits_io;
        let mut hold = *hold_io & ((1u64 << bits) - 1);
        let lcode_t = self.lencode;
        let dcode_t = self.distcode;
        let lmask = (1u64 << self.lenbits) - 1;
        let dmask = (1u64 << self.distbits) - 1;
        let (lcode, dcode, window) = {
            let fx = fixed();
            let lcode: &[Code] = match lcode_t {
                Tbl::Codes(off) => &self.codes[off..],
                Tbl::LenFix => &fx.len,
                Tbl::DistFix => &fx.dist,
            };
            let dcode: &[Code] = match dcode_t {
                Tbl::Codes(off) => &self.codes[off..],
                Tbl::LenFix => &fx.len,
                Tbl::DistFix => &fx.dist,
            };
            (lcode, dcode, &self.window[..])
        };
        // Pre-sliced root tables allow LLVM to elide per-symbol bounds checks
        // on `(hold & lmask)` / `(hold & dmask)` while keeping the full
        // `lcode` / `dcode` slices for secondary subtable links.
        let lroot = &lcode[..(1usize << self.lenbits)];
        let droot = &dcode[..(1usize << self.distbits)];
        let mut new_mode = None;
        let mut msg = None;
        'outer: loop {
            if bits < 15 {
                refill64(input, &mut inp, &mut hold, &mut bits);
            }
            let mut here = lroot[(hold & lmask) as usize];
            loop {
                // dolen:
                let op = u32::from(here.bits);
                hold >>= op;
                bits -= op;
                let op = u32::from(here.op);
                if op == 0 {
                    output[out].write(here.val as u8);
                    out += 1;
                } else if op & 16 != 0 {
                    // A match consumes at most 5 (len extra) + 15 (dist code)
                    // + 13 (dist extra) = 33 bits. If top refill ran, bits is
                    // >= 56 - 15 = 41 >= 33, so `inp < last` still holds when
                    // this branch triggers.
                    if bits < 33 {
                        refill64(input, &mut inp, &mut hold, &mut bits);
                    }
                    let extra = op & 15;
                    let len = u32::from(here.val) + ((hold as u32) & ((1u32 << extra) - 1));
                    hold >>= extra;
                    bits -= extra;
                    let mut dhere = droot[(hold & dmask) as usize];
                    loop {
                        // dodist:
                        let op = u32::from(dhere.bits);
                        hold >>= op;
                        bits -= op;
                        let op = u32::from(dhere.op);
                        if op & 16 != 0 {
                            let extra = op & 15;
                            let dist =
                                u32::from(dhere.val) + ((hold as u32) & ((1u32 << extra) - 1));
                            hold >>= extra;
                            bits -= extra;
                            let dist = dist as usize;
                            let mut len = len as usize;
                            let op = out - beg; // max distance in output
                            if dist > op {
                                let mut op = dist - op; // distance back in window
                                if op > whave && self.sane {
                                    msg = Some("invalid distance too far back");
                                    new_mode = Some(Mode::Bad);
                                    break 'outer;
                                }
                                let mut from;
                                if wnext == 0 {
                                    from = wsize - op;
                                    if op < len {
                                        len -= op;
                                        write_slice(
                                            &mut output[out..out + op],
                                            &window[from..from + op],
                                        );
                                        out += op;
                                        from = out - dist;
                                        copy_overlap_cold(output, &mut out, from, len);
                                        len = 0;
                                    }
                                } else if wnext < op {
                                    from = wsize + wnext - op;
                                    op -= wnext;
                                    if op < len {
                                        len -= op;
                                        write_slice(
                                            &mut output[out..out + op],
                                            &window[from..from + op],
                                        );
                                        out += op;
                                        from = 0;
                                        if wnext < len {
                                            let op = wnext;
                                            len -= op;
                                            write_slice(
                                                &mut output[out..out + op],
                                                &window[from..from + op],
                                            );
                                            out += op;
                                            from = out - dist;
                                            copy_overlap_cold(output, &mut out, from, len);
                                            len = 0;
                                        }
                                    }
                                } else {
                                    from = wnext - op;
                                    if op < len {
                                        len -= op;
                                        write_slice(
                                            &mut output[out..out + op],
                                            &window[from..from + op],
                                        );
                                        out += op;
                                        from = out - dist;
                                        copy_overlap_cold(output, &mut out, from, len);
                                        len = 0;
                                    }
                                }
                                if len != 0 {
                                    // The rest comes from the window.
                                    write_slice(
                                        &mut output[out..out + len],
                                        &window[from..from + len],
                                    );
                                    out += len;
                                }
                            } else {
                                let from = out - dist;
                                copy_overlap(output, &mut out, from, len);
                            }
                            break;
                        } else if op & 64 == 0 {
                            dhere = dcode[usize::from(dhere.val)
                                + ((hold as u32) & ((1u32 << op) - 1)) as usize];
                        } else {
                            msg = Some("invalid distance code");
                            new_mode = Some(Mode::Bad);
                            break 'outer;
                        }
                    }
                } else if op & 64 == 0 {
                    here = lcode
                        [usize::from(here.val) + ((hold as u32) & ((1u32 << op) - 1)) as usize];
                    continue;
                } else if op & 32 != 0 {
                    new_mode = Some(Mode::Type);
                    break 'outer;
                } else {
                    msg = Some("invalid literal/length code");
                    new_mode = Some(Mode::Bad);
                    break 'outer;
                }
                break;
            }
            if !(inp < last && out < end) {
                break;
            }
        }
        if let Some(m) = new_mode {
            self.mode = m;
        }
        if msg.is_some() {
            self.msg = msg;
        }
        let back = (bits >> 3).min((inp - *next) as u32);
        inp -= back as usize;
        bits -= back << 3;
        hold &= (1u64 << bits) - 1;
        *have -= (inp - *next) as u32;
        *next = inp;
        *left -= (out - *put) as u32;
        *put = out;
        *hold_io = hold;
        *bits_io = bits;
    }
}

/// Branchless 64-bit bit-buffer refill (Fabian Giesen Variant 4): loads 8
/// bytes at `input[*inp..*inp + 8]`, ORs them above `*bits`, advances `*inp`
/// by `(63 - *bits) >> 3` complete bytes, and raises `*bits` into `56..=63`.
#[inline]
fn refill64(input: &[u8], inp: &mut usize, hold: &mut u64, bits: &mut u32) {
    if let Some(chunk) = input.get(*inp..*inp + 8) {
        let w = u64::from_le_bytes([
            chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
        ]);
        *hold |= w << *bits;
        *inp += ((63 - *bits) >> 3) as usize;
        *bits |= 0x38;
    }
}

/// Out-of-line overlapping copy (`distance < len`), kept out of `inflate_fast`
/// to preserve register allocation and L1i density on the common
/// non-overlapping match path.
#[cold]
#[inline(never)]
fn copy_overlap_slow(output: &mut [MaybeUninit<u8>], dst: usize, distance: usize, len: usize) {
    if distance == 1 {
        let b = output[dst - 1];
        output[dst..dst + len].fill(b);
        return;
    }
    let from = dst - distance;
    let win = &mut output[from..dst + len];
    if len <= 16 {
        for i in 0..len {
            win[distance + i] = win[i];
        }
    } else {
        let mut copied = 0usize;
        while copied < len {
            let step = distance + copied;
            let n = step.min(len - copied);
            let (src, dst_tail) = win.split_at_mut(step);
            dst_tail[..n].copy_from_slice(&src[..n]);
            copied += n;
        }
    }
}

/// Non-inlined wrapper for cold window-wrap call sites in `inflate_fast`.
#[cold]
#[inline(never)]
fn copy_overlap_cold(output: &mut [MaybeUninit<u8>], out: &mut usize, from: usize, len: usize) {
    copy_overlap(output, out, from, len);
}

/// Copies `len` bytes from `from` to `*out` in `output`, fast-pathing short
/// non-overlapping matches inline and delegating overlapping matches to
/// [`copy_overlap_slow`].
#[inline]
fn copy_overlap(output: &mut [MaybeUninit<u8>], out: &mut usize, from: usize, len: usize) {
    let dst = *out;
    let distance = dst - from;
    if distance >= len {
        let (head, tail) = output.split_at_mut(dst);
        let src = &head[from..from + len];
        let dst_slice = &mut tail[..len];
        if len <= 8 {
            if len >= 4 {
                dst_slice[..4].copy_from_slice(&src[..4]);
                dst_slice[len - 4..].copy_from_slice(&src[len - 4..]);
            } else if len == 3 {
                dst_slice[0] = src[0];
                dst_slice[1] = src[1];
                dst_slice[2] = src[2];
            } else {
                dst_slice.copy_from_slice(src);
            }
        } else if len <= 16 {
            dst_slice[..8].copy_from_slice(&src[..8]);
            dst_slice[len - 8..].copy_from_slice(&src[len - 8..]);
        } else {
            dst_slice.copy_from_slice(src);
        }
    } else if len != 0 {
        copy_overlap_slow(output, dst, distance, len);
    }
    *out = dst + len;
}

#[cfg(test)]
mod tests {
    use std::mem::MaybeUninit;

    use super::{assume_init, copy_overlap, write_slice};

    fn copy_overlap_ref(output: &mut [u8], out: &mut usize, from: usize, len: usize) {
        for i in 0..len {
            output[*out + i] = output[from + i];
        }
        *out += len;
    }

    #[test]
    fn copy_overlap_matches_reference() {
        let seed: Vec<u8> = (0..64u8)
            .map(|i| i.wrapping_mul(37).wrapping_add(11))
            .collect();
        for dist in [1usize, 2, 3, 4, 5, 7, 8, 12, 16, 17, 32] {
            for len in [0usize, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 64, 258] {
                let start = 32;
                let total = start + len + 4;
                let mut got = vec![MaybeUninit::new(0xaa_u8); total];
                let mut expected = vec![0xaa; total];
                write_slice(&mut got[..start], &seed[..start]);
                expected[..start].copy_from_slice(&seed[..start]);
                let mut out_got = start;
                let mut out_exp = start;
                copy_overlap(&mut got, &mut out_got, start - dist, len);
                copy_overlap_ref(&mut expected, &mut out_exp, start - dist, len);
                assert_eq!(out_got, out_exp, "dist={dist} len={len}");
                // SAFETY: every element of `got` was initialized with `0xaa`
                // and only overwritten with initialized bytes.
                let got_bytes = unsafe { assume_init(&got) };
                assert_eq!(got_bytes, expected, "dist={dist} len={len}");
            }
        }
    }
}
