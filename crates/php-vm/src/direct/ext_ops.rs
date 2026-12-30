// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Direct leaf builtins: `is_callable()`, `get_cfg_var()`, `getopt()`,
//! `http_get_last_response_headers()`, date timezone/errors, and intl
//! timezone factory functions.

use crate::ext::{
    filter_has_var_in_place, http_last_headers, intl_fn, intl_in_place,
    json_last_error_msg_in_place,
};
use crate::func::flags;
use crate::object;
use crate::vm::Vm;
use php_runtime::Kind;
use php_runtime::{Value, ZArray, ZStr};

use super::Entry;

/// `is_callable($value[, $syntax_only])` without `$callable_name` for
/// shapes that never autoload, deprecate, or throw.
fn is_callable(vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (v, syntax_only) = match args {
        [v] => (*v, false),
        [v, so] => match so.kind() {
            Kind::Bool(b) => (*v, *b),
            _ => return None,
        },
        _ => return None,
    };
    match v.kind() {
        Kind::Undef
        | Kind::Null
        | Kind::Bool(_)
        | Kind::Int(_)
        | Kind::Float(_)
        | Kind::Resource(_) => Some(Value::Bool(false)),
        Kind::Str(s) => {
            if syntax_only {
                return Some(Value::Bool(true));
            }
            // As it is spelled first, by the hash its string keeps
            // (`zend_is_callable_check_func`).
            if vm.functions.contains_key(s) {
                return Some(Value::Bool(true));
            }
            let b = s.as_bytes();
            if b.is_empty() || b[0] == b'\\' {
                return None;
            }
            if let Some(i) = b.windows(2).position(|w| w == b"::") {
                return static_callable(vm, &b[..i], &b[i + 2..]).map(Value::Bool);
            }
            if b.contains(&b':') {
                return None;
            }
            // A name without capitals (most are) is looked up as it is.
            if !b.iter().any(u8::is_ascii_uppercase) {
                return Some(Value::Bool(vm.functions.contains_key(b)));
            }
            Some(Value::Bool(crate::classlink::with_lc(b, |lc| {
                vm.functions.contains_key(lc)
            })))
        }
        Kind::Object(o) => {
            let cls = object::class_of(o);
            if crate::typecheck::is_closure_class(cls) {
                return Some(Value::Bool(true));
            }
            if syntax_only {
                return Some(Value::Bool(cls.magic.invoke.is_some()));
            }
            match &cls.magic.invoke {
                None => Some(Value::Bool(false)),
                Some(m) if m.flags & (flags::PRIVATE | flags::PROTECTED) == 0 => {
                    Some(Value::Bool(true))
                }
                Some(_) => None,
            }
        }
        Kind::Array(a) => {
            if a.len() != 2 {
                return Some(Value::Bool(false));
            }
            let (Some(v0), Some(v1)) = (a.get_int(0), a.get_int(1)) else {
                return Some(Value::Bool(false));
            };
            if v0.is_reference() || v1.is_reference() {
                return None;
            }
            let Kind::Str(mname) = v1.kind() else {
                return Some(Value::Bool(false));
            };
            if syntax_only {
                return Some(Value::Bool(matches!(
                    v0.kind(),
                    Kind::Object(_) | Kind::Str(_)
                )));
            }
            let o = match v0.kind() {
                Kind::Object(o) => o,
                Kind::Str(c) => {
                    return static_callable(vm, c.as_bytes(), mname.as_bytes()).map(Value::Bool)
                }
                _ => return None,
            };
            let mb = mname.as_bytes();
            if mb.contains(&b':') {
                return None;
            }
            let cls = object::class_of(o);
            if let Some(m) = cls.find_method(mb) {
                if m.flags & (flags::PRIVATE | flags::PROTECTED) == 0 {
                    return Some(Value::Bool(true));
                }
                return None;
            }
            // A class whose objects find methods outside its table (PDO's
            // driver methods, `dbh_method_get`; the inner iterator's; a
            // closure's `__invoke`) is the builtin's to answer.
            if cls.magic.call.is_none()
                && cls
                    .hooks
                    .as_ref()
                    .is_none_or(|h| h.extra_method.is_none() && h.forward_methods_to.is_none())
                && !crate::typecheck::is_closure_class(cls)
            {
                Some(Value::Bool(false))
            } else {
                None
            }
        }
        Kind::Reference(_) => None,
    }
}

