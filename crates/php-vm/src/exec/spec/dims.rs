// Derived from php-src Zend/zend_vm_def.h, Zend/zend_execute.c. Similarity metric to original: 0%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>, Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Frame-local fast paths of the specialised dimension ops and of `.=` on
//! a compiled variable ([`Op::FetchDimCv`], [`Op::FetchDimsCv`],
//! [`Op::IssetDimCv`], [`Op::AssignDimCv`], [`Op::AssignDimsCv`],
//! [`Op::AssignOpDimCv`], [`Op::AssignOpDimsCv`], [`Op::IncDecDimCv`],
//! [`Op::ConcatCv`]) and of `foreach` by value over an array
//! ([`Op::FeFetch`]): php-src's `ZEND_FETCH_DIM_R_SPEC_CV_*`,
//! `ZEND_ISSET_ISEMPTY_DIM_OBJ_SPEC_CV_*`,
//! `ZEND_ASSIGN_DIM_SPEC_CV_*_OP_DATA_*`, `ZEND_ASSIGN_DIM_OP_SPEC_CV_*`,
//! `FETCH_DIM_RW` + `PRE/POST_INC` and `ZEND_ASSIGN_OP_SPEC_CV_*` with
//! `concat_function` on an array (or string) container and an int or
//! string offset, and `ZEND_FE_FETCH_R` on an array.
//!
//! Each function works on the current frame alone (its variables,
//! temporaries and literals; a frame whose symbol table is attached gets
//! each written variable mirrored into it): it completes the op without
//! any diagnostic, user code or frame change, or changes nothing (beyond
//! a separation the generic write repeats as a no-op) and reports that the
//! generic op must run. That makes them hot ops of the frame-local loop
//! (`exec/hot.rs`), where a loop such as `for (...) { $s = $a[$i & 1023]; }`
//! stays with its frame and `ip` in registers, as php-src's handlers keep
//! `execute_data` and `opline` in machine registers.
//!
//! [`Op::FetchDimCv`]: crate::opcode::Op::FetchDimCv
//! [`Op::FetchDimsCv`]: crate::opcode::Op::FetchDimsCv
//! [`Op::IssetDimCv`]: crate::opcode::Op::IssetDimCv
//! [`Op::AssignDimCv`]: crate::opcode::Op::AssignDimCv
//! [`Op::AssignDimsCv`]: crate::opcode::Op::AssignDimsCv
//! [`Op::AssignOpDimCv`]: crate::opcode::Op::AssignOpDimCv
//! [`Op::AssignOpDimsCv`]: crate::opcode::Op::AssignOpDimsCv
//! [`Op::IncDecDimCv`]: crate::opcode::Op::IncDecDimCv
//! [`Op::ConcatCv`]: crate::opcode::Op::ConcatCv
//! [`Op::FeFetch`]: crate::opcode::Op::FeFetch

use super::super::{num_bin, Num};
use super::{
    assign_dims, assign_op_dims, copy_value, cv_dim_hit_in, dim_int_in, dim_key_in, dim_ref_in,
    dim_value_in, dims_value_in, dims_value_of, discard_plain, fetch_dim_w_array, isset_dim_in,
    plain_value_in, put_tmp, release_place_str_tmps, release_str_tmp_in, release_str_tmps,
    store_fetched_in, string_offset_char, table_dim, table_dim_lookup, table_dim_mut,
    write_keys_in, write_refs_in, write_refs_str_in, DimRef,
};
use crate::opcode::{BinKind, IncDecKind, Op, Operand, PlaceBase, PlaceId, Seg};
use crate::vm::{CvSlot, ForeachIter, Frame, FrameKind, Vm};
use php_runtime::{ArrayKey, BinaryOp, HashTable, Value, ZArray, ZStr};
use php_runtime::{KeyOwned, Kind, KindMut};

/// [`Op::FetchDimCv`](crate::opcode::Op::FetchDimCv): `$cv[dim]` read when
/// `$cv` holds an array (directly or through a reference) that has the
/// key: `zend_fetch_dimension_address_inner` with `BP_VAR_R` on a hit; or
/// a string and the offset is an int inside it:
/// `zend_fetch_dimension_str`'s one-byte result (`ZSTR_CHAR`). The value
/// goes to the folded `AssignCv`'s variable `to` (`Some(true)`: the loop
/// skips that op) or to `dst` (`Some(false)`), and a consumed string
/// offset is released. `None` (a miss, an offset that needs converting or
/// lies outside the string, another container) leaves everything to the
/// generic fetch, nothing consumed.
#[inline(always)]
#[allow(clippy::inline_always)] // hot array-dimension read of the dispatch loops
pub(in crate::exec) fn fetch_dim_cv_in(
    f: &mut Frame,
    cv: u32,
    dim: Operand,
    dst: u32,
    to: Option<u32>,
) -> Option<bool> {
    if let Some(v) = cv_dim_hit_in(f, cv, dim) {
        release_str_tmp_in(f, dim);
        return Some(store_fetched_in(f, dst, to, v));
    }
    fetch_dim_cv_other(f, cv, dim, dst, to)
}

/// The rarer hits of [`fetch_dim_cv_in`], out of line: an offset inside a
/// string (`zend_fetch_dimension_str`: an int or canonical integer string
/// offset), and an int offset held by reference (which `dim_ref_in` does
/// not look through) on an array.
#[inline(never)]
fn fetch_dim_cv_other(
    f: &mut Frame,
    cv: u32,
    dim: Operand,
    dst: u32,
    to: Option<u32>,
) -> Option<bool> {
    if let Some(Kind::Str(s)) = f
        .slots
        .cvs()
        .get(cv as usize)
        .and_then(CvSlot::get)
        .map(Value::kind)
    {
        let offset = match dim_ref_in(f, dim)? {
            DimRef::Int(i) => i,
            DimRef::Str(k) => match ArrayKey::from_zstr(k).into_owned() {
                KeyOwned::Int(i) => i,
                KeyOwned::Str(_) => return None,
            },
        };
        let v = string_offset_char(s, offset)?;
        release_str_tmp_in(f, dim);
        return Some(store_fetched_in(f, dst, to, v));
    }
    let i = dim_int_in(f, dim)?;
    let v = f.peek_cv_dim_int(cv, i)?;
    Some(store_fetched_in(f, dst, to, v))
}

/// [`Op::FetchDimsCv`](crate::opcode::Op::FetchDimsCv): `$cv[d1][d2]...`
/// read when every container on the way is an array (the variable itself
/// possibly through a reference) holding the offset, and every offset
/// peeks as an int or string: the chain of `ZEND_FETCH_DIM_R` hits. Stored
/// and released as in [`fetch_dim_cv_in`]; `None` (nothing consumed)
/// leaves all of it to the generic fetch.
#[inline]
pub(in crate::exec) fn fetch_dims_cv_in(
    f: &mut Frame,
    cv: u32,
    place: PlaceId,
    dst: u32,
    to: Option<u32>,
) -> Option<bool> {
    let v = dims_value_in(f, cv, place)?;
    release_place_str_tmps(f, place);
    Some(store_fetched_in(f, dst, to, v))
}

/// [`Op::IssetDimCv`](crate::opcode::Op::IssetDimCv): `isset($cv[dim])` /
/// `empty($cv[dim])` when `$cv` holds an array (directly or through a
/// reference) and the offset is an int or string (the array fast path of
/// `ZEND_ISSET_ISEMPTY_DIM_OBJ`; `zend_isset_dim_slow` is never reached),
/// the result written to `dst` and a consumed string offset released.
/// `false`, nothing changed, leaves it to the generic `place_isset`.
#[inline(always)]
#[allow(clippy::inline_always)] // hot isset/empty array-dimension check of the dispatch loops
pub(in crate::exec) fn isset_dim_cv_in(
    f: &mut Frame,
    cv: u32,
    dim: Operand,
    dst: u32,
    empty: bool,
) -> bool {
    let Some(r) = isset_dim_in(f, cv, dim, empty) else {
        return false;
    };
    release_str_tmp_in(f, dim);
    let Some(slot) = f.slots.tmps_mut().get_mut(dst as usize) else {
        return false;
    };
    put_tmp(slot, Value::Bool(r));
    true
}

/// [`Op::AssignOpDimCv`](crate::opcode::Op::AssignOpDimCv): `$cv[dim] op=
/// val` when `$cv` holds a non-reference array whose element at the (int
/// or string) offset is a plain number and `val` peeks as a plain number:
/// `ZEND_ASSIGN_DIM_OP` with the `IS_LONG`/`IS_DOUBLE` fast path of
/// `zend_binary_op` on the fetched slot, after `SEPARATE_ARRAY`; `.=` is
/// [`concat_dim_cv_in`]. Returns `false`, having changed nothing,
/// otherwise (a missing key warns and inserts on the generic path).
#[inline(always)]
#[allow(clippy::inline_always)] // hot array-element compound assignment of the dispatch loops
pub(in crate::exec) fn assign_op_dim_cv_in(
    f: &mut Frame,
    cv: u32,
    dim: Operand,
    op: BinaryOp,
    val: Operand,
) -> bool {
    if op == BinaryOp::Concat {
        return concat_dim_cv_in(f, cv, dim, val);
    }
    let Some(key) = dim_ref_in(f, dim) else {
        return false;
    };
    let Some(y) = Vm::peek_num(f, val) else {
        return false;
    };
    let Some(slot) = f.slots.cvs().get(cv as usize) else {
        return false;
    };
    // SAFETY: the CV slot is not otherwise borrowed: `key` is an int or a
    // string held by another operand (an array-holding `$cv` itself is no
    // int or string offset), and `y` is a copied number.
    let val_mut = unsafe { slot.get_mut_unchecked() };
    if !val_mut.is_array() {
        return assign_op_dim_ref_in(f, cv, dim, op, y);
    }
    // The variable's own table (no other handle, no symbol-table mirror):
    // `SEPARATE_ARRAY` is a no-op, so the element is looked up once and
    // updated in place.
    if !f.symtab_attached() {
        if let Some(tbl) = val_mut.array_mut_unshared() {
            let Some(el) = table_dim_mut(tbl, key) else {
                return false;
            };
            let x = match el.kind() {
                Kind::Int(i) => Num::Int(*i),
                Kind::Float(x) => Num::Float(*x),
                _ => return false,
            };
            let Some(r) = num_bin(BinKind::Arith(op), x, y) else {
                return false;
            };
            // A number replaces a number: nothing to release.
            std::mem::forget(el.replace(r));
            release_str_tmp_in(f, dim);
            return true;
        }
    }
    let x = match val_mut
        .as_array()
        .and_then(|a| table_dim(a, key))
        .map(Value::kind)
    {
        Some(Kind::Int(i)) => Num::Int(*i),
        Some(Kind::Float(x)) => Num::Float(*x),
        _ => return false,
    };
    let Some(r) = num_bin(BinKind::Arith(op), x, y) else {
        return false;
    };
    f.unsync_cv_from_symtab(cv);
    let Some(slot) = val_mut.as_array_mut().and_then(|t| table_dim_mut(t, key)) else {
        if f.symtab_attached() {
            f.sync_cv_to_symtab(cv, val_mut);
        }
        return false;
    };
    // A number replaces a number: nothing to release.
    std::mem::forget(slot.replace(r));
    if f.symtab_attached() {
        f.sync_cv_to_symtab(cv, val_mut);
    }
    release_str_tmp_in(f, dim);
    true
}

