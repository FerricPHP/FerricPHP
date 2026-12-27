// Copyright (c) Christos Zoulas 2003.
// All Rights Reserved.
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
// Derived from php-src ext/fileinfo/libmagic/funcs.c (file 5.48, the copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause

//! `funcs.c`: the output buffer (`file_printf`, with the conversions of
//! PHP's `spprintf()`, `main/spprintf.c`, which libmagic's `vspprintf()`
//! uses), errors and warnings, `file_buffer()` (the order of the tests),
//! `file_getbuffer()`, GUIDs and `file_replace()`.

use std::path::Path;

use super::cstd::{isdigit, isprint};
use super::file::{cstr, LevelInfo, MagicSet, BINTEST, EVENT_HAD_ERR};
use super::{
    buffer::Buffer, MAGIC_APPLE, MAGIC_CONTINUE, MAGIC_EXTENSION, MAGIC_MIME, MAGIC_MIME_ENCODING,
    MAGIC_MIME_TYPE, MAGIC_NO_CHECK_CDF, MAGIC_NO_CHECK_CSV, MAGIC_NO_CHECK_ENCODING,
    MAGIC_NO_CHECK_JSON, MAGIC_NO_CHECK_SIMH, MAGIC_NO_CHECK_SOFT, MAGIC_NO_CHECK_TAR,
    MAGIC_NO_CHECK_TEXT, MAGIC_RAW,
};
use crate::Warning;

/// A path from bytes.
pub(crate) fn as_path(b: &[u8]) -> &Path {
    use std::os::unix::ffi::OsStrExt;
    Path::new(std::ffi::OsStr::from_bytes(b))
}

/// One `printf` argument, carried at full width; the conversion narrows it
/// as C's `va_arg` with that conversion's type would.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Arg<'a> {
    /// Any integer (signed or unsigned bits).
    Int(i64),
    /// A `double`.
    Double(f64),
    /// A C string (read up to its NUL).
    Str(&'a [u8]),
}

