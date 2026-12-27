// Copyright (c) Ian F. Darwin 1986-1995.
// Software written by Ian F. Darwin and others;
// maintained 1995-present by Christos Zoulas and others.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions
// are met:
// 1. Redistributions of source code must retain the above copyright
//    notice immediately at the beginning of the file, without modification,
//    this list of conditions, and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//
// THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTORS ``AS IS'' AND
// ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE AUTHOR OR CONTRIBUTORS BE LIABLE FOR
// ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
// OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
// HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
// LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
// OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
// SUCH DAMAGE.
//
// Derived from php-src ext/fileinfo/libmagic/softmagic.c (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `softmagic.c`: runs the parsed magic entries over a buffer
//! (`match()`), reading values (`mget()`, `mcopy()`, `mconvert()`),
//! testing them (`magiccheck()`) and printing descriptions (`mprint()`).
//! PHP's copy matches regular expressions with PCRE.

use super::apprentice::{
    file_magicfind, file_pstring_get_length, file_pstring_length_size, file_signextend,
};
use super::buffer::Buffer;
use super::cstd::isspace;
#[allow(clippy::wildcard_imports)] // file.h, as the C includes it
use super::file::*;
use super::funcs::{
    file_check_mem, file_error, file_pop_buffer, file_printable, file_printf, file_push_buffer,
    file_puts, file_separator, magerror, Arg,
};
use super::print::{
    file_fmtdate, file_fmtdatetime, file_fmtnum, file_fmttime, FILE_T_LOCAL, FILE_T_WINDOWS,
};
use super::{MAGIC_APPLE, MAGIC_CONTINUE, MAGIC_EXTENSION, MAGIC_MIME_TYPE, MAGIC_NODESC};

/// The counters and output state `match()` shares with its recursions.
#[derive(Debug, Default)]
pub(crate) struct Ctx {
    indir_count: u16,
    name_count: u16,
    printed_something: i32,
    need_separator: i32,
    firstline: i32,
}

fn be16(p: &[u8]) -> u16 {
    u16::from_be_bytes([p[0], p[1]])
}
fn le16(p: &[u8]) -> u16 {
    u16::from_le_bytes([p[0], p[1]])
}
fn be32(p: &[u8]) -> u32 {
    u32::from_be_bytes([p[0], p[1], p[2], p[3]])
}
fn le32(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}
fn me32(p: &[u8]) -> u32 {
    (u32::from(p[1]) << 24) | (u32::from(p[0]) << 16) | (u32::from(p[3]) << 8) | u32::from(p[2])
}
fn be64(p: &[u8]) -> u64 {
    let mut w = [0; 8];
    w.copy_from_slice(&p[..8]);
    u64::from_be_bytes(w)
}
fn le64(p: &[u8]) -> u64 {
    let mut w = [0; 8];
    w.copy_from_slice(&p[..8]);
    u64::from_le_bytes(w)
}
fn ne16(p: &[u8]) -> u16 {
    u16::from_ne_bytes([p[0], p[1]])
}
fn ne32(p: &[u8]) -> u32 {
    u32::from_ne_bytes([p[0], p[1], p[2], p[3]])
}
fn ne64(p: &[u8]) -> u64 {
    let mut w = [0; 8];
    w.copy_from_slice(&p[..8]);
    u64::from_ne_bytes(w)
}

/// `SEXT(s, v, p)`: `p` as a `v`-bit signed or unsigned value.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
fn sext(sgn: bool, bits: u32, p: u64) -> i64 {
    match (sgn, bits) {
        (true, 8) => i64::from(p as i8),
        (true, 16) => i64::from(p as i16),
        (true, 32) => i64::from(p as i32),
        (false, 8) => i64::from(p as u8),
        (false, 16) => i64::from(p as u16),
        (false, 32) => i64::from(p as u32),
        _ => p as i64,
    }
}

/// `offset_oob()`: whether `i` bytes at `o` fall outside `n` bytes.
fn offset_oob(n: usize, o: i64, i: usize) -> bool {
    if o < 0 {
        return true;
    }
    let o = o.unsigned_abs();
    if o > n as u64 {
        return true;
    }
    i as u64 > n as u64 - o
}

/// A byte of a C buffer: 0 past its end (the NUL padding C relies on).
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// `strlen()` of a NUL-terminated field.
fn strlen(s: &[u8]) -> usize {
    cstr(s).len()
}

/// `strcspn(s, "\r\n")`.
fn strcspn_crlf(s: &[u8]) -> usize {
    s.iter()
        .position(|&c| c == 0 || c == b'\r' || c == b'\n')
        .unwrap_or(s.len())
}

/// `file_softmagic()`.
pub(crate) fn file_softmagic(ms: &mut MagicSet, b: &Buffer<'_>, mode: i32, text: i32) -> i32 {
    let ctx = &mut Ctx {
        firstline: 1,
        ..Ctx::default()
    };
    let mut rv = 0;
    let lists = ms.mlist[0].clone().unwrap_or_default();
    for ml in &lists {
        let mut returnval = 0;
        let mut found = 0;
        let ret = match_(
            ms,
            ml.magic(),
            b,
            0,
            mode,
            text,
            0,
            ctx,
            &mut returnval,
            &mut found,
        );
        match ret {
            -1 => return ret,
            0 => {}
            _ => {
                if ms.flags & MAGIC_CONTINUE == 0 {
                    return ret;
                }
                rv = ret;
            }
        }
    }
    rv
}

/// `goto flush`: skips the continuations of the entry at `magindex`.
fn flush(magic: &[Magic], magindex: &mut usize, cont_level: &mut usize) {
    while *magindex + 1 < magic.len() && magic[*magindex + 1].cont_level() != 0 {
        *magindex += 1;
    }
    *cont_level = 0;
}

