// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Tape instructions for the frame-local scalar ops the numeric families of
//! [`super`] leave out.
//!
//! See the "Families" section of [`super`] for the contract of a handler
//! and of [`lower`].

use super::{
    cv_off, cv_slot, frame_st, is_scalar, lit_off, num, rel, src, tmp_off, tmp_slot, Br, Inst, St,
    TOp, KC, KI, KT, SLOT_SHIFT,
};
use super::{Num, KL};
use crate::exec::hot;
use crate::exec::spec::plain_truth;
use crate::opcode::{BinKind, CastKind, ClassSpec, ForeachKind, Op, OpArray, Operand, UnKind};
use crate::vm::Frame;
use php_runtime::{BinaryOp, Value};
use php_runtime::{Kind, Owned};
use std::rc::Rc;

/// The operators of [`num_bin_tmp`], by their code in an instruction's `e`:
/// those of `Op::Bin` the numeric families of [`super`] leave out, for
/// which `exec::num_bin` decides the plain number cases.
const NUM_OPS: [BinKind; 14] = [
    BinKind::Arith(BinaryOp::Div),
    BinKind::Arith(BinaryOp::Mod),
    BinKind::Arith(BinaryOp::ShiftLeft),
    BinKind::Arith(BinaryOp::ShiftRight),
    BinKind::Arith(BinaryOp::BitOr),
    BinKind::Arith(BinaryOp::BitAnd),
    BinKind::Arith(BinaryOp::BitXor),
    BinKind::Less,
    BinKind::LessEqual,
    BinKind::Equal,
    BinKind::NotEqual,
    BinKind::Identical,
    BinKind::NotIdentical,
    BinKind::Spaceship,
];

/// The index of `op` in [`NUM_OPS`] (a `match`: the search through the
/// derived `PartialEq` cost ~290 instructions per lowered op).
fn num_op_index(op: BinKind) -> Option<usize> {
    let i = match op {
        BinKind::Arith(BinaryOp::Div) => 0,
        BinKind::Arith(BinaryOp::Mod) => 1,
        BinKind::Arith(BinaryOp::ShiftLeft) => 2,
        BinKind::Arith(BinaryOp::ShiftRight) => 3,
        BinKind::Arith(BinaryOp::BitOr) => 4,
        BinKind::Arith(BinaryOp::BitAnd) => 5,
        BinKind::Arith(BinaryOp::BitXor) => 6,
        BinKind::Less => 7,
        BinKind::LessEqual => 8,
        BinKind::Equal => 9,
        BinKind::NotEqual => 10,
        BinKind::Identical => 11,
        BinKind::NotIdentical => 12,
        BinKind::Spaceship => 13,
        _ => return None,
    };
    debug_assert_eq!(NUM_OPS.get(i), Some(&op));
    Some(i)
}

/// The specialised instruction of the op at `i` when this family has one.
#[allow(clippy::too_many_lines)] // one arm per op, like the other families' `lower`
pub(super) fn lower(code: &OpArray, i: usize) -> Option<Inst> {
    if let Some(inst) = lower_eq_lit(code, i) {
        return Some(inst);
    }
    let plain = Inst::plain;
    Some(match *code.ops.get(i)? {
        Op::Nop => plain(TOp::Nop),
        Op::JmpZ(Operand::Cv(cv), target) => Inst {
            a: cv_off(code, cv)?,
            c: rel(code, i, target)?,
            ..plain(TOp::JmpZC)
        },
        Op::JmpNz(Operand::Cv(cv), target) => Inst {
            a: cv_off(code, cv)?,
            c: rel(code, i, target)?,
            ..plain(TOp::JmpNzC)
        },
        Op::Unary { .. } | Op::JmpZEx { .. } | Op::JmpNzEx { .. } => return lower_bool(code, i),
        // A jump on a literal (`while (1)`, `while (true)` whose test stands
        // at the loop's end): taken always, a plain jump, or never, nothing.
        Op::JmpZ(Operand::Lit(l), target) | Op::JmpNz(Operand::Lit(l), target) => {
            let truth = plain_truth(code.literals.get(l as usize)?)?;
            if truth == matches!(code.ops.get(i)?, Op::JmpNz(..)) {
                Inst {
                    c: rel(code, i, target)?,
                    ..plain(TOp::Jmp)
                }
            } else {
                plain(TOp::Nop)
            }
        }
        // `$cv = <string or array literal>`, result unused
        // (`ZEND_ASSIGN_SPEC_CV_CONST`): the numeric arms of
        // `super::lower_numeric` take the scalar literals.
        Op::AssignCv {
            cv,
            val: Operand::Lit(l),
            dst: None,
        } => {
            if !(code.literals.get(l as usize)?)
                .ty_in(php_runtime::tymask::STRING | php_runtime::tymask::ARRAY)
            {
                return None;
            }
            Inst {
                a: cv_off(code, cv)?,
                b: lit_off(l)?,
                ..plain(TOp::AssignLitC)
            }
        }
        // `$cv = val` whose value is used (`$j += ($i = $j)`, `$a = $b =
        // 0`): the source's kind in `k` (as `TOp::MoveT`'s), the result
        // temporary in `c`.
        Op::AssignCv {
            cv,
            val,
            dst: Some(dst),
        } => {
            let (k, b) = match val {
                Operand::Cv(s) => (MOVE_CV, cv_off(code, s)?),
                Operand::Tmp(t) => (MOVE_TMP, tmp_off(code, t)?),
                Operand::Lit(l) => {
                    if !is_scalar(code.literals.get(l as usize)?) {
                        return None;
                    }
                    (MOVE_LIT, lit_off(l)?)
                }
                _ => return None,
            };
            Inst {
                k,
                a: cv_off(code, cv)?,
                b,
                c: tmp_off(code, dst)?,
                ..plain(TOp::AssignR)
            }
        }
        // `$cv = a op b` (the `Bin` and the `AssignCv` after it): the
        // variable is in `d`.
        // (and its form fused with the `CmpJmp` after it: see `lower_numeric`)
        Op::BinAssignCv { op, a, b, cv, .. } | Op::BinAssignCvCmpJmp { op, a, b, cv, .. } => {
            let e = num_op_index(op)?;
            let (ka, fa) = src(code, a)?;
            let (kb, fb) = src(code, b)?;
            Inst {
                k: (ka << 4) | kb,
                e: u8::try_from(e).ok()?,
                a: fa,
                b: fb,
                d: cv_off(code, cv)?,
                ..plain(TOp::NumBinC)
            }
        }
        // `$cv op= val`, result unused.
        Op::AssignOpCv {
            cv,
            op,
            val,
            dst: None,
            ..
        }
        | Op::AssignOpCvCmpJmp { cv, op, val, .. } => {
            let e = num_op_index(BinKind::Arith(op))?;
            let (kb, fb) = src(code, val)?;
            Inst {
                k: (KC << 4) | kb,
                e: u8::try_from(e).ok()?,
                a: cv_off(code, cv)?,
                b: fb,
                ..plain(TOp::NumAssignOpC)
            }
        }
        // `abs($x)`, which the compiler folded from its `InitFCall`, `Send`
        // and `DoCall` into one op covering the op slot after it. The
        // result goes to its temporary (or nowhere, when it is unused);
        // an `AssignCv` folded behind it (`to`) then runs as its own
        // instruction and moves it, which is what the generic op does
        // when it cannot store into the variable directly. The form with
        // a folded variable and no temporary stays the generic op's.
        Op::Abs { src: from, dst, to } => {
            if dst.is_none() && to.is_some() {
                return None;
            }
            let (ka, fa) = src(code, from)?;
            Inst {
                k: ka,
                a: fa,
                c: match dst {
                    Some(d) => tmp_off(code, d)?,
                    None => NO_TMP,
                },
                ..plain(TOp::AbsN)
            }
        }
        Op::Bin { op, a, b, dst } => {
            let e = num_op_index(op)?;
            let (ka, fa) = src(code, a)?;
            let (kb, fb) = src(code, b)?;
            Inst {
                k: (ka << 4) | kb,
                e: u8::try_from(e).ok()?,
                a: fa,
                b: fb,
                c: tmp_off(code, dst)?,
                ..plain(TOp::NumBinT)
            }
        }
        // `ZEND_QM_ASSIGN`: a value into a temporary (a ternary's arms, the
        // right side of `?:` and `??`). The source's kind is in `k`.
        Op::Move { src: from, dst } => {
            let (k, a) = match from {
                Operand::Cv(cv) => (MOVE_CV, cv_off(code, cv)?),
                Operand::Tmp(t) => (MOVE_TMP, tmp_off(code, t)?),
                Operand::TmpKeep(t) => (MOVE_KEEP, tmp_off(code, t)?),
                Operand::Lit(l) => {
                    if (code.literals.get(l as usize)?).ty_in(php_runtime::tymask::REFERENCE) {
                        return None;
                    }
                    (MOVE_LIT, lit_off(l)?)
                }
                Operand::Unused => (MOVE_NULL, 0),
            };
            Inst {
                k,
                a,
                c: tmp_off(code, dst)?,
                ..plain(TOp::MoveT)
            }
        }
        // `$cv ?: ...` and `$cv ?? ...`: the result temporary is in `b`.
        // `match` with a jump table (`ZEND_MATCH`): the table's address
        // in `p` (it lives in the op array, as the tape does), the
        // subject's kind in `k` (`EQ_CV`, `EQ_KEEP`, or `MATCH_LIT`) and
        // offset in `a`, the op's index in `d`. Every target is checked
        // to be inside the tape. (The one jumping row without its target
        // in `c`: no JIT region takes it, and a loop closes with no
        // `match`.)
        Op::Match { subject, ref table } => {
            for to in table.labels() {
                rel(code, i, to)?;
            }
            let (k, a) = match subject {
                Operand::Cv(cv) => (EQ_CV, cv_off(code, cv)?),
                Operand::TmpKeep(t) => (EQ_KEEP, tmp_off(code, t)?),
                Operand::Lit(l) => {
                    if (code.literals.get(l as usize)?).ty_in(php_runtime::tymask::REFERENCE) {
                        return None;
                    }
                    (MATCH_LIT, lit_off(l)?)
                }
                _ => return None,
            };
            Inst {
                k,
                a,
                d: u32::try_from(i).ok()?,
                p: std::ptr::from_ref::<crate::opcode::MatchTable>(&**table) as usize,
                ..plain(TOp::MatchJ)
            }
        }
        // `TMP ?: ...` (`ZEND_JMP_SET_SPEC_TMP`: a call's result, an
        // element): the result temporary in `b`.
        Op::JmpSet {
            a: Operand::Tmp(t),
            dst,
            target,
        } => Inst {
            a: tmp_off(code, t)?,
            b: tmp_off(code, dst)?,
            c: rel(code, i, target)?,
            ..plain(TOp::JmpSetT)
        },
        // `ZEND_FREE` of a temporary (an expression statement's unused
        // value: `$a['k'];`).
        Op::Free(Operand::Tmp(t)) => Inst {
            a: tmp_off(code, t)?,
            ..plain(TOp::FreeT)
        },
        // `clone $cv` of a plain object ([`clone_cv`]); anything else
        // goes to the VM as before (`run_vm_op`).
        Op::Clone {
            a: Operand::Cv(cv),
            dst,
        } => Inst {
            a: cv_off(code, cv)?,
            b: tmp_off(code, dst)?,
            ..plain(TOp::CloneC)
        },
        Op::JmpSet {
            a: Operand::Cv(cv),
            dst,
            target,
        } => Inst {
            a: cv_off(code, cv)?,
            b: tmp_off(code, dst)?,
            c: rel(code, i, target)?,
            ..plain(TOp::JmpSetC)
        },
        Op::Coalesce {
            a: Operand::Cv(cv),
            dst,
            target,
        } => Inst {
            a: cv_off(code, cv)?,
            b: tmp_off(code, dst)?,
            c: rel(code, i, target)?,
            ..plain(TOp::CoalesceC)
        },
        // `TMP ?? ...` (an element or a property read for `??`, a call's
        // result): the temporary in `a`.
        Op::Coalesce {
            a: Operand::Tmp(t),
            dst,
            target,
        } => Inst {
            a: tmp_off(code, t)?,
            b: tmp_off(code, dst)?,
            c: rel(code, i, target)?,
            ..plain(TOp::CoalesceT)
        },
        // `is_*()` / `instanceof` / `count()` of a value that is not a
        // variable (a variable's `is_*()` and `count()` are `strs`'
        // rows), `foreach` over an array and the release of its
        // iterator: rows of their own instead of `hot::step_ext`'s
        // second dispatch. The op stays at `d`; its handler reads it
        // there.
        Op::TypeCheck { a, .. } | Op::Count { a, .. } if !matches!(a, Operand::Cv(_)) => {
            let op = if matches!(code.ops.get(i)?, Op::TypeCheck { .. }) {
                TOp::TypeCheckX
            } else {
                TOp::CountX
            };
            Inst {
                d: u32::try_from(i).ok()?,
                ..plain(op)
            }
        }
        Op::InstanceOf {
            class:
                ClassSpec::Named(_) | ClassSpec::SelfClass | ClassSpec::Static | ClassSpec::Parent,
            ..
        } => Inst {
            d: u32::try_from(i).ok()?,
            ..plain(TOp::InstanceOfX)
        },
        // The subject variable and the iterator kept in the instruction
        // (`k` = 1) when the subject is a variable, so that `fe_reset` does
        // not read them back out of the op.
        Op::FeReset {
            kind: ForeachKind::Value,
            end,
            subject,
            iter,
            ..
        } => {
            let (k, a) = match subject {
                Operand::Cv(cv) => (1, cv),
                _ => (0, 0),
            };
            Inst {
                k,
                a,
                b: iter,
                c: rel(code, i, end)?,
                d: u32::try_from(i).ok()?,
                ..plain(TOp::FeResetA)
            }
        }
        Op::FeFree { iter } => Inst {
            a: iter,
            d: u32::try_from(i).ok()?,
            ..plain(TOp::FeFreeA)
        },
        // `func_num_args()` with its result used (`ZEND_FUNC_NUM_ARGS`;
        // unused, it is no code in a compiled loop: the `Ext` row).
        Op::FuncNumArgs { dst: Some(d) } if d < code.num_tmps => Inst {
            b: d,
            ..plain(TOp::FuncNumArgsT)
        },
        // The `FE_FREE` before a `return` inside a `foreach` of an array.
        Op::FeFreeOnReturn { .. } => Inst {
            d: u32::try_from(i).ok()?,
            ..plain(TOp::FeFreeRetA)
        },
        // `ZEND_FETCH_CONSTANT` of a global name (a constant `define()`d
        // at run time: one known at compile time is a literal) on its
        // run-time cache hit; the `To` form jumps (`c`) past its folded
        // `AssignCv` when the value went into that op's variable `d`.
        Op::FetchConst {
            name,
            fallback: None,
            dst,
        } if (name as usize) < code.literals.len() && dst < code.num_tmps => Inst {
            a: name,
            b: dst,
            ..plain(TOp::ConstT)
        },
        Op::FetchConstTo {
            name,
            fallback: None,
            dst,
            to,
        } if (name as usize) < code.literals.len()
            && dst < code.num_tmps
            && (to as usize) < code.cv_names.len() =>
        {
            Inst {
                a: name,
                b: dst,
                c: rel(code, i, u32::try_from(i + 2).ok()?)?,
                d: to,
                ..plain(TOp::ConstTo)
            }
        }
        // `(int)`, `(float)`, `(bool)`, `(array)` (`(string)` is the
        // `dims` family's `CastStrT`, or `hot::step_ext`'s).
        Op::Cast {
            kind: kind @ (CastKind::Int | CastKind::Float | CastKind::Bool | CastKind::Array),
            a,
            dst,
        } => {
            let (ka, ia) = match a {
                Operand::Cv(c) if (c as usize) < code.cv_names.len() => (0, c),
                Operand::Tmp(t) if t < code.num_tmps => (1, t),
                Operand::TmpKeep(t) if t < code.num_tmps => (2, t),
                Operand::Lit(l) if (l as usize) < code.literals.len() => (3, l),
                _ => return None,
            };
            if dst >= code.num_tmps {
                return None;
            }
            Inst {
                a: ia,
                b: dst,
                k: ka,
                e: match kind {
                    CastKind::Int => 0,
                    CastKind::Float => 1,
                    CastKind::Bool => 2,
                    _ => 3,
                },
                ..plain(TOp::CastX)
            }
        }
        _ => return None,
    })
}