/// `xbuf_format_converter()` of `main/spprintf.c`, for the conversions
/// libmagic uses.
#[allow(clippy::too_many_lines)]
pub(crate) fn spprintf(fmt: &[u8], args: &[Arg<'_>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(fmt.len() + 16);
    let mut ai = 0usize;
    let mut next = || {
        let a = args.get(ai).copied();
        ai += 1;
        a
    };
    let at = |i: usize| fmt.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while i < fmt.len() && fmt[i] != 0 {
        if fmt[i] != b'%' {
            out.push(fmt[i]);
            i += 1;
            continue;
        }
        i += 1;
        let mut left = false;
        let mut print_sign = false;
        let mut alternate = false;
        let mut print_blank = false;
        let mut pad = b' ';
        let mut prefix: u8 = 0;
        let mut min_width = 0usize;
        let mut adjust_width = false;
        let mut precision = 0usize;
        let mut adjust_precision = false;
        if at(i) < 0x80 && !at(i).is_ascii_lowercase() {
            loop {
                match at(i) {
                    b'-' => left = true,
                    b'+' => print_sign = true,
                    b'#' => alternate = true,
                    b' ' => print_blank = true,
                    b'0' => pad = b'0',
                    _ => break,
                }
                i += 1;
            }
            if isdigit(at(i)) {
                while isdigit(at(i)) {
                    min_width = min_width
                        .saturating_mul(10)
                        .saturating_add(usize::from(at(i) - b'0'));
                    i += 1;
                }
                adjust_width = true;
            }
            if at(i) == b'.' {
                adjust_precision = true;
                i += 1;
                while isdigit(at(i)) {
                    precision = precision
                        .saturating_mul(10)
                        .saturating_add(usize::from(at(i) - b'0'));
                    i += 1;
                }
            }
        }
        // Length modifier: 0 std, 1 long, 2 long long / intmax / size.
        let mut wide = false;
        let mut long_double = false;
        match at(i) {
            b'L' => {
                i += 1;
                long_double = true;
            }
            b'l' => {
                i += 1;
                if at(i) == b'l' {
                    i += 1;
                }
                wide = true;
            }
            b'z' | b'j' | b't' => {
                i += 1;
                wide = true;
            }
            b'h' => {
                i += 1;
                if at(i) == b'h' {
                    i += 1;
                }
            }
            _ => {}
        }
        let conv = at(i);
        let int_arg = |a: Option<Arg<'_>>| match a {
            Some(Arg::Int(v)) => v,
            #[allow(clippy::cast_possible_truncation)]
            Some(Arg::Double(d)) => d as i64,
            _ => 0,
        };
        let mut s: Vec<u8>;
        match conv {
            b'd' | b'i' | b'u' => {
                let raw = int_arg(next());
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let (neg, mag): (bool, u64) = if conv == b'u' {
                    let v = if wide {
                        raw as u64
                    } else {
                        u64::from(raw as u32)
                    };
                    (false, v)
                } else {
                    let v = if wide { raw } else { i64::from(raw as i32) };
                    (v < 0, v.unsigned_abs())
                };
                s = mag.to_string().into_bytes();
                if adjust_precision {
                    while s.len() < precision {
                        s.insert(0, b'0');
                    }
                }
                if conv != b'u' {
                    if neg {
                        prefix = b'-';
                    } else if print_sign {
                        prefix = b'+';
                    } else if print_blank {
                        prefix = b' ';
                    }
                }
            }
            b'o' | b'x' | b'X' => {
                let raw = int_arg(next());
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let v = if wide {
                    raw as u64
                } else {
                    u64::from(raw as u32)
                };
                s = match conv {
                    b'o' => format!("{v:o}").into_bytes(),
                    b'x' => format!("{v:x}").into_bytes(),
                    _ => format!("{v:X}").into_bytes(),
                };
                if adjust_precision {
                    while s.len() < precision {
                        s.insert(0, b'0');
                    }
                }
                if alternate {
                    if conv == b'o' {
                        if s[0] != b'0' {
                            s.insert(0, b'0');
                        }
                    } else if v != 0 {
                        s.splice(0..0, [b'0', conv]);
                    }
                }
            }
            b's' => {
                s = match next() {
                    Some(Arg::Str(b)) => {
                        let b = cstr(b);
                        let n = if adjust_precision {
                            b.len().min(precision)
                        } else {
                            b.len()
                        };
                        b[..n].to_vec()
                    }
                    _ => b"(null)".to_vec(),
                };
                pad = b' ';
            }
            b'f' | b'F' | b'e' | b'E' => {
                let d = match next() {
                    Some(Arg::Double(d)) => d,
                    #[allow(clippy::cast_precision_loss)]
                    Some(Arg::Int(v)) => v as f64,
                    _ => 0.0,
                };
                if wide && !long_double {
                    s = vec![b'%', conv];
                } else if d.is_nan() {
                    s = b"nan".to_vec();
                } else if d.is_infinite() {
                    s = b"inf".to_vec();
                } else {
                    let p = if adjust_precision { precision } else { 6 };
                    let f = if conv == b'f' { b'F' } else { conv };
                    let (txt, neg) = php_support::fmt::php_conv_fp(
                        f,
                        d,
                        alternate,
                        i32::try_from(p).unwrap_or(i32::MAX),
                        b'.',
                    );
                    s = txt.into_bytes();
                    if neg {
                        prefix = b'-';
                    } else if print_sign {
                        prefix = b'+';
                    } else if print_blank {
                        prefix = b' ';
                    }
                }
            }
            b'g' | b'G' | b'k' | b'H' => {
                let d = match next() {
                    Some(Arg::Double(d)) => d,
                    #[allow(clippy::cast_precision_loss)]
                    Some(Arg::Int(v)) => v as f64,
                    _ => 0.0,
                };
                if d.is_nan() {
                    s = b"NAN".to_vec();
                } else if d.is_infinite() {
                    s = if d > 0.0 {
                        b"INF".to_vec()
                    } else {
                        b"-INF".to_vec()
                    };
                } else {
                    let p = if !adjust_precision {
                        6
                    } else if precision == 0 {
                        1
                    } else {
                        precision
                    };
                    let e = if matches!(conv, b'G' | b'H') {
                        b'E'
                    } else {
                        b'e'
                    };
                    let g = php_support::fmt::zend_gcvt(
                        d,
                        i32::try_from(p).unwrap_or(i32::MAX),
                        b'.',
                        e,
                    );
                    s = g.into_bytes();
                    if s.first() == Some(&b'-') {
                        prefix = b'-';
                        s.remove(0);
                    } else if print_sign {
                        prefix = b'+';
                    } else if print_blank {
                        prefix = b' ';
                    }
                    if alternate && !s.contains(&b'.') {
                        s.push(b'.');
                    }
                }
            }
            b'c' => {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let c = int_arg(next()) as u8;
                s = vec![c];
                pad = b' ';
            }
            b'%' => {
                s = vec![b'%'];
                pad = b' ';
            }
            0 => continue,
            other => {
                s = vec![b'%', other];
                pad = b' ';
            }
        }
        if prefix != 0 {
            s.insert(0, prefix);
        }
        let mut s_len = s.len();
        let mut start = 0;
        if adjust_width && !left && min_width > s_len {
            let mut width = min_width;
            if pad == b'0' && prefix != 0 {
                out.push(s[0]);
                start = 1;
                s_len -= 1;
                width -= 1;
            }
            out.extend(std::iter::repeat_n(pad, width - s_len));
        }
        out.extend_from_slice(&s[start..]);
        if adjust_width && left && min_width > s_len {
            out.extend(std::iter::repeat_n(pad, min_width - s_len));
        }
        i += 1;
    }
    out
}