/// `match()`: runs `magic` over `b`.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn match_(
    ms: &mut MagicSet,
    magic: &[Magic],
    b: &Buffer<'_>,
    offset: usize,
    mode: i32,
    text: i32,
    flip: i32,
    ctx: &mut Ctx,
    returnval: &mut i32,
    found_match: &mut i32,
) -> i32 {
    let nmagic = magic.len();
    let mut cont_level: usize = 0;
    let mut bb = Buffer::memory(&[]);
    let print = ms.flags & MAGIC_NODESC == 0;
    let flt = STRING_BINTEST | STRING_TEXTTEST;

    if file_check_mem(ms, cont_level) == -1 {
        return -1;
    }

    let mut magindex = 0;
    while magindex < nmagic {
        let m = &magic[magindex];
        if m.mtype() != FILE_NAME
            && ((is_libmagic_string(m.mtype())
                && ((text != 0 && m.str_flags() & flt == STRING_BINTEST)
                    || (text == 0 && m.str_flags() & flt == STRING_TEXTTEST)))
                || i32::from(m.flag()) & mode != mode)
        {
            flush(magic, &mut magindex, &mut cont_level);
            magindex += 1;
            continue;
        }

        if msetoffset(ms, m, &mut bb, b, offset, cont_level) == -1 {
            if b.elen() != FILE_BADSIZE {
                flush(magic, &mut magindex, &mut cont_level);
            }
            magindex += 1;
            continue;
        }
        ms.line = m.lineno() as usize;

        // If the main entry matches, print it.
        let do_flush = match mget(
            ms,
            m,
            b,
            &bb,
            offset,
            cont_level,
            mode,
            text,
            flip,
            ctx,
            returnval,
            found_match,
        ) {
            -1 => return -1,
            0 => m.reln() != b'!',
            _ => {
                if m.mtype() == FILE_INDIRECT {
                    *found_match = 1;
                    *returnval = 1;
                }
                match magiccheck(ms, m, bb.fbuf) {
                    -1 => return -1,
                    0 => true,
                    _ => false,
                }
            }
        };
        if do_flush {
            // The main entry did not match: flush its continuations.
            flush(magic, &mut magindex, &mut cont_level);
            magindex += 1;
            continue;
        }

        let e = handle_annotation(ms, m, ctx.firstline);
        if e != 0 {
            *found_match = 1;
            ctx.need_separator = 1;
            ctx.printed_something = 1;
            *returnval = 1;
            ctx.firstline = 0;
            return e;
        }

        // If we are going to print something, we'll need to print a blank
        // before we print something else.
        if !m.desc().is_empty() {
            *found_match = 1;
            if print {
                *returnval = 1;
                ctx.need_separator = 1;
                ctx.printed_something = 1;
                if print_sep(ms, ctx.firstline) == -1 {
                    return -1;
                }
                if mprint(ms, m, bb.fbuf) == -1 {
                    return -1;
                }
            }
        }

        match moffset(ms, m, bb.fbuf, offset) {
            Ok(o) => ms.c[cont_level].off = o,
            Err(st) => {
                if let Some(o) = st {
                    ms.c[cont_level].off = o;
                }
                flush(magic, &mut magindex, &mut cont_level);
                magindex += 1;
                continue;
            }
        }

        // And any continuations that match.
        cont_level += 1;
        if file_check_mem(ms, cont_level) == -1 {
            return -1;
        }

        let mut flushed = false;
        while magindex + 1 < nmagic && magic[magindex + 1].cont_level() != 0 {
            magindex += 1;
            let m = &magic[magindex];
            ms.line = m.lineno() as usize; // for messages

            let mcl = usize::from(m.cont_level());
            if cont_level < mcl {
                continue;
            }
            if cont_level > mcl {
                // We're at the end of the level "cont_level" continuations.
                cont_level = mcl;
            }
            if msetoffset(ms, m, &mut bb, b, offset, cont_level) == -1 {
                if b.elen() == FILE_BADSIZE {
                    continue;
                }
                flushed = true;
                break;
            }
            if m.flag() & OFFADD != 0 {
                if cont_level == 0 {
                    return 0;
                }
                #[allow(clippy::cast_sign_loss)]
                {
                    ms.offset = ms.offset.wrapping_add(ms.c[cont_level - 1].off as u32);
                }
            }

            let matched_without_check = match mget(
                ms,
                m,
                b,
                &bb,
                offset,
                cont_level,
                mode,
                text,
                flip,
                ctx,
                returnval,
                found_match,
            ) {
                -1 => return -1,
                0 => {
                    if m.reln() != b'!' {
                        continue;
                    }
                    true
                }
                _ => {
                    if m.mtype() == FILE_INDIRECT {
                        *found_match = 1;
                        *returnval = 1;
                    }
                    false
                }
            };

            let r = if matched_without_check {
                1
            } else {
                magiccheck(ms, m, bb.fbuf)
            };
            match r {
                -1 => return -1,
                0 => {}
                _ => {
                    if m.mtype() == FILE_CLEAR {
                        ms.c[cont_level].got_match = 0;
                    } else if ms.c[cont_level].got_match != 0 {
                        if m.mtype() == FILE_DEFAULT {
                            continue;
                        }
                    } else {
                        ms.c[cont_level].got_match = 1;
                    }

                    let e = handle_annotation(ms, m, ctx.firstline);
                    if e != 0 {
                        *found_match = 1;
                        ctx.need_separator = 1;
                        ctx.printed_something = 1;
                        *returnval = 1;
                        ctx.firstline = 0;
                        return e;
                    }
                    if !m.desc().is_empty() {
                        *found_match = 1;
                    }
                    if print && !m.desc().is_empty() {
                        *returnval = 1;
                        // This continuation matched.  Print its message,
                        // with a blank before it if the previous item
                        // printed and this item isn't empty.  If we are
                        // going to print something, make sure that we
                        // have a separator first.
                        if ctx.printed_something == 0 {
                            ctx.printed_something = 1;
                            if print_sep(ms, ctx.firstline) == -1 {
                                return -1;
                            }
                        }
                        // Space if previous printed.
                        if ctx.need_separator != 0
                            && m.flag() & NOSPACE == 0
                            && file_puts(ms, b" ") == -1
                        {
                            return -1;
                        }
                        if mprint(ms, m, bb.fbuf) == -1 {
                            return -1;
                        }
                        ctx.need_separator = 1;
                    }

                    match moffset(ms, m, bb.fbuf, offset) {
                        Ok(o) => ms.c[cont_level].off = o,
                        Err(st) => {
                            if let Some(o) = st {
                                ms.c[cont_level].off = o;
                            }
                            cont_level -= 1;
                        }
                    }

                    // If we see any continuations at a higher level,
                    // process them.
                    cont_level += 1;
                    if file_check_mem(ms, cont_level) == -1 {
                        return -1;
                    }
                }
            }
        }
        if flushed {
            flush(magic, &mut magindex, &mut cont_level);
            magindex += 1;
            continue;
        }
        if ctx.printed_something != 0 {
            ctx.firstline = 0;
        }
        if *found_match != 0 {
            if ms.flags & MAGIC_CONTINUE == 0 {
                return *returnval;
            }
            // So that we print a separator.
            ctx.printed_something = 0;
            ctx.firstline = 0;
        }
        cont_level = 0;
        magindex += 1;
    }
    *returnval
}

/// `varexpand()`: `${x?yes:no}` by the file's execute bits.
fn varexpand(ms: &MagicSet, len: usize, s: &[u8]) -> Option<Vec<u8>> {
    let s = cstr(s);
    let mut out = Vec::new();
    let mut len = len;
    let mut sp = 0;
    while let Some(rel) = s[sp..].windows(2).position(|w| w == b"${") {
        let l = rel;
        if l >= len {
            return None;
        }
        out.extend_from_slice(&s[sp..sp + l]);
        len -= l;
        let ptr = sp + l + 2;
        if at(s, ptr) == 0 || at(s, ptr + 1) != b'?' {
            return None;
        }
        let t = ptr + 2;
        let mut et = t;
        while at(s, et) != 0 && at(s, et) != b':' {
            et += 1;
        }
        if at(s, et) != b':' {
            return None;
        }
        let e = et + 1;
        let mut ee = e;
        while at(s, ee) != 0 && at(s, ee) != b'}' {
            ee += 1;
        }
        if at(s, ee) != b'}' {
            return None;
        }
        let (from, l) = match s[ptr] {
            b'x' => {
                if ms.mode & 0o111 != 0 {
                    (t, et - t)
                } else {
                    (e, ee - e)
                }
            }
            _ => return None,
        };
        if l >= len {
            return None;
        }
        out.extend_from_slice(&s[from..from + l]);
        len -= l;
        sp = ee + 1;
    }
    let l = s.len() - sp;
    if l >= len {
        return None;
    }
    out.extend_from_slice(&s[sp..]);
    Some(out)
}

/// `file_strtrim()` on the NUL-terminated text at `buf[start..]`: cuts
/// trailing white space (in place) and returns where the text starts
/// after leading white space.
fn file_strtrim(buf: &mut [u8], start: usize) -> usize {
    let mut str_ = start;
    while isspace(at(buf, str_)) {
        str_ += 1;
    }
    let mut last = str_;
    while at(buf, last) != 0 {
        last += 1;
    }
    if last == str_ {
        return str_;
    }
    last -= 1;
    while last > 0 && isspace(at(buf, last)) {
        last -= 1;
    }
    if last + 1 < buf.len() {
        buf[last + 1] = 0;
    }
    str_
}

/// `PRINTER()`: an integer through the description's format.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
fn printer(ms: &mut MagicSet, m: &Magic, desc: &[u8], value: u64, bits: u32) -> i32 {
    let v = file_signextend(ms, m, value);
    let unsigned = m.flag() & UNSIGNED != 0;
    let arg = match (unsigned, bits) {
        (true, 8) => i64::from(v as u8),
        (true, 16) => i64::from(v as u16),
        (true, 32) => i64::from(v as u32),
        (false, 8) => i64::from(v as i8),
        (false, 16) => i64::from(v as i16),
        (false, 32) => i64::from(v as i32),
        _ => v as i64,
    };
    let fmt = super::regex::check_fmt(ms, desc);
    if fmt == -1 {
        return -1;
    }
    if fmt == 1 {
        let buf = if unsigned {
            (arg as u64 & mask_bits(bits)).to_string()
        } else {
            arg.to_string()
        };
        file_printf(ms, desc, &[Arg::Str(buf.as_bytes())])
    } else {
        file_printf(ms, desc, &[Arg::Int(arg)])
    }
}

fn mask_bits(bits: u32) -> u64 {
    if bits >= 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    }
}

