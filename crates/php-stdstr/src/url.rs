// Derived from php-src ext/standard/url.c. Similarity metric to original: 25%
//   Copyright © The PHP Group and Contributors. Author: Jim Winstead <jimw@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! URL encoding and `parse_url()` — a port of `ext/standard/url.c`.

use crate::error::{StdError, StdResult};
use core::ops::Range;

const HEXCHARS: &[u8; 16] = b"0123456789ABCDEF";

fn url_encode_impl(s: &[u8], raw: bool) -> Vec<u8> {
    match url_encoded_len(s, raw) {
        None => s.to_vec(),
        Some(n) => {
            let mut out = vec![0; n];
            url_encode_to_slice(s, raw, &mut out);
            out
        }
    }
}

/// `urlencode(string $string): string` (`php_url_encode`).
///
/// Everything except `[A-Za-z0-9_.-]` becomes `%XX` (upper-case hex); a
/// space becomes `+`.  The VM coerces the argument to string.
pub fn urlencode(s: &[u8]) -> Vec<u8> {
    url_encode_impl(s, false)
}

/// `rawurlencode(string $string): string` (`php_raw_url_encode`, RFC 3986):
/// like [`urlencode`] but `~` is kept and a space becomes `%20`.
pub fn rawurlencode(s: &[u8]) -> Vec<u8> {
    url_encode_impl(s, true)
}

/// Per byte: bit 0 passes through `urlencode()`, bit 1 through
/// `rawurlencode()`; `[0-9A-Za-z_.-]` both, `~` the raw form only.
const SAFE: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        let c = i as u8;
        if c.is_ascii_alphanumeric() || c == b'-' || c == b'_' || c == b'.' {
            t[i] = 3;
        } else if c == b'~' {
            t[i] = 2;
        }
        i += 1;
    }
    t
};

/// The length of `urlencode(s)` (`raw = false`) or `rawurlencode(s)`, or
/// `None` when the result is `s` itself (nothing to escape, and for
/// `urlencode()` no space), so that the caller can return its argument.
#[must_use]
pub fn url_encoded_len(s: &[u8], raw: bool) -> Option<usize> {
    let (changed, spaces) = if raw {
        count_changed::<true>(s)
    } else {
        count_changed::<false>(s)
    };
    // (`urlencode()` turns a space into one byte.)
    (changed != 0).then(|| s.len() + (changed - spaces) * 2)
}

/// [`SAFE`] by comparisons alone, for loops the compiler makes vector code
/// of: whether `rawurlencode()` (`RAW`) or `urlencode()` keeps `c`.
#[inline(always)]
#[allow(clippy::inline_always)] // part of the loops over fixed blocks below
const fn keeps<const RAW: bool>(c: u8) -> bool {
    // (`|`, not `||`: no branches.)
    ((c | 0x20).wrapping_sub(b'a') < 26)
        | (c.wrapping_sub(b'0') < 10)
        | (c == b'-')
        | (c == b'.')
        | (c == b'_')
        | (RAW & (c == b'~'))
}

/// How many bytes of `s` do not stay as they are, and how many of those
/// are written as one byte: the spaces of `urlencode()`.
fn count_changed<const RAW: bool>(s: &[u8]) -> (usize, usize) {
    let mask = if RAW { 2 } else { 1 };
    let (mut changed, mut spaces) = (0usize, 0usize);
    let (blocks, rest) = s.as_chunks::<32>();
    for block in blocks {
        let (mut n, mut sp) = (0u8, 0u8);
        for &c in block {
            n += u8::from(!keeps::<RAW>(c));
            sp += u8::from(!RAW & (c == b' '));
        }
        changed += usize::from(n);
        spaces += usize::from(sp);
    }
    for &c in rest {
        changed += usize::from(SAFE[usize::from(c)] & mask == 0);
        spaces += usize::from(!RAW & (c == b' '));
    }
    (changed, spaces)
}

/// Single-pass URL encoder into `dst` (which must have `dst.len() >= s.len() * 3`).
/// Returns `None` if nothing in `s` needed escaping (so the caller can return `s` itself),
/// or `Some(written)` with the encoded bytes in `dst[..written]`.
pub fn url_encode_one_pass(s: &[u8], raw: bool, dst: &mut [u8]) -> Option<usize> {
    let mask = if raw { 2 } else { 1 };
    let mut at = 0usize;
    let mut changed = false;
    for &c in s {
        if SAFE[usize::from(c)] & mask != 0 {
            dst[at] = c;
            at += 1;
        } else {
            changed = true;
            if c == b' ' && !raw {
                dst[at] = b'+';
                at += 1;
            } else {
                dst[at] = b'%';
                dst[at + 1] = HEXCHARS[usize::from(c >> 4)];
                dst[at + 2] = HEXCHARS[usize::from(c & 15)];
                at += 3;
            }
        }
    }
    changed.then_some(at)
}

