// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The interpreter loop (`execute_ex`) and simple instructions.

use crate::func::Func;
use crate::object;
use crate::opcode::{BinKind, CastKind, FetchMode, Op, Operand, PlaceId, UnKind};
use crate::vm::{CvSlot, FinState, Frame, PendingCall, RetTarget, Throw, Vm, VmResult};
use php_runtime::{ops, BinaryOp, ErrorLevel, Obj, PhpRef, Value, ZArray, ZStr};
use php_runtime::{KeyOwned, KeyRef, Kind, KindMut, Owned};
use std::rc::Rc;

#[cfg(test)]
mod dispatch_tests;
mod hot;
mod spec;

/// `(int)`, `(float)`, `(bool)` or `(array)` of `v` when it converts
/// without a diagnostic and without the VM (a scalar, a string, an array;
/// not an object, a resource, a float out of an int's range): what the
/// cast op's fast path computes. `None` otherwise.
pub(crate) fn plain_cast(kind: crate::opcode::CastKind, v: &Value) -> Option<Value> {
    spec::cast_of(kind, v)
}
pub(crate) mod tape;

/// Upper bound on nested `execute()` runs (internal-to-user callbacks,
/// destructors, `__clone`, magic methods); each one uses native stack.
const MAX_NESTED_EXECUTIONS: u32 = 20000;

/// A number peeked from an operand for the sealed [`Op::Bin`] forms.
#[derive(Clone, Copy)]
enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    #[inline]
    #[allow(clippy::cast_precision_loss)] // php-src's (double) widening
    fn as_f64(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Float(f) => f,
        }
    }
}

/// What an instruction asks the loop to do next.
pub(crate) enum Flow {
    /// Continue with the next instruction of the current frame.
    Next,
    /// The frame stack changed: reload the current frame.
    Reload,
    /// The base frame finished with this value.
    Done(Value),
}

impl Vm {
    /// The current frame.
    #[inline]
    pub(crate) fn frame(&self) -> &Frame {
        self.frames.last().expect("active frame")
    }

    /// The current frame (mutable).
    #[inline]
    pub(crate) fn frame_mut(&mut self) -> &mut Frame {
        self.frames.last_mut().expect("active frame")
    }

    /// Reads a literal of the current frame.
    #[inline]
    pub(crate) fn lit(&self, i: u32) -> Value {
        self.frame().code().literals[i as usize].clone()
    }

    /// Reads a literal as a string.
    pub(crate) fn lit_str(&self, i: u32) -> ZStr {
        match self.frame().code().literals[i as usize].kind() {
            Kind::Str(s) => s.clone(),
            other => ZStr::from(format!("{other:?}")),
        }
    }

    /// The current numeric value of a CV or literal operand, without
    /// cloning, warnings or reference traversal (`None` sends the op down
    /// the generic path). Always inlined into [`Vm::bin_num_fast`]: as a
    /// call it returns its `Option<Num>` through memory.
    #[inline(always)]
    #[allow(clippy::inline_always)] // as a call, the `Option<Num>` is returned through memory
    fn peek_num(f: &Frame, op: Operand) -> Option<Num> {
        match op {
            // In place, without a borrow guard (`EX_VAR`).
            Operand::Cv(cv) => f.peek_cv(cv, |s| match s.map(Value::kind) {
                Some(Kind::Int(i)) => Some(Num::Int(*i)),
                Some(Kind::Float(x)) => Some(Num::Float(*x)),
                _ => None,
            }),
            Operand::Lit(i) => match f.code().literals.get(i as usize).map(Value::kind) {
                Some(Kind::Int(v)) => Some(Num::Int(*v)),
                Some(Kind::Float(v)) => Some(Num::Float(*v)),
                _ => None,
            },
            // Numbers have no Drop: the slot's value can be left in place
            // (consuming reads leave Null behind, but every later use of a
            // tmp slot is preceded by a write).
            Operand::Tmp(t) | Operand::TmpKeep(t) => {
                match f.slots.tmps().get(t as usize).map(Value::kind) {
                    Some(Kind::Int(i)) => Some(Num::Int(*i)),
                    Some(Kind::Float(x)) => Some(Num::Float(*x)),
                    _ => None,
                }
            }
            Operand::Unused => None,
        }
    }

    /// Sealed numeric form of [`Op::Bin`]: the handlers php-src specializes
    /// for `LONG`/`DOUBLE` operand pairs, computed without materializing
    /// `Value` temporaries. `None` when an operand is not a plain defined
    /// number or the result leaves the int domain (overflow → float
    /// promotion is the generic path's job). Mixed int/float pairs use
    /// php-src's `(double)` widening; `===`/`!==` on mixed types is a type
    /// mismatch.
    ///
    /// Always inlined: a hint is not enough inside `Vm::run`, where the
    /// release build of 4e1c2df8 called it (and [`num_bin`]) out of line
    /// from every hot arm (`Bin`, `BinAssignCv`, `AssignOpCv`): 72 + 29
    /// instructions per `$x = $x + $i`, its `Option<Value>` returned
    /// through memory.
    #[inline(always)]
    #[allow(clippy::inline_always)] // see above: the hot arms of the dispatch loop
    fn bin_num_fast(&self, op: BinKind, a: Operand, b: Operand) -> Option<Value> {
        let f = self.frame();
        let lhs = Self::peek_num(f, a)?;
        let rhs = Self::peek_num(f, b)?;
        num_bin(op, lhs, rhs)
    }

    /// [`Vm::cmp_simple_fast`] for the operators it decides (`==`, `!=`,
    /// `===`, `!==`), and `None` at once for any other. The call is out of
    /// line: in the release build of 4e1c2df8 its own early `None` still
    /// cost the call and a full prologue and epilogue (about 30
    /// instructions) on every `Bin` that missed the numeric form (`.`,
    /// `**`, arithmetic on strings) and every non-numeric `<`/`<=` branch.
    #[inline(always)]
    #[allow(clippy::inline_always)] // the operator test must stay at the call site
    fn equality_fast(&mut self, op: BinKind, a: Operand, b: Operand) -> Option<bool> {
        if matches!(
            op,
            BinKind::Equal | BinKind::NotEqual | BinKind::Identical | BinKind::NotIdentical
        ) {
            self.cmp_simple_fast(op, a, b)
        } else {
            None
        }
    }
}

/// The arithmetic of [`Vm::bin_num_fast`] on two peeked numbers: `None`
/// when the operator has no sealed numeric form, an int result overflows,
/// or the generic path must throw or convert (a zero divisor, a negative
/// shift or one of 64 bits or more, a float operand of `%`, `<<`, `>>`).
/// Always inlined: as a call, both numbers and the `Option<Value>` result
/// go through memory (here and in the specialised handlers' fast paths,
/// `exec/spec.rs`), and the operator is usually known at the call site's arm.
#[inline(always)]
#[allow(clippy::inline_always)] // part of the hot numeric fast path
fn num_bin(op: BinKind, x: Num, y: Num) -> Option<Value> {
    if let (Num::Float(xf), Num::Float(yf)) = (x, y) {
        return Some(match op {
            BinKind::Arith(BinaryOp::Add) => Value::Float(xf + yf),
            BinKind::Arith(BinaryOp::Sub) => Value::Float(xf - yf),
            BinKind::Arith(BinaryOp::Mul) => Value::Float(xf * yf),
            BinKind::Arith(BinaryOp::Div) if yf != 0.0 => Value::Float(xf / yf),
            BinKind::Equal | BinKind::Identical => Value::Bool(xf == yf),
            BinKind::NotEqual | BinKind::NotIdentical => Value::Bool(xf != yf),
            BinKind::Less => Value::Bool(xf < yf),
            BinKind::LessEqual => Value::Bool(xf <= yf),
            _ => {
                std::hint::cold_path();
                return None;
            }
        });
    }
    if let (Num::Int(x), Num::Int(y)) = (x, y) {
        return Some(match op {
            BinKind::Arith(BinaryOp::Add) => Value::Int(x.checked_add(y)?),
            BinKind::Arith(BinaryOp::Sub) => Value::Int(x.checked_sub(y)?),
            BinKind::Arith(BinaryOp::Mul) => Value::Int(x.checked_mul(y)?),
            BinKind::Arith(BinaryOp::BitOr) => Value::Int(x | y),
            BinKind::Arith(BinaryOp::BitAnd) => Value::Int(x & y),
            BinKind::Arith(BinaryOp::BitXor) => Value::Int(x ^ y),
            // `mod_function`: `checked_rem` refuses a zero divisor (the
            // generic path throws "Modulo by zero") and `PHP_INT_MIN % -1`
            // (the generic path answers 0, as for any `x % -1`).
            BinKind::Arith(BinaryOp::Mod) => Value::Int(x.checked_rem(y)?),
            // `div_function`: an exact quotient stays an int, any other is
            // `(double) x / y`; a zero divisor ("Division by zero") and
            // `PHP_INT_MIN / -1` (a float) are the generic path's.
            BinKind::Arith(BinaryOp::Div) => {
                if x.checked_rem(y)? == 0 {
                    Value::Int(x / y)
                } else {
                    Value::Float(Num::Int(x).as_f64() / Num::Int(y).as_f64())
                }
            }
            // `shift_left_function` / `shift_right_function` by 0..=63 bits
            // (bits shifted out are lost, `>>` is arithmetic); a negative
            // shift (ArithmeticError) or a wider one (0 or -1) goes generic.
            BinKind::Arith(BinaryOp::ShiftLeft) => {
                Value::Int(x.checked_shl(u32::try_from(y).ok()?)?)
            }
            BinKind::Arith(BinaryOp::ShiftRight) => {
                Value::Int(x.checked_shr(u32::try_from(y).ok()?)?)
            }
            BinKind::Equal | BinKind::Identical => Value::Bool(x == y),
            BinKind::NotEqual | BinKind::NotIdentical => Value::Bool(x != y),
            BinKind::Less => Value::Bool(x < y),
            BinKind::LessEqual => Value::Bool(x <= y),
            BinKind::Spaceship => Value::Int(match x.cmp(&y) {
                std::cmp::Ordering::Less => -1,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            }),
            _ => {
                std::hint::cold_path();
                return None;
            }
        });
    }
    let mixed = matches!(
        (x, y),
        (Num::Int(_), Num::Float(_)) | (Num::Float(_), Num::Int(_))
    );
    #[allow(clippy::cast_precision_loss)] // php-src's (double) widening
    let (xf, yf) = (x.as_f64(), y.as_f64());
    Some(match op {
        BinKind::Arith(BinaryOp::Add) => Value::Float(xf + yf),
        BinKind::Arith(BinaryOp::Sub) => Value::Float(xf - yf),
        BinKind::Arith(BinaryOp::Mul) => Value::Float(xf * yf),
        // `div_function` with a double operand; a zero divisor (also -0.0)
        // throws on the generic path.
        BinKind::Arith(BinaryOp::Div) if yf != 0.0 => Value::Float(xf / yf),
        BinKind::Equal => Value::Bool(xf == yf),
        BinKind::NotEqual => Value::Bool(xf != yf),
        BinKind::Identical => Value::Bool(!mixed && xf == yf),
        BinKind::NotIdentical => Value::Bool(mixed || xf != yf),
        BinKind::Less => Value::Bool(xf < yf),
        BinKind::LessEqual => Value::Bool(xf <= yf),
        _ => {
            std::hint::cold_path();
            return None;
        }
    })
}

/// `ZEND_CONCAT`'s string fast path: an empty operand that is not a
/// literal yields the other operand itself (`ZVAL_STR_COPY`, so an interned
/// string stays interned); an empty *literal* does not, and the result is a
/// new string even when it equals the other operand
/// (`$row['label'] . ''` separates; `ext/mysqli/tests/mysqli_result_references`).
/// With a TMP left operand, a string nothing else holds is extended in
/// place (`zend_string_extend`), not copied.
fn concat_strings(a: Operand, b: Operand, s: ZStr, t: ZStr) -> ZStr {
    if s.is_empty() && !matches!(a, Operand::Lit(_)) {
        return t;
    }
    if t.is_empty() && !matches!(b, Operand::Lit(_)) {
        return s;
    }
    if matches!(a, Operand::Tmp(_)) && !t.is_empty() {
        return s.concat_owned_str(&t);
    }
    ZStr::concat_str(&s, &t)
}

impl Vm {
    /// Generic [`Op::Bin`] evaluation, out of line so the dispatch loop
    /// stays small (the sealed numeric forms handle the hot cases).
    #[inline(never)]
    #[cold]
    fn bin_slow(&mut self, op: BinKind, a: Operand, b: Operand, dst: u32) -> VmResult<()> {
        let lhs = self.read(a)?;
        let rhs = self.read(b)?;
        let result = match (op, a, lhs.into_owned(), rhs.into_owned()) {
            // `ZEND_CONCAT` of two strings (see [`concat_strings`]).
            (BinKind::Arith(BinaryOp::Concat), _, Owned::Str(s), Owned::Str(t)) => {
                Value::Str(concat_strings(a, b, s, t))
            }
            // The same with an integer right operand (`"k" . $i . ...`
            // chains): its digits are appended straight from a stack
            // buffer, as `concat_function` does after `zval_get_string`.
            (BinKind::Arith(BinaryOp::Concat), Operand::Tmp(_), Owned::Str(s), Owned::Int(i)) => {
                Value::Str(s.concat_owned_long(i))
            }
            (_, _, l, r) => {
                let (lhs, rhs) = (Value::from(l), Value::from(r));
                let result = self.binary(op, &lhs, &rhs)?;
                lhs.release();
                rhs.release();
                result
            }
        };
        self.set_tmp(dst, result);
        Ok(())
    }

    #[inline(never)]
    #[cold]
    fn op_abs_slow(&mut self, src: Operand) -> VmResult<Value> {
        let arg = self.read(src)?;
        if let Some(Func::Builtin(b)) = self.functions.get(b"abs".as_slice()).cloned() {
            let mut call = PendingCall::new(Func::Builtin(b.clone()));
            call.args.push(arg);
            let strict = self.frame().code().strict_types;
            self.call_builtin(&b, call, strict)
        } else {
            match arg.into_owned() {
                Owned::Int(n) => Ok(if n == i64::MIN {
                    #[allow(clippy::cast_precision_loss)]
                    Value::Float(-(n as f64))
                } else {
                    Value::Int(n.abs())
                }),
                Owned::Float(f) => Ok(Value::Float(f.abs())),
                other => {
                    let other = Value::from(other);
                    let r = php_runtime::convert::try_convert_to_number(&other, self)
                        .map_err(|e| self.rt_throw(e))?;
                    Ok(match r.unwrap_or(Value::Int(0)).into_owned() {
                        Owned::Int(n) => {
                            if n == i64::MIN {
                                #[allow(clippy::cast_precision_loss)]
                                Value::Float(-(n as f64))
                            } else {
                                Value::Int(n.abs())
                            }
                        }
                        Owned::Float(f) => Value::Float(f.abs()),
                        other => Value::from(other),
                    })
                }
            }
        }
    }

    /// `ZEND_ROPE_INIT` / `ZEND_ROPE_ADD` / `ZEND_ROPE_END`: each part is
    /// read and converted to a string in order (warnings, `__toString`),
    /// then the result is built in ONE exactly sized allocation
    /// (`zend_string_alloc(len)` + `memcpy` per part), with integer parts
    /// formatted straight into it instead of through temporary strings.
    #[inline(never)]
    pub(crate) fn op_rope(&mut self, parts: &[Operand]) -> VmResult<ZStr> {
        // Most ropes have a handful of parts: keep them on the stack.
        const INLINE: usize = 8;
        let mut inline: [Value; INLINE] = Default::default();
        let mut spill: Vec<Value> = Vec::new();
        let vals: &mut [Value] = if parts.len() <= INLINE {
            &mut inline[..parts.len()]
        } else {
            spill.resize(parts.len(), Value::Null);
            spill.as_mut_slice()
        };
        let mut len = 0usize;
        for (slot, p) in vals.iter_mut().zip(parts) {
            let v = self.read(*p)?;
            let v = if v.ty_in(php_runtime::tymask::STRING | php_runtime::tymask::LONG) {
                v
            } else {
                Value::Str(self.to_zstr(&v)?)
            };
            len = len.saturating_add(match v.kind() {
                Kind::Str(s) => s.len(),
                Kind::Int(i) => php_runtime::string::long_str_len(*i),
                _ => 0,
            });
            *slot = v;
        }
        let mut out = php_runtime::string::ZStrBuilder::with_capacity(len);
        for v in vals.iter() {
            match v.kind() {
                Kind::Str(s) => out.push_bytes(s.as_bytes()),
                Kind::Int(i) => out.push_long(*i),
                _ => {}
            }
        }
        Ok(out.finish())
    }

    /// Reads an operand (dereferenced), warning on undefined variables.
    pub(crate) fn read(&mut self, op: Operand) -> VmResult<Value> {
        match op {
            Operand::Tmp(t) => {
                let v = std::mem::take(&mut self.frame_mut().slots.tmps_mut()[t as usize]);
                Ok(match v.try_into_ref() {
                    Ok(r) => r.get(),
                    Err(v) => v,
                })
            }
            Operand::TmpKeep(t) => Ok(self.frame().slots.tmps()[t as usize].deref()),
            Operand::Lit(i) => Ok(self.lit(i)),
            Operand::Cv(cv) => self.read_cv(cv),
            Operand::Unused => Ok(Value::Null),
        }
    }

    /// Reads an operand without dereferencing temporaries holding
    /// references.
    pub(crate) fn read_raw(&mut self, op: Operand) -> VmResult<Value> {
        match op {
            Operand::Tmp(t) => Ok(std::mem::take(
                &mut self.frame_mut().slots.tmps_mut()[t as usize],
            )),
            Operand::TmpKeep(t) => Ok(self.frame().slots.tmps()[t as usize].clone()),
            other => self.read(other),
        }
    }

    /// Reads a compiled variable (dereferenced), warning when undefined.
    /// The defined case is a borrow-free peek and a clone ([`Frame::peek_cv`]);
    /// the warning is out of line.
    #[inline]
    pub(crate) fn read_cv(&mut self, cv: u32) -> VmResult<Value> {
        match self.read_cv_defined(cv) {
            Some(v) => Ok(v),
            None => self.read_undefined_cv(cv),
        }
    }

    /// The undefined-variable path of [`Vm::read_cv`]: the warning, then null.
    #[cold]
    #[inline(never)]
    fn read_undefined_cv(&mut self, cv: u32) -> VmResult<Value> {
        let name = self.frame().code().cv_names[cv as usize].clone();
        self.warning(&crate::exec::undefined_var_msg(&name))?;
        Ok(Value::Null)
    }

    /// [`Vm::read_cv`] for a defined variable (dereferenced); `None` when
    /// undefined, leaving the warning to the caller.
    ///
    /// Always inlined: as a call (what the inline hint got in `Vm::read`,
    /// release build of 4e1c2df8) the call, the argument set-up and the
    /// `Option<Value>` returned through memory are about a fifth of its ~45
    /// instructions, paid for every compiled variable an instruction reads.
    #[inline(always)]
    #[allow(clippy::inline_always)] // see above: every CV operand read
    pub(crate) fn read_cv_defined(&self, cv: u32) -> Option<Value> {
        self.frame().peek_cv(cv, |s| {
            s.map(|v| match v.kind() {
                Kind::Reference(r) => r.get(),
                _ => v.clone(),
            })
        })
    }

    /// The `OP_DATA` read of [`Op::Assign`] from a compiled variable:
    /// [`Vm::read_cv_defined`], except that a reference to null, false or
    /// an array is left to the place walk, which reads it after fetching
    /// the containers ([`Vm::place_assign_cv_ref`]).
    ///
    /// Always inlined: `Vm::run`'s `Assign` arm called it out of line in
    /// the release build of 4e1c2df8, the `CvOpData` returned through
    /// memory, on every `$obj->p = $v` / `$a[$k] = $v`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // see above
    pub(crate) fn read_cv_op_data(&self, cv: u32) -> CvOpData {
        self.frame()
            .peek_cv(cv, |s| match s.map(|v| (v, v.kind())) {
                Some((_, Kind::Reference(r))) => {
                    let inner = r.borrow();
                    if matches!(
                        inner.kind(),
                        Kind::Undef | Kind::Null | Kind::Bool(false) | Kind::Array(_)
                    ) {
                        CvOpData::Deferred
                    } else {
                        CvOpData::Value(inner.clone())
                    }
                }
                Some((v, _)) => CvOpData::Value(v.clone()),
                None => CvOpData::Undefined,
            })
    }

    /// The object `$cv` holds and its method `lc` (`offsetset`,
    /// `offsetget`, `offsetexists`) when its class is a user class all the
    /// way up implementing `ArrayAccess` and that method is a user one, and
    /// the offset operand `dim` is at hand (a literal, a temporary or a
    /// defined variable): the object dimensions [`Vm::assign_dim_array_access`]
    /// and [`Vm::fetch_dim_array_access`] dispatch themselves. An internal
    /// ancestor (`ArrayObject`, `SplObjectStorage`) has dimension handlers
    /// of its own.
    fn array_access_target(
        &self,
        cv: u32,
        dim: Operand,
        which: AaFn,
    ) -> Option<(Obj, Rc<crate::func::Method>)> {
        let f = self.frame();
        let obj = match f
            .slots
            .cvs()
            .get(cv as usize)
            .and_then(crate::vm::CvSlot::get)
            .map(Value::kind)
        {
            Some(Kind::Object(o)) => o.clone(),
            _ => return None,
        };
        let m = {
            let fns = crate::object::class_of(&obj).user_array_access()?;
            match which {
                AaFn::Get => fns.get.as_ref(),
                AaFn::Set => fns.set.as_ref(),
                AaFn::Exists => fns.exists.as_ref(),
            }?
            .clone()
        };
        let dim_ok = match dim {
            Operand::Cv(d) => f
                .slots
                .cvs()
                .get(d as usize)
                .and_then(crate::vm::CvSlot::get)
                .is_some(),
            Operand::Tmp(_) | Operand::TmpKeep(_) | Operand::Lit(_) => true,
            Operand::Unused => false,
        };
        dim_ok.then_some((obj, m))
    }