/// `mprint()`: prints the description of a matched entry.  `s` is the
/// buffer the entry was read from (where `search.s` points).
#[allow(clippy::too_many_lines)]
fn mprint(ms: &mut MagicSet, m: &Magic, s: &[u8]) -> i32 {
    let expanded = varexpand(ms, 512, m.desc());
    let desc: Vec<u8> = expanded.unwrap_or_else(|| m.desc().to_vec());
    let desc = &desc[..];
    let p = ms.ms_value;
    match m.mtype() {
        FILE_BYTE => printer(ms, m, desc, u64::from(p[0]), 8),
        FILE_SHORT | FILE_BESHORT | FILE_LESHORT => printer(ms, m, desc, u64::from(ne16(&p)), 16),
        FILE_LONG | FILE_BELONG | FILE_LELONG | FILE_MELONG => {
            printer(ms, m, desc, u64::from(ne32(&p)), 32)
        }
        FILE_QUAD | FILE_BEQUAD | FILE_LEQUAD | FILE_OFFSET => printer(ms, m, desc, ne64(&p), 64),
        FILE_STRING | FILE_PSTRING | FILE_BESTRING16 | FILE_LESTRING16 => {
            if m.reln() == b'=' || m.reln() == b'!' {
                let t = file_printable(ms, m.value(), 512);
                if file_printf(ms, desc, &[Arg::Str(&t)]) == -1 {
                    return -1;
                }
            } else {
                let mut sbuf = ms.ms_value;
                if m.value()[0] == 0 {
                    let n = strcspn_crlf(&sbuf);
                    if n < sbuf.len() {
                        sbuf[n] = 0;
                    }
                }
                let start = if m.str_flags() & STRING_TRIM != 0 {
                    file_strtrim(&mut sbuf, 0)
                } else {
                    0
                };
                ms.ms_value = sbuf;
                let t = file_printable(ms, &sbuf[start..], 512);
                if file_printf(ms, desc, &[Arg::Str(&t)]) == -1 {
                    return -1;
                }
                if m.mtype() == FILE_PSTRING && file_pstring_length_size(ms, m) == FILE_BADSIZE {
                    return -1;
                }
            }
            0
        }
        FILE_DATE | FILE_BEDATE | FILE_LEDATE | FILE_MEDATE => {
            let t = file_fmtdatetime(u64::from(ne32(&p)), 0);
            file_printf(ms, desc, &[Arg::Str(&t)])
        }
        FILE_LDATE | FILE_BELDATE | FILE_LELDATE | FILE_MELDATE => {
            let t = file_fmtdatetime(u64::from(ne32(&p)), FILE_T_LOCAL);
            file_printf(ms, desc, &[Arg::Str(&t)])
        }
        FILE_QDATE | FILE_BEQDATE | FILE_LEQDATE => {
            let t = file_fmtdatetime(ne64(&p), 0);
            file_printf(ms, desc, &[Arg::Str(&t)])
        }
        FILE_QLDATE | FILE_BEQLDATE | FILE_LEQLDATE => {
            let t = file_fmtdatetime(ne64(&p), FILE_T_LOCAL);
            file_printf(ms, desc, &[Arg::Str(&t)])
        }
        FILE_QWDATE | FILE_BEQWDATE | FILE_LEQWDATE => {
            let t = file_fmtdatetime(ne64(&p), FILE_T_WINDOWS);
            file_printf(ms, desc, &[Arg::Str(&t)])
        }
        FILE_FLOAT | FILE_BEFLOAT | FILE_LEFLOAT => {
            let vf = f32::from_bits(ne32(&p));
            let fmt = super::regex::check_fmt(ms, desc);
            if fmt == -1 {
                return -1;
            }
            if fmt == 1 {
                let buf = super::print::c_g(f64::from(vf));
                file_printf(ms, desc, &[Arg::Str(buf.as_bytes())])
            } else {
                file_printf(ms, desc, &[Arg::Double(f64::from(vf))])
            }
        }
        FILE_DOUBLE | FILE_BEDOUBLE | FILE_LEDOUBLE => {
            let vd = f64::from_bits(ne64(&p));
            let fmt = super::regex::check_fmt(ms, desc);
            if fmt == -1 {
                return -1;
            }
            if fmt == 1 {
                let buf = super::print::c_g(vd);
                file_printf(ms, desc, &[Arg::Str(buf.as_bytes())])
            } else {
                file_printf(ms, desc, &[Arg::Double(vd)])
            }
        }
        FILE_SEARCH | FILE_REGEX => {
            let Some(start) = ms.search_s else { return 0 };
            let end = start.saturating_add(ms.search_rm_len).min(s.len());
            let src = s.get(start..end).unwrap_or_default();
            // estrndup(): up to the first NUL.
            let mut cp = cstr(src).to_vec();
            cp.push(0);
            let scp = if m.str_flags() & STRING_TRIM != 0 {
                file_strtrim(&mut cp, 0)
            } else {
                0
            };
            let rm_len = ms.search_rm_len;
            let t = file_printable(ms, &cp[scp..scp + rm_len.min(cp.len() - scp)], 512);
            file_printf(ms, desc, &[Arg::Str(&t)])
        }
        FILE_DEFAULT | FILE_CLEAR => file_puts(ms, m.desc()),
        FILE_INDIRECT | FILE_USE | FILE_NAME => 0,
        FILE_DER => {
            let t = file_printable(ms, &p, 512);
            file_printf(ms, desc, &[Arg::Str(&t)])
        }
        FILE_GUID | FILE_LEGUID => {
            let t = super::funcs::file_print_guid(&p[..16], false);
            file_printf(ms, desc, &[Arg::Str(&t)])
        }
        FILE_BEGUID => {
            let t = super::funcs::file_print_guid(&p[..16], true);
            file_printf(ms, desc, &[Arg::Str(&t)])
        }
        FILE_MSDOSDATE | FILE_BEMSDOSDATE | FILE_LEMSDOSDATE => {
            let t = file_fmtdate(ne16(&p));
            file_printf(ms, desc, &[Arg::Str(&t)])
        }
        FILE_MSDOSTIME | FILE_BEMSDOSTIME | FILE_LEMSDOSTIME => {
            let t = file_fmttime(ne16(&p));
            file_printf(ms, desc, &[Arg::Str(&t)])
        }
        FILE_OCTAL => {
            let t = file_fmtnum(m.value(), 8);
            file_printf(ms, desc, &[Arg::Str(&t)])
        }
        t => {
            magerror(ms, &format!("invalid m->type ({t}) in mprint()"));
            -1
        }
    }
}

/// `moffset()`: the offset after the entry's value, for `&` offsets of
/// its continuations: `Ok` to store, `Err` when out of range (with the
/// value C stores anyway, for `der`).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
fn moffset(ms: &mut MagicSet, m: &Magic, s: &[u8], offset: usize) -> Result<i32, Option<i32>> {
    let nbytes = s.len();
    let off = ms.offset as i32;
    let o: i32 = match m.mtype() {
        FILE_BYTE => off.wrapping_add(1),
        FILE_SHORT | FILE_BESHORT | FILE_LESHORT | FILE_MSDOSDATE | FILE_LEMSDOSDATE
        | FILE_BEMSDOSDATE | FILE_MSDOSTIME | FILE_LEMSDOSTIME | FILE_BEMSDOSTIME => {
            off.wrapping_add(2)
        }
        FILE_LONG | FILE_BELONG | FILE_LELONG | FILE_MELONG => off.wrapping_add(4),
        FILE_QUAD | FILE_BEQUAD | FILE_LEQUAD => off.wrapping_add(8),
        FILE_STRING | FILE_PSTRING | FILE_BESTRING16 | FILE_LESTRING16 | FILE_OCTAL => {
            if m.reln() == b'=' || m.reln() == b'!' {
                off.wrapping_add(i32::from(m.vallen()))
            } else {
                if m.value()[0] == 0 {
                    let n = strcspn_crlf(&ms.ms_value);
                    if n < MAXSTRING {
                        ms.ms_value[n] = 0;
                    }
                }
                let mut o = (ms.offset).wrapping_add(strlen(&ms.ms_value) as u32);
                if m.mtype() == FILE_PSTRING {
                    let l = file_pstring_length_size(ms, m);
                    if l == FILE_BADSIZE {
                        return Err(None);
                    }
                    o = o.wrapping_add(l as u32);
                }
                o as i32
            }
        }
        FILE_DATE | FILE_BEDATE | FILE_LEDATE | FILE_MEDATE | FILE_LDATE | FILE_BELDATE
        | FILE_LELDATE | FILE_MELDATE => off.wrapping_add(4),
        FILE_QDATE | FILE_BEQDATE | FILE_LEQDATE | FILE_QLDATE | FILE_BEQLDATE | FILE_LEQLDATE => {
            off.wrapping_add(8)
        }
        FILE_FLOAT | FILE_BEFLOAT | FILE_LEFLOAT => off.wrapping_add(4),
        FILE_DOUBLE | FILE_BEDOUBLE | FILE_LEDOUBLE => off.wrapping_add(8),
        FILE_REGEX => {
            // Why is regex and search different?
            let vlen = if m.str_flags() & REGEX_OFFSET_START == 0 {
                ms.search_rm_len
            } else {
                0
            };
            ms.search_offset.wrapping_add(vlen).wrapping_sub(offset) as i32
        }
        FILE_SEARCH => {
            let vlen = if m.str_flags() & REGEX_OFFSET_START == 0 {
                usize::from(m.vallen())
            } else {
                0
            };
            ms.search_offset.wrapping_add(vlen).wrapping_sub(offset) as i32
        }
        FILE_CLEAR | FILE_DEFAULT | FILE_INDIRECT | FILE_OFFSET | FILE_USE => off,
        FILE_DER => {
            let o = super::der::der_offs(ms, m, s);
            if o == -1 || o as usize > nbytes {
                return Err(Some(0));
            }
            o
        }
        FILE_BEGUID | FILE_LEGUID | FILE_GUID => off.wrapping_add(16),
        _ => 0,
    };
    if i64::from(o) as u64 > nbytes as u64 {
        return Err(None);
    }
    Ok(o)
}