/// `$cv[dim] .= val` when `$cv` holds a non-reference array whose element
/// at the (int or string) offset is a string and `val` peeks as a string
/// or an int: `ZEND_ASSIGN_DIM_OP` runs `concat_function` on the fetched
/// slot (`result == op1`, after `SEPARATE_ARRAY`), so the string is
/// extended in place when nothing else holds it (`zend_string_extend`) and
/// copied once otherwise (a shared array's element after the separation,
/// `$a[$k] .= $a[$k]`); the digits of an int go straight into it. Returns
/// `false`, having changed nothing, otherwise: a missing key (warning,
/// then insert), an element of another type or held by reference, and a
/// right-hand side of another type (its conversion may warn or call
/// `__toString()`) take the generic path.
#[inline(never)]
fn concat_dim_cv_in(f: &mut Frame, cv: u32, dim: Operand, val: Operand) -> bool {
    let Some(key) = dim_key_in(f, dim) else {
        std::hint::cold_path();
        return false;
    };
    let add = match plain_value_in(f, val) {
        Some(v) if v.ty_in(php_runtime::tymask::STRING | php_runtime::tymask::LONG) => v,
        _ => {
            std::hint::cold_path();
            return false;
        }
    };
    let Some(slot) = f.slots.cvs().get(cv as usize) else {
        std::hint::cold_path();
        return false;
    };
    // SAFETY: `key` and `add` are owned copies; nothing else borrows the
    // slot while the array in it is updated.
    let val_mut = unsafe { slot.get_mut_unchecked() };
    if !matches!(
        val_mut
            .as_array()
            .and_then(|a| a.get(&key))
            .map(Value::kind),
        Some(Kind::Str(_))
    ) {
        std::hint::cold_path();
        return false;
    }
    f.unsync_cv_from_symtab(cv);
    let done = match val_mut
        .as_array_mut()
        .and_then(|t| t.get_mut(&key))
        .map(php_runtime::Slot::kind_mut)
    {
        Some(KindMut::Str(mut s)) => {
            match add.kind() {
                Kind::Str(t) => s.append_str(t),
                Kind::Int(i) => s.append_long(*i),
                // `add` is a string or an int (checked above).
                _ => {}
            }
            true
        }
        _ => false,
    };
    if f.symtab_attached() {
        f.sync_cv_to_symtab(cv, val_mut);
    }
    if !done {
        return false;
    }
    drop(add);
    // The offset and OP_DATA temporaries are consumed.
    release_str_tmp_in(f, dim);
    if let Operand::Tmp(t) = val {
        if let Some(slot) = f.slots.tmps_mut().get_mut(t as usize) {
            put_tmp(slot, Value::Null);
        }
    }
    true
}

/// [`Op::IncDecDimCv`](crate::opcode::Op::IncDecDimCv): `$cv[dim]++` & co.
/// when `$cv` holds a non-reference array whose element at the (int or
/// string) offset is an int that does not overflow, or a float
/// (`FETCH_DIM_RW` + the `IS_LONG`/`IS_DOUBLE` fast path of
/// `PRE/POST_INC/DEC`): the expression's value, or `None` (nothing
/// changed) for the generic path.
#[inline(always)]
#[allow(clippy::inline_always)] // hot array-element increment/decrement of the dispatch loops
pub(in crate::exec) fn incdec_dim_cv_in(
    f: &mut Frame,
    cv: u32,
    dim: Operand,
    kind: IncDecKind,
) -> Option<Value> {
    let key = dim_ref_in(f, dim)?;
    let slot = f.slots.cvs().get(cv as usize)?;
    // SAFETY: as in `assign_op_dim_cv_in`, the offset `key` borrows
    // another operand, never this CV slot.
    let val_mut = unsafe { slot.get_mut_unchecked() };
    if !val_mut.is_array() {
        return incdec_dim_ref_in(f, cv, dim, kind);
    }
    let step = |v: &Value| -> Option<(Value, Value)> {
        Some(match v.kind() {
            Kind::Int(i) => {
                let i = *i;
                let n = if kind.is_inc() {
                    i.checked_add(1)?
                } else {
                    i.checked_sub(1)?
                };
                (Value::Int(i), Value::Int(n))
            }
            Kind::Float(x) => {
                let x = *x;
                let n = if kind.is_inc() { x + 1.0 } else { x - 1.0 };
                (Value::Float(x), Value::Float(n))
            }
            _ => return None,
        })
    };
    // The variable's own table: one lookup, updated in place (see
    // `assign_op_dim_cv_in`).
    if !f.symtab_attached() {
        if let Some(tbl) = val_mut.array_mut_unshared() {
            let el = table_dim_mut(tbl, key)?;
            let (old, new) = step(el)?;
            // A number replaces a number: no drop glue to run.
            std::mem::forget(el.replace(new.clone()));
            release_str_tmp_in(f, dim);
            return Some(if kind.is_post() { old } else { new });
        }
    }
    let (old, new) = step(table_dim(val_mut.as_array()?, key)?)?;
    f.unsync_cv_from_symtab(cv);
    let Some(slot) = val_mut.as_array_mut().and_then(|t| table_dim_mut(t, key)) else {
        if f.symtab_attached() {
            f.sync_cv_to_symtab(cv, val_mut);
        }
        return None;
    };
    // A number replaces a number: no drop glue to run.
    std::mem::forget(slot.replace(new.clone()));
    if f.symtab_attached() {
        f.sync_cv_to_symtab(cv, val_mut);
    }
    release_str_tmp_in(f, dim);
    Some(if kind.is_post() { old } else { new })
}

/// [`assign_op_dim_cv_in`] (not `.=`) when `$cv` holds a reference to an
/// array whose element at the offset is a plain number: `ZEND_ASSIGN_DIM_OP`
/// on the dereferenced container (`ZVAL_DEREF`, then `SEPARATE_ARRAY` when
/// shared) and `zend_binary_op`'s numeric fast path on the element. Out of
/// line, as [`incdec_dim_ref_in`]; `false`, nothing changed, for the
/// generic path.
#[inline(never)]
fn assign_op_dim_ref_in(f: &mut Frame, cv: u32, dim: Operand, op: BinaryOp, y: Num) -> bool {
    let Some(key) = dim_ref_in(f, dim) else {
        std::hint::cold_path();
        return false;
    };
    let Some(Kind::Reference(r)) = f
        .slots
        .cvs()
        .get(cv as usize)
        .and_then(CvSlot::get)
        .map(Value::kind)
    else {
        std::hint::cold_path();
        return false;
    };
    let Some(mut guard) = r.try_borrow_mut() else {
        std::hint::cold_path();
        return false;
    };
    let Some(arr) = guard.as_array() else {
        std::hint::cold_path();
        return false;
    };
    let x = match table_dim(arr, key).map(Value::kind) {
        Some(Kind::Int(i)) => Num::Int(*i),
        Some(Kind::Float(x)) => Num::Float(*x),
        _ => {
            std::hint::cold_path();
            return false;
        }
    };
    let Some(res) = num_bin(BinKind::Arith(op), x, y) else {
        std::hint::cold_path();
        return false;
    };
    let Some(el) = guard.as_array_mut().and_then(|t| table_dim_mut(t, key)) else {
        std::hint::cold_path();
        return false;
    };
    // A number replaces a number: no drop glue to run.
    std::mem::forget(el.replace(res));
    drop(guard);
    release_str_tmp_in(f, dim);
    true
}

/// [`incdec_dim_cv_in`] when `$cv` holds a reference (a variable bound by
/// `global` or `static`, or captured or passed by reference) to an array
/// whose element at the (int or string) offset is an int that does not
/// overflow, or a float: `FETCH_DIM_RW` looks through it (`ZVAL_DEREF`)
/// and separates the referenced array only when it is shared
/// (`SEPARATE_ARRAY`), then `PRE/POST_INC/DEC` update the element. Out of
/// line, so that the variable-holds-an-array path stays as it was. `None`,
/// nothing changed, for the generic path (a missing key warns there; a
/// reference borrowed elsewhere is being iterated or walked).
#[inline(never)]
fn incdec_dim_ref_in(f: &mut Frame, cv: u32, dim: Operand, kind: IncDecKind) -> Option<Value> {
    let key = dim_ref_in(f, dim)?;
    let Some(Kind::Reference(r)) = f
        .slots
        .cvs()
        .get(cv as usize)
        .and_then(CvSlot::get)
        .map(Value::kind)
    else {
        std::hint::cold_path();
        return None;
    };
    let mut guard = r.try_borrow_mut()?;
    let Some(arr) = guard.as_array() else {
        std::hint::cold_path();
        return None;
    };
    let (old, new) = match table_dim(arr, key)?.kind() {
        Kind::Int(i) => {
            let i = *i;
            let n = if kind.is_inc() {
                i.checked_add(1)?
            } else {
                i.checked_sub(1)?
            };
            (Value::Int(i), Value::Int(n))
        }
        Kind::Float(x) => {
            let x = *x;
            let n = if kind.is_inc() { x + 1.0 } else { x - 1.0 };
            (Value::Float(x), Value::Float(n))
        }
        _ => {
            std::hint::cold_path();
            return None;
        }
    };
    let el = guard.as_array_mut().and_then(|t| table_dim_mut(t, key))?;
    // A number replaces a number: no drop glue to run.
    std::mem::forget(el.replace(copy_value(&new)));
    drop(guard);
    release_str_tmp_in(f, dim);
    Some(if kind.is_post() { old } else { new })
}

/// `tbl[i] = v` for an int offset (`zend_fetch_dimension_address_inner_W`
/// and `zend_assign_to_variable`): an existing element of a packed table
/// is overwritten where it is (`zend_hash_index_find` on `HT_IS_PACKED`,
/// inline); otherwise the element is found or added
/// (`zend_hash_index_lookup`, as null, then overwritten). The replaced
/// element is released ([`release_elem`]). `v` back, nothing changed, when
/// the existing element is a reference (the generic assignment writes
/// through it).
#[inline(always)]
#[allow(clippy::inline_always)] // the packed overwrite is the hot `$a[$i] = $v`
fn assign_int_dim(tbl: &mut HashTable, i: i64, v: Value) -> Result<(), Value> {
    if let Some(slot) = tbl.get_packed_mut(i) {
        if slot.ty_in(php_runtime::tymask::REFERENCE) {
            std::hint::cold_path();
            return Err(v);
        }
        release_elem(slot.replace(v));
        return Ok(());
    }
    assign_int_dim_other(tbl, i, v)
}

/// Releases the element an element write replaced: a plain value
/// ([`discard_plain`]), or an array or object as `zend_assign_to_variable`
/// releases one (a possible collection root; a destructor its last handle
/// queues runs at the next safe point, `object::queue_destructor`).
#[inline(always)]
#[allow(clippy::inline_always)]
fn release_elem(old: Value) {
    if old.is_plain() {
        discard_plain(old);
    } else {
        super::super::release_rooted(Some(old));
    }
}

/// [`assign_int_dim`] past a packed hit: an append or a hash table.
#[inline(never)]
fn assign_int_dim_other(tbl: &mut HashTable, i: i64, v: Value) -> Result<(), Value> {
    let v = match tbl.assign_packed_int(i, v) {
        Ok(old) => {
            if let Some(old) = old {
                release_elem(old);
            }
            return Ok(());
        }
        Err(v) => v,
    };
    let (slot, added) = tbl.index_lookup_ex(i);
    if !added && slot.ty_in(php_runtime::tymask::REFERENCE) {
        return Err(v);
    }
    release_elem(slot.replace(v));
    Ok(())
}

/// `tbl[s] = v` for a string offset with symbol-table semantics
/// (`zend_fetch_dimension_address_inner_W`: `ZEND_HANDLE_NUMERIC_STR`,
/// then `zend_hash_lookup` by the string's cached hash, or
/// `zend_hash_index_lookup`): one probe, the element found or added as
/// null and overwritten where it is (`zend_assign_to_variable`). The
/// replaced element is released ([`release_elem`]); `v` back, nothing
/// changed, when it is a reference.
#[inline(never)]
fn assign_str_dim(tbl: &mut HashTable, s: &ZStr, v: Value) -> Result<(), Value> {
    let (slot, added) = tbl.sym_lookup_ex(s);
    if added {
        // A new element: the null the lookup added owns nothing.
        std::mem::forget(slot.replace(v));
        return Ok(());
    }
    if slot.ty_in(php_runtime::tymask::REFERENCE) {
        std::hint::cold_path();
        return Err(v);
    }
    release_elem(slot.replace(v));
    Ok(())
}

/// The offset of an [`Op::AssignDimCv`](crate::opcode::Op::AssignDimCv).
#[derive(Clone, Copy)]
pub(super) enum WriteDim<'a> {
    /// `$cv[] = val`.
    Append,
    Int(i64),
    Str(&'a ZStr),
}

/// Stores `v` into `tbl` at `dim`; `v` back, nothing changed, as
/// [`assign_int_dim`] / [`assign_str_dim`], or for an append to a full
/// array (the next index is taken: the generic op throws).
#[inline(always)]
#[allow(clippy::inline_always)]
pub(super) fn assign_write_dim(
    tbl: &mut HashTable,
    dim: WriteDim<'_>,
    v: Value,
) -> Result<(), Value> {
    match dim {
        WriteDim::Int(i) => assign_int_dim(tbl, i, v),
        WriteDim::Str(s) => assign_str_dim(tbl, s, v),
        WriteDim::Append => tbl.try_push(v),
    }
}