/// Writes `urlencode(s)` / `rawurlencode(s)` into `dst`, which is exactly
/// [`url_encoded_len`] bytes long.
pub fn url_encode_to_slice(s: &[u8], raw: bool, dst: &mut [u8]) {
    if raw {
        encode_blocks::<true>(s, dst);
    } else {
        encode_blocks::<false>(s, dst);
    }
}

/// [`url_encode_to_slice`]: sixteen bytes at a time where none of them
/// changes (most of a base64 text, a path or a word), else one by one.
fn encode_blocks<const RAW: bool>(s: &[u8], dst: &mut [u8]) {
    let mut at = 0;
    let (blocks, rest) = s.as_chunks::<16>();
    for block in blocks {
        if block.iter().fold(true, |all, &c| all & keeps::<RAW>(c)) {
            dst[at..at + 16].copy_from_slice(block);
            at += 16;
        } else {
            at = encode_bytes::<RAW>(block, dst, at);
        }
    }
    at = encode_bytes::<RAW>(rest, dst, at);
    debug_assert_eq!(at, dst.len());
}

/// Encodes `s` to `dst` from `at` on; where the next byte goes.
fn encode_bytes<const RAW: bool>(s: &[u8], dst: &mut [u8], mut at: usize) -> usize {
    let mask = if RAW { 2 } else { 1 };
    for &c in s {
        if SAFE[usize::from(c)] & mask != 0 {
            dst[at] = c;
            at += 1;
        } else if !RAW && c == b' ' {
            dst[at] = b'+';
            at += 1;
        } else {
            dst[at..at + 3].copy_from_slice(&[
                b'%',
                HEXCHARS[usize::from(c >> 4)],
                HEXCHARS[usize::from(c & 15)],
            ]);
            at += 3;
        }
    }
    at
}

/// `php_htoi_single()`: only called on ASCII hex digits.
fn hex_val(c: u8) -> u8 {
    9 * (c >> 6) + (c & 0xf)
}

/// Decodes `s` into `dst` (which must have `dst.len() >= s.len()`), returning
/// the decoded byte length. `+` becomes space when `plus_is_space` is true.
pub fn url_decode_to_slice(s: &[u8], plus_is_space: bool, dst: &mut [u8]) -> usize {
    let mut i = 0;
    let mut j = 0;
    let len = s.len();
    while i < len {
        let c = s[i];
        if plus_is_space && c == b'+' {
            dst[j] = b' ';
            j += 1;
        } else if c == b'%'
            && i + 2 < len
            && s[i + 1].is_ascii_hexdigit()
            && s[i + 2].is_ascii_hexdigit()
        {
            dst[j] = (hex_val(s[i + 1]) << 4) | hex_val(s[i + 2]);
            j += 1;
            i += 2;
        } else {
            dst[j] = c;
            j += 1;
        }
        i += 1;
    }
    j
}

/// In-place `php_url_decode_ex` / `php_raw_url_decode_ex` on `buf`, starting
/// at byte offset `start` (where `buf[..start]` contains no `%` or `+`),
/// returning the new length (`<= buf.len()`).
pub fn url_decode_in_place_from(buf: &mut [u8], start: usize, plus_is_space: bool) -> usize {
    let len = buf.len();
    let mut i = start;
    let mut j = start;
    while i < len {
        let c = buf[i];
        let out = if plus_is_space && c == b'+' {
            i += 1;
            b' '
        } else if c == b'%'
            && i + 2 < len
            && buf[i + 1].is_ascii_hexdigit()
            && buf[i + 2].is_ascii_hexdigit()
        {
            let v = (hex_val(buf[i + 1]) << 4) | hex_val(buf[i + 2]);
            i += 3;
            v
        } else {
            i += 1;
            c
        };
        buf[j] = out;
        j += 1;
    }
    j
}

/// In-place `php_url_decode_ex` / `php_raw_url_decode_ex` on `buf`, returning
/// the new length (`<= buf.len()`).
pub fn url_decode_in_place(buf: &mut [u8], plus_is_space: bool) -> usize {
    url_decode_in_place_from(buf, 0, plus_is_space)
}

/// Writes decoded URL bytes directly into `out` without an intermediate `Vec`.
pub fn url_decode_into<S: crate::sink::ByteSink>(s: &[u8], plus_is_space: bool, out: &mut S) {
    out.init(s.len());
    let len = s.len();
    let mut i = 0usize;
    while i < len {
        let c = s[i];
        if plus_is_space && c == b'+' {
            out.push_byte(b' ');
        } else if c == b'%'
            && i + 2 < len
            && s[i + 1].is_ascii_hexdigit()
            && s[i + 2].is_ascii_hexdigit()
        {
            out.push_byte((hex_val(s[i + 1]) << 4) | hex_val(s[i + 2]));
            i += 2;
        } else {
            out.push_byte(c);
        }
        i += 1;
    }
}

