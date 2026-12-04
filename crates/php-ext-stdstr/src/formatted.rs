// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `ext/standard/formatted_print.c`: `sprintf()`, `printf()`,
//! `vsprintf()`, `vprintf()` over `php_support::fmt::php_formatted_print`.
//!
//! PHP converts each argument only when a conversion consumes it
//! (`zval_get_long()` for `%d`, `zval_get_tmp_string()` for `%s`, ...), and
//! those conversions can warn ("Array to string conversion", "The float
//! ... is not representable as an int") or call `__toString()`. The
//! formatting engine has no access to the VM, so formatting runs twice: a
//! first pass with side-effect-free placeholder values records which
//! conversions happen in which order; the VM then performs exactly those
//! conversions, and the second pass formats with the real values.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};

use php_runtime::{Value, ZStr};
use php_support::fmt::printf::i64_digits;
use php_support::fmt::{
    php_formatted_print_into, ArgSource, FormatArg, FormatError, FormatOptions,
};
use php_support::Diagnostic;
use php_vm::ext::{Args, ModuleBuilder, VmResult};
use php_vm::Vm;

use crate::to_str;

/// The conversion a format directive applies to its argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Int,
    Float,
    Str,
}

/// First-pass argument: records conversions, returns placeholders.
struct Recorder<'a> {
    idx: usize,
    exact: Option<i64>,
    log: &'a RefCell<Vec<(usize, Kind)>>,
}

impl Recorder<'_> {
    fn note(&self, k: Kind) {
        self.log.borrow_mut().push((self.idx, k));
    }
}

impl FormatArg for Recorder<'_> {
    fn as_int(&self) -> i64 {
        self.note(Kind::Int);
        self.exact.unwrap_or(0)
    }
    fn as_float(&self) -> f64 {
        self.note(Kind::Float);
        0.0
    }
    fn as_str(&self) -> Cow<'_, [u8]> {
        self.note(Kind::Str);
        Cow::Borrowed(b"")
    }
    fn exact_int(&self) -> Option<i64> {
        self.exact
    }
}

/// Second-pass argument with the VM-converted values.
#[derive(Default)]
struct Converted {
    int: i64,
    float: f64,
    string: Option<ZStr>,
    exact: Option<i64>,
}

impl FormatArg for Converted {
    fn as_int(&self) -> i64 {
        self.int
    }
    fn as_float(&self) -> f64 {
        self.float
    }
    fn as_str(&self) -> Cow<'_, [u8]> {
        Cow::Borrowed(self.string.as_ref().map_or(&[][..], ZStr::as_bytes))
    }
    fn exact_int(&self) -> Option<i64> {
        self.exact
    }
}

/// Single-pass argument for values whose conversions have no side
/// effects and need no VM state (integers, booleans, null, strings used as
/// strings, floats used as floats). Any other conversion sets `bail`, and
/// the caller discards the result and takes the two-pass path.
struct Plain<'a> {
    v: &'a Value,
    bail: &'a Cell<bool>,
}

impl Plain<'_> {
    fn give_up<T: Default>(&self) -> T {
        self.bail.set(true);
        T::default()
    }
}

impl FormatArg for Plain<'_> {
    fn as_int(&self) -> i64 {
        match self.v.kind() {
            php_runtime::Kind::Int(i) => *i,
            php_runtime::Kind::Bool(b) => i64::from(*b),
            php_runtime::Kind::Undef | php_runtime::Kind::Null => 0,
            _ => self.give_up(),
        }
    }
    #[allow(clippy::cast_precision_loss)]
    fn as_float(&self) -> f64 {
        match self.v.kind() {
            php_runtime::Kind::Int(i) => *i as f64,
            php_runtime::Kind::Float(f) => *f,
            php_runtime::Kind::Bool(b) => f64::from(u8::from(*b)),
            php_runtime::Kind::Undef | php_runtime::Kind::Null => 0.0,
            _ => self.give_up(),
        }
    }
    fn as_str(&self) -> Cow<'_, [u8]> {
        match self.v.kind() {
            php_runtime::Kind::Str(s) => Cow::Borrowed(s.as_bytes()),
            php_runtime::Kind::Int(i) => Cow::Owned(i.to_string().into_bytes()),
            php_runtime::Kind::Bool(&true) => Cow::Borrowed(b"1"),
            php_runtime::Kind::Bool(&false)
            | php_runtime::Kind::Undef
            | php_runtime::Kind::Null => Cow::Borrowed(b""),
            _ => {
                self.bail.set(true);
                Cow::Borrowed(b"")
            }
        }
    }
    fn as_str_in<'a>(&'a self, scratch: &'a mut [u8; 21]) -> Cow<'a, [u8]> {
        match self.v.kind() {
            php_runtime::Kind::Int(i) => Cow::Borrowed(i64_digits(scratch, *i)),
            _ => self.as_str(),
        }
    }
    fn exact_int(&self) -> Option<i64> {
        match self.v.kind() {
            php_runtime::Kind::Int(i) => Some(*i),
            _ => None,
        }
    }
}

