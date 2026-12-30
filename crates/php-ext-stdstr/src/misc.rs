// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `pack.c`, `scanf.c`, `uuencode.c`, `quot_print.c`, `versioning.c`,
//! `soundex.c`, `metaphone.c` and `levenshtein.c`.

use php_runtime::{CastTarget, Kind, RuntimeContext, Value, ZArray, ZStr};
use std::cell::RefCell;

use php_stdstr::error::{Notices, StdResult};
use php_stdstr::pack::{self, PackValue, UnpackValue};
use php_stdstr::scanf::{self, ScanValue, SscanfResult};
use php_stdstr::{analysis, quoted_printable, uuencode, versioning};
use php_vm::ext::{Args, ModuleBuilder, VmResult};
use php_vm::Vm;

use crate::{bytes, check, emit, mem, opt_bytes, to_str};

/// The conversion `pack()` applies to an argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Conv {
    Long,
    Double,
    Bytes,
}

/// First-pass `pack()` argument: records the conversions the format asks
/// for (the library's [`PackValue`] has no access to the VM, and PHP's
/// conversions may warn or call `__toString()`).
struct PackRecorder<'a> {
    idx: usize,
    log: &'a RefCell<Vec<(usize, Conv, u8)>>,
}

impl PackValue for PackRecorder<'_> {
    fn to_long(&self, _notices: &mut Notices) -> i64 {
        self.log.borrow_mut().push((self.idx, Conv::Long, 0));
        0
    }
    fn to_long_for(&self, code: u8, _notices: &mut Notices) -> i64 {
        self.log.borrow_mut().push((self.idx, Conv::Long, code));
        0
    }
    fn to_double(&self) -> f64 {
        self.log.borrow_mut().push((self.idx, Conv::Double, 0));
        0.0
    }
    fn to_double_for(&self, code: u8) -> f64 {
        self.log.borrow_mut().push((self.idx, Conv::Double, code));
        0.0
    }
    fn to_bytes(&self) -> StdResult<Vec<u8>> {
        self.log.borrow_mut().push((self.idx, Conv::Bytes, 0));
        Ok(Vec::new())
    }
}

/// `pack()`'s `zend_argument_type_error` for a value that is not a number
/// of the kind (`int` or `float`) format code `code` takes (php-src #23590).
fn pack_type_error(vm: &mut Vm, arg_num: usize, kind: &str, code: u8, v: &Value) -> php_vm::Throw {
    vm.throw(
        "TypeError",
        &format!(
            "pack(): Argument #{arg_num} must be of type {kind} for format code '{}', {} given",
            code as char,
            v.value_name()
        ),
    )
}

/// `zval_try_get_long()` with `pack()`'s format-code `TypeError` (php-src #23590).
fn pack_try_long(vm: &mut Vm, arg_num: usize, code: u8, v: &Value) -> VmResult<i64> {
    match v.kind() {
        Kind::Undef | Kind::Null | Kind::Bool(false) => Ok(0),
        Kind::Bool(true) => Ok(1),
        Kind::Int(i) => Ok(*i),
        Kind::Float(d) => {
            let l = php_runtime::convert::dval_to_lval_silent(*d);
            if !php_runtime::convert::double_fits_long(*d) {
                vm.raise(
                    crate::E_WARNING,
                    &format!(
                        "The float {} is not representable as an int, cast occurred",
                        php_runtime::float::format_double_h(*d, -1)
                    ),
                )?;
            } else if !php_runtime::convert::is_long_compatible(*d, l) {
                vm.raise(
                    crate::E_DEPRECATED,
                    &format!(
                        "Implicit conversion from float {} to int loses precision",
                        php_runtime::float::format_double_h(*d, -1)
                    ),
                )?;
            }
            Ok(l)
        }
        Kind::Str(s) => {
            let Some(n) = php_runtime::numeric::is_numeric_string_ex(s.as_bytes(), true) else {
                return Err(pack_type_error(vm, arg_num, "int", code, v));
            };
            if n.trailing_data {
                vm.raise(crate::E_WARNING, "A non-numeric value encountered")?;
            }
            match n.value {
                php_runtime::numeric::Number::Int(i) => Ok(i),
                php_runtime::numeric::Number::Float(d) => {
                    let l = php_runtime::convert::dval_to_lval_cap(d);
                    if !php_runtime::convert::is_long_compatible(d, l) {
                        vm.raise(
                            crate::E_DEPRECATED,
                            &format!(
                                "Implicit conversion from float-string \"{s}\" to int loses precision"
                            ),
                        )?;
                    }
                    Ok(l)
                }
            }
        }
        Kind::Reference(r) => {
            let inner = r.get();
            pack_try_long(vm, arg_num, code, &inner)
        }
        // `Z_OBJ_HT_P(op)->cast_object(obj, &dst, IS_LONG)`: an object that
        // casts to a number (GMP) is taken; any other fails without a
        // message of its own.
        Kind::Object(o) => {
            let o = o.clone();
            match RuntimeContext::cast_object(vm, &o, CastTarget::Int) {
                Ok(Some(n)) => match n.kind() {
                    Kind::Int(i) => Ok(*i),
                    _ => Err(pack_type_error(vm, arg_num, "int", code, v)),
                },
                Ok(None) => Err(pack_type_error(vm, arg_num, "int", code, v)),
                Err(e) => Err(vm.throw_runtime_error(e)),
            }
        }
        Kind::Array(_) | Kind::Resource(_) => Err(pack_type_error(vm, arg_num, "int", code, v)),
    }
}