/// `Op::TypeCheck` (`ZEND_TYPE_CHECK`: `is_array($x['k'])`, `is_string(f())`)
/// of the op at `inst.d`, as `hot::step_ext` runs it (`hot::type_check_in`:
/// a value read without a diagnostic). `false`, nothing changed, for the
/// generic op.
///
/// # Safety
/// `inst` is an instruction [`lower`] built for `frame`, the current frame.
#[inline(never)]
pub(super) unsafe fn type_check(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    // A handle of its own on the op array: the op and the literals are
    // read from it while the frame is borrowed mutably.
    let code = Rc::clone(f.code());
    let Some(&Op::TypeCheck { a, mask, dst }) = code.ops.get(inst.d as usize) else {
        std::hint::cold_path();
        return false;
    };
    let Some(r) = hot::type_check_in(f, &code.literals, a, mask) else {
        std::hint::cold_path();
        return false;
    };
    hot::set_dst_in(f, dst, Value::Bool(r));
    true
}

/// `Op::Count` (`ZEND_COUNT` of an array that is not a variable) of the op
/// at `inst.d`, as [`type_check`] (`hot::count_in`).
///
/// # Safety
/// As [`type_check`].
#[inline(never)]
pub(super) unsafe fn count(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    let code = Rc::clone(f.code());
    let Some(&Op::Count { a, dst, .. }) = code.ops.get(inst.d as usize) else {
        return false;
    };
    let Some(n) = hot::count_in(f, &code.literals, a) else {
        return false;
    };
    hot::set_dst_in(f, dst, Value::Int(n));
    true
}

/// `Op::InstanceOf` of a named class (`ZEND_INSTANCEOF` on a run-time
/// cache hit: `hot::instanceof_in`) of the op at `inst.d`, as
/// [`type_check`].
///
/// # Safety
/// As [`type_check`].
#[inline(never)]
pub(super) unsafe fn instance_of(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    // The commonest form, `$cv instanceof C` of an object of `C` itself
    // (`instanceof_function`'s `instance_ce == ce`), without a handle on
    // the op array or on the class. The operands are copied out of the op,
    // so its borrow ends here.
    let Some(&Op::InstanceOf {
        a: Operand::Cv(cv),
        class: ClassSpec::Named(lit),
        dst,
    }) = f.code().ops.get(inst.d as usize)
    else {
        // SAFETY: the caller's contract.
        return unsafe { instance_of_any(frame, inst) };
    };
    if !f.symtab_attached() && is_cached_class(f, cv, lit) {
        hot::set_tmp_in(f, dst, Value::Bool(true));
        return true;
    }
    // SAFETY: the caller's contract.
    unsafe { instance_of_any(frame, inst) }
}

/// Whether compiled variable `cv` of frame `f` holds an object (directly)
/// whose class is the one class literal `lit`'s cache entry names. A
/// pointer compare, without upgrading the entry: the object's own handle
/// keeps its class alive, and a live `Weak` keeps the class's block from
/// being reused, so an equal address is that class (a dangling entry,
/// `Weak::new()`, has an address no class has).
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // the hit of `instance_of`
fn is_cached_class(f: &Frame, cv: u32, lit: u32) -> bool {
    let Some(Kind::Object(o)) = f
        .slots
        .cvs()
        .get(cv as usize)
        .and_then(crate::vm::CvSlot::get)
        .map(Value::kind)
    else {
        return false;
    };
    let class = Rc::as_ptr(crate::object::class_of(o));
    f.code().class_cache.try_borrow().is_ok_and(|cache| {
        cache
            .get(lit as usize)
            .is_some_and(|named| std::ptr::eq(named.as_ptr(), class))
    })
}

/// [`instance_of`] of any other operand or class (`hot::instanceof_in`):
/// a subclass or an interface, a reference, a temporary or a literal.
///
/// # Safety
/// As [`type_check`].
#[inline(never)]
unsafe fn instance_of_any(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    let code = Rc::clone(f.code());
    let Some(Op::InstanceOf { a, class, dst }) = code.ops.get(inst.d as usize) else {
        return false;
    };
    let (a, dst) = (*a, *dst);
    let Some(r) = hot::instanceof_in(f, &code.literals, a, class) else {
        return false;
    };
    hot::set_tmp_in(f, dst, Value::Bool(r));
    true
}

/// `Op::FeReset` by value of an array (`ZEND_FE_RESET_R`:
/// `hot::fe_reset_array_in`) of the op at `inst.d`: falls through into the
/// loop, or jumps to its end (`c`) for an empty array. `Decline`, nothing
/// changed, for the generic op (objects, warnings, generators).
///
/// # Safety
/// As [`type_check`].
#[inline(never)]
pub(super) unsafe fn fe_reset(frame: *mut Frame, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    // The commonest subject, an array in a plain variable of a frame
    // without a symbol table, without the handle of the op array the
    // general path takes and without its call. The operands are copied
    // out of the op, so its borrow ends here.
    // (The subject variable and the iterator, from the instruction:
    // `lower` sets `k` when the subject is a variable.)
    if inst.k != 1 {
        // SAFETY: the caller's contract, passed on.
        return unsafe { fe_reset_any(frame, inst) };
    }
    let (cv, iter) = (inst.a, inst.b);
    if f.symtab_attached() {
        // SAFETY: as above.
        return unsafe { fe_reset_any(frame, inst) };
    }
    let (slots, iters) = f.slots_iters_mut();
    let Some(slot) = iters.get_mut(iter as usize) else {
        std::hint::cold_path();
        return Br::Decline;
    };
    if slot.is_some() {
        // An occupied iterator: the generic op.
        std::hint::cold_path();
        return Br::Decline;
    }
    let Some(Kind::Array(a)) = slots
        .cvs()
        .get(cv as usize)
        .and_then(crate::vm::CvSlot::get)
        .map(Value::kind)
    else {
        // SAFETY: as above.
        return unsafe { fe_reset_any(frame, inst) };
    };
    if a.is_empty() {
        // `ZEND_FE_RESET_R` of an empty array: straight past the loop,
        // nothing kept.
        return Br::Jump;
    }
    let old = slot.replace(crate::vm::ForeachIter::Array {
        arr: a.clone(),
        pos: 0,
    });
    // The slot held nothing (matched above, and nothing has touched it
    // since): there is nothing to release.
    debug_assert!(old.is_none());
    std::mem::forget(old);
    Br::Fall
}

/// [`fe_reset`] of the other subjects: a variable behind a reference, a
/// literal, a temporary, a frame with a symbol table
/// (`hot::fe_reset_array_in`).
///
/// # Safety
/// As [`type_check`].
#[inline(never)]
unsafe fn fe_reset_any(frame: *mut Frame, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    let code = Rc::clone(f.code());
    let Some(&Op::FeReset {
        subject,
        kind: ForeachKind::Value,
        iter,
        ..
    }) = code.ops.get(inst.d as usize)
    else {
        std::hint::cold_path();
        return Br::Decline;
    };
    match hot::fe_reset_array_in(f, &code.literals, subject, iter) {
        Some(true) => Br::Fall,
        Some(false) => Br::Jump,
        None => {
            std::hint::cold_path();
            Br::Decline
        }
    }
}