/// Maps the engine's result to the VM: diagnostics first, then the
/// thrown error, as `php_formatted_print()` does.
fn finish(vm: &mut Vm, r: Result<(), FormatError>, diags: Vec<Diagnostic>) -> VmResult<()> {
    emit_diags(vm, diags)?;
    match r {
        Ok(()) => Ok(()),
        Err(FormatError::ValueError(m)) => Err(vm.throw("ValueError", &m)),
        Err(FormatError::ArgumentCountError(m)) => Err(vm.throw("ArgumentCountError", &m)),
        Err(FormatError::Fatal(m)) => Err(vm.fatal(&m)),
    }
}

fn emit_diags(vm: &mut Vm, diags: Vec<Diagnostic>) -> VmResult<()> {
    for d in diags {
        let level = i64::from(d.level.0);
        if d.docref {
            match level {
                crate::E_WARNING => vm.php_warning(&d.message)?,
                crate::E_NOTICE => vm.php_notice(&d.message)?,
                _ => vm.php_deprecated(&d.message)?,
            }
        } else {
            vm.raise(level, &d.message)?;
        }
    }
    Ok(())
}

/// Reusable result buffer: `sprintf()`/`printf()` format into it and copy
/// the bytes out once, so a call allocates only its result string.
const SCRATCH_KEEP: usize = 1 << 16;

thread_local! {
    static SCRATCH: Cell<Vec<u8>> = const { Cell::new(Vec::new()) };
}

/// Runs `f` with the empty thread-local scratch buffer (a nested call made
/// from a conversion hook gets a fresh one).
fn with_scratch<R>(f: impl FnOnce(&mut Vec<u8>) -> R) -> R {
    let mut buf = SCRATCH.try_with(Cell::take).unwrap_or_default();
    buf.clear();
    let r = f(&mut buf);
    if buf.capacity() <= SCRATCH_KEEP {
        let _ = SCRATCH.try_with(|c| c.set(buf));
    }
    r
}

