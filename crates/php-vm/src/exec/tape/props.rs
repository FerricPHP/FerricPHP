// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Tape instructions for object properties, `$this::NAME` and `++`/`--`
//! of a static property.
//!
//! See the "Families" section of [`super`] for the contract of a handler
//! and of [`lower`].
//!
//! ref: `Zend/zend_vm_execute.h` property handlers, through
//! [`crate::exec::spec::prop_op_in`].
//!
//! A read carries its place, temporary and folded variable, and runs the
//! cache hit `prop_op_in` runs for it (`read_hit`, then
//! `store_fetched_in`). `$o->p = v`, `$o->p[k] = v` and `isset($o->p[k])`
//! carry their operands pre-decoded ([`operand_parts`]), as the reads do,
//! and run their hits without reading the op array (`$o->p = v` keeps the
//! op index in `d` for the JIT's plan). Any other property instruction
//! carries the op index in `d`; its handler borrows the op from its own
//! handle on the frame's `Rc<Code>` and runs `prop_op_in` on it — the exact entry
//! point `hot::step` uses, so the family cannot diverge from the generic
//! path. `prop_op_in` covers the prop cache, typed-property checks and
//! `__get`/`__set` (it declines when object handlers must run). Every
//! handler may release a value (an old property value, a consumed source)
//! or allocate, so all rows poll; the read into a folded `AssignCv`'s
//! variable also branches past that op.
//! `new` is a call instruction ([`super::calls`]): it prepares the
//! constructor's frame.

use super::{Br, Inst, TOp};
use crate::exec::spec::{
    assign_prop_dim_in, fetch_prop_dim_lean, fetch_prop_dim_rest, fetch_prop_lean,
    incdec_static_prop_in, is_miss_hit, isset_prop_dim_in, prop_op_in, read_hit, store_fetched_in,
};
use crate::opcode::{ClassSpec, FetchMode, Op, OpArray, Operand, PlaceBase};
use crate::vm::Frame;
use std::rc::Rc;

/// Whether `place` is a slot of `code`'s place table (the prop cache is
/// keyed by place; an out-of-range place is a safe miss in `prop_op_in`,
/// but the family only lowers validated slots).
fn place_ok(code: &OpArray, place: u32) -> bool {
    (place as usize) < code.places.len()
}

/// Whether a value operand is in range of `code`'s operand tables.
fn val_ok(code: &OpArray, o: Operand) -> bool {
    match o {
        Operand::Cv(i) => (i as usize) < code.cv_names.len(),
        Operand::Tmp(t) | Operand::TmpKeep(t) => t < code.num_tmps,
        Operand::Lit(l) => (l as usize) < code.literals.len(),
        Operand::Unused => true,
    }
}

/// An operand as a pre-decoded instruction carries it: its kind (0 a
/// variable, 1 a temporary, 2 a literal, 3 a kept temporary, 4 none) and
/// its index ([`operand_of`] is the inverse).
fn operand_parts(o: Operand) -> (u8, u32) {
    match o {
        Operand::Cv(i) => (0, i),
        Operand::Tmp(t) => (1, t),
        Operand::Lit(l) => (2, l),
        Operand::TmpKeep(t) => (3, t),
        Operand::Unused => (4, 0),
    }
}

/// The operand of kind `kind` and index `idx` ([`operand_parts`]).
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // a small select in each handler
fn operand_of(kind: u8, idx: u32) -> Operand {
    match kind {
        0 => Operand::Cv(idx),
        1 => Operand::Tmp(idx),
        2 => Operand::Lit(idx),
        3 => Operand::TmpKeep(idx),
        _ => Operand::Unused,
    }
}