/// `Op::Cast` to int, float, bool or array (`spec::cast_in`): the operand's
/// kind in `k` (variable, consumed temporary, kept temporary, literal) and
/// index in `a`, the result temporary in `b`, the kind of cast in `e`.
/// Releases a consumed operand, so it polls.
///
/// # Safety
/// As [`type_check`].
#[inline(never)]
pub(super) unsafe fn cast(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    let a = match inst.k {
        0 => Operand::Cv(inst.a),
        1 => Operand::Tmp(inst.a),
        2 => Operand::TmpKeep(inst.a),
        _ => Operand::Lit(inst.a),
    };
    let kind = match inst.e {
        0 => CastKind::Int,
        1 => CastKind::Float,
        2 => CastKind::Bool,
        _ => CastKind::Array,
    };
    crate::exec::spec::cast_in(f, kind, a, inst.b)
}

/// `Op::FeFree` of an array iterator (`ZEND_FE_FREE`:
/// `hot::fe_free_array_in`) of the op at `inst.d`.
///
/// # Safety
/// As [`type_check`].
#[inline(never)]
pub(super) unsafe fn fe_free(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    // (The iterator, from the instruction: `lower` copies it there.)
    let iter = inst.a;
    // `hot::fe_free_array_in` with the array's handle released by itself:
    // the iterator moved out whole went through the general drop of every
    // kind of iterator, a call and a jump table (29 instructions).
    let Some(slot) = f.iters_mut().get_mut(iter as usize) else {
        return false;
    };
    match slot {
        Some(crate::vm::ForeachIter::Array { .. }) => {
            if let Some(crate::vm::ForeachIter::Array { arr, .. }) = slot.take() {
                drop(arr);
            }
            true
        }
        None => true,
        Some(_) => false,
    }
}

/// `Op::FeFreeOnReturn` of an array iterator ([`TOp::FeFreeRetA`], the op
/// at `inst.d`; `hot::step_ext`'s arm): the iterator released as
/// [`fe_free`] releases it. The generic op runs the destructors the
/// release queued at once, so this declines when some were pending
/// already (nothing changed), and when the release queued any (the
/// iterator gone: `hot::step_ext`, then the generic op, find nothing to
/// free and run them, as `hot::step_ext`'s own arm does).
///
/// # Safety
/// As [`type_check`].
#[inline(never)]
pub(super) unsafe fn fe_free_on_return(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    let Some(&Op::FeFreeOnReturn { iter, .. }) = f.code().ops.get(inst.d as usize) else {
        std::hint::cold_path();
        return false;
    };
    if crate::object::has_pending_destructors() {
        std::hint::cold_path();
        return false;
    }
    let Some(slot) = f.iters_mut().get_mut(iter as usize) else {
        std::hint::cold_path();
        return false;
    };
    match slot {
        Some(crate::vm::ForeachIter::Array { .. }) => {
            if let Some(crate::vm::ForeachIter::Array { arr, .. }) = slot.take() {
                drop(arr);
            }
        }
        None => {}
        Some(_) => {
            std::hint::cold_path();
            return false;
        }
    }
    !crate::object::has_pending_destructors()
}

/// `ZEND_FUNC_NUM_ARGS` ([`TOp::FuncNumArgsT`]): the frame's argument
/// count into temporary `inst.b`.
///
/// # Safety
/// As [`type_check`].
#[inline(never)]
pub(super) unsafe fn func_num_args(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    let n = i64::try_from(f.num_args()).unwrap_or(i64::MAX);
    hot::set_tmp_in(f, inst.b, Value::Int(n));
    true
}

/// [`TOp::ConstT`]: the cached value of the constant named by literal
/// `inst.a` into temporary `inst.b` (`spec::fetch_const_in`, the hit
/// `hot::step_ext` takes). Declines on a miss, having changed nothing.
///
/// # Safety
/// As [`type_check`].
#[inline(never)]
pub(super) unsafe fn fetch_const(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    crate::exec::spec::fetch_const_in(f, inst.a, inst.b, None).is_some()
}

/// [`TOp::ConstTo`]: as [`fetch_const`], into the folded `AssignCv`'s
/// variable `inst.d` when that holds nothing to release (the jump past
/// it), else into the temporary (falling through to the `AssignCv`).
///
/// # Safety
/// As [`type_check`].
#[inline(never)]
pub(super) unsafe fn fetch_const_to(frame: *mut Frame, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    match crate::exec::spec::fetch_const_in(f, inst.a, inst.b, Some(inst.d)) {
        Some(true) => Br::Jump,
        Some(false) => Br::Fall,
        None => {
            std::hint::cold_path();
            Br::Decline
        }
    }
}

/// The boolean ops of [`lower`]: `&&`/`||` as values, `!` and `(bool)`.
fn lower_bool(code: &OpArray, i: usize) -> Option<Inst> {
    let plain = Inst::plain;
    Some(match *code.ops.get(i)? {
        // `&&` / `||` as a value (`ZEND_JMPZ_EX`, `ZEND_JMPNZ_EX`): the
        // result temporary's offset in `d`.
        Op::JmpZEx { a, dst, target } | Op::JmpNzEx { a, dst, target } => {
            let z = matches!(code.ops[i], Op::JmpZEx { .. });
            let (a, op) = match a {
                Operand::Cv(cv) => (
                    cv_off(code, cv)?,
                    if z { TOp::JmpZExC } else { TOp::JmpNzExC },
                ),
                Operand::Tmp(t) => (
                    tmp_off(code, t)?,
                    if z { TOp::JmpZExT } else { TOp::JmpNzExT },
                ),
                _ => return None,
            };
            Inst {
                a,
                c: rel(code, i, target)?,
                d: tmp_off(code, dst)?,
                ..plain(op)
            }
        }
        // `if (!$cv)`: the negation of a variable and the jump on it
        // after it (`ZEND_BOOL_NOT` + `ZEND_JMPZ`/`ZEND_JMPNZ` of its
        // result, which nothing else reads), as one jump on the variable;
        // a jump to the second op still runs that op alone.
        Op::Unary {
            op: UnKind::Not,
            a: Operand::Cv(cv),
            dst,
        } => match *code.ops.get(i + 1)? {
            Op::JmpZ(Operand::Tmp(t), target) if t == dst => Inst {
                a: cv_off(code, cv)?,
                c: rel(code, i, target)?,
                ..plain(TOp::NotJmpZC)
            },
            Op::JmpNz(Operand::Tmp(t), target) if t == dst => Inst {
                a: cv_off(code, cv)?,
                c: rel(code, i, target)?,
                ..plain(TOp::NotJmpNzC)
            },
            _ => Inst {
                a: cv_off(code, cv)?,
                d: tmp_off(code, dst)?,
                e: 1,
                ..plain(TOp::UnaryC)
            },
        },
        // `!a` and `(bool) a` (`ZEND_BOOL_NOT`, `ZEND_BOOL`) into a
        // temporary: `e` is 1 for the negation.
        Op::Unary {
            op: op @ (UnKind::Not | UnKind::Bool),
            a,
            dst,
        } => {
            let (a, top) = match a {
                Operand::Tmp(t) => (tmp_off(code, t)?, TOp::UnaryT),
                Operand::Cv(cv) => (cv_off(code, cv)?, TOp::UnaryC),
                _ => return None,
            };
            Inst {
                a,
                d: tmp_off(code, dst)?,
                e: u8::from(op == UnKind::Not),
                ..plain(top)
            }
        }
        _ => return None,
    })
}

/// The source of a [`TOp::MoveT`] instruction (its `k`): a compiled
/// variable.
pub(super) const MOVE_CV: u8 = 0;
/// A temporary, consumed.
pub(super) const MOVE_TMP: u8 = 1;
/// A temporary, kept.
pub(super) const MOVE_KEEP: u8 = 2;
/// A literal.
pub(super) const MOVE_LIT: u8 = 3;
/// No operand: null.
pub(super) const MOVE_NULL: u8 = 4;

/// A copy of `v` (`ZVAL_COPY`): a scalar's bits, any other value's
/// reference count raised (out of line).
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
fn copy_of(v: &Value) -> Value {
    if v.is_undef() {
        Value::Null
    } else {
        v.clone()
    }
}

/// `Op::Move` (`ZEND_QM_ASSIGN`), as `hot::move_in` runs it: a copy of a
/// literal, a defined compiled variable or a kept temporary, or the value
/// of a consumed temporary (left null), into the result temporary.
/// Declines an undefined variable (the generic op warns), a reference
/// (dereferenced by `hot::step`) and a result temporary holding a value to
/// release.
///
/// # Safety
/// `inst` is an instruction [`lower`] built for `frame`, the current frame.
#[inline(never)]
#[allow(clippy::cast_ptr_alignment)] // a slot offset from a slot vector's base
pub(super) unsafe extern "C" fn move_tmp(frame: *mut crate::vm::Frame, inst: *const Inst) -> bool {
    // SAFETY: the caller's contract: a row of the frame's tape.
    let inst = unsafe { &*inst };
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // By raw pointer: the destination may be the source temporary.
    // SAFETY: `c` is a validated temporary offset.
    let dst = unsafe { st.tmps.add(inst.c as usize).cast::<Value>() };
    // SAFETY: `dst` points at a live temporary.
    if !is_scalar(unsafe { &*dst }) {
        std::hint::cold_path();
        return false;
    }
    let v = match inst.k {
        // SAFETY: `a` is a validated variable offset.
        MOVE_CV => match unsafe { &*cv_slot(st, inst.a) }
            .as_opt()
            .map(|v| (v, v.kind()))
        {
            None | Some((_, Kind::Reference(_))) => {
                std::hint::cold_path();
                return false;
            }
            Some((v, _)) => copy_of(v),
        },
        MOVE_TMP | MOVE_KEEP => {
            // SAFETY: `a` is a validated temporary offset.
            let from = unsafe { st.tmps.add(inst.a as usize).cast::<Value>() };
            // SAFETY: `from` points at a live temporary.
            if (unsafe { &*from }).ty_in(php_runtime::tymask::REFERENCE) {
                std::hint::cold_path();
                return false;
            }
            if inst.k == MOVE_TMP {
                // SAFETY: as above; the temporary is left null (consumed).
                unsafe { std::ptr::replace(from, Value::Null) }
            } else {
                // SAFETY: as above.
                copy_of(unsafe { &*from })
            }
        }
        // SAFETY: `a` is a validated literal offset (not a reference:
        // `lower`).
        MOVE_LIT => copy_of(unsafe { &*st.lits.add(inst.a as usize).cast::<Value>() }),
        _ => Value::Null,
    };
    // SAFETY: the destination holds a scalar (tested above; a consumed
    // source that is the destination itself was replaced by null): nothing
    // to drop.
    unsafe { std::ptr::write(dst, v) };
    true
}

/// `Op::AssignCv` with a used result (`ZEND_ASSIGN` whose result is not
/// `IS_UNUSED`), as `hot::assign_cv_in` runs it, when nothing is released:
/// the value (a compiled variable's, a consumed temporary's or a literal's)
/// is a scalar, and so are what the variable and the result temporary
/// hold (the variable may be undefined). The value's 16 bytes go to both.
/// Declines anything else, nothing changed: `hot::step` then runs the op.
///
/// # Safety
/// As [`move_tmp`].
#[inline(never)]
#[allow(clippy::cast_ptr_alignment)] // a slot offset from a slot vector's base
pub(super) unsafe fn assign_res(frame: *mut crate::vm::Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // By raw pointers: the source may be the variable itself (`$a = $a`)
    // or the result temporary.
    // SAFETY: `a` is a validated variable offset, `c` a temporary's.
    let (cv, res) = unsafe {
        (
            st.cvs.add(inst.a as usize).cast::<Value>(),
            st.tmps.add(inst.c as usize).cast::<Value>(),
        )
    };
    // SAFETY: both point at live slots; these shared references end with
    // the checks, before anything writes through the pointers.
    let (cur, old) = unsafe { (&*cv, &*res) };
    if cur.is_refcounted() || !is_scalar(old) {
        std::hint::cold_path();
        return false;
    }
    let from: *mut Value = match inst.k {
        // SAFETY: `b` is a validated variable offset; a defined variable's
        // slot is its value.
        MOVE_CV => {
            if let Some(v) = unsafe { &mut *cv_slot(st, inst.b) }.as_opt_mut() {
                v
            } else {
                std::hint::cold_path();
                return false;
            }
        }
        // SAFETY: `b` is a validated temporary offset.
        MOVE_TMP => unsafe { st.tmps.add(inst.b as usize).cast::<Value>() },
        // SAFETY: `b` is a validated literal offset (a scalar: `lower`);
        // it is only read.
        _ => unsafe { st.lits.add(inst.b as usize).cast::<Value>().cast_mut() },
    };
    // SAFETY: `from` points at a live value.
    if !is_scalar(unsafe { &*from }) {
        std::hint::cold_path();
        return false;
    }
    // SAFETY: a scalar's bits are its copy, and the three slots hold
    // scalars (or the variable nothing): nothing to drop. A consumed
    // temporary is left null before the result, which may be the same
    // slot, is written.
    unsafe {
        let (v, copy) = (std::ptr::read(from), std::ptr::read(from));
        if inst.k == MOVE_TMP {
            std::ptr::write(from, Value::Null);
        }
        std::ptr::write(res, copy);
        std::ptr::write(cv, v);
    }
    true
}

