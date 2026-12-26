// Derived from OpenSSL 3.0.13 crypto/conf/conf_def.c, crypto/conf/conf_def.h,
// crypto/conf/conf_api.c and crypto/conf/conf_lib.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! The configuration files of `NCONF_new(NULL)` (OpenSSL's default
//! method): `NCONF_load` with its line syntax, quoting, `$var` expansion,
//! `.include` and `.pragma`, and the lookups `NCONF_get_string`,
//! `NCONF_get_number_e` and `NCONF_get_section`, raising the errors
//! libcrypto raises. A configuration can be handed to libcrypto
//! ([`Conf::to_ffi`]) for the extension syntax not ported yet.

use crate::pk::err;

pub mod startup;

/// `ERR_LIB_CONF`.
const LIB_CONF: u32 = 14;

/// `CONF_R_*` (conferr.h).
pub mod reason {
    pub const INVALID_PRAGMA: u32 = 122;
    pub const MISSING_CLOSE_SQUARE_BRACKET: u32 = 100;
    pub const MISSING_EQUAL_SIGN: u32 = 101;
    pub const NO_CLOSE_BRACE: u32 = 102;
    pub const NO_SUCH_FILE: u32 = 114;
    pub const NO_VALUE: u32 = 108;
    pub const NUMBER_TOO_LARGE: u32 = 121;
    pub const RECURSIVE_DIRECTORY_INCLUDE: u32 = 111;
    pub const RELATIVE_PATH: u32 = 125;
    pub const VARIABLE_EXPANSION_TOO_LONG: u32 = 116;
    pub const VARIABLE_HAS_NO_VALUE: u32 = 104;
}

fn raise(r: u32) {
    err::raise(LIB_CONF, r);
}

/// The maximum length a value may grow to by variable expansion.
const MAX_CONF_VALUE_LENGTH: usize = 65536;
/// `CONFBUFSIZE`: lines are read 510 bytes at a time.
const CONFBUFSIZE: usize = 512;

const NUMBER: u16 = 1;
const UPPER: u16 = 2;
const LOWER: u16 = 4;
const UNDER: u16 = 256;
const PUNCT: u16 = 512;
const WS: u16 = 16;
const ESC: u16 = 32;
const QUOTE: u16 = 64;
const COMMENT: u16 = 128;
const DOLLAR: u16 = 4096;
const EOF: u16 = 8;
const ALNUM: u16 = UPPER | LOWER | NUMBER | UNDER;
const ALNUM_PUNCT: u16 = ALNUM | PUNCT;

/// `CONF_type_default`: the character classes of the default method (it
/// has no double quotes and no first-column comments).
const TYPES: [u16; 128] = [
    0x0008, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, //
    0x0000, 0x0010, 0x0010, 0x0000, 0x0000, 0x0010, 0x0000, 0x0000, //
    0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, //
    0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, 0x0000, //
    0x0010, 0x0200, 0x0040, 0x0080, 0x1000, 0x0200, 0x0200, 0x0040, //
    0x0000, 0x0000, 0x0200, 0x0200, 0x0200, 0x0200, 0x0200, 0x0200, //
    0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, 0x0001, //
    0x0001, 0x0001, 0x0000, 0x0200, 0x0000, 0x0000, 0x0000, 0x0200, //
    0x0200, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, //
    0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, //
    0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, 0x0002, //
    0x0002, 0x0002, 0x0002, 0x0000, 0x0020, 0x0000, 0x0200, 0x0100, //
    0x0040, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, //
    0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, //
    0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, 0x0004, //
    0x0004, 0x0004, 0x0004, 0x0000, 0x0200, 0x0000, 0x0200, 0x0000, //
];

/// `is_keytype`: bytes above 127 are in no class.
fn is(c: u8, t: u16) -> bool {
    TYPES.get(usize::from(c)).is_some_and(|&k| k & t != 0)
}

/// The byte at `i` of a NUL-terminated buffer (NUL past its end).
fn at(b: &[u8], i: usize) -> u8 {
    b.get(i).copied().unwrap_or(0)
}

/// The C string starting at `i`.
fn cstr(b: &[u8], i: usize) -> &[u8] {
    let s = b.get(i..).unwrap_or_default();
    &s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]
}

/// A name or path as a C string sees it: up to its first NUL.
fn c(b: &[u8]) -> &[u8] {
    cstr(b, 0)
}

/// One `name = value` line of a section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfValue {
    /// Key.
    pub name: Vec<u8>,
    /// Value.
    pub value: Vec<u8>,
}

