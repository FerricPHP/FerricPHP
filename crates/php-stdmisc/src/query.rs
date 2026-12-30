// Derived from php-src main/php_variables.c. Similarity metric to original: 22%
//   Copyright © The PHP Group and Contributors.
//   Authors: Rasmus Lerdorf <rasmus@lerdorf.on.ca>
//            Zeev Suraski <zeev@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Query strings: `http_build_query()` (`ext/standard/http.c`), and the
//! request-variable registration of `main/php_variables.c`
//! (`php_register_variable_ex`, `php_default_treat_data`) behind
//! `parse_str()` and the SAPI's `$_GET`/`$_POST`/`$_COOKIE`.

use crate::sys;
use php_runtime::string::ZStrBuilder;
use php_runtime::{
    ArrayKey, ErrorLevel, HashTable, Obj, RtResult, RuntimeContext, RuntimeError, Value, ZArray,
    ZStr,
};
use php_runtime::{KeyRef, Kind, Owned};

/// `PHP_QUERY_RFC1738`.
pub const PHP_QUERY_RFC1738: i64 = 1;
/// `PHP_QUERY_RFC3986`.
pub const PHP_QUERY_RFC3986: i64 = 2;

/// Object access needed by `http_build_query()`.
pub trait QueryContext: RuntimeContext {
    /// The properties of `obj` that are accessible from the calling scope
    /// (`zend_check_property_access`), in property-table order, with
    /// unmangled names. Uninitialized typed properties are skipped.
    fn accessible_properties(&mut self, obj: &Obj) -> RtResult<Vec<(ArrayKey, Value)>>;

    /// For an enum case: `Some(Some(value))` for a backed enum,
    /// `Some(None)` for a pure enum; `None` if `obj` is not an enum.
    fn enum_case_value(&mut self, obj: &Obj) -> RtResult<Option<Option<Value>>>;

    /// How deeply `http_build_query()` may nest before
    /// `php_url_check_stack_limit()` (`ext/standard/http.c`) throws
    /// "Maximum call stack size reached.".
    fn max_depth(&self) -> usize {
        MAX_DEPTH
    }
}

fn hex_upper(n: u8) -> u8 {
    b"0123456789ABCDEF"[usize::from(n & 15)]
}

/// Bytes `php_url_encode` / `php_raw_url_encode` pass through unchanged:
/// `[0-9A-Za-z_.-]` (bit 0), plus `~` for the raw form (bit 1).
const URL_SAFE: [u8; 256] = {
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

/// Where encoded bytes go: a `Vec<u8>`, or a [`ZStrBuilder`] that becomes
/// the result string without a further copy (`smart_str`).
pub trait ByteOut {
    /// Appends `b`.
    fn put(&mut self, b: &[u8]);
    /// Appends one byte.
    fn put_byte(&mut self, c: u8);
    /// Appends the decimal digits of `n` (`smart_str_append_long`).
    fn put_long(&mut self, n: i64);
    /// Makes room for `n` more bytes (a hint).
    fn reserve_hint(&mut self, _n: usize) {}
}

impl ByteOut for Vec<u8> {
    #[inline]
    fn put(&mut self, b: &[u8]) {
        self.extend_from_slice(b);
    }
    #[inline]
    fn put_byte(&mut self, c: u8) {
        self.push(c);
    }
    #[inline]
    fn put_long(&mut self, n: i64) {
        push_i64(self, n);
    }
    #[inline]
    fn reserve_hint(&mut self, n: usize) {
        self.reserve(n);
    }
}

impl ByteOut for ZStrBuilder {
    #[inline]
    fn put(&mut self, b: &[u8]) {
        self.push_bytes(b);
    }
    #[inline]
    fn put_byte(&mut self, c: u8) {
        self.push(c);
    }
    #[inline]
    fn put_long(&mut self, n: i64) {
        self.push_long(n);
    }
}

/// `php_url_encode` (`raw = false`, RFC 1738) / `php_raw_url_encode`
/// (`raw = true`, RFC 3986) appended to `out`.
#[inline]
pub fn url_encode_into<O: ByteOut + ?Sized>(out: &mut O, s: &[u8], raw: bool) {
    let mask = if raw { 2 } else { 1 };
    out.reserve_hint(s.len() + s.len() / 4);
    let mut run = 0;
    for (i, &c) in s.iter().enumerate() {
        if URL_SAFE[usize::from(c)] & mask != 0 {
            continue;
        }
        out.put(&s[run..i]);
        run = i + 1;
        if c == b' ' && !raw {
            out.put_byte(b'+');
        } else {
            out.put(&[b'%', hex_upper(c >> 4), hex_upper(c)]);
        }
    }
    out.put(&s[run..]);
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Offset of the first `b1` or `b2` in `hay` (SWAR, 8 bytes/step).
#[inline]
fn find_byte2(hay: &[u8], b1: u8, b2: u8) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let p1 = LO * u64::from(b1);
    let p2 = LO * u64::from(b2);
    let (chunks, rest) = hay.as_chunks::<8>();
    let mut off = 0;
    for c in chunks {
        let w = u64::from_le_bytes(*c);
        let w1 = w ^ p1;
        let w2 = w ^ p2;
        let z = ((w1.wrapping_sub(LO) & !w1) | (w2.wrapping_sub(LO) & !w2)) & HI;
        if z != 0 {
            return Some(off + (z.trailing_zeros() / 8) as usize);
        }
        off += 8;
    }
    rest.iter()
        .position(|&c| c == b1 || c == b2)
        .map(|i| off + i)
}

/// Offset of the first `b1`, `b2`, or `b3` in `hay` (SWAR, 8 bytes/step).
#[inline]
fn find_byte3(hay: &[u8], b1: u8, b2: u8, b3: u8) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let p1 = LO * u64::from(b1);
    let p2 = LO * u64::from(b2);
    let p3 = LO * u64::from(b3);
    let (chunks, rest) = hay.as_chunks::<8>();
    let mut off = 0;
    for c in chunks {
        let w = u64::from_le_bytes(*c);
        let w1 = w ^ p1;
        let w2 = w ^ p2;
        let w3 = w ^ p3;
        let z = ((w1.wrapping_sub(LO) & !w1)
            | (w2.wrapping_sub(LO) & !w2)
            | (w3.wrapping_sub(LO) & !w3))
            & HI;
        if z != 0 {
            return Some(off + (z.trailing_zeros() / 8) as usize);
        }
        off += 8;
    }
    rest.iter()
        .position(|&c| c == b1 || c == b2 || c == b3)
        .map(|i| off + i)
}

/// Number of bytes equal to `b` in `hay` (SWAR, 8 bytes/step).
#[inline]
fn count_byte(hay: &[u8], b: u8) -> usize {
    const LO: u64 = 0x0101_0101_0101_0101;
    const LOW7: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    let pat = LO * u64::from(b);
    let (words, rest) = hay.as_chunks::<8>();
    let mut n = 0usize;
    for w in words {
        let x = u64::from_le_bytes(*w) ^ pat;
        let t = ((x & LOW7) + LOW7) | x;
        n += (!t & !LOW7).count_ones() as usize;
    }
    #[allow(clippy::naive_bytecount)]
    let tail = rest.iter().filter(|&&c| c == b).count();
    n + tail
}

/// Stack scratch size for zero-`Vec` URL decoding of short keys and values.
const URL_DEC_STACK: usize = 256;

/// Decodes `s` (whose first `%` or `+` is at `first`) into `dst[..s.len()]`,
/// returning the decoded length.
#[inline]
fn decode_url_into_slice(s: &[u8], first: usize, raw: bool, dst: &mut [u8]) -> usize {
    dst[..first].copy_from_slice(&s[..first]);
    let mut out = first;
    let mut i = first;
    while i < s.len() {
        let c = s[i];
        if c == b'+' && !raw {
            dst[out] = b' ';
            out += 1;
            i += 1;
        } else if c == b'%' && i + 2 < s.len() {
            if let (Some(h), Some(l)) = (hex_val(s[i + 1]), hex_val(s[i + 2])) {
                dst[out] = (h << 4) | l;
                out += 1;
                i += 3;
                continue;
            }
            dst[out] = c;
            out += 1;
            i += 1;
        } else {
            dst[out] = c;
            out += 1;
            i += 1;
        }
    }
    out
}