/// `Op::JmpSet` (`ZEND_JMP_SET_SPEC_CV`, `$cv ?: ...`), as
/// `hot::jmp_set_in` runs it: a truthy value is copied into the result
/// temporary (`b`) and the jump taken; a falsy one falls through. Declines
/// an undefined variable, a value whose truth needs a conversion (a
/// reference, an object, a NaN) and a result temporary holding a value to
/// release.
///
/// # Safety
/// As [`move_tmp`].
#[inline(never)]
pub(super) unsafe fn jmp_set_cv(frame: *mut crate::vm::Frame, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: `a` is a validated variable offset.
    let Some(v) = (unsafe { &*cv_slot(st, inst.a) }).as_opt() else {
        std::hint::cold_path();
        return Br::Decline;
    };
    match plain_truth(v) {
        None => {
            std::hint::cold_path();
            Br::Decline
        }
        Some(false) => Br::Fall,
        Some(true) => {
            // SAFETY: `b` is a validated temporary offset.
            let dst = unsafe { tmp_slot(st, inst.b) };
            if !is_scalar(dst) {
                std::hint::cold_path();
                return Br::Decline;
            }
            // A scalar has nothing to drop.
            std::mem::forget(std::mem::replace(dst, copy_of(v)));
            Br::Jump
        }
    }
}

/// `Op::JmpSet` of a temporary (`ZEND_JMP_SET_SPEC_TMP`, `TMP ?: ...`):
/// a truthy value moves into the result temporary (`b`) and the jump is
/// taken; a falsy one (a scalar, `""`, `"0"`, an empty array: nothing
/// whose release runs user code) is released and execution falls
/// through, as `FREE_OP1` does. Declines a reference, a value whose truth
/// needs a conversion (an object whose class casts itself, a NaN) and a
/// result temporary holding a value to release, nothing changed.
///
/// # Safety
/// As [`move_tmp`].
#[inline(never)]
#[allow(clippy::cast_ptr_alignment)] // a slot offset from a slot vector's base
pub(super) unsafe fn jmp_set_tmp(frame: *mut Frame, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // By raw pointers: the result may be the tested temporary itself.
    // SAFETY: `a` and `b` are validated temporary offsets.
    let (from, dst) = unsafe {
        (
            st.tmps.add(inst.a as usize).cast::<Value>(),
            st.tmps.add(inst.b as usize).cast::<Value>(),
        )
    };
    // SAFETY: `from` points at a live temporary.
    let Some(truth) = plain_truth(unsafe { &*from }) else {
        std::hint::cold_path();
        return Br::Decline;
    };
    if truth {
        if from != dst {
            // SAFETY: `dst` points at a live temporary, another slot.
            if !is_scalar(unsafe { &*dst }) {
                std::hint::cold_path();
                return Br::Decline;
            }
            // SAFETY: the value moves from one live slot to another, which
            // holds a scalar (nothing to drop); the source is left null,
            // consumed.
            unsafe { std::ptr::write(dst, std::ptr::replace(from, Value::Null)) };
        }
        Br::Jump
    } else {
        // SAFETY: `from` points at a live temporary; a falsy value's
        // release frees at most a string or an empty array.
        unsafe { *from = Value::Null };
        Br::Fall
    }
}

/// The subject kind of a [`TOp::MatchJ`] row (`k`) that is a literal.
const MATCH_LIT: u8 = 3;

/// `Op::Match` (`ZEND_MATCH`, and `ZEND_SWITCH_LONG` / `_STRING` for a
/// `switch` table: another type to the next row): the jump the op's table
/// gives the subject (an int or a string by its key, anything else to the
/// default arm), as
/// the byte offset of its target from this row ([`super::rel`] checked
/// every target at lowering). 0, nothing changed, for an undefined
/// variable (the generic op warns) and a reference (dereferenced there).
///
/// # Safety
/// As [`move_tmp`]; `inst` is a [`TOp::MatchJ`] row, whose `p` is the
/// address of its op's table in the frame's op array.
#[inline(never)]
#[allow(clippy::cast_ptr_alignment, clippy::cast_possible_wrap)] // a slot offset from a slot vector's base; a tape offset fits
pub(super) unsafe fn match_jump(frame: *mut Frame, inst: &Inst) -> isize {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    let v: &Value = match inst.k {
        // SAFETY: `a` is a validated variable offset.
        EQ_CV => match unsafe { &*cv_slot(st, inst.a) }.as_opt() {
            Some(v) => v,
            None => return 0,
        },
        // SAFETY: `a` is a validated temporary offset.
        EQ_KEEP => unsafe { tmp_slot(st, inst.a) },
        // SAFETY: `a` is a validated literal offset; it is only read.
        _ => unsafe { &*st.lits.add(inst.a as usize).cast::<Value>() },
    };
    if v.ty_in(php_runtime::tymask::REFERENCE) {
        return 0;
    }
    // SAFETY: the caller's contract: the table lives in the op array the
    // frame runs, which outlives the frame's run of its tape.
    let table = unsafe { &*(inst.p as *const crate::opcode::MatchTable) };
    let to = if table.switch {
        // A `switch` table: another type goes on to the next row, the
        // statement's `case` comparisons.
        match table.switch_target(v) {
            Some(to) => to,
            None => return std::mem::size_of::<Inst>() as isize,
        }
    } else {
        table.target(v)
    };
    (to as isize - inst.d as isize) * std::mem::size_of::<Inst>() as isize
}

/// `Op::Free` of a temporary (`ZEND_FREE`: `zval_ptr_dtor_nogc`), as
/// `hot::step_ext` runs it: a scalar, a string or an object is released
/// (the last handle of an object frees it, or queues its destructor for
/// the poll after the row), and so is an array another handle shares (the
/// release drops a count). Declines an array this is the last handle of
/// (the generic op's).
///
/// # Safety
/// As [`move_tmp`].
#[inline(never)]
pub(super) unsafe fn free_tmp(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: `a` is a validated temporary offset.
    let slot = unsafe { tmp_slot(st, inst.a) };
    let plain = match slot.kind() {
        Kind::Undef | Kind::Null | Kind::Bool(_) | Kind::Int(_) | Kind::Float(_) | Kind::Str(_) => {
            true
        }
        Kind::Array(a) => a.refcount() >= 2,
        // `zval_ptr_dtor_nogc` buffers no root: the release is the
        // object's own (`OBJ_RELEASE`).
        Kind::Object(_) => true,
        _ => false,
    };
    if plain {
        *slot = Value::Null;
    }
    plain
}

/// `clone $cv` of a variable holding an object [`crate::props::clone_plain_raw`]
/// handles (a class with no readonly property, which would need the VM
/// to forget the clone's reinitialization markers): the clone into the
/// temporary at `b`. Declines, nothing changed, for anything else
/// (`run_vm_op` then tries [`crate::vm::Vm::clone_cv_plain`], and the
/// generic op after it) and for a temporary holding a value to release.
///
/// # Safety
/// As [`move_tmp`]; `inst` is a [`TOp::CloneC`] row.
#[inline(never)]
pub(super) unsafe fn clone_cv(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: `a` is a validated variable offset.
    let Some(Kind::Object(o)) = (unsafe { &*cv_slot(st, inst.a) }).as_opt().map(Value::kind) else {
        std::hint::cold_path();
        return false;
    };
    // SAFETY: `b` is a validated temporary offset.
    let dst = unsafe { tmp_slot(st, inst.b) };
    if !is_scalar(dst) {
        std::hint::cold_path();
        return false;
    }
    if crate::props::has_readonly_prop(&crate::object::data(o).class) {
        std::hint::cold_path();
        return false;
    }
    let Some(n) = crate::props::clone_plain_raw(o) else {
        std::hint::cold_path();
        return false;
    };
    // A scalar has nothing to drop.
    std::mem::forget(std::mem::replace(dst, Value::Object(n)));
    true
}

/// The truth of a consumed temporary holding a string, an array or an
/// object, which is released (`i_zend_is_true`, then `FREE_OP1`), for the
/// jumps on a temporary ([`super::tmp_truth`]) and `!` of one
/// ([`unary_rc_tmp`]): a string; an array that is shared or empty and an
/// object another handle keeps (their release runs no destructor) whose
/// class does not cast it. `None`, nothing changed, for anything else.
#[inline(never)]
pub(super) fn rc_tmp_truth(slot: &mut Value) -> Option<bool> {
    let releasable = match slot.kind() {
        Kind::Str(_) => true,
        Kind::Array(a) => a.refcount() > 1 || a.is_empty(),
        Kind::Object(o) => o.refcount() > 1,
        _ => false,
    };
    if !releasable {
        std::hint::cold_path();
        return None;
    }
    let truth = plain_truth(slot)?;
    *slot = Value::Null;
    Some(truth)
}

/// `!a` / `(bool) a` of a temporary holding a string, an array or an
/// object ([`unary_bool_tmp`]'s miss): its truth by [`rc_tmp_truth`],
/// which consumes it, into the temporary at `d`. Declines, nothing
/// changed, what that declines and a destination (other than the operand)
/// holding a value to release.
///
/// # Safety
/// As [`move_tmp`]; `inst` is a [`TOp::UnaryT`] row.
#[inline(never)]
pub(super) unsafe fn unary_rc_tmp(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: `d` is a validated temporary offset.
    if inst.d != inst.a && !is_scalar(unsafe { tmp_slot(st, inst.d) }) {
        std::hint::cold_path();
        return false;
    }
    // SAFETY: `a` is a validated temporary offset.
    let Some(b) = rc_tmp_truth(unsafe { tmp_slot(st, inst.a) }) else {
        std::hint::cold_path();
        return false;
    };
    // SAFETY: the caller's contract; the destination holds a scalar (the
    // operand, if it is the destination, was released to null).
    unsafe { store_bool(st, inst, b) }
}

/// `Op::Coalesce` (`ZEND_COALESCE_SPEC_CV`, `$cv ?? ...`), as
/// `hot::coalesce_in` runs it: a value that is not null is copied into the
/// result temporary (`b`) and the jump taken; an undefined variable or a
/// null falls through. Declines a reference (dereferenced by `hot::step`)
/// and a result temporary holding a value to release.
///
/// # Safety
/// As [`move_tmp`].
#[inline(never)]
pub(super) unsafe fn coalesce_cv(frame: *mut crate::vm::Frame, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: `a` is a validated variable offset.
    match unsafe { &*cv_slot(st, inst.a) }
        .as_opt()
        .map(|v| (v, v.kind()))
    {
        None | Some((_, Kind::Undef | Kind::Null)) => Br::Fall,
        Some((_, Kind::Reference(_))) => {
            std::hint::cold_path();
            Br::Decline
        }
        Some((v, _)) => {
            // SAFETY: `b` is a validated temporary offset.
            let dst = unsafe { tmp_slot(st, inst.b) };
            if !is_scalar(dst) {
                std::hint::cold_path();
                return Br::Decline;
            }
            // A scalar has nothing to drop.
            std::mem::forget(std::mem::replace(dst, copy_of(v)));
            Br::Jump
        }
    }
}

