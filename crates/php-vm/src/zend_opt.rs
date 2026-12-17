// Derived from php-src Zend/Optimizer/pass1.c, Zend/Optimizer/pass3.c, Zend/Optimizer/nop_removal.c. Similarity metric to original: 8%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>, Dmitry Stogov <dmitry@php.net>, Nikita Popov <nikic@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause

//! Opcache optimization passes on [`ZendCompile`] right before `pass_two`
//! (`Zend/Optimizer/zend_optimizer.c`: passes 1, 3, 5 and 10).
//!
//! Runs on cached scripts gated by `opcache.optimization_level` (except when
//! `opcache.opt_debug_level` is active, where `dump/lower_zend.rs` needs the
//! pre-optimizer ops to dump `0x10000` before running `dump/zopt.rs`).
//!
//! Key wins on real applications (e.g. WordPress):
//! - Fusing `BOOL_NOT`/`BOOL` + `JMPZ`/`JMPNZ` into a single negated jump,
//!   which also unlocks `set_handlers`' smart-branch fusion on preceding
//!   `IS_IDENTICAL`/`IS_EQUAL`/`ISSET_ISEMPTY_*`/`TYPE_CHECK` ops.
//! - Constant branch folding (`JMPZ`/`JMPNZ` on constant), pure binary const
//!   folding, and single-use `QM_ASSIGN(CONST)` propagation.
//! - Jump-to-jump threading and jump-to-next elimination (`pass3.c`).
//! - Unreachable code elimination (trailing `RETURN null`, dead branches) and
//!   NOP compaction (`nop_removal.c`).

use crate::compiler::optimizer::{PASS_1, PASS_16, PASS_3, PASS_4, PASS_5, PASS_6};
use crate::zend_compile::ZendCompile;
use crate::zend_op::{op, ZendOp, IS_CONST, IS_CV, IS_TMP_VAR, IS_UNUSED, IS_VAR};
use php_runtime::{ty, HashTable, Kind, Value, ZArray, ZStr};

/// A top-level unconditional user function in the same script eligible for
/// `zend_try_inline_call` (`PASS_4 | PASS_16`): does nothing but `RECV*` and
/// `RETURN <literal>`.
#[derive(Clone)]
pub(crate) struct InlineFunc {
    pub lc: ZStr,
    pub val: Value,
    pub min_sent: u32,
    pub no_discard: bool,
}