/// Calls `f` with the values as a slice of references, on the stack for
/// the usual few arguments.
fn with_refs<'v, R>(
    len: usize,
    mut values: impl Iterator<Item = &'v Value>,
    f: impl FnOnce(&[&'v Value]) -> R,
) -> R {
    const INLINE: usize = 8;
    let Some(first) = values.next() else {
        return f(&[]);
    };
    if len <= INLINE {
        let mut arr = [first; INLINE];
        let mut n = 1;
        for (slot, v) in arr[1..].iter_mut().zip(values) {
            *slot = v;
            n += 1;
        }
        f(&arr[..n])
    } else {
        let all: Vec<&Value> = std::iter::once(first).chain(values).collect();
        f(&all)
    }
}

/// `php_formatted_print()` with lazy, VM-performed argument conversions:
/// the engine behind `sprintf()` and friends, exported for `fprintf()` /
/// `vfprintf()` in the stream binding (`source` is
/// `ArgSource::Variadic(2)` / `ArgSource::Array` there).
///
/// # Errors
///
/// Throws `ValueError`/`ArgumentCountError` (or a fatal error) exactly
/// like PHP, and propagates exceptions from argument conversions.
pub fn format(vm: &mut Vm, fmt: &[u8], values: &[Value], source: ArgSource) -> VmResult<Vec<u8>> {
    let mut out = Vec::with_capacity(fmt.len() + 16);
    with_refs(values.len(), values.iter(), |refs| {
        format_into(vm, &mut out, fmt, refs, source)
    })?;
    Ok(out)
}

/// [`format`] appending to `out`, over borrowed values.
fn format_into(
    vm: &mut Vm,
    out: &mut Vec<u8>,
    fmt: &[u8],
    values: &[&Value],
    source: ArgSource,
) -> VmResult<()> {
    const INLINE: usize = 8;
    let opts = FormatOptions {
        source,
        decimal_point: php_support::fmt::locale::decimal_point(),
    };
    // Fast path: one formatting pass when no conversion can have a side
    // effect (the common `%d`/`%s`/`%.2f` over ints, strings and floats).
    if !values.iter().any(|v| v.is_reference()) {
        let bail = Cell::new(false);
        let mut diags: Vec<Diagnostic> = Vec::new();
        let r = if values.len() <= INLINE {
            let plain: [Plain<'_>; INLINE] = std::array::from_fn(|i| Plain {
                v: values.get(i).copied().unwrap_or(Value::null_ref()),
                bail: &bail,
            });
            let refs: [&dyn FormatArg; INLINE] =
                std::array::from_fn(|i| &plain[i] as &dyn FormatArg);
            php_formatted_print_into(out, fmt, &refs[..values.len()], opts, &mut diags)
        } else {
            let plain: Vec<Plain<'_>> = values.iter().map(|&v| Plain { v, bail: &bail }).collect();
            let refs: Vec<&dyn FormatArg> = plain.iter().map(|a| a as &dyn FormatArg).collect();
            php_formatted_print_into(out, fmt, &refs, opts, &mut diags)
        };
        if !bail.get() {
            return finish(vm, r, diags);
        }
        out.clear();
    }
    let values: Vec<Value> = values.iter().map(|v| Value::deref(v)).collect();
    let exact = |v: &Value| v.as_int();
    let log = RefCell::new(Vec::new());
    {
        let rec: Vec<Recorder<'_>> = values
            .iter()
            .enumerate()
            .map(|(idx, v)| Recorder {
                idx,
                exact: exact(v),
                log: &log,
            })
            .collect();
        let refs: Vec<&dyn FormatArg> = rec.iter().map(|a| a as &dyn FormatArg).collect();
        let mut sink: Vec<Diagnostic> = Vec::new();
        // Errors surface again (identically) in the second pass.
        let _ = php_formatted_print_into(out, fmt, &refs, opts, &mut sink);
        out.clear();
    }
    let mut conv: Vec<Converted> = values
        .iter()
        .map(|v| Converted {
            exact: exact(v),
            ..Converted::default()
        })
        .collect();
    for (idx, kind) in log.into_inner() {
        let v = &values[idx];
        match kind {
            Kind::Int => conv[idx].int = vm.value_to_int(v)?,
            Kind::Float => conv[idx].float = vm.value_to_float(v)?,
            Kind::Str => conv[idx].string = Some(to_str(vm, v)?),
        }
    }
    let refs: Vec<&dyn FormatArg> = conv.iter().map(|a| a as &dyn FormatArg).collect();
    let mut diags: Vec<Diagnostic> = Vec::new();
    let r = php_formatted_print_into(out, fmt, &refs, opts, &mut diags);
    finish(vm, r, diags)
}

fn len_value(out: &[u8]) -> Value {
    Value::Int(i64::try_from(out.len()).unwrap_or(i64::MAX))
}

/// Formats `values` into the scratch buffer and hands the bytes to `finish`.
fn run<'v, R>(
    vm: &mut Vm,
    fmt: &ZStr,
    len: usize,
    values: impl Iterator<Item = &'v Value>,
    source: ArgSource,
    finish: impl FnOnce(&mut Vm, &[u8]) -> R,
) -> VmResult<R> {
    with_scratch(|out| {
        with_refs(len, values, |refs| {
            format_into(vm, out, fmt.as_bytes(), refs, source)
        })?;
        Ok(finish(vm, out))
    })
}

fn sprintf(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let f = a.zstr(0);
    let rest = a.values.get(1..).unwrap_or(&[]);
    run(
        vm,
        &f,
        rest.len(),
        rest.iter(),
        ArgSource::Variadic(1),
        |_, out| Value::Str(ZStr::from(out)),
    )
}

fn printf(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let f = a.zstr(0);
    let rest = a.values.get(1..).unwrap_or(&[]);
    run(
        vm,
        &f,
        rest.len(),
        rest.iter(),
        ArgSource::Variadic(1),
        |vm, out| {
            vm.output(out);
            len_value(out)
        },
    )
}

fn vsprintf(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let f = a.zstr(0);
    let arr = a.array_ref(1);
    run(
        vm,
        &f,
        arr.len(),
        arr.values(),
        ArgSource::Array,
        |_, out| Value::Str(ZStr::from(out)),
    )
}

fn vprintf(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let f = a.zstr(0);
    let arr = a.array_ref(1);
    run(
        vm,
        &f,
        arr.len(),
        arr.values(),
        ArgSource::Array,
        |vm, out| {
            vm.output(out);
            len_value(out)
        },
    )
}

/// Registers the `formatted_print.c` functions (`fprintf`/`vfprintf`
/// belong to the stream binding).
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.function_static("sprintf(string $format, mixed ...$values): string", sprintf)
        .function_static("printf(string $format, mixed ...$values): int", printf)
        .function_static("vprintf(string $format, array $values): int", vprintf)
        .function_static("vsprintf(string $format, array $values): string", vsprintf);
}