/// `zval_try_get_double()` with `pack()`'s format-code `TypeError` (php-src #23590).
#[allow(clippy::cast_precision_loss)]
fn pack_try_double(vm: &mut Vm, arg_num: usize, code: u8, v: &Value) -> VmResult<f64> {
    match v.kind() {
        Kind::Undef | Kind::Null | Kind::Bool(false) => Ok(0.0),
        Kind::Bool(true) => Ok(1.0),
        Kind::Int(i) => Ok(*i as f64),
        Kind::Float(d) => Ok(*d),
        Kind::Str(s) => {
            let Some(n) = php_runtime::numeric::is_numeric_string_ex(s.as_bytes(), true) else {
                return Err(pack_type_error(vm, arg_num, "float", code, v));
            };
            let result = match n.value {
                php_runtime::numeric::Number::Float(d) => d,
                php_runtime::numeric::Number::Int(0) => {
                    php_runtime::numeric::str_to_f64(s.as_bytes())
                }
                php_runtime::numeric::Number::Int(i) => i as f64,
            };
            if n.trailing_data {
                vm.raise(crate::E_WARNING, "A non-numeric value encountered")?;
            }
            Ok(result)
        }
        Kind::Reference(r) => {
            let inner = r.get();
            pack_try_double(vm, arg_num, code, &inner)
        }
        // `Z_OBJ_HT_P(op)->cast_object(obj, &dst, IS_DOUBLE)`.
        Kind::Object(o) => {
            let o = o.clone();
            match RuntimeContext::cast_object(vm, &o, CastTarget::Float) {
                Ok(Some(n)) => match n.kind() {
                    Kind::Float(d) => Ok(*d),
                    _ => Err(pack_type_error(vm, arg_num, "float", code, v)),
                },
                Ok(None) => Err(pack_type_error(vm, arg_num, "float", code, v)),
                Err(e) => Err(vm.throw_runtime_error(e)),
            }
        }
        Kind::Array(_) | Kind::Resource(_) => Err(pack_type_error(vm, arg_num, "float", code, v)),
    }
}

/// Second-pass `pack()` argument with the VM-converted values.
#[derive(Default)]
struct PackConverted {
    long: i64,
    double: f64,
    bytes: Vec<u8>,
}

impl PackValue for PackConverted {
    // The VM converted the value, with its diagnostics, in the first pass.
    fn to_long(&self, _notices: &mut Notices) -> i64 {
        self.long
    }
    fn to_double(&self) -> f64 {
        self.double
    }
    fn to_bytes(&self) -> StdResult<Vec<u8>> {
        Ok(self.bytes.clone())
    }
}