/// `is_callable(['Class', 'm'])` / `is_callable('Class::m')` of a public
/// static method of a class already loaded (no autoload to run), which is
/// callable from anywhere: `Some(true)`. Anything else (`self`, a missing
/// class or method, an instance or non-public method, an abstract one, a
/// trait's or interface's, `__callStatic`) is left to `zend_is_callable()`.
fn static_callable(vm: &Vm, class: &[u8], method: &[u8]) -> Option<bool> {
    use crate::class::cflags;
    if class.is_empty() || class[0] == b'\\' || method.is_empty() || method.contains(&b':') {
        return None;
    }
    let cls = vm.find_class(class)?;
    if cls.flags & (cflags::TRAIT | cflags::INTERFACE) != 0 {
        return None;
    }
    let m = cls.find_method(method)?;
    let mask = flags::STATIC | flags::ABSTRACT | flags::PRIVATE | flags::PROTECTED;
    (m.flags & mask == flags::STATIC).then_some(true)
}

/// `get_cfg_var(string $option)`.
fn get_cfg_var(vm: &Vm, args: &[&Value]) -> Option<Value> {
    let &[Kind::Str(name)] = php_runtime::Kinds::of(args).as_slice() else {
        return None;
    };
    Some(
        vm.configuration_value(name.as_bytes())
            .unwrap_or(Value::Bool(false)),
    )
}

/// `getopt(string $short_options)` when `$_SERVER['argv']` (or `$argv`) is
/// already materialised, holds only strings, and has no leading `-x` option
/// argument (`php_getopt()` returns EOF immediately at `optind = 1`).
fn getopt(vm: &Vm, args: &[&Value]) -> Option<Value> {
    let &[Kind::Str(_)] = php_runtime::Kinds::of(args).as_slice() else {
        return None;
    };
    // Only answer when `$_SERVER` is already materialised (otherwise the
    // framed handler triggers `is_auto_global("_SERVER")`).
    let server = vm.globals.symtab_get(b"_SERVER")?;
    let argv = match server.kind() {
        Kind::Array(s) => s.get_str(b"argv"),
        _ => None,
    }
    .or_else(|| vm.globals.symtab_get(b"argv"))?;
    let Some(arg_list) = argv.as_array() else {
        return None;
    };
    // The result is C's `array_init()`: a new array even with no option.
    let mut iter = arg_list.values();
    let Some(first) = iter.next() else {
        return Some(Value::Array(ZArray::init()));
    };
    if !first.ty_in(php_runtime::tymask::STRING) {
        return None;
    }
    let Some(second) = iter.next() else {
        return Some(Value::Array(ZArray::init()));
    };
    let Some(s1) = second.as_str() else {
        return None;
    };
    let b1 = s1.as_bytes();
    // `php_getopt()` stops at EOF on arg[1] when `ch(1, 0) != '-'` or
    // `ch(1, 1) == 0` (empty, NUL-terminated, or bare "-").
    if b1.first().copied() == Some(b'-') && b1.get(1).copied().is_some_and(|c| c != 0) {
        return None;
    }
    if !iter.all(|v| v.ty_in(php_runtime::tymask::STRING)) {
        return None;
    }
    Some(Value::Array(ZArray::init()))
}

/// `intltz_get_gmt()`.
fn intltz_get_gmt(vm: &Vm, args: &[&Value]) -> Option<Value> {
    if !args.is_empty() {
        return None;
    }
    intl_in_place(vm, intl_fn::TZ_GET_GMT, args)
}

/// `intltz_get_unknown()`.
fn intltz_get_unknown(vm: &Vm, args: &[&Value]) -> Option<Value> {
    if !args.is_empty() {
        return None;
    }
    intl_in_place(vm, intl_fn::TZ_GET_UNKNOWN, args)
}

/// `intltz_get_tz_data_version()`.
fn intltz_get_tz_data_version(vm: &Vm, args: &[&Value]) -> Option<Value> {
    if !args.is_empty() {
        return None;
    }
    intl_in_place(vm, intl_fn::TZ_GET_DATA_VERSION, args)
}

/// `intltz_get_id_for_windows_id(string $timezoneId, ?string $region = null)`.
fn intltz_get_id_for_windows_id(vm: &Vm, args: &[&Value]) -> Option<Value> {
    if !matches!(args.len(), 1 | 2) {
        return None;
    }
    intl_in_place(vm, intl_fn::TZ_GET_ID_FOR_WINDOWS_ID, args)
}