/// A loaded configuration: its sections in the order they were created,
/// each with its values in the order `NCONF_get_section` returns them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conf {
    sections: Vec<(Vec<u8>, Vec<ConfValue>)>,
    /// The file it was loaded from.
    file: Vec<u8>,
}

impl Conf {
    fn section_index(&self, name: &[u8]) -> Option<usize> {
        self.sections.iter().position(|(n, _)| n == name)
    }

    /// `_CONF_get_section`, creating it (`_CONF_new_section`) if needed.
    fn section_mut(&mut self, name: &[u8]) -> &mut Vec<ConfValue> {
        let i = if let Some(i) = self.section_index(name) {
            i
        } else {
            self.sections.push((name.to_vec(), Vec::new()));
            self.sections.len() - 1
        };
        &mut self.sections[i].1
    }

    /// `_CONF_add_string`: a value replacing one of the same name moves
    /// to the end of its section.
    fn add_string(&mut self, section: &[u8], name: Vec<u8>, value: Vec<u8>) {
        let sk = self.section_mut(section);
        sk.retain(|v| v.name != name);
        sk.push(ConfValue { name, value });
    }

    fn lookup(&self, section: &[u8], name: &[u8]) -> Option<&[u8]> {
        let i = self.section_index(section)?;
        self.sections[i]
            .1
            .iter()
            .find(|v| v.name == name)
            .map(|v| &v.value[..])
    }

    /// `_CONF_get_string`: the section, then `$name` for the section
    /// `ENV`, then the section `default`.
    fn get_raw(&self, section: Option<&[u8]>, name: &[u8]) -> Option<Vec<u8>> {
        if let Some(s) = section {
            if let Some(v) = self.lookup(s, name) {
                return Some(v.to_vec());
            }
            if s == b"ENV" {
                if let Some(v) = crate::ffi::safe_getenv(name) {
                    return Some(v);
                }
            }
        }
        self.lookup(b"default", name).map(<[u8]>::to_vec)
    }

    /// `NCONF_get_string` (`None` → a NULL group); raises
    /// `CONF_R_NO_VALUE` when there is no value.
    pub fn get_string(&self, group: Option<&[u8]>, name: &[u8]) -> Option<Vec<u8>> {
        let v = self.get_string_quiet(group, name);
        if v.is_none() {
            raise(reason::NO_VALUE);
        }
        v
    }

    /// `NCONF_get_string` between `ERR_set_mark` and `ERR_pop_to_mark`.
    pub fn get_string_quiet(&self, group: Option<&[u8]>, name: &[u8]) -> Option<Vec<u8>> {
        self.get_raw(group.map(c), c(name))
    }

    /// `NCONF_get_number_e` between `ERR_set_mark` and `ERR_pop_to_mark`:
    /// the leading digits of the value, 0 when there is none or it is too
    /// large for a `long`.
    pub fn get_number_quiet(&self, group: Option<&[u8]>, name: &[u8]) -> i64 {
        let Some(s) = self.get_string_quiet(group, name) else {
            return 0;
        };
        let mut res: i64 = 0;
        for &ch in s.iter().take_while(|c| c.is_ascii_digit()) {
            let d = i64::from(ch - b'0');
            if res > (i64::MAX - d) / 10 {
                return 0;
            }
            res = res * 10 + d;
        }
        res
    }

    /// `NCONF_get_section` (no error when it is missing).
    pub fn section(&self, name: &[u8]) -> Option<&[ConfValue]> {
        self.section_index(c(name)).map(|i| &self.sections[i].1[..])
    }

    /// libcrypto's `CONF` with the same sections and values, for the
    /// code still on libcrypto: this configuration written out so that
    /// `NCONF_load_bio` reads it back as it is, or, for names that cannot
    /// be written so, the file loaded again. No error is left behind.
    pub fn to_ffi(&self) -> Option<crate::ffi::Conf> {
        let mark = err::set_mark();
        let conf = match self.to_text() {
            Some(t) => crate::ffi::Conf::from_text(&t),
            None => crate::ffi::Conf::new().filter(|f| f.load(&self.file)),
        };
        err::pop_to_mark(mark);
        conf
    }