/// The specialised instruction of the op at `i` when this family has one.
/// Only forms `prop_op_in` can complete on a cache hit are lowered:
/// single-op reads (`to` absent), validated places and operands, and
/// `new` of a statically named class.
#[allow(clippy::too_many_lines, clippy::cast_possible_truncation)]
pub(super) fn lower(code: &OpArray, i: usize) -> Option<Inst> {
    let plain = Inst::plain;
    Some(match *code.ops.get(i)? {
        // 1-op read: the result goes to `dst` directly.
        // `store_fetched_in` indexes `f.slots.tmps()[dst]` without a bounds check,
        // so validate `dst` (frames are sized to `num_tmps` by `usable`).
        Op::FetchObjProp {
            place,
            dst,
            to,
            mode,
        } => {
            if mode == FetchMode::List || !place_ok(code, place) || dst >= code.num_tmps {
                return None;
            }
            // `k`: the read is silent (`??`, `isset` mode), for the cold
            // path's answer to a dynamic property the object lacks.
            let k = u8::from(mode == FetchMode::Is);
            match to {
                None => Inst {
                    a: place,
                    b: dst,
                    k,
                    ..plain(TOp::FetchObjProp)
                },
                // `$cv = $obj->prop`: the folded `AssignCv` after the read
                // (`c` jumps past it when the value went into the
                // variable `d`).
                Some(cv) => {
                    if (cv as usize) >= code.cv_names.len() {
                        return None;
                    }
                    Inst {
                        a: place,
                        b: dst,
                        c: super::rel(code, i, u32::try_from(i + 2).ok()?)?,
                        d: cv,
                        k,
                        ..plain(TOp::FetchObjPropTo)
                    }
                }
            }
        }
        // `$obj->prop[dim]` read, pre-decoded: `a` the place, `b` the
        // temporary (low half) and the folded `AssignCv`'s variable plus
        // one (high half; 0: none), `d` and `e` the offset operand
        // ([`dim_operand`]), `k` whether the read is silent (`??`), `c`
        // the jump past a folded `AssignCv` whose variable took the value.
        // `d` of the cold path's op is recovered from the tape position.
        Op::FetchObjPropDim {
            place,
            dim,
            dst,
            to,
            mode,
        } => {
            if mode == FetchMode::List
                || !place_ok(code, place)
                || !val_ok(code, dim)
                || dst >= code.num_tmps
                || dst > 0xffff
                || to.is_some_and(|cv| (cv as usize) >= code.cv_names.len() || cv >= 0xffff)
            {
                return None;
            }
            if dim == Operand::Unused {
                return None;
            }
            let (e, d) = operand_parts(dim);
            let c = match to {
                Some(_) => super::rel(code, i, u32::try_from(i + 2).ok()?)?,
                None => 0,
            };
            Inst {
                a: place,
                b: dst | (to.map_or(0, |cv| cv + 1) << 16),
                c,
                d,
                e,
                k: u8::from(mode == FetchMode::Is),
                ..plain(TOp::FetchObjPropDim)
            }
        }
        // `$obj->prop[dim] = val` / `$obj->prop[] = val`, pre-decoded:
        // `a` the place, `d` and `e` the offset operand ([`dim_operand`];
        // `Unused` for an append), `b` and `k` the value operand
        // ([`operand_of`]), `c` the result's temporary plus one (0:
        // unused). A declined row's op is recovered from the tape
        // position.
        Op::AssignObjPropDim {
            place,
            dim,
            val,
            dst,
        } => {
            if !place_ok(code, place)
                || !val_ok(code, dim)
                || !val_ok(code, val)
                || dst.is_some_and(|d| d >= code.num_tmps || d == u32::MAX)
            {
                return None;
            }
            let (e, d) = operand_parts(dim);
            let (k, b) = operand_parts(val);
            Inst {
                a: place,
                b,
                c: dst.map_or(0, |d| d + 1),
                d,
                e,
                k,
                ..plain(TOp::AssignObjPropDim)
            }
        }
        // `isset($obj->prop[dim])` / `empty(...)`, pre-decoded: `a` the
        // place, `d` and `e` the offset operand ([`dim_operand`]), `b` the
        // temporary, `k` whether it is `empty()`.
        Op::IssetObjPropDim {
            place,
            dim,
            dst,
            empty,
        } => {
            if !place_ok(code, place) || !val_ok(code, dim) || dst >= code.num_tmps {
                return None;
            }
            let (e, d) = operand_parts(dim);
            Inst {
                a: place,
                b: dst,
                d,
                e,
                k: u8::from(empty),
                ..plain(TOp::IssetObjPropDim)
            }
        }
        // `$obj->prop = val`, pre-decoded: `a` the place, `b` and `e` the
        // value operand ([`val_operand`]), `c` the result's temporary plus
        // one (0: unused). `d` stays the op's index (the JIT's plan reads
        // the op back from it).
        Op::AssignObjProp { place, val, dst } => {
            if !place_ok(code, place)
                || !val_ok(code, val)
                || dst.is_some_and(|d| d >= code.num_tmps || d == u32::MAX)
            {
                return None;
            }
            // (`Unused`, an error form, is declined by the handler.)
            let (e, b) = operand_parts(val);
            Inst {
                a: place,
                b,
                c: dst.map_or(0, |d| d + 1),
                d: i as u32,
                e,
                ..plain(TOp::AssignObjProp)
            }
        }
        // `.=` (`spec::concat_prop_in`): the number cases' row cannot take
        // it.
        Op::AssignOpObjProp {
            place,
            op: php_runtime::BinaryOp::Concat,
            val,
            dst,
        } => {
            if !place_ok(code, place)
                || !val_ok(code, val)
                || dst.is_some_and(|d| d >= code.num_tmps)
            {
                return None;
            }
            Inst {
                a: place,
                d: i as u32,
                ..plain(TOp::ConcatObjProp)
            }
        }
        Op::AssignOpObjProp { place, val, .. } => {
            if !place_ok(code, place) || !val_ok(code, val) {
                return None;
            }
            Inst {
                a: place,
                d: i as u32,
                ..plain(TOp::AssignOpObjProp)
            }
        }
        Op::IncDecObjProp { place, .. } => {
            if !place_ok(code, place) {
                return None;
            }
            Inst {
                a: place,
                d: i as u32,
                ..plain(TOp::IncDecObjProp)
            }
        }
        Op::IssetObjProp { place, .. } => {
            if !place_ok(code, place) {
                return None;
            }
            Inst {
                a: place,
                d: i as u32,
                ..plain(TOp::IssetObjProp)
            }
        }
        // `Class::$name++` and its kin (`ZEND_PRE_INC_STATIC_PROP` & co.):
        // the generic `IncDec` of a place that is a static property and
        // nothing more.
        Op::IncDec { place, dst, .. } => {
            let p = code.places.get(place as usize)?;
            if !matches!(p.base, PlaceBase::StaticProp { .. }) || !p.segs.is_empty() {
                return None;
            }
            if dst.is_some_and(|d| d >= code.num_tmps) {
                return None;
            }
            Inst {
                a: place,
                d: i as u32,
                ..plain(TOp::IncDecStatic)
            }
        }
        // `$this::NAME`: the `FetchThis` and the class-constant read of
        // its temporary (`p`) right after it, as one instruction that
        // reads the frame's `$this` where it is. The constant's name
        // literal is in `a`, the result temporary in `b`.
        Op::FetchThis { dst: this_tmp } => {
            let (name, dst, to) = match *code.ops.get(i + 1)? {
                Op::FetchClassConst {
                    class: ClassSpec::Dyn(Operand::Tmp(t)),
                    name: Operand::Lit(name),
                    dst,
                } if t == this_tmp => (name, dst, None),
                Op::FetchClassConstTo {
                    class: ClassSpec::Dyn(Operand::Tmp(t)),
                    name,
                    dst,
                    to,
                } if t == this_tmp => (name, dst, Some(to)),
                // `$this` as a value (`return $this;`, `f($this)`,
                // `[$this, 'm']`): the object into its temporary.
                _ if this_tmp < code.num_tmps => {
                    return Some(Inst {
                        b: this_tmp,
                        ..plain(TOp::FetchThisT)
                    })
                }
                _ => return None,
            };
            if dst >= code.num_tmps || this_tmp >= code.num_tmps {
                return None;
            }
            match to {
                None => Inst {
                    a: name,
                    b: dst,
                    p: this_tmp as usize,
                    ..plain(TOp::ThisConst)
                },
                // With the folded `AssignCv` after the two ops (`c` jumps
                // past it when the value went into the variable `d`).
                Some(cv) => {
                    if (cv as usize) >= code.cv_names.len() {
                        return None;
                    }
                    Inst {
                        a: name,
                        b: dst,
                        c: super::rel(code, i, u32::try_from(i + 3).ok()?)?,
                        d: cv,
                        p: this_tmp as usize,
                        ..plain(TOp::ThisConstTo)
                    }
                }
            }
        }
        _ => return None,
    })
}