/// `filter_has_var(int $input_type, string $var_name)` when storage is already materialized.
fn filter_has_var(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let &[Kind::Int(ty), Kind::Str(name)] = php_runtime::Kinds::of(args).as_slice() else {
        return None;
    };
    filter_has_var_in_place(*ty, name.as_bytes()).map(Value::Bool)
}

/// `iptcparse(string $iptc_block)`: returns `false` directly when no `0x1C`
/// IPTC tag marker appears in the input.
fn iptcparse(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let &[Kind::Str(s)] = php_runtime::Kinds::of(args).as_slice() else {
        return None;
    };
    if !s.as_bytes().contains(&0x1c) {
        return Some(Value::Bool(false));
    }
    None
}

/// `json_last_error_msg()`.
fn json_last_error_msg(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    if !args.is_empty() {
        return None;
    }
    json_last_error_msg_in_place()
}

/// `http_get_last_response_headers()`.
fn http_get_last_response_headers(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    if !args.is_empty() {
        return None;
    }
    http_last_headers()
}

/// Maximum formatted output length handled inline by [`format_plain`]; larger
/// outputs bail to the framed handler so `memory_limit` fatals keep an exact
/// call stack.
const PLAIN_MAX_LEN: usize = 64 * 1024;
const PLAIN_STACK_LEN: usize = 512;

/// Stack-first `[MaybeUninit<u8>; 512]` sink spilling seamlessly into a
/// [`php_runtime::string::ZStrBuilder`] up to [`PLAIN_MAX_LEN`].
struct PlainSink {
    stack: [std::mem::MaybeUninit<u8>; PLAIN_STACK_LEN],
    len: usize,
    heap: Option<php_runtime::string::ZStrBuilder>,
}

impl PlainSink {
    #[inline]
    const fn new() -> Self {
        Self {
            stack: [std::mem::MaybeUninit::uninit(); PLAIN_STACK_LEN],
            len: 0,
            heap: None,
        }
    }

    #[inline]
    fn ensure_heap_room(b: &php_runtime::string::ZStrBuilder, extra: usize) -> Option<()> {
        let new_len = b.len().checked_add(extra)?;
        if new_len > PLAIN_MAX_LEN {
            return None;
        }
        if extra > b.capacity() - b.len() {
            let old = b.capacity() + 32;
            let want = (new_len + 32).max(old + old / 2);
            if !super::strings::fits(want.saturating_mul(2)) {
                return None;
            }
        }
        Some(())
    }

    #[cold]
    #[inline(never)]
    fn spill(&mut self, needed: usize) -> Option<&mut php_runtime::string::ZStrBuilder> {
        if needed > PLAIN_MAX_LEN {
            return None;
        }
        let cap = needed.clamp(PLAIN_STACK_LEN * 2, PLAIN_MAX_LEN);
        if !super::strings::fits(super::strings::zstr_size(cap).saturating_add(64)) {
            return None;
        }
        let mut b = php_runtime::string::ZStrBuilder::with_capacity(cap);
        // SAFETY: `self.stack[..self.len]` is initialized and `self.len <= PLAIN_STACK_LEN`.
        let init =
            unsafe { std::slice::from_raw_parts(self.stack.as_ptr().cast::<u8>(), self.len) };
        b.push_bytes(init);
        Some(self.heap.insert(b))
    }

    #[inline]
    fn push_byte(&mut self, c: u8) -> Option<()> {
        if let Some(ref mut b) = self.heap {
            Self::ensure_heap_room(b, 1)?;
            b.push(c);
            return Some(());
        }
        if self.len < PLAIN_STACK_LEN {
            self.stack[self.len].write(c);
            self.len += 1;
            Some(())
        } else {
            self.spill(self.len + 1)?.push(c);
            Some(())
        }
    }