/// `Op::Coalesce` of a temporary (`ZEND_COALESCE_SPEC_TMPVAR`, `TMP ??
/// ...`), as the generic op runs it: a value that is not null moves into
/// the result temporary (`b`) and the jump is taken; a null (the consumed
/// temporary stays null) falls through. Declines a reference (the generic
/// read looks through it) and a result temporary holding a value to
/// release.
///
/// # Safety
/// As [`move_tmp`].
#[inline(never)]
#[allow(clippy::cast_ptr_alignment)] // a slot offset from a slot vector's base
pub(super) unsafe fn coalesce_tmp(frame: *mut crate::vm::Frame, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // By raw pointers: the result may be the tested temporary itself.
    // SAFETY: `a` and `b` are validated temporary offsets.
    let (from, dst) = unsafe {
        (
            st.tmps.add(inst.a as usize).cast::<Value>(),
            st.tmps.add(inst.b as usize).cast::<Value>(),
        )
    };
    // SAFETY: `from` points at a live temporary.
    match unsafe { &*from }.kind() {
        Kind::Undef | Kind::Null => Br::Fall,
        Kind::Reference(_) => {
            std::hint::cold_path();
            Br::Decline
        }
        _ => {
            if from != dst {
                // SAFETY: `dst` points at a live temporary, another slot.
                if !is_scalar(unsafe { &*dst }) {
                    std::hint::cold_path();
                    return Br::Decline;
                }
                // SAFETY: the value moves from one live slot to another,
                // which holds a scalar (nothing to drop); the source is
                // left null, consumed.
                unsafe { std::ptr::write(dst, std::ptr::replace(from, Value::Null)) };
            }
            Br::Jump
        }
    }
}

/// `$cv = val` (`TOp::AssignT`, `TOp::AssignC`) when the value or the
/// variable's old value is not a scalar. A string or a scalar over a
/// string, a scalar or nothing is stored here (the value moved out of its
/// temporary or copied from its variable, an old string released), and so
/// is a temporary's value over an object (`$o = new C` again: the object
/// goes to `exec::release_object`); any other pair is
/// `hot::assign_cv_in`'s, which copies or moves any value and releases
/// the old one, reached without the way through `hot::step`.
/// `from_tmp` tells a temporary (`b`, consumed) from a compiled variable.
/// The caller polls: a released value may queue a destructor.
///
/// # Safety
/// As [`move_tmp`].
#[inline(never)]
#[allow(clippy::cast_ptr_alignment)] // a slot offset from a slot vector's base
pub(super) unsafe extern "C" fn assign_cv_any(
    frame: *mut crate::vm::Frame,
    inst: *const Inst,
    from_tmp: bool,
) -> bool {
    // SAFETY: the caller's contract: a row of the frame's tape.
    let inst = unsafe { &*inst };
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: `a` is a validated variable offset.
    let dst = unsafe { st.cvs.add(inst.a as usize).cast::<Value>() };
    // SAFETY: `dst` points at a live slot.
    if unsafe { &*dst }.as_opt().is_none_or(Value::is_plain) {
        let v = if from_tmp {
            // SAFETY: `b` is a validated temporary offset.
            let from = unsafe { &mut *st.tmps.add(inst.b as usize).cast::<Value>() };
            // Moved out: the temporary is consumed.
            from.is_plain().then(|| std::mem::take(from))
        } else {
            // SAFETY: `b` is a validated variable offset.
            match unsafe { &*st.cvs.add(inst.b as usize).cast::<Value>() }
                .as_opt()
                .map(|v| (v, v.kind()))
            {
                Some((_, Kind::Str(s))) => Some(Value::Str(s.clone())),
                Some((v, _)) if is_scalar(v) => Some(copy_of(v)),
                _ => None,
            }
        };
        if let Some(v) = v {
            // SAFETY: `dst` is valid for writes and holds nothing, a scalar
            // or a string (seen above; the source's copy was made first).
            let old = unsafe { std::ptr::replace(dst, v) };
            match old.into_opt().map(Value::into_owned) {
                Some(Owned::Str(s)) => drop(s),
                other => std::mem::forget(other),
            }
            return true;
        }
    }
    // A temporary's value over an object: `hot::assign_cv_in`'s case of a
    // variable whose old value may be a root, without its general steps
    // (no symbol table mirrors the variables of a frame the tape runs).
    // SAFETY: `dst` points at a live slot.
    if from_tmp
        && matches!(
            unsafe { &*dst }.as_opt().map(Value::kind),
            Some(Kind::Object(_))
        )
    {
        // SAFETY: `b` is a validated temporary offset.
        let from = unsafe { &mut *st.tmps.add(inst.b as usize).cast::<Value>() };
        if !from.ty_in(php_runtime::tymask::REFERENCE) {
            // Moved out: the temporary is consumed.
            let v = std::mem::take(from);
            // SAFETY: `dst` is valid for writes; the object it held is
            // released below, the slot already holding the new value.
            if let Some(Owned::Object(old)) = unsafe { std::ptr::replace(dst, v) }
                .into_opt()
                .map(Value::into_owned)
            {
                crate::exec::release_object(old);
            }
            return true;
        }
    }
    let from = inst.b >> SLOT_SHIFT;
    let val = if from_tmp {
        Operand::Tmp(from)
    } else {
        Operand::Cv(from)
    };
    // SAFETY: the caller's contract: `frame` is the current frame.
    crate::exec::hot::assign_cv_in(unsafe { &mut *frame }, inst.a >> SLOT_SHIFT, val, None)
}

/// `$cv = $cv2` for a trace (`TOp::AssignC`): [`assign_cv_any`]'s first
/// case only. A scalar or a string over nothing, a scalar or a string is
/// copied here (an old string released: nothing a destructor could hang
/// on, so no poll). Anything else - an undefined, reference, array, object
/// or resource source (a warning, a deref, a destructor may follow), or
/// such an old value - is declined, nothing changed: the interpreter runs
/// the row.
///
/// # Safety
/// As [`move_tmp`].
#[inline(never)]
#[allow(clippy::cast_ptr_alignment)] // a slot offset from a slot vector's base
pub(super) unsafe extern "C" fn assign_cv_plain(
    frame: *mut crate::vm::Frame,
    inst: *const Inst,
) -> bool {
    // SAFETY: the caller's contract: a row of the frame's tape.
    let inst = unsafe { &*inst };
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: `a` is a validated variable offset.
    let dst = unsafe { st.cvs.add(inst.a as usize).cast::<Value>() };
    // SAFETY: `dst` points at a live slot; the shared reference ends with
    // the test.
    // The variable holds nothing, a scalar or a string (`IS_UNDEF` to
    // `IS_STRING`: one compare of its type byte).
    if unsafe { &*dst }.ty() > php_runtime::ty::STRING {
        std::hint::cold_path();
        return false;
    }
    // SAFETY: `b` is a validated variable offset.
    let src = unsafe { &*st.cvs.add(inst.b as usize).cast::<Value>() };
    // A defined scalar or string (`IS_NULL` to `IS_STRING`).
    if !src.is_plain() {
        std::hint::cold_path();
        return false;
    }
    // `ZVAL_COPY`: the 16 bytes and one increment for a counted string;
    // made first, so `$x = $x` is safe.
    let v = src.clone();
    // SAFETY: `dst` is valid for writes; what it held owns nothing or is a
    // string, released by its drop (`Z_REFCOUNTED_P` test inline).
    drop(unsafe { std::ptr::replace(dst, v) });
    true
}

/// `$cv = <string or array literal>` with the result unused
/// (`ZEND_ASSIGN_SPEC_CV_CONST`, `TOp::AssignLitC`): the literal (`b`) is
/// copied (a reference count raised) into the variable (`a`). What the
/// variable held is released as `hot::assign_cv_in` releases it: nothing,
/// a scalar or a string at once; an array through `exec::release_rooted`
/// (a possible GC root while other handles remain, else freed: a
/// destructor its objects queue runs at the poll after the row, as after
/// the generic op). Declines a reference (the assignment writes through
/// it) and an object or a resource (the generic op's), nothing changed.
///
/// # Safety
/// As [`move_tmp`].
#[inline(never)]
#[allow(clippy::cast_ptr_alignment)] // a slot offset from a slot vector's base
pub(super) unsafe fn assign_lit_cv(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: `a` is a validated variable offset.
    let dst = unsafe { st.cvs.add(inst.a as usize).cast::<Value>() };
    // SAFETY: `dst` points at a live slot; the shared reference ends with
    // the test.
    if !matches!(
        unsafe { &*dst }.as_opt().map(Value::kind),
        None | Some(
            Kind::Undef
                | Kind::Null
                | Kind::Bool(_)
                | Kind::Int(_)
                | Kind::Float(_)
                | Kind::Str(_)
                | Kind::Array(_)
        )
    ) {
        std::hint::cold_path();
        return false;
    }
    // SAFETY: `b` is a validated literal offset (a string or an array:
    // `lower`); it is only read.
    let lit = unsafe { &*st.lits.add(inst.b as usize).cast::<Value>() };
    // Not reached otherwise: `lower` saw a string or an array.
    if !lit.ty_in(php_runtime::tymask::STRING | php_runtime::tymask::ARRAY) {
        std::hint::cold_path();
        return false;
    }
    let v = lit.clone();
    // SAFETY: `dst` is valid for writes; the old value is released below,
    // the slot already holding the new one (as `ZEND_ASSIGN` does).
    match unsafe { std::ptr::replace(dst, v) }
        .into_opt()
        .map(Value::into_owned)
    {
        Some(Owned::Str(s)) => drop(s),
        old @ Some(Owned::Array(_)) => crate::exec::release_rooted(old.map(Value::from)),
        // Nothing or a scalar: nothing to drop.
        old => std::mem::forget(old),
    }
    true
}

/// The kinds of the slot operand of an equality row with a literal (the
/// const parameter of [`eq_lit_jmp`], [`eq_lit_tmp`], [`eq_lit_cv`]): a
/// compiled variable.
const EQ_CV: u8 = 0;
/// A temporary the comparison consumes (released after it).
const EQ_TMP: u8 = 1;
/// A temporary the comparison only reads.
const EQ_KEEP: u8 = 2;
/// Flag of an equality row (`k`): `===` / `!==` (else `==` / `!=`).
pub(super) const EQ_IDENT: u8 = 1;
/// Flag: `!=` / `!==`, the comparison's result negated.
pub(super) const EQ_NEG: u8 = 2;
/// Flag of [`eq_lit_jmp`]: the branch jumps when the result is true (the
/// `CmpJmp`'s `jmp_if`).
pub(super) const EQ_JMP_IF: u8 = 4;