/// `cvt_id3()`.
fn cvt_id3(v: u32) -> u32 {
    (v & 0x7f) | (((v >> 8) & 0x7f) << 7) | (((v >> 16) & 0x7f) << 14) | (((v >> 24) & 0x7f) << 21)
}

/// `cvt_flip()`: the opposite byte order when `flip` is set.
fn cvt_flip(t: u8, flip: i32) -> u8 {
    if flip == 0 {
        return t;
    }
    match t {
        FILE_BESHORT => FILE_LESHORT,
        FILE_BELONG => FILE_LELONG,
        FILE_BEDATE => FILE_LEDATE,
        FILE_BELDATE => FILE_LELDATE,
        FILE_BEQUAD => FILE_LEQUAD,
        FILE_BEQDATE => FILE_LEQDATE,
        FILE_BEQLDATE => FILE_LEQLDATE,
        FILE_BEQWDATE => FILE_LEQWDATE,
        FILE_LESHORT => FILE_BESHORT,
        FILE_LELONG => FILE_BELONG,
        FILE_LEDATE => FILE_BEDATE,
        FILE_LELDATE => FILE_BELDATE,
        FILE_LEQUAD => FILE_BEQUAD,
        FILE_LEQDATE => FILE_BEQDATE,
        FILE_LEQLDATE => FILE_BEQLDATE,
        FILE_LEQWDATE => FILE_BEQWDATE,
        FILE_BEFLOAT => FILE_LEFLOAT,
        FILE_LEFLOAT => FILE_BEFLOAT,
        FILE_BEDOUBLE => FILE_LEDOUBLE,
        FILE_LEDOUBLE => FILE_BEDOUBLE,
        FILE_BEMSDOSDATE => FILE_LEMSDOSDATE,
        FILE_LEMSDOSDATE => FILE_BEMSDOSDATE,
        FILE_BEMSDOSTIME => FILE_LEMSDOSTIME,
        FILE_LEMSDOSTIME => FILE_BEMSDOSTIME,
        t => t,
    }
}

/// `cvt_8()` .. `cvt_64()`: applies the entry's mask operation to the
/// `bytes`-wide value at the start of `p`; -1 on division by zero or
/// overflow.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
fn cvt_int(p: &mut [u8; MAXSTRING], m: &Magic, bytes: usize) -> i32 {
    let bits = (bytes * 8) as u32;
    let mut raw = [0u8; 8];
    raw[..bytes].copy_from_slice(&p[..bytes]);
    let mut v = u64::from_ne_bytes(raw);
    let mask = m.num_mask();
    let unsigned = m.flag() & UNSIGNED != 0;
    let wm = mask_bits(bits);
    if mask != 0 {
        match m.mask_op() & FILE_OPS_MASK {
            FILE_OPAND => v &= mask,
            FILE_OPOR => v |= mask,
            FILE_OPXOR => v ^= mask,
            FILE_OPADD => v = v.wrapping_add(mask),
            FILE_OPMINUS => v = v.wrapping_sub(mask),
            FILE_OPMULTIPLY => v = v.wrapping_mul(mask),
            op @ (FILE_OPDIVIDE | FILE_OPMODULO) => {
                let a = v & wm;
                let bm = mask & wm;
                if unsigned {
                    if bm == 0 {
                        return -1;
                    }
                    v = if op == FILE_OPDIVIDE { a / bm } else { a % bm };
                } else {
                    let sa = sext(true, bits, a);
                    let sb = sext(true, bits, bm);
                    // X86 INT_MIN / -1 traps.
                    let min = if bits == 64 {
                        i64::MIN
                    } else {
                        -(1i64 << (bits - 1))
                    };
                    if (bits == 32 || bits == 64) && sa == min && sb == -1 {
                        return -1;
                    }
                    if sb == 0 {
                        return -1;
                    }
                    v = if op == FILE_OPDIVIDE {
                        sa.wrapping_div(sb) as u64
                    } else {
                        sa.wrapping_rem(sb) as u64
                    };
                }
            }
            _ => {}
        }
    }
    if m.mask_op() & FILE_OPINVERSE != 0 {
        v = !v;
    }
    p[..bytes].copy_from_slice(&v.to_ne_bytes()[..bytes]);
    0
}

/// `cvt_float()`.
#[allow(clippy::cast_precision_loss)]
fn cvt_float(p: &mut [u8; MAXSTRING], m: &Magic) -> i32 {
    let mut f = f32::from_bits(ne32(&p[..]));
    let mask = m.num_mask();
    if mask != 0 {
        let k = mask as f32;
        match m.mask_op() & FILE_OPS_MASK {
            FILE_OPADD => f += k,
            FILE_OPMINUS => f -= k,
            FILE_OPMULTIPLY => f *= k,
            FILE_OPDIVIDE => {
                if k == 0.0 {
                    return -1;
                }
                f /= k;
            }
            _ => {}
        }
    }
    p[..4].copy_from_slice(&f.to_bits().to_ne_bytes());
    0
}

/// `cvt_double()`.
#[allow(clippy::cast_precision_loss)]
fn cvt_double(p: &mut [u8; MAXSTRING], m: &Magic) -> i32 {
    let mut d = f64::from_bits(ne64(&p[..]));
    let mask = m.num_mask();
    if mask != 0 {
        let k = mask as f64;
        match m.mask_op() & FILE_OPS_MASK {
            FILE_OPADD => d += k,
            FILE_OPMINUS => d -= k,
            FILE_OPMULTIPLY => d *= k,
            FILE_OPDIVIDE => {
                if k == 0.0 {
                    return -1;
                }
                d /= k;
            }
            _ => {}
        }
    }
    p[..8].copy_from_slice(&d.to_bits().to_ne_bytes());
    0
}