    #[inline]
    fn push_bytes(&mut self, bytes: &[u8]) -> Option<()> {
        if bytes.is_empty() {
            return Some(());
        }
        if let Some(ref mut b) = self.heap {
            Self::ensure_heap_room(b, bytes.len())?;
            b.push_bytes(bytes);
            return Some(());
        }
        let new_len = self.len.checked_add(bytes.len())?;
        if new_len <= PLAIN_STACK_LEN {
            // SAFETY: `self.len + bytes.len() <= PLAIN_STACK_LEN`, so destination
            // lies inside `self.stack` and does not overlap `bytes`.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    bytes.as_ptr(),
                    self.stack.as_mut_ptr().add(self.len).cast::<u8>(),
                    bytes.len(),
                );
            }
            self.len = new_len;
            Some(())
        } else {
            self.spill(new_len)?.push_bytes(bytes);
            Some(())
        }
    }

    #[inline]
    fn push_repeated(&mut self, byte: u8, count: usize) -> Option<()> {
        if count == 0 {
            return Some(());
        }
        if let Some(ref mut b) = self.heap {
            Self::ensure_heap_room(b, count)?;
            php_support::fmt::FormatSink::push_repeated(b, byte, count);
            return Some(());
        }
        let new_len = self.len.checked_add(count)?;
        if new_len <= PLAIN_STACK_LEN {
            // SAFETY: `self.len + count <= PLAIN_STACK_LEN`, so destination
            // lies inside `self.stack` and is writable.
            unsafe {
                std::ptr::write_bytes(
                    self.stack.as_mut_ptr().add(self.len).cast::<u8>(),
                    byte,
                    count,
                );
            }
            self.len = new_len;
            Some(())
        } else {
            let b = self.spill(new_len)?;
            php_support::fmt::FormatSink::push_repeated(b, byte, count);
            Some(())
        }
    }

    #[inline]
    fn finish(self) -> Option<ZStr> {
        if let Some(b) = self.heap {
            Some(b.finish())
        } else {
            // SAFETY: `self.stack[..self.len]` is initialized and `self.len <= PLAIN_STACK_LEN`.
            let bytes =
                unsafe { std::slice::from_raw_parts(self.stack.as_ptr().cast::<u8>(), self.len) };
            if bytes.len() > php_runtime::string::INLINE_MAX
                && !super::strings::fits(super::strings::zstr_size(bytes.len()))
            {
                return None;
            }
            Some(ZStr::new(bytes))
        }
    }
}

/// Formats unsigned `n` in decimal into `buf`.
#[inline]
fn format_u64(buf: &mut [u8; 20], mut n: u64) -> &[u8] {
    let mut i = buf.len();
    loop {
        i -= 1;
        #[allow(clippy::cast_possible_truncation)]
        {
            buf[i] = b'0' + (n % 10) as u8;
        }
        n /= 10;
        if n == 0 {
            return &buf[i..];
        }
    }
}

/// Clean `zval_get_long()` for values that never emit warnings, deprecations,
/// or call object hooks.
#[inline]
#[allow(clippy::cast_possible_truncation)]
fn plain_int(val: &Value) -> Option<i64> {
    match val.kind() {
        Kind::Int(n) => Some(*n),
        Kind::Bool(b) => Some(i64::from(*b)),
        Kind::Null => Some(0),
        Kind::Float(f) if f.is_finite() && php_runtime::convert::double_fits_long(*f) => {
            Some(*f as i64)
        }
        _ => None,
    }
}

/// Appends `piece` into `out` applying `width`, `pad_ch`, left/right alignment,
/// and sign-before-zero-padding when `has_sign` is true.
#[inline]
fn append_padded(
    out: &mut PlainSink,
    piece: &[u8],
    width: usize,
    pad_ch: u8,
    left: bool,
    has_sign: bool,
) -> Option<()> {
    let pad = width.saturating_sub(piece.len());
    if pad == 0 {
        return out.push_bytes(piece);
    }
    if left {
        out.push_bytes(piece)?;
        out.push_repeated(pad_ch, pad)
    } else if pad_ch == b'0' && has_sign {
        let (&sign, rest) = piece.split_first()?;
        out.push_byte(sign)?;
        out.push_repeated(b'0', pad)?;
        out.push_bytes(rest)
    } else {
        out.push_repeated(pad_ch, pad)?;
        out.push_bytes(piece)
    }
}