    /// The text [`Conf::to_ffi`] hands to libcrypto: `dollarid` on, every section under
    /// its header, values escaped byte by byte and closed with `''` (so no
    /// trailing white space is trimmed), lines kept under 400 bytes by
    /// backslash continuations. `None` when a name has no place to break.
    fn to_text(&self) -> Option<Vec<u8>> {
        let mut w = TextWriter::default();
        // Names may hold the `$` a `dollarid` pragma let in; values and
        // section names are escaped, so the pragma changes nothing else.
        w.raw(b".pragma dollarid:on");
        w.end();
        for (name, values) in &self.sections {
            w.raw(b"[");
            for &b in name {
                w.token(&escape(b), false)?;
            }
            w.raw(b"]");
            w.end();
            for v in values {
                let mut i = 0;
                while i < v.name.len() {
                    // The raw name, its escape pairs kept together.
                    let n = if v.name[i] == b'\\' && i + 1 < v.name.len() {
                        2
                    } else {
                        1
                    };
                    w.token(&v.name[i..i + n], false)?;
                    i += n;
                }
                w.raw(b" = ");
                for &b in &v.value {
                    w.token(&escape(b), true)?;
                }
                w.raw(b"''");
                w.end();
            }
        }
        Some(w.out)
    }

    /// `NCONF_load(conf, file, NULL)` into a new configuration; `None`
    /// once the errors are raised.
    pub fn load(file: &[u8]) -> Option<Conf> {
        let Some(input) = open(c(file)) else {
            // def_load: BIO_new_file's error, then CONF's.
            if err::reason_of(err::peek_last()) == BIO_R_NO_SUCH_FILE {
                raise(reason::NO_SUCH_FILE);
            } else {
                err::raise(LIB_CONF, 2 | err::COMMON);
            }
            return None;
        };
        let mut p = Parser {
            conf: Conf {
                sections: Vec::new(),
                file: c(file).to_vec(),
            },
            dollarid: false,
            abspath: false,
            includedir: None,
        };
        p.load(input).then_some(p.conf)
    }
}

/// `BIO_R_NO_SUCH_FILE`.
const BIO_R_NO_SUCH_FILE: u32 = 128;

/// One byte of a value or section name as `str_copy` reads it back.
fn escape(b: u8) -> Vec<u8> {
    match b {
        b'\r' => b"\\r".to_vec(),
        b'\n' => b"\\n".to_vec(),
        8 => b"\\b".to_vec(),
        b'\t' => b"\\t".to_vec(),
        b if is(b, ALNUM) => vec![b],
        b => vec![b'\\', b],
    }
}

/// Writes configuration text in lines `BIO_gets` reads whole.
#[derive(Default)]
struct TextWriter {
    out: Vec<u8>,
    line: usize,
}

impl TextWriter {
    fn raw(&mut self, b: &[u8]) {
        self.out.extend_from_slice(b);
        self.line += b.len();
    }

    fn end(&mut self) {
        self.out.push(b'\n');
        self.line = 0;
    }

    /// Appends `t`, first continuing the line with a backslash when it is
    /// long. A line ending in an escaped backslash cannot be continued:
    /// in a value an empty `''` goes between; elsewhere the line grows,
    /// and `None` when it would grow past what `BIO_gets` reads at once.
    fn token(&mut self, t: &[u8], in_value: bool) -> Option<()> {
        if self.line + t.len() > 400 {
            let n = self.out.len();
            let ends_escaped = n >= 2 && self.out[n - 1] == b'\\' && self.out[n - 2] == b'\\';
            if ends_escaped && in_value {
                self.raw(b"''");
            }
            if !ends_escaped || in_value {
                self.out.extend_from_slice(b"\\\n");
                self.line = 0;
            } else if self.line + t.len() > 500 {
                return None;
            }
        }
        self.raw(t);
        Some(())
    }
}

/// A file being read, line by line as `BIO_gets` reads a file BIO.
struct Input {
    data: Vec<u8>,
    pos: usize,
}

impl Input {
    /// `BIO_gets(in, p, CONFBUFSIZE - 1)` then `strlen`: up to 510 bytes,
    /// through the first newline, cut at a NUL.
    fn gets(&mut self) -> Vec<u8> {
        let rest = &self.data[self.pos..];
        let max = CONFBUFSIZE - 2;
        let n = rest
            .iter()
            .take(max)
            .position(|&b| b == b'\n')
            .map_or(rest.len().min(max), |p| p + 1);
        let line = &rest[..n];
        self.pos += n;
        c(line).to_vec()
    }
}