fn url_decode_impl(s: &[u8], plus_is_space: bool) -> Vec<u8> {
    let mut out = vec![0u8; s.len()];
    let n = url_decode_to_slice(s, plus_is_space, &mut out);
    out.truncate(n);
    out
}

/// `urldecode(string $string): string` (`php_url_decode_ex`): `+` becomes a
/// space and valid `%XX` sequences are decoded; malformed ones are kept.
pub fn urldecode(s: &[u8]) -> Vec<u8> {
    url_decode_impl(s, true)
}

/// `rawurldecode(string $string): string` (`php_raw_url_decode_ex`): like
/// [`urldecode`] but `+` is left alone.
pub fn rawurldecode(s: &[u8]) -> Vec<u8> {
    url_decode_impl(s, false)
}

/// The components of a URL as returned by `parse_url()` (`php_url`).
///
/// `None` means the component is absent (not added to the result array);
/// `Some(vec![])` means present but empty (e.g. `http://h/?` has an empty
/// query).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedUrl {
    /// `scheme`
    pub scheme: Option<Vec<u8>>,
    /// `host`
    pub host: Option<Vec<u8>>,
    /// `port` (only present when a port was parsed)
    pub port: Option<u16>,
    /// `user`
    pub user: Option<Vec<u8>>,
    /// `pass`
    pub pass: Option<Vec<u8>>,
    /// `path`
    pub path: Option<Vec<u8>>,
    /// `query` (after `?`)
    pub query: Option<Vec<u8>>,
    /// `fragment` (after `#`)
    pub fragment: Option<Vec<u8>>,
}

/// Where the components of a URL lie in it: [`ParsedUrl`] before its
/// strings are copied out (and their control characters replaced).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UrlSpans {
    /// `scheme`
    pub scheme: Option<Range<usize>>,
    /// `host`
    pub host: Option<Range<usize>>,
    /// `port` (only present when a port was parsed)
    pub port: Option<u16>,
    /// `user`
    pub user: Option<Range<usize>>,
    /// `pass`
    pub pass: Option<Range<usize>>,
    /// `path`
    pub path: Option<Range<usize>>,
    /// `query` (after `?`)
    pub query: Option<Range<usize>>,
    /// `fragment` (after `#`)
    pub fragment: Option<Range<usize>>,
}

impl UrlSpans {
    /// Where string component `c` lies; `None` for an absent one and for
    /// the port.
    #[must_use]
    pub fn range(&self, c: UrlComponent) -> Option<Range<usize>> {
        match c {
            UrlComponent::Scheme => self.scheme.clone(),
            UrlComponent::Host => self.host.clone(),
            UrlComponent::Port => None,
            UrlComponent::User => self.user.clone(),
            UrlComponent::Pass => self.pass.clone(),
            UrlComponent::Path => self.path.clone(),
            UrlComponent::Query => self.query.clone(),
            UrlComponent::Fragment => self.fragment.clone(),
        }
    }
}

/// Whether `php_replace_controlchars()` changes `s` (any byte in
/// `0x00..=0x1F` or `0x7F`). Uses SSE2 16 bytes/iter on x86-64 (`len >= 16`)
/// and portable 8-byte SWAR otherwise.
#[must_use]
#[inline]
pub fn has_controlchars(s: &[u8]) -> bool {
    #[cfg(target_arch = "x86_64")]
    if s.len() >= 16 {
        return has_controlchars_sse2(s);
    }
    has_controlchars_swar(s)
}

/// SSE2 16-byte/iter scanner for control characters (`c < 0x20 || c == 0x7f`).
#[cfg(target_arch = "x86_64")]
#[inline]
fn has_controlchars_sse2(s: &[u8]) -> bool {
    use core::arch::x86_64::{
        _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128, _mm_set1_epi8,
        _mm_setzero_si128, _mm_subs_epu8,
    };
    let len = s.len();
    debug_assert!(len >= 16);
    let ptr = s.as_ptr();
    let last = len - 16;

    // SAFETY: SSE2 is guaranteed on baseline x86-64; `len >= 16` ensures every
    // unaligned 16-byte load (`pos < last` and `last = len - 16`) lies within `s`.
    #[allow(clippy::cast_ptr_alignment)]
    unsafe {
        let zero = _mm_setzero_si128();
        let c1f = _mm_set1_epi8(0x1f);
        let c7f = _mm_set1_epi8(0x7f);
        let mut pos = 0usize;
        while pos < last {
            let v = _mm_loadu_si128(ptr.add(pos).cast());
            let lo = _mm_cmpeq_epi8(_mm_subs_epu8(v, c1f), zero);
            let del = _mm_cmpeq_epi8(v, c7f);
            if _mm_movemask_epi8(_mm_or_si128(lo, del)) != 0 {
                return true;
            }
            pos += 16;
        }
        let v = _mm_loadu_si128(ptr.add(last).cast());
        let lo = _mm_cmpeq_epi8(_mm_subs_epu8(v, c1f), zero);
        let del = _mm_cmpeq_epi8(v, c7f);
        _mm_movemask_epi8(_mm_or_si128(lo, del)) != 0
    }
}

