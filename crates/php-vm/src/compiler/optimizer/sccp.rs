// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Pass 8: SCCP (Sparse Conditional Constant Propagation) & DFA (`ZEND_OPTIMIZER_PASS_8`)
//!
//! - Global SSA temporary constant propagation: for any temporary Tmp(t) defined
//!   by Move { src: Lit(l), dst: t }, `AssignCv` { val: Lit(l), dst: Some(t) },
//!   copy propagation from aliases, or folded constant operations
//!   (Bin, Unary, Cast, Strlen, `TypeCheck`), substitute Lit(l) at all read sites across ops and places.
//! - Conditional branch simplification: evaluate branches with constant conditions
//!   (`JmpZ`, `JmpNz`, `CmpJmp`) and simplify to Jmp or Nop.
//! - Inter-block forward DFA CV constant propagation: Kildall-style lattice dataflow
//!   analysis over basic blocks, propagating constants across block boundaries and joins.

use super::pass1::{fold_bin_op, fold_cast, fold_unary_op};
use super::{
    add_or_find_literal, for_each_operand_mut, for_each_place_operand, for_each_place_operand_mut,
    OptContext,
};
use crate::compiler::expr::const_truthiness;
use crate::opcode::{
    type_mask, ArgSrc, BinKind, CastKind, ClassSpec, FetchMode, IncDecKind, Op, OpArray, Operand,
    Place, PlaceBase, PlaceId, Seg,
};
use php_runtime::{ArrayKey, BinaryOp, Value, ZArray, ZStr};
use php_runtime::{KeyOwned, Kind, Owned};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CvLattice {
    Top,
    Const(u32),
    /// An array of which only some elements are known (sccp.c
    /// `PARTIAL_ARRAY`): the literal holds the known elements; any other
    /// key may or may not exist. Only reads of a known element fold.
    Partial(u32),
    /// Not yet assigned (a local at function entry). Its read warns, so it
    /// never folds; it only lets `$a[k] = v` build an array (writing a
    /// dimension of an undefined variable raises nothing). Any op naming
    /// it other than such a write makes it [`CvLattice::Bottom`].
    Undef,
    Bottom,
}

fn meet_cv(a: CvLattice, b: CvLattice, literals: &mut Vec<Value>) -> CvLattice {
    match (a, b) {
        (CvLattice::Top, other) | (other, CvLattice::Top) => other,
        (a, b) if a == b => a,
        (CvLattice::Const(l1), CvLattice::Const(l2))
            if l1 == l2
                || super::literals_equal(&literals[l1 as usize], &literals[l2 as usize]) =>
        {
            CvLattice::Const(l1)
        }
        (
            CvLattice::Const(l1) | CvLattice::Partial(l1),
            CvLattice::Const(l2) | CvLattice::Partial(l2),
        ) => common_elements(literals, l1, l2).map_or(CvLattice::Bottom, CvLattice::Partial),
        _ => CvLattice::Bottom,
    }
}

/// Whether two constants are the same value to the propagation (sccp.c
/// `sccp_values_differ`): as `===`, but `0.0` and `-0.0` are two values
/// (`===` holds them equal, and a join that kept one of them for both
/// paths gave the wrong sign on the other, GH-24063), in an array as well;
/// arrays are the same with the same keys and the same values in the same
/// order.
fn same_constant(a: &Value, b: &Value) -> bool {
    match (a.kind(), b.kind()) {
        (Kind::Float(x), Kind::Float(y)) => x.to_bits() == y.to_bits(),
        (Kind::Array(x), Kind::Array(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y.iter())
                    .all(|((ka, va), (kb, vb))| ka == kb && same_constant(va, vb))
        }
        _ => php_runtime::ops::is_identical(a, b).unwrap_or(false),
    }
}

/// The elements two array literals share, key and same value
/// ([`same_constant`]; sccp.c `join_partial_arrays`), as an array literal;
/// `None` unless both are arrays.
fn common_elements(literals: &mut Vec<Value>, l1: u32, l2: u32) -> Option<u32> {
    let (Some(Kind::Array(a)), Some(Kind::Array(b))) = (
        literals.get(l1 as usize).map(Value::kind),
        literals.get(l2 as usize).map(Value::kind),
    ) else {
        return None;
    };
    let mut common = ZArray::new();
    let h = common.make_mut();
    for (k, v) in a {
        if b.get(k).is_some_and(|w| same_constant(v, w)) {
            h.insert(k.clone(), v.clone());
        }
    }
    Some(add_or_find_array_literal(literals, common))
}

fn fold_abs(val: &Value) -> Option<Value> {
    match val.kind() {
        Kind::Int(i) => Some(if *i == i64::MIN {
            #[allow(clippy::cast_precision_loss)]
            Value::Float(-(*i as f64))
        } else {
            Value::Int(i.abs())
        }),
        Kind::Float(fl) => Some(Value::Float(fl.abs())),
        _ => None,
    }
}

/// `ZEND_STRLEN` of a literal: only a string folds (sccp.c / pass1.c). A
/// null deprecates ("Passing null to parameter #1 ($string) of type string
/// is deprecated", which an error handler may turn into an exception), and
/// under `strict_types` an int, float or bool throws a `TypeError`.
fn fold_strlen(val: &Value) -> Option<i64> {
    match val.kind() {
        Kind::Str(s) => i64::try_from(s.len()).ok(),
        _ => None,
    }
}

/// The CV that `place` names when it is a plain variable (`$cv`, no
/// dimension or property).
fn plain_cv(places: &[Place], place: PlaceId) -> Option<u32> {
    let p = places.get(place as usize)?;
    match p.base {
        PlaceBase::Cv(cv) if p.segs.is_empty() => Some(cv),
        _ => None,
    }
}

/// The literal of the only dimension of `place` (`base[lit]`).
fn single_dim_lit(place: &Place) -> Option<u32> {
    match place.segs.as_slice() {
        [Seg::Dim(Operand::Lit(l))] => Some(*l),
        _ => None,
    }
}

/// What reading `container[dim]` gives when that read can raise no
/// diagnostic: an existing element of a literal array, or an in-range
/// offset of a literal string (sccp.c `ct_eval_fetch_dim`). A `list()`
/// fetch from a string gives `null`, so only arrays fold there.
fn fold_fetch_dim(container: &Value, dim: &Value, mode: FetchMode) -> Option<Value> {
    let val = match (container.kind(), dim.kind()) {
        (Kind::Array(arr), Kind::Int(i)) => arr.get_int(*i).cloned()?,
        (Kind::Array(arr), Kind::Str(s)) => arr.get_sym(s.as_bytes()).cloned()?,
        (Kind::Str(s), Kind::Int(i)) if mode != FetchMode::List => {
            let len = i64::try_from(s.len()).ok()?;
            let idx = if *i < 0 { i.checked_add(len)? } else { *i };
            if !(0..len).contains(&idx) {
                return None;
            }
            let byte = *s.as_bytes().get(usize::try_from(idx).ok()?)?;
            Value::Str(ZStr::from(vec![byte]))
        }
        _ => return None,
    };
    // Only plain values: never hand out a reference, object or resource.
    val.ty_in(
        php_runtime::tymask::UNDEF
            | php_runtime::tymask::NULL
            | php_runtime::tymask::BOOL
            | php_runtime::tymask::LONG
            | php_runtime::tymask::DOUBLE
            | php_runtime::tymask::STRING
            | php_runtime::tymask::ARRAY,
    )
    .then_some(val)
}

/// What `isset(container[dim])` (or `empty(...)` when `empty`) gives for a
/// known container and offset (sccp.c `ct_eval_isset_dim`). Neither ever
/// warns: an array element is looked up (only integer and string keys
/// fold), a string offset is range-checked (only integer offsets fold), a
/// scalar has no elements. `None` when it does not fold.
fn fold_isset_dim(container: &Value, dim: &Value, empty: bool) -> Option<bool> {
    match container.kind() {
        Kind::Array(arr) => {
            let elem = match dim.kind() {
                Kind::Int(i) => arr.get_int(*i),
                Kind::Str(s) => arr.get_sym(s.as_bytes()),
                _ => return None,
            };
            match (empty, elem) {
                (false, elem) => Some(elem.is_some_and(|v| {
                    !v.ty_in(php_runtime::tymask::UNDEF | php_runtime::tymask::NULL)
                })),
                (true, None) => Some(true),
                (true, Some(v)) => const_truthiness(v).map(|t| !t),
            }
        }
        Kind::Str(s) => {
            let Kind::Int(i) = dim.kind() else {
                return None;
            };
            let len = i64::try_from(s.len()).ok()?;
            let idx = if *i < 0 { i.checked_add(len)? } else { *i };
            if !(0..len).contains(&idx) {
                return Some(empty);
            }
            if !empty {
                return Some(true);
            }
            let byte = *s.as_bytes().get(usize::try_from(idx).ok()?)?;
            Some(byte == b'0')
        }
        Kind::Undef | Kind::Null | Kind::Bool(_) | Kind::Int(_) | Kind::Float(_) => Some(empty),
        _ => None,
    }
}

/// The container and offset literals of an `isset()`/`empty()` place
/// `container[dim]`: a literal base, or a CV holding a known constant.
/// Whether the container is a partial array (only its known elements
/// fold: any other key may exist).
fn isset_operands(place: &Place, cur_state: &[CvLattice]) -> Option<(u32, u32, bool)> {
    let (container, partial) = match &place.base {
        PlaceBase::Value(Operand::Lit(c)) => (*c, false),
        PlaceBase::Cv(cv) => match cur_state.get(*cv as usize) {
            Some(CvLattice::Const(l)) => (*l, false),
            Some(CvLattice::Partial(l)) => (*l, true),
            _ => return None,
        },
        _ => return None,
    };
    Some((container, single_dim_lit(place)?, partial))
}

/// Compile-time evaluation of a pure internal function on constant
/// arguments (sccp.c `ct_eval_func_call`: functions whose stub carries
/// `@compile-time-eval`). Only exact argument types fold, so no coercion
/// (and no `strict_types` difference) is involved; an argument the
/// function rejects (a `ValueError`) leaves the call alone.
fn ct_eval_func_call(name: &[u8], args: &[&Value]) -> Option<Value> {
    let string = |b: Vec<u8>| Some(Value::Str(ZStr::from(b)));
    let digest = |name: &[u8], s: &ZStr| -> Vec<u8> {
        if name == b"md5" {
            php_hash::md5(s.as_bytes()).to_vec()
        } else {
            php_hash::sha1(s.as_bytes()).to_vec()
        }
    };
    match (name, php_runtime::Kinds::of(args).as_slice()) {
        (b"md5" | b"sha1", &[Kind::Str(s)]) => {
            string(php_hash::bin2hex(&digest(name, s)).into_bytes())
        }
        (b"md5" | b"sha1", &[Kind::Str(s), Kind::Bool(raw)]) => {
            let d = digest(name, s);
            string(if *raw {
                d
            } else {
                php_hash::bin2hex(&d).into_bytes()
            })
        }
        (b"bin2hex", &[Kind::Str(s)]) => string(php_hash::bin2hex(s.as_bytes()).into_bytes()),
        (b"str_increment", &[Kind::Str(s)]) => {
            string(php_stdstr::transform::str_increment(s.as_bytes()).ok()?)
        }
        (b"str_decrement", &[Kind::Str(s)]) => {
            string(php_stdstr::transform::str_decrement(s.as_bytes()).ok()?)
        }
        // `substr()` never fails (an offset or length outside the string
        // gives a shorter or empty string).
        (b"substr", &[Kind::Str(s), Kind::Int(off)]) => {
            string(php_stdstr::search::substr(s.as_bytes(), *off, None).to_vec())
        }
        (b"substr", &[Kind::Str(s), Kind::Int(off), Kind::Int(len)]) => {
            string(php_stdstr::search::substr(s.as_bytes(), *off, Some(*len)).to_vec())
        }
        (b"substr", &[Kind::Str(s), Kind::Int(off), Kind::Undef | Kind::Null]) => {
            string(php_stdstr::search::substr(s.as_bytes(), *off, None).to_vec())
        }
        _ => None,
    }
}

/// `INIT_FCALL f; SEND_VAL c...; T = DO_ICALL` of a function
/// [`ct_eval_func_call`] evaluates becomes `T = QM_ASSIGN result`. The call
/// must be straight-line (only `NOP`s and folded constant moves between its
/// steps) and name a global function resolved at compile time (no
/// namespace fallback) that is not disabled. Calls are visited innermost
/// first, so `bin2hex(md5($s, true))` folds in one go.
fn fold_const_func_calls(
    op_array: &mut OpArray,
    sapi_name: Option<&Value>,
    def_count: &[u32],
    lit_def: &mut [Option<u32>],
) -> bool {
    let mut changed = false;
    for i in (0..op_array.ops.len()).rev() {
        let Op::InitFCall {
            name,
            fallback: None,
            ..
        } = op_array.ops[i]
        else {
            continue;
        };
        let Some(fname) = op_array.literals.get(name as usize).and_then(Value::as_str) else {
            continue;
        };
        let fname = fname.as_bytes().to_ascii_lowercase();
        if super::is_disabled_function(&fname) {
            continue;
        }
        let mut args = Vec::new();
        let mut sends = Vec::new();
        let mut call = None;
        for (j, op) in op_array.ops.iter().enumerate().skip(i + 1) {
            match op {
                // A `CHECK_VAR` between the arguments stays where it is:
                // its warning comes first either way, and a folded call
                // raises nothing.
                Op::Nop
                | Op::Free(Operand::Cv(_))
                | Op::Move {
                    src: Operand::Lit(_),
                    ..
                } => {}
                Op::Send {
                    src: ArgSrc::Val(arg) | ArgSrc::CallResult(arg),
                } => {
                    let Some(l) = known_lit(arg, lit_def) else {
                        break;
                    };
                    args.push(l);
                    sends.push(j);
                }
                Op::DoCall { dst } => {
                    call = Some((j, *dst));
                    break;
                }
                _ => break,
            }
        }
        let Some((call_idx, dst)) = call else {
            continue;
        };
        let vals: Option<Vec<&Value>> = args
            .iter()
            .map(|&l| op_array.literals.get(l as usize))
            .collect();
        // `php_sapi_name()` (`@compile-time-eval`): the SAPI's `PHP_SAPI`.
        let sapi = (fname == b"php_sapi_name" && args.is_empty())
            .then(|| sapi_name.cloned())
            .flatten();
        let Some(result) = sapi.or_else(|| vals.and_then(|v| ct_eval_func_call(&fname, &v))) else {
            continue;
        };
        let lit = add_or_find_literal(&mut op_array.literals, result);
        op_array.ops[i] = Op::Nop;
        for j in sends {
            op_array.ops[j] = Op::Nop;
        }
        op_array.ops[call_idx] = match dst {
            Some(d) => {
                if def_count.get(d as usize).copied() == Some(1) {
                    if let Some(slot) = lit_def.get_mut(d as usize) {
                        *slot = Some(lit);
                    }
                }
                Op::Move {
                    src: Operand::Lit(lit),
                    dst: d,
                }
            }
            None => Op::Nop,
        };
        changed = true;
    }
    changed
}