/// `BIO_new_file(path, "rb"/"r")`, raising its errors. A file that opens
/// but cannot be read (a directory) reads as empty, as `fgets` fails.
fn open(path: &[u8]) -> Option<Input> {
    use std::io::Read;
    use std::os::unix::ffi::OsStrExt;
    let p = std::ffi::OsStr::from_bytes(path);
    match std::fs::File::open(p) {
        Ok(mut f) => {
            let mut data = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                match f.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => data.extend_from_slice(&chunk[..n]),
                }
            }
            Some(Input { data, pos: 0 })
        }
        Err(e) => {
            let errno = e.raw_os_error().unwrap_or(0);
            err::raise_sys(errno);
            // ENOENT and ENXIO are BIO_R_NO_SUCH_FILE.
            if errno == 2 || errno == 6 {
                err::raise(err::lib::BIO, BIO_R_NO_SUCH_FILE);
            } else {
                err::raise(err::lib::BIO, 2 | err::COMMON);
            }
            None
        }
    }
}

/// `def_load_bio`'s state.
struct Parser {
    conf: Conf,
    dollarid: bool,
    abspath: bool,
    includedir: Option<Vec<u8>>,
}

/// The directory an `.include` is reading (`OPENSSL_DIR_CTX`).
struct DirCtx {
    path: Vec<u8>,
    entries: std::fs::ReadDir,
}

impl Parser {
    fn eat_ws(b: &[u8], mut i: usize) -> usize {
        while is(at(b, i), WS) && !is(at(b, i), EOF) {
            i += 1;
        }
        i
    }

    /// `trim_ws`: cuts trailing white space off the C string at `start`.
    fn trim_ws(b: &mut [u8], start: usize) {
        let mut p = start;
        while !is(at(b, p), EOF) {
            p += 1;
        }
        while p > start && is(at(b, p - 1), WS) {
            p -= 1;
        }
        if let Some(x) = b.get_mut(p) {
            *x = 0;
        }
    }

    fn scan_esc(b: &[u8], i: usize) -> usize {
        if is(at(b, i + 1), EOF) {
            i + 1
        } else {
            i + 2
        }
    }

    fn eat_alpha_numeric(&self, b: &[u8], mut i: usize) -> usize {
        loop {
            let ch = at(b, i);
            if is(ch, ESC) {
                i = Self::scan_esc(b, i);
                continue;
            }
            if !(is(ch, ALNUM_PUNCT) || (self.dollarid && is(ch, DOLLAR))) {
                return i;
            }
            i += 1;
        }
    }

    fn scan_quote(b: &[u8], mut i: usize) -> usize {
        let q = at(b, i);
        i += 1;
        while !is(at(b, i), EOF) && at(b, i) != q {
            if is(at(b, i), ESC) {
                i += 1;
                if is(at(b, i), EOF) {
                    return i;
                }
            }
            i += 1;
        }
        if at(b, i) == q {
            i += 1;
        }
        i
    }

    /// `clear_comments`: ends the line at its first `#` outside quotes.
    fn clear_comments(b: &mut [u8]) {
        let mut i = 0;
        while is(at(b, i), WS) {
            i += 1;
        }
        loop {
            let ch = at(b, i);
            if is(ch, COMMENT) {
                b[i] = 0;
                return;
            }
            if is(ch, QUOTE) {
                i = Self::scan_quote(b, i);
                continue;
            }
            if is(ch, ESC) {
                i = Self::scan_esc(b, i);
                continue;
            }
            if is(ch, EOF) {
                return;
            }
            i += 1;
        }
    }