/// Portable 8-byte SWAR scanner for control characters (`c < 0x20 || c == 0x7f`).
#[inline]
fn has_controlchars_swar(s: &[u8]) -> bool {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    const HIGH3: u64 = 0xe0e0_e0e0_e0e0_e0e0;
    const DEL: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    let (chunks, rest) = s.as_chunks::<8>();
    for chunk in chunks {
        let word = u64::from_le_bytes(*chunk);
        let high3 = word & HIGH3;
        let xored = word ^ DEL;
        if ((high3.wrapping_sub(LO) & !high3) | (xored.wrapping_sub(LO) & !xored)) & HI != 0 {
            return true;
        }
    }
    rest.iter().any(|&c| c < 0x20 || c == 0x7f)
}

/// `php_replace_controlchars()` in place.
pub fn replace_controlchars_in(s: &mut [u8]) {
    for c in s {
        if *c < 0x20 || *c == 0x7f {
            *c = b'_';
        }
    }
}

/// A single `parse_url()` component value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlPart {
    /// A string component.
    Str(Vec<u8>),
    /// The port (a PHP int).
    Port(u16),
}

impl ParsedUrl {
    /// The present components in the order `parse_url()` adds them to its
    /// result array, keyed by their array keys (`scheme`, `host`, `port`,
    /// `user`, `pass`, `path`, `query`, `fragment`).
    pub fn entries(&self) -> Vec<(&'static str, UrlPart)> {
        [
            UrlComponent::Scheme,
            UrlComponent::Host,
            UrlComponent::Port,
            UrlComponent::User,
            UrlComponent::Pass,
            UrlComponent::Path,
            UrlComponent::Query,
            UrlComponent::Fragment,
        ]
        .into_iter()
        .filter_map(|c| self.component(c).map(|v| (c.key(), v)))
        .collect()
    }

    /// [`ParsedUrl::component`] taking the value out instead of copying it.
    pub fn into_component(self, c: UrlComponent) -> Option<UrlPart> {
        match c {
            UrlComponent::Scheme => self.scheme.map(UrlPart::Str),
            UrlComponent::Host => self.host.map(UrlPart::Str),
            UrlComponent::Port => self.port.map(UrlPart::Port),
            UrlComponent::User => self.user.map(UrlPart::Str),
            UrlComponent::Pass => self.pass.map(UrlPart::Str),
            UrlComponent::Path => self.path.map(UrlPart::Str),
            UrlComponent::Query => self.query.map(UrlPart::Str),
            UrlComponent::Fragment => self.fragment.map(UrlPart::Str),
        }
    }

    /// The value `parse_url($url, $component)` returns for one component;
    /// `None` maps to PHP `null`.
    pub fn component(&self, c: UrlComponent) -> Option<UrlPart> {
        let s = |o: &Option<Vec<u8>>| o.clone().map(UrlPart::Str);
        match c {
            UrlComponent::Scheme => s(&self.scheme),
            UrlComponent::Host => s(&self.host),
            UrlComponent::Port => self.port.map(UrlPart::Port),
            UrlComponent::User => s(&self.user),
            UrlComponent::Pass => s(&self.pass),
            UrlComponent::Path => s(&self.path),
            UrlComponent::Query => s(&self.query),
            UrlComponent::Fragment => s(&self.fragment),
        }
    }
}

/// The `PHP_URL_*` component constants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UrlComponent {
    /// `PHP_URL_SCHEME` (0)
    Scheme = 0,
    /// `PHP_URL_HOST` (1)
    Host = 1,
    /// `PHP_URL_PORT` (2)
    Port = 2,
    /// `PHP_URL_USER` (3)
    User = 3,
    /// `PHP_URL_PASS` (4)
    Pass = 4,
    /// `PHP_URL_PATH` (5)
    Path = 5,
    /// `PHP_URL_QUERY` (6)
    Query = 6,
    /// `PHP_URL_FRAGMENT` (7)
    Fragment = 7,
}

impl UrlComponent {
    /// Maps a `PHP_URL_*` value to a component.
    pub fn from_i64(v: i64) -> Option<Self> {
        Some(match v {
            0 => Self::Scheme,
            1 => Self::Host,
            2 => Self::Port,
            3 => Self::User,
            4 => Self::Pass,
            5 => Self::Path,
            6 => Self::Query,
            7 => Self::Fragment,
            _ => return None,
        })
    }

    /// The key used in `parse_url()`'s result array.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Scheme => "scheme",
            Self::Host => "host",
            Self::Port => "port",
            Self::User => "user",
            Self::Pass => "pass",
            Self::Path => "path",
            Self::Query => "query",
            Self::Fragment => "fragment",
        }
    }
}