/// For an in-place update of a plain CV (`$cv op= val`, `++$cv`, ...):
/// the CV and its new constant (the literal index), or `None` for the
/// constant when the result is not known. `None` overall when `op` is no
/// such update.
fn plain_cv_update(
    op: &Op,
    places: &[Place],
    cur_state: &[CvLattice],
    literals: &mut Vec<Value>,
) -> Option<(u32, Option<u32>)> {
    let place = match op {
        Op::AssignOp { place, .. } | Op::IncDec { place, .. } => *place,
        _ => return None,
    };
    let cv = plain_cv(places, place)?;
    let CvLattice::Const(cur) = *cur_state.get(cv as usize)? else {
        return Some((cv, None));
    };
    let res = match op {
        Op::AssignOp { op: bop, val, .. } => {
            let rhs = match val {
                Operand::Lit(l) => Some(*l),
                Operand::Cv(c) => match cur_state.get(*c as usize) {
                    Some(CvLattice::Const(l)) => Some(*l),
                    _ => None,
                },
                _ => None,
            };
            rhs.and_then(|l| {
                let a = literals.get(cur as usize)?.clone();
                let b = literals.get(l as usize)?.clone();
                fold_bin_op(BinKind::Arith(*bop), &a, &b)
            })
        }
        Op::IncDec { kind, .. } => match literals.get(cur as usize).map(Value::kind) {
            Some(Kind::Int(i)) => match kind {
                IncDecKind::PreInc | IncDecKind::PostInc => i.checked_add(1),
                IncDecKind::PreDec | IncDecKind::PostDec => i.checked_sub(1),
            }
            .map(Value::Int),
            _ => None,
        },
        _ => None,
    };
    Some((cv, res.map(|v| add_or_find_literal(literals, v))))
}

/// `$cv[k] op= v` and `++$cv[k]` & co. (one dimension, CV base): the CV and,
/// when the CV holds a known array with a known element under a literal or
/// known key, and `v` is known, the literals of the new array and of the
/// new element. `(cv, None)` when the result is not known.
fn dim_cv_update(
    op: &Op,
    places: &[Place],
    cur_state: &[CvLattice],
    literals: &mut Vec<Value>,
) -> Option<(u32, Option<(u32, u32)>)> {
    let place = match op {
        Op::AssignOp { place, .. } | Op::IncDec { place, .. } => *place,
        _ => return None,
    };
    let p = places.get(place as usize)?;
    let PlaceBase::Cv(cv) = p.base else {
        return None;
    };
    let [Seg::Dim(k)] = p.segs.as_slice() else {
        return None;
    };
    let CvLattice::Const(cur) = *cur_state.get(cv as usize)? else {
        return Some((cv, None));
    };
    let new = (|| {
        let Kind::Array(arr) = literals.get(cur as usize)?.kind() else {
            return None;
        };
        let key = match literals.get(cv_or_lit(k, cur_state)? as usize)?.kind() {
            Kind::Int(n) => ArrayKey::Int(*n),
            Kind::Str(s) => ArrayKey::from_zstr(s),
            _ => return None,
        };
        let elem = arr.get(&key)?.clone();
        let res = match op {
            Op::AssignOp { op: bop, val, .. } => {
                let rhs = literals.get(cv_or_lit(val, cur_state)? as usize)?.clone();
                fold_bin_op(BinKind::Arith(*bop), &elem, &rhs)?
            }
            Op::IncDec { kind, .. } => match elem.into_owned() {
                Owned::Int(i) => Value::Int(match kind {
                    IncDecKind::PreInc | IncDecKind::PostInc => i.checked_add(1)?,
                    IncDecKind::PreDec | IncDecKind::PostDec => i.checked_sub(1)?,
                }),
                _ => return None,
            },
            _ => return None,
        };
        let mut arr = arr.clone();
        arr.make_mut().insert(key, res.clone());
        Some((arr, res))
    })();
    Some((
        cv,
        new.map(|(arr, res)| {
            (
                add_or_find_array_literal(literals, arr),
                add_or_find_literal(literals, res),
            )
        }),
    ))
}

/// The literal of `operand` when it is a literal or a CV with a known
/// constant.
fn cv_or_lit(operand: &Operand, cur_state: &[CvLattice]) -> Option<u32> {
    match operand {
        Operand::Lit(l) => Some(*l),
        Operand::Cv(c) => match cur_state.get(*c as usize) {
            Some(CvLattice::Const(l)) => Some(*l),
            _ => None,
        },
        _ => None,
    }
}

/// The literal index of an array that is the same constant as `arr`
/// ([`same_constant`]), adding it when there is none, so the dataflow sees
/// the same constant on every visit (a fresh index for the same array
/// would meet as overdefined).
fn add_or_find_array_literal(literals: &mut Vec<Value>, arr: ZArray) -> u32 {
    let val = Value::Array(arr);
    if let Some(i) = literals
        .iter()
        .position(|l| l.ty_in(php_runtime::tymask::ARRAY) && same_constant(l, &val))
    {
        return u32::try_from(i).unwrap_or(u32::MAX);
    }
    add_or_find_literal(literals, val)
}

/// The array `container` becomes after `container[seg] = val`, when that
/// write is a known constant that cannot warn (see [`const_assign_dim`]).
fn assign_dim_result(
    container: &Value,
    seg: &Seg,
    val: &Operand,
    cur_state: &[CvLattice],
    literals: &[Value],
) -> Option<ZArray> {
    let Some(arr) = container.as_array() else {
        return None;
    };
    let v = literals.get(cv_or_lit(val, cur_state)? as usize)?.clone();
    let mut arr = arr.clone();
    let h = arr.make_mut();
    match seg {
        Seg::Append => {
            h.push(v).ok()?;
        }
        Seg::Dim(k) => match literals.get(cv_or_lit(k, cur_state)? as usize)?.kind() {
            Kind::Int(n) => {
                h.insert(*n, v);
            }
            Kind::Str(s) => {
                h.insert(ArrayKey::from_zstr(s), v);
            }
            _ => return None,
        },
        Seg::Prop(_) => return None,
    }
    Some(arr)
}

/// For `$cv[k] = v` / `$cv[] = v` of a CV holding a constant array: the CV
/// and its new constant, or `None` for the constant when the result is not
/// known (sccp.c `ct_eval_assign_dim`). Only integer and string keys fold:
/// a null, bool or float key may deprecate, and an append past
/// `PHP_INT_MAX` warns. Writing a scalar element of an array runs no user
/// code and raises nothing. `None` overall when `op` is no such write.
fn const_assign_dim(
    op: &Op,
    places: &[Place],
    cur_state: &[CvLattice],
    literals: &mut Vec<Value>,
) -> Option<(u32, Option<u32>)> {
    let Op::Assign { place, val, .. } = op else {
        return None;
    };
    let p = places.get(*place as usize)?;
    let PlaceBase::Cv(cv) = p.base else {
        return None;
    };
    let [seg] = p.segs.as_slice() else {
        return None;
    };
    let CvLattice::Const(cur) = *cur_state.get(cv as usize)? else {
        return Some((cv, None));
    };
    let new = assign_dim_result(literals.get(cur as usize)?, seg, val, cur_state, literals);
    Some((cv, new.map(|a| add_or_find_array_literal(literals, a))))
}

/// The CV and dimension of `$cv[k] = v` (one dimension, CV base).
fn single_dim_store<'a>(op: &Op, places: &'a [Place]) -> Option<(u32, &'a Operand)> {
    let Op::Assign { place, .. } = op else {
        return None;
    };
    let p = places.get(*place as usize)?;
    let PlaceBase::Cv(cv) = p.base else {
        return None;
    };
    let [Seg::Dim(k)] = p.segs.as_slice() else {
        return None;
    };
    Some((cv, k))
}

/// Makes overdefined every undefined CV that `op` names, other than the
/// container of a one-dimension store, which [`partial_assign_dim`]
/// handles: only ops this analysis understands keep a CV undefined.
fn forget_undef_uses(op: &Op, places: &[Place], cur_state: &mut [CvLattice]) {
    // `COALESCE` reads its variable without a warning and leaves it as it
    // is.
    if matches!(
        op,
        Op::Coalesce {
            a: Operand::Cv(_),
            ..
        }
    ) {
        return;
    }
    let own = single_dim_store(op, places).map(|(cv, _)| cv);
    let mut named = Vec::new();
    super::compact::for_each_cv(op, |c| named.push(*c));
    for c in named {
        if Some(c) != own {
            if let Some(slot) = cur_state.get_mut(c as usize) {
                if *slot == CvLattice::Undef {
                    *slot = CvLattice::Bottom;
                }
            }
        }
    }
}

/// Whether a `COALESCE` of `a` always goes on to the next op, its result
/// not written: the operand is a variable no path has assigned (`state`
/// at the op), or null (sccp.c `sccp_mark_feasible_successors`: successor
/// 1 for a null operand).
fn coalesce_falls_through(a: Operand, state: &[CvLattice], literals: &[Value]) -> bool {
    let null = |l: u32| {
        matches!(
            literals.get(l as usize).map(Value::kind),
            Some(Kind::Undef | Kind::Null)
        )
    };
    match a {
        Operand::Cv(cv) => match state.get(cv as usize) {
            Some(CvLattice::Undef) => true,
            Some(CvLattice::Const(l)) => null(*l),
            _ => false,
        },
        Operand::Lit(l) => null(l),
        _ => false,
    }
}

/// Gives the result of each `COALESCE` at `at` a temporary of its own
/// when another op writes or reads the one it has. These ops read a
/// variable no path has assigned: they go on to the next op without
/// writing their result, and php-src keeps them, the variable being no
/// constant operand (opt/coalesce: `T1 = COALESCE CV0($test) 0001`). With
/// the result apart, the temporary has the one definition the other path
/// makes, which the propagation of temporaries then follows.
fn own_coalesce_results(op_array: &mut OpArray, at: &[usize]) -> bool {
    let mut changed = false;
    for &i in at {
        let Some(&Op::Coalesce { dst, .. }) = op_array.ops.get(i) else {
            continue;
        };
        let n = op_array.num_tmps as usize;
        let (mut uses, mut defs) = (vec![0u32; n], vec![0u32; n]);
        super::count_tmp_uses(op_array, &mut uses);
        super::dce::count_defs(op_array, &mut defs);
        let alone = uses.get(dst as usize) == Some(&0) && defs.get(dst as usize) == Some(&1);
        if alone {
            continue;
        }
        let fresh = op_array.num_tmps;
        op_array.num_tmps += 1;
        if let Some(Op::Coalesce { dst, .. }) = op_array.ops.get_mut(i) {
            *dst = fresh;
            changed = true;
        }
    }
    changed
}

/// `$cv[k] = v` with a known integer or string key on a CV that is
/// undefined (a new array), a partial array, or an array constant
/// receiving an unknown value: the CV's new state (sccp.c
/// `ct_eval_assign_dim` on partial arrays). A known value becomes a known
/// element; an unknown one makes the key unknown. Neither write can warn:
/// the container is undefined or an array. `None` when `op` is no such
/// write (an append, another key type, or a write
/// [`const_assign_dim`] folds whole).
fn partial_assign_dim(
    op: &Op,
    places: &[Place],
    cur_state: &[CvLattice],
    literals: &mut Vec<Value>,
) -> Option<(u32, CvLattice)> {
    let (cv, k) = single_dim_store(op, places)?;
    let Op::Assign { val, .. } = op else {
        return None;
    };
    let state = *cur_state.get(cv as usize)?;
    let val = cv_or_lit(val, cur_state)
        .and_then(|l| literals.get(l as usize))
        .cloned();
    let mut arr = match state {
        CvLattice::Undef => ZArray::new(),
        CvLattice::Partial(l) => match literals.get(l as usize)?.kind() {
            Kind::Array(a) => a.clone(),
            _ => return None,
        },
        CvLattice::Const(l) if val.is_none() => match literals.get(l as usize)?.kind() {
            Kind::Array(a) => a.clone(),
            _ => return None,
        },
        _ => return None,
    };
    let key = match literals.get(cv_or_lit(k, cur_state)? as usize)?.kind() {
        Kind::Int(n) => ArrayKey::Int(*n),
        Kind::Str(s) => ArrayKey::from_zstr(s),
        _ => return None,
    };
    let h = arr.make_mut();
    let known = val.is_some();
    match val {
        Some(v) => {
            h.insert(key, v);
        }
        None => {
            h.remove(&key);
        }
    }
    let lit = add_or_find_array_literal(literals, arr);
    Some((
        cv,
        if known && state == CvLattice::Undef {
            CvLattice::Const(lit)
        } else {
            CvLattice::Partial(lit)
        },
    ))
}