fn pack_fn(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let format = a.str(0);
    let fmt = format.as_bytes();
    if fmt.len() == 1 && a.values.len() == 2 {
        let v = a.values[1].deref();
        let c = fmt[0];
        match c {
            b'c' | b'C' => {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let b = [pack_try_long(vm, 2, c, &v)? as u8];
                return Ok(Value::Str(ZStr::from(&b[..])));
            }
            b'n' => {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let b = (pack_try_long(vm, 2, c, &v)? as u16).to_be_bytes();
                return Ok(Value::Str(ZStr::from(&b[..])));
            }
            b's' | b'S' | b'v' => {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let b = (pack_try_long(vm, 2, c, &v)? as u16).to_le_bytes();
                return Ok(Value::Str(ZStr::from(&b[..])));
            }
            b'N' => {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let b = (pack_try_long(vm, 2, c, &v)? as u32).to_be_bytes();
                return Ok(Value::Str(ZStr::from(&b[..])));
            }
            b'i' | b'I' | b'l' | b'L' | b'V' => {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let b = (pack_try_long(vm, 2, c, &v)? as u32).to_le_bytes();
                return Ok(Value::Str(ZStr::from(&b[..])));
            }
            b'J' => {
                #[allow(clippy::cast_sign_loss)]
                let b = (pack_try_long(vm, 2, c, &v)? as u64).to_be_bytes();
                return Ok(Value::Str(ZStr::from(&b[..])));
            }
            b'q' | b'Q' | b'P' => {
                #[allow(clippy::cast_sign_loss)]
                let b = (pack_try_long(vm, 2, c, &v)? as u64).to_le_bytes();
                return Ok(Value::Str(ZStr::from(&b[..])));
            }
            b'G' => {
                #[allow(clippy::cast_possible_truncation)]
                let b = (pack_try_double(vm, 2, c, &v)? as f32).to_be_bytes();
                return Ok(Value::Str(ZStr::from(&b[..])));
            }
            b'f' | b'g' => {
                #[allow(clippy::cast_possible_truncation)]
                let b = (pack_try_double(vm, 2, c, &v)? as f32).to_le_bytes();
                return Ok(Value::Str(ZStr::from(&b[..])));
            }
            b'E' => {
                let b = pack_try_double(vm, 2, c, &v)?.to_be_bytes();
                return Ok(Value::Str(ZStr::from(&b[..])));
            }
            b'd' | b'e' => {
                let b = pack_try_double(vm, 2, c, &v)?.to_le_bytes();
                return Ok(Value::Str(ZStr::from(&b[..])));
            }
            _ => {}
        }
    }
    let values: Vec<Value> = a.values.iter().skip(1).map(Value::deref).collect();
    let log = RefCell::new(Vec::new());
    {
        let rec: Vec<PackRecorder<'_>> = (0..values.len())
            .map(|idx| PackRecorder { idx, log: &log })
            .collect();
        let mut sink = Notices::new();
        // Format errors are reported by the second pass.
        let _ = pack::pack(fmt, &rec, &mut sink);
    }
    let mut conv: Vec<PackConverted> = values.iter().map(|_| PackConverted::default()).collect();
    for (idx, kind, code) in log.into_inner() {
        let v = &values[idx];
        let arg_num = idx + 2;
        match kind {
            Conv::Long => conv[idx].long = pack_try_long(vm, arg_num, code, v)?,
            Conv::Double => conv[idx].double = pack_try_double(vm, arg_num, code, v)?,
            Conv::Bytes => conv[idx].bytes = to_str(vm, v)?.as_bytes().to_vec(),
        }
    }
    let mut n = Notices::new();
    let mut out = crate::Out::new();
    let r = pack::pack_into(fmt, &conv, &mut n, &mut out);
    emit(vm, n)?;
    check(vm, r)?;
    Ok(Value::Str(out.finish()))
}