/// `file_checkfield()`.
fn file_checkfield(p: &[u8], i: &mut usize, what: &str) -> Result<(), String> {
    let mut fw = 0u32;
    while isdigit(p.get(*i).copied().unwrap_or(0)) {
        fw = fw * 10 + u32::from(p[*i] - b'0');
        *i += 1;
        if fw > 1024 {
            break;
        }
    }
    if fw < 1024 {
        Ok(())
    } else {
        Err(format!("field {what} too large: {fw}"))
    }
}

/// `file_checkfmt()`: rejects formats a magic description must not use.
pub(crate) fn file_checkfmt(fmt: &[u8]) -> Result<(), String> {
    let at = |i: usize| fmt.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while at(i) != 0 {
        if at(i) != b'%' {
            i += 1;
            continue;
        }
        i += 1;
        if at(i) == b'%' {
            i += 1;
            continue;
        }
        if at(i) == 0 {
            return Err("incomplete % format".into());
        }
        while at(i) != 0 && b"#0.'+- ".contains(&at(i)) {
            i += 1;
        }
        if at(i) == b'*' {
            return Err("* not allowed in format".into());
        }
        file_checkfield(fmt, &mut i, "width")?;
        if at(i) == b'.' {
            i += 1;
            file_checkfield(fmt, &mut i, "precision")?;
        }
        if !at(i).is_ascii_alphabetic() {
            return Err(format!(
                "bad format char: {}",
                super::apprentice::char_of(at(i))
            ));
        }
        i += 1;
    }
    Ok(())
}

/// `file_clearbuf()`.
fn file_clearbuf(ms: &mut MagicSet) {
    ms.obuf = None;
}