/// sccp.c `ct_eval_array_key_exists` (through `fetch_array_elem`): whether
/// `key` is a key of the known `array`, or `None` when that is left to run
/// time: a null key, a float that is not an integer, another type.
fn fold_key_exists(key: &Value, array: &Value) -> Option<bool> {
    let Some(arr) = array.as_array() else {
        return None;
    };
    Some(match key.kind() {
        Kind::Bool(b) => arr.get_int(i64::from(*b)).is_some(),
        Kind::Int(i) => arr.get_int(*i).is_some(),
        // `zend_dval_to_lval_silent` + `zend_is_long_compatible`.
        Kind::Float(f) => {
            if f.fract() != 0.0
                || !(-9.223_372_036_854_776e18..9.223_372_036_854_776e18).contains(f)
            {
                return None;
            }
            #[allow(clippy::cast_possible_truncation)] // integral and in range
            let l = *f as i64;
            arr.get_int(l).is_some()
        }
        Kind::Str(s) => arr.get_sym(s.as_bytes()).is_some(),
        _ => return None,
    })
}

/// `in_array($needle, $haystack[, $strict])` at `i` (its `InitFCall`)
/// whose haystack is a known array and whose `strict` argument, if there
/// is one, a known value: the call becomes `ZEND_IN_ARRAY` over the set of
/// the array's values, where its `DoCall` stood (`zend_dfa_optimize_calls`
/// of php-src's DFA pass). As there, the set is the values as keys:
/// strings and ints for a strict search; for a loose one strings only,
/// none of them an integer in digits (`ZEND_HANDLE_NUMERIC`: its loose
/// comparison with a number is no byte comparison). The call is
/// straight-line (only `Nop`s between its steps), each argument a value or
/// a plain variable (which `in_array()` takes by value); the function is
/// the global one, resolved at compile time and not disabled. `false`,
/// nothing changed, for anything else.
fn in_array_call(op_array: &mut OpArray, i: usize, state: &[CvLattice]) -> bool {
    let Some(Op::InitFCall {
        name,
        fallback: None,
        ..
    }) = op_array.ops.get(i)
    else {
        return false;
    };
    let named = matches!(
        op_array.literals.get(*name as usize).map(Value::kind),
        Some(Kind::Str(f)) if f.as_bytes().eq_ignore_ascii_case(b"in_array")
    );
    if !named || super::is_disabled_function(b"in_array") {
        return false;
    }
    let mut args = Vec::new();
    let mut call = None;
    for (j, op) in op_array.ops.iter().enumerate().skip(i + 1) {
        match op {
            Op::Nop => {}
            Op::Send { src } if args.len() < 3 => {
                let arg = match src {
                    ArgSrc::Val(arg) => *arg,
                    // A variable: the function takes it by value.
                    ArgSrc::Place(place) => match plain_cv(&op_array.places, *place) {
                        Some(cv) => Operand::Cv(cv),
                        None => break,
                    },
                    _ => break,
                };
                args.push((j, arg));
            }
            Op::DoCall { dst } => {
                call = Some((j, *dst));
                break;
            }
            _ => break,
        }
    }
    let (Some((at, dst)), [(_, needle), (_, haystack), rest @ ..]) = (call, &args[..]) else {
        return false;
    };
    let literal = |o: &Operand| op_array.literals.get(cv_or_lit(o, state)? as usize);
    let strict = match rest {
        [] => false,
        [(_, flag)] => match literal(flag).and_then(const_truthiness) {
            Some(strict) => strict,
            None => return false,
        },
        _ => return false,
    };
    let Some(haystack) = literal(haystack).and_then(Value::as_array) else {
        return false;
    };
    let mut set = php_runtime::HashTable::with_capacity(haystack.len());
    for v in haystack.values() {
        let key = match v.kind() {
            Kind::Str(s) if strict => ArrayKey::Str(s.clone()),
            Kind::Str(s) => match ArrayKey::from_zstr(s).into_owned() {
                KeyOwned::Str(s) => ArrayKey::Str(s),
                KeyOwned::Int(_) => return false,
            },
            Kind::Int(n) if strict => ArrayKey::Int(*n),
            _ => return false,
        };
        // A value listed twice is one key (`zend_hash_add` fails quietly).
        let _ = set.add(key, Value::Bool(true));
    }
    let Ok(set_lit) = u32::try_from(op_array.literals.len()) else {
        return false;
    };
    let needle = *needle;
    let steps: Vec<usize> = args.iter().map(|(j, _)| *j).collect();
    op_array
        .literals
        .push(Value::Array(ZArray::from_table(set)));
    op_array.ops[i] = Op::Nop;
    for j in steps {
        op_array.ops[j] = Op::Nop;
    }
    op_array.ops[at] = Op::InArray {
        a: needle,
        set: set_lit,
        strict,
        dst,
    };
    true
}

/// Whether `op` reads, writes or adds to the temporary `t`.
fn names_tmp(op: &Op, places: &[Place], t: u32) -> bool {
    let is = |o: &Operand| matches!(o, Operand::Tmp(x) | Operand::TmpKeep(x) if *x == t);
    let mut op = op.clone();
    let mut named = super::def_tmp(&op) == Some(t)
        || super::array_build_tmp_mut(&mut op).is_some_and(|a| *a == t);
    for_each_operand_mut(&mut op, |o| named |= is(o));
    super::compact::for_each_op_place(&op, |p| {
        if let Some(place) = places.get(p as usize) {
            for_each_place_operand(place, |o| named |= is(o));
        }
    });
    named
}

/// The array literals a variable is assigned as they are built (`$v = [1,
/// 2, $x]`): by the op of each such assignment, the literal of the elements
/// the build certainly gives. sccp.c evaluates `INIT_ARRAY` and
/// `ADD_ARRAY_ELEMENT` on partial arrays the same way: an element whose
/// value is not known makes its key unknown, and the variable holds an
/// array either way. Only a build in one straight line (`leaders`: no jump
/// into it or out of it) that goes to the variable at once, each element by
/// value, appended or under an int or string literal key (another key type
/// may deprecate; an append past `PHP_INT_MAX` throws). A build of
/// constants alone is one literal before this runs
/// ([`fold_const_array_builds`]).
fn partial_array_builds(
    op_array: &mut OpArray,
    leaders: &[bool],
) -> std::collections::HashMap<usize, u32> {
    let mut built = std::collections::HashMap::new();
    for start in 0..op_array.ops.len() {
        let Op::InitArray { dst: tmp } = op_array.ops[start] else {
            continue;
        };
        let mut arr = ZArray::new();
        // The keys whose element is not known (a placeholder holds each
        // one's position meanwhile).
        let mut unknown: Vec<ArrayKey> = Vec::new();
        let mut taken = None;
        for at in start + 1..op_array.ops.len() {
            if leaders.get(at).copied().unwrap_or(true) {
                break;
            }
            match &op_array.ops[at] {
                Op::ArrayAdd {
                    arr: into,
                    key,
                    val,
                } if *into == tmp => {
                    let known = match val {
                        Operand::Lit(lit) => op_array.literals.get(*lit as usize).cloned(),
                        _ => None,
                    };
                    let is_known = known.is_some();
                    let value = known.unwrap_or(Value::Null);
                    let table = arr.make_mut();
                    let at_key = match key {
                        None => match (table.next_index(), table.push(value)) {
                            (index, Ok(())) => ArrayKey::Int(index),
                            (_, Err(_)) => break,
                        },
                        Some(Operand::Lit(lit)) => {
                            let fixed = match op_array.literals.get(*lit as usize).map(Value::kind)
                            {
                                Some(Kind::Int(n)) => ArrayKey::Int(*n),
                                Some(Kind::Str(s)) => ArrayKey::from_zstr(s),
                                _ => break,
                            };
                            table.insert(fixed.clone(), value);
                            fixed
                        }
                        Some(_) => break,
                    };
                    unknown.retain(|other| *other != at_key);
                    if !is_known {
                        unknown.push(at_key);
                    }
                }
                Op::AssignCv {
                    val: Operand::Tmp(from),
                    dst: None,
                    ..
                } if *from == tmp => {
                    taken = Some(at);
                    break;
                }
                other => {
                    if names_tmp(other, &op_array.places, tmp) {
                        break;
                    }
                }
            }
        }
        let Some(at) = taken else {
            continue;
        };
        let table = arr.make_mut();
        for key in &unknown {
            table.remove(key);
        }
        built.insert(at, add_or_find_array_literal(&mut op_array.literals, arr));
    }
    built
}

/// After [`update_cv_state_for_op`] of the op at `at`: the variable an
/// array build goes to there ([`partial_array_builds`]) holds its known
/// elements.
fn take_built(
    built: &std::collections::HashMap<usize, u32>,
    at: usize,
    op: &Op,
    cur_state: &mut [CvLattice],
) {
    if let (Some(&lit), Op::AssignCv { cv, .. }) = (built.get(&at), op) {
        if let Some(slot) = cur_state.get_mut(*cv as usize) {
            *slot = CvLattice::Partial(lit);
        }
    }
}