/// Frameless `sprintf`/`vsprintf` fast path (ref: `ext/standard/formatted_print.c`):
/// scans literals with `memchr(b'%')` and formats into a 512-byte stack buffer
/// spilling seamlessly into `ZStrBuilder` (up to 64 KiB) for `%%`, positional
/// `%N$`, flags (`-`, `0`, `+`, `' '`), width, `%.Ns`, `%f`/`%F`/`%.Nf`, `%s`,
/// `%d`, `%u`, `%x`, `%X`, `%o`, and `%b` over clean scalar values.
///
/// # Observability invariant
/// - **Return refcount (`debug_zval_dump()`):** Always produces a fresh `ZStr`
///   (`ZStr::new` / `ZStrBuilder::finish`), never cloning an input string even
///   when `fmt` contains no `%`.
/// - **`memory_limit` & stack traces:** Caps output at 64 KiB and checks
///   `fits()` before every heap allocation/growth; larger or tight-limit calls
///   bail (`None`) so the framed handler reports the exact stack frame.
/// - **Locale & precision notices:** `%f` bails if `LC_NUMERIC` decimal point
///   is not `.`; `%f`/`%F` bail if `precision > 53` (emits `E_NOTICE`) or if
///   the float is non-finite / out of `conv_fp_fixed_stack` range.
/// - **Coercions, warnings, exceptions, references:** Bails (`None`) on any
///   missing argument, `%0$`/`%$`, `*` width/precision, custom `'` padding,
///   `%.Nx` precision quirk, `%l`, unknown specifier, non-scalar/reference/
///   object/array argument, float argument to `%s` (INI `precision` / `NaN`
///   warning), non-finite or out-of-`i64`-range float to integer specifier, or
///   string argument to numeric specifier.
#[allow(clippy::too_many_lines)]
fn format_plain(fmt: &ZStr, vals: &[&Value]) -> Option<Value> {
    let fb = fmt.as_bytes();
    let Some(first_pct) = php_stdstr::search::find_byte(fb, b'%') else {
        if fb.len() > PLAIN_MAX_LEN
            || (fb.len() > php_runtime::string::INLINE_MAX
                && !super::strings::fits(super::strings::zstr_size(fb.len())))
        {
            return None;
        }
        // `php_formatted_print` allocates a new string even with nothing to format.
        return Some(Value::Str(ZStr::new(fb)));
    };

    let int_max = usize::try_from(i32::MAX).unwrap_or(usize::MAX);
    let mut out = PlainSink::new();
    if first_pct > 0 {
        out.push_bytes(&fb[..first_pct])?;
    }
    let mut i = first_pct + 1;
    let mut currarg = 0usize;

    loop {
        let first = *fb.get(i)?;
        if first == b'%' {
            out.push_byte(b'%')?;
            i += 1;
        } else {
            let mut left = false;
            let mut padding = b' ';
            let mut always_sign = false;
            let mut width = 0usize;
            let mut adjust_precision = false;
            let mut expprec = false;
            let mut precision = 0usize;
            let argnum: usize;

            if first.is_ascii_alphabetic() {
                argnum = currarg;
                currarg += 1;
            } else {
                // Optional positional argument specifier `%N$`.
                let mut t = i;
                while fb.get(t).is_some_and(u8::is_ascii_digit) {
                    t += 1;
                }
                if fb.get(t) == Some(&b'$') {
                    if t == i {
                        return None;
                    }
                    let mut n = 0usize;
                    for &d in &fb[i..t] {
                        n = n.checked_mul(10)?.checked_add(usize::from(d - b'0'))?;
                        if n >= int_max {
                            return None;
                        }
                    }
                    if n == 0 {
                        return None;
                    }
                    argnum = n - 1;
                    i = t + 1;
                } else {
                    argnum = currarg;
                    currarg += 1;
                }

                // Flags (` `, `0`, `-`, `+`; custom `'` bails).
                while let Some(&f) = fb.get(i) {
                    match f {
                        b' ' | b'0' => padding = f,
                        b'-' => left = true,
                        b'+' => always_sign = true,
                        b'\'' => return None,
                        _ => break,
                    }
                    i += 1;
                }

                // Width (`*` bails).
                if fb.get(i) == Some(&b'*') {
                    return None;
                }
                while let Some(&d @ b'0'..=b'9') = fb.get(i) {
                    width = width.checked_mul(10)?.checked_add(usize::from(d - b'0'))?;
                    if width > PLAIN_MAX_LEN {
                        return None;
                    }
                    i += 1;
                }

                // Precision (`.*` bails; bare `.` sets precision=0, expprec=false).
                if fb.get(i) == Some(&b'.') {
                    i += 1;
                    adjust_precision = true;
                    if fb.get(i) == Some(&b'*') {
                        return None;
                    }
                    if fb.get(i).is_some_and(u8::is_ascii_digit) {
                        expprec = true;
                        while let Some(&d @ b'0'..=b'9') = fb.get(i) {
                            precision = precision
                                .checked_mul(10)?
                                .checked_add(usize::from(d - b'0'))?;
                            if precision > PLAIN_MAX_LEN {
                                return None;
                            }
                            i += 1;
                        }
                    }
                }
            }

            let spec = *fb.get(i)?;
            i += 1;
            let val = *vals.get(argnum)?;

            let mut digits = [0u8; 64];
            let mut long = [0u8; php_runtime::string::LONG_MAX_LEN];
            let mut signed_long = [0u8; php_runtime::string::LONG_MAX_LEN + 1];
            let mut ubuf = [0u8; 20];
            let mut fp_buf = [0u8; php_support::fmt::FIXED_FLOAT_BUF];

            match spec {
                b's' => {
                    let raw: &[u8] = match val.kind() {
                        Kind::Str(s) => s.as_bytes(),
                        Kind::Int(n) => php_runtime::string::format_long(*n, &mut long),
                        Kind::Bool(&true) => b"1",
                        Kind::Bool(&false) | Kind::Null => &[],
                        _ => return None,
                    };
                    let piece = if expprec {
                        &raw[..precision.min(raw.len())]
                    } else {
                        raw
                    };
                    append_padded(&mut out, piece, width, padding, left, false)?;
                }
                b'd' => {
                    let n = plain_int(val)?;
                    let neg = n < 0;
                    let piece = if !neg && always_sign {
                        let d = php_runtime::string::format_long(n, &mut long);
                        signed_long[0] = b'+';
                        signed_long[1..=d.len()].copy_from_slice(d);
                        &signed_long[..=d.len()]
                    } else {
                        php_runtime::string::format_long(n, &mut long)
                    };
                    let pad_ch = if left && padding == b'0' {
                        b' '
                    } else {
                        padding
                    };
                    append_padded(&mut out, piece, width, pad_ch, left, neg || always_sign)?;
                }
                b'u' => {
                    let n = plain_int(val)?;
                    #[allow(clippy::cast_sign_loss)]
                    let piece = format_u64(&mut ubuf, n as u64);
                    let pad_ch = if left && padding == b'0' {
                        b' '
                    } else {
                        padding
                    };
                    append_padded(&mut out, piece, width, pad_ch, left, false)?;
                }
                b'f' | b'F' => {
                    if spec == b'f' && php_support::fmt::locale::decimal_point() != b'.' {
                        return None;
                    }
                    let prec: i32 = if adjust_precision {
                        if precision > 53 {
                            return None;
                        }
                        #[allow(clippy::cast_possible_truncation)]
                        {
                            precision as i32
                        }
                    } else {
                        6
                    };
                    let d: f64 = match val.kind() {
                        Kind::Float(f) => *f,
                        #[allow(clippy::cast_precision_loss)]
                        Kind::Int(n) => *n as f64,
                        Kind::Bool(b) => f64::from(u8::from(*b)),
                        Kind::Null => 0.0,
                        _ => return None,
                    };
                    if !d.is_finite() {
                        return None;
                    }
                    let (n, neg) = php_support::fmt::format_fixed_float_stack(
                        d,
                        prec,
                        always_sign,
                        &mut fp_buf,
                    )?;
                    append_padded(
                        &mut out,
                        &fp_buf[..n],
                        width,
                        padding,
                        left,
                        neg || always_sign,
                    )?;
                }
                b'x' | b'X' | b'o' | b'b' => {
                    if expprec {
                        return None;
                    }
                    let n = plain_int(val)?;
                    let (shift, alpha) = match spec {
                        b'x' => (4, b"0123456789abcdef"),
                        b'X' => (4, b"0123456789ABCDEF"),
                        b'o' => (3, b"0123456789abcdef"),
                        _ => (1, b"0123456789abcdef"),
                    };
                    let mask = (1u64 << shift) - 1;
                    #[allow(clippy::cast_sign_loss)]
                    let mut u = n as u64;
                    let mut at = digits.len();
                    loop {
                        at -= 1;
                        #[allow(clippy::cast_possible_truncation)]
                        {
                            digits[at] = alpha[(u & mask) as usize];
                        }
                        u >>= shift;
                        if u == 0 {
                            break;
                        }
                    }
                    append_padded(&mut out, &digits[at..], width, padding, left, false)?;
                }
                _ => return None,
            }
        }

        if i >= fb.len() {
            break;
        }
        let Some(off) = php_stdstr::search::find_byte(&fb[i..], b'%') else {
            out.push_bytes(&fb[i..])?;
            break;
        };
        if off > 0 {
            out.push_bytes(&fb[i..i + off])?;
        }
        i += off + 1;
    }

    out.finish().map(Value::Str)
}