    /// `str_copy`: the value with its quotes and escapes resolved and its
    /// variables expanded; `None` once the error is raised.
    fn str_copy(&self, section: Option<&[u8]>, from: &[u8]) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        // buf->length, which the expansion limit is measured against.
        let mut length = cstr(from, 0).len() + 1;
        let mut f = 0;
        loop {
            let ch = at(from, f);
            if is(ch, QUOTE) {
                let q = ch;
                f += 1;
                while !is(at(from, f), EOF) && at(from, f) != q {
                    if is(at(from, f), ESC) {
                        f += 1;
                        if is(at(from, f), EOF) {
                            break;
                        }
                    }
                    out.push(at(from, f));
                    f += 1;
                }
                if at(from, f) == q {
                    f += 1;
                }
            } else if is(ch, ESC) {
                f += 1;
                let v = at(from, f);
                f += 1;
                if is(v, EOF) {
                    break;
                }
                out.push(match v {
                    b'r' => b'\r',
                    b'n' => b'\n',
                    b'b' => 8,
                    b't' => b'\t',
                    v => v,
                });
            } else if is(ch, EOF) {
                break;
            } else if ch == b'$'
                && (!self.dollarid || at(from, f + 1) == b'{' || at(from, f + 1) == b'(')
            {
                let mut s = f + 1;
                let q = match at(from, s) {
                    b'{' => b'}',
                    b'(' => b')',
                    _ => 0,
                };
                if q != 0 {
                    s += 1;
                }
                let name_char = |ch: u8| is(ch, ALNUM) || (self.dollarid && is(ch, DOLLAR));
                let mut cp = section.map(<[u8]>::to_vec);
                let mut np = s;
                let mut e = s;
                while name_char(at(from, e)) {
                    e += 1;
                }
                if at(from, e) == b':' && at(from, e + 1) == b':' {
                    cp = Some(from[np..e].to_vec());
                    e += 2;
                    np = e;
                    while name_char(at(from, e)) {
                        e += 1;
                    }
                }
                let r = at(from, e);
                let name = &from[np..e];
                if q != 0 {
                    if r != q {
                        raise(reason::NO_CLOSE_BRACE);
                        return None;
                    }
                    e += 1;
                }
                let Some(p) = self.conf.get_raw(cp.as_deref(), name) else {
                    raise(reason::VARIABLE_HAS_NO_VALUE);
                    return None;
                };
                let newsize = (p.len() + length).checked_sub(e - f).unwrap_or(usize::MAX);
                if newsize > MAX_CONF_VALUE_LENGTH {
                    raise(reason::VARIABLE_EXPANSION_TOO_LONG);
                    return None;
                }
                length = newsize;
                out.extend_from_slice(c(&p));
                f = e;
            } else {
                out.push(ch);
                f += 1;
            }
        }
        Some(out)
    }

    /// `get_next_file`: the next `*.conf` or `*.cnf` of the directory that
    /// opens; `None` (and the directory closed) at its end.
    fn next_file(dir: &mut Option<DirCtx>) -> Option<Input> {
        use std::os::unix::ffi::OsStrExt;
        let d = dir.as_mut()?;
        for ent in d.entries.by_ref() {
            let Ok(ent) = ent else { break };
            let name = ent.file_name();
            let name = name.as_bytes();
            let n = name.len();
            let suffix = |s: &[u8]| n > s.len() && name[n - s.len()..].eq_ignore_ascii_case(s);
            if suffix(b".conf") || suffix(b".cnf") {
                let mut path = d.path.clone();
                path.push(b'/');
                path.extend_from_slice(name);
                // Errors opening the files are not fatal.
                if let Some(i) = open(&path) {
                    return Some(i);
                }
            }
        }
        *dir = None;
        None
    }

    /// `process_include`.
    fn process_include(path: &[u8], dir: &mut Option<DirCtx>) -> Option<Input> {
        use std::os::unix::ffi::OsStrExt;
        let p = std::ffi::OsStr::from_bytes(path);
        let meta = match std::fs::metadata(p) {
            Ok(m) => m,
            Err(e) => {
                // A missing include is not fatal; its error stays queued.
                err::raise_sys(e.raw_os_error().unwrap_or(0));
                return None;
            }
        };
        if meta.is_dir() {
            if dir.is_some() {
                raise(reason::RECURSIVE_DIRECTORY_INCLUDE);
                return None;
            }
            // OPENSSL_DIR_read: a directory that cannot be opened yields
            // nothing, and no error.
            let entries = std::fs::read_dir(p).ok()?;
            *dir = Some(DirCtx {
                path: path.to_vec(),
                entries,
            });
            return Self::next_file(dir);
        }
        open(path)
    }

    /// `parsebool`.
    fn parse_bool(v: &[u8]) -> Option<bool> {
        if v.eq_ignore_ascii_case(b"on") || v.eq_ignore_ascii_case(b"true") {
            Some(true)
        } else if v.eq_ignore_ascii_case(b"off") || v.eq_ignore_ascii_case(b"false") {
            Some(false)
        } else {
            raise(reason::INVALID_PRAGMA);
            None
        }
    }

    /// `def_load_bio`; false once the error is raised.
    fn load(&mut self, input: Input) -> bool {
        let mut section = b"default".to_vec();
        self.conf.section_mut(&section);
        let mut input = input;
        let mut stack: Vec<Input> = Vec::new();
        let mut dir: Option<DirCtx> = None;
        let mut buff: Vec<u8> = Vec::new();
        let mut again = false;
        let mut first_call = true;
        loop {
            let mut p = loop {
                let mut line = input.gets();
                if first_call {
                    // A UTF-8 byte order mark at the start of the file.
                    if line.starts_with(&[0xEF, 0xBB, 0xBF]) {
                        line.drain(..3);
                    }
                    first_call = false;
                }
                if line.is_empty() && !again {
                    if dir.is_some() {
                        if let Some(next) = Self::next_file(&mut dir) {
                            input = next;
                            continue;
                        }
                    }
                    match stack.pop() {
                        None => return true,
                        Some(parent) => {
                            input = parent;
                            continue;
                        }
                    }
                }
                break line;
            };
            again = false;
            let ii = p.len();
            while p.last().is_some_and(|&b| b == b'\r' || b == b'\n') {
                p.pop();
            }
            if ii != 0 && p.len() == ii {
                // A long line: the rest of it comes next.
                again = true;
            }
            buff.extend_from_slice(&p);
            // A line continued by a trailing backslash.
            if let Some(&last) = buff.last() {
                let n = buff.len();
                if is(last, ESC) && (n <= 1 || !is(buff[n - 2], ESC)) {
                    buff.pop();
                    again = true;
                }
            }
            if again {
                continue;
            }
            let mut buf = std::mem::take(&mut buff);
            buf.push(0);
            if !self.line(&mut buf, &mut section, &mut input, &mut stack, &mut dir) {
                self.conf.sections.clear();
                return false;
            }
        }
    }

    /// One logical line of `def_load_bio`; false once the error is raised.
    fn line(
        &mut self,
        buf: &mut [u8],
        section: &mut Vec<u8>,
        input: &mut Input,
        stack: &mut Vec<Input>,
        dir: &mut Option<DirCtx>,
    ) -> bool {
        Self::clear_comments(buf);
        let s = Self::eat_ws(buf, 0);
        if is(at(buf, s), EOF) {
            return true;
        }
        if at(buf, s) == b'[' {
            let start = Self::eat_ws(buf, s + 1);
            let mut ss = start;
            let end = loop {
                let end = self.eat_alpha_numeric(buf, ss);
                let p = Self::eat_ws(buf, end);
                if at(buf, p) == b']' {
                    break end;
                }
                if at(buf, p) != 0 && ss != p {
                    ss = p;
                    continue;
                }
                raise(reason::MISSING_CLOSE_SQUARE_BRACKET);
                return false;
            };
            buf[end] = 0;
            let Some(name) = self.str_copy(None, &buf[start..]) else {
                return false;
            };
            self.conf.section_mut(&name);
            *section = name;
            return true;
        }
        let mut pname = s;
        let mut end = self.eat_alpha_numeric(buf, s);
        let psection = if at(buf, end) == b':' && at(buf, end + 1) == b':' {
            buf[end] = 0;
            let ps = cstr(buf, s).to_vec();
            pname = end + 2;
            end = self.eat_alpha_numeric(buf, pname);
            ps
        } else {
            section.clone()
        };
        let mut p = Self::eat_ws(buf, end);
        let keyword = |k: &[u8], p: usize| {
            buf[pname..].starts_with(k) && (p != pname + k.len() || at(buf, p) == b'=')
        };
        if keyword(b".pragma", p) {
            if at(buf, p) == b'=' {
                p = Self::eat_ws(buf, p + 1);
            }
            Self::trim_ws(buf, p);
            let Some(colon) = cstr(buf, p).iter().position(|&b| b == b':') else {
                raise(reason::INVALID_PRAGMA);
                return false;
            };
            let pval = p + colon;
            if pval == p || at(buf, pval + 1) == 0 {
                raise(reason::INVALID_PRAGMA);
                return false;
            }
            buf[pval] = 0;
            Self::trim_ws(buf, p);
            let pval = Self::eat_ws(buf, pval + 1);
            let val = cstr(buf, pval).to_vec();
            match cstr(buf, p) {
                b"dollarid" => match Self::parse_bool(&val) {
                    Some(b) => self.dollarid = b,
                    None => return false,
                },
                b"abspath" => match Self::parse_bool(&val) {
                    Some(b) => self.abspath = b,
                    None => return false,
                },
                b"includedir" => self.includedir = Some(val),
                // Unknown pragmas are ignored.
                _ => {}
            }
            return true;
        }
        if keyword(b".include", p) {
            let include_dir = crate::ffi::safe_getenv(b"OPENSSL_CONF_INCLUDE")
                .or_else(|| self.includedir.clone());
            if at(buf, p) == b'=' {
                p = Self::eat_ws(buf, p + 1);
            }
            Self::trim_ws(buf, p);
            let Some(include) = self.str_copy(Some(&psection), &buf[p..]) else {
                return false;
            };
            let path = match include_dir {
                Some(mut d) if include.first() != Some(&b'/') => {
                    if d.last() != Some(&b'/') {
                        d.push(b'/');
                    }
                    d.extend_from_slice(&include);
                    d
                }
                _ => include,
            };
            if self.abspath && path.first() != Some(&b'/') {
                raise(reason::RELATIVE_PATH);
                return false;
            }
            if let Some(next) = Self::process_include(c(&path), dir) {
                stack.push(std::mem::replace(input, next));
            }
            return true;
        }
        if at(buf, p) != b'=' {
            raise(reason::MISSING_EQUAL_SIGN);
            return false;
        }
        buf[end] = 0;
        let start = Self::eat_ws(buf, p + 1);
        Self::trim_ws(buf, start);
        let name = cstr(buf, pname).to_vec();
        let Some(value) = self.str_copy(Some(&psection), &buf[start..]) else {
            return false;
        };
        self.conf.add_string(&psection, name, value);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("nconf-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        d
    }

    fn drain() -> Vec<u64> {
        let mut v = Vec::new();
        loop {
            let e = err::get_error();
            if e == 0 {
                return v;
            }
            v.push(e);
        }
    }

    /// Loads `text` here and in libcrypto and compares every section,
    /// value and error.
    fn both(name: &str, text: &[u8]) -> Option<Conf> {
        let path = dir().join(name);
        std::fs::write(&path, text).unwrap();
        both_path(path.to_str().unwrap().as_bytes())
    }

    fn both_path(p: &[u8]) -> Option<Conf> {
        crate::ffi::init();
        let name = String::from_utf8_lossy(p).into_owned();
        drain();
        let here = Conf::load(p);
        let here_err = drain();
        let ffi = crate::ffi::Conf::new().unwrap();
        let ok = ffi.load(p);
        let ffi_err = drain();
        assert_eq!(here.is_some(), ok, "{name}");
        assert_eq!(here_err, ffi_err, "{name}");
        if let Some(h) = &here {
            for (sname, values) in &h.sections {
                let f = ffi.section(sname).unwrap_or_default();
                assert_eq!(&f, values, "{name} [{}]", String::from_utf8_lossy(sname));
                // And the copy handed to libcrypto reads back the same.
                let copy = h.to_ffi().unwrap_or_else(|| {
                    let t = h.to_text().unwrap_or_default();
                    let f = crate::ffi::Conf::from_text(&t);
                    panic!(
                        "{name}: {} {:x?}",
                        String::from_utf8_lossy(&t),
                        (f.is_some(), drain())
                    )
                });
                let f2: Vec<ConfValue> = copy.section(sname).unwrap_or_default();
                assert_eq!(
                    &f2,
                    values,
                    "{name} copy [{}]",
                    String::from_utf8_lossy(sname)
                );
            }
            assert_eq!(drain(), Vec::<u64>::new());
        }
        here
    }

    #[test]
    fn loads_as_libcrypto() {
        let cases: &[(&str, &[u8])] = &[
            ("plain.cnf", b"a = 1\n[ s ]\nb=2 # comment\n c = 'x # y' \n"),
            (
                "vars.cnf",
                b"h = home\n[s]\nx = $h/a\ny = ${h}b\nz = $(s::x)c\nw = ${default::h}\n",
            ),
            (
                "env.cnf",
                b"[s]\np = $ENV::PATH\nq = ${ENV::NO_SUCH_VAR_HERE}\n",
            ),
            ("novar.cnf", b"[s]\nx = $nothere\n"),
            ("brace.cnf", b"h=1\nx = ${h\n"),
            ("emptyvar.cnf", b"x = a$ b\n"),
            (
                "esc.cnf",
                b"x = a\\tb\\nc\\\\d\\#e \\\nf = 2\ny = \"q\\\"r\"\n",
            ),
            ("cont.cnf", b"x = one \\\n two\n[ sec name ]\ny = 1\n"),
            ("noeq.cnf", b"x = 1\njunk\n"),
            ("bracket.cnf", b"[ s\n"),
            ("bracket2.cnf", b"[s=t]\n"),
            ("dup.cnf", b"[s]\na=1\nb=2\na=3\n[t]\n[s]\nc=4\n"),
            ("prefix.cnf", b"[s]\nt::a = 1\nb = $t::a\n"),
            (
                "pragma.cnf",
                b".pragma dollarid:on\n[s]\na$b = 1\nc = $a$b\nd = ${a$b}x\n",
            ),
            ("pragma2.cnf", b".pragma = abspath:true\n.include rel.cnf\n"),
            ("pragma3.cnf", b".pragma foo\n"),
            ("pragma4.cnf", b".pragma dollarid:maybe\n"),
            ("include.cnf", b".include /no/such/file.cnf\na = 1\n"),
            ("bom.cnf", b"\xEF\xBB\xBFa = 1\n"),
            (
                "long.cnf",
                &[b"x = ".as_slice(), &[b'y'; 1500], b"\nz = 1\n"].concat(),
            ),
            ("nul.cnf", b"a = 1\0junk\nb = 2\n"),
            ("crlf.cnf", b"a = 1\r\nb = 2\r\n"),
            ("noeol.cnf", b"a = 1"),
            (
                "names.cnf",
                b"0.organizationName = O\n1.x.y-z = 2\n= empty\n",
            ),
            ("high.cnf", b"a = \xC3\xA9t\xC3\xA9\n\xC3\xA9 = 1\n"),
            (
                "odd.cnf",
                b"[ a\\ b\\]\\$ ]\nk\\ \\'x = \\  'v  ' \\\\\\\\ \\n\\\\ \\\n",
            ),
            (
                "longcopy.cnf",
                &[
                    b"x = ".as_slice(),
                    &b"\\\\".repeat(700),
                    b"\n[s]\n",
                    &b"n\\=".repeat(300),
                    b" = ",
                    &b"' '".repeat(300),
                    b"\n",
                ]
                .concat(),
            ),
        ];
        for (name, text) in cases {
            both(name, text);
        }
        // An included file and a directory of them.
        let d = dir();
        std::fs::write(d.join("inc1.cnf"), b"[i]\nx = 1\n").unwrap();
        let sub = d.join("incdir");
        let _ = std::fs::create_dir_all(&sub);
        std::fs::write(sub.join("a.conf"), b"[j]\ny = 2\n").unwrap();
        std::fs::write(sub.join("b.txt"), b"[k]\nz = 3\n").unwrap();
        std::fs::write(sub.join("c.CNF"), b"[l]\nw = 4\n").unwrap();
        let text = format!(
            ".include {}\n.include = {}\n.pragma includedir:{}\n.include inc1.cnf\nend = 1\n",
            d.join("inc1.cnf").display(),
            sub.display(),
            d.display()
        );
        let c = both("incmain.cnf", text.as_bytes()).unwrap();
        assert_eq!(
            c.get_string_quiet(Some(b"j"), b"y").as_deref(),
            Some(&b"2"[..])
        );
        assert!(c.section(b"k").is_none());
        // A directory as the file loads as empty.
        let empty = both_path(d.to_str().unwrap().as_bytes()).unwrap();
        assert_eq!(empty.sections.len(), 1);
        // A missing file, and one that cannot be opened.
        assert!(both_path(b"/nonexist").is_none());
        drain();
        assert!(Conf::load(b"/nonexist").is_none());
        assert_eq!(drain(), [0x8000_0002, 0x1000_0080, 0x0700_0072]);
        assert!(both_path(b"/proc/self/mem/x").is_none());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn lookups() {
        let c = both(
            "look.cnf",
            b"top = 7\nbig = 99999999999999999999\nn = 12abc\n[s]\nv = x\n[e]\n",
        )
        .unwrap();
        drain();
        assert_eq!(c.get_string(Some(b"s"), b"v").as_deref(), Some(&b"x"[..]));
        assert_eq!(c.get_string(Some(b"s"), b"top").as_deref(), Some(&b"7"[..]));
        assert_eq!(c.get_string(None, b"top").as_deref(), Some(&b"7"[..]));
        assert_eq!(
            c.get_string(Some(b"s\0junk"), b"v\0x").as_deref(),
            Some(&b"x"[..])
        );
        assert_eq!(drain(), Vec::<u64>::new());
        assert_eq!(c.get_string(Some(b"s"), b"w"), None);
        assert_eq!(drain(), [0x0700_006C]);
        assert_eq!(c.get_number_quiet(None, b"top"), 7);
        assert_eq!(c.get_number_quiet(None, b"big"), 0);
        assert_eq!(c.get_number_quiet(None, b"n"), 12);
        assert_eq!(c.get_number_quiet(None, b"none"), 0);
        assert_eq!(c.section(b"e").map(<[ConfValue]>::len), Some(0));
        assert!(c.section(b"f").is_none());
        assert_eq!(drain(), Vec::<u64>::new());
        // libcrypto's copy answers alike.
        let f = c.to_ffi().unwrap();
        assert_eq!(f.get_string(Some(b"s"), b"v").as_deref(), Some(&b"x"[..]));
        assert_eq!(f.section(b"e").map(|v| v.len()), Some(0));
        assert_eq!(f.get_number(None, b"top"), 7);
    }
}