/// `file_printf()`: appends to the output buffer.
pub(crate) fn file_printf(ms: &mut MagicSet, fmt: &[u8], args: &[Arg<'_>]) -> i32 {
    if ms.event_flags & EVENT_HAD_ERR != 0 {
        return 0;
    }
    if let Err(msg) = file_checkfmt(fmt) {
        file_clearbuf(ms);
        file_error(
            ms,
            0,
            &format!(
                "Bad magic format `{}' ({msg})",
                php_runtime::message::text(cstr(fmt))
            ),
        );
        return -1;
    }
    let buf = spprintf(fmt, args);
    let blen = ms.obuf.as_ref().map_or(0, Vec::len);
    if buf.len() > 1024 || buf.len() + blen > 1024 * 1024 {
        file_clearbuf(ms);
        file_error(
            ms,
            0,
            &format!("Output buffer space exceeded {}+{blen}", buf.len()),
        );
        return -1;
    }
    match ms.obuf.as_mut() {
        // `spprintf("%s%s")` stops at a NUL in the old text.
        Some(o) => {
            let keep = cstr(o).len();
            o.truncate(keep);
            o.extend_from_slice(&buf);
        }
        None => ms.obuf = Some(buf),
    }
    0
}

/// `file_printf(ms, "%s", s)`.
pub(crate) fn file_puts(ms: &mut MagicSet, s: &[u8]) -> i32 {
    file_printf(ms, b"%s", &[Arg::Str(s)])
}

/// `file_error_core()`.
fn file_error_core(ms: &mut MagicSet, error: i32, msg: &str, lineno: usize) {
    if ms.event_flags & EVENT_HAD_ERR != 0 {
        return;
    }
    if lineno != 0 {
        file_clearbuf(ms);
        let _ = file_puts(ms, format!("line {lineno}:").as_bytes());
    }
    if ms.obuf.as_ref().is_some_and(|b| !cstr(b).is_empty()) {
        let _ = file_puts(ms, b" ");
    }
    let _ = file_puts(ms, msg.as_bytes());
    if error > 0 {
        let e = std::io::Error::from_raw_os_error(error);
        let _ = file_puts(ms, format!(" ({})", crate::strerror(&e)).as_bytes());
    }
    ms.event_flags |= EVENT_HAD_ERR;
    ms.error = error;
}

/// `file_error()`.
pub(crate) fn file_error(ms: &mut MagicSet, error: i32, msg: &str) {
    file_error_core(ms, error, msg, 0);
}

/// `file_magerror()`: an error naming the magic-file line.
pub(crate) fn magerror(ms: &mut MagicSet, msg: &str) {
    let line = ms.line;
    file_error_core(ms, 0, msg, line);
}

/// `file_magwarn()`: PHP's libmagic raises these as `E_WARNING`s.
pub(crate) fn magwarn(ms: &mut MagicSet, msg: impl Into<String>) {
    ms.warnings.push(Warning::new(msg.into()));
}

const FILE_SEPARATOR: &[u8] = b"\n- ";

/// `file_separator()`.
pub(crate) fn file_separator(ms: &mut MagicSet) -> i32 {
    file_printf(ms, FILE_SEPARATOR, &[])
}

/// `trim_separator()`.
fn trim_separator(ms: &mut MagicSet) {
    let Some(o) = ms.obuf.as_mut() else { return };
    let l = cstr(o).len();
    if l < FILE_SEPARATOR.len() + 1 {
        return;
    }
    let l = l - FILE_SEPARATOR.len();
    if &o[l..l + FILE_SEPARATOR.len()] != FILE_SEPARATOR {
        return;
    }
    o.truncate(l);
}

/// `checkdone()`: whether to stop after a match (no `MAGIC_CONTINUE`).
fn checkdone(ms: &mut MagicSet, rv: &mut i32) -> bool {
    if ms.flags & MAGIC_CONTINUE == 0 {
        return true;
    }
    if file_separator(ms) == -1 {
        *rv = -1;
    }
    false
}

/// `file_default()`.
pub(crate) fn file_default(ms: &mut MagicSet, nb: usize) -> i32 {
    if ms.flags & MAGIC_MIME != 0 {
        if ms.flags & MAGIC_MIME_TYPE != 0 {
            let t: &[u8] = if nb != 0 { b"octet-stream" } else { b"x-empty" };
            if file_printf(ms, b"application/%s", &[Arg::Str(t)]) == -1 {
                return -1;
            }
        }
        return 1;
    }
    if ms.flags & MAGIC_APPLE != 0 {
        if file_puts(ms, b"UNKNUNKN") == -1 {
            return -1;
        }
        return 1;
    }
    if ms.flags & MAGIC_EXTENSION != 0 {
        if file_puts(ms, b"???") == -1 {
            return -1;
        }
        return 1;
    }
    0
}

/// `file_buffer()`: describes `b`.  1 found, 0 not, -1 error.
pub(crate) fn file_buffer(ms: &mut MagicSet, b: &Buffer<'_>) -> i32 {
    let nb = b.flen();
    let mut m = 0;
    let mut rv = 0;
    let mut looks_text = 0;
    let mut code: Option<&'static [u8]> = None;
    let mut code_mime: &'static [u8] = b"binary";
    let mut def: &'static [u8] = b"data";
    ms.mode = b.st_mode;

    'done: {
        'simple: {
            if nb == 0 {
                def = b"empty";
                break 'simple;
            } else if nb == 1 {
                def = b"very short file (no magic)";
                break 'simple;
            }
            let mut ftype = None;
            if ms.flags & MAGIC_NO_CHECK_ENCODING == 0 {
                let enc = super::encoding::file_encoding(ms, b);
                looks_text = enc.rv;
                code = enc.code;
                code_mime = enc.code_mime;
                ftype = enc.ftype;
            }
            let _ = ftype;
            if ms.flags & MAGIC_NO_CHECK_TAR == 0 {
                m = super::is_tar::file_is_tar(ms, b);
                if m != 0 && checkdone(ms, &mut rv) {
                    break 'done;
                }
            }
            if ms.flags & MAGIC_NO_CHECK_JSON == 0 {
                m = super::is_json::file_is_json(ms, b);
                if m != 0 && checkdone(ms, &mut rv) {
                    break 'done;
                }
            }
            if ms.flags & MAGIC_NO_CHECK_CSV == 0 {
                m = super::is_csv::file_is_csv(ms, b, looks_text, code);
                if m != 0 && checkdone(ms, &mut rv) {
                    break 'done;
                }
            }
            if ms.flags & MAGIC_NO_CHECK_SIMH == 0 {
                m = super::is_simh::file_is_simh(ms, b);
                if m != 0 && checkdone(ms, &mut rv) {
                    break 'done;
                }
            }
            if ms.flags & MAGIC_NO_CHECK_CDF == 0 {
                m = super::readcdf::file_trycdf(ms, b);
                if m != 0 && checkdone(ms, &mut rv) {
                    break 'done;
                }
            }
            if ms.flags & MAGIC_NO_CHECK_SOFT == 0 {
                m = super::softmagic::file_softmagic(ms, b, i32::from(BINTEST), looks_text);
                if m != 0 && checkdone(ms, &mut rv) {
                    break 'done;
                }
            }
            if ms.flags & MAGIC_NO_CHECK_TEXT == 0 {
                m = super::ascmagic::file_ascmagic(ms, b, looks_text);
                if m != 0 {
                    break 'done;
                }
            }
        }
        // simple: give up.
        if m == 0 {
            m = 1;
            rv = file_default(ms, nb);
            if rv == 0 && file_puts(ms, def) == -1 {
                rv = -1;
            }
        }
    }
    trim_separator(ms);
    if ms.flags & MAGIC_MIME_ENCODING != 0 {
        if ms.flags & MAGIC_MIME_TYPE != 0 && file_puts(ms, b"; charset=") == -1 {
            rv = -1;
        }
        if file_puts(ms, code_mime) == -1 {
            rv = -1;
        }
    }
    if rv != 0 {
        return rv;
    }
    m
}