    /// `$cv[$dim] = $val` of an object (`zend_assign_to_object_dim` ->
    /// `zend_std_write_dimension`): the class's user `offsetSet()`
    /// ([`Vm::array_access_target`]) called with the offset (dereferenced)
    /// and the value, as `zend_call_known_instance_method_with_2_params`
    /// calls it, without the generic place walk. Only a value at hand
    /// qualifies (a literal, a temporary or a defined variable holding no
    /// reference to null, false or an array: [`Vm::read_cv_op_data`]);
    /// `Ok(false)`, nothing changed, leaves every other case to the walk.
    #[inline(never)]
    pub(crate) fn assign_dim_array_access(
        &mut self,
        cv: u32,
        dim: Operand,
        val: Operand,
    ) -> VmResult<bool> {
        let Some((obj, m)) = self.array_access_target(cv, dim, AaFn::Set) else {
            return Ok(false);
        };
        let v = match val {
            Operand::Cv(c) => match self.read_cv_op_data(c) {
                CvOpData::Value(v) => v,
                CvOpData::Deferred | CvOpData::Undefined => return Ok(false),
            },
            other => {
                let v = self.read(other)?;
                self.copy_on_assign(v)
            }
        };
        // `ZVAL_COPY_DEREF(&tmp_offset, offset)`.
        let key = self.read(dim)?.deref();
        self.call_method_n(&obj, &m, [key, v])?;
        Ok(true)
    }

    /// `$obj->p[$dim] = $val` / `$obj->p[] = $val` of a property holding
    /// an object (`ZEND_ASSIGN_DIM` on the property's `FETCH_OBJ_W`
    /// result: `zend_assign_to_object_dim`): as
    /// [`Vm::assign_dim_array_access`], the object read on the property
    /// cache's hit (declared and initialized, or existing dynamic: no
    /// `__get()`), its class's user `offsetSet()` called with the offset
    /// (`null` when appending) and the value. Only a statement (no result
    /// operand); `Ok(false)`, nothing changed, otherwise.
    #[inline(never)]
    pub(crate) fn assign_prop_dim_array_access(
        &mut self,
        place: crate::opcode::PlaceId,
        dim: Operand,
        val: Operand,
        dst: Option<u32>,
    ) -> VmResult<bool> {
        if dst.is_some() {
            return Ok(false);
        }
        let f = self.frame();
        let Some(Owned::Object(obj)) = spec::props::read_hit(f, place).map(Value::into_owned)
        else {
            return Ok(false);
        };
        let Some(m) = crate::object::class_of(&obj)
            .user_array_access()
            .and_then(|fns| fns.set.clone())
        else {
            return Ok(false);
        };
        let dim_ok = match dim {
            Operand::Cv(d) => f
                .slots
                .cvs()
                .get(d as usize)
                .and_then(crate::vm::CvSlot::get)
                .is_some(),
            Operand::Tmp(_) | Operand::TmpKeep(_) | Operand::Lit(_) | Operand::Unused => true,
        };
        if !dim_ok {
            return Ok(false);
        }
        let v = match val {
            Operand::Cv(c) => match self.read_cv_op_data(c) {
                CvOpData::Value(v) => v,
                CvOpData::Deferred | CvOpData::Undefined => return Ok(false),
            },
            other => {
                let v = self.read(other)?;
                self.copy_on_assign(v)
            }
        };
        let key = match dim {
            Operand::Unused => Value::Null,
            other => self.read(other)?.deref(),
        };
        self.call_method_n(&obj, &m, [key, v])?;
        Ok(true)
    }

    /// `$cv[$dim]` read of an object (`zend_std_read_dimension`): the
    /// class's user `offsetGet()` ([`Vm::array_access_target`]) called with
    /// the offset (dereferenced), and in `Is` mode (`??`) its
    /// `offsetExists()` first, a false answer giving `null` without the
    /// `offsetGet()` call. The result is stored as the fetch stores it.
    /// `Ok(None)`, nothing changed, leaves every other case to the walk.
    #[inline(never)]
    pub(crate) fn fetch_dim_array_access(
        &mut self,
        cv: u32,
        dim: Operand,
        dst: u32,
        to: Option<u32>,
        mode: FetchMode,
    ) -> VmResult<Option<bool>> {
        if !matches!(mode, FetchMode::Read | FetchMode::Is) {
            return Ok(None);
        }
        let Some((obj, get)) = self.array_access_target(cv, dim, AaFn::Get) else {
            return Ok(None);
        };
        let exists = if mode == FetchMode::Is {
            match self.array_access_target(cv, dim, AaFn::Exists) {
                Some((_, m)) => Some(m),
                None => return Ok(None),
            }
        } else {
            None
        };
        let key = self.read(dim)?.deref();
        if let Some(m) = exists {
            let r = self.call_method_n(&obj, &m, [key.clone()])?;
            if !self.to_bool(&r)? {
                return Ok(Some(self.store_fetched(dst, to, Value::Null)));
            }
        }
        let v = self.call_method_n(&obj, &get, [key])?.deref();
        Ok(Some(self.store_fetched(dst, to, v)))
    }

    /// The undefined compiled variable `val` of `place op= val` when the
    /// walk reads it: `place` ends in a dimension
    /// ([`Vm::place_assign_op_undef_cv`]).
    pub(crate) fn assign_op_undef_dim_cv(&self, place: PlaceId, val: Operand) -> Option<u32> {
        let Operand::Cv(cv) = val else {
            return None;
        };
        (self.frame().peek_cv(cv, |s: Option<&Value>| s.is_none())
            && self.assign_op_reads_value_late(place))
        .then_some(cv)
    }

    /// Reads a compiled variable without warning (`None` if undefined).
    #[inline]
    pub(crate) fn cv_get(&self, cv: u32) -> Option<Value> {
        self.frame()
            .peek_cv(cv, |slot: Option<&Value>| slot.cloned())
    }

    /// Assigns to a compiled variable (through references). A typed
    /// reference is handed back with the value, unassigned: the caller
    /// assigns through it with [`Vm::assign_ref`].
    ///
    /// The common case, a slot that is undefined or holds no reference,
    /// array or object (nothing to assign through, no possible GC root to
    /// buffer), is a plain store; the old value is released inline after
    /// it.
    #[must_use]
    #[inline]
    pub(crate) fn cv_assign(&mut self, cv: u32, v: Value) -> Option<(PhpRef, Value)> {
        let f = self.frame_mut();
        let idx = cv as usize;
        let attached = f.symtab_attached();
        let slot = f.slots.cvs_mut().get_mut(idx)?;
        if matches!(
            slot.get().map(Value::kind),
            Some(Kind::Reference(_) | Kind::Array(_) | Kind::Object(_))
        ) {
            return self.cv_assign_slow(cv, v);
        }
        if attached {
            std::hint::cold_path();
            let old = slot.set(Some(v.clone()));
            f.sync_cv_to_symtab(cv, &v);
            discard_unrooted(old);
            v.release();
        } else {
            // No symbol table to copy into: `v` moves into the slot, then
            // the old value is released (`zend_assign_to_variable`).
            discard_unrooted(slot.set(Some(v)));
        }
        None
    }

    /// [`Vm::cv_assign`] when the slot holds a reference (assigned
    /// through), an array or an object (a possible GC root once released).
    #[must_use]
    #[inline(never)]
    #[cold]
    fn cv_assign_slow(&mut self, cv: u32, v: Value) -> Option<(PhpRef, Value)> {
        let f = self.frame_mut();
        let idx = cv as usize;
        let is_ref = matches!(
            f.slots.cvs().get(idx)?.get().map(Value::kind),
            Some(Kind::Reference(_))
        );
        if !is_ref && f.symtab_attached() {
            f.unsync_cv_from_symtab(cv);
        }
        let old = match f.slots.cvs().get(idx)?.get().map(Value::kind) {
            Some(Kind::Reference(r)) if crate::typed_refs::has_type_sources(r) => {
                return Some((r.clone(), v));
            }
            Some(Kind::Reference(r)) => Some(r.replace(v.clone())),
            _ => f.slots.cvs_mut()[idx].set(Some(v.clone())),
        };
        if !is_ref {
            f.sync_cv_to_symtab(cv, &v);
        }
        if let Some(old) = &old {
            crate::gc::possible_root(old);
        }
        Value::release_opt(old);
        v.release();
        None
    }

    /// `$cv += $array` (`ZEND_ASSIGN_OP` with `ZEND_ADD` of two arrays:
    /// `add_function_array`) without the place walk: the variable's array
    /// is taken out, separated only if shared, given the operand's keys it
    /// lacks (`zend_hash_merge` without overwriting, as `array_union`
    /// does) and put back; `$a += $a` leaves it as it is. The variable is a
    /// plain array (no reference) of a frame without an attached symbol
    /// table, the operand a literal, a variable or a temporary (consumed)
    /// holding an array. The result, when used, is a copy in `dst`.
    /// `false`, nothing changed, otherwise (the generic op).
    pub(crate) fn array_union_cv(&mut self, cv: u32, val: Operand, dst: Option<u32>) -> bool {
        let Some(f) = self.frames.last_mut() else {
            std::hint::cold_path();
            return false;
        };
        if f.symtab_attached() {
            std::hint::cold_path();
            return false;
        }
        let other = match val {
            Operand::Lit(l) => f.code().literals.get(l as usize),
            Operand::Cv(c) if c != cv => f
                .slots
                .cvs()
                .get(c as usize)
                .and_then(crate::vm::CvSlot::get),
            Operand::Tmp(t) => f.slots.tmps().get(t as usize),
            _ => None,
        };
        let Some(other) = other.and_then(Value::as_array) else {
            std::hint::cold_path();
            return false;
        };
        let other = other.clone();
        let Some(slot) = f.slots.cvs_mut().get_mut(cv as usize) else {
            std::hint::cold_path();
            return false;
        };
        let Some(KindMut::Array(mut mine)) = slot.as_mut().as_opt_mut().map(Value::kind_mut) else {
            std::hint::cold_path();
            return false;
        };
        if !php_runtime::ZArray::ptr_eq(&mine, &other) {
            mine.make_mut().merge(&other, false);
        }
        let result = dst.map(|_| Value::Array((*mine).clone()));
        drop(mine);
        drop(other);
        if let Operand::Tmp(t) = val {
            if let Some(slot) = f.slots.tmps_mut().get_mut(t as usize) {
                std::mem::take(slot).release();
            }
        }
        if let (Some(d), Some(r)) = (dst, result) {
            self.set_tmp(d, r);
        }
        true
    }

    /// `isset(A::$p[k])` (`isset` true) or the read of `A::$p[k]` without
    /// the place walk: the static property's cell from the member cache
    /// (`Vm::static_prop_cached`: the class resolved and the access checked
    /// as when it was filled), holding an array; `k` a literal, a defined
    /// variable or a temporary (consumed) that is a string or an int (looked up as an offset: a
    /// numeric string finds its int key). The read gives the element,
    /// dereferenced, when it exists. `None`, nothing changed, for anything
    /// else (another place, a miss of the cache, a reference or non-array
    /// property, another key type, a missing element to read: the generic
    /// op, with its diagnostics).
    pub(crate) fn static_dim_fast(&mut self, place: PlaceId, isset: bool) -> Option<Value> {
        use crate::opcode::{PlaceBase, Seg};
        let f = self.frames.last()?;
        let p = f.code().places.get(place as usize)?;
        let (
            PlaceBase::StaticProp {
                class,
                name: Operand::Lit(l),
            },
            [Seg::Dim(dim)],
        ) = (&p.base, p.segs.as_slice())
        else {
            std::hint::cold_path();
            return None;
        };
        if f.symtab_attached() {
            std::hint::cold_path();
            return None;
        }
        let dim = *dim;
        let key = match dim {
            Operand::Lit(i) => f.code().literals.get(i as usize)?,
            Operand::Cv(cv) => f.slots.cvs().get(cv as usize)?.get()?,
            Operand::Tmp(t) => f.slots.tmps().get(t as usize)?,
            _ => {
                std::hint::cold_path();
                return None;
            }
        };
        let (cell, _) = self.static_prop_cached(class, *l)?;
        let held = cell.try_borrow().ok()?;
        let Some(arr) = held.as_array() else {
            std::hint::cold_path();
            return None;
        };
        let found = match key.kind() {
            Kind::Str(s) => arr.get_sym(s),
            Kind::Int(i) => arr.get_int(*i),
            _ => {
                std::hint::cold_path();
                return None;
            }
        };
        let v = match found.map(|v| (v, v.kind())) {
            Some((_, Kind::Reference(r))) => {
                let inner = r.try_borrow()?;
                if isset {
                    Value::Bool(!inner.is_null())
                } else {
                    crate::call::clone_value(&inner)
                }
            }
            Some((v, _)) if isset => Value::Bool(!v.is_null()),
            Some((v, _)) => crate::call::clone_value(v),
            None if isset => Value::Bool(false),
            None => {
                std::hint::cold_path();
                return None;
            }
        };
        drop(held);
        // A temporary offset is consumed, as the generic walk's read of it.
        if let Operand::Tmp(t) = dim {
            if let Some(slot) = self
                .frames
                .last_mut()
                .and_then(|f| f.slots.tmps_mut().get_mut(t as usize))
            {
                std::mem::take(slot).release();
            }
        }
        Some(v)
    }

    /// Fast path for reading places directly: direct auto-globals (`$_GET`)
    /// without breaking to the generic place fetcher.
    #[inline(always)]
    fn fetch_place_fast(&mut self, place: PlaceId) -> Option<Value> {
        enum FastKind {
            Get,
            AutoGlobal(usize),
            None,
        }
        let kind = {
            let f = self.frames.last()?;
            let p = f.code().places.get(place as usize)?;
            // `A::$p[k]` (`ZEND_FETCH_STATIC_PROP_R` + `ZEND_FETCH_DIM_R`).
            if !p.segs.is_empty() && matches!(p.base, crate::opcode::PlaceBase::StaticProp { .. }) {
                return self.static_dim_fast(place, false);
            }
            if p.segs.is_empty() {
                match &p.base {
                    crate::opcode::PlaceBase::Global(crate::opcode::Operand::Lit(lit)) => {
                        let val = f.code().literals.get(*lit as usize)?;
                        if let Some(s) = val.as_str() {
                            let b = s.as_bytes();
                            if b == b"_GET" {
                                FastKind::Get
                            } else if b.first() == Some(&b'_') {
                                match crate::auto_globals::index(b) {
                                    Some(idx) => FastKind::AutoGlobal(idx),
                                    None => FastKind::None,
                                }
                            } else {
                                FastKind::None
                            }
                        } else {
                            FastKind::None
                        }
                    }
                    _ => FastKind::None,
                }
            } else {
                FastKind::None
            }
        };
        let (idx, val) = match kind {
            FastKind::Get => (0, self.get_auto_global_get()),
            FastKind::AutoGlobal(idx) => (idx, self.get_auto_global(idx)),
            FastKind::None => return None,
        };
        if val.is_null() {
            if let Some(slot) = self.ext.auto_globals.cached_slots[idx] {
                if self
                    .globals
                    .borrow()
                    .slots
                    .get(slot as usize)
                    .is_none_or(php_runtime::Value::is_undef)
                {
                    return None;
                }
            } else {
                return None;
            }
        }
        Some(val)
    }

    /// `ZEND_ASSIGN` with a CV result operand (`$cv = val`, the
    /// [`Op::AssignCv`] instruction, `zend_assign_to_variable`) in place
    /// on the current frame (`hot::assign_cv_in`): php-src's
    /// `ZEND_ASSIGN_SPEC_CV_{CONST,TMP,CV}` fast case: the source is a
    /// literal, a temporary or a defined compiled variable whose value
    /// needs no dereferencing work with side effects, and the target slot
    /// is undefined or holds a value whose release needs no GC root (no
    /// reference to assign through, no array or object). One store into
    /// the slot, no intermediate `VmResult`, no drop call for a scalar old
    /// value. Returns `false`, having changed nothing, when the generic
    /// path must run.
    #[inline(always)]
    #[allow(clippy::inline_always)] // the point is to avoid the call and the Value moves through memory
    fn assign_cv_fast(&mut self, cv: u32, val: Operand, dst: Option<u32>) -> bool {
        self.frames
            .last_mut()
            .is_some_and(|f| hot::assign_cv_in(f, cv, val, dst))
    }

    /// The generic `AssignCv` (reads that warn, references on either side,
    /// old values that are possible GC roots), after
    /// [`Vm::assign_cv_fast`] did not apply.
    #[inline(never)]
    #[cold]
    fn assign_cv_generic(&mut self, cv: u32, val: Operand, dst: Option<u32>) -> VmResult<()> {
        let v = self.read(val)?;
        let v = self.copy_on_assign(v);
        if let Some(d) = dst {
            self.set_tmp(d, v.clone());
        }
        if let Some((r, v)) = self.cv_assign(cv, v) {
            let v = self.assign_ref(&r, v)?;
            if let Some(d) = dst {
                self.set_tmp(d, v);
            }
        }
        Ok(())
    }

    /// Binds a compiled variable to a reference.
    ///
    /// Also the store of `RECV`: the slot is then undefined, and nothing
    /// is released.
    ///
    /// `v` moves into the slot (`ZEND_BIND_GLOBAL` / `ZEND_BIND_STATIC`
    /// store the reference they took, `ZVAL_REF`): an attached symbol
    /// table gets its copy first. A copy stored and `v` dropped after it
    /// cost every bind a handle up and down, and the drop of a reference
    /// handle is a possible-root check (`ref_roots::released`). The
    /// variable's old value is still released last, after both stores.
    #[inline]
    pub(crate) fn cv_bind(&mut self, cv: u32, v: Value) {
        let f = self.frame_mut();
        let idx = cv as usize;
        if idx < f.slots.cvs().len() {
            f.sync_cv_to_symtab(cv, &v);
            if let Some(slot) = f.slots.cvs_mut().get_mut(idx) {
                let old = slot.set(Some(v));
                release_slot_value(old);
            }
        }
    }

    /// Stores a temporary.
    ///
    /// Always inlined: `Vm::run` called it out of line from 17 arms in the
    /// release build of 4e1c2df8 (the inline hint was not taken there),
    /// ~25 instructions for a 16-byte store and a tag test.
    #[inline(always)]
    #[allow(clippy::inline_always)] // see above: the result store of most instructions
    pub(crate) fn set_tmp(&mut self, t: u32, v: Value) {
        let slot = &mut self.frame_mut().slots.tmps_mut()[t as usize];
        if let (Some(dst_f), Some(rf)) = (slot.as_float_mut(), v.as_float()) {
            *dst_f = rf;
            return;
        }
        // The new value in place, then the old one released inline
        // (`i_zval_ptr_dtor`): the slot almost always holds a scalar (or
        // the `Null` a consuming read left behind), one tag test.
        std::mem::replace(slot, v).release();
    }

    /// The boolean held by temporary `op`, consumed, if it holds one: the
    /// `IS_TRUE`/`IS_FALSE` fast path of php-src's `ZEND_JMPZ`/`ZEND_JMPNZ`
    /// handlers (comparison results), without the out-of-line read,
    /// conversion and drop of the generic path. A compiled variable holding
    /// a plain value is tested in place (`if ($found)`), without the clone;
    /// anything else (undefined: warning, references, objects, resources)
    /// takes the generic path.
    ///
    /// Always inlined: the hot `JmpZ`/`JmpNz` arms of `Vm::run` called it
    /// out of line in the release build of 4e1c2df8.
    #[inline(always)]
    #[allow(clippy::inline_always)] // see above: the jump fast path
    fn take_tmp_bool(&mut self, op: Operand) -> Option<bool> {
        let t = match op {
            Operand::Tmp(t) => t,
            // In place (`ZEND_JMPZ_SPEC_CV`'s type switch): null, bool,
            // int, non-NaN float, string, array; undefined (warning),
            // references, objects and resources go generic.
            Operand::Cv(cv) => return self.peek_cv_bool(cv),
            _ => {
                std::hint::cold_path();
                return None;
            }
        };
        let slot = self.frame_mut().slots.tmps_mut().get_mut(t as usize)?;
        let t = slot.ty();
        if t == php_runtime::ty::TRUE || t == php_runtime::ty::FALSE {
            // A bool has nothing to drop: overwrite it without the
            // out-of-line `drop_in_place` a plain assignment calls.
            std::mem::forget(std::mem::take(slot));
            Some(t == php_runtime::ty::TRUE)
        } else {
            None
        }
    }

    /// The truth value of a jump operand: a boolean temporary (consumed),
    /// a compiled variable holding a plain value, or the generic read and
    /// conversion (`ZEND_JMPZ`/`ZEND_JMPNZ` with their inline type switch).
    #[inline]
    fn jump_cond(&mut self, op: Operand) -> VmResult<bool> {
        if let Some(b) = self.take_tmp_bool(op) {
            return Ok(b);
        }
        let v = self.read(op)?;
        self.to_bool(&v)
    }

    /// Stores an optional result. Always inlined, like [`Vm::set_tmp`]
    /// (five arms of `Vm::run` called it out of line in the release build
    /// of 4e1c2df8).
    #[inline(always)]
    #[allow(clippy::inline_always)] // see `set_tmp`
    pub(crate) fn set_dst(&mut self, dst: Option<u32>, v: Value) {
        if let Some(t) = dst {
            self.set_tmp(t, v);
        } else {
            // An unused result (`$i++;`): released inline, as `set_tmp`
            // releases the old value.
            v.release();
        }
    }

    /// Converts a runtime error into a throw (creating the exception).
    pub(crate) fn rt_throw(&mut self, e: php_runtime::RuntimeError) -> Throw {
        use php_runtime::RuntimeError as E;
        if let Some(t) = self.pending_throw.take() {
            return t;
        }
        match e {
            E::Thrown(v) => match v.try_into_obj() {
                Ok(o) => Throw::Exception(o),
                Err(_) => Throw::Fatal,
            },
            E::Fatal(m) => {
                let _ = self.fatal(&m);
                Throw::Fatal
            }
            E::Error(m) => self.make_throw("Error", &m),
            E::TypeError(m) => self.make_throw("TypeError", &m),
            E::ValueError(m) => self.make_throw("ValueError", &m),
            E::ArithmeticError(m) => self.make_throw("ArithmeticError", &m),
            E::DivisionByZeroError(m) => self.make_throw("DivisionByZeroError", &m),
            E::ArgumentCountError(m) => self.make_throw("ArgumentCountError", &m),
            E::Custom { class, message } => {
                let c = class.to_string_lossy();
                self.make_throw(&c, &message)
            }
        }
    }

