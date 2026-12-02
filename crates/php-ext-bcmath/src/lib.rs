// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `ext/bcmath` for the phprust VM: binds the `php-bcmath` library (the
//! procedural `bc*()` functions and `BcMath\Number`) through the
//! `php_vm::ext` extension API.
//!
//! The `bcmath.scale` INI entry is the single source of truth for the
//! default scale: every call reads it, and `bcscale()` alters it like
//! `zend_alter_ini_entry()`.
//!
//! The extension also declares the `RoundingMode` enum (ext/standard in
//! php-src master) when no other extension has done so.

// Native handlers share one signature even when they cannot fail.
#![allow(clippy::unnecessary_wraps)]

mod number;

use php_bcmath::{BcError, BcMath, ErrorKind, FastOp, RoundingMode, SmallOut};
use php_runtime::{Obj, Value, ZArray, ZStr};
use php_support::ini::{Access, IniDirective, ModifyHandler};
use php_vm::ext::{Args, ClassBuilder, Extension, ModuleBuilder, Throw, VmResult};
use php_vm::Vm;

/// The `bcmath` extension.
#[derive(Debug, Clone, Copy, Default)]
pub struct Bcmath;

/// `E_DEPRECATED`.
pub(crate) const E_DEPRECATED: i64 = 8192;

/// Converts a library error into the PHP exception (or the fatal
/// out-of-memory error).
pub(crate) fn throw(vm: &mut Vm, e: &BcError) -> Throw {
    if e.kind == ErrorKind::OutOfMemory {
        let tried = e
            .message
            .rsplit("allocate ")
            .next()
            .and_then(|s| s.split(' ').next())
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);
        return out_of_memory(vm, tried);
    }
    vm.throw(e.kind.class_name(), &e.message)
}

/// The `emalloc(bytes)` of a `bc_num` that cannot fit (bcmath's
/// allocations are not fallible). Beyond the hard memory ceiling a real
/// allocation is attempted, so the CLI's hard-limit handler reports `Hard
/// memory limit of N bytes exhausted` and terminates, as
/// `zend_mm_hard_limit_error` does (GH-17398); below it, the size does not
/// fit in `memory_limit` and raises the `Allowed memory size` fatal.
#[cold]
fn out_of_memory(vm: &mut Vm, bytes: usize) -> Throw {
    let beyond_hard = php_memlimit::hard_limit()
        .is_some_and(|hard| bytes > hard.saturating_sub(php_memlimit::usage()));
    if beyond_hard {
        // Rust refuses capacities above `isize::MAX` without asking the
        // allocator, but any such size is far beyond every hard ceiling.
        let probe_size = bytes.min(isize::MAX.unsigned_abs());
        let mut probe: Vec<u8> = Vec::new();
        if probe.try_reserve_exact(probe_size).is_ok() {
            drop(std::hint::black_box(probe));
        }
    }
    let msg = match php_memlimit::try_reserve(bytes) {
        Err(over) => over.to_string(),
        Ok(()) => {
            // No accounting allocator (library tests) or no limit: keep the
            // `memory_limit` model.
            let limit = vm
                .ini_string("memory_limit")
                .map_or(128 * 1024 * 1024, |raw| {
                    php_support::ini::parse_quantity(&raw).0
                });
            format!(
                "Allowed memory size of {limit} bytes exhausted (tried to allocate {bytes} bytes)"
            )
        }
    };
    // Handled here, so the VM's post-call poll does not raise it again.
    let _ = php_memlimit::take();
    vm.fatal(&msg)
}

/// Maps a library result to a VM result.
pub(crate) fn lift<T>(vm: &mut Vm, r: Result<T, BcError>) -> VmResult<T> {
    r.map_err(|e| throw(vm, &e))
}

/// The library state for the current `bcmath.scale` value.
fn state(vm: &Vm) -> BcMath {
    let mut bc = BcMath::new();
    bc.set_ini_scale(vm.ini_long("bcmath.scale"));
    bc
}

/// The library state for a call whose `$scale` argument is `scale`: the INI
/// default is only read when the argument is `null`.
#[inline]
fn state_for(vm: &Vm, scale: Option<i64>) -> BcMath {
    if scale.is_some() {
        BcMath::new()
    } else {
        state(vm)
    }
}