/// `file_reset()`.
pub(crate) fn file_reset(ms: &mut MagicSet, checkloaded: bool) -> i32 {
    if checkloaded && ms.mlist[0].is_none() {
        file_error(ms, 0, "no magic files loaded");
        return -1;
    }
    file_clearbuf(ms);
    ms.pbuf = None;
    ms.event_flags &= !EVENT_HAD_ERR;
    ms.error = -1;
    0
}

/// `file_getbuffer()`: the result, with unprintable bytes as `\ooo`
/// (unless `MAGIC_RAW`).  PHP runs in the C `LC_CTYPE`, where `mbrtowc()`
/// takes only ASCII, so the plain `isprint()` loop decides.
pub(crate) fn file_getbuffer(ms: &mut MagicSet) -> Option<Vec<u8>> {
    if ms.event_flags & EVENT_HAD_ERR != 0 {
        return None;
    }
    let buf = cstr(ms.obuf.as_ref()?).to_vec();
    if ms.flags & MAGIC_RAW != 0 {
        return Some(buf);
    }
    let mut out = Vec::with_capacity(buf.len());
    for &c in &buf {
        if isprint(c) {
            out.push(c);
        } else {
            out.push(b'\\');
            out.push(((c >> 6) & 3) + b'0');
            out.push(((c >> 3) & 7) + b'0');
            out.push((c & 7) + b'0');
        }
    }
    ms.pbuf = Some(out.clone());
    Some(out)
}

/// `file_check_mem()`: grows the continuation-level table.
pub(crate) fn file_check_mem(ms: &mut MagicSet, level: usize) -> i32 {
    if level >= ms.c.len() {
        ms.c.resize(20 + level, LevelInfo::default());
    }
    ms.c[level].got_match = 0;
    0
}

/// `file_replace()`: `pat` → `rep` in the output buffer, by PCRE.
pub(crate) fn file_replace(ms: &mut MagicSet, pat: &[u8], rep: &[u8]) -> i32 {
    let Some(re) = super::regex::compile(ms, pat, false, true) else {
        return -1;
    };
    let Some(buf) = ms.obuf.as_ref() else {
        return 0;
    };
    let subject = cstr(buf).to_vec();
    match super::regex::replace(&re, &subject, rep) {
        Some((res, n)) => {
            ms.obuf = Some(res);
            i32::try_from(n).unwrap_or(i32::MAX)
        }
        None => -1,
    }
}

/// `file_pushbuf_t`: the output saved by [`file_push_buffer`].
#[derive(Debug)]
pub(crate) struct PushBuf {
    buf: Option<Vec<u8>>,
    offset: u32,
}