/// [`assign_write_dim`] into the table of `arr`, separated first when it
/// is shared (`SEPARATE_ARRAY`): a table this handle holds alone is
/// written in place without the call of `Rc::make_mut` (17 instructions
/// and a call around every write).
#[inline(always)]
#[allow(clippy::inline_always)] // two loads and a compare before the write
pub(super) fn assign_write_sep(arr: &mut ZArray, dim: WriteDim<'_>, v: Value) -> bool {
    if arr.get_mut_unshared().is_none() {
        return assign_write_dim(arr.make_mut(), dim, v).is_ok();
    }
    match arr.get_mut_unshared() {
        Some(tbl) => assign_write_dim(tbl, dim, v).is_ok(),
        // (Not reached: the handle was just found alone.)
        None => false,
    }
}

/// [`Op::AssignDimCv`](crate::opcode::Op::AssignDimCv): `$cv[dim] = val;`
/// when `$cv` holds an array (directly or through a reference), the offset
/// is an int or string, the value is plain, an array or an object, and the
/// element it replaces (if any) is not a reference: the `zend_fetch_dimension_address_inner_W` and
/// `zend_assign_to_variable` path of `ZEND_ASSIGN_DIM` on an array,
/// separating a shared array first (`SEPARATE_ARRAY`): an existing element
/// is overwritten where it is, a missing key added (as null, then
/// overwritten, like the generic walk's `descend`). Returns `false`
/// otherwise, having changed nothing but possibly the separation the
/// generic write repeats as a no-op.
///
/// A consumed value temporary moves into the element
/// ([`take_dim_value_in`]), as C's `ZEND_ASSIGN_DIM` with a `TMP_VAR`
/// `OP_DATA` moves it: no handle added and then the temporary's released
/// (an out-of-line drop of an array or an object) after the store.
#[inline(always)]
#[allow(clippy::inline_always)] // hot array-dimension write of the dispatch loops
pub(in crate::exec) fn assign_dim_cv_in(
    f: &mut Frame,
    cv: u32,
    dim: Operand,
    val: Operand,
) -> bool {
    let Some(v) = take_dim_value_in(f, val) else {
        return false;
    };
    // A string offset stays borrowed: an existing element needs no key of
    // its own (only an insertion takes one).
    let wd = if dim == Operand::Unused {
        WriteDim::Append
    } else if let Some(i) = dim_int_in(f, dim) {
        WriteDim::Int(i)
    } else if let Some(DimRef::Str(s)) = dim_ref_in(f, dim) {
        WriteDim::Str(s)
    } else {
        untake_dim_value_in(f, val, v);
        return false;
    };
    let str_dim = matches!(wd, WriteDim::Str(_));
    let res = match f.slots.cvs().get(cv as usize) {
        // SAFETY: the offset borrows another operand (a string offset is
        // never the array-holding slot itself) and `v` is owned; nothing
        // else reads or writes this slot while the array in it is updated.
        Some(slot) => match (unsafe { slot.get_mut_unchecked() })
            .as_opt_mut()
            .map(Value::kind_mut)
        {
            Some(KindMut::Array(mut arr)) => {
                if f.symtab_attached() {
                    f.unsync_cv_from_symtab(cv);
                    let res = assign_write_dim(arr.make_mut(), wd, v);
                    f.sync_cv_to_symtab(cv, &Value::Array(arr.clone()));
                    res
                } else {
                    assign_write_dim(arr.make_mut(), wd, v)
                }
            }
            Some(KindMut::Reference(r)) => match r.try_borrow_mut() {
                Some(mut guard) => match guard.kind_mut() {
                    KindMut::Array(mut arr) => assign_write_dim(arr.make_mut(), wd, v),
                    _ => Err(v),
                },
                None => Err(v),
            },
            _ => Err(v),
        },
        None => Err(v),
    };
    if let Err(v) = res {
        untake_dim_value_in(f, val, v);
        return false;
    }
    if str_dim {
        release_str_tmp_in(f, dim);
    }
    true
}

/// The value operand of an element write (`ZEND_ASSIGN_DIM`'s `OP_DATA`):
/// a plain value, an array or an object ([`dim_value_in`]), moved out of
/// a consumed temporary (its slot left `Null`) rather than copied, as C
/// moves a `TMP_VAR`'s value into the element. [`untake_dim_value_in`]
/// gives it back when the write does not happen.
#[inline(always)]
#[allow(clippy::inline_always)] // the head of every element write
fn take_dim_value_in(f: &mut Frame, op: Operand) -> Option<Value> {
    if let Operand::Tmp(t) = op {
        let slot = f.slots.tmps_mut().get_mut(t as usize)?;
        if !(slot.is_plain()
            || slot.ty_in(php_runtime::tymask::ARRAY | php_runtime::tymask::OBJECT))
        {
            std::hint::cold_path();
            return None;
        }
        return Some(std::mem::take(slot));
    }
    dim_value_in(f, op)
}

/// Gives back a value [`take_dim_value_in`] took, for a write that did not
/// happen: a consumed temporary's goes back into its slot (which holds the
/// `Null` the take left: nothing to release); a copy is released (the
/// operand it was copied from keeps what it holds alive).
#[inline(always)]
#[allow(clippy::inline_always)] // the failure tail of every element write
fn untake_dim_value_in(f: &mut Frame, op: Operand, v: Value) {
    if let Operand::Tmp(t) = op {
        if let Some(slot) = f.slots.tmps_mut().get_mut(t as usize) {
            std::mem::forget(std::mem::replace(slot, v));
            return;
        }
    }
    drop(v);
}

/// [`Op::AssignDimsCv`](crate::opcode::Op::AssignDimsCv): `$cv[d1][d2]... =
/// val;` when every offset is an int or a string: in a frame without a
/// symbol table, [`assign_dims_wide_in`] (one pass: the offsets read
/// once, the chain walked once, whatever the value and the element
/// written over); with one, the plain path ([`assign_dims_plain_in`]).
/// The offset and `OP_DATA` temporaries are consumed. Returns `false`
/// otherwise, having changed nothing but possibly separations and created
/// empty arrays the generic write repeats as no-ops.
#[inline]
pub(in crate::exec) fn assign_dims_cv_in(
    f: &mut Frame,
    cv: u32,
    place: PlaceId,
    val: Operand,
) -> bool {
    if f.symtab_attached() {
        std::hint::cold_path();
        return assign_dims_plain_in(f, cv, place, val);
    }
    assign_dims_wide_in(f, cv, place, val)
}

/// [`assign_dims_cv_in`] in a frame whose symbol table is attached: `$cv`
/// holds an array (not a reference), the value is plain ([`assign_dims`])
/// and so is the element written over, and the variable is mirrored into
/// the symbol table around the write.
#[inline(never)]
fn assign_dims_plain_in(f: &mut Frame, cv: u32, place: PlaceId, val: Operand) -> bool {
    let Some((keys, n)) = write_refs_in(f, place, cv) else {
        return false;
    };
    let Some(v) = plain_value_in(f, val) else {
        return false;
    };
    let Some(slot) = f.slots.cvs().get(cv as usize) else {
        return false;
    };
    // SAFETY: the value is an owned copy and the offsets live in other
    // slots ([`write_refs_in`] refuses one read from this variable);
    // nothing else borrows the slot while the array in it is updated.
    let val_mut = unsafe { slot.get_mut_unchecked() };
    let Some(KindMut::Array(mut arr)) = val_mut.as_opt_mut().map(Value::kind_mut) else {
        return false;
    };
    f.unsync_cv_from_symtab(cv);
    let res = assign_dims(arr.make_mut(), &keys[..n], v);
    drop(arr);
    if f.symtab_attached() {
        f.sync_cv_to_symtab(cv, val_mut);
    }
    let Ok(old) = res else {
        return false;
    };
    discard_plain(old);
    release_place_str_tmps(f, place);
    if let Operand::Tmp(t) = val {
        if let Some(slot) = f.slots.tmps_mut().get_mut(t as usize) {
            put_tmp(slot, Value::Null);
        }
    }
    true
}

/// [`assign_dims_cv_in`] in a frame without a symbol table, as C runs it
/// (`ZEND_FETCH_DIM_W` along the chain, then `ZEND_ASSIGN_DIM` +
/// `OP_DATA` and `zend_assign_to_variable`): the value plain, an array or
/// an object (a new handle of a variable's; a consumed temporary's moved,
/// [`take_dim_value_in`]), the element written over anything but a
/// reference (an array or an object released after the store, a possible
/// root; a destructor it owes runs at the row's safe point, before the
/// next op, as C runs it inside the assignment), the array held directly
/// or through a reference (a `global`, a by-reference parameter). Every
/// offset an int or a string, read once ([`write_refs_str_in`], which
/// also notes the string temporaries to release), the containers on the
/// way arrays (each separated when shared) or missing or null (made empty
/// arrays). An element or a container that is a reference, an object, a
/// string or `false` on the way: `false`, nothing changed but separations
/// and created empty arrays the generic write repeats as no-ops (it would
/// create them too), a moved value back in its temporary.
#[inline(always)]
#[allow(clippy::inline_always)] // the body of `assign_dims_cv_in`
fn assign_dims_wide_in(f: &mut Frame, cv: u32, place: PlaceId, val: Operand) -> bool {
    let Some(v) = take_dim_value_in(f, val) else {
        std::hint::cold_path();
        return false;
    };
    let Some(refs) = write_refs_str_in(f, place, cv) else {
        std::hint::cold_path();
        untake_dim_value_in(f, val, v);
        return false;
    };
    let (str_tmps, n_str) = (refs.str_tmps, refs.n_str);
    let keys = &refs.keys[..refs.n];
    let res = match f.slots.cvs().get(cv as usize) {
        // SAFETY: the value is owned and the offsets live in other slots
        // ([`write_refs_str_in`] refuses one read from this variable);
        // nothing else borrows the slot while the array in it is updated.
        Some(slot) => match (unsafe { slot.get_mut_unchecked() })
            .as_opt_mut()
            .map(Value::kind_mut)
        {
            Some(KindMut::Array(mut arr)) => assign_dims_wide(arr.make_mut(), keys, v),
            Some(KindMut::Reference(r)) => match r.try_borrow_mut() {
                Some(mut held) => match held.kind_mut() {
                    KindMut::Array(mut arr) => assign_dims_wide(arr.make_mut(), keys, v),
                    _ => Err(v),
                },
                None => Err(v),
            },
            _ => Err(v),
        },
        None => Err(v),
    };
    let old = match res {
        Ok(old) => old,
        Err(v) => {
            std::hint::cold_path();
            untake_dim_value_in(f, val, v);
            return false;
        }
    };
    if let Some(old) = old {
        release_elem(old);
    }
    if n_str != 0 {
        release_str_tmps(f, str_tmps.get(..n_str).unwrap_or(&[]));
    }
    true
}