/// Result of [`parse_url`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseUrlResult {
    /// The URL could not be parsed: PHP returns `false`.
    Failed,
    /// No component requested (`$component` is `-1` or anything below it):
    /// PHP returns the associative array of [`ParsedUrl::entries`].
    All(ParsedUrl),
    /// A single component was requested; `None` is PHP `null`.
    Component(Option<UrlPart>),
}

/// `parse_url(string $url, int $component = -1): int|string|array|null|false`.
///
/// The VM coerces `$url` to string and `$component` to int.  Throws the
/// `ValueError` "Argument #2 ($component) must be a valid URL component
/// identifier, N given" for an unknown component greater than -1 (only
/// when the URL itself parsed, as in PHP).
pub fn parse_url(url: &[u8], component: i64) -> StdResult<ParseUrlResult> {
    let Some(parsed) = parse_url_ex(url) else {
        return Ok(ParseUrlResult::Failed);
    };
    if component > -1 {
        let Some(c) = UrlComponent::from_i64(component) else {
            return Err(StdError::arg_value(
                "parse_url",
                2,
                "component",
                &format!("must be a valid URL component identifier, {component} given"),
            ));
        };
        return Ok(ParseUrlResult::Component(parsed.into_component(c)));
    }
    Ok(ParseUrlResult::All(parsed))
}

/// `php_replace_controlchars()`: `iscntrl()` bytes become `_`.
fn replace_controlchars(s: &[u8]) -> Vec<u8> {
    s.iter()
        .map(|&c| if c < 0x20 || c == 0x7f { b'_' } else { c })
        .collect()
}

/// `binary_strcspn()`: index of the first byte of `chars` in `str[s..e]`,
/// or `e`. Scans once via SSE2/scalar [`crate::search::strcspn_raw`].
#[inline]
fn binary_strcspn(str: &[u8], s: usize, e: usize, chars: &[u8]) -> usize {
    s + crate::search::strcspn_raw(&str[s..e], chars)
}

#[inline]
fn memchr(str: &[u8], from: usize, to: usize, c: u8) -> Option<usize> {
    crate::search::find_byte(&str[from..to], c).map(|p| from + p)
}

#[inline]
fn memrchr(str: &[u8], from: usize, to: usize, c: u8) -> Option<usize> {
    crate::search::rfind_byte(&str[from..to], c).map(|p| from + p)
}

/// `ZEND_STRTOL(buf, &end, 10)` restricted to a valid port: `None` when no
/// digits were consumed or the value is outside `0..=65535`.
fn parse_port(buf: &[u8]) -> Option<u16> {
    let n = buf.iter().take_while(|b| b.is_ascii_digit()).count();
    if n == 0 {
        return None;
    }
    let mut v: u32 = 0;
    for &d in &buf[..n] {
        v = v.saturating_mul(10).saturating_add(u32::from(d - b'0'));
    }
    u16::try_from(v).ok()
}

fn is_rel_scheme(str: &[u8], s: usize) -> bool {
    s + 1 < str.len() && str[s] == b'/' && str[s + 1] == b'/'
}

#[derive(Clone, Copy)]
enum Step {
    ParsePort(usize),
    ParseHost,
    JustPath,
}

/// The scheme-detection prologue of `php_url_parse_ex2()`.  May fill in
/// `ret.scheme` and advance `s`; `Err(())` means "return `ret` now".
fn parse_scheme(str: &[u8], s: &mut usize, ret: &mut UrlSpans) -> Result<Step, ()> {
    let ue = str.len();
    let Some(e) = memchr(str, 0, ue, b':') else {
        if is_rel_scheme(str, *s) {
            *s += 2;
            return Ok(Step::ParseHost);
        }
        return Ok(Step::JustPath);
    };
    if e == *s {
        // no scheme; starts with a colon: look for a port
        return Ok(Step::ParsePort(e));
    }
    // scheme = 1*[ lowalpha | digit | "+" | "-" | "." ]
    let valid = str[*s..e]
        .iter()
        .all(|&c| c.is_ascii_alphanumeric() || c == b'+' || c == b'.' || c == b'-');
    if !valid {
        if e + 1 < ue && e < binary_strcspn(str, *s, ue, b"?#") {
            return Ok(Step::ParsePort(e));
        } else if is_rel_scheme(str, *s) {
            *s += 2;
            return Ok(Step::ParseHost);
        }
        return Ok(Step::JustPath);
    }
    if e + 1 == ue {
        // only the scheme is available
        ret.scheme = Some(*s..e);
        return Err(());
    }
    if str[e + 1] != b'/' {
        // mailto:, zlib: … may have no slash; but `a.com:80` is a port.
        let mut p = e + 1;
        while p < ue && str[p].is_ascii_digit() {
            p += 1;
        }
        if (p == ue || str[p] == b'/') && (p - e) < 7 {
            return Ok(Step::ParsePort(e));
        }
        ret.scheme = Some(*s..e);
        *s = e + 1;
        return Ok(Step::JustPath);
    }
    ret.scheme = Some(*s..e);
    if e + 2 < ue && str[e + 2] == b'/' {
        *s = e + 3;
        if str[..e].eq_ignore_ascii_case(b"file") && e + 3 < ue && str[e + 3] == b'/' {
            // Windows drive letters: file:///c:/somedir/file.txt
            if e + 5 < ue && str[e + 5] == b':' {
                *s = e + 4;
            }
            return Ok(Step::JustPath);
        }
        Ok(Step::ParseHost)
    } else {
        *s = e + 1;
        Ok(Step::JustPath)
    }
}