/// `mconvert()`: byte order and the mask operation.  1 on success.
#[allow(clippy::too_many_lines)]
fn mconvert(ms: &mut MagicSet, m: &Magic, flip: i32) -> i32 {
    let mut p = ms.ms_value;
    let r = match cvt_flip(m.mtype(), flip) {
        FILE_BYTE => cvt_int(&mut p, m, 1),
        FILE_SHORT | FILE_MSDOSDATE | FILE_MSDOSTIME => cvt_int(&mut p, m, 2),
        FILE_LONG | FILE_DATE | FILE_LDATE => cvt_int(&mut p, m, 4),
        FILE_QUAD | FILE_QDATE | FILE_QLDATE | FILE_QWDATE | FILE_OFFSET => cvt_int(&mut p, m, 8),
        FILE_STRING | FILE_BESTRING16 | FILE_LESTRING16 | FILE_OCTAL => {
            // NUL terminate.
            ms.ms_value[MAXSTRING - 1] = 0;
            return 1;
        }
        FILE_PSTRING => {
            let sz = file_pstring_length_size(ms, m);
            if sz == FILE_BADSIZE {
                return 0;
            }
            let value = ms.ms_value;
            let mut len = file_pstring_get_length(ms, m, &value);
            if len == FILE_BADSIZE {
                return 0;
            }
            // The maximum length of the string.
            let max = MAXSTRING - sz;
            if len >= max {
                len = max;
            }
            ms.ms_value.copy_within(sz..sz + len, 0);
            ms.ms_value[len] = 0;
            return 1;
        }
        FILE_BESHORT | FILE_BEMSDOSDATE | FILE_BEMSDOSTIME => {
            let v = be16(&p);
            p[..2].copy_from_slice(&v.to_ne_bytes());
            cvt_int(&mut p, m, 2)
        }
        FILE_BELONG | FILE_BEDATE | FILE_BELDATE => {
            let v = be32(&p);
            p[..4].copy_from_slice(&v.to_ne_bytes());
            cvt_int(&mut p, m, 4)
        }
        FILE_BEQUAD | FILE_BEQDATE | FILE_BEQLDATE | FILE_BEQWDATE => {
            let v = be64(&p);
            p[..8].copy_from_slice(&v.to_ne_bytes());
            cvt_int(&mut p, m, 8)
        }
        FILE_LESHORT | FILE_LEMSDOSDATE | FILE_LEMSDOSTIME => {
            let v = le16(&p);
            p[..2].copy_from_slice(&v.to_ne_bytes());
            cvt_int(&mut p, m, 2)
        }
        FILE_LELONG | FILE_LEDATE | FILE_LELDATE => {
            let v = le32(&p);
            p[..4].copy_from_slice(&v.to_ne_bytes());
            cvt_int(&mut p, m, 4)
        }
        FILE_LEQUAD | FILE_LEQDATE | FILE_LEQLDATE | FILE_LEQWDATE => {
            let v = le64(&p);
            p[..8].copy_from_slice(&v.to_ne_bytes());
            cvt_int(&mut p, m, 8)
        }
        FILE_MELONG | FILE_MEDATE | FILE_MELDATE => {
            let v = me32(&p);
            p[..4].copy_from_slice(&v.to_ne_bytes());
            cvt_int(&mut p, m, 4)
        }
        FILE_FLOAT => cvt_float(&mut p, m),
        FILE_BEFLOAT => {
            let v = be32(&p);
            p[..4].copy_from_slice(&v.to_ne_bytes());
            cvt_float(&mut p, m)
        }
        FILE_LEFLOAT => {
            let v = le32(&p);
            p[..4].copy_from_slice(&v.to_ne_bytes());
            cvt_float(&mut p, m)
        }
        FILE_DOUBLE => cvt_double(&mut p, m),
        FILE_BEDOUBLE => {
            let v = be64(&p);
            p[..8].copy_from_slice(&v.to_ne_bytes());
            cvt_double(&mut p, m)
        }
        FILE_LEDOUBLE => {
            let v = le64(&p);
            p[..8].copy_from_slice(&v.to_ne_bytes());
            cvt_double(&mut p, m)
        }
        FILE_REGEX | FILE_SEARCH | FILE_DEFAULT | FILE_CLEAR | FILE_NAME | FILE_USE | FILE_DER
        | FILE_GUID | FILE_LEGUID | FILE_BEGUID => return 1,
        t => {
            magerror(ms, &format!("invalid type {t} in mconvert()"));
            return 0;
        }
    };
    ms.ms_value = p;
    if r == -1 {
        magerror(ms, "zerodivide/overflow/underflow in mconvert()");
        return 0;
    }
    1
}

/// `mcopy()`: copies the value at `offset` of `s` into `ms_value`, or for
/// `search`/`regex`/`der` sets the region to look in.
fn mcopy(ms: &mut MagicSet, t: u8, indir: bool, s: &[u8], offset: u32, m: &Magic) -> i32 {
    let nbytes = s.len();
    let mut size = MAXSTRING;
    let mut offset = offset as usize;
    if !indir {
        match t {
            FILE_DER | FILE_SEARCH => {
                if offset > nbytes {
                    offset = nbytes;
                }
                ms.search_s = Some(offset);
                ms.search_s_len = nbytes - offset;
                ms.search_offset = offset;
                return 0;
            }
            FILE_REGEX => {
                if nbytes < offset {
                    ms.search_s_len = 0;
                    ms.search_s = None;
                    return 0;
                }
                let (linecnt, mut bytecnt) = if m.str_flags() & REGEX_LINE_COUNT != 0 {
                    let l = m.str_range() as usize;
                    (l, l.saturating_mul(80))
                } else {
                    (0, m.str_range() as usize)
                };
                if bytecnt == 0 || bytecnt > nbytes - offset {
                    bytecnt = nbytes - offset;
                }
                if bytecnt > usize::from(ms.regex_max) {
                    bytecnt = usize::from(ms.regex_max);
                }
                let buf = offset;
                let end = offset + bytecnt;
                let mut last = end;
                let mut lines = linecnt;
                let mut b = buf;
                while lines != 0 && b < end {
                    let c = b;
                    let found = s[b..end]
                        .iter()
                        .position(|&x| x == b'\n')
                        .or_else(|| s[c..end].iter().position(|&x| x == b'\r'));
                    let Some(rel) = found else { break };
                    b += rel;
                    if b + 1 < end && s[b] == b'\r' && s[b + 1] == b'\n' {
                        b += 1;
                    }
                    if b + 1 < end && s[b] == b'\n' {
                        b += 1;
                    }
                    last = b;
                    lines -= 1;
                    b += 1;
                }
                if lines != 0 {
                    last = end;
                }
                ms.search_s = Some(buf);
                ms.search_s_len = last - buf;
                ms.search_offset = offset;
                ms.search_rm_len = 0;
                return 0;
            }
            FILE_BESTRING16 | FILE_LESTRING16 => {
                // Check that offset is within range.
                if offset < nbytes {
                    let mut src = offset + usize::from(t == FILE_BESTRING16);
                    let mut dst = 0;
                    let edst = MAXSTRING - 1;
                    let p = &mut ms.ms_value;
                    while src < nbytes {
                        if dst < edst {
                            p[dst] = s[src];
                        } else {
                            break;
                        }
                        if p[dst] == 0 {
                            let next_nonzero = if t == FILE_BESTRING16 {
                                s[src - 1] != 0
                            } else {
                                src + 1 < nbytes && s[src + 1] != 0
                            };
                            if next_nonzero {
                                p[dst] = b' ';
                            }
                        }
                        src += 2;
                        dst += 1;
                    }
                    p[edst] = 0;
                    p[dst] = 0;
                    return 0;
                }
            }
            FILE_STRING | FILE_PSTRING => {
                let r = m.str_range() as usize;
                if r != 0 && r < MAXSTRING {
                    size = r;
                }
            }
            _ => {}
        }
    }

    if t == FILE_OFFSET {
        ms.ms_value = [0; MAXSTRING];
        ms.set_ms_q(offset as u64);
        return 0;
    }
    if offset >= nbytes {
        ms.ms_value = [0; MAXSTRING];
        return 0;
    }
    let n = (nbytes - offset).min(size);
    ms.ms_value[..n].copy_from_slice(&s[offset..offset + n]);
    // The usefulness of padding with zeroes eludes me, it might even
    // cause problems.
    ms.ms_value[n..].fill(0);
    0
}

/// `do_ops()`: the indirect offset `lhs` combined with `off`; `None`
/// when out of range.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn do_ops(m: &Magic, lhs: i64, off: i64) -> Option<u32> {
    const UINT_MAX: i64 = u32::MAX as i64;
    const INT_MIN: i64 = i32::MIN as i64;
    // On purpose not INTMAX_MAX.
    if lhs >= UINT_MAX || lhs <= INT_MIN || off >= UINT_MAX || off <= INT_MIN {
        return None;
    }
    let mut offset = if off != 0 {
        match m.in_op() & FILE_OPS_MASK {
            FILE_OPAND => lhs & off,
            FILE_OPOR => lhs | off,
            FILE_OPXOR => lhs ^ off,
            FILE_OPADD => lhs + off,
            FILE_OPMINUS => lhs - off,
            FILE_OPMULTIPLY => lhs.wrapping_mul(off),
            FILE_OPDIVIDE => lhs / off,
            _ => lhs % off,
        }
    } else {
        lhs
    };
    if m.in_op() & FILE_OPINVERSE != 0 {
        offset = !offset;
    }
    if offset >= UINT_MAX {
        return None;
    }
    Some(offset as u32)
}