fn unpack_fn(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (format, data) = (a.str(0), a.str(1));
    let off = a.int(2);
    let fmt = format.as_bytes();
    if fmt.len() == 1 && off >= 0 {
        let db = data.as_bytes();
        let off_u = usize::try_from(off).unwrap_or(usize::MAX);
        if off_u <= db.len() {
            let s = &db[off_u..];
            let fast = match fmt[0] {
                b'c' if !s.is_empty() =>
                {
                    #[allow(clippy::cast_possible_wrap)]
                    Some(Value::Int(i64::from(s[0] as i8)))
                }
                b'C' if !s.is_empty() => Some(Value::Int(i64::from(s[0]))),
                b's' if s.len() >= 2 => {
                    Some(Value::Int(i64::from(i16::from_le_bytes([s[0], s[1]]))))
                }
                b'S' | b'v' if s.len() >= 2 => {
                    Some(Value::Int(i64::from(u16::from_le_bytes([s[0], s[1]]))))
                }
                b'n' if s.len() >= 2 => {
                    Some(Value::Int(i64::from(u16::from_be_bytes([s[0], s[1]]))))
                }
                b'i' | b'l' if s.len() >= 4 => Some(Value::Int(i64::from(i32::from_le_bytes([
                    s[0], s[1], s[2], s[3],
                ])))),
                b'I' | b'L' | b'V' if s.len() >= 4 => {
                    Some(Value::Int(i64::from(u32::from_le_bytes([
                        s[0], s[1], s[2], s[3],
                    ]))))
                }
                b'N' if s.len() >= 4 => Some(Value::Int(i64::from(u32::from_be_bytes([
                    s[0], s[1], s[2], s[3],
                ])))),
                b'q' | b'Q' | b'P' if s.len() >= 8 => {
                    let b = [s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]];
                    #[allow(clippy::cast_possible_wrap)]
                    Some(Value::Int(u64::from_le_bytes(b) as i64))
                }
                b'J' if s.len() >= 8 => {
                    let b = [s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]];
                    #[allow(clippy::cast_possible_wrap)]
                    Some(Value::Int(u64::from_be_bytes(b) as i64))
                }
                b'f' | b'g' if s.len() >= 4 => Some(Value::Float(f64::from(f32::from_le_bytes([
                    s[0], s[1], s[2], s[3],
                ])))),
                b'G' if s.len() >= 4 => Some(Value::Float(f64::from(f32::from_be_bytes([
                    s[0], s[1], s[2], s[3],
                ])))),
                b'd' | b'e' if s.len() >= 8 => {
                    let b = [s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]];
                    Some(Value::Float(f64::from_le_bytes(b)))
                }
                b'E' if s.len() >= 8 => {
                    let b = [s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]];
                    Some(Value::Float(f64::from_be_bytes(b)))
                }
                _ => None,
            };
            if let Some(val) = fast {
                let mut arr = ZArray::with_capacity(1);
                arr.make_mut().insert(php_runtime::ArrayKey::Int(1), val);
                return Ok(Value::Array(arr));
            }
        }
    }
    // `C*`/`c*` (one element per remaining byte) is the format that can
    // turn a script-sized string into a huge array.
    if fmt.windows(2).any(|w| matches!(w, [b'c' | b'C', b'*'])) {
        mem::check(vm, data.len().saturating_mul(mem::elem(0)))?;
    }
    let mut n = Notices::new();
    let mut table = UnpackTable(php_runtime::HashTable::new());
    let r = pack::unpack_into(fmt, data.as_bytes(), off, &mut n, &mut table);
    emit(vm, n)?;
    Ok(if check(vm, r)? {
        Value::Array(ZArray::from_table(table.0))
    } else {
        Value::Bool(false)
    })
}

/// `unpack()`'s result array, filled as the elements are read.
struct UnpackTable(php_runtime::HashTable);

impl pack::UnpackSink for UnpackTable {
    fn update(&mut self, key: pack::UnpackKeyRef<'_>, value: UnpackValue) {
        let key = match key {
            pack::UnpackKeyRef::Int(i) => php_runtime::ArrayKey::Int(i),
            pack::UnpackKeyRef::Str(s) => php_runtime::ArrayKey::Str(ZStr::from(s)),
        };
        let value = match value {
            UnpackValue::Int(i) => Value::Int(i),
            UnpackValue::Float(f) => Value::Float(f),
            UnpackValue::Str(s) => bytes(s),
        };
        drop(self.0.insert(key, value));
    }
}

fn scan_value(v: ScanValue<ZStr>) -> Value {
    match v {
        ScanValue::Int(i) => Value::Int(i),
        ScanValue::Float(f) => Value::Float(f),
        ScanValue::Str(s) => Value::Str(s),
    }
}