/// `vsprintf(string $format, array $values)`.
fn vsprintf(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    const INLINE: usize = 32;
    let &[Kind::Str(fmt), Kind::Array(vals)] = php_runtime::Kinds::of(args).as_slice() else {
        return None;
    };
    let mut iter = vals.values();
    let Some(first) = iter.next() else {
        return format_plain(fmt, &[]);
    };
    if vals.len() > INLINE {
        return None;
    }
    let mut refs = [first; INLINE];
    let mut n = 1usize;
    for v in iter {
        if n >= INLINE {
            return None;
        }
        refs[n] = v;
        n += 1;
    }
    format_plain(fmt, &refs[..n])
}

/// Dynamic `sprintf(string $format, mixed ...$values)`.
fn sprintf(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (first, rest) = args.split_first()?;
    let Kind::Str(fmt) = first.kind() else {
        return None;
    };
    format_plain(fmt, rest)
}

/// `get_object_vars(object $object)` for non-lazy, non-hooked objects whose
/// declared properties are all public and without custom property-order state
/// (covers `stdClass`, `WP_Post`, `WP_Term`, etc. without `Args` framing or
/// `PropTableBuilder`).
fn get_object_vars(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let &[Kind::Object(o)] = php_runtime::Kinds::of(args).as_slice() else {
        return None;
    };
    let d = object::data(o);
    if !d.not_lazy() || d.has_side_state() {
        return None;
    }
    let cls = &d.class;
    if cls.hooks.is_some() {
        return None;
    }
    if !cls
        .props
        .iter()
        .all(|p| p.visibility() == flags::PUBLIC && p.hooks.is_none())
    {
        return None;
    }
    if cls.props.is_empty() {
        // php-src's fast copy (`!zobj->ce->default_properties_count`): the
        // object's own table, shared, built empty when it has none.
        object::note_property_table(d);
        return object::shared_property_table(d, true).map(Value::Array);
    }
    let dyn_guard = d.dynamic.try_borrow().ok()?;
    let dyn_ref = dyn_guard.as_ref().filter(|t| !t.is_empty());
    if dyn_ref.is_some() {
        return None;
    }
    object::note_property_table(d);
    let slots = d.slots.try_borrow().ok()?;
    let mut out = php_runtime::HashTable::with_capacity_mixed(cls.props.len());
    for pi in &cls.props {
        let Some(slot) = slots.get(pi.slot as usize) else {
            continue;
        };
        let Some(v) = slot.as_opt() else {
            continue;
        };
        let val = match v.kind() {
            Kind::Reference(r) if r.refcount() == 1 => r.get(),
            _ => v.clone(),
        };
        out.add_new_str(pi.name.clone(), val);
    }
    Some(Value::Array(ZArray::from_table(out)))
}