/// `msetoffset()`: the entry's offset (`ms.offset`) and the buffer it is
/// read from (`bb`).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
fn msetoffset<'b>(
    ms: &mut MagicSet,
    m: &Magic,
    bb: &mut Buffer<'b>,
    b: &'b Buffer<'_>,
    o: usize,
    cont_level: usize,
) -> i32 {
    let normal = |ms: &mut MagicSet, bb: &mut Buffer<'b>, offset: i32| {
        *bb = Buffer::memory(b.fbuf);
        ms.offset = offset as u32;
        ms.eoffset = 0;
    };
    if m.flag() & OFFNEGATIVE != 0 {
        let offset = m.offset().wrapping_neg();
        if cont_level > 0 && m.flag() & (OFFADD | INDIROFFADD) != 0 {
            normal(ms, bb, offset);
            return 0;
        }
        if b.fill() == -1 {
            return -1;
        }
        if o != 0 {
            // Not yet!
            magerror(ms, &format!("non zero offset {o} at level {cont_level}"));
            return -1;
        }
        let mo = m.offset() as u32 as usize;
        if b.fd.is_none() {
            if mo > b.flen() {
                return -1;
            }
            *bb = Buffer::memory(b.fbuf);
            ms.offset = (b.flen() - mo) as u32;
        } else {
            if mo > b.elen() {
                return -1;
            }
            *bb = Buffer::memory(b.ebuf());
            ms.offset = (b.elen() - mo) as u32;
        }
        ms.eoffset = ms.offset;
    } else {
        let offset = m.offset();
        if m.flag() & OFFPOSITIVE != 0 || cont_level == 0 {
            normal(ms, bb, offset);
        } else {
            ms.offset = ms.eoffset.wrapping_add(offset as u32);
        }
    }
    0
}

/// `mget()`: reads the entry's value (following indirect offsets), and
/// runs `indirect`, `use` and `name` entries.  1 when the value was read.
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
fn mget(
    ms: &mut MagicSet,
    m: &Magic,
    b: &Buffer<'_>,
    bb: &Buffer<'_>,
    o: usize,
    cont_level: usize,
    mode: i32,
    text: i32,
    flip: i32,
    ctx: &mut Ctx,
    returnval: &mut i32,
    found_match: &mut i32,
) -> i32 {
    let mut offset = ms.offset;
    let s = bb.fbuf;
    let nbytes = s.len();
    let mut flip = flip;

    if ctx.indir_count >= ms.indir_max {
        file_error(
            ms,
            0,
            &format!("indirect count ({}) exceeded", ctx.indir_count),
        );
        return -1;
    }
    if ctx.name_count >= ms.name_max {
        file_error(
            ms,
            0,
            &format!("name use count ({}) exceeded", ctx.name_count),
        );
        return -1;
    }

    if mcopy(
        ms,
        m.mtype(),
        m.flag() & INDIR != 0,
        s,
        offset.wrapping_add(o as u32),
        m,
    ) == -1
    {
        return -1;
    }

    if m.flag() & INDIR != 0 {
        let mut off = i64::from(m.in_offset());
        let sgn = m.in_op() & FILE_OPSIGNED != 0;
        if m.in_op() & FILE_OPINDIRECT != 0 {
            let base = i64::from(offset) + off;
            if offset_oob(nbytes, base, 0) {
                return 0;
            }
            let hb = &s[base as usize..];
            match cvt_flip(m.in_type(), flip) {
                FILE_BYTE => {
                    if offset_oob(nbytes, base, 1) {
                        return 0;
                    }
                    off = sext(sgn, 8, u64::from(hb[0]));
                }
                FILE_SHORT => {
                    if offset_oob(nbytes, base, 2) {
                        return 0;
                    }
                    off = sext(sgn, 16, u64::from(ne16(hb)));
                }
                FILE_BESHORT => {
                    if offset_oob(nbytes, base, 2) {
                        return 0;
                    }
                    off = sext(sgn, 16, u64::from(be16(hb)));
                }
                FILE_LESHORT => {
                    if offset_oob(nbytes, base, 2) {
                        return 0;
                    }
                    off = sext(sgn, 16, u64::from(le16(hb)));
                }
                FILE_LONG => {
                    if offset_oob(nbytes, base, 4) {
                        return 0;
                    }
                    off = sext(sgn, 32, u64::from(ne32(hb)));
                }
                FILE_BELONG | FILE_BEID3 => {
                    if offset_oob(nbytes, base, 4) {
                        return 0;
                    }
                    off = sext(sgn, 32, u64::from(be32(hb)));
                }
                FILE_LEID3 | FILE_LELONG => {
                    if offset_oob(nbytes, base, 4) {
                        return 0;
                    }
                    off = sext(sgn, 32, u64::from(le32(hb)));
                }
                FILE_MELONG => {
                    if offset_oob(nbytes, base, 4) {
                        return 0;
                    }
                    off = sext(sgn, 32, u64::from(me32(hb)));
                }
                FILE_BEQUAD => {
                    if offset_oob(nbytes, base, 8) {
                        return 0;
                    }
                    off = sext(sgn, 64, be64(hb));
                }
                FILE_LEQUAD => {
                    if offset_oob(nbytes, base, 8) {
                        return 0;
                    }
                    off = sext(sgn, 64, le64(hb));
                }
                FILE_OCTAL => {
                    if offset_oob(nbytes, i64::from(offset), usize::from(m.vallen())) {
                        return 0;
                    }
                    off = sext(sgn, 64, super::cstd::strtoull_radix(&ms.ms_value, 0, 8).0);
                }
                _ => return 0,
            }
        }
        let p = ms.ms_value;
        let in_type = cvt_flip(m.in_type(), flip);
        let at_off = i64::from(offset);
        let (need, lhs): (usize, i64) = match in_type {
            FILE_BYTE => (1, sext(sgn, 8, u64::from(p[0]))),
            FILE_BESHORT => (2, sext(sgn, 16, u64::from(be16(&p)))),
            FILE_LESHORT => (2, sext(sgn, 16, u64::from(le16(&p)))),
            FILE_SHORT => (2, sext(sgn, 16, u64::from(ne16(&p)))),
            FILE_BELONG | FILE_BEID3 => {
                let mut lhs = u64::from(be32(&p));
                if in_type == FILE_BEID3 {
                    lhs = u64::from(cvt_id3(lhs as u32));
                }
                (4, sext(sgn, 32, lhs))
            }
            FILE_LELONG | FILE_LEID3 => {
                let mut lhs = u64::from(le32(&p));
                if in_type == FILE_LEID3 {
                    lhs = u64::from(cvt_id3(lhs as u32));
                }
                (4, sext(sgn, 32, lhs))
            }
            FILE_MELONG => (4, sext(sgn, 32, u64::from(me32(&p)))),
            FILE_LONG => (4, sext(sgn, 32, u64::from(ne32(&p)))),
            FILE_LEQUAD => (8, sext(sgn, 64, le64(&p))),
            FILE_BEQUAD => (8, sext(sgn, 64, be64(&p))),
            FILE_OCTAL => (
                usize::from(m.vallen()),
                sext(sgn, 64, super::cstd::strtoull_radix(&p, 0, 8).0),
            ),
            _ => return 0,
        };
        if offset_oob(nbytes, at_off, need) {
            return 0;
        }
        match do_ops(m, lhs, off) {
            Some(v) => offset = v,
            None => return 0,
        }

        if m.flag() & INDIROFFADD != 0 {
            if cont_level == 0 {
                return 0;
            }
            offset = offset.wrapping_add(ms.c[cont_level - 1].off as u32);
            if offset == 0 {
                return 0;
            }
        }
        if mcopy(ms, m.mtype(), false, s, offset, m) == -1 {
            return -1;
        }
        ms.offset = offset;
    }

    // Verify we have enough data to match magic type.
    let off64 = i64::from(offset);
    match m.mtype() {
        FILE_BYTE => {
            if offset_oob(nbytes, off64, 1) {
                return 0;
            }
        }
        FILE_SHORT | FILE_BESHORT | FILE_LESHORT => {
            if offset_oob(nbytes, off64, 2) {
                return 0;
            }
        }
        FILE_LONG | FILE_BELONG | FILE_LELONG | FILE_MELONG | FILE_DATE | FILE_BEDATE
        | FILE_LEDATE | FILE_MEDATE | FILE_LDATE | FILE_BELDATE | FILE_LELDATE | FILE_MELDATE
        | FILE_FLOAT | FILE_BEFLOAT | FILE_LEFLOAT => {
            if offset_oob(nbytes, off64, 4) {
                return 0;
            }
        }
        FILE_DOUBLE | FILE_BEDOUBLE | FILE_LEDOUBLE => {
            if offset_oob(nbytes, off64, 8) {
                return 0;
            }
        }
        FILE_LEGUID | FILE_BEGUID | FILE_GUID => {
            if offset_oob(nbytes, off64, 16) {
                return 0;
            }
        }
        FILE_STRING | FILE_PSTRING | FILE_SEARCH | FILE_OCTAL => {
            if offset_oob(nbytes, off64, usize::from(m.vallen())) {
                return 0;
            }
        }
        FILE_REGEX => {
            if nbytes < offset as usize {
                return 0;
            }
        }
        FILE_INDIRECT => {
            if m.str_flags() & INDIRECT_RELATIVE != 0 {
                offset = offset.wrapping_add(o as u32);
            }
            if offset == 0 {
                return 0;
            }
            if nbytes < offset as usize {
                return 0;
            }
            let Some(pb) = file_push_buffer(ms) else {
                return -1;
            };
            ctx.indir_count += 1;
            let sbb = b.sub(&s[offset as usize..]);
            let mut rv = -1;
            let lists = ms.mlist[0].clone().unwrap_or_default();
            for mlp in &lists {
                let mut rvl = 0;
                let mut fml = 0;
                rv = match_(
                    ms,
                    mlp.magic(),
                    &sbb,
                    0,
                    i32::from(BINTEST),
                    text,
                    0,
                    ctx,
                    &mut rvl,
                    &mut fml,
                );
                if rv != 0 {
                    break;
                }
            }
            drop(sbb);
            let rbuf = file_pop_buffer(ms, pb);
            if rbuf.is_none() && ms.event_flags & EVENT_HAD_ERR != 0 {
                return -1;
            }
            if rv == 1 {
                if ms.flags & MAGIC_NODESC == 0
                    && file_printf(ms, m.desc(), &[Arg::Int(i64::from(offset))]) == -1
                {
                    return -1;
                }
                let arg = match rbuf.as_deref() {
                    Some(r) => Arg::Str(r),
                    None => Arg::Int(0),
                };
                if file_printf(ms, b"%s", &[arg]) == -1 {
                    return -1;
                }
            }
            return rv;
        }
        FILE_USE => {
            if nbytes < offset as usize {
                return 0;
            }
            let mut name = m.value_s();
            if name.first() == Some(&b'^') {
                name = &name[1..];
                flip = i32::from(flip == 0);
            }
            let Some(ml) = file_magicfind(ms, name) else {
                file_error(
                    ms,
                    0,
                    &format!("cannot find entry `{}'", php_runtime::message::text(name)),
                );
                return -1;
            };
            let saved = ms.c.clone();

            let oneed_separator = ctx.need_separator;
            if m.flag() & NOSPACE != 0 {
                ctx.need_separator = 0;
            }

            let mut nfound_match = 0;
            ctx.name_count += 1;
            let eoffset = ms.eoffset;
            let rv = match_(
                ms,
                ml.magic(),
                b,
                (offset as usize).wrapping_add(o),
                mode,
                text,
                flip,
                ctx,
                returnval,
                &mut nfound_match,
            );
            ms.set_ms_q(nfound_match as u64);
            ctx.name_count -= 1;
            *found_match |= nfound_match;

            ms.c = saved;

            if rv != 1 {
                ctx.need_separator = oneed_separator;
            }
            ms.offset = offset;
            ms.eoffset = eoffset;
            return if rv != 0 { rv } else { *found_match };
        }
        FILE_NAME => {
            if ms.flags & MAGIC_NODESC != 0 {
                return 1;
            }
            if file_puts(ms, m.desc()) == -1 {
                return -1;
            }
            return 1;
        }
        _ => {}
    }
    if mconvert(ms, m, flip) == 0 {
        return 0;
    }
    1
}