fn update_cv_state_for_op(
    op: &Op,
    places: &[crate::opcode::Place],
    num_cvs: usize,
    cur_state: &mut [CvLattice],
    literals: &mut Vec<Value>,
) {
    if cur_state.contains(&CvLattice::Undef) {
        forget_undef_uses(op, places, cur_state);
    }
    if let Some((cv, state)) = partial_assign_dim(op, places, cur_state, literals) {
        if let Some(slot) = cur_state.get_mut(cv as usize) {
            *slot = state;
            return;
        }
    }
    if let Some((cv, lit)) = plain_cv_update(op, places, cur_state, literals) {
        if let Some(slot) = cur_state.get_mut(cv as usize) {
            *slot = lit.map_or(CvLattice::Bottom, CvLattice::Const);
            return;
        }
    }
    if let Some((cv, lit)) = const_assign_dim(op, places, cur_state, literals) {
        if let Some(slot) = cur_state.get_mut(cv as usize) {
            *slot = lit.map_or(CvLattice::Bottom, CvLattice::Const);
            return;
        }
    }
    if let Some((cv, new)) = dim_cv_update(op, places, cur_state, literals) {
        if let Some(slot) = cur_state.get_mut(cv as usize) {
            *slot = new.map_or(CvLattice::Bottom, |(arr, _)| CvLattice::Const(arr));
            return;
        }
    }
    match op {
        Op::AssignCv { cv, val, .. } => {
            let cv_idx = *cv as usize;
            if cv_idx < num_cvs {
                match val {
                    Operand::Lit(l) => {
                        cur_state[cv_idx] = CvLattice::Const(*l);
                    }
                    Operand::Cv(other) => {
                        let o_idx = *other as usize;
                        if o_idx < num_cvs {
                            cur_state[cv_idx] = cur_state[o_idx];
                        } else {
                            cur_state[cv_idx] = CvLattice::Bottom;
                        }
                    }
                    _ => {
                        cur_state[cv_idx] = CvLattice::Bottom;
                    }
                }
            }
        }
        Op::Abs {
            to: Some(cv), src, ..
        } => {
            let cv_idx = *cv as usize;
            if cv_idx < num_cvs {
                let lit_src = match src {
                    Operand::Lit(l) => Some(*l),
                    Operand::Cv(c) => match cur_state.get(*c as usize) {
                        Some(CvLattice::Const(l)) => Some(*l),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(ls) = lit_src {
                    if let Some(val) = literals.get(ls as usize) {
                        if let Some(res) = fold_abs(val) {
                            let new_lit = add_or_find_literal(literals, res);
                            cur_state[cv_idx] = CvLattice::Const(new_lit);
                            return;
                        }
                    }
                }
                cur_state[cv_idx] = CvLattice::Bottom;
            }
        }
        Op::BinAssignCv {
            cv,
            op: bkind,
            a,
            b,
            ..
        } => {
            let cv_idx = *cv as usize;
            if cv_idx < num_cvs {
                let lit_a = match a {
                    Operand::Lit(l) => Some(*l),
                    Operand::Cv(c) => match cur_state.get(*c as usize) {
                        Some(CvLattice::Const(l)) => Some(*l),
                        _ => None,
                    },
                    _ => None,
                };
                let lit_b = match b {
                    Operand::Lit(l) => Some(*l),
                    Operand::Cv(c) => match cur_state.get(*c as usize) {
                        Some(CvLattice::Const(l)) => Some(*l),
                        _ => None,
                    },
                    _ => None,
                };
                if let (Some(la), Some(lb)) = (lit_a, lit_b) {
                    if let (Some(va), Some(vb)) = (
                        literals.get(la as usize).cloned(),
                        literals.get(lb as usize).cloned(),
                    ) {
                        if let Some(res) = fold_bin_op(*bkind, &va, &vb) {
                            let new_lit = add_or_find_literal(literals, res);
                            cur_state[cv_idx] = CvLattice::Const(new_lit);
                            return;
                        }
                    }
                }
                if *bkind == BinKind::Arith(BinaryOp::Concat) {
                    if let Some(la) = lit_a {
                        if matches!(literals.get(la as usize).map(Value::kind), Some(Kind::Str(s)) if s.is_empty())
                        {
                            if let Operand::Cv(cb) = b {
                                // `"" . $s` is `$s` only for a string.
                                if let Some(&CvLattice::Const(l)) = cur_state.get(*cb as usize) {
                                    if matches!(
                                        literals.get(l as usize).map(Value::kind),
                                        Some(Kind::Str(_))
                                    ) {
                                        cur_state[cv_idx] = CvLattice::Const(l);
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    if let Some(lb) = lit_b {
                        if matches!(literals.get(lb as usize).map(Value::kind), Some(Kind::Str(s)) if s.is_empty())
                        {
                            if let Operand::Cv(ca) = a {
                                // `"" . $s` is `$s` only for a string.
                                if let Some(&CvLattice::Const(l)) = cur_state.get(*ca as usize) {
                                    if matches!(
                                        literals.get(l as usize).map(Value::kind),
                                        Some(Kind::Str(_))
                                    ) {
                                        cur_state[cv_idx] = CvLattice::Const(l);
                                        return;
                                    }
                                }
                            }
                        }
                    }
                }
                cur_state[cv_idx] = CvLattice::Bottom;
            }
        }
        Op::ConcatCv { cv, val, .. } => {
            let cv_idx = *cv as usize;
            if cv_idx < num_cvs {
                if let CvLattice::Const(l1) = cur_state[cv_idx] {
                    let lit_val = match val {
                        Operand::Lit(l) => Some(*l),
                        Operand::Cv(c) => match cur_state.get(*c as usize) {
                            Some(CvLattice::Const(l)) => Some(*l),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(l2) = lit_val {
                        let s1 = match literals.get(l1 as usize).map(Value::kind) {
                            Some(Kind::Str(s)) => Some(s.as_bytes().to_vec()),
                            Some(Kind::Int(n)) => Some(n.to_string().into_bytes()),
                            _ => None,
                        };
                        let s2 = match literals.get(l2 as usize).map(Value::kind) {
                            Some(Kind::Str(s)) => Some(s.as_bytes().to_vec()),
                            Some(Kind::Int(n)) => Some(n.to_string().into_bytes()),
                            _ => None,
                        };
                        if let (Some(mut b1), Some(b2)) = (s1, s2) {
                            b1.extend_from_slice(&b2);
                            let new_lit = add_or_find_literal(literals, Value::Str(ZStr::from(b1)));
                            cur_state[cv_idx] = CvLattice::Const(new_lit);
                            return;
                        }
                    }
                }
                cur_state[cv_idx] = CvLattice::Bottom;
            }
        }
        Op::IncDecCv { cv, kind, .. } => {
            let cv_idx = *cv as usize;
            if cv_idx < num_cvs {
                if let CvLattice::Const(l) = cur_state[cv_idx] {
                    if let Some(Kind::Int(i)) = literals.get(l as usize).map(Value::kind) {
                        let new_val = match kind {
                            IncDecKind::PreInc | IncDecKind::PostInc => {
                                i.checked_add(1).map(Value::Int)
                            }
                            IncDecKind::PreDec | IncDecKind::PostDec => {
                                i.checked_sub(1).map(Value::Int)
                            }
                        };
                        if let Some(nv) = new_val {
                            let new_lit = add_or_find_literal(literals, nv);
                            cur_state[cv_idx] = CvLattice::Const(new_lit);
                            return;
                        }
                    }
                }
                cur_state[cv_idx] = CvLattice::Bottom;
            }
        }
        Op::AssignOpCv {
            cv, op: bop, val, ..
        } => {
            let cv_idx = *cv as usize;
            if cv_idx < num_cvs {
                if let CvLattice::Const(l1) = cur_state[cv_idx] {
                    let lit_val = match val {
                        Operand::Lit(l) => Some(*l),
                        Operand::Cv(c) => match cur_state.get(*c as usize) {
                            Some(CvLattice::Const(l)) => Some(*l),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(l2) = lit_val {
                        if let (Some(va), Some(vb)) = (
                            literals.get(l1 as usize).cloned(),
                            literals.get(l2 as usize).cloned(),
                        ) {
                            if let Some(res) = fold_bin_op(BinKind::Arith(*bop), &va, &vb) {
                                let new_lit = add_or_find_literal(literals, res);
                                cur_state[cv_idx] = CvLattice::Const(new_lit);
                                return;
                            }
                        }
                    }
                }
                cur_state[cv_idx] = CvLattice::Bottom;
            }
        }
        Op::IncDec { place, .. }
        | Op::Assign { place, .. }
        | Op::AssignOp { place, .. }
        | Op::AssignRef { place, .. }
        | Op::MakeRef { place, .. }
        | Op::Unset { place, .. } => {
            if let Some(p) = places.get(*place as usize) {
                match p.base {
                    PlaceBase::Cv(cv) => {
                        let cv_idx = cv as usize;
                        if cv_idx < num_cvs {
                            cur_state[cv_idx] = CvLattice::Bottom;
                        }
                    }
                    PlaceBase::VarVar(_) => {
                        cur_state.fill(CvLattice::Bottom);
                    }
                    _ => {}
                }
            }
        }
        Op::IncDecCvCmpJmp { cv, .. }
        | Op::BinAssignCvCmpJmp { cv, .. }
        | Op::BinAssignCvJmp { cv, .. }
        | Op::AssignOpCvCmpJmp { cv, .. }
        | Op::AssignOpCvJmp { cv, .. }
        | Op::FetchConstTo { to: cv, .. }
        | Op::FetchClassConstTo { to: cv, .. }
        | Op::Global { cv, .. }
        | Op::BindStatic { cv, .. }
        | Op::InitStatic { cv, .. }
        | Op::Recv { cv, .. }
        | Op::RecvInit { cv, .. }
        | Op::RecvVariadic { cv, .. }
        | Op::AssignDimCv { cv, .. }
        | Op::AssignDimsCv { cv, .. }
        | Op::AssignOpDimsCv { cv, .. }
        | Op::AssignOpDimCv { cv, .. }
        | Op::IncDecDimCv { cv, .. } => {
            let cv_idx = *cv as usize;
            if cv_idx < num_cvs {
                cur_state[cv_idx] = CvLattice::Bottom;
            }
        }
        _ => {}
    }
}

fn simplify_constant_branches(ops: &mut [Op], literals: &[Value]) -> bool {
    let mut changed = false;
    for op in ops {
        match op {
            Op::JmpZ(Operand::Lit(l), target) => {
                if let Some(va) = literals.get(*l as usize) {
                    if let Some(truthy) = const_truthiness(va) {
                        if truthy {
                            *op = Op::Nop;
                        } else {
                            *op = Op::Jmp(*target);
                        }
                        changed = true;
                    }
                }
            }
            Op::JmpNz(Operand::Lit(l), target) => {
                if let Some(va) = literals.get(*l as usize) {
                    if let Some(truthy) = const_truthiness(va) {
                        if truthy {
                            *op = Op::Jmp(*target);
                        } else {
                            *op = Op::Nop;
                        }
                        changed = true;
                    }
                }
            }
            Op::CmpJmp {
                op: bkind,
                a: Operand::Lit(la),
                b: Operand::Lit(lb),
                target,
                jmp_if,
                ..
            } => {
                if let (Some(va), Some(vb)) = (
                    literals.get(*la as usize).cloned(),
                    literals.get(*lb as usize).cloned(),
                ) {
                    if let Some(Owned::Bool(res)) =
                        fold_bin_op(*bkind, &va, &vb).map(Value::into_owned)
                    {
                        if res == *jmp_if {
                            *op = Op::Jmp(*target);
                        } else {
                            *op = Op::Nop;
                        }
                        changed = true;
                    }
                }
            }
            _ => {}
        }
    }
    changed
}

/// Whether a CV of `op_array` may be a reference (php-src infers
/// `MAY_BE_REF` for it): a reference can change whenever user code runs,
/// which any op that warns can do through an error handler, and assigning
/// to a typed reference coerces the value. Such CVs are never constant.
fn cvs_may_be_refs(op_array: &OpArray, ctx: &OptContext<'_>) -> bool {
    if ctx.is_main || ctx.has_ref_binding() {
        return true;
    }
    let decls = op_array.decls.functions.borrow();
    let ref_op = op_array.ops.iter().any(|op| match op {
        Op::MakeRef { .. }
        | Op::AssignRef { .. }
        | Op::ListFetchRef { .. }
        | Op::ArrayAddRef { .. }
        | Op::YieldRef { .. }
        | Op::ReturnRef { .. }
        | Op::Include { .. }
        | Op::Global { .. }
        | Op::BindStatic { .. }
        | Op::InitStatic { .. }
        | Op::FeReset { place: Some(_), .. }
        | Op::SendNamed {
            src: ArgSrc::Place(_),
            ..
        } => true,
        // `function () use (&$v)` turns `$v` into a reference here.
        Op::MakeClosure { idx, .. } => decls
            .get(*idx as usize)
            .is_none_or(|f| f.uses.iter().any(|u| u.by_ref)),
        _ => false,
    });
    ref_op
        || place_sends_may_bind(op_array, ctx)
        || op_array.places.iter().any(|place| {
            matches!(
                place.base,
                PlaceBase::VarVar(_) | PlaceBase::Global(_) | PlaceBase::GlobalsArray
            )
        })
}

/// Whether a variable sent as a place (`f($v)`, `f($a[0])`) may be bound
/// by reference: its callee is not known when the code is compiled
/// ([`OptContext::known`]), or takes that argument by reference. Any other
/// such send only reads (php-src's `SEND_VAR`, where an unknown callee
/// makes it `SEND_VAR_EX` and a by-reference parameter `SEND_REF`).
fn place_sends_may_bind(op_array: &OpArray, ctx: &OptContext<'_>) -> bool {
    // The calls being prepared, innermost last: the callee when known,
    // and how many arguments it was sent.
    let mut calls: Vec<(Option<crate::compiler::FunctionInfo>, usize)> = Vec::new();
    for op in &op_array.ops {
        match op {
            Op::InitFCall { name, fallback, .. } => {
                let callee = match (
                    fallback,
                    op_array.literals.get(*name as usize).map(Value::kind),
                ) {
                    (None, Some(Kind::Str(lc))) => {
                        ctx.known.and_then(|known| known.find(lc.as_bytes()))
                    }
                    _ => None,
                };
                calls.push((callee, 0));
            }
            Op::InitDynCall { .. }
            | Op::InitUserCall { .. }
            | Op::InitMethodCall { .. }
            | Op::InitStaticCall { .. }
            | Op::InitParentHook { .. }
            | Op::New { .. } => calls.push((None, 0)),
            Op::Send { src } => {
                let Some((callee, sent)) = calls.last_mut() else {
                    return true;
                };
                if matches!(src, ArgSrc::Place(_))
                    && callee.as_ref().is_none_or(|info| info.sends_by_ref(*sent))
                {
                    return true;
                }
                *sent += 1;
            }
            Op::SendPlaceholder { .. } => {
                if let Some((_, sent)) = calls.last_mut() {
                    *sent += 1;
                }
            }
            Op::DoCall { .. } | Op::CallableConvert { .. } | Op::CallablePartial { .. } => {
                calls.pop();
            }
            _ => {}
        }
    }
    false
}

/// The CV an op names as a dynamic class (`$o instanceof $c`, `new $c`,
/// `$c::f()`, `$c::K`, `$c::class`). php-src puts only a string constant
/// there (`REQUIRES_STRING` in `zend_optimizer_update_op1_const` /
/// `update_op2_const`), so the CV of any other constant stays
/// (`opt/sccp_024`).
fn dyn_class_cv(op: &Op) -> Option<u32> {
    let class = match op {
        Op::InitStaticCall { class, .. }
        | Op::New { class, .. }
        | Op::FetchClassConst { class, .. }
        | Op::FetchClassName { class, .. }
        | Op::InstanceOf { class, .. } => class,
        _ => return None,
    };
    match class {
        ClassSpec::Dyn(Operand::Cv(c)) => Some(*c),
        _ => None,
    }
}

/// Whether literals `a` and `b` are the same constant (same type and
/// value; a float compares bitwise, so `0.0` and `-0.0` differ).
fn same_literal(literals: &[Value], a: u32, b: u32) -> bool {
    a == b
        || matches!(
            (literals.get(a as usize), literals.get(b as usize)),
            (Some(x), Some(y)) if super::literals_equal(x, y)
        )
}

/// A build-step operand's literal: a literal, or a temporary known to
/// hold one.
fn known_lit(operand: &Operand, lit_def: &[Option<u32>]) -> Option<u32> {
    match operand {
        Operand::Lit(l) => Some(*l),
        Operand::Tmp(t) => lit_def.get(*t as usize).copied().flatten(),
        _ => None,
    }
}

/// `INIT_ARRAY` followed by `ADD_ARRAY_ELEMENT`s whose keys and values are
/// all known constants becomes one array literal (sccp.c
/// `ct_eval_add_array_elem` / `ct_eval_add_array_unpack` for the
/// `ZEND_INIT_ARRAY` / `ZEND_ADD_ARRAY_ELEMENT` chain). The build must be
/// straight-line: only folded constant moves and `Nop`s may sit between its
/// steps, and no jump may land inside it. Keys fold only when they cannot
/// warn or deprecate: integers and strings (`"1"` becomes `1`, as
/// `ZEND_HANDLE_NUMERIC_STR`); a null, bool, float or array key, a
/// reference element, an unpack, or an append past `PHP_INT_MAX` leaves the
/// build alone.
fn fold_const_array_builds(
    op_array: &mut OpArray,
    def_count: &[u32],
    lit_def: &mut [Option<u32>],
) -> bool {
    let mut jump_targets: Option<Vec<bool>> = None;
    let mut changed = false;
    let mut i = 0;
    while i < op_array.ops.len() {
        let Op::InitArray { dst: t } = op_array.ops[i] else {
            i += 1;
            continue;
        };
        if def_count.get(t as usize).copied() != Some(1) {
            i += 1;
            continue;
        }
        // The steps of the build, and where it ends (the last step).
        let mut steps = Vec::new();
        let mut end = None;
        for (j, op) in op_array.ops.iter().enumerate().skip(i + 1) {
            match op {
                Op::ArrayAdd { arr, key, val } if *arr == t => {
                    let Some(v) = known_lit(val, lit_def) else {
                        break;
                    };
                    let k = match key {
                        None => None,
                        Some(k) => match known_lit(k, lit_def) {
                            Some(k) => Some(k),
                            None => break,
                        },
                    };
                    steps.push((j, k, v));
                }
                Op::Nop => {}
                Op::Move {
                    src: Operand::Lit(_),
                    dst,
                } if *dst != t => {}
                _ => {
                    end = Some(j);
                    break;
                }
            }
        }
        // A build that stops at a step whose operands are not constant is
        // not foldable (nor one running off the end of the op array).
        let Some(end) = end else {
            i += 1;
            continue;
        };
        // The build must be complete: nothing after it adds to the array.
        if op_array.ops[end..].iter().any(|op| {
            matches!(op, Op::ArrayAdd { arr, .. } | Op::ArrayAddRef { arr, .. }
                | Op::ArrayUnpack { arr, .. } | Op::ConstArrayUnpack { arr, .. } if *arr == t)
        }) {
            i += 1;
            continue;
        }
        let targets = jump_targets.get_or_insert_with(|| {
            let mut v = vec![false; op_array.ops.len() + 1];
            for op in &op_array.ops {
                super::for_each_label(op, |l| {
                    if let Some(slot) = v.get_mut(*l as usize) {
                        *slot = true;
                    }
                });
            }
            v
        });
        if targets[i + 1..end].iter().any(|&b| b) {
            i += 1;
            continue;
        }
        let mut arr = ZArray::new();
        let mut ok = true;
        for &(_, k, v) in &steps {
            let (Some(val), key) = (
                op_array.literals.get(v as usize).cloned(),
                k.and_then(|k| op_array.literals.get(k as usize)),
            ) else {
                ok = false;
                break;
            };
            let h = arr.make_mut();
            match (k, key.map(Value::kind)) {
                (None, _) => {
                    if h.push(val).is_err() {
                        ok = false;
                        break;
                    }
                }
                (Some(_), Some(Kind::Int(n))) => {
                    h.insert(*n, val);
                }
                (Some(_), Some(Kind::Str(s))) => {
                    h.insert(ArrayKey::from_zstr(s), val);
                }
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            i += 1;
            continue;
        }
        let lit = add_or_find_literal(&mut op_array.literals, Value::Array(arr));
        op_array.ops[i] = Op::Move {
            src: Operand::Lit(lit),
            dst: t,
        };
        for &(j, _, _) in &steps {
            op_array.ops[j] = Op::Nop;
        }
        if let Some(slot) = lit_def.get_mut(t as usize) {
            *slot = Some(lit);
        }
        changed = true;
        i = end;
    }
    changed
}

/// Runs SCCP / DFA constant propagation on `op_array`. Returns `true` if any substitution was made.
pub(crate) fn run_sccp(op_array: &mut OpArray, ctx: &OptContext<'_>) -> bool {
    let num_tmps = op_array.num_tmps as usize;
    if num_tmps == 0 && op_array.cv_names.is_empty() {
        return false;
    }

    let mut changed = fold_equal_literal_arms(op_array);
    let refs_possible = cvs_may_be_refs(op_array, ctx);

    // 1. Temporary constant discovery & SSA propagation
    if num_tmps > 0 {
        let mut def_count = vec![0u32; num_tmps + 1];
        let mut lit_def = vec![None; num_tmps + 1];
        let mut tmp_alias = vec![None; num_tmps + 1];
        // Whether every definition of a temporary is a `QM_ASSIGN` of the
        // same literal: the join of equal constants is that constant
        // (sccp.c `join_lattice_values`), so `$c ? 1 : 1` is `1` on both
        // paths (opcache/tests/ct_eval_frameless_002).
        let mut same_lit = vec![true; num_tmps + 1];
        let mut first_lit: Vec<Option<u32>> = vec![None; num_tmps + 1];

        for op in &op_array.ops {
            // Writes `def_tmp` does not report: a foreach value or key,
            // and an element added to an array being built.
            if let Op::FeFetch { val, key, .. } = op {
                for t in std::iter::once(*val).chain(*key) {
                    if let Some(slot) = same_lit.get_mut(t as usize) {
                        *slot = false;
                    }
                }
            }
            if let Op::ArrayAdd { arr, .. }
            | Op::ArrayAddRef { arr, .. }
            | Op::ArrayUnpack { arr, .. }
            | Op::ConstArrayUnpack { arr, .. } = op
            {
                if let Some(slot) = same_lit.get_mut(*arr as usize) {
                    *slot = false;
                }
            }
            if let Some(t) = super::def_tmp(op) {
                let t_idx = t as usize;
                if t_idx <= num_tmps {
                    def_count[t_idx] += 1;
                    if let Op::Move {
                        src: Operand::Lit(l),
                        ..
                    } = op
                    {
                        match first_lit[t_idx] {
                            None => first_lit[t_idx] = Some(*l),
                            Some(p) if same_literal(&op_array.literals, p, *l) => {}
                            Some(_) => same_lit[t_idx] = false,
                        }
                    } else {
                        same_lit[t_idx] = false;
                    }
                    match op {
                        Op::Move { src, dst: _ } => match src {
                            Operand::Lit(l) => {
                                lit_def[t_idx] = Some(*l);
                            }
                            Operand::Tmp(s) => {
                                tmp_alias[t_idx] = Some(*s);
                            }
                            _ => {}
                        },
                        // The result of assigning to a reference is BOT:
                        // a typed reference coerces the value (sccp.c).
                        Op::AssignCv {
                            val, dst: Some(_), ..
                        } if !refs_possible => match val {
                            Operand::Lit(l) => {
                                lit_def[t_idx] = Some(*l);
                            }
                            Operand::Tmp(s) => {
                                tmp_alias[t_idx] = Some(*s);
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                }
            }
        }

        for t in 0..=num_tmps {
            if def_count[t] != 1 {
                lit_def[t] = if def_count[t] > 1 && same_lit[t] {
                    first_lit[t]
                } else {
                    None
                };
                tmp_alias[t] = None;
            }
        }

        // Resolve alias chains (e.g. t2 = t1 where t1 is Lit(l))
        for t in 0..=num_tmps {
            if lit_def[t].is_none() && tmp_alias[t].is_some() {
                let mut cur = tmp_alias[t];
                let mut hops = 0;
                while let Some(alias) = cur {
                    if hops >= 16 {
                        break;
                    }
                    hops += 1;
                    let a_idx = alias as usize;
                    if a_idx <= num_tmps {
                        if let Some(lit) = lit_def[a_idx] {
                            lit_def[t] = Some(lit);
                            break;
                        }
                        cur = tmp_alias[a_idx];
                    } else {
                        break;
                    }
                }
            }
        }

        // Fold pure expressions on known temporary constants
        for op in &mut op_array.ops {
            match op {
                // `array_key_exists()` of a known key in a known array.
                Op::KeyExists {
                    key,
                    array,
                    dst: Some(dst),
                } => {
                    let (Some(lk), Some(la)) =
                        (known_lit(key, &lit_def), known_lit(array, &lit_def))
                    else {
                        continue;
                    };
                    let folded = match (
                        op_array.literals.get(lk as usize),
                        op_array.literals.get(la as usize),
                    ) {
                        (Some(k), Some(a)) => fold_key_exists(k, a),
                        _ => None,
                    };
                    if let Some(res) = folded {
                        let lit = add_or_find_literal(&mut op_array.literals, Value::Bool(res));
                        if def_count.get(*dst as usize).copied() == Some(1) {
                            lit_def[*dst as usize] = Some(lit);
                        }
                        *op = Op::Move {
                            src: Operand::Lit(lit),
                            dst: *dst,
                        };
                        changed = true;
                    }
                }
                Op::Bin {
                    op: bkind,
                    a,
                    b,
                    dst,
                } => {
                    let lit_a = match a {
                        Operand::Lit(l) => Some(*l),
                        Operand::Tmp(s) => lit_def.get(*s as usize).copied().flatten(),
                        _ => None,
                    };
                    let lit_b = match b {
                        Operand::Lit(l) => Some(*l),
                        Operand::Tmp(s) => lit_def.get(*s as usize).copied().flatten(),
                        _ => None,
                    };
                    if let (Some(la), Some(lb)) = (lit_a, lit_b) {
                        if let (Some(va), Some(vb)) = (
                            op_array.literals.get(la as usize).cloned(),
                            op_array.literals.get(lb as usize).cloned(),
                        ) {
                            if let Some(val) = fold_bin_op(*bkind, &va, &vb) {
                                let lit = add_or_find_literal(&mut op_array.literals, val);
                                if def_count.get(*dst as usize).copied() == Some(1) {
                                    lit_def[*dst as usize] = Some(lit);
                                }
                                *op = Op::Move {
                                    src: Operand::Lit(lit),
                                    dst: *dst,
                                };
                                changed = true;
                            }
                        }
                    } else if *bkind == BinKind::Arith(BinaryOp::Concat) {
                        if let Some(la) = lit_a {
                            if matches!(op_array.literals.get(la as usize).map(Value::kind), Some(Kind::Str(s)) if s.is_empty())
                            {
                                *op = Op::Cast {
                                    kind: CastKind::String,
                                    a: *b,
                                    dst: *dst,
                                };
                                changed = true;
                            }
                        } else if let Some(lb) = lit_b {
                            if matches!(op_array.literals.get(lb as usize).map(Value::kind), Some(Kind::Str(s)) if s.is_empty())
                            {
                                *op = Op::Cast {
                                    kind: CastKind::String,
                                    a: *a,
                                    dst: *dst,
                                };
                                changed = true;
                            }
                        }
                    } else if *bkind == BinKind::Identical {
                        if let Some(lb) = lit_b {
                            if matches!(
                                op_array.literals.get(lb as usize).map(Value::kind),
                                Some(Kind::Undef | Kind::Null)
                            ) {
                                *op = Op::TypeCheck {
                                    a: *a,
                                    mask: type_mask::NULL,
                                    dst: Some(*dst),
                                };
                                changed = true;
                            }
                        } else if let Some(la) = lit_a {
                            if matches!(
                                op_array.literals.get(la as usize).map(Value::kind),
                                Some(Kind::Undef | Kind::Null)
                            ) {
                                *op = Op::TypeCheck {
                                    a: *b,
                                    mask: type_mask::NULL,
                                    dst: Some(*dst),
                                };
                                changed = true;
                            }
                        }
                    }
                }
                Op::BinAssignCv {
                    op: bkind,
                    a,
                    b,
                    dst,
                    cv,
                } => {
                    let lit_a = match a {
                        Operand::Lit(l) => Some(*l),
                        Operand::Tmp(s) => lit_def.get(*s as usize).copied().flatten(),
                        _ => None,
                    };
                    let lit_b = match b {
                        Operand::Lit(l) => Some(*l),
                        Operand::Tmp(s) => lit_def.get(*s as usize).copied().flatten(),
                        _ => None,
                    };
                    if let (Some(la), Some(lb)) = (lit_a, lit_b) {
                        if let (Some(va), Some(vb)) = (
                            op_array.literals.get(la as usize).cloned(),
                            op_array.literals.get(lb as usize).cloned(),
                        ) {
                            if let Some(val) = fold_bin_op(*bkind, &va, &vb) {
                                let lit = add_or_find_literal(&mut op_array.literals, val);
                                if def_count.get(*dst as usize).copied() == Some(1) {
                                    lit_def[*dst as usize] = Some(lit);
                                }
                                *op = Op::AssignCv {
                                    cv: *cv,
                                    val: Operand::Lit(lit),
                                    dst: Some(*dst),
                                };
                                changed = true;
                            }
                        }
                    }
                }
                Op::Unary { op: ukind, a, dst } => {
                    let lit_a = match a {
                        Operand::Lit(l) => Some(*l),
                        Operand::Tmp(s) => lit_def.get(*s as usize).copied().flatten(),
                        _ => None,
                    };
                    if let Some(la) = lit_a {
                        if let Some(va) = op_array.literals.get(la as usize).cloned() {
                            if let Some(val) = fold_unary_op(*ukind, &va) {
                                let lit = add_or_find_literal(&mut op_array.literals, val);
                                if def_count.get(*dst as usize).copied() == Some(1) {
                                    lit_def[*dst as usize] = Some(lit);
                                }
                                *op = Op::Move {
                                    src: Operand::Lit(lit),
                                    dst: *dst,
                                };
                                changed = true;
                            }
                        }
                    }
                }
                Op::Cast { kind, a, dst } => {
                    let lit_a = match a {
                        Operand::Lit(l) => Some(*l),
                        Operand::Tmp(s) => lit_def.get(*s as usize).copied().flatten(),
                        _ => None,
                    };
                    if let Some(la) = lit_a {
                        if let Some(va) = op_array.literals.get(la as usize).cloned() {
                            if let Some(val) = fold_cast(*kind, &va) {
                                let lit = add_or_find_literal(&mut op_array.literals, val);
                                if def_count.get(*dst as usize).copied() == Some(1) {
                                    lit_def[*dst as usize] = Some(lit);
                                }
                                *op = Op::Move {
                                    src: Operand::Lit(lit),
                                    dst: *dst,
                                };
                                changed = true;
                            }
                        }
                    }
                }
                Op::Strlen { a, dst } => {
                    let lit_a = match a {
                        Operand::Lit(l) => Some(*l),
                        Operand::Tmp(s) => lit_def.get(*s as usize).copied().flatten(),
                        _ => None,
                    };
                    if let Some(la) = lit_a {
                        if let Some(va) = op_array.literals.get(la as usize) {
                            if let Some(len) = fold_strlen(va) {
                                let lit =
                                    add_or_find_literal(&mut op_array.literals, Value::Int(len));
                                if let Some(d) = dst {
                                    if def_count.get(*d as usize).copied() == Some(1) {
                                        lit_def[*d as usize] = Some(lit);
                                    }
                                    *op = Op::Move {
                                        src: Operand::Lit(lit),
                                        dst: *d,
                                    };
                                } else {
                                    *op = Op::Nop;
                                }
                                changed = true;
                            }
                        }
                    }
                }
                Op::TypeCheck { a, mask, dst } => {
                    let lit_a = match a {
                        Operand::Lit(l) => Some(*l),
                        Operand::Tmp(s) => lit_def.get(*s as usize).copied().flatten(),
                        _ => None,
                    };
                    if let Some(la) = lit_a {
                        if let Some(va) = op_array.literals.get(la as usize) {
                            let res = type_mask::matches(*mask, va);
                            let lit = add_or_find_literal(&mut op_array.literals, Value::Bool(res));
                            if let Some(d) = dst {
                                if def_count.get(*d as usize).copied() == Some(1) {
                                    lit_def[*d as usize] = Some(lit);
                                }
                                *op = Op::Move {
                                    src: Operand::Lit(lit),
                                    dst: *d,
                                };
                            } else {
                                *op = Op::Nop;
                            }
                            changed = true;
                        }
                    }
                }
                // `yield from []` delegates to nothing and gives null
                // (sccp.c `ZEND_YIELD_FROM` of an empty array; opt/sccp_032).
                Op::YieldFrom {
                    src: Operand::Lit(l),
                    dst,
                } if matches!(op_array.literals.get(*l as usize).map(Value::kind), Some(Kind::Array(a)) if a.is_empty()) =>
                {
                    *op = match *dst {
                        Some(d) => {
                            let lit = add_or_find_literal(&mut op_array.literals, Value::Null);
                            if def_count.get(d as usize).copied() == Some(1) {
                                lit_def[d as usize] = Some(lit);
                            }
                            Op::Move {
                                src: Operand::Lit(lit),
                                dst: d,
                            }
                        }
                        None => Op::Nop,
                    };
                    changed = true;
                }
                // `"abc"[-1]`, `[1, 2][0]`: a read of a literal container
                // that cannot warn.
                Op::Fetch { place, mode, dst }
                    if def_count.get(*dst as usize).copied() == Some(1) =>
                {
                    let folded = op_array.places.get(*place as usize).and_then(|p| {
                        let PlaceBase::Value(Operand::Lit(c)) = &p.base else {
                            return None;
                        };
                        let d = single_dim_lit(p)?;
                        fold_fetch_dim(
                            op_array.literals.get(*c as usize)?,
                            op_array.literals.get(d as usize)?,
                            *mode,
                        )
                    });
                    if let Some(val) = folded {
                        let lit = add_or_find_literal(&mut op_array.literals, val);
                        lit_def[*dst as usize] = Some(lit);
                        *op = Op::Move {
                            src: Operand::Lit(lit),
                            dst: *dst,
                        };
                        changed = true;
                    }
                }
                // `isset("abc"[1])`, `empty("abc"[3])`.
                Op::Isset { place, dst } | Op::Empty { place, dst }
                    if def_count.get(*dst as usize).copied() == Some(1) =>
                {
                    let (place, dst) = (*place, *dst);
                    let empty = matches!(op, Op::Empty { .. });
                    let folded = op_array.places.get(place as usize).and_then(|p| {
                        let (c, d, _) = isset_operands(p, &[])?;
                        fold_isset_dim(
                            op_array.literals.get(c as usize)?,
                            op_array.literals.get(d as usize)?,
                            empty,
                        )
                    });
                    if let Some(res) = folded {
                        let lit = add_or_find_literal(&mut op_array.literals, Value::Bool(res));
                        lit_def[dst as usize] = Some(lit);
                        *op = Op::Move {
                            src: Operand::Lit(lit),
                            dst,
                        };
                        changed = true;
                    }
                }
                Op::Abs { src, dst, to } => {
                    let lit_src = match src {
                        Operand::Lit(l) => Some(*l),
                        Operand::Tmp(s) => lit_def.get(*s as usize).copied().flatten(),
                        _ => None,
                    };
                    if let Some(ls) = lit_src {
                        if let Some(va) = op_array.literals.get(ls as usize) {
                            if let Some(val) = fold_abs(va) {
                                let lit = add_or_find_literal(&mut op_array.literals, val);
                                if let Some(d) = dst {
                                    if def_count.get(*d as usize).copied() == Some(1) {
                                        lit_def[*d as usize] = Some(lit);
                                    }
                                }
                                match (*to, *dst) {
                                    (Some(cv), d) => {
                                        *op = Op::AssignCv {
                                            cv,
                                            val: Operand::Lit(lit),
                                            dst: d,
                                        };
                                    }
                                    (None, Some(d)) => {
                                        *op = Op::Move {
                                            src: Operand::Lit(lit),
                                            dst: d,
                                        };
                                    }
                                    (None, None) => {
                                        *op = Op::Nop;
                                    }
                                }
                                changed = true;
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        changed |= fold_const_func_calls(op_array, ctx.sapi_name, &def_count, &mut lit_def);
        changed |= fold_const_array_builds(op_array, &def_count, &mut lit_def);

        // Substitute known temporary constants: every use, including the
        // ones that keep the temporary alive (`JMP_NULL`, `FETCH_LIST_R`,
        // switch subjects), since the defining `QM_ASSIGN` goes below
        // (zend_optimizer_replace_by_const; opt/block_pass_003, 004).
        if lit_def.iter().any(std::option::Option::is_some) {
            for op in &mut op_array.ops {
                for_each_operand_mut(op, |operand| {
                    // A kept read (`TmpKeep`, e.g. each arm of a `match`)
                    // too: the defining `Move` is removed below.
                    if let Operand::Tmp(t) | Operand::TmpKeep(t) = operand {
                        if let Some(Some(l)) = lit_def.get(*t as usize) {
                            *operand = Operand::Lit(*l);
                            changed = true;
                        }
                    }
                });
            }

            for place in &mut op_array.places {
                for_each_place_operand_mut(place, |operand| {
                    // A kept read (`TmpKeep`, e.g. each arm of a `match`)
                    // too: the defining `Move` is removed below.
                    if let Operand::Tmp(t) | Operand::TmpKeep(t) = operand {
                        if let Some(Some(l)) = lit_def.get(*t as usize) {
                            *operand = Operand::Lit(*l);
                            changed = true;
                        }
                    }
                });
            }

            for op in &mut op_array.ops {
                if let Op::Move {
                    src: Operand::Lit(_),
                    dst,
                } = op
                {
                    if let Some(Some(_)) = lit_def.get(*dst as usize) {
                        *op = Op::Nop;
                        changed = true;
                    }
                }
            }
        }
    }

    // Branch simplification for constant conditions
    changed |= simplify_constant_branches(&mut op_array.ops, &op_array.literals);

    // 2. Inter-block Forward DFA for CVs. Like php-src, which builds no SSA
    // for a function with try/catch/finally (`zend_dfa_analyze_op_array`),
    // skip it there: an exception leaves a block at any op, so the catch
    // sees a CV's value from the middle of the try block, and a `finally`
    // returns to the op after its `FastCall` with the values it assigned.
    let has_hazard = refs_possible || !op_array.try_table.is_empty();

    let num_cvs = op_array.cv_names.len();
    let len = op_array.ops.len();

    if !has_hazard && num_cvs > 0 && len > 0 {
        let leaders = super::block_pass::find_leaders(op_array);
        let built = partial_array_builds(op_array, &leaders);
        // Whether a call may change a variable: none is a reference here
        // (`has_hazard`), so only by name (`compact()`, `extract()`, a
        // variable variable, an include).
        let calls_reach_cvs = super::compact::has_dynamic_var_access(op_array);
        let mut block_starts = Vec::new();
        for i in 0..len {
            if leaders[i] {
                block_starts.push(i);
            }
        }
        block_starts.push(len);
        let num_blocks = block_starts.len() - 1;

        let mut inst_to_block = vec![0usize; len + 1];
        for b in 0..num_blocks {
            for i in block_starts[b]..block_starts[b + 1] {
                inst_to_block[i] = b;
            }
        }
        inst_to_block[len] = num_blocks;

        // Every CV is overdefined at entry: a parameter holds an unknown
        // argument, and any other CV is undefined, a real value whose read
        // warns "Undefined variable". Starting it at Top would let a loop
        // merge the entry path with a later assignment and fold the
        // first-iteration read into that constant (jit/assign_047).
        let mut entry_state: Vec<CvLattice> = vec![CvLattice::Bottom; num_cvs];
        // A local of a function body is known undefined at entry: not a
        // parameter or closure binding, and no `$$`, `extract()`,
        // `include`, ... (references and try blocks skip this analysis).
        // An arrow function has no such local: each variable it names may
        // hold what the enclosing scope had under that name (`fn () => $key
        // ?? 0` is not `0`).
        if !ctx.is_main && !ctx.implicit_binds && !super::compact::has_dynamic_var_access(op_array)
        {
            let mut bound = vec![false; num_cvs];
            for slot in bound
                .iter_mut()
                .take(ctx.bound_cv_prefix(op_array) as usize)
            {
                *slot = true;
            }
            for op in &op_array.ops {
                if let Op::Recv { cv, .. }
                | Op::RecvInit { cv, .. }
                | Op::RecvDefault { cv, .. }
                | Op::RecvVariadic { cv, .. } = op
                {
                    if let Some(slot) = bound.get_mut(*cv as usize) {
                        *slot = true;
                    }
                }
            }
            for (state, bound) in entry_state.iter_mut().zip(bound) {
                if !bound {
                    *state = CvLattice::Undef;
                }
            }
        }

        let mut in_state = vec![vec![CvLattice::Top; num_cvs]; num_blocks];
        let mut out_state = vec![vec![CvLattice::Top; num_cvs]; num_blocks];
        let mut block_reachable = vec![false; num_blocks];

        in_state[0] = entry_state;
        block_reachable[0] = true;

        let mut worklist: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
        worklist.push_back(0);
        let mut in_worklist = vec![false; num_blocks];
        in_worklist[0] = true;

        while let Some(b) = worklist.pop_front() {
            in_worklist[b] = false;
            let b_start = block_starts[b];
            let b_end = block_starts[b + 1];
            let mut cur_state = in_state[b].clone();

            for i in b_start..b_end {
                let op = &op_array.ops[i];
                let is_call = matches!(
                    op,
                    Op::DoCall { .. }
                        | Op::InitFCall { .. }
                        | Op::InitDynCall { .. }
                        | Op::InitUserCall { .. }
                        | Op::InitMethodCall { .. }
                        | Op::InitStaticCall { .. }
                );
                if is_call {
                    if calls_reach_cvs {
                        cur_state.fill(CvLattice::Bottom);
                    }
                    continue;
                }

                update_cv_state_for_op(
                    op,
                    &op_array.places,
                    num_cvs,
                    &mut cur_state,
                    &mut op_array.literals,
                );
                take_built(&built, i, op, &mut cur_state);
            }

            out_state[b] = cur_state;

            // Determine executable successors of block b
            let last_idx = (b_start..b_end)
                .rev()
                .find(|&i| !matches!(op_array.ops[i], Op::Nop));
            let mut successors = Vec::new();

            if let Some(idx) = last_idx {
                match &op_array.ops[idx] {
                    Op::Jmp(t) => {
                        if (*t as usize) < len {
                            successors.push(inst_to_block[*t as usize]);
                        }
                    }
                    Op::Return { .. }
                    | Op::ReturnRef { .. }
                    | Op::ReturnByRefValue { .. }
                    | Op::Throw(_)
                    | Op::Rethrow
                    | Op::Exit(_)
                    | Op::FastRet { .. } => {
                        // No successors
                    }
                    Op::JmpZ(cond, t) => {
                        let cond_val = match cond {
                            Operand::Lit(l) => Some(CvLattice::Const(*l)),
                            Operand::Cv(cv) if (*cv as usize) < num_cvs => {
                                Some(out_state[b][*cv as usize])
                            }
                            _ => None,
                        };
                        let target_block = if (*t as usize) < len {
                            Some(inst_to_block[*t as usize])
                        } else {
                            None
                        };
                        let fallthrough = if b + 1 < num_blocks {
                            Some(b + 1)
                        } else {
                            None
                        };

                        if let Some(CvLattice::Const(l)) = cond_val {
                            if let Some(va) = op_array.literals.get(l as usize) {
                                let truthy = const_truthiness(va);
                                if truthy == Some(false) {
                                    if let Some(tb) = target_block {
                                        successors.push(tb);
                                    }
                                } else if truthy == Some(true) {
                                    if let Some(fb) = fallthrough {
                                        successors.push(fb);
                                    }
                                } else {
                                    if let Some(tb) = target_block {
                                        successors.push(tb);
                                    }
                                    if let Some(fb) = fallthrough {
                                        successors.push(fb);
                                    }
                                }
                            } else {
                                if let Some(tb) = target_block {
                                    successors.push(tb);
                                }
                                if let Some(fb) = fallthrough {
                                    successors.push(fb);
                                }
                            }
                        } else {
                            if let Some(tb) = target_block {
                                successors.push(tb);
                            }
                            if let Some(fb) = fallthrough {
                                successors.push(fb);
                            }
                        }
                    }
                    Op::JmpNz(cond, t) => {
                        let cond_val = match cond {
                            Operand::Lit(l) => Some(CvLattice::Const(*l)),
                            Operand::Cv(cv) if (*cv as usize) < num_cvs => {
                                Some(out_state[b][*cv as usize])
                            }
                            _ => None,
                        };
                        let target_block = if (*t as usize) < len {
                            Some(inst_to_block[*t as usize])
                        } else {
                            None
                        };
                        let fallthrough = if b + 1 < num_blocks {
                            Some(b + 1)
                        } else {
                            None
                        };

                        if let Some(CvLattice::Const(l)) = cond_val {
                            if let Some(va) = op_array.literals.get(l as usize) {
                                let truthy = const_truthiness(va);
                                if truthy == Some(true) {
                                    if let Some(tb) = target_block {
                                        successors.push(tb);
                                    }
                                } else if truthy == Some(false) {
                                    if let Some(fb) = fallthrough {
                                        successors.push(fb);
                                    }
                                } else {
                                    if let Some(tb) = target_block {
                                        successors.push(tb);
                                    }
                                    if let Some(fb) = fallthrough {
                                        successors.push(fb);
                                    }
                                }
                            } else {
                                if let Some(tb) = target_block {
                                    successors.push(tb);
                                }
                                if let Some(fb) = fallthrough {
                                    successors.push(fb);
                                }
                            }
                        } else {
                            if let Some(tb) = target_block {
                                successors.push(tb);
                            }
                            if let Some(fb) = fallthrough {
                                successors.push(fb);
                            }
                        }
                    }
                    Op::Coalesce { a, .. }
                        if coalesce_falls_through(*a, &out_state[b], &op_array.literals) =>
                    {
                        if b + 1 < num_blocks {
                            successors.push(b + 1);
                        }
                    }
                    Op::CmpJmp { target: t, .. }
                    | Op::JmpZEx { target: t, .. }
                    | Op::JmpNzEx { target: t, .. }
                    | Op::JmpSet { target: t, .. }
                    | Op::Coalesce { target: t, .. }
                    | Op::JmpNull { target: t, .. }
                    | Op::FastCall { target: t, .. }
                    | Op::Catch { next: t, .. }
                    | Op::FeReset { end: t, .. }
                    | Op::FeFetch { end: t, .. }
                    | Op::FeFreeOnReturn { loop_at: t, .. }
                    | Op::AssertCheck { skip: t, .. }
                    | Op::BindStatic { skip: t, .. }
                    | Op::RecvInit { skip: t, .. } => {
                        if (*t as usize) < len {
                            successors.push(inst_to_block[*t as usize]);
                        }
                        if b + 1 < num_blocks {
                            successors.push(b + 1);
                        }
                    }
                    Op::Match { table, .. } => {
                        // Every table target and the default; a `switch`
                        // table also falls through to its `case` tests.
                        for t in table.labels() {
                            if (t as usize) < len {
                                successors.push(inst_to_block[t as usize]);
                            }
                        }
                        if table.switch && b + 1 < num_blocks {
                            successors.push(b + 1);
                        }
                    }
                    Op::New { skip: t, .. } => {
                        if *t != 0 && (*t as usize) < len {
                            successors.push(inst_to_block[*t as usize]);
                        }
                        if b + 1 < num_blocks {
                            successors.push(b + 1);
                        }
                    }
                    _ => {
                        if b + 1 < num_blocks {
                            successors.push(b + 1);
                        }
                    }
                }
            } else if b + 1 < num_blocks {
                successors.push(b + 1);
            }

            // Check try_table entries overlapping block b
            for entry in &op_array.try_table {
                let try_start = entry.try_start as usize;
                let try_end = entry.try_end as usize;
                if b_start < try_end && b_end > try_start {
                    if let Some(cs) = entry.catch_start {
                        if (cs as usize) < len {
                            successors.push(inst_to_block[cs as usize]);
                        }
                    }
                    if let Some((_, f_start, _)) = entry.finally {
                        if (f_start as usize) < len {
                            successors.push(inst_to_block[f_start as usize]);
                        }
                    }
                }
            }

            for succ in successors {
                if succ >= num_blocks {
                    continue;
                }
                let is_first = !block_reachable[succ];
                block_reachable[succ] = true;

                let mut succ_changed = is_first;
                for cv in 0..num_cvs {
                    let out_val = out_state[b][cv];
                    let in_val = in_state[succ][cv];
                    let merged = if is_first {
                        out_val
                    } else {
                        meet_cv(in_val, out_val, &mut op_array.literals)
                    };
                    if merged != in_val {
                        in_state[succ][cv] = merged;
                        succ_changed = true;
                    }
                }

                if succ_changed && !in_worklist[succ] {
                    worklist.push_back(succ);
                    in_worklist[succ] = true;
                }
            }
        }

        // Apply constant CVs across all reachable blocks
        let mut unassigned_coalesces = Vec::new();
        // The stores of a literal into a variable no path has assigned
        // (it holds nothing a store could release).
        let mut first_stores = Vec::new();
        for b in 0..num_blocks {
            if !block_reachable[b] {
                continue;
            }
            let b_start = block_starts[b];
            let b_end = block_starts[b + 1];
            let mut cur_state = in_state[b].clone();

            for i in b_start..b_end {
                // `in_array()` of a known array: `ZEND_IN_ARRAY`.
                changed |= in_array_call(op_array, i, &cur_state);
                let op = &mut op_array.ops[i];
                if let Op::Coalesce {
                    a: Operand::Cv(cv), ..
                } = op
                {
                    if cur_state.get(*cv as usize) == Some(&CvLattice::Undef) {
                        unassigned_coalesces.push(i);
                    }
                }
                if let Op::AssignCv {
                    cv,
                    val: Operand::Lit(_),
                    dst: None,
                } = op
                {
                    if cur_state.get(*cv as usize) == Some(&CvLattice::Undef) {
                        first_stores.push((i, *cv));
                    }
                }
                let is_call = matches!(
                    op,
                    Op::DoCall { .. }
                        | Op::InitFCall { .. }
                        | Op::InitDynCall { .. }
                        | Op::InitUserCall { .. }
                        | Op::InitMethodCall { .. }
                        | Op::InitStaticCall { .. }
                );
                if is_call {
                    if calls_reach_cvs {
                        cur_state.fill(CvLattice::Bottom);
                    }
                    continue;
                }

                // Substitute Cv reads with known constants; a dynamic class
                // takes only a string one.
                let keep = dyn_class_cv(op).filter(|c| {
                    matches!(cur_state.get(*c as usize), Some(CvLattice::Const(l))
                        if !matches!(op_array.literals.get(*l as usize).map(Value::kind), Some(Kind::Str(_))))
                });
                for_each_operand_mut(op, |operand| {
                    if let Operand::Cv(cv) = operand {
                        if Some(*cv) == keep {
                            return;
                        }
                        if let Some(CvLattice::Const(l)) = cur_state.get(*cv as usize) {
                            *operand = Operand::Lit(*l);
                            changed = true;
                        }
                    }
                });

                // Substitute Cv reads in the dimensions of the op's place:
                // they are read when the op runs. Integer constants only:
                // a literal string offset is expected in canonical form.
                let read_place = match op {
                    Op::Fetch { place, .. }
                    | Op::Isset { place, .. }
                    | Op::Empty { place, .. }
                    | Op::Assign { place, .. }
                    | Op::AssignOp { place, .. }
                    | Op::IncDec { place, .. }
                    | Op::Unset { place } => Some(*place),
                    _ => None,
                };
                let place_mut = match read_place {
                    Some(pid) => op_array.places.get_mut(pid as usize),
                    None => None,
                };
                if let Some(p) = place_mut {
                    for seg in &mut p.segs {
                        let Seg::Dim(operand) = seg else {
                            continue;
                        };
                        let Operand::Cv(cv) = *operand else {
                            continue;
                        };
                        if let Some(CvLattice::Const(l)) = cur_state.get(cv as usize) {
                            if matches!(
                                op_array.literals.get(*l as usize).map(Value::kind),
                                Some(Kind::Int(_))
                            ) {
                                *operand = Operand::Lit(*l);
                                changed = true;
                            }
                        }
                    }
                }

                // `$cv op= c` / `++$cv` of a constant CV: a plain
                // assignment of the result (the CV is no reference here).
                if let Some((cv, Some(lit))) =
                    plain_cv_update(op, &op_array.places, &cur_state, &mut op_array.literals)
                {
                    let dst = match op {
                        Op::AssignOp { dst, .. }
                        | Op::IncDec {
                            kind: IncDecKind::PreInc | IncDecKind::PreDec,
                            dst,
                            ..
                        } => Some(*dst),
                        Op::IncDec { dst: None, .. } => Some(None),
                        _ => None,
                    };
                    if let Some(dst) = dst {
                        *op = Op::AssignCv {
                            cv,
                            val: Operand::Lit(lit),
                            dst,
                        };
                        changed = true;
                    }
                }

                // `$cv[k] op= c` / `++$cv[k]` on a known element of a
                // known array, its result unused: the plain store of the
                // new element.
                let unused = matches!(
                    op,
                    Op::AssignOp { dst: None, .. } | Op::IncDec { dst: None, .. }
                );
                if unused {
                    if let Some((_, Some((_, elem)))) =
                        dim_cv_update(op, &op_array.places, &cur_state, &mut op_array.literals)
                    {
                        if let Op::AssignOp { place, .. } | Op::IncDec { place, .. } = *op {
                            *op = Op::Assign {
                                place,
                                val: Operand::Lit(elem),
                                dst: None,
                            };
                            changed = true;
                        }
                    }
                }

                // Fold newly constant operations
                match op {
                    // `$cv[c]` of a CV holding a known array or string.
                    Op::Fetch { place, mode, dst } => {
                        let folded = op_array.places.get(*place as usize).and_then(|p| {
                            let PlaceBase::Cv(c) = p.base else {
                                return None;
                            };
                            // A known element of a partial array reads as
                            // well: `fold_fetch_dim` folds only an existing
                            // element.
                            let (CvLattice::Const(cl) | CvLattice::Partial(cl)) =
                                *cur_state.get(c as usize)?
                            else {
                                return None;
                            };
                            let d = single_dim_lit(p)?;
                            fold_fetch_dim(
                                op_array.literals.get(cl as usize)?,
                                op_array.literals.get(d as usize)?,
                                *mode,
                            )
                        });
                        if let Some(val) = folded {
                            let lit = add_or_find_literal(&mut op_array.literals, val);
                            *op = Op::Move {
                                src: Operand::Lit(lit),
                                dst: *dst,
                            };
                            changed = true;
                        }
                    }
                    // `isset($cv[c])` / `empty("abc"[$k])` of known values.
                    Op::Isset { place, dst } | Op::Empty { place, dst } => {
                        let (place, dst) = (*place, *dst);
                        let empty = matches!(op, Op::Empty { .. });
                        let folded = op_array.places.get(place as usize).and_then(|p| {
                            let (c, d, partial) = isset_operands(p, &cur_state)?;
                            let container = op_array.literals.get(c as usize)?;
                            let dim = op_array.literals.get(d as usize)?;
                            // sccp.c `ct_eval_isset_dim` of a partial array:
                            // a key it does not know may exist.
                            if partial {
                                let Some(arr) = container.as_array() else {
                                    return None;
                                };
                                let known = match dim.kind() {
                                    Kind::Int(i) => arr.get_int(*i),
                                    Kind::Str(s) => arr.get_sym(s.as_bytes()),
                                    _ => None,
                                };
                                known?;
                            }
                            fold_isset_dim(container, dim, empty)
                        });
                        if let Some(res) = folded {
                            let lit = add_or_find_literal(&mut op_array.literals, Value::Bool(res));
                            *op = Op::Move {
                                src: Operand::Lit(lit),
                                dst,
                            };
                            changed = true;
                        }
                    }
                    // `array_key_exists()` of a known key in a known array.
                    Op::KeyExists {
                        key: Operand::Lit(k),
                        array: Operand::Lit(a),
                        dst: Some(dst),
                    } => {
                        let dst = *dst;
                        let folded = match (
                            op_array.literals.get(*k as usize),
                            op_array.literals.get(*a as usize),
                        ) {
                            (Some(key), Some(array)) => fold_key_exists(key, array),
                            _ => None,
                        };
                        if let Some(res) = folded {
                            let lit = add_or_find_literal(&mut op_array.literals, Value::Bool(res));
                            *op = Op::Move {
                                src: Operand::Lit(lit),
                                dst,
                            };
                            changed = true;
                        }
                    }
                    // `ZEND_MATCH` of a known value: `JMP` to its arm.
                    Op::Match {
                        subject: Operand::Lit(l),
                        table,
                    } => {
                        if let Some(va) = op_array.literals.get(*l as usize) {
                            // (A `switch` table's literal of another type
                            // goes on to the `case` tests.)
                            *op = if table.switch {
                                match table.switch_target(va) {
                                    Some(t) => Op::Jmp(t),
                                    None => Op::Nop,
                                }
                            } else {
                                Op::Jmp(table.target(va))
                            };
                            changed = true;
                        }
                    }
                    Op::JmpZ(Operand::Lit(l), target) => {
                        if let Some(va) = op_array.literals.get(*l as usize) {
                            if let Some(truthy) = const_truthiness(va) {
                                *op = if truthy { Op::Nop } else { Op::Jmp(*target) };
                                changed = true;
                            }
                        }
                    }
                    Op::JmpNz(Operand::Lit(l), target) => {
                        if let Some(va) = op_array.literals.get(*l as usize) {
                            if let Some(truthy) = const_truthiness(va) {
                                *op = if truthy { Op::Jmp(*target) } else { Op::Nop };
                                changed = true;
                            }
                        }
                    }
                    Op::CmpJmp {
                        op: bkind,
                        a: Operand::Lit(la),
                        b: Operand::Lit(lb),
                        target,
                        jmp_if,
                        ..
                    } => {
                        if let (Some(va), Some(vb)) = (
                            op_array.literals.get(*la as usize).cloned(),
                            op_array.literals.get(*lb as usize).cloned(),
                        ) {
                            if let Some(Owned::Bool(res)) =
                                fold_bin_op(*bkind, &va, &vb).map(Value::into_owned)
                            {
                                *op = if res == *jmp_if {
                                    Op::Jmp(*target)
                                } else {
                                    Op::Nop
                                };
                                changed = true;
                            }
                        }
                    }
                    Op::Abs {
                        src: Operand::Lit(ls),
                        dst,
                        to,
                    } => {
                        if let Some(va) = op_array.literals.get(*ls as usize) {
                            if let Some(val) = fold_abs(va) {
                                let lit = add_or_find_literal(&mut op_array.literals, val);
                                *op = match (*to, *dst) {
                                    (Some(cv), d) => Op::AssignCv {
                                        cv,
                                        val: Operand::Lit(lit),
                                        dst: d,
                                    },
                                    (None, Some(d)) => Op::Move {
                                        src: Operand::Lit(lit),
                                        dst: d,
                                    },
                                    (None, None) => Op::Nop,
                                };
                                changed = true;
                            }
                        }
                    }
                    Op::Strlen {
                        a: Operand::Lit(la),
                        dst,
                    } => {
                        if let Some(va) = op_array.literals.get(*la as usize) {
                            if let Some(len) = fold_strlen(va) {
                                let lit =
                                    add_or_find_literal(&mut op_array.literals, Value::Int(len));
                                *op = match dst {
                                    Some(d) => Op::Move {
                                        src: Operand::Lit(lit),
                                        dst: *d,
                                    },
                                    None => Op::Nop,
                                };
                                changed = true;
                            }
                        }
                    }
                    Op::Unary {
                        op: ukind,
                        a: Operand::Lit(la),
                        dst,
                    } => {
                        if let Some(va) = op_array.literals.get(*la as usize).cloned() {
                            if let Some(val) = fold_unary_op(*ukind, &va) {
                                let lit = add_or_find_literal(&mut op_array.literals, val);
                                *op = Op::Move {
                                    src: Operand::Lit(lit),
                                    dst: *dst,
                                };
                                changed = true;
                            }
                        }
                    }
                    Op::Bin {
                        op: bkind,
                        a: Operand::Lit(la),
                        b: Operand::Lit(lb),
                        dst,
                    } => {
                        if let (Some(va), Some(vb)) = (
                            op_array.literals.get(*la as usize).cloned(),
                            op_array.literals.get(*lb as usize).cloned(),
                        ) {
                            if let Some(val) = fold_bin_op(*bkind, &va, &vb) {
                                let lit = add_or_find_literal(&mut op_array.literals, val);
                                *op = Op::Move {
                                    src: Operand::Lit(lit),
                                    dst: *dst,
                                };
                                changed = true;
                            }
                        }
                    }
                    Op::BinAssignCv {
                        op: bkind,
                        a: Operand::Lit(la),
                        b: Operand::Lit(lb),
                        dst,
                        cv,
                    } => {
                        if let (Some(va), Some(vb)) = (
                            op_array.literals.get(*la as usize).cloned(),
                            op_array.literals.get(*lb as usize).cloned(),
                        ) {
                            if let Some(val) = fold_bin_op(*bkind, &va, &vb) {
                                let lit = add_or_find_literal(&mut op_array.literals, val);
                                *op = Op::AssignCv {
                                    cv: *cv,
                                    val: Operand::Lit(lit),
                                    dst: Some(*dst),
                                };
                                changed = true;
                            }
                        }
                    }
                    _ => {}
                }

                // Update CV state
                update_cv_state_for_op(
                    op,
                    &op_array.places,
                    num_cvs,
                    &mut cur_state,
                    &mut op_array.literals,
                );
                take_built(&built, i, op, &mut cur_state);
            }
        }

        changed |= own_coalesce_results(op_array, &unassigned_coalesces);
        changed |= super::dce::drop_unread_first_stores(op_array, ctx, &first_stores);
        changed |= simplify_constant_branches(&mut op_array.ops, &op_array.literals);
    }

    // 3. A literal store that propagation left unread (php-src's DCE
    // removes it with the dead SSA variable it defines).
    changed |= super::dce::remove_dead_entry_stores(op_array, ctx, refs_possible);
    changed |= super::dce::remove_overwritten_arrays(op_array, ctx, refs_possible);
    if !refs_possible {
        changed |= narrow_type_checks(op_array);
    }

    changed
}

/// The types a variable may have in [`narrow_type_checks`]: the
/// [`type_mask`] bits, and [`MAYBE_UNDEF`].
const ANY_TYPE: u16 = 0xFF;
/// The variable may be unassigned (reading it warns).
const MAYBE_UNDEF: u16 = 0x100;

/// The variables `op` may write: its variable fields (an assignment's
/// target, `RECV`, ...) and the base of a place it does not only read.
fn written_cvs(op: &Op, places: &[Place]) -> Vec<u32> {
    let mut reads = Vec::new();
    super::for_each_operand(op, |o| {
        if let Operand::Cv(c) = o {
            reads.push(*c);
        }
    });
    let mut out = Vec::new();
    super::compact::for_each_cv(op, |c| {
        if let Some(at) = reads.iter().position(|r| r == c) {
            reads.swap_remove(at);
        } else {
            out.push(*c);
        }
    });
    let reads_place = matches!(
        op,
        Op::Fetch {
            mode: FetchMode::Read | FetchMode::Is,
            ..
        } | Op::Isset { .. }
            | Op::Empty { .. }
    );
    if !reads_place {
        super::compact::for_each_op_place(op, |p| {
            if let Some(PlaceBase::Cv(c)) = places.get(p as usize).map(|pl| &pl.base) {
                out.push(*c);
            }
        });
    }
    out
}

/// What a variable's type is known to be on each edge out of a block that
/// ends in the jump on its `TYPE_CHECK` (`place_essa_pis`' type
/// constraints): the edge and the types kept. `is_null()` of an
/// unassigned variable is true; `is_resource()` of a closed resource is
/// false, so that type is never ruled out.
fn type_check_edges(ops: &[Op], start: usize, end: usize) -> Option<(usize, u32, u16, u16)> {
    let last = (start..end).rev().find(|&i| !matches!(ops[i], Op::Nop))?;
    let prev = (start..last).rev().find(|&i| !matches!(ops[i], Op::Nop))?;
    let Op::TypeCheck {
        a: Operand::Cv(c),
        mask,
        dst: Some(t),
    } = ops[prev]
    else {
        return None;
    };
    let mask = u16::from(mask);
    let on_true = mask
        | if mask & u16::from(type_mask::NULL) != 0 {
            MAYBE_UNDEF
        } else {
            0
        };
    let on_false = (ANY_TYPE & !mask)
        | (mask & u16::from(type_mask::RESOURCE))
        | if mask & u16::from(type_mask::NULL) == 0 {
            MAYBE_UNDEF
        } else {
            0
        };
    match ops[last] {
        Op::JmpZ(Operand::Tmp(x), _)
        | Op::JmpZEx {
            a: Operand::Tmp(x), ..
        } if x == t => Some((last, c, on_true, on_false)),
        Op::JmpNz(Operand::Tmp(x), _)
        | Op::JmpNzEx {
            a: Operand::Tmp(x), ..
        } if x == t => Some((last, c, on_false, on_true)),
        _ => None,
    }
}

/// SCCP's `ZEND_TYPE_CHECK` over the types the type checks of the branches
/// leading to it leave (e-SSA pi nodes with type constraints): a check
/// whose answer those types decide, of a variable that is surely assigned,
/// is that constant (`!is_string($v) || is_object($v)`: on the right side
/// `$v` is a string, `is_object($v)` is false; `opt/sccp_026`). Functions
/// with try blocks or variables reached by name are left alone.
#[allow(clippy::too_many_lines)]
fn narrow_type_checks(op_array: &mut OpArray) -> bool {
    let ncv = op_array.cv_names.len();
    let len = op_array.ops.len();
    if ncv == 0
        || !op_array.try_table.is_empty()
        || super::compact::has_dynamic_var_access(op_array)
        || !op_array.ops.iter().any(|op| {
            matches!(
                op,
                Op::TypeCheck {
                    a: Operand::Cv(_),
                    ..
                }
            )
        })
    {
        return false;
    }
    let leaders = super::block_pass::find_leaders(op_array);
    let starts: Vec<usize> = (0..len).filter(|&i| leaders[i]).chain([len]).collect();
    let nb = starts.len() - 1;
    let mut block_of = vec![0usize; len + 1];
    for b in 0..nb {
        block_of[starts[b]..starts[b + 1]].fill(b);
    }
    block_of[len] = nb;
    let transfer = |ops: &[Op], places: &[Place], i: usize, st: &mut [u16]| {
        for c in written_cvs(&ops[i], places) {
            if let Some(slot) = st.get_mut(c as usize) {
                *slot = ANY_TYPE;
            }
        }
    };
    let mut state: Vec<Option<Vec<u16>>> = vec![None; nb];
    state[0] = Some(vec![ANY_TYPE | MAYBE_UNDEF; ncv]);
    let mut work = vec![0usize];
    while let Some(b) = work.pop() {
        let Some(mut st) = state[b].clone() else {
            continue;
        };
        let (start, end) = (starts[b], starts[b + 1]);
        for i in start..end {
            transfer(&op_array.ops, &op_array.places, i, &mut st);
        }
        let last = (start..end)
            .rev()
            .find(|&i| !matches!(op_array.ops[i], Op::Nop));
        let mut succ: Vec<(usize, Option<(u32, u16)>)> = Vec::new();
        let edges = type_check_edges(&op_array.ops, start, end);
        if let Some(l) = last {
            super::for_each_label(&op_array.ops[l], |t| {
                let narrowed = edges.map(|(_, c, _, on_target)| (c, on_target));
                succ.push((block_of[(*t as usize).min(len)], narrowed));
            });
            let ends_flow = matches!(
                op_array.ops[l],
                Op::Jmp(_)
                    | Op::Return { .. }
                    | Op::ReturnRef { .. }
                    | Op::ReturnByRefValue { .. }
                    | Op::Throw(_)
                    | Op::Rethrow
                    | Op::Exit(_)
                    | Op::FastRet { .. }
            );
            if !ends_flow {
                let narrowed = edges.map(|(_, c, on_follow, _)| (c, on_follow));
                succ.push((b + 1, narrowed));
            }
        } else {
            succ.push((b + 1, None));
        }
        for (s, narrowed) in succ {
            if s >= nb {
                continue;
            }
            let mut out = st.clone();
            if let Some((c, keep)) = narrowed {
                if let Some(slot) = out.get_mut(c as usize) {
                    *slot &= keep;
                }
            }
            let merged = match &state[s] {
                None => out,
                Some(old) => old.iter().zip(&out).map(|(a, b)| a | b).collect(),
            };
            if state[s].as_ref() != Some(&merged) {
                state[s] = Some(merged);
                work.push(s);
            }
        }
    }
    let mut changed = false;
    for b in 0..nb {
        let Some(mut st) = state[b].clone() else {
            continue;
        };
        for i in starts[b]..starts[b + 1] {
            if let Op::TypeCheck {
                a: Operand::Cv(c),
                mask,
                dst,
            } = op_array.ops[i]
            {
                let known = st
                    .get(c as usize)
                    .copied()
                    .unwrap_or(ANY_TYPE | MAYBE_UNDEF);
                let mask = u16::from(mask);
                let resource = u16::from(type_mask::RESOURCE);
                let answer = if known & MAYBE_UNDEF != 0 {
                    None
                } else if known & mask == 0 {
                    Some(false)
                } else if known & !mask == 0 && known & resource == 0 {
                    Some(true)
                } else {
                    None
                };
                if let Some(v) = answer {
                    op_array.ops[i] = match dst {
                        Some(t) => Op::Move {
                            src: Operand::Lit(super::add_or_find_literal(
                                &mut op_array.literals,
                                Value::Bool(v),
                            )),
                            dst: t,
                        },
                        None => Op::Nop,
                    };
                    changed = true;
                }
            }
            transfer(&op_array.ops, &op_array.places, i, &mut st);
        }
    }
    changed
}

/// `JMPZ/JMPNZ c, L1; T = x; JMP L2; L1: T = y; L2:` with `x` and `y` the
/// same literal: `T` is that literal on both paths (sccp.c joins equal
/// constants at the merge, and DCE then removes the branch), so the
/// condition is only evaluated: a CV's `CHECK_VAR` (`Free` of the CV, which
/// warns about an undefined variable), a temporary's `FREE`, nothing for a
/// literal; then `T = x`. Nothing else may jump into the arms.
fn fold_equal_literal_arms(op_array: &mut OpArray) -> bool {
    let len = op_array.ops.len();
    let mut targeted = vec![0u32; len + 1];
    for op in &op_array.ops {
        super::for_each_label(op, |l| {
            if let Some(n) = targeted.get_mut(*l as usize) {
                *n += 1;
            }
        });
    }
    let mut changed = false;
    for i in 0..len.saturating_sub(3) {
        let (Op::JmpZ(c, l1) | Op::JmpNz(c, l1)) = op_array.ops[i] else {
            continue;
        };
        let (
            Op::Move {
                src: Operand::Lit(x),
                dst: t1,
            },
            Op::Jmp(l2),
            Op::Move {
                src: Operand::Lit(y),
                dst: t2,
            },
        ) = (
            &op_array.ops[i + 1],
            &op_array.ops[i + 2],
            &op_array.ops[i + 3],
        )
        else {
            continue;
        };
        let same = match (
            op_array.literals.get(*x as usize).map(Value::kind),
            op_array.literals.get(*y as usize).map(Value::kind),
        ) {
            (Some(Kind::Undef | Kind::Null), Some(Kind::Undef | Kind::Null)) => true,
            (Some(Kind::Bool(a)), Some(Kind::Bool(b))) => a == b,
            (Some(Kind::Int(a)), Some(Kind::Int(b))) => a == b,
            (Some(Kind::Str(a)), Some(Kind::Str(b))) => a.as_bytes() == b.as_bytes(),
            _ => false,
        };
        if !same
            || t1 != t2
            || l1 as usize != i + 3
            || *l2 as usize != i + 4
            || targeted[i + 1] != 0
            || targeted[i + 2] != 0
            || targeted[i + 3] != 1
        {
            continue;
        }
        let (x, t) = (*x, *t1);
        op_array.ops[i] = match c {
            Operand::Cv(_) | Operand::Tmp(_) => Op::Free(c),
            _ => Op::Nop,
        };
        op_array.ops[i + 1] = Op::Move {
            src: Operand::Lit(x),
            dst: t,
        };
        op_array.ops[i + 2] = Op::Nop;
        op_array.ops[i + 3] = Op::Nop;
        changed = true;
    }
    changed
}
