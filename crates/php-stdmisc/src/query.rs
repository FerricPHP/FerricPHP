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

/// `php_url_decode()` (`raw = false`: `+` is a space) /
/// `php_raw_url_decode()`.
#[must_use]
pub fn url_decode(s: &[u8], raw: bool) -> Vec<u8> {
    if !s.iter().any(|&c| c == b'%' || (c == b'+' && !raw)) {
        return s.to_vec();
    }
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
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

/// [`url_decode`] that borrows `s` when there is nothing to decode.
#[must_use]
fn url_decode_cow(s: &[u8], raw: bool) -> std::borrow::Cow<'_, [u8]> {
    if s.iter().any(|&c| c == b'%' || (c == b'+' && !raw)) {
        std::borrow::Cow::Owned(url_decode(s, raw))
    } else {
        std::borrow::Cow::Borrowed(s)
    }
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

/// Descends into the array stored in `slot`, replacing non-arrays with a
/// new empty array (`array_init_singleton` / `SEPARATE_ARRAY`).
fn as_table(slot: &mut php_runtime::Slot) -> &mut HashTable {
    if let Kind::Reference(r) = slot.kind() {
        // Request arrays never contain references; detach defensively.
        let v = r.get();
        slot.set(v);
    }
    if slot.as_array().is_none() {
        slot.set(Value::Array(ZArray::new()));
    }
    slot.as_array_mut()
        .unwrap_or_else(|| unreachable!("slot was just made an array"))
}

/// `php_register_variable_ex($var_name, $val, $track_vars_array)`: the
/// variable-name mangling (` ` and `.` become `_`, `[...]` array syntax,
/// unterminated `[` becomes `_`), nesting limits and `__Host-`/`__Secure-`
/// protection.
#[allow(clippy::too_many_lines)]
pub fn register_variable_ex(
    var_name: &[u8],
    val: Value,
    track: &mut ZArray,
    opts: &RegisterOptions<'_>,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<()> {
    // C string semantics.
    let var_name = var_name.split(|&c| c == 0).next().unwrap_or_default();
    let start = var_name
        .iter()
        .position(|&c| c != b' ')
        .unwrap_or(var_name.len());
    let var_name = &var_name[start..];
    if !var_name.is_empty() && !var_name.iter().any(|&c| matches!(c, b' ' | b'.' | b'[')) {
        let table: &mut HashTable = track.make_mut();
        plain_var(
            table,
            var_name,
            Some((0, var_name.len())),
            val,
            var_name,
            opts,
            true,
        );
        return Ok(());
    }
    let mut buf: Vec<u8> = var_name.to_vec();
    buf.push(0);
    let at = |buf: &Vec<u8>, i: usize| buf.get(i).copied().unwrap_or(0);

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
    let cstr_len = |buf: &Vec<u8>, from: usize| {
        buf[from..]
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(buf.len() - from)
    };

    let mut table: &mut HashTable = track.make_mut();
    // Whether `table` is still the track array itself (`symtable1 ==
    // PG(http_globals)[TRACK_VARS_COOKIE]` for cookies).
    let mut top_level = true;
    // `index` is a (start, len) slice of `buf`, `None` = append.
    let mut index: Option<(usize, usize)> = Some((0, var_len));

    if is_array {
        let mut nest_level = 0i64;
        loop {
            nest_level += 1;
            if nest_level > opts.max_nesting_level {
                let top = ArrayKey::from_bytes(&buf[..var_len]);
                track.make_mut().remove(&top);
                if !opts.display_errors {
                    ctx.diagnostic(
                        ErrorLevel::Warning,
                        &format!(
                            "{}Input variable nesting level exceeded {}. To increase the limit change max_input_nesting_level in php.ini.",
                            opts.warning_prefix, opts.max_nesting_level
                        ),
                    )?;
                }
                return Ok(());
            }
            // Each level retains an array, so stop once over the limit.
            if oom_pending() {
                return Ok(());
            }
            ip += 1;
            let index_s = ip;
            if (at(&buf, ip) as char).is_ascii_whitespace() || at(&buf, ip) == 0x0b {
                ip += 1;
            }
            let new_index: Option<(usize, usize)>;
            if at(&buf, ip) == b']' {
                new_index = None;
            } else {
                match buf[ip..]
                    .iter()
                    .take_while(|&&c| c != 0)
                    .position(|&c| c == b']')
                {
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
                        index = index.map(|(s, _)| (s, cstr_len(&buf, s)));
                        plain_var(table, &buf, index, val, var_name, opts, top_level);
                        return Ok(());
                    }
                    Some(off) => {
                        ip += off;
                        buf[ip] = 0;
                        new_index = Some((index_s, ip - index_s));
                    }
                }
            }
            table = match index {
                None => {
                    let Ok(slot) = table.push_mut(Value::Array(ZArray::new())) else {
                        return Ok(());
                    };
                    as_table(slot)
                }
                Some((s, l)) => {
                    let name = &buf[s..s + l];
                    if is_forbidden_name(name, var_name) {
                        return Ok(());
                    }
                    as_table(table.lookup(ArrayKey::from_bytes(name)))
                }
            };
            top_level = false;
            index = new_index;
            ip += 1;
            if at(&buf, ip) == b'[' {
                buf[ip] = 0;
            } else {
                plain_var(table, &buf, index, val, var_name, opts, false);
                return Ok(());
            }
        }
    }
    plain_var(table, &buf, index, val, var_name, opts, top_level);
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
            table.insert(key, val);
        }
    }
}