fn islower(c: u8) -> bool {
    c.is_ascii_lowercase()
}
fn isupper(c: u8) -> bool {
    c.is_ascii_uppercase()
}

/// `file_strncmp()`: `strncmp()` of the pattern `a` against the data `b`
/// under the string flags (`b` reads as NUL past its end).
#[allow(clippy::cast_sign_loss)]
fn file_strncmp(a: &[u8], b: &[u8], len: usize, maxlen: usize, flags: u32) -> u64 {
    let ws = flags & (STRING_COMPACT_WHITESPACE | STRING_COMPACT_OPTIONAL_WHITESPACE);
    let eb = if ws != 0 { maxlen } else { len };
    let diff = |x: u8, y: u8| (i64::from(x) - i64::from(y)) as u64;
    let mut v: u64 = 0;
    let mut len = len + 1;
    let (mut ia, mut ib) = (0usize, 0usize);
    if flags == 0 {
        // Normal string: do it fast.
        loop {
            len -= 1;
            if len == 0 {
                break;
            }
            v = diff(at(b, ib), at(a, ia));
            ib += 1;
            ia += 1;
            if v != 0 {
                break;
            }
        }
    } else {
        // Combine the others.
        loop {
            len -= 1;
            if len == 0 {
                break;
            }
            if ib >= eb {
                v = 1;
                break;
            }
            let ca = at(a, ia);
            if flags & STRING_IGNORE_LOWERCASE != 0 && islower(ca) {
                v = diff(at(b, ib).to_ascii_lowercase(), ca);
                ib += 1;
                ia += 1;
                if v != 0 {
                    break;
                }
            } else if flags & STRING_IGNORE_UPPERCASE != 0 && isupper(ca) {
                v = diff(at(b, ib).to_ascii_uppercase(), ca);
                ib += 1;
                ia += 1;
                if v != 0 {
                    break;
                }
            } else if flags & STRING_COMPACT_WHITESPACE != 0 && isspace(ca) {
                let mut i = 0u32;
                ia += 1;
                let cb = at(b, ib);
                ib += 1;
                if isspace(cb) {
                    if !isspace(at(a, ia)) {
                        while i < 2048 && ib < eb && isspace(at(b, ib)) {
                            i += 1;
                            ib += 1;
                        }
                    }
                } else {
                    v = 1;
                    break;
                }
            } else if flags & STRING_COMPACT_OPTIONAL_WHITESPACE != 0 && isspace(ca) {
                ia += 1;
                while ib < eb && isspace(at(b, ib)) {
                    ib += 1;
                }
            } else {
                v = diff(at(b, ib), ca);
                ib += 1;
                ia += 1;
                if v != 0 {
                    break;
                }
            }
        }
        if len == 0 && v == 0 && flags & STRING_FULL_WORD != 0 {
            let cb = at(b, ib);
            if cb != 0 && !isspace(cb) {
                v = 1;
            }
        }
    }
    v
}