/// `$o->p .= v` ([`TOp::ConcatObjProp`], the op at `inst.d`) on a property
/// cache hit (`spec::concat_prop_in`). Declines anything else, having
/// changed nothing: `hot::step_ext`, then the generic op.
///
/// # Safety
/// As [`prop_in`].
#[inline(never)]
pub(super) unsafe fn concat_prop(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    // A handle of its own on the op array, as in `prop_in`.
    let code = Rc::clone(f.code());
    let Some(&Op::AssignOpObjProp {
        place, val, dst, ..
    }) = code.ops.get(inst.d as usize)
    else {
        std::hint::cold_path();
        return false;
    };
    crate::exec::spec::concat_prop_in(f, place, val, dst)
}

/// `ZEND_FETCH_THIS` ([`TOp::FetchThisT`]): the frame's `$this` into
/// temporary `inst.b` (one more reference to the object). Declines without
/// `$this`, having changed nothing: the generic op throws "Using $this
/// when not in object context".
///
/// # Safety
/// As [`prop_in`].
#[inline(never)]
pub(super) unsafe fn fetch_this(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    let Some(this) = f.this_ref() else {
        std::hint::cold_path();
        return false;
    };
    let v = php_runtime::Value::Object(this.clone());
    crate::exec::hot::set_tmp_in(f, inst.b, v);
    true
}