/// `file_push_buffer()`: starts a fresh output buffer.
pub(crate) fn file_push_buffer(ms: &mut MagicSet) -> Option<PushBuf> {
    if ms.event_flags & EVENT_HAD_ERR != 0 {
        return None;
    }
    let pb = PushBuf {
        buf: ms.obuf.take(),
        offset: ms.offset,
    };
    ms.offset = 0;
    Some(pb)
}

/// `file_pop_buffer()`: restores the saved output and returns what was
/// printed since (nothing after an error, which keeps its message).
pub(crate) fn file_pop_buffer(ms: &mut MagicSet, pb: PushBuf) -> Option<Vec<u8>> {
    if ms.event_flags & EVENT_HAD_ERR != 0 {
        return None;
    }
    let rbuf = std::mem::replace(&mut ms.obuf, pb.buf);
    ms.offset = pb.offset;
    rbuf
}

/// `file_printable()`: `str` with unprintable bytes as `\ooo`, in at most
/// `bufsiz - 1` bytes.
pub(crate) fn file_printable(ms: &MagicSet, s: &[u8], bufsiz: usize) -> Vec<u8> {
    let eptr = bufsiz.saturating_sub(1);
    let mut out = Vec::new();
    for &c in s {
        if out.len() >= eptr || c == 0 {
            break;
        }
        if ms.flags & MAGIC_RAW != 0 || isprint(c) {
            out.push(c);
            continue;
        }
        if out.len() + 3 >= eptr {
            break;
        }
        out.push(b'\\');
        out.push(((c >> 6) & 7) + b'0');
        out.push(((c >> 3) & 7) + b'0');
        out.push((c & 7) + b'0');
    }
    out
}

fn getxvalue(s: &[u8], n: usize) -> Option<u64> {
    let mut v = 0u64;
    for i in 0..n {
        let c = s.get(i).copied().unwrap_or(0);
        let d = (c as char).to_digit(16)?;
        v = (v << 4) | u64::from(d);
    }
    Some(v)
}

/// `file_parse_guid()`: the 16 bytes of `struct guid` (native order).
pub(crate) fn file_parse_guid(s: &[u8]) -> Option<[u8; 16]> {
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut g = [0u8; 16];
    let d1 = getxvalue(s, 8)?;
    if at(8) != b'-' {
        return None;
    }
    let s2 = &s[9.min(s.len())..];
    let d2 = getxvalue(s2, 4)?;
    if s2.get(4) != Some(&b'-') {
        return None;
    }
    let s3 = &s2[5.min(s2.len())..];
    let d3 = getxvalue(s3, 4)?;
    if s3.get(4) != Some(&b'-') {
        return None;
    }
    let s4 = &s3[5.min(s3.len())..];
    let a = getxvalue(s4, 2)?;
    let b = getxvalue(&s4[2.min(s4.len())..], 2)?;
    if s4.get(4) != Some(&b'-') {
        return None;
    }
    let s5 = &s4[5.min(s4.len())..];
    #[allow(clippy::cast_possible_truncation)]
    {
        g[0..4].copy_from_slice(&(d1 as u32).to_ne_bytes());
        g[4..6].copy_from_slice(&(d2 as u16).to_ne_bytes());
        g[6..8].copy_from_slice(&(d3 as u16).to_ne_bytes());
        g[8] = a as u8;
        g[9] = b as u8;
        for k in 0..6 {
            g[10 + k] = getxvalue(&s5[(2 * k).min(s5.len())..], 2)? as u8;
        }
    }
    Some(g)
}

/// `file_print_guid()` over the 16 bytes; `swap` for `file_print_beguid()`.
pub(crate) fn file_print_guid(g: &[u8], swap: bool) -> Vec<u8> {
    let mut d1 = u32::from_ne_bytes([g[0], g[1], g[2], g[3]]);
    let mut d2 = u16::from_ne_bytes([g[4], g[5]]);
    let mut d3 = u16::from_ne_bytes([g[6], g[7]]);
    if swap {
        d1 = d1.swap_bytes();
        d2 = d2.swap_bytes();
        d3 = d3.swap_bytes();
    }
    format!(
        "{d1:08X}-{d2:04X}-{d3:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]
    )
    .into_bytes()
}

impl Warning {
    /// An `E_WARNING`.
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            param: None,
            message: message.into(),
            notice: false,
        }
    }

    /// An `E_NOTICE`.
    pub(crate) fn notice(message: impl Into<String>) -> Self {
        Self {
            param: None,
            message: message.into(),
            notice: true,
        }
    }
}