/// `php_url_parse_ex2()`: the raw parser behind `parse_url()`.
///
/// Returns `None` where PHP's parser fails (`parse_url()` returns `false`).
/// Control characters in every component are replaced by `_`.
/// Scans the input once up front with SSE2/SWAR [`has_controlchars`]; when
/// clean (the common case), copies component slices directly without
/// per-component control-char scans.
pub fn parse_url_ex(str: &[u8]) -> Option<ParsedUrl> {
    let sp = parse_url_spans(str)?;
    let has_ctrl = has_controlchars(str);
    let text = |r: Option<Range<usize>>| {
        r.map(|r| {
            let slice = &str[r];
            if has_ctrl {
                replace_controlchars(slice)
            } else {
                slice.to_vec()
            }
        })
    };
    Some(ParsedUrl {
        scheme: text(sp.scheme),
        host: text(sp.host),
        port: sp.port,
        user: text(sp.user),
        pass: text(sp.pass),
        path: text(sp.path),
        query: text(sp.query),
        fragment: text(sp.fragment),
    })
}

/// [`parse_url_ex`] giving where each component lies in `str` (before
/// `php_replace_controlchars()`), without copying any.
pub fn parse_url_spans(str: &[u8]) -> Option<UrlSpans> {
    let mut ret = UrlSpans::default();
    let ue = str.len();
    let mut s = 0usize;

    let Ok(mut step) = parse_scheme(str, &mut s, &mut ret) else {
        return Some(ret);
    };

    if let Step::ParsePort(e) = step {
        let p = e + 1;
        let mut pp = p;
        while pp < ue && pp - p < 6 && str[pp].is_ascii_digit() {
            pp += 1;
        }
        step = if pp - p > 0 && pp - p < 6 && (pp == ue || str[pp] == b'/') {
            let port = parse_port(&str[p..pp])?;
            ret.port = Some(port);
            if is_rel_scheme(str, s) {
                s += 2;
            }
            Step::ParseHost
        } else if p == pp && pp == ue {
            return None;
        } else if is_rel_scheme(str, s) {
            s += 2;
            Step::ParseHost
        } else {
            Step::JustPath
        };
    }

    if let Step::ParseHost = step {
        let e = binary_strcspn(str, s, ue, b"/?#");
        // login and password
        if let Some(p) = memrchr(str, s, e, b'@') {
            if let Some(pp) = memchr(str, s, p, b':') {
                ret.user = Some(s..pp);
                ret.pass = Some(pp + 1..p);
            } else {
                ret.user = Some(s..p);
            }
            s = p + 1;
        }
        // port (short-circuited for a bracketed IPv6 address)
        let colon = if s < ue && str[s] == b'[' && str[e - 1] == b']' {
            None
        } else {
            memrchr(str, s, e, b':')
        };
        let host_end = if let Some(p) = colon {
            if ret.port.unwrap_or(0) == 0 {
                let p1 = p + 1;
                if e - p1 > 5 {
                    // a port cannot be longer than 5 characters
                    return None;
                } else if e > p1 {
                    let port = parse_port(&str[p1..e])?;
                    ret.port = Some(port);
                }
            }
            p
        } else {
            e
        };
        // reject the string as a URL without a valid host
        if host_end <= s {
            return None;
        }
        ret.host = Some(s..host_end);
        if e == ue {
            return Some(ret);
        }
        s = e;
    }

    // just_path
    let mut e = ue;
    if let Some(p) = memchr(str, s, e, b'#') {
        ret.fragment = Some(p + 1..e);
        e = p;
    }
    if let Some(p) = memchr(str, s, e, b'?') {
        ret.query = Some(p + 1..e);
        e = p;
    }
    if s < e || s == ue {
        ret.path = Some(s..e);
    }
    Some(ret)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The block-wise encoder against the definition, byte by byte: every
    /// byte value at every place of a block, and every length around the
    /// blocks' sizes.
    #[test]
    fn url_encoding_in_blocks_is_the_bytewise_one() {
        fn plain(s: &[u8], raw: bool) -> Vec<u8> {
            let mut out = Vec::new();
            for &c in s {
                if c.is_ascii_alphanumeric() || b"-_.".contains(&c) || (raw && c == b'~') {
                    out.push(c);
                } else if c == b' ' && !raw {
                    out.push(b'+');
                } else {
                    out.extend_from_slice(format!("%{c:02X}").as_bytes());
                }
            }
            out
        }
        let check = |s: &[u8]| {
            for raw in [false, true] {
                let want = plain(s, raw);
                assert_eq!(super::url_encode_impl(s, raw), want, "{s:?} {raw}");
                let len = super::url_encoded_len(s, raw);
                assert_eq!(len.is_none(), want == s, "{s:?} {raw}");
                assert_eq!(len.unwrap_or(s.len()), want.len(), "{s:?} {raw}");
            }
        };
        for c in 0..=255u8 {
            for at in [0, 7, 15, 16, 31, 32, 40] {
                let mut s = vec![b'a'; 41];
                s[at] = c;
                check(&s);
            }
        }
        let mixed: Vec<u8> = (0..200u8)
            .map(|i| b"aZ09-_.~ /=%\xff"[usize::from(i % 13)])
            .collect();
        for n in 0..mixed.len() {
            check(&mixed[..n]);
            check(&vec![b'x'; n]);
            check(&vec![b' '; n]);
        }
    }

    /// `urldecode()` / `rawurldecode()` edge cases as `/usr/bin/php8.5`
    /// gives them: a lone, incomplete or non-hex `%` is kept; a valid
    /// `%XX` at the end is decoded.
    #[test]
    fn url_decode_edges_match_php() {
        for (input, plus, raw) in [
            ("%", "%", "%"),
            ("%4", "%4", "%4"),
            ("%zz", "%zz", "%zz"),
            ("a+b%41%", "a bA%", "a+bA%"),
            ("%%41", "%A", "%A"),
            ("x%41y+z%2", "xAy z%2", "xAy+z%2"),
            (
                "hello+world+%26+more",
                "hello world & more",
                "hello+world+&+more",
            ),
            ("", "", ""),
        ] {
            assert_eq!(urldecode(input.as_bytes()), plus.as_bytes(), "{input}");
            assert_eq!(rawurldecode(input.as_bytes()), raw.as_bytes(), "{input}");
        }
        // CVE-2026-7258 (GHSA-m8rr-4c36-8gq4): a byte >= 0x80 after `%` is
        // no hex digit and is kept as it is, never looked up in a table.
        for (input, plus, raw) in [
            (&b"%\x80"[..], &b"%\x80"[..], &b"%\x80"[..]),
            (b"%\x80\x80", b"%\x80\x80", b"%\x80\x80"),
            (b"%\xff1", b"%\xff1", b"%\xff1"),
            (b"%1\xff", b"%1\xff", b"%1\xff"),
            (b"%\xc3\xa9", b"%\xc3\xa9", b"%\xc3\xa9"),
            (b"a%\x80+", b"a%\x80 ", b"a%\x80+"),
        ] {
            assert_eq!(urldecode(input), plus, "{input:?}");
            assert_eq!(rawurldecode(input), raw, "{input:?}");
        }
    }

    /// `php_url_encode()`'s byte-at-a-time loop.
    fn reference_encode(s: &[u8], raw: bool) -> Vec<u8> {
        let mut out = Vec::new();
        for &c in s {
            if !raw && c == b' ' {
                out.push(b'+');
            } else if (c < b'0' && c != b'-' && c != b'.')
                || (c < b'A' && c > b'9')
                || (c > b'Z' && c < b'a' && c != b'_')
                || (c > b'z' && (!raw || c != b'~'))
            {
                out.extend_from_slice(&[
                    b'%',
                    HEXCHARS[usize::from(c >> 4)],
                    HEXCHARS[usize::from(c & 15)],
                ]);
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn slice_encoding_matches_the_byte_loop() {
        let all: Vec<u8> = (0..=255).collect();
        let samples: [&[u8]; 6] = [b"", b"abc-_.", b"a b", b"~", b"\xff\x00 /", &all];
        for raw in [false, true] {
            for s in samples {
                let want = reference_encode(s, raw);
                match url_encoded_len(s, raw) {
                    None => assert_eq!(want, s),
                    Some(n) => {
                        assert_eq!(n, want.len());
                        let mut dst = vec![0; n];
                        url_encode_to_slice(s, raw, &mut dst);
                        assert_eq!(dst, want);
                    }
                }
            }
        }
    }

    #[test]
    fn encode_decode() {
        assert_eq!(urlencode(b"a b~c&"), b"a+b%7Ec%26");
        assert_eq!(rawurlencode(b"a b~c&"), b"a%20b~c%26");
        assert_eq!(urldecode(b"a+b%7ec%2"), b"a b~c%2");
        assert_eq!(rawurldecode(b"a+b%41%"), b"a+bA%");
        assert_eq!(urldecode(b"%zz%4"), b"%zz%4");
    }

    #[test]
    fn url_decode_in_place_and_into_match_allocating() {
        let cases: &[&[u8]] = &[
            b"",
            b"plain_ascii_0123",
            b"a+b%7ec%2",
            b"a+b%41%",
            b"%zz%4",
            b"%20%2F%00+hello+world%21",
        ];
        for &src in cases {
            for plus in [false, true] {
                let want = if plus {
                    urldecode(src)
                } else {
                    rawurldecode(src)
                };
                let first = src
                    .iter()
                    .position(|&b| b == b'%' || (plus && b == b'+'))
                    .unwrap_or(src.len());
                let mut buf = src.to_vec();
                let n = url_decode_in_place_from(&mut buf, first, plus);
                buf.truncate(n);
                assert_eq!(buf, want, "in_place({src:?}, {plus})");
                let mut out = Vec::new();
                url_decode_into(src, plus, &mut out);
                assert_eq!(out, want, "into({src:?}, {plus})");
            }
        }
    }

    #[test]
    fn parse_basic() {
        let u = parse_url_ex(b"http://user:pw@host:8080/p/a?q=1#frag").unwrap_or_default();
        assert_eq!(u.scheme.as_deref(), Some(&b"http"[..]));
        assert_eq!(u.host.as_deref(), Some(&b"host"[..]));
        assert_eq!(u.port, Some(8080));
        assert_eq!(u.user.as_deref(), Some(&b"user"[..]));
        assert_eq!(u.pass.as_deref(), Some(&b"pw"[..]));
        assert_eq!(u.path.as_deref(), Some(&b"/p/a"[..]));
        assert_eq!(u.query.as_deref(), Some(&b"q=1"[..]));
        assert_eq!(u.fragment.as_deref(), Some(&b"frag"[..]));
        assert_eq!(u.entries().len(), 8);
        assert!(parse_url_ex(b"http://host:99999").is_none());
        assert!(parse_url_ex(b"//").is_none());
        let e = parse_url(b"x", 8).unwrap_err();
        assert_eq!(
            e.to_string(),
            "parse_url(): Argument #2 ($component) must be a valid URL component identifier, 8 given"
        );
        assert_eq!(
            parse_url(b"x", -5),
            Ok(ParseUrlResult::All(ParsedUrl {
                path: Some(b"x".to_vec()),
                ..ParsedUrl::default()
            }))
        );
    }

    /// SSE2 and SWAR `has_controlchars()` must agree with `c < 0x20 || c == 0x7f`
    /// for every byte `0x00..=0xFF` at every lane offset and buffer length `0..=64`,
    /// and `parse_url_ex()` must replace `0x00..=0x1F | 0x7F` with `'_'` while
    /// preserving printable ASCII and non-ASCII `0x80..=0xFF`.
    #[test]
    fn controlchars_simd_and_parse_url_replacement() {
        for b in 0u8..=255 {
            let expect = b < 0x20 || b == 0x7f;
            for len in 1..=48 {
                for pos in [0usize, 1, 7, 8, 15, 16, 17, 31, 32, len - 1] {
                    if pos >= len {
                        continue;
                    }
                    let mut buf = vec![b'a'; len];
                    buf[pos] = b;
                    assert_eq!(
                        has_controlchars(&buf),
                        expect,
                        "has_controlchars byte={b:#x} len={len} pos={pos}"
                    );
                    assert_eq!(
                        has_controlchars_swar(&buf),
                        expect,
                        "has_controlchars_swar byte={b:#x} len={len} pos={pos}"
                    );
                }
            }
        }
        assert!(!has_controlchars(b""));
        assert!(!has_controlchars(
            b"https://user:pass@example.com:8443/path/to/\xc3\xa9?a=1&b=2#frag-ment"
        ));

        // Control chars 0x00..=0x1F and 0x7F replaced with '_' in every component.
        let raw_url = b"http://u\x00s:p\x1fw@h\x09st:80/p\x0a\x0d/a?q\x7f=1#f\x01\x1e\x80\xff";
        let parsed = parse_url_ex(raw_url).unwrap();
        assert_eq!(parsed.scheme.as_deref(), Some(&b"http"[..]));
        assert_eq!(parsed.user.as_deref(), Some(&b"u_s"[..]));
        assert_eq!(parsed.pass.as_deref(), Some(&b"p_w"[..]));
        assert_eq!(parsed.host.as_deref(), Some(&b"h_st"[..]));
        assert_eq!(parsed.port, Some(80));
        assert_eq!(parsed.path.as_deref(), Some(&b"/p__/a"[..]));
        assert_eq!(parsed.query.as_deref(), Some(&b"q_=1"[..]));
        assert_eq!(parsed.fragment.as_deref(), Some(&b"f__\x80\xff"[..]));

        // Verify replace_controlchars_in matches byte-for-byte on all 256 byte values.
        let mut all: Vec<u8> = (0u8..=255).collect();
        replace_controlchars_in(&mut all);
        for (i, &c) in all.iter().enumerate() {
            let b = u8::try_from(i).unwrap();
            let want = if b < 0x20 || b == 0x7f { b'_' } else { b };
            assert_eq!(c, want, "byte {b:#x}");
        }
    }
}