/// The equality row of the op at `i`: `==`, `!=`, `===` or `!==` of a
/// variable or a temporary and a literal null, bool, string or empty
/// array, as a smart branch (`Op::CmpJmp`, which covers its jump op), into
/// a temporary (`Op::Bin`) or into a variable (`Op::BinAssignCv`, which
/// covers its `AssignCv`). The slot is `a` (its kind the row's), the
/// literal `b`, the flags `k`; the jump target, the result temporary or
/// the variable in `c`. A literal on the left is swapped to the right
/// (equality is symmetric). `None` for anything else, and for `==` /
/// `!=` with a numeric string literal (`'1e3' == '1000'`: the generic
/// comparison's numbers), so that two strings the row compares are equal
/// exactly when their bytes are (`zendi_smart_streq` of a string that is
/// not numeric).
fn lower_eq_lit(code: &OpArray, i: usize) -> Option<Inst> {
    let (op, a, b) = match *code.ops.get(i)? {
        Op::CmpJmp { op, a, b, .. }
        | Op::Bin { op, a, b, .. }
        | Op::BinAssignCv { op, a, b, .. } => (op, a, b),
        _ => {
            std::hint::cold_path();
            return None;
        }
    };
    let (ident, neg) = match op {
        BinKind::Identical => (true, false),
        BinKind::NotIdentical => (true, true),
        BinKind::Equal => (false, false),
        BinKind::NotEqual => (false, true),
        _ => {
            std::hint::cold_path();
            return None;
        }
    };
    let (slot, l) = match (a, b) {
        (s, Operand::Lit(l)) | (Operand::Lit(l), s) if !matches!(s, Operand::Lit(_)) => (s, l),
        _ => {
            std::hint::cold_path();
            return None;
        }
    };
    let usable = match code.literals.get(l as usize)?.kind() {
        Kind::Undef | Kind::Null | Kind::Bool(_) => true,
        Kind::Array(x) => x.is_empty(),
        Kind::Str(s) => {
            ident || php_runtime::numeric::is_numeric_string_ex(s.as_bytes(), false).is_none()
        }
        _ => false,
    };
    if !usable {
        std::hint::cold_path();
        return None;
    }
    let (kind, fa) = match slot {
        Operand::Cv(cv) => (EQ_CV, cv_off(code, cv)?),
        Operand::Tmp(t) => (EQ_TMP, tmp_off(code, t)?),
        Operand::TmpKeep(t) => (EQ_KEEP, tmp_off(code, t)?),
        _ => {
            std::hint::cold_path();
            return None;
        }
    };
    let mut k = (u8::from(ident) * EQ_IDENT) | (u8::from(neg) * EQ_NEG);
    let (op, c) = match *code.ops.get(i)? {
        Op::CmpJmp { target, jmp_if, .. } => {
            if jmp_if {
                k |= EQ_JMP_IF;
            }
            let op = [TOp::EqLitJmpC, TOp::EqLitJmpT, TOp::EqLitJmpK][usize::from(kind)];
            (op, rel(code, i, target)?)
        }
        Op::Bin { dst, .. } => {
            let op = [TOp::EqLitTmpC, TOp::EqLitTmpT, TOp::EqLitTmpK][usize::from(kind)];
            (op, tmp_off(code, dst)?)
        }
        Op::BinAssignCv { cv, .. } => {
            let op = [TOp::EqLitCvC, TOp::EqLitCvT, TOp::EqLitCvK][usize::from(kind)];
            (op, cv_off(code, cv)?)
        }
        _ => {
            std::hint::cold_path();
            return None;
        }
    };
    Some(Inst {
        k,
        a: fa,
        b: lit_off(l)?,
        c,
        ..Inst::plain(op)
    })
}

/// Whether `v` equals the literal `lit` (a null, a bool, a string or an
/// empty array: [`lower_eq_lit`]) under `===` (`ident`) or `==`, where
/// that needs no conversion, diagnostic or user code: `zend_is_identical`,
/// and `zend_compare`'s answers for a null (`""` and the falsy values
/// other than `"0"`), a bool (the value's truth), a string that is not
/// numeric (the same bytes; an int never; a null when it is empty; a bool
/// by the string's truth) and the empty array (an empty array, a null,
/// `false`). `None` for the rest: a reference, a NaN, an object, a
/// resource, a float against a string (`INF == 'INF'`), which the generic
/// comparison decides.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always, clippy::float_cmp)] // a float's truth is its comparison with zero
fn eq_lit(v: &Value, lit: &Value, ident: bool) -> Option<bool> {
    // The common case, both of one type, decided on the two type bytes
    // (`ZEND_IS_IDENTICAL`'s `Z_TYPE_P(op1) != Z_TYPE_P(op2)` test first);
    // anything else in [`eq_lit_mixed`].
    let t = v.ty();
    if t == lit.ty() {
        match t {
            php_runtime::ty::STRING => {
                if let (Some(s), Some(l)) = (v.as_str(), lit.as_str()) {
                    return Some(php_runtime::ZStr::ptr_eq(s, l) || s.as_bytes() == l.as_bytes());
                }
            }
            // One type is one value: `null`, `false`, `true`.
            php_runtime::ty::NULL | php_runtime::ty::FALSE | php_runtime::ty::TRUE => {
                return Some(true)
            }
            // The literal is the empty array.
            php_runtime::ty::ARRAY => return v.as_array().map(|a| a.is_empty()),
            _ => {}
        }
    }
    eq_lit_mixed(v, lit, ident)
}

/// [`eq_lit`] of operands of two types (or of one type it does not
/// decide alone).
#[inline]
#[allow(clippy::float_cmp)] // a float's truth is its comparison with zero
fn eq_lit_mixed(v: &Value, lit: &Value, ident: bool) -> Option<bool> {
    Some(match (v.kind(), lit.kind()) {
        (Kind::Reference(_), _) => {
            std::hint::cold_path();
            return None;
        }
        (Kind::Str(s), Kind::Str(t)) => {
            php_runtime::ZStr::ptr_eq(s, t) || s.as_bytes() == t.as_bytes()
        }
        (Kind::Undef | Kind::Null, Kind::Undef | Kind::Null) => true,
        (Kind::Bool(p), Kind::Bool(q)) => p == q,
        // The literal is the empty array.
        (Kind::Array(x), Kind::Array(_)) => x.is_empty(),
        // Two types: never identical.
        _ if ident => false,
        (_, Kind::Undef | Kind::Null) => match v.kind() {
            Kind::Bool(b) => !b,
            Kind::Int(i) => *i == 0,
            Kind::Float(x) if !x.is_nan() => *x == 0.0,
            Kind::Str(s) => s.is_empty(),
            Kind::Array(x) => x.is_empty(),
            _ => {
                std::hint::cold_path();
                return None;
            }
        },
        (_, Kind::Bool(b)) => {
            let truth = match v.kind() {
                Kind::Undef | Kind::Null => false,
                Kind::Int(i) => *i != 0,
                Kind::Float(x) if !x.is_nan() => *x != 0.0,
                Kind::Str(s) => !(s.is_empty() || s.as_bytes() == b"0"),
                Kind::Array(x) => !x.is_empty(),
                _ => {
                    std::hint::cold_path();
                    return None;
                }
            };
            truth == *b
        }
        (_, Kind::Str(t)) => match v.kind() {
            Kind::Undef | Kind::Null => t.is_empty(),
            Kind::Bool(b) => *b != (t.is_empty() || t.as_bytes() == b"0"),
            // An int's digits are numeric, the literal is not.
            Kind::Int(_) => false,
            _ => {
                std::hint::cold_path();
                return None;
            }
        },
        (_, Kind::Array(_)) => match v.kind() {
            Kind::Undef | Kind::Null => true,
            Kind::Bool(b) => !b,
            Kind::Int(_) | Kind::Float(_) | Kind::Str(_) => false,
            _ => {
                std::hint::cold_path();
                return None;
            }
        },
        _ => {
            std::hint::cold_path();
            return None;
        }
    })
}

/// The result of the equality row `inst` (its slot of kind `K`, its
/// literal, its flags), the slot released when the comparison consumes
/// it, as `spec::cmp_simple_in` does: a string, an array that is shared
/// or empty, an object another holder keeps (their release runs no
/// destructor). `None`, nothing changed, for what [`eq_lit`] declines, an
/// undefined variable (the generic op warns) and a consumed temporary
/// whose release could free more (an array or object it alone holds, a
/// resource).
///
/// # Safety
/// `inst` is an equality row [`lower`] built for the frame of `st`, with
/// a slot of kind `K`.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always, clippy::cast_ptr_alignment)] // a slot offset from a slot vector's base
unsafe fn eq_lit_result<const K: u8>(st: St, inst: &Inst) -> Option<bool> {
    // SAFETY: `b` is a validated literal offset; it is only read.
    let lit = unsafe { &*st.lits.add(inst.b as usize).cast::<Value>() };
    let ident = inst.k & EQ_IDENT != 0;
    let same = match K {
        // SAFETY: `a` is a validated variable offset.
        EQ_CV => eq_lit(unsafe { &*cv_slot(st, inst.a) }.as_opt()?, lit, ident)?,
        // SAFETY: `a` is a validated temporary offset.
        EQ_KEEP => eq_lit(unsafe { tmp_slot(st, inst.a) }, lit, ident)?,
        _ => {
            // SAFETY: `a` is a validated temporary offset.
            let slot = unsafe { tmp_slot(st, inst.a) };
            let frees_more = match slot.kind() {
                Kind::Array(x) => x.refcount() <= 1 && !x.is_empty(),
                Kind::Object(o) => o.refcount() <= 1,
                Kind::Resource(_) => true,
                _ => false,
            };
            if frees_more {
                std::hint::cold_path();
                return None;
            }
            let same = eq_lit(slot, lit, ident)?;
            if !is_scalar(slot) {
                release_eq_tmp(slot);
            }
            same
        }
    };
    Some(same != (inst.k & EQ_NEG != 0))
}

/// Releases the string, array or object a consumed temporary of an
/// equality row held (`FREE_OP1`); out of line, off the rows' paths for
/// variables.
#[inline(never)]
fn release_eq_tmp(slot: &mut Value) {
    *slot = Value::Null;
}

/// `Op::CmpJmp` of a slot (kind `K`) and a literal null, bool, string or
/// empty array ([`lower_eq_lit`]): jumps to `c` when the result is the
/// branch's `jmp_if`, else goes on past the jump op the instruction
/// covers (php-src's smart branch of `ZEND_IS_IDENTICAL` & co.).
/// `Decline`, nothing changed, as [`eq_lit_result`].
///
/// # Safety
/// `inst` is an instruction [`lower`] built for `frame`, the current
/// frame.
#[inline(never)]
pub(super) unsafe fn eq_lit_jmp<const K: u8>(frame: *mut Frame, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: the caller's contract.
    match unsafe { eq_lit_result::<K>(st, inst) } {
        None => {
            std::hint::cold_path();
            Br::Decline
        }
        Some(r) if r == (inst.k & EQ_JMP_IF != 0) => Br::Jump,
        Some(_) => Br::Fall,
    }
}

/// `Op::Bin` of a slot (kind `K`) and a literal ([`lower_eq_lit`]): the
/// bool into the result temporary `c`. Declines as [`eq_lit_result`], and
/// a result temporary holding a value to release (tested first: a
/// declined row has changed nothing).
///
/// # Safety
/// As [`eq_lit_jmp`].
#[inline(never)]
#[allow(clippy::cast_ptr_alignment)] // a slot offset from a slot vector's base
pub(super) unsafe fn eq_lit_tmp<const K: u8>(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // By raw pointer: the result may be the operand temporary.
    // SAFETY: `c` is a validated temporary offset.
    let dst = unsafe { st.tmps.add(inst.c as usize).cast::<Value>() };
    // SAFETY: `dst` points at a live temporary.
    if !is_scalar(unsafe { &*dst }) {
        std::hint::cold_path();
        return false;
    }
    // SAFETY: the caller's contract.
    let Some(r) = (unsafe { eq_lit_result::<K>(st, inst) }) else {
        std::hint::cold_path();
        return false;
    };
    // SAFETY: `dst` held a scalar, or is the consumed operand, released
    // to null: nothing to drop.
    unsafe { std::ptr::write(dst, Value::Bool(r)) };
    true
}

/// `Op::BinAssignCv` of a slot (kind `K`) and a literal ([`lower_eq_lit`]):
/// the bool straight into the variable `c` (the instruction covers the
/// `AssignCv` after the op), as `hot::step` stores it. Declines a variable
/// holding anything but nothing, a scalar or a string (the generic op
/// stores through the `AssignCv`; tested first), and as [`eq_lit_result`].
///
/// # Safety
/// As [`eq_lit_jmp`].
#[inline(never)]
pub(super) unsafe fn eq_lit_cv<const K: u8>(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: `c` is a validated variable offset.
    if !matches!(
        unsafe { &*cv_slot(st, inst.c) }.as_opt().map(Value::kind),
        None | Some(
            Kind::Undef | Kind::Null | Kind::Bool(_) | Kind::Int(_) | Kind::Float(_) | Kind::Str(_)
        )
    ) {
        std::hint::cold_path();
        return false;
    }
    // SAFETY: the caller's contract.
    let Some(r) = (unsafe { eq_lit_result::<K>(st, inst) }) else {
        std::hint::cold_path();
        return false;
    };
    // SAFETY: as above; the comparison is done with the variable, which
    // holds nothing, a scalar or a string (released here: no side
    // effect).
    match unsafe { cv_slot(st, inst.c) }
        .replace(Value::Bool(r))
        .map(Value::into_owned)
    {
        Some(Owned::Str(s)) => drop(s),
        old => std::mem::forget(old),
    }
    true
}