/// `++`/`--` of a static property ([`TOp::IncDecStatic`], the op at
/// `inst.d`) on a cache hit (`spec::incdec_static_prop_in`): an untyped
/// property holding an int or a float. Declines anything else, having
/// changed nothing: the generic `IncDec` walks the place.
///
/// # Safety
/// As [`prop_in`].
#[inline(never)]
pub(super) unsafe fn incdec_static(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    // A handle of its own on the op array, as in `prop_in`.
    let code = Rc::clone(f.code());
    let Some(&Op::IncDec { place, kind, dst }) = code.ops.get(inst.d as usize) else {
        std::hint::cold_path();
        return false;
    };
    incdec_static_prop_in(f, place, kind, dst)
}

/// The value of `$this::NAME` for a [`TOp::ThisConst`] instruction on a
/// hit of the constant's cache for the class of the frame's `$this`
/// (`rtcache::class_const_hit_obj_in`). `None` (the two ops then run one
/// after the other) without a `$this`, on a miss, and when the temporary
/// the ops pass the object through holds a value the `FetchThis` would
/// release.
fn this_const_value(f: &Frame, inst: &Inst) -> Option<php_runtime::Value> {
    if !(f.slots.tmps().get(inst.p)?).ty_in(
        php_runtime::tymask::NULL
            | php_runtime::tymask::BOOL
            | php_runtime::tymask::LONG
            | php_runtime::tymask::DOUBLE,
    ) {
        return None;
    }
    crate::rtcache::class_const_hit_obj_in(f, f.this()?, inst.a)
}

/// `$this::NAME` into its temporary `b` ([`this_const_value`]).
///
/// # Safety
/// As [`prop_in`]; `b` is a temporary of the frame.
#[inline(never)]
pub(super) unsafe fn this_const(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    let Some(v) = this_const_value(f, inst) else {
        return false;
    };
    store_fetched_in(f, inst.b, None, v);
    true
}

/// `$cv = $this::NAME`, as [`this_const`]: into the variable `d` of the
/// folded `AssignCv` when that holds nothing to release (the jump past
/// it), else into the temporary `b` (falling through to the `AssignCv`).
///
/// # Safety
/// As [`this_const`]; `d` is a variable of the frame.
#[inline(never)]
pub(super) unsafe fn this_const_to(frame: *mut Frame, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    let Some(v) = this_const_value(f, inst) else {
        std::hint::cold_path();
        return Br::Decline;
    };
    if store_fetched_in(f, inst.b, Some(inst.d), v) {
        Br::Jump
    } else {
        Br::Fall
    }
}