/// The result string, written in place at its exact length.
#[inline]
fn small_value(o: &SmallOut) -> Value {
    Value::Str(ZStr::build(o.len(), |b| o.write_to(b)))
}

/// A `?int $scale = null` argument.
#[inline]
pub(crate) fn scale_arg(a: &Args, n: usize) -> Option<i64> {
    match a.values.get(n) {
        Some(&Value::Int(i)) if a.has(n) => Some(i),
        Some(Value::Reference(_)) => match a.opt(n) {
            Some(Value::Int(i)) => Some(i),
            _ => None,
        },
        _ => None,
    }
}

fn str_value(s: &str) -> Value {
    Value::Str(ZStr::from(s))
}

/// Reads a `RoundingMode` enum case argument (default `HalfAwayFromZero`).
pub(crate) fn rounding_mode(vm: &mut Vm, v: Option<Value>) -> VmResult<RoundingMode> {
    let Some(Value::Object(o)) = v else {
        return Ok(RoundingMode::HalfAwayFromZero);
    };
    let name = vm.get_property(&o, "name")?;
    let name = vm.value_to_string(&name)?;
    Ok(RoundingMode::from_name(&name.to_string_lossy()).unwrap_or(RoundingMode::HalfAwayFromZero))
}

type Binary = fn(&BcMath, &[u8], &[u8], Option<i64>) -> Result<String, BcError>;

#[inline]
fn binary(vm: &mut Vm, a: &Args, op: FastOp, f: Binary) -> VmResult<Value> {
    let scale = scale_arg(a, 2);
    let bc = state_for(vm, scale);
    let (n1, n2) = (a.zstr(0), a.zstr(1));
    if let Some(o) = bc.fast_binary(op, n1.as_bytes(), n2.as_bytes(), scale) {
        return Ok(small_value(&o));
    }
    let r = f(&bc, n1.as_bytes(), n2.as_bytes(), scale);
    lift(vm, r).map(|s| str_value(&s))
}

fn bcadd(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    binary(vm, a, FastOp::Add, BcMath::bcadd)
}

fn bcsub(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    binary(vm, a, FastOp::Sub, BcMath::bcsub)
}

fn bcmul(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    binary(vm, a, FastOp::Mul, BcMath::bcmul)
}

fn bcdiv(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    binary(vm, a, FastOp::Div, BcMath::bcdiv)
}

fn bcmod(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    binary(vm, a, FastOp::Mod, BcMath::bcmod)
}

fn bcpow(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    binary(vm, a, FastOp::Pow, BcMath::bcpow)
}

fn bcdivmod(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let bc = state(vm);
    let r = bc.bcdivmod(a.str(0).as_bytes(), a.str(1).as_bytes(), scale_arg(a, 2));
    let (q, r) = lift(vm, r)?;
    Ok(Value::Array(ZArray::from_values([
        str_value(&q),
        str_value(&r),
    ])))
}

fn bcpowmod(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let scale = scale_arg(a, 3);
    let bc = state_for(vm, scale);
    let (n, e, m) = (a.zstr(0), a.zstr(1), a.zstr(2));
    if let Some(o) = bc.fast_powmod(n.as_bytes(), e.as_bytes(), m.as_bytes(), scale) {
        return Ok(small_value(&o));
    }
    let r = bc.bcpowmod(n.as_bytes(), e.as_bytes(), m.as_bytes(), scale);
    lift(vm, r).map(|s| str_value(&s))
}

fn bcsqrt(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let scale = scale_arg(a, 1);
    let bc = state_for(vm, scale);
    let n = a.zstr(0);
    if let Some(o) = bc.fast_sqrt(n.as_bytes(), scale) {
        return Ok(small_value(&o));
    }
    let r = bc.bcsqrt(n.as_bytes(), scale);
    lift(vm, r).map(|s| str_value(&s))
}

fn bccomp(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let scale = scale_arg(a, 2);
    let bc = state_for(vm, scale);
    let (n1, n2) = (a.zstr(0), a.zstr(1));
    if let Some(v) = bc.fast_bccomp(n1.as_bytes(), n2.as_bytes(), scale) {
        return Ok(Value::Int(v));
    }
    let r = bc.bccomp(n1.as_bytes(), n2.as_bytes(), scale);
    lift(vm, r).map(Value::Int)
}