    /// Runs the frames from `base` until the base frame returns.
    pub fn execute(&mut self, base: usize) -> VmResult<Value> {
        // The old interpreter is off for user code (ALIGNING_DATA, one
        // interpreter): what did not compile to C's ops is a fatal error
        // naming it, so nothing runs on the old ops unnoticed. A constant
        // expression's frame still runs here. `BUZZS_OLD_OPS=1` turns the
        // old interpreter back on.
        if !crate::zend_execute::old_ops_allowed()
            && self.frames.get(base).is_some_and(|f| {
                !matches!(
                    f.kind(),
                    crate::vm::FrameKind::ConstExpr | crate::vm::FrameKind::Builtin
                )
            })
        {
            std::hint::cold_path();
            let msg = self.old_ops_refusal(base);
            self.observer_unwind(base, None);
            self.frames.truncate(base);
            return Err(self.fatal(&msg));
        }
        // `zend_call_stack_overflowed()`: nested executions (callbacks,
        // destructors, __clone, ...) use the native stack.
        if self.native_stack_exhausted() || self.past_stack_overflow_mark() {
            std::hint::cold_path();
            if !self.past_stack_overflow_mark() {
                self.stack_overflow_mark = Some((self.depth, self.native_stack_base));
            }
            self.observer_unwind(base, None);
            self.frames.truncate(base);
            return Err(crate::builtins::dump::stack_size_error(self));
        }
        // `zend_call_function`: a pending OOM is raised before user code
        // called from a builtin runs.
        if php_memlimit::is_pending() {
            self.observer_unwind(base, None);
            self.frames.truncate(base);
            self.raise_pending_oom()?;
            return Err(Throw::Fatal);
        }
        if self.depth >= MAX_NESTED_EXECUTIONS {
            self.observer_unwind(base, None);
            // A backstop for native stacks whose size we were not told.
            self.frames.truncate(base);
            return Err(crate::builtins::dump::stack_size_error(self));
        }
        self.depth += 1;
        let guard = crate::interrupt::ExecutionGuard::enter();
        let r = self.execute_inner(base);
        drop(guard);
        self.depth -= 1;
        r
    }

    /// The fatal error's text for user code that needs the old interpreter
    /// while it is off: what it is (a function, a file, `eval()`'d code),
    /// its file, and where the compiler to C's ops last refused.
    #[cold]
    #[inline(never)]
    fn old_ops_refusal(&self, base: usize) -> String {
        let f = &self.frames[base];
        let what = match f.kind() {
            crate::vm::FrameKind::Function => match f.func_ref() {
                Some(func) => format!("function {}()", func.name().to_string_lossy()),
                None => "a function".to_string(),
            },
            crate::vm::FrameKind::Eval => "eval()'d code".to_string(),
            crate::vm::FrameKind::Include => "an included file".to_string(),
            _ => "the script".to_string(),
        };
        let site = crate::zend_compile::unsupported_site();
        let at = if site == 0 {
            String::new()
        } else {
            format!(
                " (last refusal: line {}, compiler site {}{}{})",
                crate::zend_compile::unsupported_line(),
                site,
                if crate::zend_compile::unsupported_what().is_empty() {
                    ""
                } else {
                    ", "
                },
                crate::zend_compile::unsupported_what()
            )
        };
        format!(
            "{what} in {} does not run on C's ops yet and the old interpreter is off{at}; BUZZS_OLD_OPS=1 turns it on",
            f.code().filename.to_string_lossy()
        )
    }

    fn execute_inner(&mut self, base: usize) -> VmResult<Value> {
        // The first run of the base frame may go straight to the tape; a
        // run after an exception was caught resumes in `Vm::run`.
        let mut first = true;
        loop {
            let direct = if std::mem::take(&mut first) {
                self.run_base_on_tape(base)
            } else {
                None
            };
            let r = match direct {
                Some(r) => r,
                None => self.run(base),
            };
            match r {
                Ok(v) => return Ok(v),
                Err(Throw::Exception(e)) => {
                    self.handle_exception(e, base)?;
                }
                Err(t) => {
                    self.observer_unwind(base, Some(&t));
                    // Before dropping the frames being unwound, persist any
                    // global CVs (e.g. `$fiber` in the main frame) into the
                    // shared globals store so values it uniquely owns survive
                    // the frame's destruction and remain visible to `register_shutdown_function`
                    // handlers and object destructors (matching zend's
                    // `zend_attach_symbol_table` semantics on the main frame).
                    self.attach_globals_symbol_table();
                    self.frames.truncate(base);
                    return Err(t);
                }
            }
        }
    }

    /// The start of a nested execution (`zend_call_function` calling
    /// `execute_ex` for a callback, a magic method, ...) whose base frame
    /// starts at an op the tape enters: the tape runs the body here, and
    /// the base frame's `ZEND_RETURN`, which the tape leaves to `Vm::run`
    /// (`Vm::return_simple` declines the frame an execution started with),
    /// returns directly through [`Vm::return_at_base`]. The whole call then
    /// never enters `Vm::run`, whose entry and exit (a large stack frame,
    /// `LOAD_OPLINE`, the hot-op pre-check, the dispatch of `Return` in its
    /// big match) were about 300 instructions of a 2,000-instruction
    /// callback.
    ///
    /// `None` when `Vm::run` is to go on: the current frame's `ip` is then
    /// stored where `Vm::run` would have gone on itself (it reloads it):
    /// after a call or return the tape made (`hot::LEFT`, `hot::SWITCHED`:
    /// the new current frame's `ip`), after the safe point the tape asked
    /// for (run here, as `Vm::run` runs it), or at the op the tape stopped
    /// at (an op it does not run, or whose fast path declined having
    /// changed nothing: `Vm::run` offers it to the tape once more, which
    /// declines it again, and then runs it as its generic op).
    #[inline(never)]
    fn run_base_on_tape(&mut self, base: usize) -> Option<VmResult<Value>> {
        if self.frames.len() != base + 1 {
            std::hint::cold_path();
            return None;
        }
        let top = self.frames.last()?;
        let ip = top.ip();
        // SAFETY: as in `Vm::run`'s `LOAD_OPLINE`: the op array is owned by
        // `Rc`s, one held by the base frame, which stays on the stack until
        // the base frame returns (below, after the last use of `code`) or
        // the execution throws (`Vm::run_tape` does not pop it: it never
        // returns from the frame `base`).
        let code: &crate::opcode::Code = unsafe { &*Rc::as_ptr(top.code()) };
        if !tape::worth_entering(code, ip) {
            std::hint::cold_path();
            return None;
        }
        // The base frame's plain return may end the execution on the
        // tape (`Vm::return_plain`), without `Vm::return_at_base`.
        let outer = std::mem::replace(&mut self.tape_base, base + 1);
        let (next, last) = tape::run_tape(self, base, ip);
        self.tape_base = outer;
        if last == hot::BASE_RETURNED {
            let v = std::mem::take(&mut self.tape_base_value);
            if Self::safe_point_due() {
                if let Err(t) = self.safe_point_after_leave() {
                    return Some(Err(t));
                }
            }
            return Some(Ok(v));
        }
        if last == hot::LEFT {
            // As `Vm::run` after a call or return on the tape whose safe
            // point is due: the frame's `ip` is stored in it.
            if let Err(t) = self.safe_point_after_leave() {
                return Some(Err(t));
            }
            return None;
        }
        if last == hot::THREW {
            return Some(Err(self.tape_throw.take().unwrap_or(Throw::Fatal)));
        }
        let switched = next & hot::SWITCHED != 0;
        let next = next & !hot::SWITCHED;
        // SAFETY: the current frame's op array, held by that frame, which
        // stays current until `Vm::run` takes over (the safe point below
        // runs nested executions above it only).
        let code: &crate::opcode::Code = if switched {
            unsafe { &*Rc::as_ptr(self.frame().code()) }
        } else {
            code
        };
        if last != hot::NO_SAFE_POINT {
            // The safe point after the op at `last`, as `Vm::run` runs it.
            let op = code.ops.get(last)?;
            return match self.safe_point(next, op) {
                Ok(ip) => {
                    self.frame_mut().set_ip(ip);
                    None
                }
                Err(t) => Some(Err(t)),
            };
        }
        // The base frame's own `return`, also after the tape made calls
        // from it and came back (`switched`: `code` is the current frame's,
        // reloaded above; a method native code calls whose body calls
        // another, `offsetSet()` calling `$this->set()`).
        if self.frames.len() == base + 1 {
            if let Some(Op::Return { val }) = code.ops.get(next) {
                // `Vm::run`'s `Return` arm after the tape declined it.
                if let Some(flow) = self.return_at_base(*val, base, next + 1) {
                    let Flow::Done(v) = flow else {
                        // `return_at_base` only ends the execution.
                        return Some(Err(Throw::Fatal));
                    };
                    if Self::safe_point_due() {
                        if let Err(t) = self.safe_point_after_leave() {
                            return Some(Err(t));
                        }
                    }
                    return Some(Ok(v));
                }
            }
        }
        self.frame_mut().set_ip(next);
        None
    }

    /// Finds a handler for `exc` in the frames above `base`. Returns
    /// `Ok(())` when execution can continue, or the throw that escapes.
    /// Out of line and cold: only a thrown exception comes here.
    #[cold]
    #[inline(never)]
    pub(crate) fn handle_exception(
        &mut self,
        mut exc: php_runtime::Obj,
        base: usize,
    ) -> VmResult<()> {
        loop {
            if self.frames.len() <= base {
                // Thrown after the frames of this execution were left
                // (e.g. by a destructor run on the way out).
                return Err(Throw::Exception(exc));
            }
            let fidx = self.frames.len() - 1;
            let f = self.frames.last_mut().expect("frame");
            if !f.silence_saved().is_empty() {
                // `cleanup_live_vars` for ZEND_LIVE_SILENCE ranges
                // (Zend/zend_execute.c): each pending `@` restores its
                // saved mask only while the current one is still silenced.
                let saved = std::mem::take(&mut f.cold_mut().silence_saved);
                for old in saved.into_iter().rev() {
                    self.error_reporting = silence_restore(self.error_reporting, old);
                }
            }
            if !self.frame().code().live_tmps.is_empty() {
                exc = match self.release_live_tmps(exc) {
                    Ok(e) => e,
                    Err(t) => return Err(self.abandon_unwinding(t, base)),
                };
            }
            let f = self.frames.last_mut().expect("frame");
            let throw_ip = u32::try_from(f.ip().saturating_sub(1)).unwrap_or(u32::MAX);
            let code = f.code().clone();
            for entry in &code.try_table {
                let in_try = throw_ip >= entry.try_start && throw_ip < entry.try_end;
                if in_try {
                    if let Some(cs) = entry.catch_start {
                        exc = match self.free_left_iterators(&code, throw_ip, cs, exc) {
                            Ok(e) => e,
                            Err(t) => return Err(self.abandon_unwinding(t, base)),
                        };
                        let f = self.frame_mut();
                        f.set_ip(cs as usize);
                        ctor_failed_unfinished(f.calls());
                        f.calls_mut().clear();
                        // `cleanup_live_vars`: the try body's temporaries
                        // (e.g. the left operand of `new A + new B()`) are
                        // released, and destructed, before the catch runs.
                        let (ts, te) = entry.try_tmps;
                        let dead: Vec<Value> = f
                            .slots
                            .tmps_mut()
                            .get_mut(ts as usize..te as usize)
                            .map(|t| t.iter_mut().map(std::mem::take).collect())
                            .unwrap_or_default();
                        drop(dead);
                        let exc = match self.destruct_while_unwinding(exc) {
                            Ok(e) => e,
                            Err(t) => return Err(self.abandon_unwinding(t, base)),
                        };
                        self.frame_mut().cold_mut().pending_exc = Some(exc);
                        return Ok(());
                    }
                }
                if let Some((fin, fs, fe)) = entry.finally {
                    if throw_ip >= entry.try_start && throw_ip < entry.catch_end {
                        exc = match self.free_left_iterators(&code, throw_ip, fs, exc) {
                            Ok(e) => e,
                            Err(t) => return Err(self.abandon_unwinding(t, base)),
                        };
                        let f = self.frame_mut();
                        f.fins_mut()[fin as usize] = FinState::Exception(exc);
                        f.set_ip(fs as usize);
                        ctor_failed_unfinished(f.calls());
                        f.calls_mut().clear();
                        return Ok(());
                    }
                    if throw_ip >= fs && throw_ip < fe {
                        let f = self.frame_mut();
                        let prev = std::mem::take(&mut f.fins_mut()[fin as usize]);
                        if let FinState::Exception(p) = prev {
                            if crate::fiber::is_graceful_exit(&exc)
                                && crate::generator::is_close_marker(&exc)
                            {
                                // A force-closed generator rethrows it.
                                exc = p;
                            } else {
                                crate::exceptions::chain_previous(&exc, &p);
                            }
                        }
                    }
                }
            }
            // Unwind this frame (observers see its end first). Then
            // `cleanup_unfinished_calls` + `cleanup_live_vars`: its
            // unfinished calls and live temporaries (foreach iterators,
            // intermediate results) are released while it is still the
            // current frame.
            if php_runtime::hint::unexpected(self.observer.enabled) {
                self.observer_end_frame(fidx, None, Some(&Throw::Exception(exc.clone())));
            }
            self.release_frame_temporaries();
            exc = match self.destruct_while_unwinding(exc) {
                Ok(e) => e,
                Err(t) => return Err(self.abandon_unwinding(t, base)),
            };
            if fidx <= base && self.frames[fidx].kind() == crate::vm::FrameKind::Main {
                std::hint::cold_path();
                return Err(Throw::Exception(exc));
            }
            let popped = self.frames.pop();
            if let Some(p) = &popped {
                // `i_free_compiled_variables`: released values may be
                // cycle roots (and may fill the root buffer).
                crate::gc::frame_released(p, self.frames.last().and_then(|c| c.this()));
                if let Some(g) = p.generator() {
                    crate::generator::mark_finished(g);
                }
                // `zend_object_store_ctor_failed`: an object whose
                // constructor threw is never destructed.
                if p.is_ctor() {
                    if let Some(t) = p.this_ref() {
                        let d = object::data(t);
                        d.flags.set(d.flags.get() | object::oflags::DESTRUCTED);
                    }
                }
            }
            // `zend_leave_helper`: the compiled variables (and `$this`) are
            // released with the caller current.
            drop(popped);
            exc = match self.destruct_while_unwinding(exc) {
                Ok(e) => e,
                Err(t) => return Err(self.abandon_unwinding(t, base)),
            };
            if fidx <= base {
                std::hint::cold_path();
                return Err(Throw::Exception(exc));
            }
        }
    }

    /// `cleanup_live_vars` (`Zend/zend_execute.c)`: releases the temporaries
    /// live at the throwing op, in order, before a handler of this frame
    /// runs; their destructors see `exc` in flight.
    #[cold]
    fn release_live_tmps(&mut self, exc: php_runtime::Obj) -> Result<php_runtime::Obj, Throw> {
        let f = self.frame_mut();
        #[allow(clippy::cast_possible_truncation)]
        let throw_ip = f.ip().saturating_sub(1) as u32;
        let code = f.code().clone();
        let mut dead = Vec::new();
        for l in &code.live_tmps {
            if (l.start..l.end).contains(&throw_ip) {
                if let Some(v) = f.slots.tmps_mut().get_mut(l.tmp as usize) {
                    dead.push(std::mem::take(v));
                }
            }
        }
        if dead.is_empty() {
            return Ok(exc);
        }
        drop(dead);
        self.destruct_while_unwinding(exc)
    }

    /// `cleanup_live_vars(op_num, catch_op_num)` for foreach iterators: an
    /// exception handled in the frame it was thrown in first releases the
    /// iterators of the loops it leaves (outermost first, the order of
    /// the live-range table). Their destructors, and those of the operands
    /// the throwing op freed, run with `exc` in flight before the handler
    /// (`zend_objects_destroy_object`), so their exceptions chain to it.
    #[cold]
    fn free_left_iterators(
        &mut self,
        code: &crate::opcode::OpArray,
        throw_ip: u32,
        target: u32,
        exc: php_runtime::Obj,
    ) -> Result<php_runtime::Obj, Throw> {
        if self.frame().iters().iter().any(Option::is_some) {
            for (at, op) in code.ops.iter().enumerate() {
                if let Op::FeReset { iter, end, .. } = op {
                    // Live from after FE_RESET up to (excluding) the FE_FREE.
                    let start = u32::try_from(at).unwrap_or(u32::MAX);
                    let live = |ip: u32| start < ip && ip < *end;
                    if live(throw_ip) && !live(target) {
                        self.op_fe_free(*iter);
                    }
                }
            }
        }
        self.destruct_while_unwinding(exc)
    }

    /// Releases the temporaries, foreach iterators and unfinished calls of
    /// the current frame (which an exception is about to leave).
    fn release_frame_temporaries(&mut self) {
        // `cleanup_unfinished_calls` first, innermost call first, each
        // releasing its arguments before `$this`; then `cleanup_live_vars`.
        // (The order decides which object handles are reused first.)
        let mut calls = std::mem::take(self.frame_mut().calls_mut());
        // An abandoned `new` is not destructed (`zend_object_store_ctor_failed`).
        ctor_failed_unfinished(&calls);
        while let Some(mut call) = calls.pop() {
            call.args.clear();
            if let Some(e) = &mut call.extra {
                e.named.clear();
            }
            drop(call);
        }
        let n = u32::try_from(self.frame().iters().len()).unwrap_or(u32::MAX);
        for i in 0..n {
            self.op_fe_free(i);
        }
        let f = self.frame_mut();
        let tmps: Vec<Value> = f.slots.tmps_mut().iter_mut().map(std::mem::take).collect();
        drop(tmps);
    }

    /// Runs the destructors of objects released while `exc` unwinds the
    /// stack (`zend_objects_destroy_object` with an exception in flight):
    /// an exception a destructor throws gets `exc` as its previous one and
    /// continues the unwinding in its place.
    fn destruct_while_unwinding(
        &mut self,
        exc: php_runtime::Obj,
    ) -> Result<php_runtime::Obj, Throw> {
        if !object::has_pending_destructors() {
            if crate::gc::wants_run() {
                return self.collect_while_unwinding(exc);
            }
            return Ok(exc);
        }
        let exc = match self.run_pending_destructors() {
            Ok(()) => exc,
            Err(Throw::Exception(new)) if !self.is_executing() => {
                self.destructor_threw_without_frame(new)?;
                exc
            }
            Err(Throw::Exception(new)) => {
                crate::exceptions::chain_previous(&new, &exc);
                new
            }
            Err(t) => return Err(t),
        };
        if crate::gc::wants_run() {
            return self.collect_while_unwinding(exc);
        }
        Ok(exc)
    }

    /// The values released while `exc` unwinds filled the root buffer
    /// (`gc_possible_root_when_full` inside `i_free_compiled_variables`):
    /// the collection runs now, before a handler is found. An exception
    /// thrown by a garbage destructor gets `exc` as its previous one and
    /// continues the unwinding in its place (`zend_objects_destroy_object`,
    /// `remember_prev_exception` in a fiber).
    #[cold]
    #[inline(never)]
    fn collect_while_unwinding(
        &mut self,
        exc: php_runtime::Obj,
    ) -> Result<php_runtime::Obj, Throw> {
        match self.gc_safe_point() {
            Ok(()) => Ok(exc),
            Err(Throw::Exception(new)) => {
                crate::exceptions::chain_previous(&new, &exc);
                Ok(new)
            }
            Err(t) => Err(t),
        }
    }

    /// A destructor run while an exception leaves the outermost frame
    /// (`zend_leave_helper` makes the caller, here none, current before
    /// freeing the compiled variables) threw: `zend_call_function` with no
    /// `EG(current_execute_data)` reports it at once
    /// (`zend_throw_exception_internal`: the user exception handler, else
    /// the uncaught fatal and a bailout), without chaining it to the
    /// exception in flight. `Ok` (handled by the user handler) keeps that
    /// one unwinding (`zend_objects_destroy_object` restores it).
    #[cold]
    #[inline(never)]
    fn destructor_threw_without_frame(&mut self, new: php_runtime::Obj) -> VmResult<()> {
        if let Err(t) = self.uncaught_exception(new) {
            object::set_destructors_enabled(false);
            return Err(t);
        }
        Ok(())
    }

    /// A destructor run during unwinding exited or bailed out: the frames
    /// of this execution are abandoned.
    #[cold]
    #[inline(never)]
    fn abandon_unwinding(&mut self, t: Throw, base: usize) -> Throw {
        self.observer_unwind(base, Some(&t));
        self.frames.truncate(base);
        t
    }