/// The handler of the property rows but the reads and `.=`: a dispatch on
/// the row's op and nothing else, so that it keeps no frame of its own and
/// each arm is a tail call. `$o->p = v` and `$o->p++` run in handlers of
/// their own (their hit paths in a small frame each); the others run
/// `prop_op_in` on their op ([`prop_other`]).
///
/// # Safety
/// `inst` is an instruction [`lower`] built for `frame`, the current frame.
#[inline(never)]
pub(super) unsafe fn prop_in(frame: *mut Frame, inst: &Inst) -> bool {
    match inst.op {
        // SAFETY: the caller's contract, for each arm.
        TOp::AssignObjProp => unsafe { assign_prop(frame, inst) },
        TOp::IncDecObjProp => unsafe { incdec_prop(frame, inst) },
        _ => unsafe { prop_other(frame, inst) },
    }
}

/// Runs `prop_op_in` on the op at `inst.d` (`op=` of a number,
/// `isset()`/`empty()`).
///
/// # Safety
/// As [`prop_in`].
#[inline(never)]
unsafe fn prop_other(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    // A handle of its own on the op array: the op is borrowed from it while
    // the frame is borrowed mutably (no copy of the op).
    let code = Rc::clone(f.code());
    let i = inst.d as usize;
    let Some(op) = code.ops.get(i) else {
        return false;
    };
    let mut ip = i;
    prop_op_in(f, op, &mut ip)
}

/// `Op::AssignObjProp` (`ZEND_ASSIGN_OBJ` with a plain `OP_DATA` on a
/// cache hit): the op's operands, pre-decoded by `lower` into the
/// instruction (the op array is not read), and the hit is `prop_op_in`'s
/// arm for the op (`Frame::prop_assign_hit`), its plainest case inline.
/// Declines what that arm declines, having changed nothing.
///
/// # Safety
/// As [`prop_in`]; `inst` is an `AssignObjProp` instruction `lower` built.
#[inline(never)]
unsafe fn assign_prop(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    // The value operand is in `b` (index) and `e` (kind).
    f.prop_assign_hit(inst.a, operand_of(inst.e, inst.b), inst.c.checked_sub(1))
}

/// `Op::IncDecObjProp` (`ZEND_PRE_INC_OBJ` & co. on a cache hit), as
/// [`assign_prop`]: `prop_op_in`'s arm for the op
/// (`Frame::prop_incdec_hit`) on operands copied out of the op array.
///
/// # Safety
/// As [`prop_in`]; `inst.d` is the index of an `Op::IncDecObjProp`.
#[inline(never)]
unsafe fn incdec_prop(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    let Some(&Op::IncDecObjProp { place, kind, dst }) = f.code().ops.get(inst.d as usize) else {
        return false;
    };
    f.prop_incdec_hit(place, kind, dst)
}

/// `Op::FetchObjProp` (`ZEND_FETCH_OBJ_R` / `_IS` on a cache hit) into
/// its temporary `b`: `fetch_prop_lean`, the hit `prop_op_in` takes, without
/// going through the op. Declines a miss (the generic op: magic, a
/// lazy object, an uninitialized or undeclared property).
///
/// # Safety
/// As [`prop_in`]; `a` is the op's place and `b` its temporary.
#[inline(never)]
pub(super) unsafe fn fetch_prop(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    if fetch_prop_lean(f, inst.a, inst.b, None).is_some() {
        return true;
    }
    fetch_prop_cold(f, inst)
}

/// The hits [`fetch_prop`]'s lean form leaves (a dynamic property, a
/// reference in the slot or the base, a temporary holding a value to
/// release), out of line.
#[inline(never)]
fn fetch_prop_cold(f: &mut Frame, inst: &Inst) -> bool {
    // (The plain read was just tried: the general hit.)
    let v = match read_hit(f, inst.a) {
        Some(v) => v,
        // `$obj->undeclared ?? x` of an object without it: null.
        None if inst.k != 0 && is_miss_hit(f, inst.a) => php_runtime::Value::Null,
        None => return false,
    };
    store_fetched_in(f, inst.b, None, v);
    true
}