thread_local! {
    /// Active `opcache.optimization_level` for executed `ZendCompile` ->
    /// `OpArray` builds on this thread (`0` = disabled).
    static ZEND_OPT_LEVEL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// RAII guard enabling [`optimize`] on `build_op_array` calls on this thread.
#[derive(Debug)]
pub struct ZendOptLevel(u32);

impl ZendOptLevel {
    /// Sets the active optimization level until this guard is dropped.
    #[must_use]
    pub fn new(level: u32) -> Self {
        ZendOptLevel(ZEND_OPT_LEVEL.with(|c| c.replace(level)))
    }
}

impl Drop for ZendOptLevel {
    fn drop(&mut self) {
        ZEND_OPT_LEVEL.with(|c| c.set(self.0));
    }
}

/// Active optimization level for `build_op_array`.
#[inline]
pub(crate) fn current_level() -> u32 {
    ZEND_OPT_LEVEL.with(std::cell::Cell::get)
}

/// Evaluates constant PHP truthiness when pure (no object/resource side
/// effects).
fn const_truthy(v: &Value) -> Option<bool> {
    match v.kind() {
        Kind::Null => Some(false),
        Kind::Bool(b) => Some(*b),
        Kind::Int(i) => Some(*i != 0),
        Kind::Float(f) if !f.is_nan() => Some(*f != 0.0),
        Kind::Str(s) => Some(!s.is_empty() && s.as_bytes() != b"0"),
        Kind::Array(a) => Some(!a.is_empty()),
        _ => None,
    }
}

fn make_nop(o: &mut ZendOp) {
    o.opcode = op::NOP;
    o.op1 = 0;
    o.op2 = 0;
    o.result = 0;
    o.extended_value = 0;
    o.op1_type = IS_UNUSED;
    o.op2_type = IS_UNUSED;
    o.result_type = IS_UNUSED;
}

/// Marks every op index that is a control-flow target or protected range
/// boundary (`try_catch`, `const_expr_ranges`, jump targets, switch/match
/// tables).
fn compute_targets(c: &ZendCompile) -> Vec<bool> {
    let n = c.ops.len();
    let mut target = vec![false; n];
    let mut mark = |idx: u32| {
        if (idx as usize) < n {
            target[idx as usize] = true;
        }
    };
    for o in &c.ops {
        match o.opcode {
            op::JMP | op::FAST_CALL => mark(o.op1),
            op::JMPZ
            | op::JMPNZ
            | op::JMPZ_EX
            | op::JMPNZ_EX
            | op::JMP_SET
            | op::COALESCE
            | op::FE_RESET_R
            | op::FE_RESET_RW
            | op::JMP_NULL
            | op::BIND_INIT_STATIC_OR_JMP
            | op::JMP_FRAMELESS
            | op::ASSERT_CHECK => mark(o.op2),
            op::CATCH if o.extended_value & 1 == 0 => mark(o.op2),
            op::FE_FETCH_R | op::FE_FETCH_RW => mark(o.extended_value),
            op::SWITCH_LONG | op::SWITCH_STRING | op::MATCH => {
                mark(o.extended_value);
                if let Some(t) = c.literals.get(o.op2 as usize).and_then(Value::as_array) {
                    for (_, v) in t.iter() {
                        if let Some(i) = v.as_int() {
                            #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
                            mark(i as u32);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    for tc in &c.try_catch {
        mark(tc.try_op);
        if tc.catch_op != 0 {
            mark(tc.catch_op);
        }
        if tc.finally_op != 0 {
            mark(tc.finally_op);
        }
        if tc.finally_end != 0 {
            mark(tc.finally_end);
        }
    }
    for &(start, end) in &c.const_expr_ranges {
        mark(start);
        mark(end);
    }
    target
}

/// Counts reads of each `IS_TMP_VAR` across all live ops.
fn compute_tmp_uses(ops: &[ZendOp], t: u32) -> Vec<u32> {
    let mut uses = vec![0u32; t as usize];
    for o in ops {
        if o.opcode == op::NOP {
            continue;
        }
        if o.op1_type == IS_TMP_VAR {
            if let Some(slot) = uses.get_mut(o.op1 as usize) {
                *slot = slot.saturating_add(1);
            }
        }
        if o.op2_type == IS_TMP_VAR {
            if let Some(slot) = uses.get_mut(o.op2 as usize) {
                *slot = slot.saturating_add(1);
            }
        }
        // `JMPZ_EX`/`JMPNZ_EX`/`JMP_SET`/`COALESCE` write to `result` from
        // multiple paths; count `result` writes too so we never steal a temp
        // produced by more than one op (handled naturally by checking producer
        // op directly, plus counting `result` on `OP_DATA` or `FE_FETCH_R`).
    }
    uses
}

/// Counts definitions of each `IS_TMP_VAR` across all live ops so we never
/// fuse a temp defined at multiple places (e.g. `JMPZ_EX` / ternary).
fn compute_tmp_defs(ops: &[ZendOp], t: u32) -> Vec<u32> {
    let mut defs = vec![0u32; t as usize];
    for o in ops {
        if o.opcode == op::NOP {
            continue;
        }
        if o.result_type == IS_TMP_VAR {
            if let Some(slot) = defs.get_mut(o.result as usize) {
                *slot = slot.saturating_add(1);
            }
        }
    }
    defs
}

fn add_literal(literals: &mut Vec<Value>, v: Value) -> u32 {
    #[allow(clippy::cast_possible_truncation)]
    let idx = literals.len() as u32;
    literals.push(v);
    idx
}

/// Pure constant binary fold (no warnings, no exceptions, no int->float
/// overflow surprises).
fn fold_binary_const(opcode: u8, a: &Value, b: &Value) -> Option<Value> {
    match opcode {
        op::IS_IDENTICAL | op::IS_NOT_IDENTICAL => {
            let eq = match (a.kind(), b.kind()) {
                (Kind::Null, Kind::Null) => true,
                (Kind::Bool(x), Kind::Bool(y)) => x == y,
                (Kind::Int(x), Kind::Int(y)) => x == y,
                (Kind::Str(x), Kind::Str(y)) => x.as_bytes() == y.as_bytes(),
                (Kind::Null | Kind::Bool(_) | Kind::Int(_) | Kind::Str(_),
                 Kind::Null | Kind::Bool(_) | Kind::Int(_) | Kind::Str(_)) => false,
                _ => return None,
            };
            Some(Value::Bool(if opcode == op::IS_IDENTICAL { eq } else { !eq }))
        }
        op::ADD => match (a.kind(), b.kind()) {
            (Kind::Int(x), Kind::Int(y)) => x.checked_add(*y).map(Value::Int),
            _ => None,
        },
        op::SUB => match (a.kind(), b.kind()) {
            (Kind::Int(x), Kind::Int(y)) => x.checked_sub(*y).map(Value::Int),
            _ => None,
        },
        op::MUL => match (a.kind(), b.kind()) {
            (Kind::Int(x), Kind::Int(y)) => x.checked_mul(*y).map(Value::Int),
            _ => None,
        },
        op::BW_OR => match (a.kind(), b.kind()) {
            (Kind::Int(x), Kind::Int(y)) => Some(Value::Int(x | y)),
            _ => None,
        },
        op::BW_AND => match (a.kind(), b.kind()) {
            (Kind::Int(x), Kind::Int(y)) => Some(Value::Int(x & y)),
            _ => None,
        },
        op::BW_XOR => match (a.kind(), b.kind()) {
            (Kind::Int(x), Kind::Int(y)) => Some(Value::Int(x ^ y)),
            _ => None,
        },
        op::CONCAT | op::FAST_CONCAT => match (a.kind(), b.kind()) {
            (Kind::Str(x), Kind::Str(y)) => {
                let mut out = Vec::with_capacity(x.len() + y.len());
                out.extend_from_slice(x.as_bytes());
                out.extend_from_slice(y.as_bytes());
                Some(Value::Str(ZStr::from(out)))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Pass 1 (`Zend/Optimizer/pass1.c`): local peepholes and constant folding.
fn pass1(c: &mut ZendCompile) -> bool {
    let n = c.ops.len();
    if n == 0 {
        return false;
    }
    let targets = compute_targets(c);
    let tmp_uses = compute_tmp_uses(&c.ops, c.t);
    let tmp_defs = compute_tmp_defs(&c.ops, c.t);
    let single_tmp = |slot: u32| -> bool {
        tmp_uses.get(slot as usize).copied() == Some(1)
            && tmp_defs.get(slot as usize).copied() == Some(1)
    };
    let mut changed = false;

    for i in 0..n {
        let opcode = c.ops[i].opcode;
        if opcode == op::NOP {
            continue;
        }
        // Skip ops that own an immediately following `OP_DATA`.
        if i + 1 < n && c.ops[i + 1].opcode == op::OP_DATA {
            continue;
        }
        match opcode {
            // `BOOL_NOT(T, X) + JMPZ(T, L)` -> `NOP + JMPNZ(X, L)` (and vice versa)
            // `BOOL(T, X) + JMPZ(T, L)` -> `NOP + JMPZ(X, L)`
            // `BOOL_NOT(T, X) + BOOL_NOT(R, T)` -> `NOP + BOOL(R, X)`
            op::BOOL_NOT | op::BOOL => {
                // Constant fold `BOOL_NOT(CONST)` / `BOOL(CONST)`.
                if c.ops[i].op1_type == IS_CONST {
                    if let Some(truth) = c.literals.get(c.ops[i].op1 as usize).and_then(const_truthy)
                    {
                        let res = if opcode == op::BOOL_NOT { !truth } else { truth };
                        let lit = add_literal(&mut c.literals, Value::Bool(res));
                        c.ops[i].opcode = op::QM_ASSIGN;
                        c.ops[i].op1 = lit;
                        c.ops[i].op1_type = IS_CONST;
                        changed = true;
                        continue;
                    }
                }
                if c.ops[i].result_type == IS_TMP_VAR
                    && single_tmp(c.ops[i].result)
                    && i + 1 < n
                    && !targets[i + 1]
                {
                    let tmp = c.ops[i].result;
                    let next_op = c.ops[i + 1].opcode;
                    if (next_op == op::JMPZ || next_op == op::JMPNZ)
                        && c.ops[i + 1].op1_type == IS_TMP_VAR
                        && c.ops[i + 1].op1 == tmp
                    {
                        if opcode == op::BOOL_NOT {
                            c.ops[i + 1].opcode = if next_op == op::JMPZ {
                                op::JMPNZ
                            } else {
                                op::JMPZ
                            };
                        }
                        c.ops[i + 1].op1_type = c.ops[i].op1_type;
                        c.ops[i + 1].op1 = c.ops[i].op1;
                        if c.ops[i].op1_type == IS_CV {
                            c.ops[i + 1].lineno = c.ops[i].lineno;
                        }
                        make_nop(&mut c.ops[i]);
                        changed = true;
                    } else if opcode == op::BOOL_NOT
                        && next_op == op::BOOL_NOT
                        && c.ops[i + 1].op1_type == IS_TMP_VAR
                        && c.ops[i + 1].op1 == tmp
                    {
                        c.ops[i + 1].opcode = op::BOOL;
                        c.ops[i + 1].op1_type = c.ops[i].op1_type;
                        c.ops[i + 1].op1 = c.ops[i].op1;
                        if c.ops[i].op1_type == IS_CV {
                            c.ops[i + 1].lineno = c.ops[i].lineno;
                        }
                        make_nop(&mut c.ops[i]);
                        changed = true;
                    }
                }
            }
            // `IS_IDENTICAL(T) + BOOL_NOT(R, T)` -> `IS_NOT_IDENTICAL(R)` (and vice versa),
            // `IS_EQUAL(T) + BOOL_NOT(R, T)` -> `IS_NOT_EQUAL(R)` (and vice versa).
            op::IS_IDENTICAL | op::IS_NOT_IDENTICAL | op::IS_EQUAL | op::IS_NOT_EQUAL => {
                if c.ops[i].op1_type == IS_CONST && c.ops[i].op2_type == IS_CONST {
                    if let (Some(a), Some(b)) = (
                        c.literals.get(c.ops[i].op1 as usize),
                        c.literals.get(c.ops[i].op2 as usize),
                    ) {
                        if let Some(folded) = fold_binary_const(opcode, a, b) {
                            let lit = add_literal(&mut c.literals, folded);
                            c.ops[i].opcode = op::QM_ASSIGN;
                            c.ops[i].op1_type = IS_CONST;
                            c.ops[i].op1 = lit;
                            c.ops[i].op2_type = IS_UNUSED;
                            c.ops[i].op2 = 0;
                            changed = true;
                            continue;
                        }
                    }
                }
                if c.ops[i].result_type == IS_TMP_VAR
                    && single_tmp(c.ops[i].result)
                    && i + 1 < n
                    && !targets[i + 1]
                    && c.ops[i + 1].opcode == op::BOOL_NOT
                    && c.ops[i + 1].op1_type == IS_TMP_VAR
                    && c.ops[i + 1].op1 == c.ops[i].result
                {
                    c.ops[i].opcode = match opcode {
                        op::IS_IDENTICAL => op::IS_NOT_IDENTICAL,
                        op::IS_NOT_IDENTICAL => op::IS_IDENTICAL,
                        op::IS_EQUAL => op::IS_NOT_EQUAL,
                        op::IS_NOT_EQUAL => op::IS_EQUAL,
                        _ => unreachable!(),
                    };
                    c.ops[i].result_type = c.ops[i + 1].result_type;
                    c.ops[i].result = c.ops[i + 1].result;
                    make_nop(&mut c.ops[i + 1]);
                    changed = true;
                }
            }
            // Constant `JMPZ` / `JMPNZ` folding.
            op::JMPZ | op::JMPNZ => {
                if c.ops[i].op1_type == IS_CONST {
                    if let Some(truth) = c.literals.get(c.ops[i].op1 as usize).and_then(const_truthy)
                    {
                        let jumps = if opcode == op::JMPZ { !truth } else { truth };
                        if jumps {
                            let target = c.ops[i].op2;
                            c.ops[i].opcode = op::JMP;
                            c.ops[i].op1 = target;
                            c.ops[i].op1_type = IS_UNUSED;
                            c.ops[i].op2 = 0;
                            c.ops[i].op2_type = IS_UNUSED;
                        } else {
                            make_nop(&mut c.ops[i]);
                        }
                        changed = true;
                    }
                }
            }
            // Pure binary constant folding.
            op::ADD
            | op::SUB
            | op::MUL
            | op::BW_OR
            | op::BW_AND
            | op::BW_XOR
            | op::CONCAT
            | op::FAST_CONCAT => {
                if c.ops[i].op1_type == IS_CONST && c.ops[i].op2_type == IS_CONST {
                    if let (Some(a), Some(b)) = (
                        c.literals.get(c.ops[i].op1 as usize),
                        c.literals.get(c.ops[i].op2 as usize),
                    ) {
                        if let Some(folded) = fold_binary_const(opcode, a, b) {
                            let lit = add_literal(&mut c.literals, folded);
                            c.ops[i].opcode = op::QM_ASSIGN;
                            c.ops[i].op1_type = IS_CONST;
                            c.ops[i].op1 = lit;
                            c.ops[i].op2_type = IS_UNUSED;
                            c.ops[i].op2 = 0;
                            changed = true;
                        }
                    }
                }
            }
            // Constant `TYPE_CHECK` folding (`is_array`, `is_string`, `is_int`, etc.).
            op::TYPE_CHECK => {
                let mask = c.ops[i].extended_value;
                if c.ops[i].op1_type == IS_CONST && mask != (1 << ty::RESOURCE) {
                    if let Some(v) = c.literals.get(c.ops[i].op1 as usize) {
                        let matched = (mask >> v.ty()) & 1 != 0;
                        let lit = add_literal(&mut c.literals, Value::Bool(matched));
                        c.ops[i].opcode = op::QM_ASSIGN;
                        c.ops[i].op1_type = IS_CONST;
                        c.ops[i].op1 = lit;
                        c.ops[i].op2_type = IS_UNUSED;
                        c.ops[i].op2 = 0;
                        c.ops[i].extended_value = 0;
                        changed = true;
                    }
                }
            }
            // Constant `STRLEN(CONST String)` folding.
            op::STRLEN => {
                if c.ops[i].op1_type == IS_CONST {
                    if let Some(s) = c.literals.get(c.ops[i].op1 as usize).and_then(Value::as_str)
                    {
                        #[allow(clippy::cast_possible_wrap)]
                        let len = s.len() as i64;
                        let lit = add_literal(&mut c.literals, Value::Int(len));
                        c.ops[i].opcode = op::QM_ASSIGN;
                        c.ops[i].op1_type = IS_CONST;
                        c.ops[i].op1 = lit;
                        c.ops[i].op2_type = IS_UNUSED;
                        c.ops[i].op2 = 0;
                        c.ops[i].extended_value = 0;
                        changed = true;
                    }
                }
            }
            // Dead `QM_ASSIGN(UNUSED, CONST)` or single-use `QM_ASSIGN(T, CONST)` propagation.
            op::QM_ASSIGN => {
                if c.ops[i].op1_type == IS_CONST {
                    if c.ops[i].result_type == IS_UNUSED {
                        make_nop(&mut c.ops[i]);
                        changed = true;
                    } else if c.ops[i].result_type == IS_TMP_VAR
                        && single_tmp(c.ops[i].result)
                        && i + 1 < n
                        && !targets[i + 1]
                    {
                        let tmp = c.ops[i].result;
                        let lit = c.ops[i].op1;
                        let next_op = c.ops[i + 1].opcode;
                        let replaced = if matches!(
                            next_op,
                            op::ASSIGN
                                | op::IS_IDENTICAL
                                | op::IS_NOT_IDENTICAL
                                | op::IS_EQUAL
                                | op::IS_NOT_EQUAL
                                | op::ADD
                                | op::SUB
                                | op::MUL
                                | op::BW_OR
                                | op::BW_AND
                                | op::BW_XOR
                                | op::CONCAT
                                | op::FAST_CONCAT
                                | op::FETCH_DIM_R
                                | op::ISSET_ISEMPTY_DIM_OBJ
                        ) && c.ops[i + 1].op2_type == IS_TMP_VAR
                            && c.ops[i + 1].op2 == tmp
                        {
                            c.ops[i + 1].op2_type = IS_CONST;
                            c.ops[i + 1].op2 = lit;
                            true
                        } else if matches!(
                            next_op,
                            op::RETURN
                                | op::SEND_VAL
                                | op::SEND_VAL_EX
                                | op::ECHO
                                | op::JMPZ
                                | op::JMPNZ
                                | op::BOOL_NOT
                                | op::BOOL
                                | op::TYPE_CHECK
                                | op::STRLEN
                                | op::IS_IDENTICAL
                                | op::IS_NOT_IDENTICAL
                                | op::IS_EQUAL
                                | op::IS_NOT_EQUAL
                                | op::ADD
                                | op::SUB
                                | op::MUL
                                | op::BW_OR
                                | op::BW_AND
                                | op::BW_XOR
                                | op::CONCAT
                                | op::FAST_CONCAT
                        ) && c.ops[i + 1].op1_type == IS_TMP_VAR
                            && c.ops[i + 1].op1 == tmp
                        {
                            c.ops[i + 1].op1_type = IS_CONST;
                            c.ops[i + 1].op1 = lit;
                            true
                        } else {
                            false
                        };
                        if replaced {
                            make_nop(&mut c.ops[i]);
                            changed = true;
                        }
                    }
                }
            }
            // Dead `FREE` on a constant (if any constant folding produced one).
            op::FREE => {
                if c.ops[i].op1_type == IS_CONST {
                    make_nop(&mut c.ops[i]);
                    changed = true;
                }
            }
            _ => {}
        }
    }
    changed
}

/// Follows a target through `NOP`s and unconditional `JMP`s (bounded to avoid
/// looping on `L: jmp L`).
fn resolve_jmp_target(ops: &[ZendOp], mut idx: u32) -> u32 {
    let n = ops.len();
    for _ in 0..16 {
        let mut cur = idx as usize;
        while cur < n && ops[cur].opcode == op::NOP {
            cur += 1;
        }
        if cur >= n {
            break;
        }
        #[allow(clippy::cast_possible_truncation)]
        let resolved = cur as u32;
        if ops[cur].opcode == op::JMP && ops[cur].op1 != resolved {
            idx = ops[cur].op1;
        } else {
            return resolved;
        }
    }
    idx
}

/// First non-`NOP` op index strictly after `i`, or `ops.len()`.
fn next_live(ops: &[ZendOp], i: usize) -> usize {
    let mut k = i + 1;
    while k < ops.len() && ops[k].opcode == op::NOP {
        k += 1;
    }
    k
}

/// Pass 3 (`Zend/Optimizer/pass3.c`): jump-to-jump threading and jump-to-next
/// elimination.
fn pass3(c: &mut ZendCompile) -> bool {
    let n = c.ops.len();
    let mut changed = false;
    for i in 0..n {
        let opcode = c.ops[i].opcode;
        match opcode {
            op::JMP => {
                let old = c.ops[i].op1;
                let new = resolve_jmp_target(&c.ops, old);
                if new as usize == next_live(&c.ops, i) {
                    make_nop(&mut c.ops[i]);
                    changed = true;
                } else if new != old {
                    c.ops[i].op1 = new;
                    changed = true;
                }
            }
            op::JMPZ
            | op::JMPNZ
            | op::JMPZ_EX
            | op::JMPNZ_EX
            | op::JMP_SET
            | op::COALESCE
            | op::FE_RESET_R
            | op::FE_RESET_RW
            | op::JMP_NULL
            | op::BIND_INIT_STATIC_OR_JMP
            | op::JMP_FRAMELESS => {
                let old = c.ops[i].op2;
                let new = resolve_jmp_target(&c.ops, old);
                if new != old {
                    c.ops[i].op2 = new;
                    changed = true;
                }
            }
            op::FE_FETCH_R | op::FE_FETCH_RW => {
                let old = c.ops[i].extended_value;
                let new = resolve_jmp_target(&c.ops, old);
                if new != old {
                    c.ops[i].extended_value = new;
                    changed = true;
                }
            }
            op::SWITCH_LONG | op::SWITCH_STRING | op::MATCH => {
                let old_def = c.ops[i].extended_value;
                let new_def = resolve_jmp_target(&c.ops, old_def);
                if new_def != old_def {
                    c.ops[i].extended_value = new_def;
                    changed = true;
                }
                let lit_idx = c.ops[i].op2 as usize;
                if let Some(arr) = c.literals.get(lit_idx).and_then(Value::as_array) {
                    let any_diff = arr.iter().any(|(_, v)| {
                        #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
                        let old = v.as_int().map_or(0, |x| x as u32);
                        resolve_jmp_target(&c.ops, old) != old
                    });
                    if any_diff {
                        let mut nt = HashTable::with_capacity(arr.len());
                        for (k, v) in arr.iter() {
                            #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
                            let old = v.as_int().map_or(0, |x| x as u32);
                            let new = resolve_jmp_target(&c.ops, old);
                            nt.insert(k.clone(), Value::Int(i64::from(new)));
                        }
                        c.literals[lit_idx] = Value::Array(ZArray::from_table(nt));
                        changed = true;
                    }
                }
            }
            _ => {}
        }
    }
    changed
}

/// Pass 5: unreachable code elimination (turns unreachable ops into `NOP`s so
/// `nop_removal` compacts them away).
fn pass5_unreachable(c: &mut ZendCompile) -> bool {
    let n = c.ops.len();
    if n <= 1 {
        return false;
    }
    let mut reachable = vec![false; n];
    let mut stack: Vec<usize> = Vec::with_capacity(16);
    let visit = |idx: usize, reachable: &mut [bool], stack: &mut Vec<usize>| {
        if idx < n && !reachable[idx] {
            reachable[idx] = true;
            stack.push(idx);
        }
    };
    visit(0, &mut reachable, &mut stack);
    for tc in &c.try_catch {
        visit(tc.try_op as usize, &mut reachable, &mut stack);
        if tc.catch_op != 0 {
            visit(tc.catch_op as usize, &mut reachable, &mut stack);
        }
        if tc.finally_op != 0 {
            visit(tc.finally_op as usize, &mut reachable, &mut stack);
        }
        if tc.finally_end != 0 {
            visit(tc.finally_end as usize, &mut reachable, &mut stack);
        }
    }
    for &(start, end) in &c.const_expr_ranges {
        for idx in (start as usize)..(end as usize).min(n) {
            visit(idx, &mut reachable, &mut stack);
        }
    }

    while let Some(i) = stack.pop() {
        let o = &c.ops[i];
        let mut falls_through = true;
        match o.opcode {
            op::JMP => {
                visit(o.op1 as usize, &mut reachable, &mut stack);
                falls_through = false;
            }
            op::RETURN | op::RETURN_BY_REF | op::GENERATOR_RETURN | op::FAST_RET => {
                falls_through = false;
            }
            op::FAST_CALL => {
                visit(o.op1 as usize, &mut reachable, &mut stack);
            }
            op::JMPZ
            | op::JMPNZ
            | op::JMPZ_EX
            | op::JMPNZ_EX
            | op::JMP_SET
            | op::COALESCE
            | op::FE_RESET_R
            | op::FE_RESET_RW
            | op::JMP_NULL
            | op::BIND_INIT_STATIC_OR_JMP
            | op::JMP_FRAMELESS
            | op::ASSERT_CHECK => {
                visit(o.op2 as usize, &mut reachable, &mut stack);
            }
            op::CATCH if o.extended_value & 1 == 0 => {
                visit(o.op2 as usize, &mut reachable, &mut stack);
            }
            op::FE_FETCH_R | op::FE_FETCH_RW => {
                visit(o.extended_value as usize, &mut reachable, &mut stack);
            }
            op::SWITCH_LONG | op::SWITCH_STRING | op::MATCH => {
                visit(o.extended_value as usize, &mut reachable, &mut stack);
                if let Some(arr) = c.literals.get(o.op2 as usize).and_then(Value::as_array) {
                    for (_, v) in arr.iter() {
                        if let Some(idx) = v.as_int() {
                            #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
                            visit(idx as usize, &mut reachable, &mut stack);
                        }
                    }
                }
            }
            _ => {}
        }
        if falls_through && i + 1 < n {
            visit(i + 1, &mut reachable, &mut stack);
        }
    }

    let mut changed = false;
    for i in 0..n {
        if !reachable[i] && c.ops[i].opcode != op::NOP {
            make_nop(&mut c.ops[i]);
            changed = true;
        }
    }
    changed
}

/// Pass 10 (`Zend/Optimizer/nop_removal.c`): removes `NOP` ops and remaps all
/// jump targets, switch/match jump tables, `try_catch`, and
/// `const_expr_ranges`.
fn nop_removal(c: &mut ZendCompile) {
    let n = c.ops.len();
    if n == 0 || !c.ops.iter().any(|o| o.opcode == op::NOP) {
        return;
    }
    // Keep at least one op if everything became NOP (degenerate script).
    let live_count = c.ops.iter().filter(|o| o.opcode != op::NOP).count();
    if live_count == 0 {
        c.ops.truncate(1);
        c.try_catch.clear();
        c.const_expr_ranges.clear();
        return;
    }
    let mut remap = vec![0u32; n + 1];
    let mut new_idx: u32 = 0;
    for (i, o) in c.ops.iter().enumerate() {
        remap[i] = new_idx;
        if o.opcode != op::NOP {
            new_idx += 1;
        }
    }
    remap[n] = new_idx;

    let mut new_ops = Vec::with_capacity(live_count);
    for o in c.ops.drain(..) {
        if o.opcode != op::NOP {
            new_ops.push(o);
        }
    }
    c.ops = new_ops;

    let map_idx = |old: u32| -> u32 {
        remap
            .get(old as usize)
            .copied()
            .unwrap_or(new_idx.saturating_sub(1))
    };

    for o in &mut c.ops {
        match o.opcode {
            op::JMP | op::FAST_CALL => o.op1 = map_idx(o.op1),
            op::JMPZ
            | op::JMPNZ
            | op::JMPZ_EX
            | op::JMPNZ_EX
            | op::JMP_SET
            | op::COALESCE
            | op::FE_RESET_R
            | op::FE_RESET_RW
            | op::JMP_NULL
            | op::BIND_INIT_STATIC_OR_JMP
            | op::JMP_FRAMELESS
            | op::ASSERT_CHECK => o.op2 = map_idx(o.op2),
            op::CATCH if o.extended_value & 1 == 0 => o.op2 = map_idx(o.op2),
            op::FE_FETCH_R | op::FE_FETCH_RW => o.extended_value = map_idx(o.extended_value),
            op::SWITCH_LONG | op::SWITCH_STRING | op::MATCH => {
                o.extended_value = map_idx(o.extended_value);
                let lit_idx = o.op2 as usize;
                if let Some(arr) = c.literals.get(lit_idx).and_then(Value::as_array) {
                    let mut nt = HashTable::with_capacity(arr.len());
                    for (k, v) in arr.iter() {
                        #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
                        let old = v.as_int().map_or(0, |x| x as u32);
                        nt.insert(k.clone(), Value::Int(i64::from(map_idx(old))));
                    }
                    c.literals[lit_idx] = Value::Array(ZArray::from_table(nt));
                }
            }
            _ => {}
        }
    }
    for tc in &mut c.try_catch {
        tc.try_op = map_idx(tc.try_op);
        if tc.catch_op != 0 {
            tc.catch_op = map_idx(tc.catch_op);
        }
        if tc.finally_op != 0 {
            tc.finally_op = map_idx(tc.finally_op);
        }
        if tc.finally_end != 0 {
            tc.finally_end = map_idx(tc.finally_end);
        }
    }
    for (start, end) in &mut c.const_expr_ranges {
        *start = map_idx(*start);
        *end = map_idx(*end);
    }
}

/// Bitmask of pure non-collectable scalar types (overwriting a CV known to hold
/// one of these can never invoke `__destruct`).
const SCALAR_TYPE_MASK: u32 = (1 << ty::NULL)
    | (1 << ty::FALSE)
    | (1 << ty::TRUE)
    | (1 << ty::LONG)
    | (1 << ty::DOUBLE)
    | (1 << ty::STRING);

const BOOL_TYPE_MASK: u32 = (1 << ty::FALSE) | (1 << ty::TRUE);

/// Whether a literal value is a pure scalar that can safely be propagated into
/// constant-accepting consumers without cloning arrays/objects.
fn is_propagatable_scalar(v: &Value) -> bool {
    matches!(
        v.kind(),
        Kind::Null | Kind::Bool(_) | Kind::Int(_) | Kind::Str(_)
    )
}

/// Pass 6 (`Zend/Optimizer/block_pass.c` / intra-block DFA): basic-block local
/// constant and known-type propagation for non-escaping CVs.
///
/// Tracks CVs that never escape by reference across the function (and skips
/// functions that access the dynamic symbol table). Within each basic block,
/// propagates known scalar literals into pure consumers (`IS_IDENTICAL`,
/// `IS_NOT_IDENTICAL`, `JMPZ`, `JMPNZ`, `BOOL`, `BOOL_NOT`, `TYPE_CHECK`,
/// `STRLEN`, `ISSET_ISEMPTY_CV`) and folds redundant `TYPE_CHECK(CV)` using
/// known runtime types (`INIT_ARRAY`, `NEW`, `CONCAT`, comparisons, typed
/// literals).
fn pass6_block_dfa(c: &mut ZendCompile) -> bool {
    let n = c.ops.len();
    let nvars = c.vars.len();
    if n < 2 || nvars == 0 {
        return false;
    }
    // Single cheap pre-scan before allocating any vectors: skip functions
    // that access the dynamic symbol table (`$$x`, `eval`, `include`, ...)
    // or have neither an `ASSIGN` to a CV nor any pure consumer.
    let mut has_assign = false;
    let mut has_consumer = false;
    for o in &c.ops {
        match o.opcode {
            op::INCLUDE_OR_EVAL
            | op::FETCH_R
            | op::FETCH_W
            | op::FETCH_RW
            | op::FETCH_IS
            | op::FETCH_FUNC_ARG
            | op::FETCH_UNSET
            | op::UNSET_VAR => return false,
            op::ASSIGN if o.op1_type == IS_CV => has_assign = true,
            op::TYPE_CHECK
            | op::ISSET_ISEMPTY_CV
            | op::JMPZ
            | op::JMPNZ
            | op::BOOL
            | op::BOOL_NOT
            | op::STRLEN
                if o.op1_type == IS_CV =>
            {
                has_consumer = true;
            }
            op::IS_IDENTICAL | op::IS_NOT_IDENTICAL
                if o.op1_type == IS_CV || o.op2_type == IS_CV =>
            {
                has_consumer = true;
            }
            _ => {}
        }
    }
    if !has_assign || !has_consumer {
        return false;
    }

    let mut escaped = vec![false; nvars];
    for o in &c.ops {
        match o.opcode {
            op::ASSIGN_REF
            | op::BIND_GLOBAL
            | op::BIND_STATIC
            | op::BIND_INIT_STATIC_OR_JMP
            | op::MAKE_REF
            | op::FE_RESET_RW
            | op::SEND_REF
            | op::SEND_VAR_EX
            | op::SEND_VAR_NO_REF
            | op::SEND_VAR_NO_REF_EX
            | op::BIND_LEXICAL => {
                if o.op1_type == IS_CV && (o.op1 as usize) < nvars {
                    escaped[o.op1 as usize] = true;
                }
                if o.op2_type == IS_CV && (o.op2 as usize) < nvars {
                    escaped[o.op2 as usize] = true;
                }
            }
            op::FETCH_DIM_W | op::FETCH_DIM_RW if o.extended_value == 1 => {
                if o.op1_type == IS_CV && (o.op1 as usize) < nvars {
                    escaped[o.op1 as usize] = true;
                }
            }
            op::FETCH_OBJ_W | op::FETCH_OBJ_RW if o.extended_value & 3 == 1 => {
                if o.op1_type == IS_CV && (o.op1 as usize) < nvars {
                    escaped[o.op1 as usize] = true;
                }
            }
            _ => {}
        }
    }

    let targets = compute_targets(c);
    let in_const_expr = if c.const_expr_ranges.is_empty() {
        Vec::new()
    } else {
        let mut mask = vec![false; n];
        for &(start, end) in &c.const_expr_ranges {
            for idx in (start as usize)..(end as usize).min(n) {
                mask[idx] = true;
            }
        }
        mask
    };

    let mut known_const: Vec<Option<u32>> = vec![None; nvars];
    let mut known_type: Vec<u32> = vec![0; nvars];
    let mut tmp_type: Vec<u32> = vec![0; c.t as usize];
    // Track only slots that currently hold facts so `clear_all` is O(dirty)
    // instead of O(nvars + c.t) on every non-pure op.
    let mut dirty_cvs: Vec<u32> = Vec::new();
    let mut dirty_tmps: Vec<u32> = Vec::new();
    let mut changed = false;

    macro_rules! clear_all {
        () => {
            if !dirty_cvs.is_empty() {
                for cv in dirty_cvs.drain(..) {
                    known_const[cv as usize] = None;
                    known_type[cv as usize] = 0;
                }
            }
            if !dirty_tmps.is_empty() {
                for t in dirty_tmps.drain(..) {
                    tmp_type[t as usize] = 0;
                }
            }
        };
    }

    let mut i = 0;
    while i < n {
        let is_const_expr = !in_const_expr.is_empty() && in_const_expr[i];
        if targets[i] || is_const_expr {
            clear_all!();
        }
        if is_const_expr {
            i += 1;
            continue;
        }
        let opcode = c.ops[i].opcode;
        if opcode == op::NOP {
            i += 1;
            continue;
        }
        let has_op_data = i + 1 < n && c.ops[i + 1].opcode == op::OP_DATA;
        let step = if has_op_data { 2 } else { 1 };

        // 1. Apply known facts to pure consumers.
        match opcode {
            op::TYPE_CHECK => {
                let mask = c.ops[i].extended_value;
                if c.ops[i].op1_type == IS_CV && mask != (1 << ty::RESOURCE) {
                    let cv = c.ops[i].op1 as usize;
                    if cv < nvars && !escaped[cv] {
                        if let Some(lit) = known_const[cv] {
                            c.ops[i].op1_type = IS_CONST;
                            c.ops[i].op1 = lit;
                            changed = true;
                        } else {
                            let kt = known_type[cv];
                            if kt != 0 && (kt & (1 << ty::RESOURCE)) == 0 {
                                let always_true = (kt & !mask) == 0;
                                let always_false = (kt & mask) == 0;
                                if always_true || always_false {
                                    let lit = add_literal(&mut c.literals, Value::Bool(always_true));
                                    c.ops[i].opcode = op::QM_ASSIGN;
                                    c.ops[i].op1_type = IS_CONST;
                                    c.ops[i].op1 = lit;
                                    c.ops[i].op2_type = IS_UNUSED;
                                    c.ops[i].op2 = 0;
                                    c.ops[i].extended_value = 0;
                                    changed = true;
                                }
                            }
                        }
                    }
                }
            }
            op::ISSET_ISEMPTY_CV => {
                if c.ops[i].op1_type == IS_CV {
                    let cv = c.ops[i].op1 as usize;
                    if cv < nvars && !escaped[cv] {
                        let empty = c.ops[i].extended_value & 1 != 0;
                        let folded = if let Some(lit) = known_const[cv] {
                            c.literals.get(lit as usize).and_then(|v| {
                                if empty {
                                    const_truthy(v).map(|t| !t)
                                } else {
                                    Some(!v.is_null())
                                }
                            })
                        } else if !empty {
                            let kt = known_type[cv];
                            if kt != 0 && (kt & (1 << ty::NULL)) == 0 {
                                Some(true)
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        if let Some(res) = folded {
                            let lit = add_literal(&mut c.literals, Value::Bool(res));
                            c.ops[i].opcode = op::QM_ASSIGN;
                            c.ops[i].op1_type = IS_CONST;
                            c.ops[i].op1 = lit;
                            c.ops[i].op2_type = IS_UNUSED;
                            c.ops[i].op2 = 0;
                            c.ops[i].extended_value = 0;
                            changed = true;
                        }
                    }
                }
            }
            op::IS_IDENTICAL | op::IS_NOT_IDENTICAL => {
                if c.ops[i].op1_type == IS_CV {
                    let cv = c.ops[i].op1 as usize;
                    if cv < nvars && !escaped[cv] {
                        if let Some(lit) = known_const[cv] {
                            c.ops[i].op1_type = IS_CONST;
                            c.ops[i].op1 = lit;
                            changed = true;
                        }
                    }
                }
                if c.ops[i].op2_type == IS_CV {
                    let cv = c.ops[i].op2 as usize;
                    if cv < nvars && !escaped[cv] {
                        if let Some(lit) = known_const[cv] {
                            c.ops[i].op2_type = IS_CONST;
                            c.ops[i].op2 = lit;
                            changed = true;
                        }
                    }
                }
            }
            op::JMPZ | op::JMPNZ | op::BOOL | op::BOOL_NOT | op::STRLEN => {
                if c.ops[i].op1_type == IS_CV {
                    let cv = c.ops[i].op1 as usize;
                    if cv < nvars && !escaped[cv] {
                        if let Some(lit) = known_const[cv] {
                            c.ops[i].op1_type = IS_CONST;
                            c.ops[i].op1 = lit;
                            changed = true;
                        }
                    }
                }
            }
            _ => {}
        }

        // 2. Update block-local facts after executing `c.ops[i]`.
        let cur_op = c.ops[i].opcode;
        let res_type = c.ops[i].result_type;
        let res_slot = c.ops[i].result as usize;
        macro_rules! set_tmp {
            ($mask:expr) => {
                let m = $mask;
                if res_type == IS_TMP_VAR && res_slot < tmp_type.len() {
                    if m != 0 && tmp_type[res_slot] == 0 {
                        dirty_tmps.push(res_slot as u32);
                    }
                    tmp_type[res_slot] = m;
                }
            };
        }

        match cur_op {
            op::ASSIGN => {
                if c.ops[i].op1_type == IS_CV {
                    let cv = c.ops[i].op1 as usize;
                    if cv < nvars {
                        let (rhs_type, rhs_const) = if escaped[cv] {
                            (0, None)
                        } else {
                            match c.ops[i].op2_type {
                                IS_CONST => {
                                    let lit = c.ops[i].op2;
                                    match c.literals.get(lit as usize) {
                                        Some(v) => (
                                            1 << v.ty(),
                                            is_propagatable_scalar(v).then_some(lit),
                                        ),
                                        None => (0, None),
                                    }
                                }
                                IS_TMP_VAR => {
                                    let t = c.ops[i].op2 as usize;
                                    (tmp_type.get(t).copied().unwrap_or(0), None)
                                }
                                IS_CV => {
                                    let src = c.ops[i].op2 as usize;
                                    if src < nvars && !escaped[src] {
                                        (known_type[src], known_const[src])
                                    } else {
                                        (0, None)
                                    }
                                }
                                _ => (0, None),
                            }
                        };
                        // Overwriting a CV that might hold an object/array can
                        // trigger `__destruct`, which may mutate other state.
                        let safe_overwrite = !escaped[cv]
                            && known_type[cv] != 0
                            && (known_type[cv] & !SCALAR_TYPE_MASK) == 0;
                        if !safe_overwrite {
                            clear_all!();
                        }
                        if !escaped[cv] {
                            if (rhs_type != 0 || rhs_const.is_some())
                                && known_type[cv] == 0
                                && known_const[cv].is_none()
                            {
                                dirty_cvs.push(cv as u32);
                            }
                            known_type[cv] = rhs_type;
                            known_const[cv] = rhs_const;
                        }
                    } else {
                        clear_all!();
                    }
                } else {
                    clear_all!();
                }
            }
            op::UNSET_CV => {
                if c.ops[i].op1_type == IS_CV {
                    let cv = c.ops[i].op1 as usize;
                    let safe = cv < nvars
                        && !escaped[cv]
                        && known_type[cv] != 0
                        && (known_type[cv] & !SCALAR_TYPE_MASK) == 0;
                    if !safe {
                        clear_all!();
                    } else {
                        known_const[cv] = None;
                        known_type[cv] = 0;
                    }
                } else {
                    clear_all!();
                }
            }
            op::INIT_ARRAY | op::ADD_ARRAY_ELEMENT => {
                set_tmp!(1 << ty::ARRAY);
            }
            op::QM_ASSIGN => {
                let mask = if c.ops[i].op1_type == IS_CONST {
                    c.literals
                        .get(c.ops[i].op1 as usize)
                        .map_or(0, |v| 1 << v.ty())
                } else if c.ops[i].op1_type == IS_CV {
                    let cv = c.ops[i].op1 as usize;
                    if cv < nvars && !escaped[cv] {
                        known_type[cv]
                    } else {
                        0
                    }
                } else if c.ops[i].op1_type == IS_TMP_VAR {
                    tmp_type.get(c.ops[i].op1 as usize).copied().unwrap_or(0)
                } else {
                    0
                };
                set_tmp!(mask);
            }
            op::IS_IDENTICAL
            | op::IS_NOT_IDENTICAL
            | op::TYPE_CHECK
            | op::BOOL
            | op::BOOL_NOT
            | op::ISSET_ISEMPTY_CV
            | op::INSTANCEOF => {
                set_tmp!(BOOL_TYPE_MASK);
            }
            op::STRLEN => {
                let known_str = match c.ops[i].op1_type {
                    IS_CONST => c
                        .literals
                        .get(c.ops[i].op1 as usize)
                        .is_some_and(|v| v.ty() == ty::STRING),
                    IS_CV => {
                        let cv = c.ops[i].op1 as usize;
                        cv < nvars && !escaped[cv] && known_type[cv] == (1 << ty::STRING)
                    }
                    IS_TMP_VAR => {
                        tmp_type.get(c.ops[i].op1 as usize).copied() == Some(1 << ty::STRING)
                    }
                    _ => false,
                };
                if known_str {
                    set_tmp!(1 << ty::LONG);
                } else {
                    clear_all!();
                }
            }
            op::RECV | op::RECV_INIT | op::RECV_VARIADIC => {
                // Parameter receives at function entry do not invalidate
                // anything already known; typed params stay conservative
                // (coercion/strictness can vary).
            }
            op::JMP
            | op::JMPZ
            | op::JMPNZ
            | op::JMPZ_EX
            | op::JMPNZ_EX
            | op::JMP_SET
            | op::COALESCE
            | op::JMP_NULL
            | op::JMP_FRAMELESS
            | op::SWITCH_LONG
            | op::SWITCH_STRING
            | op::MATCH
            | op::RETURN
            | op::RETURN_BY_REF
            | op::GENERATOR_RETURN
            | op::FAST_CALL
            | op::FAST_RET => {
                clear_all!();
            }
            _ => {
                // Conservatively clear on any op that may invoke user code,
                // throw, or mutate state indirectly.
                clear_all!();
            }
        }
        i += step;
    }

    changed
}

/// Pass 4 + Pass 16 (`optimize_func_calls.c::zend_try_inline_call`): inline
/// calls to unconditional same-script user functions that only `RECV*` and
/// `RETURN <literal>`.
fn pass4_inline_literal_calls(c: &mut ZendCompile, inlines: &[InlineFunc]) -> bool {
    if inlines.is_empty() || c.ops.len() < 2 {
        return false;
    }
    struct CallFrame {
        init_idx: usize,
        func: Option<usize>,
        sends: Vec<usize>,
        sent: u32,
        try_inline: bool,
    }
    let targets = compute_targets(c);
    let mut stack: Vec<CallFrame> = Vec::new();
    let mut changed = false;
    let n = c.ops.len();
    for i in 0..n {
        let opcode = c.ops[i].opcode;
        match opcode {
            op::INIT_FCALL | op::INIT_FCALL_BY_NAME => {
                let func = if c.ops[i].op2_type == IS_CONST {
                    c.literals
                        .get(c.ops[i].op2 as usize)
                        .and_then(Value::as_str)
                        .and_then(|s| {
                            inlines
                                .iter()
                                .position(|f| f.lc.as_bytes().eq_ignore_ascii_case(s.as_bytes()))
                        })
                } else {
                    None
                };
                stack.push(CallFrame {
                    init_idx: i,
                    func,
                    sends: Vec::new(),
                    sent: 0,
                    try_inline: func.is_some(),
                });
            }
            op::INIT_NS_FCALL_BY_NAME
            | op::INIT_METHOD_CALL
            | op::INIT_STATIC_METHOD_CALL
            | op::INIT_DYNAMIC_CALL
            | op::INIT_USER_CALL
            | op::INIT_PARENT_PROPERTY_HOOK_CALL
            | op::NEW => {
                stack.push(CallFrame {
                    init_idx: i,
                    func: None,
                    sends: Vec::new(),
                    sent: 0,
                    try_inline: false,
                });
            }
            op::SEND_VAL | op::SEND_VAL_EX => {
                if let Some(top) = stack.last_mut() {
                    if c.ops[i].op2_type == IS_CONST
                        || !matches!(c.ops[i].op1_type, IS_CONST | IS_TMP_VAR)
                    {
                        top.try_inline = false;
                    } else {
                        top.sends.push(i);
                        top.sent = top.sent.saturating_add(1);
                    }
                }
            }
            op::SEND_VAR
            | op::SEND_VAR_EX
            | op::SEND_VAR_NO_REF
            | op::SEND_VAR_NO_REF_EX
            | op::SEND_REF
            | op::SEND_UNPACK
            | op::SEND_ARRAY
            | op::SEND_USER
            | op::CHECK_FUNC_ARG
            | op::SEND_FUNC_ARG
            | op::SEND_PLACEHOLDER => {
                if let Some(top) = stack.last_mut() {
                    top.try_inline = false;
                }
            }
            op::CALLABLE_CONVERT | op::CALLABLE_CONVERT_PARTIAL => {
                stack.pop();
            }
            op::DO_UCALL | op::DO_FCALL | op::DO_FCALL_BY_NAME | op::DO_ICALL => {
                let Some(frame) = stack.pop() else {
                    continue;
                };
                if !matches!(opcode, op::DO_UCALL | op::DO_FCALL | op::DO_FCALL_BY_NAME)
                    || !frame.try_inline
                {
                    continue;
                }
                let Some(idx) = frame.func else {
                    continue;
                };
                let inf = &inlines[idx];
                let res_used = c.ops[i].result_type != IS_UNUSED;
                if frame.sent < inf.min_sent || (!res_used && inf.no_discard) {
                    continue;
                }
                if (frame.init_idx + 1..=i).any(|k| targets[k]) {
                    continue;
                }
                make_nop(&mut c.ops[frame.init_idx]);
                for &si in &frame.sends {
                    if c.ops[si].op1_type == IS_CONST {
                        make_nop(&mut c.ops[si]);
                    } else {
                        let o = &mut c.ops[si];
                        o.opcode = op::FREE;
                        o.op2 = 0;
                        o.op2_type = IS_UNUSED;
                        o.result = 0;
                        o.result_type = IS_UNUSED;
                        o.extended_value = 0;
                    }
                }
                if res_used {
                    let lit = add_literal(&mut c.literals, inf.val.clone());
                    let o = &mut c.ops[i];
                    o.opcode = op::QM_ASSIGN;
                    o.op1 = lit;
                    o.op1_type = IS_CONST;
                    o.op2 = 0;
                    o.op2_type = IS_UNUSED;
                    o.extended_value = 0;
                } else {
                    make_nop(&mut c.ops[i]);
                }
                changed = true;
            }
            _ => {}
        }
    }
    changed
}

/// Runs the enabled `opcache.optimization_level` passes on `c` before
/// `pass_two`.
pub(crate) fn optimize(c: &mut ZendCompile, level: u32, inlines: &[InlineFunc]) {
    if level == 0 || c.ops.is_empty() {
        return;
    }
    let do_inline = !inlines.is_empty() && level & PASS_4 != 0 && level & PASS_16 != 0;
    for _round in 0..4 {
        let mut changed = false;
        if do_inline {
            changed |= pass4_inline_literal_calls(c, inlines);
        }
        if level & PASS_1 != 0 {
            changed |= pass1(c);
        }
        if level & PASS_6 != 0 {
            changed |= pass6_block_dfa(c);
        }
        if level & PASS_3 != 0 {
            changed |= pass3(c);
        }
        if level & PASS_5 != 0 {
            changed |= pass5_unreachable(c);
        }
        nop_removal(c);
        if !changed {
            break;
        }
    }
    // Check one final `IS_VAR`? No — `IS_VAR` is untouched above.
    let _ = IS_VAR;
}