    /// The interpreter loop proper (`execute_ex`).
    ///
    /// Like php-src's VM, which keeps `opline` in a machine register and
    /// stores it to `EX(opline)` only where a handler may observe it
    /// (`SAVE_OPLINE()`), the loop runs on a local `ip` (the index of the
    /// next instruction) and the op array's instruction slice held in
    /// locals, instead of looking up the current frame and writing its
    /// `ip` back for every instruction:
    ///
    /// * Hot instructions whose fast path cannot observe the frame's `ip`
    ///   (no warning, no throw, no user code: jumps on a boolean temporary,
    ///   the sealed numeric [`Op::Bin`] forms) run first, on the local `ip`
    ///   alone (`ZEND_VM_NEXT_OPCODE` / `ZEND_VM_SET_OPCODE`).
    /// * Every other instruction is dispatched after storing the local
    ///   `ip` into the frame (`SAVE_OPLINE`). Within one instruction that
    ///   returns [`Flow::Next`], only this loop moves the current frame's
    ///   `ip` (jumps write the local), so the local stays authoritative and
    ///   is not reloaded. [`Flow::Reload`] (a frame was pushed or popped)
    ///   reloads the frame's code and `ip` (`LOAD_OPLINE` after
    ///   `ZEND_VM_ENTER`/`ZEND_VM_LEAVE`).
    /// * The safe point after an instruction ([`Vm::safe_point_due`]) is
    ///   one inline flag test; its work, which may report the current
    ///   line, stores the local `ip` first ([`Vm::safe_point`]).
    #[allow(clippy::too_many_lines)]
    fn run(&mut self, base: usize) -> VmResult<Value> {
        'frames: loop {
            // `LOAD_OPLINE()`: one lookup of the current frame, its `ip`
            // and its op array (`EX(func)->op_array`), borrowed without a
            // reference count: two calls re-enter here twice each (call
            // and return), and an `Rc` clone and drop on each was a
            // measurable part of a call.
            let top = self.frame();
            let mut ip = top.ip();
            // SAFETY: the op array is owned by `Rc`s, one of them held by
            // the current frame, so its heap block does not move when the
            // frame does (the frame stack's vector growing, a fiber or a
            // generator moving its frames out and back). The block is
            // only released when the last `Rc` is dropped, which for the
            // current frame's handle happens only when the frame is popped
            // or recycled (`FrameStack::release_top`, a generator or fiber
            // dropping its frames) - the instructions that do that return
            // `Flow::Reload` or `Flow::Done`, or are the fast `DoCall` and
            // `Return` arms, which all leave this iteration of `'frames`
            // without reading `code`, `ops` or `op` again (their safe
            // point gets no instruction: `safe_point_after_leave`), or
            // throw, which returns from `run`. Within one instruction
            // that returns `Flow::Next` the current frame stays on the
            // stack with the same op array (nested `run`s for callbacks
            // and destructors push and pop frames above it only), so
            // every use of `code`, `ops` and `op` below happens while
            // that frame's handle keeps the block alive.
            //
            // `tape::run_tape` makes plain calls and returns itself: when it
            // comes back in another frame (`hot::SWITCHED`), `code` and
            // `ops` are reloaded from that frame below, before any use, as
            // here (the frame it left may have been freed with its op
            // array; `op` is not read again either).
            let mut code: &crate::opcode::Code = unsafe { &*Rc::as_ptr(top.code()) };
            let mut ops: &[Op] = &code.ops;
            'ops: loop {
                let at = ip;
                let mut op = &ops[at];
                ip = at + 1;
                // Hot instructions on the local `ip` (no frame store): their
                // fast paths cannot warn, throw, run user code or change the
                // frame stack. A specialised op (`exec/spec.rs`) whose fast
                // path does not apply has changed nothing and breaks to the
                // big match, which runs the generic op it replaced.
                'slow: {
                    // The frame-local hot ops (`exec/hot.rs`): one runs here
                    // (`hot::step`, inline); when the op after it is hot as
                    // well, they run in `tape::run_tape`'s own loop, on the
                    // frame and `ip` in registers, until an op it does not
                    // handle or whose fast path declined (that op then runs
                    // here: a declined hot op as its generic op, any other
                    // through this pre-match), or a due safe point. Plain
                    // user calls and returns among them run there as well,
                    // which then goes on in the callee's or the caller's
                    // frame (`hot::SWITCHED`: reloaded here).
                    if hot::is_hot(op) {
                        // An op with a specialised instruction that is
                        // followed by another starts on the tape; any other
                        // hot op runs here first, and the tape takes over
                        // when the op after it is a hot op too (a lone one
                        // is not worth the call).
                        let start = if tape::worth_entering(code, at) {
                            at
                        } else {
                            let Some(f) = self.frames.last_mut() else {
                                break 'slow;
                            };
                            let lits: &[Value] = &code.literals;
                            let mut next = hot::step(f, ops, lits, at);
                            if next == hot::DECLINED {
                                // A variable holding a reference
                                // (`exec/spec/refs.rs`), out of line.
                                next = spec::step_ref(f, ops, lits, at);
                                if next == hot::DECLINED {
                                    break 'slow;
                                }
                            }
                            ip = next;
                            if Self::safe_point_due() {
                                ip = self.safe_point(ip, op)?;
                                continue 'ops;
                            }
                            if !ops.get(ip).is_some_and(hot::enters_hot) {
                                continue 'ops;
                            }
                            ip
                        };
                        let (mut next, last) = tape::run_tape(self, base, start);
                        if last == hot::BASE_RETURNED {
                            // The base frame returned on the tape (as the
                            // `Return` arm's `Flow::Done` below).
                            let v = std::mem::take(&mut self.tape_base_value);
                            if Self::safe_point_due() {
                                self.safe_point_after_leave()?;
                            }
                            return Ok(v);
                        }
                        if last == hot::LEFT {
                            // A call or return there, with the safe point
                            // after it due (as after the fast `DoCall` and
                            // `Return` arms below).
                            self.safe_point_after_leave()?;
                            continue 'frames;
                        }
                        if next & hot::SWITCHED != 0 {
                            // `LOAD_OPLINE()` of the frame it went on in.
                            next &= !hot::SWITCHED;
                            // SAFETY: as for `code` above; the current
                            // frame holds this op array.
                            code = unsafe { &*Rc::as_ptr(self.frame().code()) };
                            ops = &code.ops;
                        }
                        if last != hot::NO_SAFE_POINT {
                            // A builtin called on the tape threw: the frame's
                            // resume point is stored (`SAVE_OPLINE`), and the
                            // exception unwinds from there.
                            if last == hot::THREW {
                                std::hint::cold_path();
                                return Err(self.tape_throw.take().unwrap_or(Throw::Fatal));
                            }
                            ip = self.safe_point(next, &ops[last])?;
                            continue 'ops;
                        }
                        ip = next;
                        // A hot op whose fast path declined, or a call or
                        // return `run_tape` did not make: the generic op.
                        if hot::enters_hot(&ops[next]) {
                            op = &ops[next];
                            ip = next + 1;
                            break 'slow;
                        }
                        continue 'ops;
                    }
                    match op {
                        Op::Abs { src, dst, to } => {
                            if let Some(val) = self.abs_fast(*src) {
                                if let Some(cv) = *to {
                                    if let Some(d) = *dst {
                                        if self.store_fetched(d, Some(cv), val) {
                                            ip += 3;
                                        } else {
                                            ip += 2;
                                        }
                                    } else if self.cv_store_plain(cv, val).is_ok() {
                                        ip += 3;
                                    } else {
                                        ip += 2;
                                    }
                                } else {
                                    if let Some(d) = *dst {
                                        self.set_tmp(d, val);
                                    }
                                    ip += 2;
                                }
                            } else {
                                break 'slow;
                            }
                        }
                        // The array-dimension ops, `.=` on a variable and the
                        // static-property and constant cache hits are hot ops
                        // (`exec/hot.rs`): a declined one runs as its generic op.
                        Op::Fetch { place, mode, dst } => {
                            if *mode == FetchMode::Read {
                                // `array_key_exists($k, $GLOBALS)`: answered
                                // from the symbol table, the op after done
                                // with it.
                                if matches!(ops.get(ip), Some(Op::KeyExists { .. }))
                                    && self.globals_key_exists_ahead(*place, *dst, ops.get(ip))
                                {
                                    ip += 1;
                                } else if let Some(v) = self.fetch_place_fast(*place) {
                                    self.set_tmp(*dst, v);
                                } else {
                                    break 'slow;
                                }
                            } else {
                                break 'slow;
                            }
                        }
                        Op::FetchGlobal {
                            place,
                            dst,
                            to,
                            mode,
                        } => match self.fetch_global_fast(*place, *mode) {
                            Some(v) => {
                                if self.store_fetched(*dst, *to, v) {
                                    ip += 1;
                                }
                            }
                            None => break 'slow,
                        },
                        Op::AssignOpStaticProp {
                            place,
                            op: kind,
                            val,
                            dst,
                        } => {
                            if !self.assign_op_static_prop_fast(*place, *kind, *val, *dst) {
                                break 'slow;
                            }
                        }
                        // Object properties on a cache hit (`exec/spec/props.rs`).
                        Op::FetchObjProp {
                            place,
                            dst,
                            to,
                            mode,
                        } => match self.fetch_obj_prop_fast(*place, *dst, *to, *mode) {
                            Some(true) => ip += 1,
                            Some(false) => {}
                            None => break 'slow,
                        },
                        Op::FetchObjPropDim {
                            place,
                            dim,
                            dst,
                            to,
                            mode,
                        } => match self.fetch_obj_prop_dim_fast(*place, *dim, *dst, *to, *mode) {
                            Some(true) => ip += 1,
                            Some(false) => {}
                            None => break 'slow,
                        },
                        Op::AssignObjProp { place, val, dst } => {
                            if !self.assign_obj_prop_fast(*place, *val, *dst) {
                                break 'slow;
                            }
                        }
                        Op::AssignObjPropDim {
                            place,
                            dim,
                            val,
                            dst,
                        } => {
                            if !self.assign_obj_prop_dim_fast(*place, *dim, *val, *dst) {
                                break 'slow;
                            }
                        }
                        Op::AssignOpObjProp {
                            place,
                            op: kind,
                            val,
                            dst,
                        } => {
                            if !self.assign_op_obj_prop_fast(*place, *kind, *val, *dst) {
                                break 'slow;
                            }
                        }
                        Op::AssignOpObjPropDim {
                            place,
                            dim,
                            op: kind,
                            val,
                            dst,
                        } => {
                            if !self.assign_op_obj_prop_dim_fast(*place, *dim, *kind, *val, *dst) {
                                break 'slow;
                            }
                        }
                        Op::IncDecObjProp { place, kind, dst } => {
                            match self.incdec_obj_prop_fast(*place, *kind) {
                                Some(r) => self.set_dst(*dst, r),
                                None => break 'slow,
                            }
                        }
                        Op::IncDecObjPropDim {
                            place,
                            dim,
                            kind,
                            dst,
                        } => match self.incdec_obj_prop_dim_fast(*place, *dim, *kind) {
                            Some(r) => self.set_dst(*dst, r),
                            None => break 'slow,
                        },
                        // `$x = isset($o->p)`: the `AssignCv` of the result
                        // is done here when the variable holds a plain value
                        // (as `FetchObjProp`'s `to`), and skipped.
                        Op::IssetObjProp { place, dst, empty } => {
                            match self.isset_obj_prop_fast(*place, *empty) {
                                Some(r) => {
                                    let folded = match ops.get(ip) {
                                        Some(Op::AssignCv {
                                            cv,
                                            val: Operand::Tmp(t),
                                            dst: None,
                                        }) if *t == *dst => {
                                            self.cv_store_plain(*cv, Value::Bool(r)).is_ok()
                                        }
                                        _ => false,
                                    };
                                    if folded {
                                        ip += 1;
                                    } else {
                                        self.set_tmp(*dst, Value::Bool(r));
                                    }
                                }
                                None => break 'slow,
                            }
                        }
                        Op::IssetObjPropDim {
                            place,
                            dim,
                            dst,
                            empty,
                        } => match self.isset_obj_prop_dim_fast(*place, *dim, *empty) {
                            Some(r) => self.set_tmp(*dst, Value::Bool(r)),
                            None => break 'slow,
                        },
                        // A constant fetch with a namespace fallback (its
                        // cached global needs the constant table's size; the
                        // others are hot ops, `exec/hot.rs`).
                        Op::FetchConst {
                            name,
                            fallback,
                            dst,
                        } => match self.const_hit(*name, *fallback) {
                            Some(v) => self.set_tmp(*dst, v),
                            None => break 'slow,
                        },
                        // With the `AssignCv` after it folded in
                        // (`Some(true)` from `store_fetched`: skip it).
                        Op::FetchConstTo {
                            name,
                            fallback,
                            dst,
                            to,
                        } => match self.const_hit(*name, *fallback) {
                            Some(v) => {
                                if self.store_fetched(*dst, Some(*to), v) {
                                    ip += 1;
                                }
                            }
                            None => break 'slow,
                        },
                        // `ZEND_FRAMELESS_ICALL_n` in place
                        // (`Vm::frameless_icall_op`), past the `Nop`s of the
                        // call ops it replaced (those after it: none when it
                        // stands at the call's `DoCall`). Declined, the
                        // generic arm below runs those ops.
                        Op::FramelessICall(fc) => match self.frameless_icall_op(fc, ip) {
                            Some(r) => {
                                r?;
                                ip = at + 1 + fc.tail();
                            }
                            None => break 'slow,
                        },
                        // A call site resolved before (`Vm::init_fcall_fast`).
                        Op::InitFCall { name, fallback, .. } => {
                            if !self.init_fcall_fast(*name, *fallback) {
                                break 'slow;
                            }
                        }
                        // A by-value argument into the call's inline buffer
                        // (`Vm::send_fast`).
                        Op::Send { src } => {
                            if !self.send_fast(src) {
                                break 'slow;
                            }
                        }
                        // `$this` of a method frame: its object, copied
                        // (the generic arm's fast case; no `$this` throws
                        // there).
                        Op::FetchThis { dst } => {
                            let Some(this) = self.frames.last().and_then(|f| f.this().cloned())
                            else {
                                break 'slow;
                            };
                            self.set_tmp(*dst, Value::Object(this));
                        }
                        // `$closure()` (`Vm::init_closure_call_fast`).
                        Op::InitDynCall {
                            callee: Operand::Cv(cv),
                        } => {
                            if !self.init_closure_call_fast(*cv) {
                                break 'slow;
                            }
                        }
                        // `$obj->name()` on a method cache hit
                        // (`Vm::init_method_call_fast`).
                        Op::InitMethodCall {
                            obj,
                            name: Operand::Lit(lit),
                        } => {
                            if !self.init_method_call_fast(*obj, *lit, at) {
                                break 'slow;
                            }
                        }
                        // `ZEND_DO_UCALL` of a plain user function
                        // (`Vm::push_simple_ucall`, which stores `ip` as the
                        // caller's resume point): the callee frame is
                        // pushed and the loop goes on in it, as after
                        // `Flow::Reload`. Declined, the generic `DoCall`
                        // below runs (`Vm::op_do_call`).
                        Op::DoCall { dst } => {
                            if !self.push_simple_ucall(*dst, ip) {
                                break 'slow;
                            }
                            if Self::safe_point_due() {
                                self.safe_point_after_leave()?;
                            }
                            continue 'frames;
                        }
                        // `ZEND_RETURN` on its common path
                        // (`Vm::return_simple`): the frame is gone and the
                        // loop goes on in the caller, as after
                        // `Flow::Reload`. Declined, the generic `Return`
                        // below runs (`Vm::op_return`).
                        Op::Return { val } => {
                            if self.return_simple(*val, base, ip).is_none() {
                                break 'slow;
                            }
                            // `op` may be freed with the frame's op array.
                            if Self::safe_point_due() {
                                self.safe_point_after_leave()?;
                            }
                            continue 'frames;
                        }
                        _ => break 'slow,
                    }
                    if Self::safe_point_due() {
                        ip = self.safe_point(ip, op)?;
                    }
                    continue 'ops;
                }
                // `SAVE_OPLINE()`: the handler may report the current line,
                // throw, call out, or push a frame.
                self.frame_mut().set_ip(ip);
                let flow = match op {
                    Op::Nop => Flow::Next,
                    // Rare instructions, out of line (`ZEND_VM_COLD`
                    // handlers): declarations, includes, generators,
                    // exceptions and `finally`, `@`, references, unpacking,
                    // partial application, by-reference returns and the
                    // generic forms of a few specialised ops. Listed here so
                    // that the match stays exhaustive; `None` continues
                    // at the `ip` it set, without the safe point (as the
                    // `continue 'ops` those arms had in line).
                    Op::ArrayAddRef { .. }
                    | Op::ArrayUnpack { .. }
                    | Op::ConstArrayUnpack { .. }
                    | Op::AssignRef { .. }
                    | Op::MakeRef { .. }
                    | Op::ListFetchRef { .. }
                    | Op::InitStatic { .. }
                    | Op::FetchThis { .. }
                    | Op::InitParentHook { .. }
                    | Op::SendNamed { .. }
                    | Op::FramelessICall(..)
                    | Op::SendUnpack { .. }
                    | Op::SendPlaceholder { .. }
                    | Op::CallablePartial { .. }
                    | Op::CallableConvert { .. }
                    | Op::ReturnByRefValue { .. }
                    | Op::ReturnRef { .. }
                    | Op::GeneratorCreate
                    | Op::Yield { .. }
                    | Op::YieldRef { .. }
                    | Op::YieldByRefValue { .. }
                    | Op::YieldFrom { .. }
                    | Op::DeclareFunction(..)
                    | Op::DeclareClass(..)
                    | Op::DeclareAnonClass { .. }
                    | Op::MakeClosure { .. }
                    | Op::DeclareConst { .. }
                    | Op::Clone { .. }
                    | Op::FuncGetArgs { .. }
                    | Op::GetType { .. }
                    | Op::Exit(..)
                    | Op::Throw(..)
                    | Op::Catch { .. }
                    | Op::Rethrow
                    | Op::FastCall { .. }
                    | Op::FastRet { .. }
                    | Op::DiscardFinally { .. }
                    | Op::BeginSilence { .. }
                    | Op::EndSilence { .. }
                    | Op::Include { .. }
                    | Op::FeFreeOnReturn { .. }
                    | Op::MatchError { .. }
                    | Op::TypeAssertArray { .. }
                    | Op::Ticks(..)
                    | Op::Diag { .. }
                    | Op::ConstDimCheck { .. }
                    | Op::UserOpcode { .. }
                    | Op::ConstPropCheck { .. }
                    | Op::Abs { .. }
                    | Op::AssignOpCv { .. }
                    | Op::AssignOpDimCv { .. }
                    | Op::AssignOpDimsCv { .. }
                    | Op::AssertCheck { .. } => match self.run_cold_op(op, code, &mut ip, base)? {
                        Some(flow) => flow,
                        None => continue 'ops,
                    },
                    Op::Move { src, dst } => {
                        let v = self.read(*src)?;
                        self.set_tmp(*dst, v);
                        Flow::Next
                    }
                    Op::Bin { op, a, b, dst } => {
                        // Sealed numeric fast path (php-src's specialized
                        // long/double handlers): operands are CVs or
                        // literals currently holding plain numbers.
                        // Anything else - references, undefined variables,
                        // strings, overflow, zero divisors - takes the
                        // out-of-line generic path with its exact
                        // semantics.
                        if let Some(r) = self.bin_num_fast(*op, *a, *b) {
                            self.set_tmp(*dst, r);
                        } else if let Some(r) = self.equality_fast(*op, *a, *b) {
                            self.set_tmp(*dst, Value::Bool(r));
                        } else {
                            self.bin_slow(*op, *a, *b, *dst)?;
                        }
                        Flow::Next
                    }
                    Op::Unary { op, a, dst } => {
                        let x = self.read(*a)?;
                        let r =
                            match op {
                                UnKind::Not => Value::Bool(!self.to_bool(&x)?),
                                UnKind::Bool => Value::Bool(self.to_bool(&x)?),
                                UnKind::BitNot => {
                                    ops::bit_not(&x, self).map_err(|e| self.rt_throw(e))?
                                }
                                UnKind::Neg => ops::mul(&x, &Value::Int(-1), self)
                                    .map_err(|e| self.rt_throw(e))?,
                                UnKind::Plus => ops::mul(&x, &Value::Int(1), self)
                                    .map_err(|e| self.rt_throw(e))?,
                            };
                        self.set_tmp(*dst, r);
                        Flow::Next
                    }
                    Op::Cast { kind, a, dst } => {
                        let x = if matches!(*kind, CastKind::Array | CastKind::Object) {
                            self.read_raw(*a)?
                        } else {
                            self.read(*a)?
                        };
                        let r = self.cast(*kind, *a, x)?;
                        self.set_tmp(*dst, r);
                        Flow::Next
                    }
                    Op::Rope { parts, dst } => {
                        let s = self.op_rope(parts)?;
                        self.set_tmp(*dst, Value::Str(s));
                        Flow::Next
                    }
                    // An array of its own (`zend_new_array`): the shared
                    // empty array of `ZArray::new` would be copied by the
                    // first `ArrayAdd`, and its handle dropped.
                    Op::InitArray { dst } => {
                        self.set_tmp(*dst, Value::Array(ZArray::with_capacity(0)));
                        Flow::Next
                    }
                    Op::ArrayAdd { arr, key, val } => {
                        let v = self.read(*val)?;
                        let k = match key {
                            Some(k) => Some(self.read(*k)?),
                            None => None,
                        };
                        self.array_literal_add(*arr, k, v)?;
                        Flow::Next
                    }
                    Op::Jmp(t) => {
                        ip = *t as usize;
                        Flow::Next
                    }
                    Op::JmpZ(a, t) => {
                        if !self.jump_cond(*a)? {
                            ip = *t as usize;
                        }
                        Flow::Next
                    }
                    Op::JmpNz(a, t) => {
                        if self.jump_cond(*a)? {
                            ip = *t as usize;
                        }
                        Flow::Next
                    }
                    Op::JmpZEx { a, dst, target } => {
                        let b = self.jump_cond(*a)?;
                        if !b {
                            self.set_tmp(*dst, Value::Bool(false));
                            ip = *target as usize;
                        }
                        Flow::Next
                    }
                    Op::JmpNzEx { a, dst, target } => {
                        let b = self.jump_cond(*a)?;
                        if b {
                            self.set_tmp(*dst, Value::Bool(true));
                            ip = *target as usize;
                        }
                        Flow::Next
                    }
                    Op::JmpSet { a, dst, target } => {
                        let v = self.read(*a)?;
                        if self.to_bool(&v)? {
                            self.set_tmp(*dst, v);
                            ip = *target as usize;
                        }
                        Flow::Next
                    }
                    Op::Coalesce { a, dst, target } => {
                        let v = match a {
                            Operand::Cv(cv) => self.read_cv_defined(*cv).unwrap_or_default(),
                            o => self.read(*o)?,
                        };
                        if !v.is_null() {
                            self.set_tmp(*dst, v);
                            ip = *target as usize;
                        }
                        Flow::Next
                    }
                    Op::JmpNull {
                        a,
                        dst,
                        target,
                        chain,
                    } => {
                        let v = match a {
                            Operand::Cv(cv) => match self.read_cv_defined(*cv) {
                                Some(v) => v,
                                // `ZEND_JMP_NULL_BP_VAR_IS`, `isset()`
                                // and `empty()` read quietly.
                                None if !chain.warns() => Value::Null,
                                None => self.read(*a)?,
                            },
                            o => self.read(*o)?,
                        };
                        if v.is_null() {
                            if let Operand::TmpKeep(t) = a {
                                self.set_tmp(*t, Value::Null);
                            }
                            self.set_tmp(*dst, chain.value());
                            ip = *target as usize;
                        }
                        Flow::Next
                    }
                    // The pre-match's `assign_cv_fast` did not apply.
                    Op::AssignCv { cv, val, dst } => {
                        self.assign_cv_generic(*cv, *val, *dst)?;
                        Flow::Next
                    }
                    // Also the generic form of `AssignStaticProp`.
                    Op::Assign { place, val, dst } | Op::AssignStaticProp { place, val, dst } => {
                        let r = match *val {
                            Operand::Cv(cv) => match self.read_cv_op_data(cv) {
                                CvOpData::Value(v) => self.place_assign(*place, v)?,
                                CvOpData::Deferred => self.place_assign_cv_ref(*place, cv)?,
                                CvOpData::Undefined => self.place_assign_undef_cv(*place, cv)?,
                            },
                            other => {
                                let v = self.read(other)?;
                                let v = self.copy_on_assign(v);
                                self.place_assign(*place, v)?
                            }
                        };
                        self.set_dst(*dst, r);
                        Flow::Next
                    }
                    // Also the generic form of `AssignOpStaticProp`.
                    Op::AssignOp {
                        place,
                        op,
                        val,
                        dst,
                    }
                    | Op::AssignOpStaticProp {
                        place,
                        op,
                        val,
                        dst,
                    } => {
                        let concat = *op == BinaryOp::Concat;
                        if let Some(cv) = self.assign_op_undef_dim_cv(*place, *val) {
                            let r = self.place_assign_op_undef_cv(*place, *op, cv)?;
                            self.set_dst(*dst, r);
                        } else if !(concat
                            && (self.concat_assign_cv_lit(*place, *val, *dst)
                                || (dst.is_none() && self.concat_dims_cv_fast(*place, *val))))
                        {
                            let v = self.read(*val)?;
                            if !(concat && self.concat_assign_cv(*place, &v, *dst)) {
                                let r = self.place_assign_op(*place, *op, v)?;
                                self.set_dst(*dst, r);
                            }
                        }
                        Flow::Next
                    }
                    // The generic `IncDec` of the specialised
                    // `IncDecCvCmpJmp` (its `CmpJmp` then runs as its own
                    // op).
                    Op::IncDecCvCmpJmp { kind, place, .. } => {
                        let r = self.place_incdec(*place, *kind)?;
                        self.set_dst(None, r);
                        Flow::Next
                    }
                    Op::AssignOpCvCmpJmp { place, op, val, .. }
                    | Op::AssignOpCvJmp { place, op, val, .. } => {
                        let v = self.read(*val)?;
                        let r = self.place_assign_op(*place, *op, v)?;
                        self.set_dst(None, r);
                        Flow::Next
                    }
                    // Also the generic form of the specialised `IncDecCv` /
                    // `IncDecDimCv` whose fast path did not apply.
                    Op::IncDec { place, kind, dst }
                    | Op::IncDecCv {
                        kind, dst, place, ..
                    }
                    | Op::IncDecDimCv {
                        kind, dst, place, ..
                    } => {
                        let r = self.place_incdec(*place, *kind)?;
                        self.set_dst(*dst, r);
                        Flow::Next
                    }
                    // Also the generic form of the specialised `FetchDimCv` /
                    // `FetchDimsCv` whose fast path did not apply (the
                    // `AssignCv` folded into them then runs as its own op).
                    Op::FetchDimCv {
                        cv,
                        dim,
                        place,
                        dst,
                        to,
                        mode,
                    } => {
                        match self.fetch_dim_array_access(*cv, *dim, *dst, *to, *mode)? {
                            Some(true) => ip += 1,
                            Some(false) => {}
                            None => {
                                let v = self.place_fetch(*place, *mode)?;
                                self.set_tmp(*dst, v);
                            }
                        }
                        Flow::Next
                    }
                    Op::Fetch { place, mode, dst }
                    | Op::FetchDimsCv {
                        place, dst, mode, ..
                    }
                    | Op::FetchStaticProp {
                        place, dst, mode, ..
                    }
                    | Op::FetchGlobal {
                        place, dst, mode, ..
                    } => {
                        let v = if *mode == FetchMode::Read {
                            if let Some(v) = self.fetch_place_fast(*place) {
                                v
                            } else {
                                self.place_fetch(*place, *mode)?
                            }
                        } else {
                            self.place_fetch(*place, *mode)?
                        };
                        self.set_tmp(*dst, v);
                        Flow::Next
                    }
                    Op::Isset { place, dst } => {
                        let v = match self.static_dim_fast(*place, true) {
                            Some(v) => v,
                            None => Value::Bool(self.place_isset(*place, false)?),
                        };
                        self.set_tmp(*dst, v);
                        Flow::Next
                    }
                    Op::Empty { place, dst } => {
                        let v = self.place_isset(*place, true)?;
                        self.set_tmp(*dst, Value::Bool(v));
                        Flow::Next
                    }
                    Op::ArrayKeyExists { array, dst } => {
                        if self.op_array_key_exists(array, *dst)? {
                            Flow::Reload
                        } else {
                            Flow::Next
                        }
                    }
                    Op::Unset { place } => {
                        self.place_unset(*place)?;
                        Flow::Next
                    }
                    Op::Global { cv, name } => {
                        if !self.bind_global_cached(*cv, *name) {
                            self.bind_global_slow(*cv, *name);
                        }
                        Flow::Next
                    }
                    Op::BindStatic { cv, idx, skip } => {
                        if let Some(r) = self.static_slot(*idx) {
                            self.cv_bind(*cv, Value::Reference(r));
                            ip = *skip as usize;
                        }
                        Flow::Next
                    }
                    Op::InitFCall {
                        name,
                        fallback,
                        display,
                    } => {
                        self.op_init_fcall(*name, *fallback, *display)?;
                        Flow::Next
                    }
                    Op::InitDynCall { callee } => {
                        let c = self.read(*callee)?;
                        self.op_init_dyn_call(c)?;
                        Flow::Next
                    }
                    Op::InitMethodCall { obj, name } => {
                        let o = self.method_object(*obj)?;
                        self.op_init_method_call_op(o, *name)?;
                        Flow::Next
                    }
                    Op::InitStaticCall { class, name } => {
                        self.op_init_static_call(class, *name)?;
                        Flow::Next
                    }
                    Op::New { class, dst, skip } => {
                        let has_ctor = self.op_new(class, *dst)?;
                        if !has_ctor && *skip != 0 {
                            ip = *skip as usize;
                        }
                        Flow::Next
                    }
                    Op::Send { src } => {
                        self.op_send(src, None)?;
                        Flow::Next
                    }
                    Op::DoCall { dst } => {
                        if self.op_do_call(*dst)? {
                            Flow::Reload
                        } else {
                            Flow::Next
                        }
                    }
                    // `call_user_func[_array]()` written by name
                    // (`ZEND_INIT_USER_CALL`, `ZEND_SEND_USER`,
                    // `ZEND_SEND_ARRAY`): the callback is called by the
                    // `DoCall` after them, in this loop.
                    Op::InitUserCall { callee, array } => {
                        self.op_init_user_call(*callee, *array)?;
                        Flow::Next
                    }
                    Op::SendUser { src, n } => {
                        self.op_send_user(*src, *n)?;
                        Flow::Next
                    }
                    Op::SendArray { src, len, skip } => {
                        self.op_send_array(*src, *len, *skip)?;
                        Flow::Next
                    }
                    Op::Recv { n, cv } => {
                        self.op_recv(*n, *cv)?;
                        Flow::Next
                    }
                    Op::RecvInit { n, cv, skip } => {
                        if self.op_recv_init(*n, *cv)? {
                            ip = *skip as usize;
                        }
                        Flow::Next
                    }
                    Op::RecvDefault { n, cv, val } => {
                        let v = self.read(*val)?;
                        self.op_recv_default(*n, *cv, v)?;
                        Flow::Next
                    }
                    Op::RecvVariadic { n, cv } => {
                        self.op_recv_variadic(*n, *cv)?;
                        Flow::Next
                    }
                    Op::VerifyReturn { val } => {
                        if let Operand::Tmp(t) = *val {
                            let v = self.read(*val)?;
                            let v = self.verify_return(Some(v))?;
                            self.set_tmp(t, v);
                        }
                        Flow::Next
                    }
                    // `Vm::return_simple` declined above (or the tape did);
                    // the frame the execution started with may still return
                    // directly.
                    Op::Return { val } => {
                        if let Some(v) = self.return_plain_base(*val, base, ip) {
                            Flow::Done(v)
                        } else if let Some(done) = self.return_at_base(*val, base, ip) {
                            done
                        } else {
                            let v = match val {
                                Operand::Unused => None,
                                Operand::Cv(cv) => match self.return_undefined_typed_cv(*cv)? {
                                    Some(v) => Some(v),
                                    None => Some(self.read(*val)?),
                                },
                                o => Some(self.read(*o)?),
                            };
                            self.op_return(v, base)?
                        }
                    }
                    Op::FetchConst {
                        name,
                        fallback,
                        dst,
                    } => {
                        let v = self.fetch_constant_cached(*name, *fallback)?;
                        self.set_tmp(*dst, v);
                        Flow::Next
                    }
                    Op::FetchClassConst { class, name, dst } => {
                        let v = self.fetch_class_const_cached(class, *name)?;
                        self.set_tmp(*dst, v);
                        Flow::Next
                    }
                    // A miss of the specialised forms: the generic fetch,
                    // then the store of the folded `AssignCv` (which runs as
                    // its own op when the variable holds a refcounted value).
                    Op::FetchConstTo {
                        name,
                        fallback,
                        dst,
                        to,
                    } => {
                        let v = self.fetch_constant_cached(*name, *fallback)?;
                        if self.store_fetched(*dst, Some(*to), v) {
                            ip += 1;
                        }
                        Flow::Next
                    }
                    Op::FetchClassConstTo {
                        class,
                        name,
                        dst,
                        to,
                    } => {
                        let v = self.fetch_class_const_cached(class, Operand::Lit(*name))?;
                        if self.store_fetched(*dst, Some(*to), v) {
                            ip += 1;
                        }
                        Flow::Next
                    }
                    Op::FetchClassName {
                        class,
                        dst,
                        const_expr,
                    } => {
                        let v = match self.class_name_fast(class) {
                            Some(v) => v,
                            None => self.op_fetch_class_name(class, *const_expr)?,
                        };
                        self.set_tmp(*dst, v);
                        Flow::Next
                    }
                    Op::InstanceOf { a, class, dst } => {
                        if let (Operand::Cv(av), crate::opcode::ClassSpec::Dyn(Operand::Cv(bv))) =
                            (a, class)
                        {
                            if let Some(r) = self.instanceof_cv_fast(*av, *bv) {
                                self.set_tmp(*dst, Value::Bool(r));
                                continue 'ops;
                            }
                        }
                        let v = self.read(*a)?;
                        let r = self.op_instanceof(&v, class)?;
                        self.set_tmp(*dst, Value::Bool(r));
                        Flow::Next
                    }
                    Op::FuncNumArgs { dst } => {
                        let n = self.frame().num_args();
                        self.set_dst(*dst, Value::Int(i64::try_from(n).unwrap_or(i64::MAX)));
                        Flow::Next
                    }
                    Op::Strlen { a, dst } => {
                        let len = match a {
                            Operand::Cv(cv) => {
                                self.frame().peek_cv(*cv, |s| match s.map(Value::kind) {
                                    Some(Kind::Str(z)) => Some(z.len()),
                                    _ => None,
                                })
                            }
                            Operand::Lit(i) => {
                                match self
                                    .frame()
                                    .code()
                                    .literals
                                    .get(*i as usize)
                                    .map(Value::kind)
                                {
                                    Some(Kind::Str(s)) => Some(s.len()),
                                    _ => None,
                                }
                            }
                            _ => None,
                        };
                        let r = if let Some(n) = len {
                            Value::Int(i64::try_from(n).unwrap_or(i64::MAX))
                        } else {
                            let v = self.read(*a)?;
                            self.op_strlen_slow(v)?
                        };
                        self.set_dst(*dst, r);
                        Flow::Next
                    }
                    Op::Count { a, dst, sizeof } => {
                        let len = match a {
                            Operand::Cv(cv) => {
                                self.frame().peek_cv(*cv, |s| match s.map(Value::kind) {
                                    Some(Kind::Array(arr)) => Some(arr.len()),
                                    _ => None,
                                })
                            }
                            Operand::Lit(i) => {
                                match self
                                    .frame()
                                    .code()
                                    .literals
                                    .get(*i as usize)
                                    .map(Value::kind)
                                {
                                    Some(Kind::Array(arr)) => Some(arr.len()),
                                    _ => None,
                                }
                            }
                            _ => None,
                        };
                        let r = if let Some(n) = len {
                            Value::Int(i64::try_from(n).unwrap_or(i64::MAX))
                        } else {
                            let v = self.read(*a)?;
                            self.op_count_slow(v, *sizeof)?
                        };
                        self.set_dst(*dst, r);
                        Flow::Next
                    }
                    Op::TypeCheck { a, mask, dst } => {
                        let r = match a {
                            Operand::Cv(cv) => {
                                let f = self.frame();
                                if f.symtab_attached() {
                                    None
                                } else {
                                    f.slots
                                        .cvs()
                                        .get(*cv as usize)
                                        .and_then(CvSlot::get)
                                        .map(|v| crate::opcode::type_mask::matches(*mask, v))
                                }
                            }
                            Operand::Lit(i) => self
                                .frame()
                                .code()
                                .literals
                                .get(*i as usize)
                                .map(|v| crate::opcode::type_mask::matches(*mask, v)),
                            _ => None,
                        };
                        let r = if let Some(matched) = r {
                            matched
                        } else {
                            let v = self.read(*a)?;
                            crate::opcode::type_mask::matches(*mask, &v)
                        };
                        self.set_dst(*dst, Value::Bool(r));
                        Flow::Next
                    }
                    Op::GetClass { a, dst } => {
                        let r = self.op_get_class(*a)?;
                        self.set_dst(*dst, r);
                        Flow::Next
                    }
                    Op::GetCalledClass { dst } => {
                        let r = self.op_get_called_class()?;
                        self.set_dst(*dst, r);
                        Flow::Next
                    }
                    Op::Defined { name, dst } => {
                        let r = self.op_defined(*name)?;
                        self.set_dst(*dst, Value::Bool(r));
                        Flow::Next
                    }
                    Op::InArray {
                        a,
                        set,
                        strict,
                        dst,
                    } => {
                        let needle = self.read(*a)?;
                        let r = self.op_in_array(&needle, *set, *strict)?;
                        self.set_dst(*dst, Value::Bool(r));
                        Flow::Next
                    }
                    Op::KeyExists { key, array, dst } => {
                        let r = self.op_key_exists(*key, *array)?;
                        self.set_dst(*dst, Value::Bool(r));
                        Flow::Next
                    }
                    Op::Echo(a) => {
                        let fast = match a {
                            Operand::Cv(cv) => {
                                self.frame().peek_cv(*cv, |s| match s.map(Value::kind) {
                                    Some(Kind::Int(i)) => Some(Ok(*i)),
                                    Some(Kind::Str(s)) => Some(Err(s.clone())),
                                    _ => None,
                                })
                            }
                            Operand::Lit(i) => {
                                match self
                                    .frame()
                                    .code()
                                    .literals
                                    .get(*i as usize)
                                    .map(Value::kind)
                                {
                                    Some(Kind::Int(i)) => Some(Ok(*i)),
                                    Some(Kind::Str(s)) => Some(Err(s.clone())),
                                    _ => None,
                                }
                            }
                            _ => None,
                        };
                        match fast {
                            Some(Ok(i)) => {
                                let mut buf = [0u8; php_runtime::string::LONG_MAX_LEN];
                                self.echo(php_runtime::string::format_long(i, &mut buf));
                            }
                            Some(Err(s)) => {
                                self.echo(s.as_bytes());
                            }
                            None => {
                                let v = self.read(*a)?;
                                match v.kind() {
                                    Kind::Str(s) => self.echo(s.as_bytes()),
                                    // `zend_long_to_str` digits from a stack buffer:
                                    // no string is materialised for an echoed int.
                                    Kind::Int(i) => {
                                        let mut buf = [0u8; php_runtime::string::LONG_MAX_LEN];
                                        self.echo(php_runtime::string::format_long(*i, &mut buf));
                                    }
                                    _ => {
                                        let s = self.to_zstr(&v)?;
                                        self.echo(s.as_bytes());
                                    }
                                }
                            }
                        }
                        self.take_pending_throw()?;
                        Flow::Next
                    }
                    Op::Free(a) => {
                        let v = self.read_raw(*a)?;
                        v.release();
                        Flow::Next
                    }
                    Op::FeReset {
                        subject,
                        place,
                        kind,
                        iter,
                        end,
                    } => {
                        let has = self.op_fe_reset(*subject, *place, *kind, *iter)?;
                        if !has {
                            ip = *end as usize;
                        }
                        Flow::Next
                    }
                    Op::FeFetch {
                        iter,
                        end,
                        val,
                        key,
                    } => {
                        let has = self.op_fe_fetch(*iter, *val, *key)?;
                        if !has {
                            ip = *end as usize;
                        }
                        Flow::Next
                    }
                    Op::FeFree { iter } => {
                        self.op_fe_free_and_destruct(*iter)?;
                        Flow::Next
                    }
                    Op::Match { subject, table } if table.switch => {
                        // `ZEND_SWITCH_LONG` / `ZEND_SWITCH_STRING`: the
                        // subject dereferenced; an undefined CV (no
                        // warning here: the `case` comparisons warn) and
                        // a value of another type go on to the next op.
                        let v = match *subject {
                            Operand::Cv(cv) => self.read_cv_defined(cv),
                            o => Some(self.read(o)?.deref()),
                        };
                        if let Some(to) = v.as_ref().and_then(|v| table.switch_target(v)) {
                            ip = to as usize;
                        }
                        Flow::Next
                    }
                    Op::Match { subject, table } => {
                        // `ZEND_MATCH`: an undefined CV warns once
                        // (`ZVAL_UNDEFINED_OP1`), then takes the default.
                        let v = self.read(*subject)?;
                        ip = table.target(&v) as usize;
                        Flow::Next
                    }
                    // The specialised ops whose fast path did not apply
                    // (the hot pre-match changed nothing): the generic op
                    // each one replaced (`IncDec*` and `FetchDim*` share the
                    // `IncDec` and `Fetch` arms above). The op after a
                    // `CmpJmp` or `BinAssignCv` then runs as its own op.
                    Op::CmpJmp { op, a, b, dst, .. }
                    | Op::BinAssignCv { op, a, b, dst, .. }
                    | Op::BinAssignCvCmpJmp { op, a, b, dst, .. }
                    | Op::BinAssignCvJmp { op, a, b, dst, .. } => {
                        self.bin_slow(*op, *a, *b, *dst)?;
                        Flow::Next
                    }
                    Op::IssetDimCv {
                        place, dst, empty, ..
                    }
                    | Op::IssetStaticProp { place, dst, empty } => {
                        let v = self.place_isset(*place, *empty)?;
                        self.set_tmp(*dst, Value::Bool(v));
                        Flow::Next
                    }
                    Op::AssignDimCv {
                        cv,
                        dim,
                        val,
                        place,
                    } => {
                        if !self.assign_dim_array_access(*cv, *dim, *val)? {
                            self.assign_place_unused(*place, *val)?;
                        }
                        Flow::Next
                    }
                    Op::AssignDimsCv { val, place, .. } => {
                        self.assign_place_unused(*place, *val)?;
                        Flow::Next
                    }
                    // The `.=` of `AssignOp` (the literal form is part of
                    // the fast path that did not apply).
                    Op::ConcatCv {
                        val, dst, place, ..
                    } => {
                        let v = self.read(*val)?;
                        if !self.concat_assign_cv(*place, &v, *dst) {
                            let r = self.place_assign_op(*place, BinaryOp::Concat, v)?;
                            self.set_dst(*dst, r);
                        }
                        Flow::Next
                    }
                    // Handlers for the dedicated property ops (`exec/spec/props.rs`).
                    Op::FetchObjProp {
                        place,
                        dst,
                        to,
                        mode,
                    } => self.op_fetch_obj_prop(*place, *dst, *to, *mode, &mut ip)?,
                    Op::FetchObjPropDim {
                        place,
                        dim,
                        dst,
                        to,
                        mode,
                    } => self.op_fetch_obj_prop_dim(*place, *dim, *dst, *to, *mode, &mut ip)?,
                    Op::AssignObjProp { place, val, dst } => {
                        self.op_assign_obj_prop(*place, *val, *dst)?
                    }
                    Op::AssignObjPropDim {
                        place,
                        dim,
                        val,
                        dst,
                    } => self.op_assign_obj_prop_dim(*place, *dim, *val, *dst)?,
                    Op::AssignOpObjProp {
                        place,
                        op: kind,
                        val,
                        dst,
                    } => self.op_assign_op_obj_prop(*place, *kind, *val, *dst)?,
                    Op::AssignOpObjPropDim {
                        place,
                        dim,
                        op: kind,
                        val,
                        dst,
                    } => self.op_assign_op_obj_prop_dim(*place, *dim, *kind, *val, *dst)?,
                    Op::IncDecObjProp { place, kind, dst } => {
                        self.op_incdec_obj_prop(*place, *kind, *dst)?
                    }
                    Op::IncDecObjPropDim {
                        place,
                        dim,
                        kind,
                        dst,
                    } => self.op_incdec_obj_prop_dim(*place, *dim, *kind, *dst)?,
                    Op::IssetObjProp { place, dst, empty } => {
                        self.op_isset_obj_prop(*place, *dst, *empty)?
                    }
                    Op::IssetObjPropDim {
                        place,
                        dim,
                        dst,
                        empty,
                    } => self.op_isset_obj_prop_dim(*place, *dim, *dst, *empty)?,
                };
                match flow {
                    Flow::Next => {
                        if Self::safe_point_due() {
                            ip = self.safe_point(ip, op)?;
                        }
                    }
                    // The frame stack changed: the safe point runs on the
                    // new top frame, whose `ip` is its own.
                    // The frame stack changed: `op` may be freed with a
                    // popped frame's op array (see `LOAD_OPLINE` above).
                    Flow::Reload => {
                        if Self::safe_point_due() {
                            self.safe_point_after_leave()?;
                        }
                        continue 'frames;
                    }
                    Flow::Done(v) => {
                        if Self::safe_point_due() {
                            self.safe_point_after_leave()?;
                        }
                        return Ok(v);
                    }
                }
            }
        }
    }

    /// The rare instructions of [`Vm::run`]'s generic match, out of line so
    /// that the interpreter loop's hot code stays dense in the instruction
    /// cache (php-src's `ZEND_VM_COLD` handlers and
    /// `-freorder-blocks-and-partition`). Called after `SAVE_OPLINE()`,
    /// with the loop's `ip` (a jump writes it) and the current frame's op
    /// array `code`. `Some(flow)` goes on as the loop's own arms do;
    /// `None` continues at `ip` without the safe point (the `continue
    /// 'ops` of `Catch` and `AssignOpCv`).
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_lines)]
    fn run_cold_op(
        &mut self,
        op: &Op,
        code: &crate::opcode::Code,
        ip: &mut usize,
        base: usize,
    ) -> VmResult<Option<Flow>> {
        let flow = match op {
            Op::ArrayAddRef { arr, key, place } => {
                let k = match key {
                    Some(k) => Some(self.read(*k)?),
                    None => None,
                };
                let r = self.place_make_ref(*place)?;
                self.array_literal_add(*arr, k, Value::Reference(r))?;
                Flow::Next
            }
            Op::ArrayUnpack { arr, src } => {
                let v = self.read(*src)?;
                self.array_unpack(*arr, v)?;
                Flow::Next
            }
            Op::ConstArrayUnpack { arr, src } => {
                let v = self.read(*src)?;
                self.const_array_unpack(*arr, v)?;
                Flow::Next
            }
            Op::AssignRef { place, src, dst } => {
                let v = self.read_raw(*src)?;
                let r = self.place_assign_ref(*place, v)?;
                if dst.is_some() {
                    self.set_dst(*dst, r);
                } else {
                    // An unused result is a duplicate handle of the
                    // reference just bound: not a GC possible root.
                    crate::gc::release_duplicate(r);
                }
                Flow::Next
            }
            Op::MakeRef { place, dst } => {
                let r = self.place_make_ref(*place)?;
                self.set_tmp(*dst, Value::Reference(r));
                Flow::Next
            }
            Op::ListFetchRef { place, dst } => {
                self.list_fetch_ref(*place, *dst)?;
                Flow::Next
            }
            Op::InitStatic { cv, idx, val } => {
                let v = self.read(*val)?;
                let r = self.static_init(*idx, v);
                self.cv_bind(*cv, Value::Reference(r));
                Flow::Next
            }
            // The pre-match took the case with a `$this`.
            Op::FetchThis { dst } => {
                let t = self.frame().this().cloned();
                match t {
                    Some(o) => self.set_tmp(*dst, Value::Object(o)),
                    None => {
                        return Err(
                            self.make_throw("Error", "Using $this when not in object context")
                        );
                    }
                }
                Flow::Next
            }
            Op::InitParentHook { prop, set } => {
                let p = self.lit_str(*prop);
                self.op_init_parent_hook(p, *set)?;
                Flow::Next
            }
            Op::SendNamed { name, src } => {
                let n = self.lit_str(*name);
                self.op_send(src, Some(n))?;
                Flow::Next
            }
            // The call ops an `Op::FramelessICall` replaced, one
            // after the other (the `Nop`s after it follow).
            Op::FramelessICall(fc) => {
                // A namespaced call's own `InitFCall` (its name
                // first, then the global fallback).
                match fc.ns {
                    Some(ns) => self.op_init_fcall(ns, Some(fc.name), fc.display)?,
                    None => self.op_init_fcall(fc.name, None, fc.display)?,
                }
                for src in &fc.args[..usize::from(fc.argc).min(3)] {
                    self.op_send(src, None)?;
                }
                if self.op_do_call(fc.dst)? {
                    Flow::Reload
                } else {
                    Flow::Next
                }
            }
            Op::SendUnpack { src } => {
                self.op_send_unpack(*src)?;
                Flow::Next
            }
            Op::SendPlaceholder { name } => {
                let n = name.map(|n| self.lit_str(n));
                self.op_send_placeholder(n)?;
                Flow::Next
            }
            Op::CallablePartial {
                dst,
                variadic,
                const_args,
                name,
            } => {
                let call = self.frame_mut().calls_mut().pop().expect("pending call");
                let n = self.lit_str(*name);
                let c = self.make_partial(call, *variadic, *const_args, n)?;
                self.set_tmp(*dst, c);
                Flow::Next
            }
            Op::CallableConvert { dst, const_expr } => {
                let call = self.frame_mut().calls_mut().pop().expect("pending call");
                if *const_expr && call.magic_name().is_some() {
                    return Err(self.make_throw(
                        "Error",
                        "Creating a callable for the magic __callStatic() method is not supported in constant expressions",
                    ));
                }
                let c = self.make_closure_from_call(call)?;
                self.set_tmp(*dst, c);
                Flow::Next
            }
            Op::ReturnByRefValue { val } => {
                let unused = *val == Operand::Unused;
                let raw = if unused {
                    Value::Null
                } else {
                    self.read_raw(*val)?
                };
                let v = match raw.into_owned() {
                    Owned::Reference(r) => self.verify_return(Some(Value::Reference(r)))?,
                    other => {
                        let other = Value::from(other);
                        let checked = self.verify_return((!unused).then_some(other))?;
                        self.notice("Only variable references should be returned by reference")?;
                        Value::Reference(php_runtime::PhpRef::new(checked))
                    }
                };
                self.op_return_raw(Some(v), base)?
            }
            Op::ReturnRef { place } => {
                let by_ref = self
                    .frame()
                    .ufunc()
                    .is_some_and(|u| u.flags & crate::func::flags::RETURN_REF != 0);
                let v = if by_ref {
                    Value::Reference(self.place_make_ref(*place)?)
                } else {
                    self.place_fetch(*place, crate::opcode::FetchMode::Read)?
                };
                self.op_return(Some(v), base)?
            }
            Op::GeneratorCreate => self.op_generator_create(base)?,
            Op::Yield { key, val, dst } => {
                let k = match key {
                    Some(k) => Some(self.read(*k)?),
                    None => None,
                };
                let v = match val {
                    Some(v) => Some(self.read_raw(*v)?),
                    None => None,
                };
                self.op_yield(k, v, *dst, base)?
            }
            Op::YieldRef { key, place, dst } => {
                let k = match key {
                    Some(k) => Some(self.read(*k)?),
                    None => None,
                };
                let r = self.place_make_ref(*place)?;
                self.op_yield(k, Some(Value::Reference(r)), *dst, base)?
            }
            Op::YieldByRefValue {
                key,
                val,
                call,
                dst,
            } => {
                let k = match key {
                    Some(k) => Some(self.read(*k)?),
                    None => None,
                };
                let v = self.read_raw(*val)?;
                self.op_yield_by_ref_value(k, v, *call, *dst, base)?
            }
            Op::YieldFrom { src, dst } => {
                let v = self.read_raw(*src)?;
                self.op_yield_from(v, *dst, base)?
            }
            Op::DeclareFunction(idx) => {
                let f = code.decls.functions.borrow()[*idx as usize].clone();
                self.declare_function(&f)?;
                Flow::Next
            }
            Op::DeclareClass(idx) => {
                let d = code.decls.classes.borrow()[*idx as usize].clone();
                self.declare_class_stmt(&d)?;
                Flow::Next
            }
            Op::DeclareAnonClass { idx, dst } => {
                let d = code.decls.classes.borrow()[*idx as usize].clone();
                let c = self.declare_anon_class(&d)?;
                self.set_tmp(*dst, Value::Str(c.name.clone()));
                Flow::Next
            }
            Op::MakeClosure { idx, dst } => {
                let f = code.decls.functions.borrow()[*idx as usize].clone();
                let c = self.make_closure(&f)?;
                self.set_tmp(*dst, c);
                Flow::Next
            }
            Op::DeclareConst { name, val, attrs } => {
                let n = self.lit_str(*name);
                let v = self.read(*val)?;
                if self.declare_constant(n.clone(), v)? && *attrs != u32::MAX {
                    if let Some(a) = code.decls.const_attributes.borrow().get(*attrs as usize) {
                        self.const_attributes.insert(n, a.clone());
                    }
                }
                Flow::Next
            }
            Op::Clone { a, dst } => {
                let v = self.read(*a)?;
                let r = self.clone_value(v)?;
                self.set_tmp(*dst, r);
                Flow::Next
            }
            Op::FuncGetArgs { dst, skip } => {
                let idx = self.frames.len() - 1;
                let mut args = match crate::builtins::plain_frame_args(&self.frames[idx]) {
                    Some(a) => a,
                    None => self.frame_args(idx),
                };
                if let Some(n) = *skip {
                    args = Vm::frame_args_after(&args, n as usize);
                }
                self.set_dst(*dst, Value::Array(args));
                Flow::Next
            }
            Op::GetType { a, dst } => {
                let v = self.read(*a)?;
                let t = v.legacy_type_name();
                self.set_dst(*dst, Value::Str(ZStr::from(t)));
                Flow::Next
            }
            Op::Exit(a) => {
                let v = self.read(*a)?;
                self.op_exit(v)?;
                return Err(Throw::Exit);
            }
            Op::Throw(a) => {
                let v = self.read(*a)?;
                return Err(self.op_throw(v));
            }
            Op::Catch { classes, cv, next } => {
                let exc = self.frame().pending_exc().cloned();
                let Some(exc) = exc else {
                    *ip = *next as usize;
                    return Ok(None);
                };
                let cls = object::class_of(&exc).clone();
                let mut matched = false;
                for c in classes {
                    if self.catch_class_matches(&cls, *c) {
                        matched = true;
                        break;
                    }
                }
                if matched {
                    if let Some(c) = self.frame_mut().cold_opt_mut() {
                        c.pending_exc = None;
                    }
                    if let Some(cv) = cv {
                        if let Some((r, v)) = self.cv_assign(*cv, Value::Object(exc)) {
                            self.assign_ref_strict(&r, v)?;
                        }
                    }
                } else {
                    *ip = *next as usize;
                }
                Flow::Next
            }
            Op::Rethrow => {
                let exc = self
                    .frame_mut()
                    .cold_opt_mut()
                    .and_then(|c| c.pending_exc.take());
                match exc {
                    Some(e) => return Err(Throw::Exception(e)),
                    None => Flow::Next,
                }
            }
            Op::FastCall { fin, target } => {
                self.frame_mut().fins_mut()[*fin as usize] = FinState::Return(*ip);
                *ip = *target as usize;
                Flow::Next
            }
            Op::FastRet { fin } => {
                let st = std::mem::take(&mut self.frame_mut().fins_mut()[*fin as usize]);
                match st {
                    FinState::Return(ret) => {
                        *ip = ret;
                        Flow::Next
                    }
                    FinState::Exception(e) => return Err(Throw::Exception(e)),
                    FinState::None => Flow::Next,
                }
            }
            Op::DiscardFinally { fin } => {
                self.frame_mut().fins_mut()[*fin as usize] = FinState::None;
                Flow::Next
            }
            Op::BeginSilence { dst } => {
                let old = self.error_reporting;
                self.frame_mut().cold_mut().silence_saved.push(old);
                self.set_tmp(*dst, Value::Int(old));
                // ZEND_BEGIN_SILENCE: fatal errors are never silenced,
                // and an already-silenced mask is left alone.
                if !has_only_fatal_errors(old) {
                    self.error_reporting = old & E_FATAL_ERRORS;
                }
                Flow::Next
            }
            Op::EndSilence { saved } => {
                let v = self.read(*saved)?;
                if let Some(c) = self.frame_mut().cold_opt_mut() {
                    c.silence_saved.pop();
                }
                if let Owned::Int(old) = v.into_owned() {
                    self.error_reporting = silence_restore(self.error_reporting, old);
                }
                Flow::Next
            }
            Op::Include { kind, a, dst } => {
                let v = self.read(*a)?;
                if self.op_include(*kind, v, *dst)? {
                    Flow::Reload
                } else {
                    Flow::Next
                }
            }
            Op::FeFreeOnReturn { iter, loop_at } => {
                if let Err(e) = self.op_fe_free_and_destruct(*iter) {
                    if *loop_at != u32::MAX {
                        self.frame_mut().set_ip(*loop_at as usize + 1);
                    }
                    return Err(e);
                }
                if object::has_pending_destructors() {
                    if let Err(e) = self.run_pending_destructors() {
                        if *loop_at != u32::MAX {
                            self.frame_mut().set_ip(*loop_at as usize + 1);
                        }
                        return Err(e);
                    }
                }
                Flow::Next
            }
            Op::MatchError { subject } => {
                // `GET_OP1_ZVAL_PTR_UNDEF`: an undefined CV is
                // reported as null without a warning.
                let v = match *subject {
                    Operand::Cv(cv) => self.read_cv_defined(cv).unwrap_or(Value::Null),
                    o => self.read(o)?,
                };
                return Err(self.match_error(&v));
            }
            Op::TypeAssertArray { val, msg } => {
                self.op_type_assert_array(*val, *msg)?;
                Flow::Next
            }
            Op::Ticks(n) => {
                self.op_ticks(*n)?;
                Flow::Next
            }
            Op::Diag { level, msg } => {
                let m = self.lit_str(*msg).to_string_lossy();
                self.error(i64::from(*level), &m)?;
                Flow::Next
            }
            Op::ConstDimCheck { obj } => {
                if matches!(self.read(*obj)?.into_owned(), Owned::Object(_)) {
                    return Err(self.const_dim_on_object());
                }
                Flow::Next
            }
            Op::UserOpcode { opcode } => {
                self.run_user_opcode_handler(*opcode);
                Flow::Next
            }
            Op::ConstPropCheck { obj, name, dst } => {
                let n = self.read(*name)?;
                let n = self.to_zstr(&n)?;
                self.set_tmp(*dst, Value::Str(n));
                if let Owned::Object(o) = self.read(*obj)?.into_owned() {
                    if !object::class_of(&o).is_enum() {
                        return Err(self.non_enum_const_prop());
                    }
                }
                Flow::Next
            }
            // The generic forms of specialised ops whose fast path did not
            // apply (the hot pre-match changed nothing).
            Op::Abs { src, dst, to } => {
                let v = self.op_abs_slow(*src)?;
                if let Some(cv) = *to {
                    if let Some(d) = *dst {
                        if !self.store_fetched(d, Some(cv), v.clone()) {
                            self.assign_cv_fast(cv, Operand::Tmp(d), None);
                        }
                    } else if self.cv_store_plain(cv, v.clone()).is_err() {
                        let _ = self.cv_assign(cv, v.clone());
                    }
                } else if let Some(d) = *dst {
                    self.set_tmp(d, v);
                }
                Flow::Next
            }
            Op::AssignOpCv {
                cv,
                op,
                val,
                dst,
                place,
            } => {
                if *op == php_runtime::BinaryOp::Add && self.array_union_cv(*cv, *val, *dst) {
                    return Ok(None);
                }
                let v = self.read(*val)?;
                let r = self.place_assign_op(*place, *op, v)?;
                self.set_dst(*dst, r);
                Flow::Next
            }
            Op::AssignOpDimCv { op, val, place, .. }
            | Op::AssignOpDimsCv { op, val, place, .. } => {
                if let Some(cv) = self.assign_op_undef_dim_cv(*place, *val) {
                    self.place_assign_op_undef_cv(*place, *op, cv)?;
                } else {
                    let v = self.read(*val)?;
                    self.place_assign_op(*place, *op, v)?;
                }
                Flow::Next
            }
            Op::AssertCheck { dst, skip } => {
                let a = crate::builtins::assert_ini(self).0;
                if a != 1 {
                    self.set_tmp(*dst, Value::Bool(true));
                    *ip = *skip as usize;
                }
                Flow::Next
            }
            // `Vm::run` sends only the instructions above here.
            _ => unreachable!("run_cold_op: an instruction Vm::run handles in line"),
        };
        Ok(Some(flow))
    }

    /// `global $name` whose cached slot did not apply
    /// ([`Vm::bind_global_cached`]): the symbol table's slot by name, then
    /// the statement's run-time cache slot filled for the next bind
    /// ([`Vm::fill_global_bind`]).
    #[cold]
    #[inline(never)]
    fn bind_global_slow(&mut self, cv: u32, name: u32) {
        let n = self.lit_str(name);
        let hint = self.global_bind_hint(name);
        let (r, idx) = self.global_ref_lit(&n, hint);
        // Filled before the bind: the old value's release may run a
        // destructor, and with it any code, between the two.
        self.fill_global_bind(name, idx);
        self.cv_bind(cv, Value::Reference(r));
    }

    /// Whether the safe point after an instruction has work to do
    /// (`EG(vm_interrupt)`): one flag says whether destructors, a
    /// collection, a delayed `memory_limit` violation (php-memlimit raises
    /// the flag through its pending hook, see [`crate::interrupt`]) or
    /// interrupt handlers wait. One inline flag test; the work itself is
    /// out of line ([`Vm::safe_point_work`]), where each source is polled
    /// on its own.
    #[inline(always)]
    #[allow(clippy::inline_always)] // the per-instruction test of the dispatch loop
    fn safe_point_due() -> bool {
        crate::interrupt::safe_point_due()
    }

    /// The safe point after an instruction of the current frame that
    /// continues at `ip`: stores `ip` into the frame (the work may report
    /// the current line, run user code or throw from this frame), does the
    /// work, and returns the frame's `ip` to continue at.
    #[cold]
    #[inline(never)]
    fn safe_point(&mut self, ip: usize, op: &Op) -> VmResult<usize> {
        self.frame_mut().set_ip(ip);
        self.safe_point_work(op)?;
        Ok(self.frame().ip())
    }

    /// The work waiting for the end of instruction `op`, in php-src's
    /// order: destructors of released objects, the collector when the root
    /// buffer is full (`gc_possible_root_when_full`), a delayed
    /// `memory_limit` violation (`zend_mm_delayed_error`), then the
    /// interrupt handlers (`zend_interrupt_helper`). Each source is checked
    /// on its own (the flag that led here may be stale); afterwards the
    /// flag is cleared unless a source is still set, also when the work
    /// threw.
    #[cold]
    #[inline(never)]
    fn safe_point_work(&mut self, op: &Op) -> VmResult<()> {
        let r = self.safe_point_checks(defers_oom(op));
        crate::interrupt::resync_safe_point();
        r
    }

    /// [`Vm::safe_point_work`] after an instruction that pushed or popped
    /// a frame (`Flow::Reload`, `Flow::Done`, the fast `DoCall` and
    /// `Return`), which may have freed the instruction with its op array.
    /// None of those instructions [defers](defers_oom) a pending OOM
    /// (`ZEND_VM_ENTER`/`ZEND_VM_LEAVE` are interrupt points), so the
    /// instruction itself is not needed.
    #[cold]
    #[inline(never)]
    fn safe_point_after_leave(&mut self) -> VmResult<()> {
        let r = self.safe_point_checks(false);
        crate::interrupt::resync_safe_point();
        r
    }

    /// The four checks of [`Vm::safe_point_work`]; `defers` is whether
    /// the instruction just run [defers](defers_oom) a pending OOM.
    pub(crate) fn safe_point_checks(&mut self, defers: bool) -> VmResult<()> {
        if crate::interrupt::take_trace_fatal() {
            std::hint::cold_path();
            return Err(Throw::Fatal);
        }
        if object::has_pending_destructors() {
            self.run_pending_destructors()?;
        }
        // Root buffer reached the threshold (`gc_possible_root_when_full`).
        if crate::gc::wants_run() {
            self.gc_safe_point()?;
        }
        // Delayed memory_limit violation (`zend_mm_delayed_error`).
        if php_memlimit::is_pending() {
            self.poll_pending_oom(defers)?;
        }
        self.check_interrupt()
    }

    /// Applies a binary operator.
    pub(crate) fn binary(&mut self, op: BinKind, a: &Value, b: &Value) -> VmResult<Value> {
        let r = match op {
            BinKind::Arith(o) => match (o, a.kind(), b.kind()) {
                (BinaryOp::Add, Kind::Int(x), Kind::Int(y)) => match x.checked_add(*y) {
                    Some(r) => Ok(Value::Int(r)),
                    None => ops::add(a, b, self),
                },
                (BinaryOp::Sub, Kind::Int(x), Kind::Int(y)) => match x.checked_sub(*y) {
                    Some(r) => Ok(Value::Int(r)),
                    None => ops::sub(a, b, self),
                },
                (BinaryOp::Concat, Kind::Str(x), Kind::Str(y)) => {
                    Ok(Value::Str(ZStr::concat_str(x, y)))
                }
                _ => ops::binary_op(o, a, b, self),
            },
            BinKind::Identical => ops::is_identical(a, b).map(Value::Bool),
            BinKind::NotIdentical => ops::is_identical(a, b).map(|r| Value::Bool(!r)),
            BinKind::Equal => match (a.kind(), b.kind()) {
                (Kind::Int(x), Kind::Int(y)) => Ok(Value::Bool(x == y)),
                _ => ops::is_equal(a, b, self).map(Value::Bool),
            },
            BinKind::NotEqual => ops::is_not_equal(a, b, self).map(Value::Bool),
            BinKind::Less => match (a.kind(), b.kind()) {
                (Kind::Int(x), Kind::Int(y)) => Ok(Value::Bool(x < y)),
                _ => ops::is_smaller(a, b, self).map(Value::Bool),
            },
            BinKind::LessEqual => match (a.kind(), b.kind()) {
                (Kind::Int(x), Kind::Int(y)) => Ok(Value::Bool(x <= y)),
                _ => ops::is_smaller_or_equal(a, b, self).map(Value::Bool),
            },
            BinKind::Spaceship => ops::spaceship(a, b, self),
        };
        r.map_err(|e| self.rt_throw(e))
    }

    /// `zend_is_true`.
    pub(crate) fn to_bool(&mut self, v: &Value) -> VmResult<bool> {
        match v.kind() {
            Kind::Bool(b) => Ok(*b),
            Kind::Int(i) => Ok(*i != 0),
            Kind::Undef | Kind::Null => Ok(false),
            _ => v.to_bool(self).map_err(|e| self.rt_throw(e)),
        }
    }

    /// `zval_get_string`.
    pub(crate) fn to_zstr(&mut self, v: &Value) -> VmResult<ZStr> {
        match v.kind() {
            Kind::Str(s) => Ok(s.clone()),
            _ => v.to_zstr(self).map_err(|e| self.rt_throw(e)),
        }
    }

    /// `zval_get_long`.
    pub(crate) fn to_long(&mut self, v: &Value) -> VmResult<i64> {
        match v.kind() {
            Kind::Int(i) => Ok(*i),
            _ => v.to_long(self).map_err(|e| self.rt_throw(e)),
        }
    }

    /// `zval_get_double`.
    pub(crate) fn to_double(&mut self, v: &Value) -> VmResult<f64> {
        match v.kind() {
            Kind::Float(f) => Ok(*f),
            _ => v.to_double(self).map_err(|e| self.rt_throw(e)),
        }
    }

    /// Value copy semantics for assignment: references are unwrapped.
    /// Always inlined: a call passes and returns the `Value` through memory
    /// (`Vm::run`'s `Assign` arm made one in the release build of 4e1c2df8)
    /// for what is a tag test in the common case.
    #[inline(always)]
    #[allow(clippy::inline_always)] // see above
    pub(crate) fn copy_on_assign(&self, v: Value) -> Value {
        match v.kind() {
            Kind::Reference(r) => r.get(),
            _ => v,
        }
    }

    pub(crate) fn cast(&mut self, kind: CastKind, source: Operand, raw: Value) -> VmResult<Value> {
        let (x, reference) = match raw.try_into_ref() {
            Ok(r) => (r.get(), Some(r)),
            Err(other) => (other, None),
        };
        Ok(match kind {
            CastKind::Int => Value::Int(self.to_long(&x)?),
            CastKind::Float => Value::Float(self.to_double(&x)?),
            // A string is its own cast (`zval_get_string` adds a reference);
            // the rope compiler emits this for `"$str"`.
            CastKind::String => match x.kind() {
                Kind::Str(_) => x,
                _ => Value::Str(self.to_zstr(&x)?),
            },
            CastKind::Bool => Value::Bool(self.to_bool(&x)?),
            CastKind::Null => Value::Null,
            CastKind::Array => match x.kind() {
                Kind::Array(_) => x,
                Kind::Object(o) => Value::Array(self.object_to_array(o)?),
                Kind::Undef | Kind::Null => Value::Array(ZArray::new()),
                _ => {
                    let other = x;
                    let other = if matches!(other.kind(), Kind::Float(f) if f.is_nan()) {
                        let held = match source {
                            Operand::Cv(cv) => self.cv_get(cv),
                            _ => reference.map(Value::Reference),
                        };
                        self.warning("unexpected NAN value was coerced to array")?;
                        // Zend wraps the value after the callback, without re-dispatching.
                        match held.and_then(|h| h.try_into_ref().ok()) {
                            Some(r) => r.get(),
                            _ => match source {
                                Operand::Cv(cv) => self.cv_get(cv).unwrap_or(Value::Null).deref(),
                                _ => other,
                            },
                        }
                    } else {
                        other
                    };
                    Value::Array(ZArray::from_values([other]))
                }
            },
            CastKind::Object => match x.kind() {
                Kind::Object(_) => x,
                Kind::Array(a) => self.array_to_object(a)?,
                Kind::Undef | Kind::Null => self.create_std_object_vm()?,
                _ => {
                    let other = x;
                    let o = self.create_std_object_vm()?;
                    let other = if matches!(other.kind(), Kind::Float(f) if f.is_nan()) {
                        let held = match source {
                            Operand::Cv(cv) => self.cv_get(cv),
                            _ => reference.map(Value::Reference),
                        };
                        self.warning("unexpected NAN value was coerced to object")?;
                        match held.and_then(|h| h.try_into_ref().ok()) {
                            Some(r) => r.get(),
                            _ => match source {
                                Operand::Cv(cv) => self.cv_get(cv).unwrap_or(Value::Null).deref(),
                                _ => other,
                            },
                        }
                    } else {
                        other
                    };
                    if let Some(obj) = o.as_object() {
                        self.write_dynamic_prop(obj, ZStr::from("scalar"), other);
                    }
                    o
                }
            },
        })
    }

    fn array_literal_add(&mut self, arr: u32, key: Option<Value>, v: Value) -> VmResult<()> {
        let mut a = std::mem::take(&mut self.frame_mut().slots.tmps_mut()[arr as usize]);
        let res = (|| -> VmResult<()> {
            let KindMut::Array(mut za) = a.kind_mut() else {
                return Ok(());
            };
            match key {
                None => {
                    if za.make_mut().push(v).is_err() {
                        std::hint::cold_path();
                        return Err(self.make_throw(
                            "Error",
                            "Cannot add element to the array as the next element is already occupied",
                        ));
                    }
                }
                Some(k) => {
                    let key = self.array_key(&k, KeyCtx::Literal)?;
                    if let Some(key) = key {
                        za.make_mut().insert(key, v);
                    }
                }
            }
            Ok(())
        })();
        self.frame_mut().slots.tmps_mut()[arr as usize] = a;
        res
    }

    /// `ZEND_FETCH_LIST_W` on a VAR container that is not a reference (a
    /// by-value call result, `Zend/zend_vm_def.h)`: notices and falls back
    /// to `ZEND_FETCH_LIST_R`; the element then becomes a fresh reference.
    #[cold]
    fn list_fetch_ref(&mut self, pid: crate::opcode::PlaceId, dst: Option<u32>) -> VmResult<()> {
        let referenceable = match self.frame().code().places[pid as usize].base {
            crate::opcode::PlaceBase::Value(
                crate::opcode::Operand::Tmp(t) | crate::opcode::Operand::TmpKeep(t),
            ) => self.frame().slots.tmps()[t as usize].is_reference(),
            _ => true,
        };
        if referenceable {
            let r = self.place_make_ref(pid)?;
            if let Some(d) = dst {
                self.set_tmp(d, Value::Reference(r));
            }
            return Ok(());
        }
        self.notice("Attempting to set reference to non referenceable value")?;
        let v = self.place_fetch(pid, crate::opcode::FetchMode::List)?;
        if let Some(d) = dst {
            self.set_tmp(d, Value::Reference(PhpRef::new(v)));
        }
        Ok(())
    }

    /// `zend_ast_add_unpacked_element` (`Zend/zend_ast.c)`: a constant
    /// expression spreads arrays only, never Traversables.
    #[cold]
    #[allow(clippy::needless_pass_by_value)] // the operand value is owned by the caller's read
    fn const_array_unpack(&mut self, arr: u32, src: Value) -> VmResult<()> {
        let src = src.deref();
        if !src.ty_in(php_runtime::tymask::ARRAY) {
            std::hint::cold_path();
            return Err(self.make_throw(
                "Error",
                "Only arrays can be unpacked in constant expression",
            ));
        }
        self.array_unpack(arr, src)
    }

    fn array_unpack(&mut self, arr: u32, src: Value) -> VmResult<()> {
        match src.into_owned() {
            Owned::Array(s) => {
                let mut a = std::mem::take(&mut self.frame_mut().slots.tmps_mut()[arr as usize]);
                let mut occupied = false;
                if let KindMut::Array(mut za) = a.kind_mut() {
                    let t = za.make_mut();
                    for (k, v) in &s {
                        let v = v.deref();
                        match k.kind() {
                            KeyRef::Int(_) => {
                                if t.push(v).is_err() {
                                    occupied = true;
                                    break;
                                }
                            }
                            KeyRef::Str(_) => {
                                t.insert(k.clone(), v);
                            }
                        }
                    }
                }
                self.frame_mut().slots.tmps_mut()[arr as usize] = a;
                if occupied {
                    return Err(self.make_throw(
                        "Error",
                        "Cannot add element to the array as the next element is already occupied",
                    ));
                }
                Ok(())
            }
            Owned::Object(o) if self.instance_of(&o, b"traversable") => {
                // Each element goes into the array as the iterator yields it
                // (`ZEND_ADD_ARRAY_UNPACK`): the array under construction
                // stays in its temporary, so when an exception ends the walk
                // the iterator, then the operand (`o`), then the array with
                // the elements added so far (`cleanup_live_vars`) are
                // released.
                self.iterate_each(&o, &mut |vm: &mut Vm, key: Value, v: Value| {
                    vm.array_unpack_add(arr, key, v)
                })
            }
            other => {
                let other = Value::from(other);
                Err(self.make_throw(
                    "Error",
                    &format!(
                        "Only arrays and Traversables can be unpacked, {} given",
                        crate::typecheck::given_type(&other)
                    ),
                ))
            }
        }
    }

    /// Adds the element `v` with key `k` of an unpacked `Traversable` to the
    /// array being built in temporary `arr` (one step of
    /// `ZEND_ADD_ARRAY_UNPACK`): a string key that is not numeric
    /// (`ZEND_HANDLE_NUMERIC`) is kept, an integer or numeric string key
    /// appends.
    fn array_unpack_add(&mut self, arr: u32, k: Value, v: Value) -> VmResult<()> {
        let key = match k.into_owned() {
            Owned::Int(_) => None,
            Owned::Str(s) => match php_runtime::ArrayKey::from_zstr(&s).into_owned() {
                KeyOwned::Str(s) => Some(php_runtime::ArrayKey::Str(s)),
                KeyOwned::Int(_) => None,
            },
            _ => {
                std::hint::cold_path();
                return Err(self.make_throw(
                    "Error",
                    "Keys must be of type int|string during array unpacking",
                ));
            }
        };
        let Some(KindMut::Array(mut za)) = self
            .frame_mut()
            .slots
            .tmps_mut()
            .get_mut(arr as usize)
            .map(Value::kind_mut)
        else {
            return Ok(());
        };
        let t = za.make_mut();
        match key {
            Some(k) => {
                t.insert(k, v);
            }
            None => {
                if let Err(v) = t.try_push(v) {
                    drop(za);
                    // `zend_cannot_add_element()`, then the element is
                    // released.
                    let e = self.make_throw(
                        "Error",
                        "Cannot add element to the array as the next element is already occupied",
                    );
                    drop(v);
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// `ZEND_THROW` + `zend_throw_exception_object`.
    pub(crate) fn op_throw(&mut self, v: Value) -> Throw {
        match v.into_owned() {
            Owned::Object(o) if self.instance_of(&o, b"throwable") => Throw::Exception(o),
            Owned::Object(_) => self.make_throw(
                "Error",
                "Cannot throw objects that do not implement Throwable",
            ),
            _ => self.make_throw("Error", "Can only throw objects"),
        }
    }

    fn op_exit(&mut self, v: Value) -> VmResult<()> {
        match v.into_owned() {
            Owned::Str(s) => {
                self.echo(s.as_bytes());
            }
            Owned::Int(i) => {
                #[allow(clippy::cast_possible_truncation)]
                let st = i as i32;
                self.exit_status = st;
            }
            Owned::Undef | Owned::Null => {}
            Owned::Bool(b) => {
                self.exit_status = i32::from(b);
            }
            Owned::Float(f) => {
                #[allow(clippy::cast_possible_truncation)]
                let st = f as i32;
                self.exit_status = st;
            }
            other => {
                let other = Value::from(other);
                std::hint::cold_path();
                return Err(self.make_throw(
                    "TypeError",
                    &format!(
                        "exit(): Argument #1 ($status) must be of type string|int, {} given",
                        crate::typecheck::given_type(&other)
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Runs the destructors of objects released since the last check.
    pub(crate) fn run_pending_destructors(&mut self) -> VmResult<()> {
        loop {
            let mut pending = object::take_pending_destructors();
            if pending.is_empty() {
                object::return_pending_buffer(pending);
                return Ok(());
            }
            // `zend_objects_destroy_object`: a destructor runs with the
            // pending exception set aside; a new exception gets the pending
            // one as its innermost `previous`.
            let mut pending_err: Option<Throw> = None;
            for o in pending.drain(..) {
                if let Err(e) = self.call_destructor(&o) {
                    pending_err = Some(match (pending_err.take(), e) {
                        (Some(Throw::Exception(old)), Throw::Exception(new)) => {
                            crate::exceptions::chain_previous(&new, &old);
                            Throw::Exception(new)
                        }
                        (Some(old), Throw::Exception(_)) => old,
                        (_, e) => e,
                    });
                }
                // Freed here unless the destructor stored it somewhere;
                // either way the handles of the objects whose release
                // queued it are free now.
                let h = o.handle();
                drop(o);
                object::release_deferred_handles(h);
            }
            object::return_pending_buffer(pending);
            if let Some(e) = pending_err {
                return Err(e);
            }
        }
    }

    /// Calls `__destruct` on an object.
    pub(crate) fn call_destructor(&mut self, o: &php_runtime::Obj) -> VmResult<()> {
        let cls = object::class_of(o).clone();
        let Some(m) = cls.magic.destruct.clone() else {
            // Native destructor hook without a `__destruct` method.
            if let Some(f) = cls.hooks.as_ref().and_then(|h| h.destruct) {
                return f(self, o);
            }
            return Ok(());
        };
        if m.visibility() != crate::func::flags::PUBLIC && !self.destructor_accessible(&cls, &m)? {
            return Ok(());
        }
        self.call_method(o, &m, Vec::new())?;
        // A native destructor hook also runs after a user `__destruct`
        // (the internal free path of the native parent).
        if let Some(f) = cls.hooks.as_ref().and_then(|h| h.destruct) {
            f(self, o)?;
        }
        Ok(())
    }

    /// The visibility check of `zend_objects_destroy_object` for a
    /// private/protected `__destruct`: while code executes, an inaccessible
    /// destructor throws an `Error`; with nothing executing (request
    /// shutdown) it is skipped with a warning. `Ok(false)` skips the call.
    #[cold]
    fn destructor_accessible(
        &mut self,
        cls: &Rc<crate::class::Class>,
        m: &crate::func::Method,
    ) -> VmResult<bool> {
        let vis = if m.visibility() == crate::func::flags::PRIVATE {
            "private"
        } else {
            "protected"
        };
        if !self.is_executing() {
            self.warning(&format!(
                "Call to {vis} {}::__destruct() from global scope during shutdown ignored",
                cls.name
            ))?;
            return Ok(false);
        }
        let scope = self.scope();
        if self.can_access_method(m, scope.as_ref()) {
            return Ok(true);
        }
        Err(self.make_throw(
            "Error",
            &format!(
                "Call to {vis} {}::__destruct() from {}",
                cls.name,
                scope_display(scope.as_ref())
            ),
        ))
    }

    /// The type of `ZEND_RETURN`: finishes the current frame.
    pub(crate) fn op_return(&mut self, v: Option<Value>, base: usize) -> VmResult<Flow> {
        let v = self.verify_return(v)?;
        self.op_return_raw(Some(v), base)
    }

    pub(crate) fn op_return_raw(&mut self, v: Option<Value>, base: usize) -> VmResult<Flow> {
        let mut v = v.unwrap_or_default();
        let fidx = self.frames.len() - 1;
        self.observer_end_frame(fidx, Some(&v), None);
        if self.frames[fidx].generator().is_some() {
            // The frame leaves in its box, the released frame it took the
            // place of back in its place.
            let spare = self.frames[fidx]
                .generator()
                .and_then(crate::generator::take_spare);
            let frame = self
                .frames
                .pop_boxed(spare, &self.empty_code, &self.empty_vars)
                .expect("frame");
            if let Some(g) = frame.generator() {
                crate::generator::finish_with(g, v);
            }
            drop(frame);
            if fidx <= base {
                return Ok(Flow::Done(Value::Null));
            }
            return Ok(Flow::Reload);
        }
        // `ZEND_RETURN` with no `EX(return_value)` (the caller does not use
        // the result): the value is released here, the callee still the
        // current frame, before `zend_leave_helper` frees its variables.
        let thrown = if fidx > base && self.frames[fidx].ret() == RetTarget::Discard {
            self.release_unused_result(std::mem::take(&mut v))
        } else {
            None
        };
        let is_main = Rc::ptr_eq(self.frames[fidx].vars_store(), &self.globals)
            || self.frames[fidx].kind() == crate::vm::FrameKind::Main;
        if is_main && fidx <= base {
            self.frames[fidx].attach_symbol_table();
            self.frames[fidx].sync_cvs_to_symtab();
        } else if self.frames[fidx].symtab_attached() {
            self.frames[fidx].sync_cvs_to_symtab();
            if let Some(prev) = fidx.checked_sub(1) {
                if self.frames[prev].symtab_attached() {
                    self.frames[prev].sync_from_symbol_table();
                    self.frames[prev].sync_cvs_to_symtab();
                }
            }
        }
        let (ret, by_ref) = {
            let frame = &self.frames[fidx];
            let by_ref = frame
                .ufunc()
                .is_some_and(|u| u.flags & crate::func::flags::RETURN_REF != 0);
            (frame.ret(), by_ref)
        };
        // `zend_leave_helper`: the possible roots of the frame (the
        // caller's `$this` from the frame below), then its release.
        self.frames.release_top_returning(&self.empty_code);
        // An exception from a destructor the release above ran is
        // rethrown in the caller once the frame is left
        // (`zend_leave_helper`'s `zend_rethrow_exception`).
        if let Some(t) = thrown {
            return Err(t);
        }
        let v = if by_ref { v } else { self.copy_on_assign(v) };
        if fidx <= base {
            return Ok(Flow::Done(v));
        }
        if let RetTarget::Tmp(t) = ret {
            self.set_tmp(t, v);
        }
        Ok(Flow::Reload)
    }

    /// The release of a result the caller does not use, in the returning
    /// frame (`ZEND_RETURN`'s `zval_ptr_dtor` of the returned temporary
    /// when `EX(return_value)` is NULL; `ZEND_OBSERVER_FREE_RETVAL` with
    /// an observer): a destructor it queues runs now, with the callee
    /// still in its backtrace. A returned compiled variable arrives here
    /// as a copy, so its value is released with the frame's variables, as
    /// in php-src. Returns what such a destructor threw, for the caller of
    /// the frame (ref: `Zend/zend_vm_def.h` `ZEND_RETURN`).
    #[inline]
    pub(crate) fn release_unused_result(&mut self, v: Value) -> Option<Throw> {
        if v.ty_in(
            php_runtime::tymask::UNDEF
                | php_runtime::tymask::NULL
                | php_runtime::tymask::BOOL
                | php_runtime::tymask::LONG
                | php_runtime::tymask::DOUBLE,
        ) {
            std::mem::forget(v);
            return None;
        }
        v.release();
        if object::has_pending_destructors() {
            self.run_pending_destructors().err()
        } else {
            None
        }
    }

    /// `Fetching properties on non-enums in constant expressions is not
    /// allowed` (`zend_ast_evaluate_ex`, `ZEND_AST_PROP`).
    #[cold]
    fn non_enum_const_prop(&mut self) -> Throw {
        self.make_throw(
            "Error",
            "Fetching properties on non-enums in constant expressions is not allowed",
        )
    }

    /// `Cannot use [] on objects in constant expression`
    /// (`zend_ast_evaluate_ex`, `ZEND_AST_DIM`).
    #[cold]
    fn const_dim_on_object(&mut self) -> Throw {
        self.make_throw("Error", "Cannot use [] on objects in constant expression")
    }

    /// Creates an exception of an internal class and returns the throw.
    pub(crate) fn make_throw(&mut self, class: &str, msg: &str) -> Throw {
        match self.create_exception(class, msg, 0) {
            Ok(o) => Throw::Exception(o),
            Err(t) => t,
        }
    }

    /// Reports an `E_WARNING`.
    #[cold]
    pub(crate) fn warning(&mut self, msg: &str) -> VmResult<()> {
        self.error(i64::from(ErrorLevel::Warning.bits()), msg)
    }

    /// Reports an `E_NOTICE`.
    #[cold]
    pub(crate) fn notice(&mut self, msg: &str) -> VmResult<()> {
        self.error(i64::from(ErrorLevel::Notice.bits()), msg)
    }

    /// Reports an `E_DEPRECATED`.
    #[cold]
    pub(crate) fn deprecated(&mut self, msg: &str) -> VmResult<()> {
        self.error(i64::from(ErrorLevel::Deprecated.bits()), msg)
    }

    /// The current class scope.
    /// Whether the code a builtin was called from is a frame on C's ops
    /// (no old frame of user code runs above them).
    pub(crate) fn caller_on_zend(&self) -> bool {
        !self.current_execute_data.is_null()
            && !self
                .frames
                .iter()
                .skip(self.zend_old_base)
                .any(|f| f.kind() != crate::vm::FrameKind::Builtin)
    }

    /// The scope of a builtin's caller (`zend_get_executed_scope` from the
    /// builtin's own frame): the old frame below it, or the frames on C's
    /// ops.
    pub(crate) fn caller_scope(&self) -> Option<Rc<crate::class::Class>> {
        if let Some(s) = &self.fake_scope {
            return s.clone();
        }
        if self.caller_on_zend() {
            // SAFETY: the chain of live frames on C's ops.
            return unsafe { crate::zend_execute::frame_scope(self, self.current_execute_data) };
        }
        self.frames
            .get(self.frames.len().wrapping_sub(2))
            .and_then(|f| f.scope().cloned())
    }

    /// The called scope of a builtin's caller (`zend_get_called_scope`):
    /// on C's ops its object's class, else its method's class.
    pub(crate) fn caller_called(&self) -> Option<Rc<crate::class::Class>> {
        if self.caller_on_zend() {
            // SAFETY: the chain of live frames on C's ops.
            return unsafe { crate::zend_execute::frame_called(self, self.current_execute_data) };
        }
        self.frames
            .get(self.frames.len().wrapping_sub(2))
            .and_then(|f| f.called().cloned())
    }

    /// `f` run with `EG(fake_scope)` set to `scope` when the innermost
    /// user code is on C's ops; `None` otherwise (the caller then sets the
    /// old frame's scope).
    pub(crate) fn with_zend_fake_scope<T>(
        &mut self,
        scope: Option<Rc<crate::class::Class>>,
        f: impl FnOnce(&mut Vm) -> VmResult<T>,
    ) -> Result<VmResult<T>, impl FnOnce(&mut Vm) -> VmResult<T>> {
        if !self.caller_on_zend() {
            return Err(f);
        }
        let saved = self.fake_scope.replace(scope);
        let r = f(self);
        self.fake_scope = saved;
        Ok(r)
    }

    /// Whether the running builtin was called from code on C's ops.
    #[must_use]
    pub fn caller_is_zend(&self) -> bool {
        self.caller_on_zend()
    }

    /// `zend_get_executed_scope()`: the scope of the innermost user code
    /// (on C's ops or the old ones), `EG(fake_scope)` while set.
    #[must_use]
    pub fn executed_scope(&self) -> Option<Rc<crate::class::Class>> {
        self.scope()
    }

    /// `USED_RET()` of the internal function running when it was called
    /// from code on C's ops: whether the call op's result is used. `None`
    /// when the caller is not C-ops code.
    #[must_use]
    pub fn zend_used_ret(&self) -> Option<bool> {
        let ex = self.current_execute_data;
        if ex.is_null() {
            return None;
        }
        // SAFETY: the chain of live frames on C's ops; a user frame's saved
        // op is its call op.
        unsafe {
            if crate::zend_execute::is_user_code((*ex).func) {
                return None;
            }
            let prev = (*ex).prev_execute_data;
            if prev.is_null() || !crate::zend_execute::is_user_code((*prev).func) {
                return None;
            }
            let op = (*prev).opline.cast::<crate::zend_op::ZendOp>();
            Some((*op).result_type != crate::zend_op::IS_UNUSED)
        }
    }

    /// Whether the innermost user code runs on C's ops (no old frame of
    /// user code above where they began).
    pub(crate) fn zend_on_top(&self) -> bool {
        !self.current_execute_data.is_null()
            && !self
                .frames
                .iter()
                .skip(self.zend_old_base)
                .any(|f| f.kind() != crate::vm::FrameKind::Builtin)
    }

    /// `zend_get_called_scope`: the innermost user frame's called scope
    /// (its object's class, or a static call's class), on C's ops when they
    /// run on top.
    pub(crate) fn called_scope(&self) -> Option<Rc<crate::class::Class>> {
        if self.zend_on_top() {
            // SAFETY: the chain of live frames on C's ops.
            return unsafe { crate::zend_execute::frame_called(self, self.current_execute_data) };
        }
        self.frames
            .iter()
            .rev()
            .find(|f| f.kind() != crate::vm::FrameKind::Builtin)
            .and_then(|f| f.called().cloned())
    }

    pub(crate) fn scope(&self) -> Option<Rc<crate::class::Class>> {
        if let Some(s) = &self.fake_scope {
            return s.clone();
        }
        if self.zend_on_top() {
            // The innermost frame of user code on C's ops: its method's
            // class (`EG(current_execute_data)->func->common.scope`).
            // SAFETY: the chain of live frames on C's ops.
            return unsafe { crate::zend_execute::frame_scope(self, self.current_execute_data) };
        }
        self.frames
            .iter()
            .rev()
            .find(|f| f.kind() != crate::vm::FrameKind::Builtin)
            .and_then(|f| f.scope().cloned())
    }

    /// `ZEND_TYPE_ASSERT` (`Zend/zend_vm_def.h`) for an array parameter: the
    /// operand is read without an undefined-variable warning.
    fn op_type_assert_array(&mut self, val: Operand, msg: u32) -> VmResult<()> {
        let v = if let Operand::Cv(cv) = val {
            self.read_cv_defined(cv).unwrap_or(Value::Null)
        } else {
            self.read_raw(val)?
        };
        if v.ty_in(php_runtime::tymask::ARRAY) {
            return Ok(());
        }
        Err(self.type_assert_error(&v, msg))
    }

    #[cold]
    #[inline(never)]
    fn type_assert_error(&mut self, v: &Value, msg: u32) -> Throw {
        let prefix = self.lit_str(msg);
        let m = format!(
            "{}, {} given",
            prefix.to_string_lossy(),
            crate::typecheck::given_type(v)
        );
        self.make_throw("TypeError", &m)
    }
}

/// Releases the old value of a variable slot that holds no possible GC
/// root (no array, object or reference: `gc::possible_root` would ignore
/// it), with the release inline ([`Value::release_opt`]): an empty slot or
/// a scalar costs the tag test, never the out-of-line `drop_in_place`.
#[inline(always)]
#[allow(clippy::inline_always)] // a call would defeat the point
fn discard_unrooted(old: Option<Value>) {
    Value::release_opt(old);
}

/// Releases the old value of a variable slot (`i_zval_ptr_dtor` /
/// `zval_ptr_dtor` of a variable): an array, object or reference may
/// become a GC possible root ([`crate::gc::possible_root`], out of line);
/// anything else is released at once by [`discard_unrooted`].
#[inline(always)]
#[allow(clippy::inline_always)] // the common case is an empty or scalar slot
fn release_slot_value(old: Option<Value>) {
    if old.as_ref().is_some_and(|v| {
        v.ty_in(
            php_runtime::tymask::ARRAY
                | php_runtime::tymask::OBJECT
                | php_runtime::tymask::REFERENCE,
        )
    }) {
        release_rooted(old);
    } else {
        discard_unrooted(old);
    }
}

/// [`release_rooted`] of an object a caller took out of its slot: a
/// possible GC root while other handles remain, then the release (the
/// free, or a queued destructor, when it was the last).
#[inline(never)]
fn release_object(old: php_runtime::Obj) {
    crate::gc::possible_root_obj(&old);
    drop(old);
}

/// [`release_slot_value`] of an array, object or reference.
#[inline(never)]
pub(super) fn release_rooted(old: Option<Value>) {
    if let Some(old) = old {
        crate::gc::release_rooted_value(old);
    }
}

/// A compiled variable read as the value of an assignment to a place
/// ([`Vm::read_cv_op_data`]).
pub(crate) enum CvOpData {
    /// The (dereferenced) value.
    Value(Value),
    /// A reference to null, false or an array, possibly a container of the
    /// place: read by the walk ([`Vm::place_assign_cv_ref`]).
    Deferred,
    /// Undefined.
    Undefined,
}

/// How a key is used (affects error messages).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyCtx {
    /// Array literal.
    Literal,
    /// Read access.
    Read,
    /// Write access.
    Write,
    /// isset/empty.
    Isset,
    /// unset.
    Unset,
}

/// `E_FATAL_ERRORS` (`Zend/zend_errors.h`): `E_ERROR | E_CORE_ERROR |
/// E_COMPILE_ERROR | E_USER_ERROR | E_RECOVERABLE_ERROR | E_PARSE`.
pub(crate) const E_FATAL_ERRORS: i64 = 1 | 16 | 64 | 256 | 4096 | 4;

/// `E_HAS_ONLY_FATAL_ERRORS(mask)` (`Zend/zend_errors.h`).
pub(crate) const fn has_only_fatal_errors(mask: i64) -> bool {
    mask & !E_FATAL_ERRORS == 0
}

/// The mask after leaving an `@` whose saved mask is `old`
/// (`ZEND_END_SILENCE` / `ZEND_LIVE_SILENCE` cleanup): restored only when the
/// silenced expression did not set a non-silenced mask of its own.
pub(crate) const fn silence_restore(current: i64, old: i64) -> i64 {
    if has_only_fatal_errors(current) && !has_only_fatal_errors(old) {
        old
    } else {
        current
    }
}

/// "scope X" / "global scope" for messages.
pub(crate) fn scope_display(scope: Option<&Rc<crate::class::Class>>) -> String {
    match scope {
        Some(c) => format!("scope {}", c.name.to_string_lossy()),
        None => "global scope".to_string(),
    }
}

/// "Undefined variable $x" — or "Undefined global variable $x" for the
/// auto-globals, which php-src fetches with `ZEND_FETCH_GLOBAL_LOCK`.
pub(crate) fn undefined_var_msg(name: &impl std::fmt::Display) -> String {
    let n = name.to_string();
    let global = matches!(
        n.as_str(),
        "_GET" | "_POST" | "_COOKIE" | "_SERVER" | "_ENV" | "_REQUEST" | "_FILES" | "_SESSION"
    );
    format!(
        "Undefined {}variable ${n}",
        if global { "global " } else { "" }
    )
}

thread_local! {
    /// Where the pending `memory_limit` violation was first seen
    /// (`EG(delayed_oom).filename`/`lineno`, recorded by
    /// `zend_mm_delayed_verror` at allocation time): the fatal is reported
    /// there even when it is raised at a later interrupt point.
    static OOM_SITE: std::cell::RefCell<Option<(ZStr, u32)>> =
        const { std::cell::RefCell::new(None) };
}

/// Whether a pending OOM may wait past this instruction. php-src only acts
/// on `EG(vm_interrupt)` at interrupt points (`ZEND_VM_ENTER`, taken jumps,
/// after internal calls: `ZEND_VM_FCALL_INTERRUPT_CHECK`), so the plain
/// data instructions after the allocation that crossed the limit still run
/// (`oom_after_main_script.phpt` prints "Done" before the fatal), and so
/// does the setup of a call: the fatal of an argument's allocation names
/// the called function in its backtrace (GHSA-8mjj-2r7p-4hg2).
fn defers_oom(op: &Op) -> bool {
    matches!(
        op,
        Op::Nop
            | Op::Move { .. }
            | Op::Bin { .. }
            | Op::Unary { .. }
            | Op::Cast { .. }
            | Op::Rope { .. }
            | Op::InitArray { .. }
            | Op::ArrayAdd { .. }
            | Op::AssignCv { .. }
            | Op::Assign { .. }
            | Op::AssignOp { .. }
            | Op::BinAssignCv { .. }
            | Op::AssignOpCv { .. }
            | Op::AssignOpDimCv { .. }
            | Op::AssignDimCv { .. }
            | Op::AssignDimsCv { .. }
            | Op::AssignOpDimsCv { .. }
            | Op::AssignStaticProp { .. }
            | Op::AssignOpStaticProp { .. }
            | Op::AssignObjProp { .. }
            | Op::AssignObjPropDim { .. }
            | Op::AssignOpObjProp { .. }
            | Op::AssignOpObjPropDim { .. }
            | Op::ConcatCv { .. }
            | Op::Abs { .. }
            | Op::Echo(_)
            | Op::Free(_)
            | Op::InitFCall { .. }
            | Op::InitDynCall { .. }
            | Op::InitMethodCall { .. }
            | Op::InitStaticCall { .. }
            | Op::InitUserCall { .. }
            | Op::Send { .. }
            | Op::SendNamed { .. }
            | Op::SendUser { .. }
            | Op::SendArray { .. }
    )
}

impl Vm {
    /// The per-instruction check of a pending `memory_limit` violation:
    /// raises it unless the instruction just run [defers](defers_oom) it (`defers`), in which case only
    /// the location is remembered.
    #[cold]
    #[inline(never)]
    fn poll_pending_oom(&mut self, defers: bool) -> VmResult<()> {
        if defers {
            if OOM_SITE.with(|s| s.borrow().is_none()) {
                let site = self.current_location();
                OOM_SITE.with(|s| *s.borrow_mut() = Some(site));
            }
            return Ok(());
        }
        self.raise_pending_oom()
    }

    /// Raises a recorded `memory_limit` violation as PHP's fatal error
    /// (`zend_handle_delayed_oom`), at the location it was first seen.
    #[cold]
    pub(crate) fn raise_pending_oom(&mut self) -> VmResult<()> {
        let site = OOM_SITE.with(|s| s.borrow_mut().take());
        if let Some(over) = php_memlimit::take() {
            let (file, line) = site.unwrap_or_else(|| self.current_location());
            // `php_error_cb` (main/main.c) while the memory-limit error is
            // reported: the output buffers are discarded, unless a handler
            // is running, so the message reaches the SAPI and the buffered
            // output is neither printed nor copied again.
            self.reporting_oom = true;
            if self.output.status() & php_support::output::status::LOCKED == 0 {
                php_support::output::discard_all(self);
            }
            let r = self.error_at(crate::errors::level::ERROR, &over.to_string(), &file, line);
            self.reporting_oom = false;
            self.trampoline_entry = None;
            r?;
        }
        Ok(())
    }

    /// Forgets a pending violation and its location (start of request
    /// shutdown: `EG(delayed_oom).state = ZEND_OOM_STATE_NONE`).
    pub(crate) fn clear_pending_oom() {
        php_memlimit::clear();
        OOM_SITE.with(|s| *s.borrow_mut() = None);
    }
}

/// `ZEND_HAS_OOM()`: a delayed `memory_limit` fatal is pending. Builtins
/// that loop over script-sized input check it to stop early (the VM raises
/// the fatal right after the call returns).
#[must_use]
#[inline]
pub fn oom_pending() -> bool {
    php_memlimit::is_pending()
}

/// A fallible allocation of `bytes` (`safe_femalloc(..., fallible)`):
/// `false` when it would exceed `memory_limit`, in which case the violation
/// is recorded and the caller returns without allocating (`RETURN_OOM()`).
#[must_use]
pub fn try_reserve_memory(bytes: usize) -> bool {
    php_memlimit::try_reserve(bytes).is_ok()
}

thread_local! {
    /// The calling thread's stack as `(high, size)`, when its host already
    /// knows it ([`set_thread_stack_hint`]).
    static THREAD_STACK_HINT: std::cell::Cell<Option<(usize, usize)>> =
        const { std::cell::Cell::new(None) };
}

/// Tells the VM the bounds of the calling thread's stack, `high` being the
/// end of the mapping and `size` what `pthread_getattr_np` would report, so
/// the first stack check does not probe them (`pthread_getattr_np` reads and
/// parses `/proc/self/maps`: about 0.3 M instructions). Only for a host that
/// has just read the stack mapping itself.
pub fn set_thread_stack_hint(high: usize, size: usize) {
    THREAD_STACK_HINT.with(|c| c.set(Some((high, size))));
}

/// `zend_call_stack_get_linux` (`Zend/zend_call_stack.c`): returns the
/// current OS thread's `(stack_base_high_addr, stack_size)` via
/// `pthread_getattr_np` + `pthread_attr_getstack` (clamped by
/// `RLIMIT_STACK` when smaller).
#[cfg(target_os = "linux")]
fn os_thread_stack() -> Option<(usize, usize)> {
    if let Some(known) = THREAD_STACK_HINT.with(std::cell::Cell::get) {
        return Some(known);
    }
    // SAFETY: POSIX pthread_getattr_np / pthread_attr_getstack / getrlimit
    // read the current thread's stack bounds into stack-local out-params.
    unsafe {
        let mut attr: libc::pthread_attr_t = std::mem::zeroed();
        if libc::pthread_getattr_np(libc::pthread_self(), &raw mut attr) != 0 {
            return None;
        }
        let mut addr: *mut libc::c_void = std::ptr::null_mut();
        let mut size: libc::size_t = 0;
        let rc = libc::pthread_attr_getstack(&raw const attr, &raw mut addr, &raw mut size);
        libc::pthread_attr_destroy(&raw mut attr);
        if rc != 0 || addr.is_null() || size == 0 {
            return None;
        }
        let mut rlim: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_STACK, &raw mut rlim) == 0
            && rlim.rlim_cur != libc::RLIM_INFINITY
            && rlim.rlim_cur > 0
        {
            let rlim_sz = usize::try_from(rlim.rlim_cur).unwrap_or(usize::MAX);
            if rlim_sz < size {
                size = rlim_sz;
            }
        }
        let high = (addr as usize).saturating_add(size);
        Some((high, size))
    }
}

#[cfg(not(target_os = "linux"))]
fn os_thread_stack() -> Option<(usize, usize)> {
    None
}

impl Vm {
    /// Default `zend.reserved_stack_size` when configured as 0
    /// (`OnUpdateReservedStackSize`: `ZEND_ALLOCA_MAX_SIZE + 16K`).
    pub(crate) const DEFAULT_RESERVED_STACK: usize = 48 << 10;

    /// The OS thread's stack bounds, cached after the first
    /// [`os_thread_stack`] call: `pthread_getattr_np` reads
    /// `/proc/self/maps` (~20 syscalls, ~100us) and the bounds of the
    /// thread the VM runs on never change.
    pub(crate) fn cached_os_thread_stack(&self) -> Option<(usize, usize)> {
        if let Some(t) = self.os_thread_stack.get() {
            Some(t)
        } else {
            let t = os_thread_stack();
            self.os_thread_stack.set(t);
            t
        }
    }

    /// Usable call stack budget in bytes (`zend.max_allowed_stack_size -
    /// zend.reserved_stack_size`), or `None` when `zend.max_allowed_stack_size`
    /// is negative (`-1`, unlimited). Matches `Zend/zend_call_stack.c`.
    #[must_use]
    pub fn call_stack_usable_size(&self) -> Option<usize> {
        let (max, reserved) = self.stack_size_inis();
        if max < 0 {
            std::hint::cold_path();
            return None;
        }
        let reserved = match reserved {
            r if r <= 0 => Self::DEFAULT_RESERVED_STACK,
            r => usize::try_from(r).unwrap_or(usize::MAX),
        };
        let stack_size = if max == 0 {
            self.cached_os_thread_stack()
                .map_or(self.native_stack_size.max(8 << 20), |(_, sz)| sz)
        } else {
            usize::try_from(max).unwrap_or(usize::MAX)
        };
        Some(stack_size.saturating_sub(reserved))
    }

    /// Whether the native stack used since the first execution exceeds the
    /// usable budget (`zend.max_allowed_stack_size` minus
    /// `zend.reserved_stack_size`, or the thread's stack minus a safety
    /// margin for the interpreter's own frames).
    /// Extensions may use this check without raising the VM's stack error.
    #[inline]
    pub fn native_stack_exhausted(&mut self) -> bool {
        let marker = 0u8;
        let here = std::ptr::addr_of!(marker) as usize;
        // The steady state, tested in line (a nested execution per callback
        // call): the base is known and not below this frame, and the
        // budget is worked out for the stack's size.
        if let Some((size, budget)) = self.stack_budget {
            if size == self.native_stack_size
                && self.native_stack_base != 0
                && here <= self.native_stack_base
            {
                return self.native_stack_base - here > budget;
            }
        }
        self.native_stack_exhausted_slow(here)
    }

    /// Whether this nested execution is as deep as one that overflowed this
    /// native stack in the request (`Vm::stack_overflow_mark`).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a test per nested execution
    pub(crate) fn past_stack_overflow_mark(&self) -> bool {
        self.stack_overflow_mark
            .is_some_and(|(d, b)| self.depth >= d && b == self.native_stack_base)
    }

    /// [`Vm::native_stack_exhausted`] for `here`, the address of a local of
    /// the caller, when the base or the budget is yet to be worked out.
    #[inline(never)]
    #[cold]
    fn native_stack_exhausted_slow(&mut self, here: usize) -> bool {
        if self.native_stack_base == 0 {
            if let Some((high, sz)) = os_thread_stack() {
                // Only adopt the OS thread stack base when `here` is actually
                // inside the main/OS thread stack (not on a fiber coroutine
                // stack whose address range lies outside it).
                if here <= high && high.saturating_sub(here) <= sz {
                    self.native_stack_base = high;
                    if self.native_stack_size == (8 << 20) || self.native_stack_size == 0 {
                        self.native_stack_size = sz;
                    }
                } else {
                    self.native_stack_base = here;
                    return false;
                }
            } else {
                self.native_stack_base = here;
                return false;
            }
        } else if here > self.native_stack_base {
            self.native_stack_base = here;
            return false;
        }
        let used = self.native_stack_base - here;
        // The budget depends on the INIs (read once) and the stack's size
        // only: worked out once per size, not at every nested execution.
        let budget = match self.stack_budget {
            Some((size, budget)) if size == self.native_stack_size => budget,
            _ => {
                let budget = self.native_stack_budget();
                self.stack_budget = Some((self.native_stack_size, budget));
                budget
            }
        };
        used > budget
    }

    /// The native stack bytes [`Vm::native_stack_exhausted`] allows
    /// (`usize::MAX` for `zend.max_allowed_stack_size=-1`: no limit).
    #[cold]
    fn native_stack_budget(&mut self) -> usize {
        // Both INIs are INI_SYSTEM: read them once. A reservation of 0 is
        // php-src's default of 48 KiB (`OnUpdateReservedStackSize`:
        // `ZEND_ALLOCA_MAX_SIZE + 16K`).
        let (max, reserved) = if let Some(t) = self.stack_limit_ini {
            t
        } else {
            let reserved = match self.ini.get_long("zend.reserved_stack_size") {
                r if r <= 0 => Self::DEFAULT_RESERVED_STACK,
                r => usize::try_from(r).unwrap_or(usize::MAX),
            };
            let t = (self.ini.get_long("zend.max_allowed_stack_size"), reserved);
            self.stack_limit_ini = Some(t);
            t
        };
        if max < 0 {
            return usize::MAX;
        }
        // The real thread stack must never be smashed, whatever the INI says.
        let hard = self
            .native_stack_size
            .saturating_sub((self.native_stack_size / 8).max(256 << 10));
        let budget = if max > 0 {
            // `zend.max_allowed_stack_size` is sized for php-src's frames;
            // the interpreter's are ~4x larger (same scale as fiber stacks).
            usize::try_from(max)
                .unwrap_or(usize::MAX)
                .saturating_sub(reserved)
                .saturating_mul(crate::fiber::STACK_SCALE)
        } else {
            hard.saturating_sub(reserved)
        };
        budget.min(hard)
    }

    /// Declares the native stack size of the thread running the VM (the
    /// CLI's large VM stack); the default assumes 8 MiB.
    pub fn set_native_stack_size(&mut self, bytes: usize) {
        self.native_stack_size = bytes;
    }
}

/// `cleanup_unfinished_calls` + `ZEND_LIVE_NEW`: the object of a `new`
/// whose constructor call an exception abandons before it was made is
/// never destructed (`zend_object_store_ctor_failed`).
#[cold]
pub(crate) fn ctor_failed_unfinished(calls: &[crate::vm::PendingCall]) {
    for c in calls {
        if c.is_ctor {
            if let Some(t) = &c.this {
                let d = object::data(t);
                d.flags.set(d.flags.get() | object::oflags::DESTRUCTED);
            }
        }
    }
}

impl Vm {
    /// `return $cv;` of an undefined CV in a function with a checked return
    /// type: php-src's `ZEND_VERIFY_RETURN_TYPE` reads the CV first (one
    /// "Undefined variable" warning) and `ZEND_RETURN` reads it again (a
    /// second one) when null passes the type. Returns the value to return
    /// when the second read must not happen (null fails the type, so the
    /// check throws before `ZEND_RETURN`); `None` when the ordinary read
    /// follows.
    #[cold]
    #[inline(never)]
    fn return_undefined_typed_cv(&mut self, cv: u32) -> VmResult<Option<Value>> {
        let f = self.frame();
        let defined = f
            .slots
            .cvs()
            .get(cv as usize)
            .and_then(CvSlot::get)
            .is_some();
        let Some(uf) = f.ufunc() else {
            return Ok(None);
        };
        if defined || uf.flags & crate::func::flags::GENERATOR != 0 {
            return Ok(None);
        }
        let Some(rt) = uf.return_type.as_ref() else {
            return Ok(None);
        };
        if rt.is_mixed() {
            return Ok(None);
        }
        let accepts_null = crate::call::accepts_without_coercion(rt.mask, &Value::Null);
        let v = self.read(Operand::Cv(cv))?;
        Ok((!accepts_null).then_some(v))
    }
}

#[cfg(test)]
mod leave_tests {
    use super::defers_oom;
    use crate::opcode::{Op, Operand};

    /// The instructions that push or pop a frame (`Flow::Reload`,
    /// `Flow::Done`, the fast `DoCall`/`Return` arms) run their safe point
    /// as `Vm::safe_point_after_leave`, which assumes none of them defers
    /// a pending OOM.
    #[test]
    fn frame_changing_instructions_do_not_defer_oom() {
        let ops = [
            Op::DoCall { dst: None },
            Op::DoCall { dst: Some(0) },
            Op::Return {
                val: Operand::Unused,
            },
            Op::Return {
                val: Operand::Tmp(0),
            },
            Op::ReturnByRefValue {
                val: Operand::Cv(0),
            },
            Op::GeneratorCreate,
            Op::Yield {
                key: None,
                val: None,
                dst: None,
            },
            Op::YieldFrom {
                src: Operand::Tmp(0),
                dst: None,
            },
        ];
        for op in &ops {
            assert!(!defers_oom(op), "{op:?}");
        }
        // Plain data instructions do defer it (`oom_after_main_script.phpt`).
        assert!(defers_oom(&Op::Nop));
    }
}

/// Which `ArrayAccess` method [`Vm::array_access_target`] looks for.
#[derive(Clone, Copy)]
enum AaFn {
    Get,
    Set,
    Exists,
}