/// `Op::AssignObjPropDim` (`ZEND_FETCH_OBJ_W` + `ZEND_ASSIGN_DIM` on a
/// property cache hit): the store into the array a declared property
/// holds, in the frame alone (`assign_prop_dim_in`), where it ran through
/// the VM (`run_vm_op`) before: a parser's stack writes
/// (`$this->semStack[$pos] = $v`). Declines a miss.
///
/// # Safety
/// As [`prop_in`]; `inst` is an `AssignObjPropDim` instruction `lower`
/// built (its operands pre-decoded: the op array is not read).
#[inline(never)]
pub(super) unsafe fn assign_prop_dim(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    assign_prop_dim_in(
        f,
        inst.a,
        dim_operand(inst),
        operand_of(inst.k, inst.b),
        inst.c.checked_sub(1),
    )
}

/// `Op::IssetObjPropDim` on a property cache hit, as [`assign_prop_dim`]
/// (`isset_prop_dim_in`).
///
/// # Safety
/// As [`prop_in`]; `inst` is an `IssetObjPropDim` instruction `lower`
/// built.
#[inline(never)]
pub(super) unsafe fn isset_prop_dim(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    isset_prop_dim_in(f, inst.a, dim_operand(inst), inst.b, inst.k != 0)
}

/// The offset operand a `FetchObjPropDim`, `AssignObjPropDim` or
/// `IssetObjPropDim` instruction carries in `d` (index) and `e` (kind), as
/// `lower` wrote them.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // a small select in each handler
fn dim_operand(inst: &Inst) -> Operand {
    operand_of(inst.e, inst.d)
}

/// `Op::FetchObjPropDim` (`ZEND_FETCH_OBJ_R` then `ZEND_FETCH_DIM_R`, or
/// the `_IS` pair, on a property cache hit): the element of the array a
/// declared property holds, into the read's temporary or the variable of
/// the `AssignCv` folded behind it (then the jump past that op), in the
/// frame alone (`fetch_prop_dim_lean`: the element copied straight from
/// the array into its destination). A parser's table reads
/// (`$this->action[$idx]`) ran through the VM (`run_vm_op`) before. The
/// other hits are [`fetch_prop_dim_cold`]'s; a miss declines, nothing
/// changed.
///
/// # Safety
/// As [`prop_in`]; the operands are those `lower` validated.
#[inline(never)]
pub(super) unsafe fn fetch_prop_dim(frame: *mut Frame, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    let to = (inst.b >> 16).checked_sub(1);
    match fetch_prop_dim_lean(f, inst.a, dim_operand(inst), inst.b & 0xffff, to) {
        Some(true) => Br::Jump,
        Some(false) => Br::Fall,
        // SAFETY: the caller's contract.
        None => unsafe { fetch_prop_dim_cold(frame, inst) },
    }
}

/// The hits [`fetch_prop_dim`]'s lean form leaves (`fetch_prop_dim_rest`),
/// out of line so that its operands are not kept alive across the lean
/// read.
///
/// # Safety
/// As [`fetch_prop_dim`].
#[cold]
#[inline(never)]
unsafe fn fetch_prop_dim_cold(frame: *mut Frame, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    let to = (inst.b >> 16).checked_sub(1);
    let mode = if inst.k == 0 {
        FetchMode::Read
    } else {
        FetchMode::Is
    };
    match fetch_prop_dim_rest(f, inst.a, dim_operand(inst), inst.b & 0xffff, to, mode) {
        Some(true) => Br::Jump,
        Some(false) => Br::Fall,
        None => {
            std::hint::cold_path();
            Br::Decline
        }
    }
}

/// `Op::FetchObjProp` into its folded `AssignCv`'s variable `d` (`$cv =
/// $obj->prop`), as [`fetch_prop`]: the value goes into the variable when
/// that holds nothing to release (`store_fetched_in`; the jump past the
/// `AssignCv`), else into the read's temporary `b` (falling through to the
/// `AssignCv`, which stores it).
///
/// # Safety
/// As [`fetch_prop`]; `d` is a variable of the frame.
#[inline(never)]
pub(super) unsafe fn fetch_prop_to(frame: *mut Frame, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    match fetch_prop_lean(f, inst.a, inst.b, Some(inst.d)) {
        Some(true) => Br::Jump,
        Some(false) => Br::Fall,
        None => fetch_prop_to_cold(f, inst),
    }
}