/// The number operand `x` of kind `kind` (the kinds of [`super::src`]);
/// `None` when it holds anything else.
///
/// # Safety
/// As [`num`]: `x` is a validated offset of the kind `kind` names.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
unsafe fn num_of_kind(st: St, kind: u8, x: u32) -> Option<Num> {
    // SAFETY: the caller's contract.
    unsafe {
        match kind {
            KC => num::<KC>(st, x),
            KT => num::<KT>(st, x),
            KI => num::<KI>(st, x),
            _ => num::<KL>(st, x),
        }
    }
}

/// `Op::Bin` into a temporary of two plain numbers for the operators the
/// numeric families leave out ([`NUM_OPS`]: `/`, `%`, `<<`, `>>`, `|`,
/// `&`, `^` and the comparisons; `ZEND_DIV` ... `ZEND_SPACESHIP` on longs
/// and doubles), decided by `exec::num_bin` as `hot::step` decides them:
/// the operator in `e`, the operand kinds in `k` (`a`'s high nibble, `b`'s
/// low one). Declines anything else (other types, a zero divisor, a
/// negative or too wide shift: the generic op converts, warns or throws)
/// and a destination holding a value to release.
///
/// Called with the frame alone (`fam_arm!`'s thin modes), as the other
/// families' handlers are: it reads the slot bases from the frame
/// ([`super::frame_st`]).
///
/// # Safety
/// `inst` is an instruction [`lower`] built for `frame`, the current frame.
#[inline(never)]
#[allow(clippy::cast_ptr_alignment)] // a slot offset from a slot vector's base
pub(super) unsafe extern "C" fn num_bin_tmp(
    frame: *mut crate::vm::Frame,
    inst: *const Inst,
) -> bool {
    // SAFETY: the caller's contract: a row of the frame's tape.
    let inst = unsafe { &*inst };
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // By raw pointer: the destination may be one of the operands.
    // SAFETY: `c` is a validated temporary offset.
    let dst = unsafe { st.tmps.add(inst.c as usize).cast::<php_runtime::Value>() };
    // SAFETY: `dst` points at a live temporary.
    if !is_scalar(unsafe { &*dst }) {
        std::hint::cold_path();
        return false;
    }
    // SAFETY: the caller's contract.
    let Some(result) = (unsafe { num_result(st, inst) }) else {
        // SAFETY: the caller's contract (`dst` holds a scalar).
        return unsafe { eq_slots_tmp(frame, inst) };
    };
    // SAFETY: a scalar has nothing to drop; `dst` is valid for writes.
    unsafe { std::ptr::write(dst, result) };
    true
}

/// The result of [`NUM_OPS`]`[e]` on the operands of `inst` (kinds in
/// `k`), as `exec::num_bin` decides it; `None` for anything else.
///
/// # Safety
/// As [`num_bin_tmp`].
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
unsafe fn num_result(st: St, inst: &Inst) -> Option<php_runtime::Value> {
    // SAFETY: the caller's contract.
    let x = unsafe { num_of_kind(st, inst.k >> 4, inst.a) }?;
    // SAFETY: the caller's contract.
    let y = unsafe { num_of_kind(st, inst.k & 0xf, inst.b) }?;
    if let (Num::Int(x), Num::Int(y)) = (x, y) {
        return int_result(inst.e, x, y);
    }
    let op = *NUM_OPS.get(usize::from(inst.e))?;
    crate::exec::num_bin(op, x, y)
}

/// [`NUM_OPS`]`[e]` of two ints, as `exec::num_bin` computes it, by the
/// operator's index alone (one dispatch, where `num_bin` tests for two
/// floats first and then matches the operator's nested enum). `None` for
/// what `num_bin` declines: a zero divisor, `PHP_INT_MIN / -1`, a negative
/// or too wide shift.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // the int case of `num_result`
fn int_result(e: u8, x: i64, y: i64) -> Option<php_runtime::Value> {
    use php_runtime::Value;
    Some(match e {
        // `div_function`: an exact quotient stays an int, any other is
        // `(double) x / y`.
        0 => {
            if x.checked_rem(y)? == 0 {
                Value::Int(x / y)
            } else {
                Value::Float(Num::Int(x).as_f64() / Num::Int(y).as_f64())
            }
        }
        1 => Value::Int(x.checked_rem(y)?),
        2 => Value::Int(x.checked_shl(u32::try_from(y).ok()?)?),
        3 => Value::Int(x.checked_shr(u32::try_from(y).ok()?)?),
        4 => Value::Int(x | y),
        5 => Value::Int(x & y),
        6 => Value::Int(x ^ y),
        7 => Value::Bool(x < y),
        8 => Value::Bool(x <= y),
        9 | 11 => Value::Bool(x == y),
        10 | 12 => Value::Bool(x != y),
        13 => Value::Int(match x.cmp(&y) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        }),
        _ => {
            std::hint::cold_path();
            return None;
        }
    })
}

/// Whether a compiled variable holds nothing to release: undefined or a
/// scalar (a store over it is a plain write, as `hot::is_plain_slot`).
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
fn plain_cv(v: Option<&php_runtime::Value>) -> bool {
    v.is_none_or(is_scalar)
}

/// `Op::BinAssignCv` (`$cv = a op b`) for the operators of [`NUM_OPS`] on
/// two plain numbers, when the variable (`d`) holds nothing to release:
/// the result goes straight into it, and the `AssignCv` after the op is
/// skipped (the instruction covers both ops), as `hot::bin_assign_cv`
/// stores it. Declines a variable holding anything else (the generic op
/// stores through the `AssignCv`) and as [`num_bin_tmp`] does.
///
/// # Safety
/// As [`num_bin_tmp`].
#[inline(never)]
pub(super) unsafe fn num_bin_cv(frame: *mut crate::vm::Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: `d` is a validated variable offset.
    if !plain_cv(unsafe { &*cv_slot(st, inst.d) }.as_opt()) {
        std::hint::cold_path();
        return false;
    }
    // SAFETY: the caller's contract.
    let Some(r) = (unsafe { num_result(st, inst) }) else {
        // SAFETY: the caller's contract (the variable holds nothing to
        // release).
        return unsafe { eq_slots_cv(frame, inst) };
    };
    // SAFETY: as above; undefined or a scalar has nothing to drop.
    std::mem::forget(unsafe { cv_slot(st, inst.d) }.replace(r));
    true
}

/// `Op::AssignOpCv` (`$cv op= val`, result unused) for the operators of
/// [`NUM_OPS`] on a variable and a value holding plain numbers.
/// Declines as [`num_bin_tmp`] does (an undefined variable or a reference
/// included: the generic op warns or writes through it).
///
/// # Safety
/// As [`num_bin_tmp`].
#[inline(never)]
pub(super) unsafe fn num_assign_op_cv(frame: *mut crate::vm::Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: the caller's contract (the variable is `a`, of kind `KC`).
    let Some(r) = (unsafe { num_result(st, inst) }) else {
        std::hint::cold_path();
        return false;
    };
    // SAFETY: `a` is a validated variable offset; it held a number, which
    // owns nothing.
    std::mem::forget(unsafe { cv_slot(st, inst.a) }.replace(r));
    true
}

/// The index in [`NUM_OPS`] of `==`; `!=`, `===` and `!==` follow it.
const NUM_EQUAL: u8 = 9;

/// An operand of a [`num_bin_tmp`] / [`num_bin_cv`] row (kind `kind`,
/// field `x`) that an equality of two slots can read without a
/// diagnostic or a release: a defined variable that is not a reference,
/// or a temporary holding a scalar (a temporary of these rows may be
/// consumed or kept, so one holding a string or more is left to the
/// generic op, which releases it). `None` for anything else, a number
/// literal included.
///
/// # Safety
/// As [`num_of_kind`].
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
unsafe fn eq_slot<'a>(st: St, kind: u8, x: u32) -> Option<&'a Value> {
    let v: &Value = match kind {
        // SAFETY: the caller's contract.
        KC => unsafe { &*cv_slot(st, x) }.as_opt()?,
        // SAFETY: the caller's contract.
        KT => unsafe { tmp_slot(st, x) },
        _ => {
            std::hint::cold_path();
            return None;
        }
    };
    match v.kind() {
        Kind::Reference(_) => None,
        Kind::Undef | Kind::Null | Kind::Bool(_) | Kind::Int(_) | Kind::Float(_) => Some(v),
        _ if kind == KC => Some(v),
        _ => None,
    }
}

/// `==`, `!=`, `===`, `!==` ([`NUM_OPS`] 9 to 12) of the two slots of a
/// [`num_bin_tmp`] / [`num_bin_cv`] row that hold no plain numbers, as
/// `spec::cmp_simple_in` decides it without conversions: two nulls, two
/// bools, two arrays one of which is empty, `===` of two objects (the
/// same one), two strings (`===` by their bytes, `==` by
/// `zendi_smart_streq`), and `===` of two types (false). `None` for the
/// rest.
///
/// # Safety
/// As [`num_bin_tmp`].
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
unsafe fn eq_slots(st: St, inst: &Inst) -> Option<bool> {
    let ident = match inst.e.checked_sub(NUM_EQUAL)? {
        0 | 1 => false,
        2 | 3 => true,
        _ => {
            std::hint::cold_path();
            return None;
        }
    };
    // SAFETY: the caller's contract.
    let x = unsafe { eq_slot(st, inst.k >> 4, inst.a) }?;
    // SAFETY: the caller's contract.
    let y = unsafe { eq_slot(st, inst.k & 0xf, inst.b) }?;
    let same = match (x.kind(), y.kind()) {
        (Kind::Undef | Kind::Null, Kind::Undef | Kind::Null) => true,
        (Kind::Bool(p), Kind::Bool(q)) => p == q,
        (Kind::Array(p), Kind::Array(q)) if p.is_empty() || q.is_empty() => {
            p.is_empty() && q.is_empty()
        }
        (Kind::Object(p), Kind::Object(q)) if ident => php_runtime::Obj::ptr_eq(p, q),
        (Kind::Str(s), Kind::Str(t)) => {
            php_runtime::ZStr::ptr_eq(s, t)
                || if ident {
                    s.as_bytes() == t.as_bytes()
                } else {
                    php_runtime::ops::smart_streq(s.as_bytes(), t.as_bytes())
                }
        }
        _ => {
            if !ident || {
                let (kx, ky) = (x.kind(), y.kind());
                std::mem::discriminant(&kx) == std::mem::discriminant(&ky)
            } {
                std::hint::cold_path();
                return None;
            }
            false
        }
    };
    // `!=` (10) and `!==` (12) are the even ones.
    Some(same != ((inst.e & 1) == 0))
}

/// [`num_bin_tmp`]'s miss: an equality of two slots ([`eq_slots`]) into
/// the result temporary, which the caller found holding a scalar.
/// `false`, nothing changed, for anything else.
///
/// # Safety
/// As [`num_bin_tmp`]; the result temporary holds a scalar.
#[inline(never)]
#[allow(clippy::cast_ptr_alignment)] // a slot offset from a slot vector's base
unsafe fn eq_slots_tmp(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: the caller's contract.
    let Some(r) = (unsafe { eq_slots(st, inst) }) else {
        std::hint::cold_path();
        return false;
    };
    // SAFETY: `c` is a validated temporary offset, holding a scalar (the
    // caller's contract; an operand it may be was only read).
    unsafe { std::ptr::write(st.tmps.add(inst.c as usize).cast::<Value>(), Value::Bool(r)) };
    true
}

/// [`num_bin_cv`]'s miss: an equality of two slots ([`eq_slots`]) into the
/// variable `d`, which the caller found holding nothing to release.
///
/// # Safety
/// As [`num_bin_tmp`]; the variable `d` is undefined or holds a scalar.
#[inline(never)]
unsafe fn eq_slots_cv(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: the caller's contract.
    let Some(r) = (unsafe { eq_slots(st, inst) }) else {
        return false;
    };
    // SAFETY: `d` is a validated variable offset; undefined or a scalar
    // has nothing to drop (an operand it may be was only read).
    std::mem::forget(unsafe { cv_slot(st, inst.d) }.replace(Value::Bool(r)));
    true
}