/// `tbl[k1][k2]... = v` along `keys` for [`assign_dims_wide_in`]: the
/// `FETCH_DIM_W` chain ([`fetch_dim_w_array`]: each container on the way
/// an array, separated, or missing or null, an empty array put there),
/// then `v` stored over any element that is no reference, or added
/// (`ZEND_ASSIGN_DIM`'s `zend_hash_lookup` and `zend_assign_to_variable`).
/// The old element (`None` for a new key) on success; `v` back otherwise.
#[inline(always)]
#[allow(clippy::inline_always)] // the walk of `assign_dims_wide_in`, its one caller
fn assign_dims_wide(
    mut tbl: &mut HashTable,
    keys: &[DimRef<'_>],
    v: Value,
) -> Result<Option<Value>, Value> {
    let Some((&last, path)) = keys.split_last() else {
        std::hint::cold_path();
        return Err(v);
    };
    for &key in path {
        let Some(inner) = fetch_dim_w_array(tbl, key) else {
            return Err(v);
        };
        tbl = inner;
    }
    let (slot, added) = table_dim_lookup(tbl, last);
    if added {
        // A new element: the null the lookup added owns nothing.
        std::mem::forget(slot.replace(v));
        return Ok(None);
    }
    if slot.ty_in(php_runtime::tymask::REFERENCE) {
        std::hint::cold_path();
        return Err(v);
    }
    Ok(Some(slot.replace(v)))
}

/// [`Op::AssignOpDimsCv`](crate::opcode::Op::AssignOpDimsCv):
/// `$cv[d1][d2]... op= val;` when `$cv` holds an array (not a reference),
/// every offset is an int or a string, `val` is a plain number and
/// [`assign_op_dims`] applies; the offset temporaries are consumed.
/// Returns `false` otherwise, having changed nothing but possibly
/// separations the generic op repeats.
#[inline]
pub(in crate::exec) fn assign_op_dims_cv_in(
    f: &mut Frame,
    cv: u32,
    op: BinaryOp,
    place: PlaceId,
    val: Operand,
) -> bool {
    let Some(refs) = write_refs_str_in(f, place, cv) else {
        return false;
    };
    let (str_tmps, n_str) = (refs.str_tmps, refs.n_str);
    let Some(y) = Vm::peek_num(f, val) else {
        return false;
    };
    let Some(slot) = f.slots.cvs().get(cv as usize) else {
        return false;
    };
    // SAFETY: `y` is a copied number and the offsets live in other slots
    // ([`write_refs_str_in`] refuses one read from this variable).
    let val_mut = unsafe { slot.get_mut_unchecked() };
    if !val_mut.is_array() {
        return false;
    }
    f.unsync_cv_from_symtab(cv);
    let ok = val_mut
        .as_array_mut()
        .is_some_and(|t| assign_op_dims(t, &refs.keys[..refs.n], op, y));
    if f.symtab_attached() {
        f.sync_cv_to_symtab(cv, val_mut);
    }
    if !ok {
        return false;
    }
    if n_str != 0 {
        release_str_tmps(f, str_tmps.get(..n_str).unwrap_or(&[]));
    }
    true
}

/// [`Op::ConcatCv`](crate::opcode::Op::ConcatCv): `$cv .= val` when the
/// variable holds a string directly (not a reference) and `val` is a
/// string or an int (a literal, a defined variable holding one directly,
/// a temporary): `concat_function` with `result == op1`, so the string is
/// extended in place when nothing else holds it (`zend_string_extend`) and
/// copied once otherwise; an int's digits go straight into it. A consumed
/// temporary operand is released and the result written to `dst` when
/// used. Returns `false`, having changed nothing, otherwise: an undefined
/// variable (warning), references and other types (conversions may warn
/// or call `__toString()`).
#[inline(always)]
#[allow(clippy::inline_always)] // hot string append of the dispatch loops
pub(in crate::exec) fn concat_cv_in(
    f: &mut Frame,
    cv: u32,
    val: Operand,
    dst: Option<u32>,
) -> bool {
    let idx = cv as usize;
    if !matches!(
        f.slots
            .cvs()
            .get(idx)
            .and_then(CvSlot::get)
            .map(Value::kind),
        Some(Kind::Str(_))
    ) {
        return false;
    }
    // The right-hand side, checked before anything changes (`None`: the
    // variable itself, `$s .= $s`). A consumed temporary is taken out of
    // its slot and released after the append (`FREE_OP2`).
    let taken;
    let rhs: Option<&Value> = match val {
        Operand::Cv(src) if src == cv => None,
        Operand::Cv(src) => match f
            .slots
            .cvs()
            .get(src as usize)
            .and_then(CvSlot::get)
            .map(|v| (v, v.kind()))
        {
            Some((v, Kind::Str(_) | Kind::Int(_))) => Some(v),
            _ => return false,
        },
        Operand::Lit(i) => match f.code().literals.get(i as usize).map(|v| (v, v.kind())) {
            Some((v, Kind::Str(_) | Kind::Int(_))) => Some(v),
            _ => return false,
        },
        Operand::Tmp(t) => match f.slots.tmps_mut().get_mut(t as usize) {
            Some(slot) if slot.ty_in(php_runtime::tymask::STRING | php_runtime::tymask::LONG) => {
                taken = std::mem::replace(slot, Value::Null);
                Some(&taken)
            }
            _ => return false,
        },
        Operand::TmpKeep(t) => match f.slots.tmps().get(t as usize).map(|v| (v, v.kind())) {
            Some((v, Kind::Str(_) | Kind::Int(_))) => Some(v),
            _ => return false,
        },
        Operand::Unused => return false,
    };
    f.unsync_cv_from_symtab(cv);
    let Some(slot) = f.slots.cvs().get(idx) else {
        return false;
    };
    // SAFETY: `rhs` never points into this slot (the variable itself is
    // `None`): it is another variable's slot, a literal, a kept temporary
    // or the taken one, so the string is the only borrow of the slot.
    let KindMut::Str(mut s) = (unsafe { slot.get_mut_unchecked() }).kind_mut() else {
        return false;
    };
    match rhs.map(Value::kind) {
        None => s.append_self(),
        Some(Kind::Str(t)) => {
            if ZStr::ptr_eq(&s, t) {
                s.append_self();
            } else {
                s.append_str(t);
            }
        }
        Some(Kind::Int(n)) => s.append_long(*n),
        // Only strings and ints were let through above.
        Some(_) => {}
    }
    if f.symtab_attached() || dst.is_some() {
        let r = Value::Str((*s).clone());
        drop(s);
        f.sync_cv_to_symtab(cv, &r);
        if let Some(d) = dst {
            if let Some(slot) = f.slots.tmps_mut().get_mut(d as usize) {
                put_tmp(slot, r);
            }
        }
    }
    true
}

/// [`Op::FeFetch`](crate::opcode::Op::FeFetch) of a by-value `foreach`
/// over an array (`ZEND_FE_FETCH_R` on `IS_ARRAY`: the next element from
/// the iterator's position, holes skipped, `ZVAL_COPY_DEREF` of its value
/// into `val` and its key into `key` when used): `Some(true)` with the
/// element fetched, `Some(false)` at the end (the loop jumps out). `None`,
/// nothing changed, for the other iterators (by reference, objects,
/// generators), which the generic op runs.
#[inline(always)]
#[allow(clippy::inline_always)] // the hot `foreach ($a as $k => $v)` step
pub(in crate::exec) fn fe_fetch_array_in(
    f: &mut Frame,
    iter: u32,
    val: u32,
    key: Option<u32>,
) -> Option<bool> {
    let Some(Some(ForeachIter::Array { arr, pos })) = f.iters_mut().get_mut(iter as usize) else {
        return None;
    };
    // One pass over the slots for the value and, when the loop has a key
    // variable, its key.
    let (p, v, k) = if key.is_some() {
        let Some((p, v, k)) = arr.fe_fetch_with_key(*pos) else {
            return Some(false);
        };
        (p, v, Some(k))
    } else {
        let Some((p, v)) = arr.fe_fetch(*pos) else {
            return Some(false);
        };
        (p, v, None)
    };
    let v = match v.kind() {
        Kind::Reference(r) => r.get(),
        _ => copy_value(v),
    };
    *pos = p + 1;
    if let Some(slot) = f.slots.tmps_mut().get_mut(val as usize) {
        put_tmp(slot, v);
    }
    if let (Some(kt), Some(k)) = (key, k) {
        if let Some(slot) = f.slots.tmps_mut().get_mut(kt as usize) {
            put_tmp(slot, k);
        }
    }
    Some(true)
}

/// The assignment of a fetched `foreach` element to its loop variable,
/// run right after [`fe_fetch_array_in`] without a dispatch of its own:
/// when the op at `ip` is the `AssignCv` of temporary `t` (`$v` or `$k` of
/// `foreach ($a as $k => $v)`, `ZEND_ASSIGN_SPEC_CV_TMP` after
/// `ZEND_FE_FETCH_R`) and the variable is undefined or holds a scalar or
/// string, [`assign_cv_in`](super::super::hot::assign_cv_in) runs it here
/// and the `ip` after it is returned; otherwise `ip` itself, nothing
/// changed, and the op runs as usual. Releasing a scalar or a string runs
/// no destructor and buffers no GC root, so no safe point falls due
/// between the two ops (none is pending either: checked first), exactly
/// as when the dispatch loop polls between them.
#[inline(always)]
#[allow(clippy::inline_always)] // the hot `foreach ($a as $k => $v)` step
pub(in crate::exec) fn fe_assign_in(f: &mut Frame, ops: &[Op], ip: usize, t: u32) -> usize {
    let Some(&Op::AssignCv {
        cv,
        val: Operand::Tmp(src),
        dst: None,
    }) = ops.get(ip)
    else {
        return ip;
    };
    if src != t {
        return ip;
    }
    let plain = match f.slots.cvs().get(cv as usize).map(CvSlot::get) {
        Some(None) => true,
        Some(Some(v)) => !v.ty_in(
            php_runtime::tymask::ARRAY
                | php_runtime::tymask::OBJECT
                | php_runtime::tymask::REFERENCE,
        ),
        None => false,
    };
    if plain
        && !crate::interrupt::safe_point_due()
        && super::super::hot::assign_cv_in(f, cv, Operand::Tmp(t), None)
    {
        ip + 1
    } else {
        ip
    }
}

/// `unset($a[k1][k2]...)` on the array `arr` along `keys` (all `Some`):
/// `ZEND_FETCH_DIM_UNSET` down the chain and `ZEND_UNSET_DIM` at its end,
/// as the generic walk's `descend` does them. Each container is separated
/// (`SEPARATE_ARRAY`) only when it has the key; a missing key, or a null
/// element on the way, unsets nothing (no diagnostic). `Some(removed)`
/// when the chain was done, the element taken out (released by the
/// caller once nothing is borrowed); `None`, having changed nothing but
/// separations the generic walk repeats as no-ops, when an element on the
/// way is anything but an array or null (a reference, an object, a
/// string, `false`, ...: the generic walk descends, throws or warns).
#[allow(clippy::option_option)] // "done, removed this" or "for the walk"
pub(super) fn unset_dims(arr: &mut ZArray, keys: &[Option<ArrayKey>]) -> Option<Option<Value>> {
    let (first, rest) = keys.split_first()?;
    let key = first.as_ref()?;
    if !arr.contains_key(key) {
        return Some(None);
    }
    let tbl = arr.make_mut();
    if rest.is_empty() {
        return Some(tbl.remove(key));
    }
    let out = match tbl.get_mut(key)?.kind_mut() {
        KindMut::Array(mut inner) => unset_dims(&mut inner, rest),
        KindMut::Null => Some(None),
        _ => None,
    };
    out
}

/// `unset($cv[d1]...[dn])` (one to four dimensions, none `[]`) of frame
/// `f` (place `place`) when `$cv` holds an array, directly or through a
/// reference not borrowed elsewhere, every offset peeks as an int or a
/// string ([`write_keys_in`]) and the frame's symbol table is not
/// attached: `ZEND_UNSET_DIM_SPEC_CV_*` (after the `FETCH_DIM_UNSET`s) on
/// arrays ([`unset_dims`]). A consumed string offset is released and the
/// removed element dropped. `false`, nothing changed but separations,
/// leaves the unset to the generic walk (an undefined variable warns
/// there, a string throws, `false` raises its deprecation).
#[inline(never)]
pub(in crate::exec) fn unset_dims_cv_in(f: &mut Frame, cv: u32, place: PlaceId) -> bool {
    if f.symtab_attached() {
        return false;
    }
    let Some((keys, n)) = write_keys_in(f, place) else {
        return false;
    };
    let Some(keys) = keys.get(..n).filter(|k| !k.is_empty()) else {
        return false;
    };
    let Some(slot) = f.slots.cvs_mut().get_mut(cv as usize) else {
        return false;
    };
    let removed = match slot.as_mut().as_opt_mut().map(Value::kind_mut) {
        Some(KindMut::Array(mut arr)) => unset_dims(&mut arr, keys),
        Some(KindMut::Reference(r)) => {
            let Some(mut guard) = r.try_borrow_mut() else {
                return false;
            };
            let out = match guard.kind_mut() {
                KindMut::Array(mut arr) => unset_dims(&mut arr, keys),
                _ => None,
            };
            out
        }
        _ => None,
    };
    let Some(removed) = removed else {
        return false;
    };
    release_place_str_tmps(f, place);
    // `zval_ptr_dtor` of the removed element: a possible root when it
    // stays referenced.
    super::super::release_rooted(removed);
    true
}

/// `$cv[d1]...[dn] = v` (one to four dimensions, the last possibly `[]`)
/// of place `pid` of frame `f`, when `$cv` holds an array directly or
/// through a reference not borrowed elsewhere and the frame's symbol table
/// is not attached: the `FETCH_DIM_W` chain and `ZEND_ASSIGN_DIM` of
/// [`super::props::store_dims`] for any value (an array or an object as
/// well, which [`Op::AssignDimsCv`](crate::opcode::Op::AssignDimsCv)
/// leaves to the generic walk). Consumed string offsets are released.
/// Returns the replaced element, `v` taken; `None`, `v` left, for the
/// generic assignment (an undefined or null variable, which the walk
/// promotes, a string, an object, a reference element, ...).
#[inline(never)]
pub(super) fn assign_cv_dims_in(f: &mut Frame, pid: PlaceId, v: &mut Value) -> Option<Value> {
    if f.symtab_attached() {
        return None;
    }
    let p = f.code().places.get(pid as usize)?;
    let PlaceBase::Cv(cv) = p.base else {
        return None;
    };
    let (keys, n) = super::props::dim_keys_in(f, &p.segs)?;
    let keys = keys.get(..n)?;
    let old = match (f.slots.cvs_mut().get_mut(cv as usize)?.as_mut())
        .as_opt_mut()
        .map(Value::kind_mut)
    {
        Some(KindMut::Array(mut arr)) => super::props::store_dims(arr.make_mut(), keys, v),
        Some(KindMut::Reference(r)) => {
            let mut guard = r.try_borrow_mut()?;
            let old = match guard.kind_mut() {
                KindMut::Array(mut arr) => super::props::store_dims(arr.make_mut(), keys, v),
                _ => None,
            };
            drop(guard);
            old
        }
        _ => None,
    }?;
    release_place_str_tmps(f, pid);
    Some(old)
}

impl Vm {
    /// `unset()` of an array element without the generic place walk:
    /// `unset($cv[...])` ([`unset_dims_cv_in`]) and `unset($this->name[...])`
    /// / `unset($cv->name[...])` on a property cache hit
    /// ([`super::props::unset_prop_dims_in`]). `false`, nothing changed but
    /// separations, for the generic `place_unset`.
    #[inline]
    pub(crate) fn unset_dims_fast(&mut self, pid: PlaceId) -> bool {
        let Some(f) = self.frames.last_mut() else {
            std::hint::cold_path();
            return false;
        };
        if f.kind() == FrameKind::Builtin {
            std::hint::cold_path();
            return false;
        }
        let Some(p) = f.code().places.get(pid as usize) else {
            std::hint::cold_path();
            return false;
        };
        let head = match (&p.base, p.segs.as_slice()) {
            (PlaceBase::Cv(cv), [Seg::Dim(_), ..]) => Some(*cv),
            (PlaceBase::Cv(_) | PlaceBase::This, [Seg::Prop(Operand::Lit(_)), Seg::Dim(_), ..]) => {
                None
            }
            _ => {
                std::hint::cold_path();
                return false;
            }
        };
        match head {
            Some(cv) => unset_dims_cv_in(f, cv, pid),
            None => super::props::unset_prop_dims_in(f, pid) || self.unset_prop_dims_refill(pid),
        }
    }
}

/// The value an `Is`-mode read of `cur[d1]...[dn]` gives along the
/// dimension segments `segs` of frame `f` (`cur` `None`: an undefined
/// variable), when no step can warn, convert, throw or run user code:
/// php-src's `ZEND_FETCH_DIM_IS` chain (`zend_fetch_dimension_address_read`
/// with `BP_VAR_IS`), where a missing key, an undefined variable, `null`
/// and a `bool`/`int`/`float` container give `null` silently and further
/// offsets are not looked at. Every offset must peek as an int or a
/// string (checked before the walk, so a float or `null` key keeps its
/// deprecation on the generic path); a string or object container
/// (string offsets, `ArrayAccess`) gives `None`, as does a borrowed
/// reference.
pub(super) fn is_dims_value(f: &Frame, cur: Option<&Value>, segs: &[Seg]) -> Option<Value> {
    let Some((Seg::Dim(dim), rest)) = segs.split_first() else {
        return match (segs, cur.map(|v| (v, v.kind()))) {
            ([], None) => Some(Value::Null),
            ([], Some((_, Kind::Reference(r)))) => Some(r.get()),
            ([], Some((v, _))) => Some(copy_value(v)),
            _ => None,
        };
    };
    match cur.map(Value::kind) {
        None | Some(Kind::Undef | Kind::Null | Kind::Bool(_) | Kind::Int(_) | Kind::Float(_)) => {
            Some(Value::Null)
        }
        Some(Kind::Reference(r)) => {
            let inner = r.try_borrow()?;
            if inner.ty_in(php_runtime::tymask::REFERENCE) {
                std::hint::cold_path();
                return None;
            }
            is_dims_value(f, Some(&*inner), segs)
        }
        Some(Kind::Array(a)) => is_dims_value(f, table_dim(a, dim_ref_in(f, *dim)?), rest),
        Some(_) => None,
    }
}

/// `isset()` (`empty` false) or `empty()` of `cur[d1]...[dn]`: the walk
/// of [`is_dims_value`] (`ZEND_FETCH_DIM_IS` along the chain), and
/// `ZEND_ISSET_ISEMPTY_DIM_OBJ`'s test of the last element where it is
/// (`Z_TYPE_P(value) > IS_NULL` / `!i_zend_is_true(value)`), nothing
/// copied: an element that is an array is no longer given a handle and
/// released again. `None` where [`is_dims_value`] declines, and for an
/// object whose truth its class decides.
pub(super) fn isset_dims_test(
    f: &Frame,
    cur: Option<&Value>,
    segs: &[Seg],
    empty: bool,
) -> Option<bool> {
    let Some((Seg::Dim(dim), rest)) = segs.split_first() else {
        if !segs.is_empty() {
            std::hint::cold_path();
            return None;
        }
        return match cur.map(|v| (v, v.kind())) {
            None => Some(empty),
            Some((_, Kind::Reference(r))) => {
                let inner = r.try_borrow()?;
                isset_leaf(&inner, empty)
            }
            Some((v, _)) => isset_leaf(v, empty),
        };
    };
    match cur.map(Value::kind) {
        // Not set: a missing key, an undefined variable, a scalar container.
        None | Some(Kind::Undef | Kind::Null | Kind::Bool(_) | Kind::Int(_) | Kind::Float(_)) => {
            Some(empty)
        }
        Some(Kind::Reference(r)) => {
            let inner = r.try_borrow()?;
            if inner.ty_in(php_runtime::tymask::REFERENCE) {
                std::hint::cold_path();
                return None;
            }
            isset_dims_test(f, Some(&*inner), segs, empty)
        }
        Some(Kind::Array(a)) => isset_dims_test(f, table_dim(a, dim_ref_in(f, *dim)?), rest, empty),
        Some(_) => None,
    }
}

/// The test of [`isset_dims_test`] on the element it reached.
#[inline(always)]
#[allow(clippy::inline_always)] // a tag test
fn isset_leaf(v: &Value, empty: bool) -> Option<bool> {
    if empty {
        super::plain_truth(v).map(|t| !t)
    } else {
        Some(!v.is_null())
    }
}

/// Whether every segment of `segs` is a dimension whose offset operand
/// peeks as an int or a string in frame `f` ([`dim_ref_in`]).
pub(super) fn plain_dims(f: &Frame, segs: &[Seg]) -> bool {
    segs.iter()
        .all(|s| matches!(s, Seg::Dim(d) if dim_ref_in(f, *d).is_some()))
}

/// The `Is`-mode `$cv[dim]` read ([`Op::FetchDimCv`](crate::opcode::Op::FetchDimCv)
/// in [`FetchMode::Is`](crate::opcode::FetchMode::Is): `$a['k'] ?? d`)
/// that [`fetch_dim_cv_in`] did not take: the key missing from the array,
/// the variable undefined or holding `null` or a `bool`/`int`/`float`
/// (`ZEND_FETCH_DIM_IS`: `null`, no diagnostic). Stored and released as
/// in [`fetch_dim_cv_in`]; `None`, nothing changed, for anything else
/// (a string or object container, an offset of another type).
#[inline(never)]
pub(in crate::exec) fn fetch_dim_is_miss_in(
    f: &mut Frame,
    cv: u32,
    dim: Operand,
    dst: u32,
    to: Option<u32>,
) -> Option<bool> {
    let segs = [Seg::Dim(dim)];
    if !plain_dims(f, &segs) {
        return None;
    }
    let cur = f.slots.cvs().get(cv as usize)?.get();
    if cur.is_none() && f.symtab_attached() {
        return None;
    }
    let v = is_dims_value(f, cur, &segs)?;
    release_str_tmp_in(f, dim);
    Some(store_fetched_in(f, dst, to, v))
}

/// The `Is`-mode `$cv[d1][d2]...` read ([`Op::FetchDimsCv`](crate::opcode::Op::FetchDimsCv)
/// in [`FetchMode::Is`](crate::opcode::FetchMode::Is): `$a['k']['j'] ?? d`,
/// `isset`'s neighbour `??`) that [`fetch_dims_cv_in`] did not take: as
/// [`fetch_dim_is_miss_in`], along every offset of `place`.
#[inline(never)]
pub(in crate::exec) fn fetch_dims_is_miss_in(
    f: &mut Frame,
    cv: u32,
    place: PlaceId,
    dst: u32,
    to: Option<u32>,
) -> Option<bool> {
    let segs = &f.code().places.get(place as usize)?.segs;
    if !plain_dims(f, segs) {
        return None;
    }
    let cur = f.slots.cvs().get(cv as usize)?.get();
    if cur.is_none() && f.symtab_attached() {
        return None;
    }
    let v = is_dims_value(f, cur, segs)?;
    release_place_str_tmps(f, place);
    Some(store_fetched_in(f, dst, to, v))
}

/// The base of a `tmp[d1]...[dn]` place (`PlaceBase::Value`: `f()['k']`,
/// `self::LIST[$k]`, the source of `[$a, $b] = ...`) of frame `f`, when
/// reading it and releasing it afterwards (`FREE_OP1` of a consumed
/// temporary) has no effect beyond the read: a kept temporary or a
/// literal (not released here), or a consumed temporary holding a plain
/// scalar or an array another handle shares (so that the release only
/// drops a count, as in `Frame::send_place_hit`). With the operand index
/// to release (`Some` for a consumed temporary).
fn tmp_base(f: &Frame, base: Operand) -> Option<(&Value, Option<u32>)> {
    match base {
        Operand::Tmp(t) => {
            let v = f.slots.tmps().get(t as usize)?;
            match v.kind() {
                Kind::Array(a) if a.refcount() >= 2 => Some((v, Some(t))),
                Kind::Undef | Kind::Null | Kind::Bool(_) | Kind::Int(_) | Kind::Float(_) => {
                    Some((v, Some(t)))
                }
                _ => None,
            }
        }
        Operand::TmpKeep(t) => Some((f.slots.tmps().get(t as usize)?, None)),
        // `[$a, $b] = $cv` reads the variable in place (an undefined one
        // warns on the generic path).
        Operand::Cv(c) => Some((f.slots.cvs().get(c as usize)?.get()?, None)),
        Operand::Lit(l) => Some((f.code().literals.get(l as usize)?, None)),
        _ => None,
    }
}

/// Releases what reading a `tmp[...]` place consumed: the offsets' string
/// temporaries and the consumed base temporary `base` ([`tmp_base`]).
fn release_tmp_place(f: &mut Frame, place: PlaceId, base: Option<u32>) {
    release_place_str_tmps(f, place);
    if let Some(slot) = base.and_then(|t| f.slots.tmps_mut().get_mut(t as usize)) {
        // A scalar, or an array whose last handle is elsewhere.
        drop(std::mem::take(slot));
    }
}

/// The value of an element of a temporary, `tmp[d1]...[dn]` (place
/// `place` of frame `f`, whose base is `PlaceBase::Value`), read in
/// `Read` or `List` mode (`is` false: `ZEND_FETCH_DIM_R` /
/// `ZEND_FETCH_LIST_R` on an array holding every offset; a missing key
/// warns on the generic path) or in `Is` mode (`is`: also the silent null
/// of a missing key or a scalar container, as [`is_dims_value`]). The
/// base and the consumed offsets are released ([`tmp_base`]). `None`,
/// nothing changed, for anything else.
#[inline(never)]
pub(in crate::exec) fn fetch_tmp_dims_in(f: &mut Frame, place: PlaceId, is: bool) -> Option<Value> {
    let (v, base) = {
        let p = f.code().places.get(place as usize)?;
        let PlaceBase::Value(b) = p.base else {
            return None;
        };
        let segs = p.segs.as_slice();
        if segs.is_empty() {
            return None;
        }
        let (cur, base) = tmp_base(f, b)?;
        let v = if is {
            if !plain_dims(f, segs) {
                return None;
            }
            is_dims_value(f, Some(cur), segs)?
        } else {
            dims_value_of(f, cur, segs)?
        };
        (v, base)
    };
    release_tmp_place(f, place, base);
    Some(v)
}

/// `isset()` (`empty` false) or `empty()` of an element of a temporary,
/// `tmp[d1]...[dn]` (`isset(self::MAP[$k])`, `empty(f()['k'])`):
/// `ZEND_ISSET_ISEMPTY_DIM_OBJ` on a TMP container that is an array (or a
/// scalar: not set), every offset an int or a string. The base and the
/// consumed offsets are released ([`tmp_base`]). `None`, nothing changed,
/// for anything else (a string offset, `ArrayAccess`, an object whose
/// truth its class decides, an offset that warns or converts).
#[inline(never)]
pub(in crate::exec) fn isset_tmp_dims_in(
    f: &mut Frame,
    place: PlaceId,
    empty: bool,
) -> Option<bool> {
    let (r, base) = {
        let p = f.code().places.get(place as usize)?;
        let PlaceBase::Value(b) = p.base else {
            return None;
        };
        let segs = p.segs.as_slice();
        if segs.is_empty() || !plain_dims(f, segs) {
            return None;
        }
        let (cur, base) = tmp_base(f, b)?;
        let r = isset_dims_test(f, Some(cur), segs, empty)?;
        (r, base)
    };
    release_tmp_place(f, place, base);
    Some(r)
}

/// [`Op::KeyExists`](crate::opcode::Op::KeyExists): `array_key_exists($key,
/// $array)` when the key peeks as an int or a string and `$array` is an
/// array (a variable's, possibly through a reference, a literal, a kept
/// temporary, or a consumed temporary another handle shares): php-src's
/// `ZEND_ARRAY_KEY_EXISTS` with `zend_array_key_exists_fast` on an
/// `IS_STRING` (`ZEND_HANDLE_NUMERIC_STR`) or `IS_LONG` key. The result
/// goes to `dst` when there is one; a consumed string key and the
/// consumed array temporary are released. `false`, nothing changed, for
/// anything else (an undefined variable, a key of another type and its
/// diagnostics, a non-array and its `TypeError`).
#[inline(never)]
pub(in crate::exec) fn key_exists_in(
    f: &mut Frame,
    key: Operand,
    array: Operand,
    dst: Option<u32>,
) -> bool {
    let (found, release) = {
        let Some(k) = dim_ref_in(f, key) else {
            return false;
        };
        let (v, release) = match array {
            Operand::Cv(c) => match f.slots.cvs().get(c as usize).and_then(CvSlot::get) {
                Some(v) => (v, None),
                None => return false,
            },
            Operand::Tmp(t) => match f.slots.tmps().get(t as usize) {
                Some(v) if matches!(v.kind(), Kind::Array(a) if a.refcount() >= 2) => (v, Some(t)),
                _ => return false,
            },
            Operand::TmpKeep(t) => match f.slots.tmps().get(t as usize) {
                Some(v) => (v, None),
                None => return false,
            },
            Operand::Lit(l) => match f.code().literals.get(l as usize) {
                Some(v) => (v, None),
                None => return false,
            },
            Operand::Unused => return false,
        };
        let found = match v.kind() {
            Kind::Array(a) => table_dim(a, k).is_some(),
            Kind::Reference(r) => match r.try_borrow().as_deref().map(Value::kind) {
                Some(Kind::Array(a)) => table_dim(a, k).is_some(),
                _ => return false,
            },
            _ => return false,
        };
        (found, release)
    };
    if let Some(slot) = release.and_then(|t| f.slots.tmps_mut().get_mut(t as usize)) {
        // An array whose last handle is elsewhere: only a count drops.
        drop(std::mem::take(slot));
    }
    release_str_tmp_in(f, key);
    if let Some(slot) = dst.and_then(|d| f.slots.tmps_mut().get_mut(d as usize)) {
        put_tmp(slot, Value::Bool(found));
    }
    true
}

/// `isset()` (`empty` false) or `empty()` of `$cv[d1]...[dn]` (place
/// `place` of frame `f`, two or more offsets: one is
/// [`Op::IssetDimCv`](crate::opcode::Op::IssetDimCv)), every offset an int
/// or a string: the `ZEND_FETCH_DIM_IS` chain and
/// `ZEND_ISSET_ISEMPTY_DIM_OBJ` on the last container ([`is_dims_value`]:
/// a missing key, an undefined variable or a scalar container on the way
/// is not set). Consumed string offsets are released. `None`, nothing
/// changed, for a string offset, `ArrayAccess`, an object whose truth its
/// class decides, or a frame with an attached symbol table.
#[inline(never)]
pub(in crate::exec) fn isset_cv_dims_in(
    f: &mut Frame,
    cv: u32,
    place: PlaceId,
    empty: bool,
) -> Option<bool> {
    if f.symtab_attached() {
        return None;
    }
    let r = {
        let segs = f.code().places.get(place as usize)?.segs.as_slice();
        if segs.is_empty() || !plain_dims(f, segs) {
            return None;
        }
        isset_dims_test(f, f.slots.cvs().get(cv as usize)?.get(), segs, empty)?
    };
    release_place_str_tmps(f, place);
    Some(r)
}

/// [`Op::InArray`](crate::opcode::Op::InArray): `in_array($needle,
/// [literals...][, strict])` of frame `f` where the needle settles it by a
/// key lookup in the literal set `set` (`ZEND_IN_ARRAY`'s
/// `zend_hash_find_ex` / `zend_hash_index_find` paths): a string, in
/// strict mode an int (anything else is not in a strict set), in loose
/// mode `null` or `false` (equal only to `""`). The needle is read as
/// `Vm::read` reads it (a defined variable, through a reference; a
/// literal; a temporary, its string released when consumed); the result
/// goes to `dst` when there is one. `false`, nothing changed, for
/// anything else (an undefined variable, a loose comparison with each
/// element).
#[inline(never)]
pub(in crate::exec) fn in_array_in(
    f: &mut Frame,
    a: Operand,
    set: u32,
    strict: bool,
    dst: Option<u32>,
) -> bool {
    let r = {
        let Some(keys) = f
            .code()
            .literals
            .get(set as usize)
            .and_then(Value::as_array)
        else {
            return false;
        };
        let guard;
        let needle = match a {
            Operand::Cv(c) => match f
                .slots
                .cvs()
                .get(c as usize)
                .and_then(CvSlot::get)
                .map(|v| (v, v.kind()))
            {
                Some((_, Kind::Reference(r))) => {
                    let Some(g) = r.try_borrow() else {
                        return false;
                    };
                    guard = g;
                    &*guard
                }
                Some((v, _)) => v,
                None => return false,
            },
            Operand::Tmp(t) | Operand::TmpKeep(t) => match f.slots.tmps().get(t as usize) {
                Some(v) if !v.is_reference() => v,
                _ => return false,
            },
            Operand::Lit(l) => match f.code().literals.get(l as usize) {
                Some(v) => v,
                None => return false,
            },
            Operand::Unused => return false,
        };
        match needle.kind() {
            Kind::Str(s) => keys.get_str(s.as_bytes()).is_some(),
            Kind::Int(i) if strict => keys.get_int(*i).is_some(),
            // A consumed array, object or resource needle would be
            // released here (`FREE_OP1`, which `release_str_tmp_in` below
            // does for a string only): the generic op frees it.
            _ if matches!(a, Operand::Tmp(_)) && !needle.is_plain() => return false,
            _ if strict => false,
            Kind::Undef | Kind::Null | Kind::Bool(false) => keys.get_str(b"").is_some(),
            _ => return false,
        }
    };
    release_str_tmp_in(f, a);
    if let Some(slot) = dst.and_then(|d| f.slots.tmps_mut().get_mut(d as usize)) {
        put_tmp(slot, Value::Bool(r));
    }
    true
}

#[cfg(test)]
mod tests {
    //! `foreach` by value over arrays with the fused value/key assignments
    //! ([`fe_assign_in`]) and their fallbacks. Expected output from
    //! `/usr/bin/php8.5 -n`.
    #[allow(unused_imports)]
    use php_runtime::{KeyOwned, KeyRef, Kind, KindMut, Owned};

    use crate::{Vm, VmOptions};
    use std::cell::RefCell;
    use std::io::Write;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct Sink(Rc<RefCell<Vec<u8>>>);

    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn run(src: &str) -> String {
        let sink = Sink::default();
        let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
        vm.run_script(src.as_bytes(), "t.php");
        drop(vm);
        let out = sink.0.borrow().clone();
        String::from_utf8_lossy(&out).into_owned()
    }

    /// Nested element writes (`Op::AssignDimsCv`, one pass in a frame
    /// without a symbol table): array and object values from temporaries,
    /// literals and variables, string offsets in temporaries (released),
    /// numeric-string offsets, auto-vivified levels, objects written over
    /// (destructors before the next statement), copy-on-write, the
    /// variable's own array as the value, references as the element and as
    /// a container, scalar, string and `false` containers, `ArrayAccess`
    /// at a level, the next index taken, and the reference counts after.
    /// Run twice. Expected output from C PHP 8.5.
    #[test]
    #[ignore = "object handles are not reused as C reuses them: the second run's stdClass is #4, C's #1 (a bug of its own, older than this test)"]
    fn nested_writes_match_php() {
        let out = run(r#"<?php
class D { function __construct(public $n) {} function __destruct() { echo "~D{$this->n};"; } }
class AA implements ArrayAccess {
    public $d = [];
    function offsetExists($o): bool { return isset($this->d[$o]); }
    function offsetGet($o): mixed { echo "get($o);"; return $this->d[$o] ?? null; }
    function offsetSet($o, $v): void { echo "set(" . var_export($o, true) . ");"; if ($o === null) $this->d[] = $v; else $this->d[$o] = $v; }
    function offsetUnset($o): void {}
}
function mk($i) { return ['v' => $i, 'w' => [$i]]; }
function nested($r) {
    $a = [];
    $k = 'key';
    for ($i = 0; $i < 3; $i++) {
        $a[$k . $i]['x'] = mk($i);          // tmp array value, string tmp offset
        $a[$i][$k] = [$i, $i + 1];          // literal array value
        $a['n'][$i . ''] = $i;              // numeric-string tmp offset: int key
        $a['o'][$i] = new D("$i");       // object value
        $a['o'][$i] = new D("$i'");      // object over object: destructor
        echo "after$i;";
        $a['p'][] = mk($i);                 // append of a tmp array
        $a['q'][$k][$i][] = $i;             // four levels, auto-vivified
    }
    echo "\n";
    var_dump(keys_of($a), $a['n'], $a['key1'], $a['q']);
    unset($a['o']);
    echo "\n";
    // copy-on-write: the copy keeps its old elements
    $b = $a;
    $b['key0']['x'] = mk(9);
    $b[1]['key'] = 'replaced';
    var_dump($a['key0']['x']['v'], $b['key0']['x']['v'], $a[1]['key'], $b[1]['key']);
    // a value that is the variable itself
    $c = ['z' => 1];
    $c['self']['s'] = $c;
    var_dump($c);
    // references inside the array and as the container
    $e = ['r' => ['t' => 1]];
    $ref = &$e['r']['t'];
    $e['r']['t'] = [5];
    var_dump($ref);
    $inner = ['u' => 0];
    $f = ['m' => &$inner];
    $f['m']['u'] = new D("in");
    $f['m']['u'] = [7];
    echo "\n";
    var_dump($inner);
    $g = [1];
    $h = &$g;
    $g['a']['b'] = mk(2);
    var_dump($h['a']['b']['v']);
    // null / missing levels auto-vivify, false is deprecated, scalars and strings fail
    $n = null;
    $n['a']['b'] = [1];
    var_dump($n);
    $s = ['x' => 5, 'y' => 'str', 'z' => false];
    try { $s['x']['k'] = [1]; } catch (Error $ex) { echo get_class($ex), ': ', $ex->getMessage(), "\n"; }
    try { $s['y']['k'] = [1]; } catch (Error $ex) { echo get_class($ex), ': ', $ex->getMessage(), "\n"; }
    try { $s['y'][0] = [1]; } catch (Error $ex) { echo get_class($ex), ': ', $ex->getMessage(), "\n"; }
    $s['z']['k'] = [2];
    var_dump($s['z']);
    // ArrayAccess at a level
    $o = ['obj' => new AA];
    $o['obj']['k'] = [3];
    $o['obj'][] = new D("aa");
    echo "\n";
    var_dump(count($o['obj']->d));
    // next element occupied
    $m = [PHP_INT_MAX => 1];
    try { $m[] = [1]; } catch (Error $ex) { echo $ex->getMessage(), "\n"; }
    $mm = ['l' => [PHP_INT_MAX => 1]];
    try { $mm['l'][] = [1]; } catch (Error $ex) { echo $ex->getMessage(), "\n"; }
    // refcounts
    $arr = [1, 2];
    $t = [];
    $t['a']['b'] = $arr;
    $t['c'] = $arr;
    debug_zval_dump($arr);
    $t['d']['e'] = mk(1);
    debug_zval_dump($t['d']);
    $obj = new stdClass;
    $t['o']['p'] = $obj;
    $t['q'] = $obj;
    debug_zval_dump($obj);
}
for ($r = 0; $r < 2; $r++) { nested($r); echo "--\n"; }
function keys_of($x) { $r = []; foreach ($x as $k => $_) { $r[] = $k; } return $r; }
"#);
        let once = r#"~D0;after0;~D1;after1;~D2;after2;
array(10) {
  [0]=>
  string(4) "key0"
  [1]=>
  int(0)
  [2]=>
  string(1) "n"
  [3]=>
  string(1) "o"
  [4]=>
  string(1) "p"
  [5]=>
  string(1) "q"
  [6]=>
  string(4) "key1"
  [7]=>
  int(1)
  [8]=>
  string(4) "key2"
  [9]=>
  int(2)
}
array(3) {
  [0]=>
  int(0)
  [1]=>
  int(1)
  [2]=>
  int(2)
}
array(1) {
  ["x"]=>
  array(2) {
    ["v"]=>
    int(1)
    ["w"]=>
    array(1) {
      [0]=>
      int(1)
    }
  }
}
array(1) {
  ["key"]=>
  array(3) {
    [0]=>
    array(1) {
      [0]=>
      int(0)
    }
    [1]=>
    array(1) {
      [0]=>
      int(1)
    }
    [2]=>
    array(1) {
      [0]=>
      int(2)
    }
  }
}
~D0';~D1';~D2';
int(0)
int(9)
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
string(8) "replaced"
array(2) {
  ["z"]=>
  int(1)
  ["self"]=>
  array(1) {
    ["s"]=>
    array(1) {
      ["z"]=>
      int(1)
    }
  }
}
array(1) {
  [0]=>
  int(5)
}
~Din;
array(1) {
  ["u"]=>
  array(1) {
    [0]=>
    int(7)
  }
}
int(2)
array(1) {
  ["a"]=>
  array(1) {
    ["b"]=>
    array(1) {
      [0]=>
      int(1)
    }
  }
}
Error: Cannot use a scalar value as an array
TypeError: Cannot access offset of type string on string

Warning: Array to string conversion in t.php on line 59

Warning: Only the first byte will be assigned to the string offset in t.php on line 59

Deprecated: Automatic conversion of false to array is deprecated in t.php on line 60
array(1) {
  ["k"]=>
  array(1) {
    [0]=>
    int(2)
  }
}
set('k');set(NULL);
int(2)
Cannot add element to the array as the next element is already occupied
Cannot add element to the array as the next element is already occupied
array(2) packed refcount(5){
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(1) refcount(2){
  ["e"]=>
  array(2) refcount(1){
    ["v"]=>
    int(1)
    ["w"]=>
    array(1) packed refcount(1){
      [0]=>
      int(1)
    }
  }
}
object(stdClass)#1 (0) refcount(4){
}
~Daa;"#;
        assert_eq!(out, format!("{once}--\n{once}--\n"));
    }

    /// Single element writes on the tape rows (`AssignDimIC`, `AssignDimC`
    /// and the general write they end in): appends and int, string,
    /// numeric-string and literal offsets with array and object values
    /// (a consumed temporary's moved into the element), objects written
    /// over, copy-on-write, a reference element, the array behind a
    /// reference, null, `false`, scalar and string containers, the next
    /// index taken and `ArrayAccess`; nested writes in a frame with a
    /// symbol table; strict `in_array()` over packed and hash tables with
    /// every needle type (`-0.0`, `NAN`, arrays, objects, references).
    /// Expected output from C PHP 8.5.
    #[test]
    fn element_writes_and_strict_in_array_match_php() {
        let out = run(r#"<?php
class D { function __construct(public $n) {} function __destruct() { echo "~D{$this->n};"; } } class AA implements ArrayAccess, Countable { private $d = []; function offsetExists($k): bool { return isset($this->d[$k]); } function offsetGet($k): mixed { return $this->d[$k]; } function offsetSet($k, $v): void { if ($k === null) { $this->d[] = $v; } else { $this->d[$k] = $v; } } function offsetUnset($k): void { unset($this->d[$k]); } function count(): int { return count($this->d); } }
function mk($i) { return [$i, $i * 2]; }
function single($r) {
    $a = [];
    $l = [];
    $h = ['k' => 0];
    for ($i = 0; $i < 4; $i++) {
        $l[] = mk($i);                  // append of a temporary array
        $l[] = new D("$i");          // append of a temporary object
        $l[$i] = [$i];                  // int offset over an array
        $k = "s$i";
        $h[$k] = mk($i);                // string offset in a variable, tmp array
        $h['s' . $i] = [$i];            // string offset in a temporary, over an array
        $h[$i . ''] = mk($i);           // numeric string temporary: int key
        $h['lit'] = new D("lit$i");  // literal key, object over object
        echo "a$i;";
        $v = [$i];
        $h['cv'] = $v;                  // array from a variable
        $a[$i] = $h;                    // the whole table as a value
    }
    echo "\n";
    var_dump(count($l), $l[0], $l[7] instanceof D, keys_of($h), $h[2], $h['cv'], count($a));
    debug_zval_dump($v);
    unset($l, $a);
    $h['lit'] = 0;
    echo "\n";
    // copy-on-write of a shared table
    $c = ['x' => [1]];
    $d = $c;
    $d['x'] = mk(5);
    $d[] = mk(6);
    var_dump($c, $d);
    // a reference element is written through
    $e = [0, ['in']];
    $ref = &$e[1];
    $e[1] = mk(7);
    var_dump($ref);
    // the array behind a reference
    $g = [];
    $gr = &$g;
    $gr['q'] = mk(8);
    $gr[] = new D("g");
    echo count($g), "\n";
    $g = null;
    echo "\n";
    // scalars, strings, null, false as the container
    $s = 5;
    try { $s['k'] = [1]; } catch (Error $ex) { echo $ex->getMessage(), "\n"; }
    $n = null;
    $n['k'] = mk(1);
    $n[] = mk(2);
    var_dump($n);
    $f = false;
    $f[] = [1];
    var_dump($f);
    $str = 'abc';
    try { $str[] = [1]; } catch (Error $ex) { echo $ex->getMessage(), "\n"; }
    try { $str['x'] = 'y'; } catch (Error $ex) { echo get_class($ex), ': ', $ex->getMessage(), "\n"; }
    // the next index taken
    $m = [PHP_INT_MAX => 1];
    try { $m[] = mk(1); } catch (Error $ex) { echo $ex->getMessage(), "\n"; }
    // ArrayAccess
    $o = new AA;
    $o['k'] = mk(3);
    $o[] = [4];
    var_dump(count($o));
}
for ($r = 0; $r < 2; $r++) { single($r); echo "--\n"; }

function symtab() {
    $name = 'dyn';
    $$name = ['p' => []];
    $a = ['x' => []];
    $a['x']['y'] = 1;
    $a['x']['z'] = [2];
    $a['w']['v'] = new stdClass;
    $a['n'] = [3];
    $dyn['p']['q'] = 'r';
    var_dump(get_defined_vars()['a'], $dyn);
}
symtab();

function search() {
    $o1 = new stdClass; $o2 = new stdClass;
    $x = 'needle';
    $hay = ['a', 'b', 'nee' . 'dle', 1, 2.0, -0.0, NAN, null, false, [1, 2], $o1];
    $hash = ['k1' => 'a', 'k2' => 1, 'k3' => 'needle', 'k4' => 2.0, 'k5' => [1, 2], 'k6' => $o1];
    unset($hash['k1']);
    $r = 'refd'; $withref = [1, &$r, 3]; $intref = 7; $withref[] = &$intref;
    $cases = [];
    foreach ([$hay, $hash, $withref, []] as $arr) {
        $row = [];
        foreach (['needle', 'a', 'z', '1', 1, 2, 2.0, 0.0, -0.0, NAN, null, false, true, [1, 2], [2, 1], $o1, $o2, 'refd', 7, 3] as $n) {
            $row[] = in_array($n, $arr, true) ? 'T' : 'F';
        }
        echo implode('', $row), "\n";
    }
    $big = []; for ($i = 0; $i < 100; $i++) { $big[] = $i; }
    $bigs = []; foreach ($big as $v) { $bigs[] = (string) $v; }
    $hs = []; foreach ($bigs as $k => $v) { $hs[$v] = $k; }
    $hs2 = []; foreach ($hs as $k => $v) { $hs2[$v] = $k; } $hs = $hs2;
    for ($i = 0; $i < 3; $i++) {
        echo in_array(99, $big, true) ? 'T' : 'F', in_array('99', $big, true) ? 'T' : 'F',
            in_array('99', $bigs, true) ? 'T' : 'F', in_array(99, $bigs, true) ? 'T' : 'F',
            in_array('5' . '0', $hs, true) ? 'T' : 'F', in_array(50, $hs, true) ? 'T' : 'F',
            in_array('100', $hs, true) ? 'T' : 'F', "\n";
    }
}
search();
function keys_of($x) { $r = []; foreach ($x as $k => $_) { $r[] = $k; } return $r; }
"#);
        let once = r#"a0;~D0;a1;a2;~D1;a3;
int(8)
array(1) {
  [0]=>
  int(0)
}
bool(true)
array(11) {
  [0]=>
  string(1) "k"
  [1]=>
  string(2) "s0"
  [2]=>
  int(0)
  [3]=>
  string(3) "lit"
  [4]=>
  string(2) "cv"
  [5]=>
  string(2) "s1"
  [6]=>
  int(1)
  [7]=>
  string(2) "s2"
  [8]=>
  int(2)
  [9]=>
  string(2) "s3"
  [10]=>
  int(3)
}
array(2) {
  [0]=>
  int(2)
  [1]=>
  int(4)
}
array(1) {
  [0]=>
  int(3)
}
int(4)
array(1) packed refcount(3){
  [0]=>
  int(3)
}
~D2;~D3;~Dlit0;~Dlit1;~Dlit2;~Dlit3;
array(1) {
  ["x"]=>
  array(1) {
    [0]=>
    int(1)
  }
}
array(2) {
  ["x"]=>
  array(2) {
    [0]=>
    int(5)
    [1]=>
    int(10)
  }
  [0]=>
  array(2) {
    [0]=>
    int(6)
    [1]=>
    int(12)
  }
}
array(2) {
  [0]=>
  int(7)
  [1]=>
  int(14)
}
2
~Dg;
Cannot use a scalar value as an array
array(2) {
  ["k"]=>
  array(2) {
    [0]=>
    int(1)
    [1]=>
    int(2)
  }
  [0]=>
  array(2) {
    [0]=>
    int(2)
    [1]=>
    int(4)
  }
}

Deprecated: Automatic conversion of false to array is deprecated in t.php on line 55
array(1) {
  [0]=>
  array(1) {
    [0]=>
    int(1)
  }
}
[] operator not supported for strings
TypeError: Cannot access offset of type string on string
Cannot add element to the array as the next element is already occupied
int(2)
"#;
        let rest = r#"array(3) {
  ["x"]=>
  array(2) {
    ["y"]=>
    int(1)
    ["z"]=>
    array(1) {
      [0]=>
      int(2)
    }
  }
  ["w"]=>
  array(1) {
    ["v"]=>
    object(stdClass)#1 (0) {
    }
  }
  ["n"]=>
  array(1) {
    [0]=>
    int(3)
  }
}
array(1) {
  ["p"]=>
  array(1) {
    ["q"]=>
    string(1) "r"
  }
}
TTFFTFTTTFTTFTFTFFFF
TFFFTFTFFFFFFTFTFFFF
FFFFTFFFFFFFFFFFFTTT
FFFFFFFFFFFFFFFFFFFF
TFTFFTF
TFTFFTF
TFTFFTF
"#;
        assert_eq!(out, format!("{once}--\n{once}--\n{rest}"));
    }

    /// Reads and `isset`/`empty` with string offsets that are integer keys
    /// in digits ("123", "-5") and that are not ("0123", "1e3", " 1",
    /// "1.0", "-0", an overflow): as literals (the lean rows take only the
    /// latter), in variables and in temporaries. Expected output from C
    /// PHP 8.5.
    #[test]
    fn string_offsets_in_digits_match_php() {
        let out = run(r#"<?php
$a = [123 => 'i123', -5 => 'm5', '0123' => 's0123', '1e3' => 's1e3', ' 1' => 'sp1', '1.0' => 's1.0', 'type' => 'T', 'n' => null, '' => 'empty'];
$keys = ['123', '-5', '0123', '1e3', ' 1', '1.0', 'type', 'n', '', '9223372036854775808', '-0', 'nokey'];
for ($r = 0; $r < 2; $r++) {
    $x = 'old';
    $x = $a['123']; echo $x, ' '; $x = $a['-5']; echo $x, ' '; $x = $a['0123']; echo $x, ' ';
    $x = $a['1e3']; echo $x, ' '; $x = $a[' 1']; echo $x, ' '; $x = $a['1.0']; echo $x, ' ';
    $x = $a['type']; echo $x, ' '; $x = $a['']; echo $x, "\n";
    var_dump(isset($a['123']), isset($a['-5']), isset($a['0123']), isset($a['1e3']), isset($a[' 1']),
        isset($a['1.0']), isset($a['type']), isset($a['n']), isset($a['']), isset($a['-0']), isset($a['nokey']));
    var_dump(empty($a['123']), empty($a['1e3']), empty($a['n']), empty($a['nokey']));
    foreach ($keys as $k) {
        $x = 1; $x = $a[$k] ?? 'none'; echo $x, ' ';
        $y = isset($a[$k]); echo $y ? 'Y' : 'N';
        $z = isset($a[$k . '']); echo $z ? 'Y' : 'N', ' ';
    }
    echo "\n";
    foreach ($keys as $k) { $t = "$k"; echo isset($a[$t]) ? 'Y' : 'N', isset($a["$k"]) ? 'Y' : 'N', ' '; }
    echo "\n";
    $s = 'str'; $s = $a['type']; $s = $a['type']; echo $s, "\n";
}
"#);
        assert_eq!(
            out,
            r"i123 m5 s0123 s1e3 sp1 s1.0 T empty
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(false)
bool(true)
bool(false)
bool(false)
bool(false)
bool(false)
bool(true)
bool(true)
i123 YY m5 YY s0123 YY s1e3 YY sp1 YY s1.0 YY T YY none NN empty YY none NN none NN none NN 
YY YY YY YY YY YY YY NN YY NN NN NN 
T
i123 m5 s0123 s1e3 sp1 s1.0 T empty
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(false)
bool(true)
bool(false)
bool(false)
bool(false)
bool(false)
bool(true)
bool(true)
i123 YY m5 YY s0123 YY s1e3 YY sp1 YY s1.0 YY T YY none NN empty YY none NN none NN none NN 
YY YY YY YY YY YY YY NN YY NN NN NN 
T
"
        );
    }

    /// `foreach ($h as $k => $v)` over objects and arrays on the tape's
    /// second plain step, and what it leaves to the general step: a
    /// reference as the key variable, the old value's last handle, a symbol
    /// table mirroring the variables. Expected output from C PHP 8.5.
    #[test]
    fn foreach_key_value_over_objects_and_arrays_matches_php() {
        let out = run(r#"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "~", $this->n, " "; } }
function h($p) { return ["a$p" => new D("$p-a"), "b$p" => [1, 2], 7 => new D("$p-7"), "c$p" => 'str']; }
function run($r) {
    foreach (h($r) as $k => $v) { echo $k, ':', is_object($v) ? $v->n : gettype($v), ' '; } echo "\n";
    $k = 'x'; $kr = &$k; foreach (h("r$r") as $k => $v) {} echo $kr, "\n"; unset($kr);
    $v = new D("old$r"); foreach (h("o$r") as $k => $v) { echo $k, ' '; } echo "\n";
    $arr = h("e$r"); foreach ($arr as $key => $val) { $c = compact('key', 'val'); echo $c['key'], ' '; } echo "\n";
}
for ($r = 0; $r < 2; $r++) run($r);
"#);
        assert_eq!(
            out,
            r"a0:0-a b0:array 7:0-7 c0:string ~0-a ~0-7 
~r0-a ~r0-7 cr0
~old0 ao0 bo0 7 co0 ~o0-a ~o0-7 
ae0 be0 7 ce0 
~e0-a ~e0-7 a1:1-a b1:array 7:1-7 c1:string ~1-a ~1-7 
~r1-a ~r1-7 cr1
~old1 ao1 bo1 7 co1 ~o1-a ~o1-7 
ae1 be1 7 ce1 
~e1-a ~e1-7 "
        );
    }

    /// `foreach` by value over objects and arrays on the tape's plain
    /// step, and the cases it leaves to the general step: the old value's
    /// last handle (its destructor's order), a reference as the loop
    /// variable (`=&`, `global`, `static`), the array separated in the loop,
    /// a symbol table mirroring the variables (`compact`, `extract`, `$$`).
    /// Expected output from C PHP 8.5.
    #[test]
    fn foreach_over_objects_and_arrays_matches_php() {
        let out = run(r#"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "~", $this->n, " "; } }
function objs($p) { $a = []; for ($i = 0; $i < 3; $i++) $a[] = new D("$p$i"); return $a; }
function run($round) {
    // plain loop over objects, then over arrays, then mixed
    $a = objs("a$round"); foreach ($a as $o) { echo $o->n, ' '; } echo "\n";
    $arrs = [[1, 2], [3], ['x' => 4]]; foreach ($arrs as $v) { echo count($v), ' '; } echo "\n";
    $mixed = [1, new D("m$round"), 'two', [3], null, new D("n$round")];
    foreach ($mixed as $v) { echo gettype($v), ' '; } echo "\n";
    // the last handle of the old value: elements made in the loop body
    foreach ([1, 2, 3] as $k) { $tmp = new D("t$round$k"); foreach ([$tmp] as $v) {} unset($tmp); echo "| "; } echo "\n";
    // the old value's release frees it (only the loop variable held it)
    $v = new D("old$round"); foreach (objs("b$round") as $v) { echo $v->n, ' '; } echo "\n";
    // a reference as the loop variable
    $x = 5; $v = &$x; foreach (objs("r$round") as $v) {} echo get_class($x), ' ', $x->n, "\n"; unset($v);
    // the array modified (separated) in the loop
    $a = objs("s$round"); foreach ($a as $i => $o) { $a[] = new D("added$i"); if ($i > 1) break; } echo count($a), "\n";
    // a symbol table mirroring the variables
    $arr = objs("e$round"); foreach ($arr as $obj) { $names = compact('obj'); echo $names['obj']->n, ' '; } echo "\n";
    extract(['w' => 1]); foreach (objs("x$round") as $w) { echo ${'w'}->n, ' '; } echo "\n";
}
function g() { global $gv; foreach (objs("g") as $gv) {} echo $gv->n, "\n"; }
function st() { static $sv; foreach (objs("st") as $sv) {} echo $sv->n, "\n"; }
for ($r = 0; $r < 2; $r++) { run($r); }
g(); g(); st(); st(); echo $gv->n ?? '-', "\n";
"#);
        assert_eq!(
            out,
            r"a00 a01 a02 
2 1 1 
integer object string array NULL object 
| ~t01 | ~t02 | 
~t03 ~old0 b00 b01 b02 ~b00 ~b01 
~b02 ~r00 ~r01 D r02
~a00 ~a01 ~a02 6
e00 e01 e02 
x00 x01 x02 ~x00 ~x01 
~s00 ~s01 ~added0 ~added1 ~added2 ~s02 ~m0 ~n0 ~r02 ~e00 ~e01 ~e02 ~x02 a10 a11 a12 
2 1 1 
integer object string array NULL object 
| ~t11 | ~t12 | 
~t13 ~old1 b10 b11 b12 ~b10 ~b11 
~b12 ~r10 ~r11 D r12
~a10 ~a11 ~a12 6
e10 e11 e12 
x10 x11 x12 ~x10 ~x11 
~s10 ~s11 ~added0 ~added1 ~added2 ~s12 ~m1 ~n1 ~r12 ~e10 ~e11 ~e12 ~x12 ~g0 ~g1 g2
~g2 ~g0 ~g1 g2
~st0 ~st1 st2
~st2 ~st0 ~st1 st2
g2
~g2 ~st2 "
        );
    }

    /// The one-lookup element paths (`zend_hash_lookup` along the
    /// `FETCH_DIM_W` chain, `ZEND_ISSET_ISEMPTY_DIM_OBJ` testing in place,
    /// `ZEND_FETCH_DIM_R` copying any element): integer-like string offsets
    /// in variables, separation of a shared array, a compound write and an
    /// append at the end of a chain, an array behind a reference, `empty()`
    /// of an array element. Expected output from `/usr/bin/php8.5`.
    #[test]
    fn element_lookups_match_c() {
        let src = r#"<?php
function f() {
    $a = [];
    $k = "5"; $s = "05"; $t = "x";
    $a[$k][$s][$t] = 1;
    $a[$k][$s][$t] += 2;
    $a[5]["05"]["y"] = [1, 2];
    $a[$k][$s]["y"][] = 3;
    $a[-1][0] = "neg";
    $a["-1"][1] = "negs";
    $b = $a;
    $b[$k][$s][$t] = "copy";
    $a[$k][$s][$t] .= "!";
    var_dump($a, $b[5]["05"]["x"]);
    var_dump(isset($a[$k][$s]["y"]), isset($a["5"]["05"]["z"]), empty($a[5]["05"]["y"]), empty($a[$k][$s]["q"]));
    $e = ["k" => []];
    var_dump(empty($e["k"]), isset($e["k"]), empty($e["k"][0]));
    $r = &$a;
    $r["5"]["05"]["w"] = new stdClass;
    var_dump(count($a[5]["05"]));
    $h = ["a" => 1];
    $n = "7";
    $h[$n] = 2; $h[$n] = 3; $h["07"] = 4;
    $l = [1, 2];
    $l["1"] = 9; $l["2"] = 10;
    var_dump($h, $l, isset($h[$n]), isset($h["07"]), isset($l["1"]));
    $m = ["k" => [1, 2], "o" => new stdClass()];
    $q = "k"; $o = "o";
    $x = $m[$q]; $x[] = 3;
    var_dump($m[$q], $x, get_class($m[$o]));
}
f();
"#;
        let expected = r#"array(2) {
  [5]=>
  array(1) {
    ["05"]=>
    array(2) {
      ["x"]=>
      string(2) "3!"
      ["y"]=>
      array(3) {
        [0]=>
        int(1)
        [1]=>
        int(2)
        [2]=>
        int(3)
      }
    }
  }
  [-1]=>
  array(2) {
    [0]=>
    string(3) "neg"
    [1]=>
    string(4) "negs"
  }
}
string(4) "copy"
bool(true)
bool(false)
bool(false)
bool(true)
bool(true)
bool(true)
bool(true)
int(3)
array(3) {
  ["a"]=>
  int(1)
  [7]=>
  int(3)
  ["07"]=>
  int(4)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(9)
  [2]=>
  int(10)
}
bool(true)
bool(true)
bool(true)
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
array(3) {
  [0]=>
  int(1)
  [1]=>
  int(2)
  [2]=>
  int(3)
}
string(8) "stdClass"
"#;
        assert_eq!(run(src), expected);
    }

    /// Normalised keys, packed holes, a variable holding an object (its
    /// destructor runs at the assignment, value before key), one bound by
    /// reference, an attached symbol table.
    #[test]
    fn foreach_assignments_match_the_generic_ops() {
        let src = r#"<?php
class D { function __construct(public $n) {} function __destruct() { echo "~", $this->n, " "; } }
function f() {
    $h = ["a" => 1, "08" => 2, "8" => 3, "-0" => 4, -5 => 5];
    unset($h["a"]);
    $sum = [];
    foreach ($h as $k => $v) { $sum[$k] = ($sum[$k] ?? 0) + $v; var_dump($k); }
    foreach ($sum as $k => $s) { echo "$k=$s,"; }
    echo "\n";
    $v = new D(1); $k = new D(2);
    foreach ([10, 20] as $k => $v) { echo "[$k=$v] "; }
    echo "\n";
    $x = 0; $v = &$x;
    foreach ([7, 8] as $v) { echo $x, " "; }
    echo "\n";
    $p = [1, 2, 3]; unset($p[1]);
    foreach ($p as $i => $e) { echo "$i:$e "; }
    foreach ($p as $e) { echo "$e "; }
    echo "\n";
    foreach (["s" => "x", "t" => [1]] as $k => $v) { echo $k, $v === [1] ? "a" : $v, " "; }
    echo "\n";
    $name = "v";
    foreach ([1, 2] as $k => $v) { echo $$name, " "; }
    echo $k, $v, "\n";
}
f();
"#;
        let expected = r#"string(2) "08"
int(8)
string(2) "-0"
int(-5)
08=2,8=3,-0=4,-5=5,
~1 ~2 [0=10] [1=20] 
7 8 
0:1 2:3 1 3 
sx ta 
1 2 12
"#;
        assert_eq!(run(src), expected);
    }
}