pub(super) const ENTRIES: &[Entry] = &[
    (b"is_callable", is_callable),
    (b"get_cfg_var", get_cfg_var),
    (b"getopt", getopt),
    (b"date_timezone_get", super::date::date_timezone_get),
    (b"date_diff", super::date::date_diff),
    (b"timezone_name_get", super::date::timezone_name_get),
    (b"date_get_last_errors", super::date::date_get_last_errors),
    (b"intltz_get_gmt", intltz_get_gmt),
    (b"intltz_get_unknown", intltz_get_unknown),
    (b"intltz_get_tz_data_version", intltz_get_tz_data_version),
    (
        b"intltz_get_id_for_windows_id",
        intltz_get_id_for_windows_id,
    ),
    (b"filter_has_var", filter_has_var),
    (b"iptcparse", iptcparse),
    (b"json_last_error_msg", json_last_error_msg),
    (
        b"http_get_last_response_headers",
        http_get_last_response_headers,
    ),
    // (String functions past the strings group's size.)
    (b"addcslashes", super::strings::addcslashes),
    (b"convert_uuencode", super::strings::convert_uuencode),
    (b"unpack", super::text::unpack),
    (
        b"array_merge_recursive",
        super::arrays::array_merge_recursive,
    ),
    (b"vsprintf", vsprintf),
    (b"sprintf", sprintf),
    (b"get_object_vars", get_object_vars),
];