/// `magiccheck()`: whether the value read matches.  `s` is the buffer
/// `search.s` points into.
#[allow(clippy::too_many_lines, clippy::cast_possible_wrap, clippy::float_cmp)]
fn magiccheck(ms: &mut MagicSet, m: &Magic, s: &[u8]) -> i32 {
    let mut l = m.value_q();
    let p = ms.ms_value;
    let v: u64 = match m.mtype() {
        FILE_BYTE => u64::from(p[0]),
        FILE_SHORT | FILE_BESHORT | FILE_LESHORT | FILE_MSDOSDATE | FILE_LEMSDOSDATE
        | FILE_BEMSDOSDATE | FILE_MSDOSTIME | FILE_LEMSDOSTIME | FILE_BEMSDOSTIME => {
            u64::from(ne16(&p))
        }
        FILE_LONG | FILE_BELONG | FILE_LELONG | FILE_MELONG | FILE_DATE | FILE_BEDATE
        | FILE_LEDATE | FILE_MEDATE | FILE_LDATE | FILE_BELDATE | FILE_LELDATE | FILE_MELDATE => {
            u64::from(ne32(&p))
        }
        FILE_QUAD | FILE_LEQUAD | FILE_BEQUAD | FILE_QDATE | FILE_BEQDATE | FILE_LEQDATE
        | FILE_QLDATE | FILE_BEQLDATE | FILE_LEQLDATE | FILE_QWDATE | FILE_BEQWDATE
        | FILE_LEQWDATE | FILE_OFFSET => ne64(&p),
        FILE_FLOAT | FILE_BEFLOAT | FILE_LEFLOAT => {
            let fl = m.value_f();
            let fv = f32::from_bits(ne32(&p));
            let unordered = fl.is_nan() || fv.is_nan();
            return match m.reln() {
                b'x' => 1,
                b'!' => i32::from(unordered || fv != fl),
                b'=' => i32::from(!unordered && fv == fl),
                b'>' => i32::from(fv > fl),
                b'<' => i32::from(fv < fl),
                r => {
                    magerror(
                        ms,
                        &format!(
                            "cannot happen with float: invalid relation `{}'",
                            char::from(r)
                        ),
                    );
                    -1
                }
            };
        }
        FILE_DOUBLE | FILE_BEDOUBLE | FILE_LEDOUBLE => {
            let dl = m.value_d();
            let dv = f64::from_bits(ne64(&p));
            let unordered = dl.is_nan() || dv.is_nan();
            return match m.reln() {
                b'x' => 1,
                b'!' => i32::from(unordered || dv != dl),
                b'=' => i32::from(!unordered && dv == dl),
                b'>' => i32::from(dv > dl),
                b'<' => i32::from(dv < dl),
                r => {
                    magerror(
                        ms,
                        &format!(
                            "cannot happen with double: invalid relation `{}'",
                            char::from(r)
                        ),
                    );
                    -1
                }
            };
        }
        FILE_DEFAULT | FILE_CLEAR => {
            l = 0;
            0
        }
        FILE_STRING | FILE_PSTRING | FILE_OCTAL => {
            l = 0;
            file_strncmp(
                m.value(),
                &p,
                usize::from(m.vallen()),
                MAXSTRING,
                m.str_flags(),
            )
        }
        FILE_BESTRING16 | FILE_LESTRING16 => {
            l = 0;
            // file_strncmp16(): the flags are not supported.
            file_strncmp(m.value(), &p, usize::from(m.vallen()), MAXSTRING, 0)
        }
        FILE_SEARCH => {
            // Search ms->search.s for the string m->value.s.
            let Some(start) = ms.search_s else { return 0 };
            let slen = usize::from(m.vallen()).min(MAXSTRING);
            l = 0;
            let hay = &s[start.min(s.len())..];
            let s_len = ms.search_s_len.min(hay.len());
            let mut v = 0;
            if slen > 0 && m.str_flags() == 0 {
                let range = m.str_range() as usize;
                let mut idx = range + slen;
                if range == 0 || s_len < idx {
                    idx = s_len;
                }
                let needle = &m.value()[..slen];
                match php_memnstr(&hay[..idx], needle) {
                    None => v = 1,
                    Some(idx) => {
                        ms.search_offset += idx;
                        ms.search_rm_len = ms.search_s_len - idx;
                    }
                }
            } else {
                let range = m.str_range() as usize;
                let mut idx = 0;
                while range == 0 || idx < range {
                    if slen + idx > s_len {
                        v = 1;
                        break;
                    }
                    v = file_strncmp(
                        m.value(),
                        &hay[idx..s_len],
                        slen,
                        s_len - idx,
                        m.str_flags(),
                    );
                    if v == 0 {
                        // Found match.
                        ms.search_offset += idx;
                        ms.search_rm_len = ms.search_s_len - idx;
                        break;
                    }
                    idx += 1;
                }
            }
            v
        }
        FILE_REGEX => {
            l = 0;
            let caseless = m.str_flags() & STRING_IGNORE_CASE != 0;
            let pat = &m.value()[..usize::from(m.vallen()).min(MAXSTRING)];
            let Some(re) = super::regex::compile(ms, pat, caseless, true) else {
                return -1;
            };
            let start = ms.search_s.unwrap_or(0).min(s.len());
            let end = start.saturating_add(ms.search_s_len).min(s.len());
            let haystack = if ms.search_s.is_some() {
                &s[start..end]
            } else {
                &[][..]
            };
            match super::regex::search(&re, haystack) {
                Err(_) => return -1,
                Ok(Some((mstart, mlen))) => {
                    if let Some(st) = ms.search_s.as_mut() {
                        *st += mstart;
                    }
                    ms.search_offset += mstart;
                    ms.search_rm_len = mlen;
                    0
                }
                Ok(None) => 1,
            }
        }
        FILE_USE => return i32::from(ms.ms_q() != 0),
        FILE_NAME | FILE_INDIRECT => return 1,
        FILE_DER => {
            let matched = super::der::der_cmp(ms, m, s);
            if matched == -1 {
                return 0;
            }
            return matched;
        }
        FILE_BEGUID | FILE_LEGUID | FILE_GUID => {
            l = 0;
            match m.value()[..16].cmp(&p[..16]) {
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Less => u64::MAX,
                std::cmp::Ordering::Greater => 1,
            }
        }
        t => {
            magerror(ms, &format!("invalid type {t} in magiccheck()"));
            return -1;
        }
    };

    let v = file_signextend(ms, m, v);

    match m.reln() {
        b'x' => 1,
        b'!' => i32::from(v != l),
        b'=' => i32::from(v == l),
        b'>' => {
            if m.flag() & UNSIGNED != 0 {
                i32::from(v > l)
            } else {
                i32::from((v as i64) > (l as i64))
            }
        }
        b'<' => {
            if m.flag() & UNSIGNED != 0 {
                i32::from(v < l)
            } else {
                i32::from((v as i64) < (l as i64))
            }
        }
        b'&' => i32::from(v & l == l),
        b'^' => i32::from(v & l != l),
        r => {
            magerror(
                ms,
                &format!("cannot happen: invalid relation `{}'", char::from(r)),
            );
            -1
        }
    }
}

/// `php_memnstr()`: the first occurrence of `needle` in `hay`.
fn php_memnstr(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let n = needle.len();
    if n == 0 || n > hay.len() {
        return None;
    }
    let last = hay.len() - n;
    let mut i = 0;
    while i <= last {
        let r = hay[i..=last].iter().position(|&c| c == needle[0])?;
        i += r;
        if &hay[i..i + n] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// `handle_annotation()`: prints the Apple type, extension or MIME type
/// of a match when one of those was asked for.
fn handle_annotation(ms: &mut MagicSet, m: &Magic, firstline: i32) -> i32 {
    if ms.flags & MAGIC_APPLE != 0 && m.apple()[0] != 0 {
        if firstline == 0 && ms.flags & MAGIC_CONTINUE == 0 {
            return 1;
        }
        if print_sep(ms, firstline) == -1 {
            return -1;
        }
        let apple = m.apple();
        if file_printf(ms, b"%.8s", &[Arg::Str(&apple[..apple.len().min(8)])]) == -1 {
            return -1;
        }
        return 1;
    }
    if ms.flags & MAGIC_EXTENSION != 0 && !m.ext().is_empty() {
        if firstline == 0 && ms.flags & MAGIC_CONTINUE == 0 {
            return 1;
        }
        if print_sep(ms, firstline) == -1 {
            return -1;
        }
        if file_puts(ms, m.ext()) == -1 {
            return -1;
        }
        return 1;
    }
    if ms.flags & MAGIC_MIME_TYPE != 0 && !m.mimetype().is_empty() {
        if firstline == 0 && ms.flags & MAGIC_CONTINUE == 0 {
            return 1;
        }
        if print_sep(ms, firstline) == -1 {
            return -1;
        }
        let p = varexpand(ms, 1024, m.mimetype()).unwrap_or_else(|| m.mimetype().to_vec());
        if file_puts(ms, &p) == -1 {
            return -1;
        }
        return 1;
    }
    0
}

/// `print_sep()`.
fn print_sep(ms: &mut MagicSet, firstline: i32) -> i32 {
    if firstline != 0 {
        return 0;
    }
    // We found another match: put a newline and '-' to do some simple
    // formatting.
    file_separator(ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strncmp_flags() {
        assert_eq!(file_strncmp(b"abc", b"abc", 3, 3, 0), 0);
        assert_ne!(file_strncmp(b"abc", b"abd", 3, 3, 0), 0);
        assert_eq!(
            file_strncmp(b"abc", b"ABC", 3, 3, STRING_IGNORE_LOWERCASE),
            0
        );
        assert_eq!(
            file_strncmp(b"a b", b"a   b", 3, 5, STRING_COMPACT_WHITESPACE),
            0
        );
        // Optional whitespace is skipped where the pattern has it.
        assert_eq!(
            file_strncmp(b"a b", b"ab", 3, 2, STRING_COMPACT_OPTIONAL_WHITESPACE),
            0
        );
        assert_eq!(
            file_strncmp(b"a b", b"a  b", 3, 4, STRING_COMPACT_OPTIONAL_WHITESPACE),
            0
        );
        // Otherwise the difference is C's `*b - *a`, as a uint64_t.
        assert_eq!(
            file_strncmp(b"ab", b"a b", 2, 3, STRING_COMPACT_OPTIONAL_WHITESPACE),
            0u64.wrapping_sub(66)
        );
        assert_eq!(file_strncmp(b"ab", b"abc", 2, 3, STRING_FULL_WORD), 1);
        assert_eq!(file_strncmp(b"ab", b"ab c", 2, 4, STRING_FULL_WORD), 0);
    }

    #[test]
    fn oob() {
        assert!(offset_oob(10, -1, 0));
        assert!(offset_oob(10, 11, 0));
        assert!(!offset_oob(10, 10, 0));
        assert!(offset_oob(10, 8, 4));
        assert!(!offset_oob(10, 6, 4));
    }

    #[test]
    fn id3() {
        assert_eq!(cvt_id3(0x0000_0101), 0x81);
    }
}