/// `php_strtok_r()` over a separator set.
fn strtok<'a>(s: &'a [u8], seps: &'a [u8]) -> impl Iterator<Item = &'a [u8]> {
    s.split(move |c| seps.contains(c)).filter(|t| !t.is_empty())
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
    let data = data.split(|&c| c == 0).next().unwrap_or_default();
    let seps: &[u8] = if kind == ParseKind::Cookie {
        b";"
    } else {
        &settings.arg_separator_input
    };
    let mut count = 0i64;
    for var in strtok(data, seps) {
        let (mut name, value) = match var.iter().position(|&c| c == b'=') {
            Some(i) => (&var[..i], Some(&var[i + 1..])),
            None => (var, None),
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
        let val = match value {
            Some(v) => url_decode_cow(v, kind == ParseKind::Cookie),
            None => std::borrow::Cow::Borrowed(&[][..]),
        };
        let name = if kind == ParseKind::Cookie {
            std::borrow::Cow::Borrowed(name)
        } else {
            url_decode_cow(name, false)
        };
        let val = match filter.as_mut() {
            Some(f) => match f(kind, &name, val.into_owned()) {
                Some(v) => ZStr::new(&v),
                None => continue,
            },
            None => ZStr::new(&*val),
        };
        register_variable_ex(&name, Value::Str(val), track, &opts, ctx)?;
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
    while pos < data.len() {
        let chunk = &data[pos..(pos + POST_READ_CHUNK).min(data.len())];
        pos += chunk.len();
        smart_str_append(&mut vars.buf, chunk);
        if oom_pending() {
            return Ok(());
        }
        if !add_post_vars(&mut vars, false, track, settings, opts, &mut filter, ctx)? {
            return Ok(());
        }
        if chunk.len() != POST_READ_CHUNK {
            break;
        }
    }
    // `if (post_data.str.s)`: anything was read.
    if !data.is_empty() {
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
    while ptr < vars.buf.len() {
        let start = ptr + vars.scanned;
        let vsep = match vars.buf[start..].iter().position(|&c| c == b'&') {
            Some(i) => start + i,
            None if !eof => {
                vars.scanned = vars.buf.len() - ptr;
                break;
            }
            None => vars.buf.len(),
        };
        let var = &vars.buf[ptr..vsep];
        let (k, v) = match var.iter().position(|&c| c == b'=') {
            Some(i) => (&var[..i], &var[i + 1..]),
            None => (var, &b""[..]),
        };
        let name = url_decode(k, false);
        // The value's `estrndup()` copy, then the registration, each
        // followed by a `ZEND_HAS_OOM()` check that ends the parse (the
        // variable is not counted).
        let val = url_decode(v, false);
        if oom_pending() {
            return Ok(false);
        }
        let val = match filter.as_mut() {
            Some(f) => f(ParseKind::Post, &name, val),
            None => Some(val),
        };
        if let Some(val) = val {
            register_variable_ex(&name, Value::Str(ZStr::new(val)), track, opts, ctx)?;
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
        // The `memmove()` of the unparsed rest to the buffer's front.
        vars.buf.drain(..ptr);
    }
    Ok(true)
}

/// `parse_str($string, &$result)`: returns the new `$result` array.
pub fn parse_str(
    input: &[u8],
    settings: &InputSettings,
    ctx: &mut (impl RuntimeContext + ?Sized),
) -> RtResult<ZArray> {
    if input.contains(&0) {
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