/// The hits [`fetch_prop_to`]'s lean form leaves, as [`fetch_prop_cold`].
#[inline(never)]
#[cold]
fn fetch_prop_to_cold(f: &mut Frame, inst: &Inst) -> Br {
    let v = match read_hit(f, inst.a) {
        Some(v) => v,
        None if inst.k != 0 && is_miss_hit(f, inst.a) => php_runtime::Value::Null,
        None => return Br::Decline,
    };
    if store_fetched_in(f, inst.b, Some(inst.d), v) {
        Br::Jump
    } else {
        Br::Fall
    }
}

#[cfg(test)]
mod tests {
    use super::{dim_operand, operand_of, operand_parts};
    use crate::compiler::{compile, CompileOptions};
    use crate::exec::tape::{lower, TOp};
    use crate::opcode::{Op, Operand};
    use std::rc::Rc;

    /// Every operand kind survives its pre-decoding.
    #[test]
    fn operands_round_trip() {
        for o in [
            Operand::Cv(3),
            Operand::Tmp(7),
            Operand::Lit(11),
            Operand::TmpKeep(2),
            Operand::Unused,
        ] {
            let (kind, idx) = operand_parts(o);
            assert_eq!(operand_of(kind, idx), o);
        }
    }

    /// `$o->p = v`, `$o->p[k] = v`, `$o->p[] = v` and `isset($o->p[k])`
    /// lower to instructions that carry the op's own operands (the
    /// handlers no longer read the op array), and `$o->p = v` keeps the
    /// op's index in `d` for the JIT's plan.
    #[test]
    fn property_writes_and_isset_carry_their_operands() {
        let src = "<?php
            function f($o, $k, $v) {
                $o->p = $v;
                $r = $o->q = $k . 'x';
                $o->a[$k] = $v;
                $o->a[] = 1;
                $s = ($o->a['z'] = $v);
                return [isset($o->a[$k]), empty($o->a[0]), $r, $s];
            }";
        let program =
            php_parser::parse(src.as_bytes(), &php_parser::ParseOptions::default()).expect("parse");
        let opts = CompileOptions {
            filename: "t.php".into(),
            ..CompileOptions::default()
        };
        let unit = compile(&program, Rc::from(src.as_bytes()), opts).expect("compile");
        let funcs = unit.decls.functions.borrow();
        let code = &funcs.first().expect("f").code;
        let tape = lower(code);
        let mut seen = [0usize; 3];
        for (i, op) in code.ops.iter().enumerate() {
            let inst = &tape[i];
            match *op {
                Op::AssignObjProp { place, val, dst } if inst.op == TOp::AssignObjProp => {
                    seen[0] += 1;
                    assert_eq!(inst.a, place);
                    assert_eq!(operand_of(inst.e, inst.b), val);
                    assert_eq!(inst.c.checked_sub(1), dst);
                    assert_eq!(inst.d as usize, i);
                }
                Op::AssignObjPropDim {
                    place,
                    dim,
                    val,
                    dst,
                } if inst.op == TOp::AssignObjPropDim => {
                    seen[1] += 1;
                    assert_eq!(inst.a, place);
                    assert_eq!(dim_operand(inst), dim);
                    assert_eq!(operand_of(inst.k, inst.b), val);
                    assert_eq!(inst.c.checked_sub(1), dst);
                }
                Op::IssetObjPropDim {
                    place,
                    dim,
                    dst,
                    empty,
                } if inst.op == TOp::IssetObjPropDim => {
                    seen[2] += 1;
                    assert_eq!(inst.a, place);
                    assert_eq!(dim_operand(inst), dim);
                    assert_eq!(inst.b, dst);
                    assert_eq!(inst.k != 0, empty);
                }
                _ => {}
            }
        }
        // (Each form lowered at least once: `$o->p = v` and its use as a
        // value, the keyed write, the append, `isset` / `empty`.)
        assert!(seen.iter().all(|&n| n > 0), "{seen:?} {:?}", code.ops);
    }
}