fn bcscale(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let mut bc = state(vm);
    let new = scale_arg(a, 0);
    let old = lift(vm, bc.bcscale(new))?;
    if let Some(s) = new {
        let mut sink: Vec<php_support::Diagnostic> = Vec::new();
        vm.ini.alter(
            "bcmath.scale",
            s.to_string().as_bytes(),
            Access::USER,
            php_support::ini::Stage::Runtime,
            false,
            &mut sink,
        );
    }
    Ok(Value::Int(old))
}

fn bcfloor(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let r = state(vm).bcfloor(a.str(0).as_bytes());
    lift(vm, r).map(|s| str_value(&s))
}

fn bcceil(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let r = state(vm).bcceil(a.str(0).as_bytes());
    lift(vm, r).map(|s| str_value(&s))
}

fn bcround(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let precision = if a.has(1) { a.int(1) } else { 0 };
    let mode = rounding_mode(vm, a.opt(2))?;
    let r = state(vm).bcround(a.str(0).as_bytes(), precision, mode);
    lift(vm, r).map(|s| str_value(&s))
}

/// Declares the internal `enum RoundingMode` (ext/standard's
/// `math.stub.php` in php-src master) unless another extension already has.
fn register_rounding_mode(vm: &mut Vm) {
    if vm.find_class(b"RoundingMode").is_some() {
        return;
    }
    let mut b = ClassBuilder::new("RoundingMode").unit_enum();
    for m in RoundingMode::ALL {
        b = b.case(m.name(), None);
    }
    b.register(vm);
}

/// Whether `o` is a `BcMath\Number`.
pub(crate) fn is_number(o: &Obj) -> bool {
    php_vm::object::has_internal::<number::State>(o)
}

impl Extension for Bcmath {
    fn name(&self) -> &'static str {
        "bcmath"
    }

    fn register(&self, m: &mut ModuleBuilder<'_>) {
        register_rounding_mode(m.vm());
        m.ini(IniDirective::new(
            "bcmath.scale",
            Some("0"),
            Access::ALL,
            ModifyHandler::LongGEZero,
            "bcmath",
        ));
        m.function_static(
            "bcadd(string $num1, string $num2, ?int $scale = null): string",
            bcadd,
        )
        .function_static(
            "bcsub(string $num1, string $num2, ?int $scale = null): string",
            bcsub,
        )
        .function_static(
            "bcmul(string $num1, string $num2, ?int $scale = null): string",
            bcmul,
        )
        .function_static(
            "bcdiv(string $num1, string $num2, ?int $scale = null): string",
            bcdiv,
        )
        .function_static(
            "bcmod(string $num1, string $num2, ?int $scale = null): string",
            bcmod,
        )
        .function_static(
            "bcdivmod(string $num1, string $num2, ?int $scale = null): array",
            bcdivmod,
        )
        .function_static(
            "bcpowmod(string $num, string $exponent, string $modulus, ?int $scale = null): string",
            bcpowmod,
        )
        .function_static(
            "bcpow(string $num, string $exponent, ?int $scale = null): string",
            bcpow,
        )
        .function_static("bcsqrt(string $num, ?int $scale = null): string", bcsqrt)
        .function_static(
            "bccomp(string $num1, string $num2, ?int $scale = null): int",
            bccomp,
        )
        .function_static("bcscale(?int $scale = null): int", bcscale)
        .function_static("bcfloor(string $num): string", bcfloor)
        .function_static("bcceil(string $num): string", bcceil)
        .function_static(
            "bcround(string $num, int $precision = 0, RoundingMode $mode = RoundingMode::HalfAwayFromZero): string",
            bcround,
        );
        number::register(m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_arg_ignores_null() {
        let a = Args {
            values: vec![Value::Null, Value::Int(3)],
            passed: vec![true, true],
            named: Vec::new(),
            this: None,
            called: None,
            func: None,
        };
        assert_eq!(scale_arg(&a, 0), None);
        assert_eq!(scale_arg(&a, 1), Some(3));
        assert_eq!(scale_arg(&a, 2), None);
    }
}