fn sscanf(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let num_vars = a.values.len().saturating_sub(2);
    let r = scanf::sscanf_as(
        a.zstr(0).as_bytes(),
        a.zstr(1).as_bytes(),
        num_vars,
        |b: &[u8]| ZStr::new(b),
    );
    Ok(match check(vm, r)? {
        SscanfResult::Array(None) => Value::Null,
        SscanfResult::Array(Some(vals)) => Value::Array(ZArray::from_values(
            vals.into_iter().map(|v| v.map_or(Value::Null, scan_value)),
        )),
        SscanfResult::Assigned { values, count } => {
            for (i, v) in values.into_iter().enumerate() {
                if let Some(v) = v {
                    a.set_ref(i + 2, scan_value(v));
                }
            }
            Value::Int(count)
        }
    })
}

fn convert_uuencode(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(bytes(uuencode::convert_uuencode(a.str(0).as_bytes())))
}

fn convert_uudecode(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let mut n = Notices::new();
    let r = uuencode::convert_uudecode(a.str(0).as_bytes(), &mut n);
    emit(vm, n)?;
    Ok(opt_bytes(r))
}

fn quoted_printable_decode(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(bytes(quoted_printable::quoted_printable_decode(
        a.str(0).as_bytes(),
    )))
}

fn quoted_printable_encode(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(bytes(quoted_printable::quoted_printable_encode(
        a.str(0).as_bytes(),
    )))
}

fn version_compare(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (v1, v2) = (a.str(0), a.str(1));
    match a.opt(2) {
        None => Ok(Value::Int(i64::from(versioning::version_compare(
            v1.as_bytes(),
            v2.as_bytes(),
        )))),
        Some(op) => {
            let op = to_str(vm, &op)?;
            let r = versioning::version_compare_op(v1.as_bytes(), v2.as_bytes(), op.as_bytes());
            Ok(Value::Bool(check(vm, r)?))
        }
    }
}

fn soundex(_vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(bytes(analysis::soundex(a.str(0).as_bytes())))
}

fn metaphone(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let r = analysis::metaphone(a.str(0).as_bytes(), a.int(1));
    Ok(bytes(check(vm, r)?))
}

fn levenshtein(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let cost = |n: usize| if a.has(n) { a.int(n) } else { 1 };
    if let (Some(s1), Some(s2)) = (
        a.values.first().and_then(Value::as_str),
        a.values.get(1).and_then(Value::as_str),
    ) {
        let (b1, b2) = (s1.as_bytes(), s2.as_bytes());
        if b2.len() >= 256 && !b1.is_empty() {
            let row = (b2.len() + 1).saturating_mul(8);
            mem::check(vm, row)?;
        }
        return Ok(Value::Int(analysis::levenshtein(
            b1,
            b2,
            cost(2),
            cost(3),
            cost(4),
        )));
    }
    let (s1, s2) = (a.str(0), a.str(1));
    if !s1.is_empty() && !s2.is_empty() {
        // The first of the two workspace rows.
        let row = (s2.len() + 1).saturating_mul(8);
        mem::check(vm, row)?;
    }
    let r = analysis::levenshtein(s1.as_bytes(), s2.as_bytes(), cost(2), cost(3), cost(4));
    Ok(Value::Int(r))
}

/// Registers the functions of this module.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.function_static("pack(string $format, mixed ...$values): string", pack_fn)
        .function_static("unpack(string $format, string $string, int $offset = 0): array|false", unpack_fn)
        .function_static("sscanf(string $string, string $format, mixed &...$vars): array|int|null", sscanf)
        .function_static("convert_uuencode(string $string): string", convert_uuencode)
        .function_static("convert_uudecode(string $string): string|false", convert_uudecode)
        .function_static("quoted_printable_decode(string $string): string", quoted_printable_decode)
        .function_static("quoted_printable_encode(string $string): string", quoted_printable_encode)
        .function_static("version_compare(string $version1, string $version2, ?string $operator = null): int|bool", version_compare)
        .function_static("soundex(string $string): string", soundex)
        .function_static("metaphone(string $string, int $max_phonemes = 0): string", metaphone)
        .deprecated("8.6", "use a userland phonetic matching library instead")
        .function_static("levenshtein(string $string1, string $string2, int $insertion_cost = 1, int $replacement_cost = 1, int $deletion_cost = 1): int", levenshtein);
}