/// "No result temporary" in `c` of an [`TOp::AbsN`] instruction.
pub(super) const NO_TMP: u32 = u32::MAX;

/// `Op::Abs` of a plain number (`Vm::abs_fast`): the absolute value of an
/// int (a float for `PHP_INT_MIN`, whose magnitude no int holds) or of a
/// float, into the result temporary when there is one. Declines anything
/// else (the generic op makes the call) and a temporary holding a value
/// to release.
///
/// # Safety
/// As [`num_bin_tmp`].
#[inline(never)]
#[allow(clippy::cast_ptr_alignment)] // a slot offset from a slot vector's base
pub(super) unsafe fn abs_num(frame: *mut crate::vm::Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let st = unsafe { frame_st(frame) };
    // SAFETY: the caller's contract (`a` is a validated operand of kind `k`).
    let Some(x) = (unsafe { num_of_kind(st, inst.k, inst.a) }) else {
        std::hint::cold_path();
        return false;
    };
    if inst.c == NO_TMP {
        return true;
    }
    let result = match x {
        Num::Int(i64::MIN) => php_runtime::Value::Float(-Num::Int(i64::MIN).as_f64()),
        Num::Int(i) => php_runtime::Value::Int(i.abs()),
        Num::Float(f) => php_runtime::Value::Float(f.abs()),
    };
    // SAFETY: `c` is a validated temporary offset.
    let dst = unsafe { st.tmps.add(inst.c as usize).cast::<php_runtime::Value>() };
    // SAFETY: `dst` points at a live temporary.
    if !is_scalar(unsafe { &*dst }) {
        std::hint::cold_path();
        return false;
    }
    // SAFETY: a scalar has nothing to drop; `dst` is valid for writes.
    unsafe { std::ptr::write(dst, result) };
    true
}

/// `Op::Nop`.
///
/// # Safety
/// None needed; `unsafe` for the handler signature.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
pub(super) unsafe fn nop(_st: St, _inst: &Inst) -> bool {
    true
}

/// `Op::JmpZ` of a compiled variable whose truth needs no conversion
/// (`ZEND_JMPZ_SPEC_CV`; `hot::take_bool`): jumps when it is false.
/// Declines an undefined variable, a reference, an object and a NaN.
///
/// # Safety
/// `inst` is an instruction [`lower`] built for the frame of `st`.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
pub(super) unsafe fn jmpz_cv(st: St, inst: &Inst) -> Br {
    // SAFETY: the caller's contract: `a` is a validated variable offset.
    match unsafe { cv_slot(st, inst.a) }
        .as_opt()
        .and_then(plain_truth)
    {
        Some(true) => Br::Fall,
        Some(false) => Br::Jump,
        None => {
            std::hint::cold_path();
            Br::Decline
        }
    }
}

/// `Op::JmpNz` of a compiled variable (`ZEND_JMPNZ_SPEC_CV`): jumps when
/// it is true; otherwise as [`jmpz_cv`].
///
/// # Safety
/// As [`jmpz_cv`].
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
pub(super) unsafe fn jmpnz_cv(st: St, inst: &Inst) -> Br {
    // SAFETY: as in `jmpz_cv`.
    match unsafe { cv_slot(st, inst.a) }
        .as_opt()
        .and_then(plain_truth)
    {
        Some(true) => Br::Jump,
        Some(false) => Br::Fall,
        None => {
            std::hint::cold_path();
            Br::Decline
        }
    }
}

/// `Op::Unary { op: Not, a: Cv }` and the `Op::JmpZ` of its result
/// (`if (!$cv)`): jumps when the variable is true (its negation false);
/// otherwise as [`jmpz_cv`].
///
/// # Safety
/// As [`jmpz_cv`].
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
pub(super) unsafe fn not_jmpz_cv(st: St, inst: &Inst) -> Br {
    // SAFETY: as in `jmpz_cv`.
    unsafe { jmpnz_cv(st, inst) }
}

/// `Op::Unary { op: Not, a: Cv }` and the `Op::JmpNz` of its result:
/// jumps when the variable is false; otherwise as [`jmpz_cv`].
///
/// # Safety
/// As [`jmpz_cv`].
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
pub(super) unsafe fn not_jmpnz_cv(st: St, inst: &Inst) -> Br {
    // SAFETY: as in `jmpz_cv`.
    unsafe { jmpz_cv(st, inst) }
}

/// `Op::Unary { op: Not | Bool, a: Tmp }` (`ZEND_BOOL_NOT`, `ZEND_BOOL`
/// of a temporary): a temporary holding null, a bool, an int or a non-NaN
/// float (a comparison's or a call's result) is consumed and its truth,
/// negated when `e` is 1, goes into the temporary at `d`, which may be the
/// operand. Declines any other value and a destination holding a value to
/// release, before changing anything (the generic step converts, warns or
/// releases).
///
/// # Safety
/// As [`jmpz_cv`]; `a` and `d` are validated temporary offsets.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
pub(super) unsafe fn unary_bool_tmp(st: St, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let src = unsafe { tmp_slot(st, inst.a) };
    let b = match src.kind() {
        Kind::Undef | Kind::Null => false,
        Kind::Bool(b) => *b,
        Kind::Int(i) => *i != 0,
        Kind::Float(x) if !x.is_nan() => *x != 0.0,
        // A string, an array, an object: out of line.
        // SAFETY: the caller's contract.
        _ => return unsafe { unary_rc_tmp(st.f, inst) },
    };
    // Tested before the operand is consumed: a decline changes nothing.
    // SAFETY: the caller's contract.
    if !is_scalar(unsafe { tmp_slot(st, inst.d) }) {
        std::hint::cold_path();
        return false;
    }
    // A scalar has nothing to drop: consumed, as the generic read does
    // (the destination may be this slot: written below).
    std::mem::forget(std::mem::take(src));
    // SAFETY: the caller's contract.
    unsafe { store_bool(st, inst, b) }
}

/// `Op::Unary { op: Not | Bool, a: Cv }` of a variable whose truth
/// [`plain_truth`] decides (as [`unary_bool_tmp`], the variable read in
/// place).
///
/// # Safety
/// As [`jmpz_cv`]; `d` is a validated temporary offset.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
pub(super) unsafe fn unary_bool_cv(st: St, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    match unsafe { cv_slot(st, inst.a) }
        .as_opt()
        .and_then(plain_truth)
    {
        // SAFETY: the caller's contract.
        Some(b) => unsafe { store_bool(st, inst, b) },
        None => false,
    }
}

/// The result of [`unary_bool_tmp`] and [`unary_bool_cv`]: `b`, negated
/// when `e` is 1, into the temporary at `d` when it holds a scalar.
///
/// # Safety
/// `d` is a validated temporary offset of the current frame.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
unsafe fn store_bool(st: St, inst: &Inst, b: bool) -> bool {
    // SAFETY: the caller's contract.
    let dst = unsafe { tmp_slot(st, inst.d) };
    if !is_scalar(dst) {
        return false;
    }
    // A scalar has nothing to drop.
    std::mem::forget(std::mem::replace(dst, Value::Bool(b != (inst.e == 1))));
    true
}

/// `Op::JmpZEx` / `Op::JmpNzEx` (`ZEND_JMPZ_EX`, `ZEND_JMPNZ_EX`: `&&`
/// and `||` as a value) once the operand's truth `b` is known: when it is
/// `jump_on`, `b` goes into the result temporary at `inst.d` and the
/// branch is taken; otherwise it falls through. A result temporary holding
/// a value to release declines (before anything changed).
///
/// # Safety
/// As [`jmpz_cv`]; `d` is a validated temporary offset.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
unsafe fn jmp_ex(st: St, inst: &Inst, b: bool, jump_on: bool) -> Br {
    if b != jump_on {
        return Br::Fall;
    }
    // SAFETY: the caller's contract.
    let dst = unsafe { tmp_slot(st, inst.d) };
    if !is_scalar(dst) {
        std::hint::cold_path();
        return Br::Decline;
    }
    // A scalar has nothing to drop.
    std::mem::forget(std::mem::replace(dst, Value::Bool(b)));
    Br::Jump
}

/// `Op::JmpZEx` of a compiled variable whose truth [`plain_truth`]
/// decides; declines anything else (the generic op converts or warns).
///
/// # Safety
/// As [`jmp_ex`].
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
pub(super) unsafe fn jmpz_ex_cv(st: St, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    match unsafe { cv_slot(st, inst.a) }
        .as_opt()
        .and_then(plain_truth)
    {
        // SAFETY: the caller's contract.
        Some(b) => unsafe { jmp_ex(st, inst, b, false) },
        None => {
            std::hint::cold_path();
            Br::Decline
        }
    }
}

/// `Op::JmpNzEx` of a compiled variable (as [`jmpz_ex_cv`]).
///
/// # Safety
/// As [`jmp_ex`].
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
pub(super) unsafe fn jmpnz_ex_cv(st: St, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    match unsafe { cv_slot(st, inst.a) }
        .as_opt()
        .and_then(plain_truth)
    {
        // SAFETY: the caller's contract.
        Some(b) => unsafe { jmp_ex(st, inst, b, true) },
        None => {
            std::hint::cold_path();
            Br::Decline
        }
    }
}

/// `Op::JmpZEx` of a temporary holding a bool (a comparison's result),
/// which it consumes; declines any other value. The result temporary may
/// be the operand itself: the operand is emptied first.
///
/// # Safety
/// As [`jmp_ex`]; `a` is a validated temporary offset.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
pub(super) unsafe fn jmpz_ex_tmp(st: St, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    unsafe { jmp_ex_tmp(st, inst, false) }
}

/// `Op::JmpNzEx` of a temporary (as [`jmpz_ex_tmp`]).
///
/// # Safety
/// As [`jmpz_ex_tmp`].
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
pub(super) unsafe fn jmpnz_ex_tmp(st: St, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    unsafe { jmp_ex_tmp(st, inst, true) }
}

/// [`jmpz_ex_tmp`] and [`jmpnz_ex_tmp`].
///
/// # Safety
/// As [`jmpz_ex_tmp`].
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
unsafe fn jmp_ex_tmp(st: St, inst: &Inst, jump_on: bool) -> Br {
    // SAFETY: the caller's contract.
    let src = unsafe { tmp_slot(st, inst.a) };
    let Some(b) = src.as_bool() else {
        std::hint::cold_path();
        return Br::Decline;
    };
    if b == jump_on {
        // SAFETY: the caller's contract.
        if !is_scalar(unsafe { tmp_slot(st, inst.d) }) {
            std::hint::cold_path();
            return Br::Decline;
        }
    }
    // Consumed, as the generic read does; a bool has nothing to drop.
    std::mem::forget(std::mem::take(src));
    // SAFETY: the caller's contract.
    unsafe { jmp_ex(st, inst, b, jump_on) }
}

#[cfg(test)]
mod tests {
    use super::{int_result, Num, NUM_OPS};

    /// `int_result` is `exec::num_bin` of two ints for every operator of
    /// [`NUM_OPS`], declines included (by the operator's index).
    #[test]
    fn int_result_is_num_bin_of_two_ints() {
        let vals = [0, 1, -1, 2, 3, -4, -7, 12, 63, 64, 65, i64::MAX, i64::MIN];
        for (e, &op) in NUM_OPS.iter().enumerate() {
            let e8 = u8::try_from(e).expect("operator index");
            for &x in &vals {
                for &y in &vals {
                    let ours = int_result(e8, x, y);
                    let theirs = crate::exec::num_bin(op, Num::Int(x), Num::Int(y));
                    assert_eq!(format!("{ours:?}"), format!("{theirs:?}"), "{op:?} {x} {y}");
                }
            }
        }
        assert!(int_result(14, 1, 1).is_none());
    }
}