/// Decodes `s` (whose first `%` or `+` is at `first`) into a freshly
/// allocated `Vec<u8>`.
fn url_decode_from(s: &[u8], first: usize, raw: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    out.extend_from_slice(&s[..first]);
    let mut i = first;
    while i < s.len() {
        let c = s[i];
        if c == b'+' && !raw {
            out.push(b' ');
        } else if c == b'%' && i + 2 < s.len() {
            if let (Some(h), Some(l)) = (hex_val(s[i + 1]), hex_val(s[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
            out.push(c);
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// `php_url_decode()` (`raw = false`: `+` is a space) /
/// `php_raw_url_decode()`.
#[must_use]
pub fn url_decode(s: &[u8], raw: bool) -> Vec<u8> {
    let first = if raw {
        sys::memchr(s, b'%')
    } else {
        find_byte2(s, b'%', b'+')
    };
    match first {
        Some(i) => url_decode_from(s, i, raw),
        None => s.to_vec(),
    }
}

/// Decodes `s` directly into a [`ZStr`] without an intermediate `Vec<u8>`:
/// borrows `s` verbatim when no `%`/`+` is present, decodes via a 256-byte
/// stack buffer for short strings, and writes straight into [`ZStrBuilder`]
/// for longer values.
#[inline]
fn url_decode_to_zstr(s: &[u8], raw: bool) -> ZStr {
    let first = if raw {
        sys::memchr(s, b'%')
    } else {
        find_byte2(s, b'%', b'+')
    };
    let Some(first) = first else {
        return ZStr::new(s);
    };
    if s.len() <= URL_DEC_STACK {
        let mut buf = [0u8; URL_DEC_STACK];
        let n = decode_url_into_slice(s, first, raw, &mut buf);
        ZStr::new(&buf[..n])
    } else {
        url_decode_to_zstr_long(s, first, raw)
    }
}

#[cold]
#[inline(never)]
fn url_decode_to_zstr_long(s: &[u8], first: usize, raw: bool) -> ZStr {
    let mut out = ZStrBuilder::with_capacity(s.len());
    out.push_bytes(&s[..first]);
    let mut i = first;
    while i < s.len() {
        let c = s[i];
        if c == b'+' && !raw {
            out.push(b' ');
            i += 1;
        } else if c == b'%' && i + 2 < s.len() {
            if let (Some(h), Some(l)) = (hex_val(s[i + 1]), hex_val(s[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
            } else {
                out.push(b'%');
                i += 1;
            }
        } else {
            let tail = &s[i + 1..];
            let next = if raw {
                sys::memchr(tail, b'%')
            } else {
                find_byte2(tail, b'%', b'+')
            };
            match next {
                Some(off) => {
                    out.push_bytes(&s[i..i + 1 + off]);
                    i += 1 + off;
                }
                None => {
                    out.push_bytes(&s[i..]);
                    break;
                }
            }
        }
    }
    out.finish()
}

/// Appends the decimal digits of `n` to `out`.
fn push_i64(out: &mut Vec<u8>, n: i64) {
    let mut buf = [0u8; 20];
    let mut pos = buf.len();
    let mut v = n.unsigned_abs();
    loop {
        pos -= 1;
        buf[pos] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    if n < 0 {
        out.push(b'-');
    }
    out.extend_from_slice(&buf[pos..]);
}

/// Recursion bound standing in for the C stack limit check.
pub const MAX_DEPTH: usize = 4096;

struct Builder<'a> {
    out: ZStrBuilder,
    arg_sep: &'a [u8],
    raw: bool,
}

/// The containers being encoded, innermost first (recursion protection),
/// linked through the stack so that the walk allocates nothing.
struct Active<'p> {
    id: usize,
    /// Containers in the chain, this one included.
    len: usize,
    parent: Option<&'p Active<'p>>,
}

impl Active<'_> {
    fn contains(mut chain: Option<&Active<'_>>, id: usize) -> bool {
        while let Some(a) = chain {
            if a.id == id {
                return true;
            }
            chain = a.parent;
        }
        false
    }
}

enum Container {
    Array(ZArray),
    Object(Obj),
}

impl Container {
    fn id(&self) -> usize {
        match self {
            Container::Array(a) => a.addr(),
            Container::Object(o) => o.addr(),
        }
    }
}

impl Builder<'_> {
    #[allow(clippy::too_many_arguments)]
    fn encode_scalar(
        &mut self,
        ctx: &mut (impl QueryContext + ?Sized),
        scalar: &Value,
        key: &ArrayKey,
        num_prefix: Option<&[u8]>,
        key_prefix: Option<&[u8]>,
    ) -> RtResult<()> {
        if !self.out.is_empty() {
            self.out.push_bytes(self.arg_sep);
        }
        if let Some(kp) = key_prefix {
            self.out.push_bytes(kp);
        }
        match key.kind() {
            KeyRef::Str(s) => url_encode_into(&mut self.out, s.as_bytes(), self.raw),
            KeyRef::Int(i) => {
                if let Some(np) = num_prefix {
                    self.out.push_bytes(np);
                }
                self.out.push_long(*i);
            }
        }
        if key_prefix.is_some() {
            self.out.push_bytes(b"%5D");
        }
        self.out.push(b'=');
        let mut owned;
        let mut scalar = scalar;
        loop {
            match scalar.kind() {
                Kind::Str(s) => url_encode_into(&mut self.out, s.as_bytes(), self.raw),
                Kind::Int(i) => self.out.push_long(*i),
                Kind::Float(d) => {
                    let s = php_runtime::float::double_to_string(*d, ctx.precision());
                    url_encode_into(&mut self.out, s.as_bytes(), self.raw);
                }
                Kind::Bool(b) => self.out.push(if *b { b'1' } else { b'0' }),
                Kind::Object(o) => match ctx.enum_case_value(o)? {
                    Some(Some(v)) => {
                        owned = v;
                        scalar = &owned;
                        continue;
                    }
                    _ => {
                        return Err(RuntimeError::ValueError(format!(
                            "Unbacked enum {} cannot be converted to a string",
                            o.class_name()
                        )))
                    }
                },
                _ => {}
            }
            break;
        }
        Ok(())
    }

    fn encode_hash(
        &mut self,
        ctx: &mut (impl QueryContext + ?Sized),
        container: &Container,
        num_prefix: Option<&[u8]>,
        key_prefix: Option<&[u8]>,
        parent: Option<&Active<'_>>,
    ) -> RtResult<()> {
        let id = container.id();
        if Active::contains(parent, id) {
            return Ok(());
        }
        let depth = parent.map_or(0, |p| p.len);
        if depth >= ctx.max_depth() {
            return Err(RuntimeError::Error(
                "Maximum call stack size reached.".into(),
            ));
        }
        let here = Active {
            id,
            len: depth + 1,
            parent,
        };
        let here = Some(&here);
        match container {
            Container::Array(a) => {
                let mut r = Ok(());
                for (key, data) in a {
                    r = self.encode_entry(ctx, key, data, num_prefix, key_prefix, here);
                    if r.is_err() {
                        break;
                    }
                }
                r
            }
            Container::Object(o) => match ctx.accessible_properties(o) {
                Ok(entries) => {
                    let mut r = Ok(());
                    for (key, data) in &entries {
                        r = self.encode_entry(ctx, key, data, num_prefix, key_prefix, here);
                        if r.is_err() {
                            break;
                        }
                    }
                    r
                }
                Err(e) => Err(e),
            },
        }
    }

    fn encode_entry(
        &mut self,
        ctx: &mut (impl QueryContext + ?Sized),
        key: &ArrayKey,
        data: &Value,
        num_prefix: Option<&[u8]>,
        key_prefix: Option<&[u8]>,
        active: Option<&Active<'_>>,
    ) -> RtResult<()> {
        {
            let derefed;
            let data = if let Kind::Reference(r) = data.kind() {
                derefed = r.get();
                &derefed
            } else {
                data
            };
            let nested = match data.kind() {
                Kind::Array(a) => Some(Container::Array(a.clone())),
                Kind::Object(o) => {
                    if ctx.enum_case_value(o)?.is_some() {
                        None
                    } else {
                        ctx.diagnostic(
                            ErrorLevel::Deprecated,
                            "http_build_query(): object values within argument #1 $data to http_build_query() being interpreted as arrays is deprecated, instead the $data argument should be preprocessed with get_object_vars()",
                        )?;
                        Some(Container::Object(o.clone()))
                    }
                }
                _ => None,
            };
            if let Some(child) = nested {
                let mut new_prefix = Vec::with_capacity(32);
                match key.kind() {
                    KeyRef::Str(s) => {
                        if let Some(kp) = key_prefix {
                            new_prefix.extend_from_slice(kp);
                            url_encode_into(&mut new_prefix, s.as_bytes(), self.raw);
                            new_prefix.extend_from_slice(b"%5D%5B");
                        } else {
                            url_encode_into(&mut new_prefix, s.as_bytes(), self.raw);
                            new_prefix.extend_from_slice(b"%5B");
                        }
                    }
                    KeyRef::Int(i) => {
                        if let Some(kp) = key_prefix {
                            new_prefix.extend_from_slice(kp);
                            if let Some(np) = num_prefix {
                                new_prefix.extend_from_slice(np);
                            }
                            push_i64(&mut new_prefix, *i);
                            new_prefix.extend_from_slice(b"%5D%5B");
                        } else {
                            if let Some(np) = num_prefix {
                                new_prefix.extend_from_slice(np);
                            }
                            push_i64(&mut new_prefix, *i);
                            new_prefix.extend_from_slice(b"%5B");
                        }
                    }
                }
                self.encode_hash(ctx, &child, None, Some(&new_prefix), active)?;
            } else if matches!(data.kind(), Kind::Null | Kind::Resource(_)) {
            } else {
                self.encode_scalar(ctx, data, key, num_prefix, key_prefix)?;
            }
        }
        Ok(())
    }
}

/// `http_build_query($data, $numeric_prefix, $arg_separator,
/// $encoding_type)`. `default_separator` is the `arg_separator.output`
/// INI value (an empty value means `&`).
pub fn http_build_query(
    ctx: &mut (impl QueryContext + ?Sized),
    data: &Value,
    numeric_prefix: &[u8],
    arg_separator: Option<&[u8]>,
    encoding_type: i64,
    default_separator: &[u8],
) -> RtResult<ZStr> {
    let container = match data.deref().into_owned() {
        Owned::Array(a) => Container::Array(a),
        Owned::Object(o) => {
            if ctx.enum_case_value(&o)?.is_some() {
                return Err(RuntimeError::TypeError(format!(
                    "http_build_query(): Argument #1 ($data) must not be an enum, {} given",
                    o.class_name()
                )));
            }
            ctx.diagnostic(
                ErrorLevel::Deprecated,
                "http_build_query(): Passing an object for argument #1 $data to http_build_query() is deprecated, call get_object_vars() first instead",
            )?;
            Container::Object(o)
        }
        other => {
            return Err(RuntimeError::TypeError(format!(
                "http_build_query(): Argument #1 ($data) must be of type array, {} given",
                Value::from(other).type_name()
            )))
        }
    };
    let sep: &[u8] = match arg_separator {
        Some(s) => s,
        None if default_separator.is_empty() => b"&",
        None => default_separator,
    };
    let mut b = Builder {
        out: ZStrBuilder::new(),
        arg_sep: sep,
        raw: encoding_type == PHP_QUERY_RFC3986,
    };
    let np = (!numeric_prefix.is_empty()).then_some(numeric_prefix);
    b.encode_hash(ctx, &container, np, None, None)?;
    Ok(b.out.finish())
}

/// Nesting [`encode_plain`] follows (deeper is the general encoder's).
const PLAIN_MAX_DEPTH: usize = 64;
/// Output [`encode_plain`] builds before leaving the call to the general
/// encoder, which checks `memory_limit` as the buffer grows.
const PLAIN_MAX_OUTPUT: usize = 16 * 1024;

/// How [`encode_plain`] writes.
struct Plain<'a> {
    arg_sep: &'a [u8],
    raw: bool,
    precision: i64,
}

/// `http_build_query()` of an array of scalars (strings, integers, floats,
/// booleans, `null`) and arrays of these, which needs no context: no
/// object, reference or resource, so no diagnostic, no cycle and no
/// property access. The same bytes as [`http_build_query`] writes for it.
/// `None` when the data holds anything else, nests deeper than 64 levels
/// or produces more than 16 KiB, which the general encoder handles.
/// `arg_separator` is the separator in use (the explicit argument, else the
/// `arg_separator.output` INI value, `&` when that is empty).
#[must_use]
pub fn encode_plain(
    data: &ZArray,
    numeric_prefix: &[u8],
    arg_separator: &[u8],
    encoding_type: i64,
    precision: i64,
) -> Option<ZStr> {
    let cfg = Plain {
        arg_sep: arg_separator,
        raw: encoding_type == PHP_QUERY_RFC3986,
        precision,
    };
    let mut out = ZStrBuilder::new();
    let np = (!numeric_prefix.is_empty()).then_some(numeric_prefix);
    if plain_hash(&mut out, data, np, None, &cfg, 1) {
        Some(out.finish())
    } else {
        None
    }
}

/// [`Builder::encode_hash`] over plain values; `false` to decline.
fn plain_hash(
    out: &mut ZStrBuilder,
    a: &ZArray,
    num_prefix: Option<&[u8]>,
    key_prefix: Option<&[u8]>,
    cfg: &Plain<'_>,
    depth: usize,
) -> bool {
    if depth > PLAIN_MAX_DEPTH {
        return false;
    }
    for (key, data) in a {
        match data.kind() {
            Kind::Null => {}
            Kind::Array(child) => {
                let mut new_prefix = Vec::with_capacity(32);
                if let Some(kp) = key_prefix {
                    new_prefix.extend_from_slice(kp);
                }
                match key.kind() {
                    KeyRef::Str(s) => url_encode_into(&mut new_prefix, s.as_bytes(), cfg.raw),
                    KeyRef::Int(i) => {
                        if let Some(np) = num_prefix {
                            new_prefix.extend_from_slice(np);
                        }
                        push_i64(&mut new_prefix, *i);
                    }
                }
                new_prefix.extend_from_slice(if key_prefix.is_some() {
                    b"%5D%5B"
                } else {
                    b"%5B"
                });
                if !plain_hash(out, child, None, Some(&new_prefix), cfg, depth + 1) {
                    return false;
                }
            }
            Kind::Str(_) | Kind::Int(_) | Kind::Float(_) | Kind::Bool(_) => {
                if !out.is_empty() {
                    out.push_bytes(cfg.arg_sep);
                }
                if let Some(kp) = key_prefix {
                    out.push_bytes(kp);
                }
                match key.kind() {
                    KeyRef::Str(s) => url_encode_into(out, s.as_bytes(), cfg.raw),
                    KeyRef::Int(i) => {
                        if let Some(np) = num_prefix {
                            out.push_bytes(np);
                        }
                        out.push_long(*i);
                    }
                }
                if key_prefix.is_some() {
                    out.push_bytes(b"%5D");
                }
                out.push(b'=');
                match data.kind() {
                    Kind::Str(s) => url_encode_into(out, s.as_bytes(), cfg.raw),
                    Kind::Int(i) => out.push_long(*i),
                    Kind::Float(d) => {
                        let s = php_runtime::float::double_to_string(*d, cfg.precision);
                        url_encode_into(out, s.as_bytes(), cfg.raw);
                    }
                    Kind::Bool(b) => out.push(if *b { b'1' } else { b'0' }),
                    _ => {}
                }
            }
            _ => return false,
        }
        if out.len() > PLAIN_MAX_OUTPUT {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------- variables

/// `ZEND_HAS_OOM()` as the embedding SAPI reports it (see
/// [`set_oom_pending_hook`]); without a hook nothing is ever pending.
static OOM_PENDING: std::sync::OnceLock<fn() -> bool> = std::sync::OnceLock::new();

/// Installs the `ZEND_HAS_OOM()` check of the registration loops: the
/// SAPI that links the `memory_limit` allocator passes its "a violation is
/// pending" query, so that parsing a request stops as soon as the soft
/// limit is crossed (`main/php_variables.c`), long before the hard one.
/// Only the first call takes effect.
pub fn set_oom_pending_hook(hook: fn() -> bool) {
    let _ = OOM_PENDING.set(hook);
}

/// `ZEND_HAS_OOM()`.
fn oom_pending() -> bool {
    OOM_PENDING.get().is_some_and(|pending| pending())
}

/// Settings for variable registration (`PG(...)` INI values).
#[derive(Debug, Clone)]
pub struct InputSettings {
    /// `arg_separator.input` (a set of separator characters).
    pub arg_separator_input: Vec<u8>,
    /// `max_input_vars`.
    pub max_input_vars: i64,
    /// `max_input_nesting_level`.
    pub max_input_nesting_level: i64,
    /// `display_errors` (the nesting warning is only shown when off).
    pub display_errors: bool,
}

impl Default for InputSettings {
    fn default() -> Self {
        InputSettings {
            arg_separator_input: b"&".to_vec(),
            max_input_vars: 1000,
            max_input_nesting_level: 64,
            display_errors: true,
        }
    }
}

/// Which request data is being parsed (`PARSE_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseKind {
    /// `PARSE_GET` (`$_GET` from the query string).
    Get,
    /// `PARSE_COOKIE` (`;`-separated, raw-url-decoded values, first
    /// cookie of a name wins, leading whitespace removed).
    Cookie,
    /// `PARSE_STRING` (`parse_str()`).
    String,
    /// `PARSE_POST` (`application/x-www-form-urlencoded` bodies).
    Post,
}

/// `php_is_forbidden_variable_name()`.
fn is_forbidden_name(mangled: &[u8], pre_mangled: &[u8]) -> bool {
    for prefix in [&b"__Host-"[..], b"__Secure-"] {
        if mangled.starts_with(prefix) && !pre_mangled.starts_with(prefix) {
            return true;
        }
    }
    false
}

/// Options of [`register_variable_ex`].
#[derive(Debug, Clone, Copy)]
pub struct RegisterOptions<'a> {
    /// `max_input_nesting_level`.
    pub max_nesting_level: i64,
    /// `display_errors`.
    pub display_errors: bool,
    /// Registering into the `$_COOKIE` array: existing names are kept.
    pub cookie: bool,
    /// Prefix of the nesting-level warning (e.g. `"parse_str(): "`).
    pub warning_prefix: &'a str,
}

/// INI settings needed by [`parse_str_fast`] when `arg_separator.input` is
/// `"&"` and no default input filter is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastParseOptions {
    /// `max_input_vars`.
    pub max_input_vars: i64,
    /// `max_input_nesting_level`.
    pub max_input_nesting_level: i64,
    /// `display_errors` (the nesting warning is only shown when off).
    pub display_errors: bool,
}

/// Descends into the array stored in `slot`, replacing non-arrays with a
/// new mutable empty array (`array_init_singleton` / `SEPARATE_ARRAY`).
#[inline]
fn as_table(slot: &mut php_runtime::Slot) -> &mut HashTable {
    if let Kind::Reference(r) = slot.kind() {
        // Request arrays never contain references; detach defensively.
        let v = r.get();
        slot.set(v);
    }
    if slot.as_array().is_none() {
        slot.set(Value::Array(ZArray::init()));
    }
    slot.as_array_mut()
        .unwrap_or_else(|| unreachable!("slot was just made an array"))
}

/// Stack scratch capacity (excluding the trailing NUL sentinel) for parsing
/// bracketed/mangled variable names without a heap `Vec<u8>`.
const KEY_STACK_CAP: usize = 128;

/// `php_register_variable_ex($var_name, $val, $track_vars_array)`: the
/// variable-name mangling (` ` and `.` become `_`, `[...]` array syntax,
/// unterminated `[` becomes `_`), nesting limits and `__Host-`/`__Secure-`
/// protection.
pub fn register_variable_ex(
    var_name: &[u8],
    val: Value,
    track: &mut ZArray,
    opts: &RegisterOptions<'_>,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<()> {
    // C string semantics.
    let var_name = match sys::memchr(var_name, 0) {
        Some(i) => &var_name[..i],
        None => var_name,
    };
    let var_name = strip_leading_spaces(var_name);
    if var_name.is_empty() || var_name[0] == b'[' {
        return Ok(());
    }
    register_var_trimmed_no_nul(var_name, val, track.make_mut(), opts, ctx)
}

#[inline]
fn strip_leading_spaces(var_name: &[u8]) -> &[u8] {
    if var_name.first() == Some(&b' ') {
        let start = var_name
            .iter()
            .position(|&c| c != b' ')
            .unwrap_or(var_name.len());
        &var_name[start..]
    } else {
        var_name
    }
}

/// Registers `var_name` (which may contain an embedded NUL after URL decoding)
/// directly into `table`.
#[inline]
fn register_var_into_table(
    var_name: &[u8],
    val: Value,
    table: &mut HashTable,
    opts: &RegisterOptions<'_>,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<()> {
    let var_name = match sys::memchr(var_name, 0) {
        Some(i) => &var_name[..i],
        None => var_name,
    };
    register_var_no_nul(var_name, val, table, opts, ctx)
}

/// Registers `var_name` (known to contain no NUL bytes) directly into `table`.
#[inline]
fn register_var_no_nul(
    var_name: &[u8],
    val: Value,
    table: &mut HashTable,
    opts: &RegisterOptions<'_>,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<()> {
    let var_name = strip_leading_spaces(var_name);
    if var_name.is_empty() || var_name[0] == b'[' {
        return Ok(());
    }
    register_var_trimmed_no_nul(var_name, val, table, opts, ctx)
}

/// Registers non-empty `var_name` (no NUL bytes, no leading `' '`, does not
/// start with `'['`) directly into `table`.
#[inline]
fn register_var_trimmed_no_nul(
    var_name: &[u8],
    val: Value,
    table: &mut HashTable,
    opts: &RegisterOptions<'_>,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<()> {
    if find_byte3(var_name, b' ', b'.', b'[').is_none() {
        // Flat unmangled key: `mangled == pre_mangled`, so `is_forbidden_name`
        // can never trigger.
        let key = ArrayKey::from_bytes(var_name);
        if opts.cookie && table.contains_key(&key) {
            return Ok(());
        }
        table.insert(key, val);
        return Ok(());
    }
    if var_name.len() <= KEY_STACK_CAP {
        let mut buf = [0u8; KEY_STACK_CAP + 1];
        buf[..var_name.len()].copy_from_slice(var_name);
        buf[var_name.len()] = 0;
        register_mangled_buf(&mut buf[..=var_name.len()], var_name, val, table, opts, ctx)
    } else {
        register_mangled_heap(var_name, val, table, opts, ctx)
    }
}

#[cold]
#[inline(never)]
fn register_mangled_heap(
    var_name: &[u8],
    val: Value,
    table: &mut HashTable,
    opts: &RegisterOptions<'_>,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<()> {
    let mut buf = Vec::with_capacity(var_name.len() + 1);
    buf.extend_from_slice(var_name);
    buf.push(0);
    register_mangled_buf(&mut buf, var_name, val, table, opts, ctx)
}

/// Parses and registers a variable name that contains `' '`, `'.'`, or `'['`
/// using the caller-provided NUL-terminated scratch slice `buf`.
#[allow(clippy::too_many_lines)]
fn register_mangled_buf(
    buf: &mut [u8],
    var_name: &[u8],
    val: Value,
    root: &mut HashTable,
    opts: &RegisterOptions<'_>,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<()> {
    let at = |buf: &[u8], i: usize| buf.get(i).copied().unwrap_or(0);
    let cstr_len = |buf: &[u8], from: usize| {
        if from >= buf.len() {
            return 0;
        }
        sys::memchr(&buf[from..], 0).unwrap_or(buf.len() - from)
    };

    let mut is_array = false;
    let mut ip = 0usize;
    let mut p = 0usize;
    while buf[p] != 0 {
        if buf[p] == b' ' || buf[p] == b'.' {
            buf[p] = b'_';
        } else if buf[p] == b'[' {
            is_array = true;
            ip = p;
            buf[p] = 0;
            break;
        }
        p += 1;
    }
    let var_len = p;
    if var_len == 0 {
        return Ok(());
    }

    if !is_array {
        plain_var(root, buf, Some((0, var_len)), val, var_name, opts, true);
        return Ok(());
    }

    {
        let mut table: &mut HashTable = root;
        // Whether `table` is still the track array itself (`symtable1 ==
        // PG(http_globals)[TRACK_VARS_COOKIE]` for cookies).
        let mut top_level = true;
        // `index` is a (start, len) slice of `buf`, `None` = append.
        let mut index: Option<(usize, usize)> = Some((0, var_len));
        let mut nest_level = 0i64;
        loop {
            nest_level += 1;
            if nest_level > opts.max_nesting_level {
                break;
            }
            // Each level retains an array, so stop once over the limit.
            if oom_pending() {
                return Ok(());
            }
            ip += 1;
            let index_s = ip;
            let cur_b = at(buf, ip);
            if cur_b.is_ascii_whitespace() || cur_b == 0x0b {
                ip += 1;
            }
            let new_index = if at(buf, ip) == b']' {
                None
            } else {
                let seg_end = ip + cstr_len(buf, ip);
                match sys::memchr(&buf[ip..seg_end], b']') {
                    None => {
                        // Not an index: un-terminate the var name.
                        buf[index_s - 1] = b'_';
                        let mut q = index_s;
                        while buf[q] != 0 {
                            if matches!(buf[q], b' ' | b'.' | b'[') {
                                buf[q] = b'_';
                            }
                            q += 1;
                        }
                        index = index.map(|(s, _)| (s, cstr_len(buf, s)));
                        plain_var(table, buf, index, val, var_name, opts, top_level);
                        return Ok(());
                    }
                    Some(off) => {
                        ip += off;
                        buf[ip] = 0;
                        Some((index_s, ip - index_s))
                    }
                }
            };
            table = match index {
                None => {
                    let Ok(slot) = table.push_mut(Value::Array(ZArray::init())) else {
                        return Ok(());
                    };
                    as_table(slot)
                }
                Some((s, l)) => {
                    let name = &buf[s..s + l];
                    if is_forbidden_name(name, var_name) {
                        return Ok(());
                    }
                    let key = ArrayKey::from_bytes(name);
                    if let (false, KeyRef::Int(k)) = (top_level, key.kind()) {
                        table.singleton_key(*k);
                    }
                    as_table(table.lookup(key))
                }
            };
            top_level = false;
            index = new_index;
            ip += 1;
            if at(buf, ip) == b'[' {
                buf[ip] = 0;
            } else {
                plain_var(table, buf, index, val, var_name, opts, false);
                return Ok(());
            }
        }
    }

    // Reached only when `nest_level > opts.max_nesting_level`.
    let top = ArrayKey::from_bytes(&buf[..var_len]);
    root.remove(&top);
    if !opts.display_errors {
        ctx.diagnostic(
            ErrorLevel::Warning,
            &format!(
                "{}Input variable nesting level exceeded {}. To increase the limit change max_input_nesting_level in php.ini.",
                opts.warning_prefix, opts.max_nesting_level
            ),
        )?;
    }
    Ok(())
}

/// The `plain_var:` tail of `php_register_variable_ex()`.  A duplicate
/// cookie name is skipped only in `$_COOKIE` itself (rfc2965: the more
/// specific path comes first); nested arrays keep the last value.
fn plain_var(
    table: &mut HashTable,
    buf: &[u8],
    index: Option<(usize, usize)>,
    val: Value,
    var_name: &[u8],
    opts: &RegisterOptions<'_>,
    top_level: bool,
) {
    match index {
        None => {
            let _ = table.push(val);
        }
        Some((s, l)) => {
            let name = &buf[s..s + l];
            if is_forbidden_name(name, var_name) {
                return;
            }
            let key = ArrayKey::from_bytes(name);
            if opts.cookie && top_level && table.contains_key(&key) {
                return;
            }
            if let (false, KeyRef::Int(k)) = (top_level, key.kind()) {
                table.singleton_key(*k);
            }
            table.insert(key, val);
        }
    }
}

/// `php_strtok_r()` over a separator set.
fn strtok<'a>(s: &'a [u8], seps: &'a [u8]) -> impl Iterator<Item = &'a [u8]> {
    s.split(move |c| seps.contains(c)).filter(|t| !t.is_empty())
}

/// Single-pass `&`/`=` parser for `PARSE_STRING` and `PARSE_GET` when
/// `arg_separator.input == "&"` and no `InputFilter` callback is installed.
///
/// `data` must contain no literal NUL bytes (the caller either rejected NULs
/// with `ValueError` or truncated at the first NUL).
fn parse_amp_pairs(
    data: &[u8],
    table: &mut HashTable,
    max_input_vars: i64,
    reg_opts: &RegisterOptions<'_>,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<()> {
    let mut count = 0i64;
    let mut rest = data;
    let mut name_buf = [0u8; URL_DEC_STACK];
    while !rest.is_empty() {
        let var = match sys::memchr(rest, b'&') {
            Some(i) => {
                let v = &rest[..i];
                rest = &rest[i + 1..];
                v
            }
            None => {
                let v = rest;
                rest = &[];
                v
            }
        };
        if var.is_empty() {
            continue;
        }
        count += 1;
        if count > max_input_vars {
            ctx.diagnostic(
                ErrorLevel::Warning,
                &format!(
                    "{}Input variables exceeded {max_input_vars}. To increase the limit change max_input_vars in php.ini.",
                    reg_opts.warning_prefix
                ),
            )?;
            break;
        }
        let (raw_name, raw_val) = match sys::memchr(var, b'=') {
            Some(i) => (&var[..i], &var[i + 1..]),
            None => (var, &b""[..]),
        };
        if raw_name.is_empty() {
            continue;
        }
        let val = Value::Str(url_decode_to_zstr(raw_val, false));
        match find_byte2(raw_name, b'%', b'+') {
            None => {
                register_var_no_nul(raw_name, val, table, reg_opts, ctx)?;
            }
            Some(first) if raw_name.len() <= name_buf.len() => {
                let n = decode_url_into_slice(raw_name, first, false, &mut name_buf);
                register_var_into_table(&name_buf[..n], val, table, reg_opts, ctx)?;
            }
            Some(first) => {
                let decoded = url_decode_from(raw_name, first, false);
                register_var_into_table(&decoded, val, table, reg_opts, ctx)?;
            }
        }
    }
    Ok(())
}

/// An `input_filter` hook (`sapi_module.input_filter`, e.g. ext/filter):
/// receives the kind, the (decoded) name and value, returns the value to
/// register or `None` to drop the variable.
pub type InputFilter<'a> = &'a mut dyn FnMut(ParseKind, &[u8], Vec<u8>) -> Option<Vec<u8>>;

/// `php_default_treat_data()` for `PARSE_GET`, `PARSE_COOKIE` and
/// `PARSE_STRING`, and the `application/x-www-form-urlencoded` POST
/// handler for `PARSE_POST`: registers every variable of `data` into
/// `track`. `func` names the function for warnings (`"parse_str"`), or is
/// empty during request startup.
pub fn treat_data(
    kind: ParseKind,
    data: &[u8],
    track: &mut ZArray,
    settings: &InputSettings,
    func: &str,
    filter: Option<InputFilter<'_>>,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<()> {
    let result = register_all(kind, data, track, settings, func, filter, ctx);
    // `$_GET`, `$_POST` and `$_COOKIE` are made by `array_init_singleton()`,
    // the array of `parse_str()` is not.
    if kind != ParseKind::String && !track.is_empty() {
        track.make_mut().settle_singleton();
    }
    result
}

/// The variables of [`treat_data`].
fn register_all(
    kind: ParseKind,
    data: &[u8],
    track: &mut ZArray,
    settings: &InputSettings,
    func: &str,
    mut filter: Option<InputFilter<'_>>,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<()> {
    let owned_prefix;
    let prefix: &str = match func {
        "" => "PHP Request Startup: ",
        "parse_str" => "parse_str(): ",
        _ => {
            owned_prefix = format!("{func}(): ");
            &owned_prefix
        }
    };
    let opts = RegisterOptions {
        max_nesting_level: settings.max_input_nesting_level,
        display_errors: settings.display_errors,
        cookie: kind == ParseKind::Cookie,
        warning_prefix: prefix,
    };
    if kind == ParseKind::Post {
        return treat_post(data, track, settings, &opts, filter, ctx);
    }
    // The buffer is a C string.
    let data = match sys::memchr(data, 0) {
        Some(i) => &data[..i],
        None => data,
    };
    let seps: &[u8] = if kind == ParseKind::Cookie {
        b";"
    } else {
        &settings.arg_separator_input
    };
    if kind != ParseKind::Cookie && filter.is_none() && seps == b"&" {
        if data.is_empty() {
            return Ok(());
        }
        return parse_amp_pairs(data, track.make_mut(), settings.max_input_vars, &opts, ctx);
    }
    let mut count = 0i64;
    let mut name_buf = [0u8; URL_DEC_STACK];
    for var in strtok(data, seps) {
        let (mut name, value) = match sys::memchr(var, b'=') {
            Some(i) => (&var[..i], &var[i + 1..]),
            None => (var, &b""[..]),
        };
        if kind == ParseKind::Cookie {
            let skip = name
                .iter()
                .position(|&c| !matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'));
            match skip {
                Some(n) => name = &name[n..],
                None => continue,
            }
            if name.is_empty() {
                continue;
            }
        }
        count += 1;
        if count > settings.max_input_vars {
            ctx.diagnostic(
                ErrorLevel::Warning,
                &format!(
                    "{prefix}Input variables exceeded {}. To increase the limit change max_input_vars in php.ini.",
                    settings.max_input_vars
                ),
            )?;
            break;
        }
        let name_heap: Vec<u8>;
        let decoded_name: &[u8] = if kind == ParseKind::Cookie {
            name
        } else {
            match find_byte2(name, b'%', b'+') {
                None => name,
                Some(first) if name.len() <= name_buf.len() => {
                    let n = decode_url_into_slice(name, first, false, &mut name_buf);
                    &name_buf[..n]
                }
                Some(first) => {
                    name_heap = url_decode_from(name, first, false);
                    &name_heap
                }
            }
        };
        let raw_val_decode = kind == ParseKind::Cookie;
        let val = match filter.as_mut() {
            Some(f) => {
                let v = url_decode(value, raw_val_decode);
                match f(kind, decoded_name, v) {
                    Some(v) => ZStr::new(&v),
                    None => continue,
                }
            }
            None => url_decode_to_zstr(value, raw_val_decode),
        };
        register_variable_ex(decoded_name, Value::Str(val), track, &opts, ctx)?;
    }
    Ok(())
}

/// `SAPI_POST_HANDLER_BUFSIZ` (`BUFSIZ`, 8192 with glibc): how much of the
/// body `php_std_post_handler()` reads at a time.
const POST_READ_CHUNK: usize = 8192;

/// `SMART_STR_PAGE`: a `smart_str` grows a whole page at a time.
const SMART_STR_PAGE: usize = 4096;

/// `SMART_STR_OVERHEAD` on a 64-bit build: the string header and the
/// terminating NUL a `smart_str` allocation carries beside its bytes.
const SMART_STR_OVERHEAD: usize = 25;

/// `php_std_post_handler()`: the body is read a chunk at a time into a
/// buffer that keeps what is not parsed yet (`post_data.str`), and after
/// each chunk the complete variables in it (each ended by `&`) are
/// registered ([`add_post_vars`]); the rest when the body ends. The buffer
/// counts towards `memory_limit` as php-src's does, so a variable too big
/// for the limit stops the parse while it is read, as there; every step
/// that allocates is followed by php-src's `ZEND_HAS_OOM()` check, which
/// ends the parse.
fn treat_post(
    data: &[u8],
    track: &mut ZArray,
    settings: &InputSettings,
    opts: &RegisterOptions<'_>,
    mut filter: Option<InputFilter<'_>>,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<()> {
    let mut vars = PostVars {
        buf: Vec::new(),
        scanned: 0,
        count: 0,
    };
    let mut pos = 0;
    let mut finalized = false;
    while pos < data.len() {
        let chunk = &data[pos..(pos + POST_READ_CHUNK).min(data.len())];
        pos += chunk.len();
        smart_str_append(&mut vars.buf, chunk);
        if oom_pending() {
            return Ok(());
        }
        // A short chunk (< `POST_READ_CHUNK`) ends the stream immediately,
        // avoiding an unnecessary `drain(..ptr)` memmove and second pass.
        let eof = chunk.len() < POST_READ_CHUNK;
        if !add_post_vars(&mut vars, eof, track, settings, opts, &mut filter, ctx)? {
            return Ok(());
        }
        if eof {
            finalized = true;
            break;
        }
    }
    // `if (post_data.str.s)`: anything was read (and ended on a chunk boundary).
    if !data.is_empty() && !finalized {
        add_post_vars(&mut vars, true, track, settings, opts, &mut filter, ctx)?;
    }
    Ok(())
}

/// `post_var_data_t`: the read buffer, how much of its first variable has
/// been searched for its end already (`already_scanned`), and the
/// variables registered so far (`cnt`).
struct PostVars {
    buf: Vec<u8>,
    scanned: usize,
    count: i64,
}

/// `smart_str_appendl()`: appends `bytes` to `buf`, which grows as a
/// `smart_str` does (`SMART_STR_NEW_LEN`: the needed length with the
/// string's overhead, rounded up to a whole page).
fn smart_str_append(buf: &mut Vec<u8>, bytes: &[u8]) {
    let need = buf.len() + bytes.len();
    if need > buf.capacity() {
        let new_cap = (need + SMART_STR_OVERHEAD).div_ceil(SMART_STR_PAGE) * SMART_STR_PAGE
            - SMART_STR_OVERHEAD;
        buf.reserve_exact(new_cap - buf.len());
    }
    buf.extend_from_slice(bytes);
}

/// `add_post_vars()` with its `add_post_var()` loop: registers the
/// complete variables at the front of the buffer (every one when `eof`),
/// then moves what is left to its front. `false` when the parse must stop:
/// a pending OOM, or more than `max_input_vars` variables (warned).
#[allow(clippy::too_many_arguments)] // the handler's state and php-src's parameters
fn add_post_vars(
    vars: &mut PostVars,
    eof: bool,
    track: &mut ZArray,
    settings: &InputSettings,
    opts: &RegisterOptions<'_>,
    filter: &mut Option<InputFilter<'_>>,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<bool> {
    let mut ptr = 0;
    let mut name_buf = [0u8; URL_DEC_STACK];
    while ptr < vars.buf.len() {
        let start = ptr + vars.scanned;
        let vsep = match sys::memchr(&vars.buf[start..], b'&') {
            Some(i) => start + i,
            None if !eof => {
                vars.scanned = vars.buf.len() - ptr;
                break;
            }
            None => vars.buf.len(),
        };
        let var = &vars.buf[ptr..vsep];
        let (k, v) = match sys::memchr(var, b'=') {
            Some(i) => (&var[..i], &var[i + 1..]),
            None => (var, &b""[..]),
        };
        let name_heap: Vec<u8>;
        let name: &[u8] = match find_byte2(k, b'%', b'+') {
            None => k,
            Some(first) if k.len() <= name_buf.len() => {
                let n = decode_url_into_slice(k, first, false, &mut name_buf);
                &name_buf[..n]
            }
            Some(first) => {
                name_heap = url_decode_from(k, first, false);
                &name_heap
            }
        };
        // The value's `estrndup()` copy, then the registration, each
        // followed by a `ZEND_HAS_OOM()` check that ends the parse (the
        // variable is not counted).
        if let Some(f) = filter.as_mut() {
            let val = url_decode(v, false);
            if oom_pending() {
                return Ok(false);
            }
            if let Some(val) = f(ParseKind::Post, name, val) {
                register_variable_ex(name, Value::Str(ZStr::new(val)), track, opts, ctx)?;
            }
        } else {
            let val = url_decode_to_zstr(v, false);
            if oom_pending() {
                return Ok(false);
            }
            register_variable_ex(name, Value::Str(val), track, opts, ctx)?;
        }
        if oom_pending() {
            return Ok(false);
        }
        ptr = vsep + usize::from(vsep != vars.buf.len());
        vars.scanned = 0;
        vars.count += 1;
        if vars.count > settings.max_input_vars {
            ctx.diagnostic(
                ErrorLevel::Warning,
                &format!(
                    "{}Input variables exceeded {}. To increase the limit change max_input_vars in php.ini.",
                    opts.warning_prefix, settings.max_input_vars
                ),
            )?;
            return Ok(false);
        }
        if oom_pending() {
            return Ok(false);
        }
    }
    if oom_pending() {
        return Ok(false);
    }
    if !eof && ptr != 0 {
        if ptr == vars.buf.len() {
            vars.buf.clear();
        } else {
            // The `memmove()` of the unparsed rest to the buffer's front.
            vars.buf.drain(..ptr);
        }
    }
    Ok(true)
}

/// Whether the first `&`-separated pair of `input` has a name of letters,
/// digits and `_` that starts with a letter: stored as it is, always.
fn first_name_is_plain(input: &[u8]) -> bool {
    let end = input
        .iter()
        .position(|&c| c == b'=' || c == b'&')
        .unwrap_or(input.len());
    input[..end].first().is_some_and(u8::is_ascii_alphabetic)
        && input[..end]
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || c == b'_')
}

/// Fast zero-copy `parse_str($string, &$result)` for the common case where
/// `arg_separator.input` is `"&"` and no default input filter is active.
///
/// # Observability invariants
/// - Embedded NUL bytes in `input` raise `ValueError` identically to C's
///   `Z_PARAM_PATH` check.
/// - Empty `input` returns a fresh refcount-1 `ZArray::init()` (observable via
///   `debug_zval_dump()`, not the shared empty array).
/// - Pre-sizing via `HashTable::with_capacity_mixed` is capped at
///   `max_input_vars.min(1024)` and only allocates a block on first insert,
///   preserving `memory_limit` and empty-result behavior. It is done only
///   when the first variable is sure to be stored under a string key: an
///   integer key first (`1=a&2=b`) can make the array a list with holes, by
///   the size C starts with (`array_init`), which `array_rand()` shows.
/// - Enforces `max_input_vars` on every non-empty `&`-delimited segment
///   (including `=val`), `max_input_nesting_level` (dropping the top-level
///   variable and suppressing the warning when `display_errors` is on),
///   `oom_pending()`, leading-space stripping, `' '`/`.`/unterminated-`[` ->
///   `_` mangling, `__Host-`/`__Secure-` forbidden-mangling checks, numeric
///   string key normalization, `a[]` auto-indexing, C-string NUL truncation
///   for URL-decoded keys, and binary-safe `%00` preservation for values.
pub fn parse_str_fast(
    input: &[u8],
    opts: FastParseOptions,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<ZArray> {
    if sys::memchr(input, 0).is_some() {
        return Err(RuntimeError::ValueError(
            "parse_str(): Argument #1 ($string) must not contain any null bytes".into(),
        ));
    }
    // `array_init(&tmp)`: a new array even for an empty query.
    if input.is_empty() {
        return Ok(ZArray::init());
    }
    let max_vars_cap = usize::try_from(opts.max_input_vars).unwrap_or(0);
    // `MIN_SIZE` is 8, and >= 9 non-empty `&`-separated pairs need >= 17 bytes.
    let est = if input.len() >= 17 && max_vars_cap > 8 {
        (count_byte(input, b'&') + 1).min(max_vars_cap).min(1024)
    } else {
        0
    };
    let mut table = if first_name_is_plain(input) {
        HashTable::with_capacity_mixed(est)
    } else {
        HashTable::new()
    };
    let reg_opts = RegisterOptions {
        max_nesting_level: opts.max_input_nesting_level,
        display_errors: opts.display_errors,
        cookie: false,
        warning_prefix: "parse_str(): ",
    };
    parse_amp_pairs(input, &mut table, opts.max_input_vars, &reg_opts, ctx)?;
    Ok(ZArray::from_table(table))
}

/// `parse_str($string, &$result)`: returns the new `$result` array.
pub fn parse_str(
    input: &[u8],
    settings: &InputSettings,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<ZArray> {
    if settings.arg_separator_input == b"&" {
        return parse_str_fast(
            input,
            FastParseOptions {
                max_input_vars: settings.max_input_vars,
                max_input_nesting_level: settings.max_input_nesting_level,
                display_errors: settings.display_errors,
            },
            ctx,
        );
    }
    if sys::memchr(input, 0).is_some() {
        return Err(RuntimeError::ValueError(
            "parse_str(): Argument #1 ($string) must not contain any null bytes".into(),
        ));
    }
    // `array_init(&tmp)`: a new array even for an empty query.
    let mut track = ZArray::init();
    treat_data(
        ParseKind::String,
        input,
        &mut track,
        settings,
        "parse_str",
        None,
        ctx,
    )?;
    Ok(track)
}

/// Reference implementation for plain objects: public (unmangled)
/// properties are accessible, no object is an enum.
impl QueryContext for php_runtime::CollectingContext {
    fn accessible_properties(&mut self, obj: &Obj) -> RtResult<Vec<(ArrayKey, Value)>> {
        let props = self
            .object_properties(obj, php_runtime::PropertyPurpose::Debug)?
            .unwrap_or_default();
        Ok(props
            .iter()
            .filter(
                |(k, _)| !matches!(k.kind(), KeyRef::Str(s) if s.as_bytes().first() == Some(&0)),
            )
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect())
    }

    fn enum_case_value(&mut self, _obj: &Obj) -> RtResult<Option<Option<Value>>> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use php_runtime::serialize::serialize;
    use php_runtime::CollectingContext;

    fn ser_parse(input: &[u8], settings: &InputSettings, ctx: &mut CollectingContext) -> String {
        let arr = parse_str(input, settings, ctx).expect("parse_str");
        String::from_utf8(serialize(&Value::Array(arr), ctx).expect("serialize"))
            .expect("ascii php serialize")
    }

    #[test]
    fn parse_str_flat_empty_numeric_and_nul() {
        let mut ctx = CollectingContext::new();
        let settings = InputSettings::default();

        // Empty string returns a fresh refcount-1 array (not the shared empty array).
        let empty = parse_str(b"", &settings, &mut ctx).expect("empty");
        assert!(empty.is_empty());
        assert_eq!(empty.refcount(), 1);
        assert!(empty.is_unique_unrooted());

        // Consecutive/leading/trailing separators, missing '=', duplicates, numeric keys.
        assert_eq!(
            ser_parse(b"&&a=1&b=&c&a=2&0=z&-1=neg&01=str&&", &settings, &mut ctx),
            r#"a:6:{s:1:"a";s:1:"2";s:1:"b";s:0:"";s:1:"c";s:0:"";i:0;s:1:"z";i:-1;s:3:"neg";s:2:"01";s:3:"str";}"#
        );

        // Pre-sized path (>= 17 bytes and > 8 pairs).
        let many = b"k1=v1&k2=v2&k3=v3&k4=v4&k5=v5&k6=v6&k7=v7&k8=v8&k9=v9&k10=v10";
        let arr = parse_str(many, &settings, &mut ctx).expect("many");
        assert_eq!(arr.len(), 10);

        // Embedded NUL byte triggers ValueError.
        let err = parse_str(b"a=1\0&b=2", &settings, &mut ctx).expect_err("nul error");
        assert_eq!(
            err.message(),
            Some("parse_str(): Argument #1 ($string) must not contain any null bytes")
        );
        assert!(ctx.messages().is_empty());
    }

    #[test]
    fn parse_str_url_decoding_short_and_long() {
        let mut ctx = CollectingContext::new();
        let settings = InputSettings::default();

        // Short `%XX` and `+` decoding (stack path <= 256B), malformed `%`, binary-safe value `%00`,
        // and C-string truncation of `%00` inside key.
        assert_eq!(
            ser_parse(
                b"a+b=hello+world%21&bad=%a&bad2=%ZZ&pct=%2541&end=%&dbl=%%20&k%00rest=x%00y&%00drop=1",
                &settings,
                &mut ctx,
            ),
            "a:7:{s:3:\"a_b\";s:12:\"hello world!\";s:3:\"bad\";s:2:\"%a\";s:4:\"bad2\";s:3:\"%ZZ\";s:3:\"pct\";s:3:\"%41\";s:3:\"end\";s:1:\"%\";s:3:\"dbl\";s:2:\"% \";s:1:\"k\";s:3:\"x\0y\";}"
        );

        // Long (> 256B) key and value exercise the `ZStrBuilder` / heap decode paths.
        let mut long_query = Vec::new();
        long_query.extend(std::iter::repeat_n(b'k', 260));
        long_query.extend_from_slice(b"%20x=");
        long_query.extend(std::iter::repeat_n(b'a', 260));
        long_query.extend_from_slice(b"+%42%ZZ%20");
        long_query.extend(std::iter::repeat_n(b'z', 40));
        long_query.push(b'%');
        let arr = parse_str(&long_query, &settings, &mut ctx).expect("long decode");
        let mut expected_key = vec![b'k'; 260];
        expected_key.extend_from_slice(b"_x");
        let mut expected_val = vec![b'a'; 260];
        expected_val.extend_from_slice(b" B%ZZ ");
        expected_val.extend(std::iter::repeat_n(b'z', 40));
        expected_val.push(b'%');
        let got = arr.get_str(&expected_key).expect("long key present");
        let Kind::Str(s) = got.kind() else {
            panic!("expected string value");
        };
        assert_eq!(s.as_bytes(), expected_val.as_slice());
    }

    #[test]
    fn parse_str_nested_brackets_and_key_length_boundaries() {
        let mut ctx = CollectingContext::new();
        let settings = InputSettings::default();

        assert_eq!(
            ser_parse(
                b"a[]=1&a[]=2&b[ ]=3&b[ x]=4&c[1][2]=v&d=1&d[k]=2&e[k]=1&e=2",
                &settings,
                &mut ctx,
            ),
            r#"a:5:{s:1:"a";a:2:{i:0;s:1:"1";i:1;s:1:"2";}s:1:"b";a:2:{i:0;s:1:"3";s:2:" x";s:1:"4";}s:1:"c";a:1:{i:1;a:1:{i:2;s:1:"v";}}s:1:"d";a:1:{s:1:"k";s:1:"2";}s:1:"e";s:1:"2";}"#
        );

        // Exact 128-byte bracketed key (stack buffer boundary) and 129-byte key (heap fallback).
        let mut k128 = vec![b'p'; 124];
        k128.extend_from_slice(b"[ok]");
        assert_eq!(k128.len(), KEY_STACK_CAP);
        let mut k129 = vec![b'q'; 125];
        k129.extend_from_slice(b"[ok]");
        assert_eq!(k129.len(), KEY_STACK_CAP + 1);
        let mut q = Vec::new();
        q.extend_from_slice(&k128);
        q.extend_from_slice(b"=1&");
        q.extend_from_slice(&k129);
        q.extend_from_slice(b"=2");
        let arr = parse_str(&q, &settings, &mut ctx).expect("boundary keys");
        assert_eq!(arr.len(), 2);
        let p_top = vec![b'p'; 124];
        let q_top = vec![b'q'; 125];
        assert!(arr.get_str(&p_top).is_some());
        assert!(arr.get_str(&q_top).is_some());
    }

    #[test]
    fn parse_str_mangling_and_forbidden_prefixes() {
        let mut ctx = CollectingContext::new();
        let settings = InputSettings::default();

        assert_eq!(
            ser_parse(
                b"  lead=1&a.b=2&c d=3&arr[1=sid&arr[4][2=fred&arr1]=ok&[skip=1& [skip2]=2&..Host-bad=x&..Secure-bad=y&__Host-ok=z&  __Secure-ok=w",
                &settings,
                &mut ctx,
            ),
            r#"a:8:{s:4:"lead";s:1:"1";s:3:"a_b";s:1:"2";s:3:"c_d";s:1:"3";s:5:"arr_1";s:3:"sid";s:3:"arr";a:1:{i:4;s:4:"fred";}s:5:"arr1]";s:2:"ok";s:9:"__Host-ok";s:1:"z";s:11:"__Secure-ok";s:1:"w";}"#
        );
    }

    #[test]
    fn parse_str_limits_and_separators() {
        let mut ctx = CollectingContext::new();

        // `=val` increments variable count even though the empty name is ignored.
        let s = InputSettings {
            max_input_vars: 2,
            ..InputSettings::default()
        };
        assert_eq!(ser_parse(b"=x&=y&a=1", &s, &mut ctx), "a:0:{}");
        assert_eq!(
            ctx.messages(),
            ["Warning: parse_str(): Input variables exceeded 2. To increase the limit change max_input_vars in php.ini."]
        );
        ctx.take();

        // Nesting warning is suppressed when `display_errors = true` and emitted when `false`.
        let sup = InputSettings {
            max_input_nesting_level: 1,
            display_errors: true,
            ..InputSettings::default()
        };
        assert_eq!(
            ser_parse(b"a[b][c]=1&ok[x]=2", &sup, &mut ctx),
            r#"a:1:{s:2:"ok";a:1:{s:1:"x";s:1:"2";}}"#
        );
        assert!(ctx.messages().is_empty());

        let shown = InputSettings {
            display_errors: false,
            ..sup
        };
        assert_eq!(
            ser_parse(b"a[b][c]=1&ok[x]=2", &shown, &mut ctx),
            r#"a:1:{s:2:"ok";a:1:{s:1:"x";s:1:"2";}}"#
        );
        assert_eq!(
            ctx.messages(),
            ["Warning: parse_str(): Input variable nesting level exceeded 1. To increase the limit change max_input_nesting_level in php.ini."]
        );
        ctx.take();

        // Multi-byte and custom `arg_separator.input` use the general tokenizer.
        let multi = InputSettings {
            arg_separator_input: b";&".to_vec(),
            ..InputSettings::default()
        };
        assert_eq!(
            ser_parse(b"a=1;b=2&c=x+y", &multi, &mut ctx),
            r#"a:3:{s:1:"a";s:1:"1";s:1:"b";s:1:"2";s:1:"c";s:3:"x y";}"#
        );
        let empty_sep = InputSettings {
            arg_separator_input: Vec::new(),
            ..InputSettings::default()
        };
        assert_eq!(
            ser_parse(b"a=1&b=2", &empty_sep, &mut ctx),
            r#"a:1:{s:1:"a";s:5:"1&b=2";}"#
        );
    }

    #[test]
    fn treat_post_short_and_multi_chunk() {
        let mut ctx = CollectingContext::new();
        let settings = InputSettings::default();

        // Multi-chunk (> 8192B) body with a variable straddling the 8 KiB boundary.
        let mut body = b"first=plain&big=".to_vec();
        body.extend(std::iter::repeat_n(b'x', POST_READ_CHUNK));
        body.extend_from_slice(b"&last=a+b%21");
        let mut track = ZArray::new();
        treat_data(
            ParseKind::Post,
            &body,
            &mut track,
            &settings,
            "",
            None,
            &mut ctx,
        )
        .expect("post");
        assert_eq!(track.len(), 3);
        let Kind::Str(big) = track.get_str(b"big").expect("big").kind() else {
            panic!("expected string");
        };
        assert_eq!(big.len(), POST_READ_CHUNK);
        let Kind::Str(last) = track.get_str(b"last").expect("last").kind() else {
            panic!("expected string");
        };
        assert_eq!(last.as_bytes(), b"a b!");
        assert!(ctx.messages().is_empty());
    }

    /// `array_init()` for `parse_str()`'s own array and
    /// `array_init_singleton()` for `$_GET` and every nested one: whether a
    /// small integer key first makes a list differs.
    #[test]
    fn lists_and_hashes_as_in_c() {
        let mut ctx = CollectingContext::new();
        let settings = InputSettings::default();
        for (input, parse_str_list, get_list) in [
            (&b"0=a&1=b"[..], true, true),
            (b"1=a", true, false),
            (b"12=a", false, false),
            (b"x=a&0=b", false, false),
        ] {
            let arr = parse_str(input, &settings, &mut ctx).expect("parse_str");
            assert_eq!(arr.is_packed(), parse_str_list, "{input:?}");
            let mut get = ZArray::new();
            treat_data(
                ParseKind::Get,
                input,
                &mut get,
                &settings,
                "",
                None,
                &mut ctx,
            )
            .expect("treat_data");
            assert_eq!(get.is_packed(), get_list, "{input:?}");
        }
        for (input, list) in [
            (&b"a[]=1&a[]=2"[..], true),
            (b"a[0]=1&a[1]=1", true),
            (b"a[1]=x", false),
            (b"a[k]=x&a[0]=1", false),
        ] {
            let arr = parse_str(input, &settings, &mut ctx).expect("parse_str");
            let inner = arr.get_str(b"a").and_then(Value::as_array).expect("array");
            assert_eq!(inner.is_packed(), list, "{input:?}");
        }
    }
}
