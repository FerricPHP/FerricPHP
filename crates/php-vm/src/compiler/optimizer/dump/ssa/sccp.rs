// Derived from php-src Zend/Optimizer/sccp.c, Zend/Optimizer/scdf.c. Similarity metric to original: 23%
//   sccp.c: Copyright © The PHP Group and Contributors. Authors: Nikita Popov <nikic@php.net>, Dmitry Stogov <dmitry@php.net>
//   scdf.c: Copyright © The PHP Group and Contributors. Authors: Nikita Popov <nikic@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Pass 8 of the DFA pass, `sccp_optimize_op_array`, on the SSA form of
//! [`super`]: the lattice of values (`TOP`, a constant, a partial array or
//! object, `BOT`) solved over the blocks and edges as `scdf_solve` visits
//! them, then the removal of what that makes dead (`try_remove_definition`,
//! walked backwards as `replace_constant_operands` does).
//!
//! The heuristic pass 8 before the DFA pass has already put constants in
//! the operands that take them, so this keeps the rules that decide what a
//! definition removes: assignments to array elements and to properties of
//! a `new` object nothing else sees, array literals, `QM_ASSIGN` and the
//! copies like it. Every other instruction makes what it defines `BOT`, as
//! `sccp_visit_instr` does for one it has no rule for, and every successor
//! of a block is feasible.

use super::dce::{may_throw, rename_uses};
use super::{class_chain, class_entry, Cfg, ClassEnt, Func, Info, Ssa, SsaOp};
use crate::class::cflags;
use crate::compiler::optimizer::dump::model::{ZLine, Z};
use crate::compiler::optimizer::dump::zopt::{fold_bin_zop, same_constant};
use php_runtime::convert::{dval_to_lval_silent, is_long_compatible};
use php_runtime::{ArrayKey, Kind, Value, ZArray, ZStr};
use std::collections::BTreeSet;

/// A value of the lattice (`ctx->values[var]`).
#[derive(Clone, Debug)]
enum Val {
    /// `TOP`: not seen yet.
    Top,
    /// `BOT`: not known.
    Bot,
    Known(Value),
    /// `PARTIAL_ARRAY`: an array with at least these elements (one holding
    /// a partial value is left out).
    Arr(ZArray),
    /// `PARTIAL_OBJECT`: an object with at least these properties.
    Obj(ZArray),
}

impl Val {
    fn is_bot(&self) -> bool {
        matches!(self, Val::Bot)
    }

    fn is_top(&self) -> bool {
        matches!(self, Val::Top)
    }

    fn is_partial(&self) -> bool {
        matches!(self, Val::Arr(_) | Val::Obj(_))
    }

    /// `value_known`.
    fn known(&self) -> bool {
        !self.is_top() && !self.is_bot()
    }

    /// `Z_TYPE_P(zv) == IS_NULL` (or `IS_FALSE`).
    fn is_null(&self) -> bool {
        matches!(self, Val::Known(v) if v.is_null())
    }

    fn is_false(&self) -> bool {
        matches!(self, Val::Known(v) if matches!(v.kind(), Kind::Bool(false)))
    }
}

fn is_top(v: Option<&Val>) -> bool {
    v.is_some_and(Val::is_top)
}

fn is_bot(v: Option<&Val>) -> bool {
    v.is_some_and(Val::is_bot)
}

/// `ZEND_ARRAY_ELEMENT_REF` in the printed `extended_value`.
fn by_ref(l: &ZLine) -> bool {
    l.ext.contains("(ref)")
}

/// The integer key a constant names in `fetch_array_elem`,
/// `ct_eval_add_array_elem` and `ct_eval_del_array_elem` (`null` is the
/// callers' to handle); `None`: `FAILURE`.
fn dim_key(k: &Value) -> Option<ArrayKey> {
    match k.kind() {
        Kind::Bool(b) => Some(ArrayKey::Int(i64::from(*b))),
        Kind::Int(i) => Some(ArrayKey::Int(*i)),
        Kind::Float(d) => {
            let l = dval_to_lval_silent(*d);
            is_long_compatible(*d, l).then_some(ArrayKey::Int(l))
        }
        Kind::Str(s) => Some(ArrayKey::from_zstr(s)),
        _ => None,
    }
}

/// The property a constant names (`fetch_obj_prop`, `zend_symtable_*`).
fn prop_key(k: &Val) -> Option<ArrayKey> {
    match k {
        Val::Known(v) => v.as_str().map(ArrayKey::from_zstr),
        _ => None,
    }
}

/// Stores `v` under `key` (appends it when `None`); a partial value leaves
/// the element unknown. `false` when the next index is taken.
fn put(arr: &mut ZArray, key: Option<ArrayKey>, v: &Val) -> bool {
    let h = arr.make_mut();
    let (value, partial) = match v {
        Val::Known(x) => (x.clone(), false),
        _ => (Value::Null, true),
    };
    let key = if let Some(k) = key {
        h.insert(k.clone(), value);
        k
    } else {
        if h.push(value).is_err() {
            return false;
        }
        ArrayKey::Int(h.next_free_element().wrapping_sub(1))
    };
    if partial {
        h.remove(&key);
    }
    true
}

/// `ct_eval_add_array_elem` on the array `arr`.
fn add_array_elem(arr: &mut ZArray, value: &Val, key: Option<&Val>) -> bool {
    let key = match key {
        None => None,
        Some(Val::Known(k)) if k.is_null() => return false,
        Some(Val::Known(k)) => match dim_key(k) {
            Some(k) => Some(k),
            None => return false,
        },
        Some(_) => return false,
    };
    put(arr, key, value)
}

/// `ct_eval_del_array_elem` on the partial array `arr`.
fn del_array_elem(arr: &mut ZArray, key: &Val) -> bool {
    let k = match key {
        Val::Known(k) if k.is_null() => ArrayKey::Str(ZStr::empty()),
        Val::Known(k) => match dim_key(k) {
            Some(k) => k,
            None => return false,
        },
        _ => return false,
    };
    arr.make_mut().remove(&k);
    true
}

/// The table of an array or partial array, and whether it is partial.
fn array_of(v: &Val) -> Option<(ZArray, bool)> {
    match v {
        Val::Arr(a) => Some((a.clone(), true)),
        Val::Known(x) => x.as_array().map(|a| (a.clone(), false)),
        _ => None,
    }
}

/// `ct_eval_add_array_elem` on an array or partial array; one holding a
/// partial value is partial. `None`: `FAILURE`.
fn with_elem(arr: (ZArray, bool), value: &Val, key: Option<&Val>) -> Option<Val> {
    let (mut a, partial) = arr;
    add_array_elem(&mut a, value, key).then(|| {
        if partial || value.is_partial() {
            Val::Arr(a)
        } else {
            Val::Known(Value::Array(a))
        }
    })
}

/// `ct_eval_assign_dim`: `result[key] = value`. Only null becomes an
/// array (`false` is deprecated at run time).
fn assign_dim(result: &Val, value: &Val, key: Option<&Val>) -> Option<Val> {
    let arr = if result.is_null() {
        (ZArray::default(), false)
    } else {
        array_of(result)?
    };
    with_elem(arr, value, key)
}

/// `ct_eval_assign_obj`: `result->key = value`.
fn assign_obj(result: &Val, value: &Val, key: &Val) -> Option<Val> {
    let mut o = match result {
        Val::Obj(o) => o.clone(),
        _ if result.is_null() || result.is_false() => ZArray::default(),
        _ => return None,
    };
    put(&mut o, Some(prop_key(key)?), value).then_some(Val::Obj(o))
}

/// `ct_eval_del_obj_prop` on the partial object `obj`.
fn del_obj_prop(obj: &mut ZArray, key: &Val) -> bool {
    match prop_key(key) {
        Some(k) => {
            obj.make_mut().remove(&k);
            true
        }
        None => false,
    }
}

/// `ct_eval_fetch_obj`: a property of a partial object that is known.
fn fetch_obj(obj: &Val, key: &Val) -> Option<Value> {
    match (obj, prop_key(key)) {
        (Val::Obj(o), Some(k)) => o.get(&k).cloned(),
        _ => None,
    }
}

/// `ct_eval_incdec` of the `*_INC_OBJ` / `*_DEC_OBJ` ops.
#[allow(clippy::cast_precision_loss)] // `increment_function` overflows to a double the same way.
fn incdec(op: &str, v: &Value) -> Option<Value> {
    let inc = matches!(op, "PRE_INC_OBJ" | "POST_INC_OBJ");
    match v.kind() {
        Kind::Int(n) => Some(if inc {
            n.checked_add(1)
                .map_or(Value::Float(*n as f64 + 1.0), Value::Int)
        } else {
            n.checked_sub(1)
                .map_or(Value::Float(*n as f64 - 1.0), Value::Int)
        }),
        Kind::Float(d) => Some(Value::Float(if inc { d + 1.0 } else { d - 1.0 })),
        // Decrementing null is deprecated at run time.
        Kind::Null if inc => Some(Value::Int(1)),
        _ => None,
    }
}

/// `join_hash_tables`: the elements both hold alike.
fn join_tables(a: &ZArray, b: &ZArray) -> ZArray {
    let mut out = ZArray::default();
    for (k, v1) in a {
        if b.get(k).is_some_and(|v2| same_constant(v1, v2)) {
            out.make_mut().insert(k.clone(), v1.clone());
        }
    }
    out
}

/// `join_partial_arrays`.
fn join_partial_arrays(a: &Val, b: &Val) -> Option<Val> {
    let table = |v: &Val| match v {
        Val::Arr(x) => Some(x.clone()),
        Val::Known(x) => x.as_array().cloned(),
        _ => None,
    };
    Some(Val::Arr(join_tables(&table(a)?, &table(b)?)))
}

/// `join_phi_values`.
fn join_phi_values(a: &mut Val, b: &Val, escape: bool) {
    if a.is_bot() || b.is_top() {
        return;
    }
    if a.is_top() {
        *a = b.clone();
        return;
    }
    if b.is_bot() {
        *a = Val::Bot;
        return;
    }
    let joined = match (&*a, b) {
        (Val::Arr(_), _) | (_, Val::Arr(_)) => join_partial_arrays(a, b),
        (Val::Obj(x), Val::Obj(y)) if !escape => Some(Val::Obj(join_tables(x, y))),
        (Val::Obj(_), _) | (_, Val::Obj(_)) => None,
        (Val::Known(x), Val::Known(y)) if same_constant(x, y) => return,
        _ => join_partial_arrays(a, b),
    };
    *a = joined.unwrap_or(Val::Bot);
}

/// Where an SSA variable's phi is: block, and its index there.
type PhiAt = Option<(usize, usize)>;

/// `sccp_ctx` with the `scdf_ctx` it extends.
struct Solver<'a, 'f, 'r> {
    f: &'a Func<'f, 'r>,
    lines: &'a [ZLine],
    cfg: &'a Cfg,
    ssa: &'a Ssa,
    vars: &'a [Info],
    vals: Vec<Val>,
    /// The oplines using each variable (`FOREACH_USE`).
    op_uses: Vec<Vec<usize>>,
    /// The phis using each variable (`FOREACH_PHI_USE`), by their variable.
    phi_uses: Vec<Vec<u32>>,
    phi_at: Vec<PhiAt>,
    instr_work: BTreeSet<usize>,
    phi_work: BTreeSet<u32>,
    block_work: BTreeSet<usize>,
    executable: Vec<bool>,
    /// By block, by predecessor index.
    feasible: Vec<Vec<bool>>,
}

impl Solver<'_, '_, '_> {
    /// `set_value`: lowers `var` to `new`, never raising it.
    fn set(&mut self, var: Option<u32>, new: &Val) {
        let Some(v) = var else {
            return;
        };
        let Some(cur) = self.vals.get(v as usize) else {
            return;
        };
        if cur.is_bot() || new.is_top() {
            return;
        }
        let replace = if cur.is_top() || new.is_bot() {
            true
        } else {
            // A partial value is always replaced, as a join may have
            // changed it, unless it holds as many elements.
            match (cur, new) {
                (Val::Arr(c), Val::Arr(n)) | (Val::Obj(c), Val::Obj(n)) => c.len() != n.len(),
                (_, Val::Arr(_) | Val::Obj(_)) => true,
                _ => false,
            }
        };
        if replace {
            self.vals[v as usize] = new.clone();
            self.add_uses(v);
        }
    }

    fn bot(&mut self, var: Option<u32>) {
        self.set(var, &Val::Bot);
    }

    /// `scdf_add_to_worklist`.
    fn add_uses(&mut self, v: u32) {
        if let Some(us) = self.op_uses.get(v as usize) {
            self.instr_work.extend(us.iter().copied());
        }
        if let Some(us) = self.phi_uses.get(v as usize) {
            self.phi_work.extend(us.iter().copied());
        }
    }

    /// `get_op1_value` / `get_op2_value`.
    fn operand(&self, z: &Z, u: Option<u32>) -> Option<Val> {
        match z {
            Z::Const(v) => Some(Val::Known(v.clone())),
            _ => u.map(|u| self.vals.get(u as usize).cloned().unwrap_or(Val::Bot)),
        }
    }

    fn no_esc(&self, v: Option<u32>) -> bool {
        v.and_then(|v| self.vars.get(v as usize))
            .is_some_and(|i| i.no_esc)
    }

    fn ty(&self, v: Option<u32>) -> u32 {
        v.and_then(|v| self.vars.get(v as usize))
            .map_or(super::t::UNKNOWN | super::t::REF, |i| i.ty)
    }

    /// The edge `from` → `to` (`scdf_edge`: the first predecessor slot).
    fn edge(&self, from: usize, to: usize) -> Option<usize> {
        self.cfg.blocks[to].preds.iter().position(|&p| p == from)
    }

    fn edge_feasible(&self, from: usize, to: usize) -> bool {
        self.edge(from, to)
            .is_some_and(|i| self.feasible[to].get(i).copied().unwrap_or(false))
    }

    /// `scdf_mark_edge_feasible`.
    fn mark_edge(&mut self, from: usize, to: usize) {
        let Some(i) = self.edge(from, to) else {
            return;
        };
        if self.feasible[to][i] {
            return;
        }
        self.feasible[to][i] = true;
        if self.executable[to] {
            for j in 0..self.ssa.phis[to].len() {
                let v = self.ssa.phis[to][j].ssa;
                self.phi_work.remove(&v);
                self.visit_phi(to, j);
            }
        } else {
            self.block_work.insert(to);
        }
    }

    /// The successors of block `b` are all feasible: the branch is not
    /// worked out (`sccp_mark_feasible_successors` on an unknown operand).
    fn mark_successors(&mut self, b: usize) {
        let cfg = self.cfg;
        for &s in &cfg.blocks[b].succ {
            self.mark_edge(b, s);
        }
    }

    /// `sccp_visit_phi`.
    fn visit_phi(&mut self, b: usize, j: usize) {
        let ssa = self.ssa;
        let p = &ssa.phis[b][j];
        if self.vals.get(p.ssa as usize).is_none_or(Val::is_bot) {
            return;
        }
        let escape = !self.no_esc(Some(p.ssa));
        let mut result = Val::Top;
        if let Some(from) = p.pi {
            if self.edge_feasible(from, b) {
                if let Some(Some(s)) = p.sources.first() {
                    join_phi_values(&mut result, &self.vals[*s as usize], escape);
                }
            }
        } else {
            for (i, &pred) in self.cfg.blocks[b].preds.iter().enumerate() {
                if !self.edge_feasible(pred, b) {
                    continue;
                }
                if let Some(Some(s)) = p.sources.get(i) {
                    join_phi_values(&mut result, &self.vals[*s as usize], escape);
                }
            }
        }
        let v = p.ssa;
        self.set(Some(v), &result);
    }

    /// `scdf_solve`.
    fn solve(&mut self) {
        while !self.instr_work.is_empty()
            || !self.phi_work.is_empty()
            || !self.block_work.is_empty()
        {
            while let Some(v) = self.phi_work.pop_first() {
                if let Some((b, j)) = self.phi_at.get(v as usize).copied().flatten() {
                    if self.executable[b] {
                        self.visit_phi(b, j);
                    }
                }
            }
            while let Some(i) = self.instr_work.pop_first() {
                let b = self.cfg.block_of[i];
                if self.executable[b] {
                    let k = if self.lines[i].op == "OP_DATA" && i > 0 {
                        i - 1
                    } else {
                        i
                    };
                    self.visit_instr(k);
                    // The edges out of the block are feasible already.
                }
            }
            while let Some(b) = self.block_work.pop_first() {
                self.executable[b] = true;
                for j in 0..self.ssa.phis[b].len() {
                    let v = self.ssa.phis[b][j].ssa;
                    self.phi_work.remove(&v);
                    self.visit_phi(b, j);
                }
                let (start, len) = (self.cfg.blocks[b].start, self.cfg.blocks[b].len);
                for j in start..start + len {
                    self.instr_work.remove(&j);
                    if self.lines[j].op != "OP_DATA" {
                        self.visit_instr(j);
                    }
                }
                self.mark_successors(b);
            }
        }
    }

    /// `sccp_visit_instr`.
    fn visit_instr(&mut self, k: usize) {
        let lines = self.lines;
        let (l, op) = (&lines[k], self.ssa.ops[k]);
        let op1 = self.operand(&l.op1, op.op1_use);
        let op2 = self.operand(&l.op2, op.op2_use);
        match l.op {
            "ASSIGN" => {
                // The value of op1 is overwritten, unless it may be a
                // reference (of a type the result then has too).
                if is_bot(op1.as_ref()) && self.ty(op.op1_use) & super::t::REF != 0 {
                    self.bot(op.op1_def);
                    self.bot(op.result_def);
                } else if let Some(v) = op2 {
                    self.set(op.op1_def, &v);
                    self.set(op.result_def, &v);
                }
            }
            "ASSIGN_DIM" => self.visit_assign_dim(k, op1, op2.as_ref()),
            "ASSIGN_OBJ" => self.visit_assign_obj(k, op1, op2),
            "INIT_ARRAY" | "ADD_ARRAY_ELEMENT" => {
                self.visit_array_elem(k, op1.as_ref(), op2.as_ref());
            }
            "NEW" => {
                if op.result_def.is_some() && self.no_esc(op.result_def) {
                    self.set(op.result_def, &Val::Obj(ZArray::default()));
                } else {
                    self.bot(op.result_def);
                }
            }
            _ => self.visit_generic(k, op1, op2.as_ref()),
        }
    }

    /// The rules of `sccp_visit_instr` after its check for a `BOT` operand.
    fn visit_generic(&mut self, k: usize, op1: Option<Val>, op2: Option<&Val>) {
        let (l, op) = (&self.lines[k], self.ssa.ops[k]);
        if is_bot(op1.as_ref()) || is_bot(op2) {
            self.bot(op.result_def);
            self.bot(op.op1_def);
            self.bot(op.op2_def);
            return;
        }
        match l.op {
            "QM_ASSIGN" | "JMP_SET" | "COALESCE" | "COPY_TMP" => {
                if let Some(v) = op1 {
                    self.set(op.result_def, &v);
                }
            }
            "ASSIGN_OBJ_OP" => self.visit_assign_obj_op(k, op1.as_ref(), op2),
            "PRE_INC_OBJ" | "PRE_DEC_OBJ" | "POST_INC_OBJ" | "POST_DEC_OBJ" => {
                self.visit_incdec_obj(k, op1.as_ref(), op2);
            }
            _ => {
                self.bot(op.result_def);
                self.bot(op.op1_def);
                self.bot(op.op2_def);
            }
        }
    }

    /// The value of the `OP_DATA` after opline `k`.
    fn op_data(&self, k: usize) -> Val {
        match self.lines.get(k + 1) {
            Some(d) if d.op == "OP_DATA" => self
                .operand(&d.op1, self.ssa.ops[k + 1].op1_use)
                .unwrap_or(Val::Bot),
            _ => Val::Bot,
        }
    }

    fn visit_assign_dim(&mut self, k: usize, op1: Option<Val>, op2: Option<&Val>) {
        let op = self.ssa.ops[k];
        let data = self.op_data(k);
        // An undefined `$a` of `$a[$b] = $c` is null, with no warning.
        let op1 = if self.ty(op.op1_use) & super::t::ANY == 0 {
            Val::Known(Value::Null)
        } else {
            op1.unwrap_or(Val::Bot)
        };
        if op1.is_bot() {
            self.bot(op.result_def);
            self.bot(op.op1_def);
            return;
        }
        if op1.is_top() || data.is_top() || is_top(op2) {
            return;
        }
        if is_bot(op2) {
            // An update of an unknown index.
            self.bot(op.result_def);
            if op.op1_def.is_some() {
                self.set(op.op1_def, &Val::Arr(ZArray::default()));
            } else {
                self.bot(op.op1_def);
            }
            return;
        }
        if data.is_bot() {
            self.bot(op.result_def);
            let table = if op1.is_null() || op1.is_false() {
                Some(ZArray::default())
            } else {
                array_of(&op1).map(|(a, _)| a)
            };
            match table {
                Some(mut a) if op.op1_def.is_some() => match op2 {
                    // The next element of a partial array is unknown: it is
                    // skipped.
                    None => self.set(op.op1_def, &Val::Arr(a)),
                    Some(key) if del_array_elem(&mut a, key) => {
                        self.set(op.op1_def, &Val::Arr(a));
                    }
                    Some(_) => self.bot(op.op1_def),
                },
                _ => self.bot(op.op1_def),
            }
            return;
        }
        if op2.is_none() && matches!(op1, Val::Arr(_)) {
            self.set(op.result_def, &data);
            self.set(op.op1_def, &op1);
        } else if let Some(zv) = assign_dim(&op1, &data, op2) {
            self.set(op.result_def, &data);
            self.set(op.op1_def, &zv);
        } else {
            self.bot(op.result_def);
            self.bot(op.op1_def);
        }
    }

    /// The class of the object `op1` of opline `k` holds allows dynamic
    /// properties and declares no typed one (`ZEND_ACC_HAS_TYPE_HINTS`).
    fn plain_dynamic_class(&self, k: usize) -> bool {
        let Some(ce) = self
            .ssa
            .ops
            .get(k)
            .and_then(|op| op.op1_use)
            .and_then(|u| self.vars.get(u as usize))
            .and_then(|i| i.ce.as_ref())
        else {
            return false;
        };
        match class_entry(self.f, &ce.name) {
            Some(ClassEnt::Internal(c)) => c.allow_dynamic,
            Some(ClassEnt::User(d)) => {
                let chain = class_chain(self.f.res, &d);
                // A parent the script does not declare is not known here.
                chain.last().is_some_and(|c| c.parent.is_none())
                    && chain.iter().any(|c| c.flags & cflags::ALLOW_DYNAMIC != 0)
                    && chain.iter().all(|c| c.props.iter().all(|p| p.ty.is_none()))
            }
            None => false,
        }
    }

    fn visit_assign_obj(&mut self, k: usize, op1: Option<Val>, op2: Option<Val>) {
        let op = self.ssa.ops[k];
        if op.op1_def.is_none() || !self.no_esc(op.op1_def) {
            self.bot(op.result_def);
            self.bot(op.op1_def);
            return;
        }
        let data = self.op_data(k);
        // Typed properties would need their errors and conversions.
        let op1 = op1.unwrap_or(Val::Bot);
        if !self.plain_dynamic_class(k) || op1.is_bot() {
            self.bot(op.result_def);
            self.bot(op.op1_def);
            return;
        }
        let op2 = op2.unwrap_or(Val::Bot);
        if op1.is_top() || data.is_top() || op2.is_top() {
            return;
        }
        if op2.is_bot() {
            // An update of an unknown property.
            self.bot(op.result_def);
            self.set(op.op1_def, &Val::Obj(ZArray::default()));
            return;
        }
        if data.is_bot() {
            self.bot(op.result_def);
            let table = match &op1 {
                Val::Obj(o) => Some(o.clone()),
                _ if op1.is_null() || op1.is_false() => Some(ZArray::default()),
                _ => None,
            };
            match table {
                Some(mut o) => {
                    if del_obj_prop(&mut o, &op2) {
                        self.set(op.op1_def, &Val::Obj(o));
                    } else {
                        self.bot(op.op1_def);
                    }
                }
                None => self.bot(op.op1_def),
            }
            return;
        }
        if let Some(zv) = assign_obj(&op1, &data, &op2) {
            self.set(op.result_def, &data);
            self.set(op.op1_def, &zv);
        } else {
            self.bot(op.result_def);
            self.bot(op.op1_def);
        }
    }

    fn visit_array_elem(&mut self, k: usize, op1: Option<&Val>, op2: Option<&Val>) {
        let lines = self.lines;
        let (l, op) = (&lines[k], self.ssa.ops[k]);
        // The array so far: kept on the last opline of the chain only, the
        // ones before it are left null.
        let mut result = None;
        if l.op == "ADD_ARRAY_ELEMENT" {
            let r = op
                .result_use
                .and_then(|u| self.vals.get(u as usize).cloned())
                .unwrap_or(Val::Bot);
            if r.is_bot() {
                self.bot(op.result_def);
                self.bot(op.op1_def);
                return;
            }
            if r.is_top() {
                return;
            }
            result = Some(r);
        }
        if is_top(op1) || is_top(op2) {
            return;
        }
        if op2.is_some_and(Val::is_null) {
            // A null key is deprecated at run time.
            self.bot(op.result_def);
            return;
        }
        if result.as_ref().is_some_and(Val::is_null) {
            self.bot(op.result_def);
            return;
        }
        let take_result = |s: &mut Self| {
            if let Some(u) = op.result_use {
                s.vals[u as usize] = Val::Known(Value::Null);
            }
        };
        if is_bot(op2) {
            self.bot(op.op1_def);
            if op.result_def.is_some() {
                self.set(op.result_def, &Val::Arr(ZArray::default()));
            } else {
                self.bot(op.result_def);
            }
            return;
        }
        if is_bot(op1) || by_ref(l) {
            self.bot(op.op1_def);
            if op.result_def.is_none() {
                self.bot(op.result_def);
                return;
            }
            let mut zv = result
                .as_ref()
                .and_then(array_of)
                .map(|(a, _)| a)
                .unwrap_or_default();
            if result.is_some() {
                take_result(self);
            }
            match op2 {
                None => self.set(op.result_def, &Val::Arr(zv)),
                Some(key) if del_array_elem(&mut zv, key) => {
                    self.set(op.result_def, &Val::Arr(zv));
                }
                Some(_) => self.bot(op.result_def),
            }
            return;
        }
        let zv = match result {
            Some(r) => {
                take_result(self);
                r
            }
            None => Val::Known(Value::Array(ZArray::default())),
        };
        let Some(value) = op1 else {
            self.set(op.result_def, &zv);
            return;
        };
        if op2.is_none() && matches!(zv, Val::Arr(_)) {
            self.set(op.result_def, &zv);
            return;
        }
        match array_of(&zv).and_then(|a| with_elem(a, value, op2)) {
            Some(v) => self.set(op.result_def, &v),
            None => self.bot(op.result_def),
        }
    }

    fn visit_assign_obj_op(&mut self, k: usize, op1: Option<&Val>, op2: Option<&Val>) {
        let op = self.ssa.ops[k];
        if is_top(op1) || is_top(op2) {
            return;
        }
        if let (Some(obj @ Val::Obj(o)), Some(key)) = (op1, op2) {
            if op.op1_def.is_some() && self.no_esc(op.op1_def) {
                let data = self.op_data(k);
                if data.is_top() {
                    return;
                }
                if let Some(cur) = fetch_obj(obj, key) {
                    if data.is_bot() {
                        let mut zv = o.clone();
                        del_obj_prop(&mut zv, key);
                        self.bot(op.result_def);
                        self.set(op.op1_def, &Val::Obj(zv));
                        return;
                    }
                    let name = super::assign_op_name(&self.lines[k].ext);
                    let folded = match (&data, name) {
                        (Val::Known(d), Some(n)) => fold_bin_zop(n, &cur, d),
                        _ => None,
                    };
                    let Some(v) = folded else {
                        self.bot(op.result_def);
                        self.bot(op.op1_def);
                        return;
                    };
                    let v = Val::Known(v);
                    if let Some(zv) = assign_obj(obj, &v, key) {
                        self.set(op.result_def, &v);
                        self.set(op.op1_def, &zv);
                        return;
                    }
                }
            }
        }
        self.bot(op.result_def);
        self.bot(op.op1_def);
    }

    fn visit_incdec_obj(&mut self, k: usize, op1: Option<&Val>, op2: Option<&Val>) {
        let lines = self.lines;
        let (l, op) = (&lines[k], self.ssa.ops[k]);
        if let Some(obj) = op1 {
            if obj.is_top() || is_top(op2) {
                return;
            }
            if let (Val::Obj(_), Some(key)) = (obj, op2) {
                if op.op1_def.is_some() && self.no_esc(op.op1_def) {
                    if let Some(old) = fetch_obj(obj, key) {
                        if let Some(new) = incdec(l.op, &old) {
                            let pre = matches!(l.op, "PRE_INC_OBJ" | "PRE_DEC_OBJ");
                            let new = Val::Known(new);
                            let zv = assign_obj(obj, &new, key).unwrap_or_else(|| obj.clone());
                            self.set(op.result_def, &if pre { new } else { Val::Known(old) });
                            self.set(op.op1_def, &zv);
                            return;
                        }
                    }
                }
            }
        }
        self.bot(op.op1_def);
        self.bot(op.result_def);
    }
}

/// An SSA variable is used by an opline or a phi.
fn has_uses(ssa: &Ssa, v: u32) -> bool {
    ssa.ops
        .iter()
        .any(|o| o.op1_use == Some(v) || o.op2_use == Some(v) || o.result_use == Some(v))
        || ssa
            .phis
            .iter()
            .flatten()
            .any(|p| p.sources.contains(&Some(v)))
}

/// The state `try_remove_definition` works on.
struct Remover<'a, 'f, 'r> {
    f: &'a Func<'f, 'r>,
    lines: &'a mut [ZLine],
    ssa: &'a mut Ssa,
    vars: &'a mut [Info],
    vals: Vec<Val>,
    changed: bool,
}

impl Remover<'_, '_, '_> {
    /// The opline defining SSA variable `v`, if one does.
    fn def_op(&self, v: u32) -> Option<usize> {
        self.ssa
            .ops
            .iter()
            .position(|o| o.result_def == Some(v) || o.op1_def == Some(v) || o.op2_def == Some(v))
    }

    fn val(&self, u: Option<u32>) -> Option<&Val> {
        u.and_then(|u| self.vals.get(u as usize))
    }

    /// `value_known` of a used variable.
    fn known(&self, u: Option<u32>) -> bool {
        self.val(u).is_some_and(Val::known)
    }

    /// Known and not partial.
    fn fully_known(&self, u: Option<u32>) -> bool {
        self.val(u).is_some_and(|v| v.known() && !v.is_partial())
    }

    /// `zend_ssa_remove_result_def`.
    fn remove_result_def(&mut self, k: usize) {
        self.lines[k].res = Z::Unused;
        self.lines[k].res_var = false;
        self.ssa.ops[k].result_def = None;
        self.changed = true;
    }

    /// `zend_ssa_remove_instr`.
    fn remove_instr(&mut self, k: usize) {
        self.lines[k] = ZLine::new("NOP");
        self.ssa.ops[k] = SsaOp::default();
        self.changed = true;
    }

    /// `try_remove_definition` of SSA variable `v`, whose value is `value`
    /// when known (`None` for one that was partial).
    fn try_remove_definition(&mut self, v: u32, value: Option<&Value>) {
        if let Some(k) = self.def_op(v) {
            if self.ssa.ops[k].result_def == Some(v) {
                self.remove_by_result(k, v, value);
            } else if self.ssa.ops[k].op1_def == Some(v) {
                self.remove_by_op1(k, v, value);
            }
        } else if !has_uses(self.ssa, v) {
            // `zend_ssa_remove_phi`.
            for ps in &mut self.ssa.phis {
                if let Some(j) = ps.iter().position(|p| p.ssa == v) {
                    ps.remove(j);
                    self.changed = true;
                    break;
                }
            }
        }
    }

    fn remove_by_result(&mut self, k: usize, v: u32, value: Option<&Value>) {
        let op = self.ssa.ops[k];
        let name = self.lines[k].op;
        let used = has_uses(self.ssa, v);
        if name == "ASSIGN" {
            // The ASSIGN stays; its result may go.
            if !used {
                self.remove_result_def(k);
            }
            return;
        }
        if op.op1_def.is_some() || op.op2_def.is_some() {
            if !used && result_may_go(name) {
                self.remove_result_def(k);
            }
            // An instruction defining something else stays.
            return;
        }
        if matches!(
            name,
            "JMPZ_EX"
                | "JMPNZ_EX"
                | "JMP_SET"
                | "COALESCE"
                | "JMP_NULL"
                | "FE_RESET_R"
                | "FE_RESET_RW"
                | "FE_FETCH_R"
                | "FE_FETCH_RW"
                | "NEW"
        ) {
            return;
        }
        if used {
            if let Some(value) = value {
                if matches!(self.lines[k].res, Z::Tmp(_))
                    && !matches!(
                        name,
                        "QM_ASSIGN"
                            | "FETCH_CLASS"
                            | "ROPE_INIT"
                            | "ROPE_ADD"
                            | "INIT_ARRAY"
                            | "ADD_ARRAY_ELEMENT"
                            | "ADD_ARRAY_UNPACK"
                    )
                {
                    // Replace it with a QM_ASSIGN of the value.
                    let (res, res_var, lineno) = (
                        self.lines[k].res.clone(),
                        self.lines[k].res_var,
                        self.lines[k].lineno,
                    );
                    if name == "FRAMELESS_ICALL_3" {
                        self.remove_instr(k + 1);
                    }
                    let mut qm = ZLine::new("QM_ASSIGN").a(Z::Const(value.clone()));
                    qm.res = res;
                    qm.res_var = res_var;
                    qm.lineno = lineno;
                    self.lines[k] = qm;
                    self.ssa.ops[k] = SsaOp {
                        result_def: Some(v),
                        ..SsaOp::default()
                    };
                    self.changed = true;
                }
            }
            return;
        }
        let is_tmp = |z: &Z| matches!(z, Z::Tmp(_));
        if is_tmp(&self.lines[k].op2) && !self.fully_known(op.op2_use) {
            return;
        }
        if is_tmp(&self.lines[k].op1) && !self.fully_known(op.op1_use) {
            if matches!(name, "TYPE_CHECK" | "BOOL") {
                // The operand is freed; the DCE does the rest.
                self.remove_result_def(k);
                let l = &mut self.lines[k];
                l.op = "FREE";
                l.ext.clear();
                l.xv = 0;
            }
            return;
        }
        self.remove_result_def(k);
        self.remove_instr(k);
        if name == "FRAMELESS_ICALL_3" {
            self.remove_instr(k + 1);
        }
    }

    fn remove_by_op1(&mut self, k: usize, v: u32, value: Option<&Value>) {
        let op = self.ssa.ops[k];
        let name = self.lines[k].op;
        if name == "ASSIGN" {
            // Assignments are the DCE's (for their destructor effects).
            return;
        }
        if value.is_none() {
            let data_use = self
                .lines
                .get(k + 1)
                .filter(|d| d.op == "OP_DATA")
                .and(self.ssa.ops.get(k + 1))
                .and_then(|o| o.op1_use);
            let unknown = |u: Option<u32>| u.is_some() && !self.known(u);
            match name {
                "ASSIGN_DIM"
                | "ASSIGN_OBJ"
                | "ASSIGN_OP"
                | "ASSIGN_DIM_OP"
                | "ASSIGN_OBJ_OP"
                | "ASSIGN_STATIC_PROP_OP" => {
                    if unknown(op.op2_use) || unknown(data_use) {
                        return;
                    }
                }
                "PRE_INC_OBJ" | "PRE_DEC_OBJ" | "POST_INC_OBJ" | "POST_DEC_OBJ" => {
                    if unknown(op.op2_use) {
                        return;
                    }
                }
                "INIT_ARRAY" | "ADD_ARRAY_ELEMENT"
                    if matches!(self.lines[k].op2, Z::Unused | Z::Text(_)) =>
                {
                    return;
                }
                _ => {
                    if may_throw(self.f, self.vars, self.lines, self.ssa, k) {
                        return;
                    }
                }
            }
        }
        if let Some(r) = op.result_def {
            if !has_uses(self.ssa, r) {
                self.remove_result_def(k);
            } else if !matches!(name, "PRE_INC" | "PRE_DEC") {
                return;
            }
        }
        // The old op2 goes.
        self.ssa.ops[k].op2_use = None;
        if matches!(
            name,
            "ASSIGN_DIM"
                | "ASSIGN_OBJ"
                | "ASSIGN_DIM_OP"
                | "ASSIGN_OBJ_OP"
                | "ASSIGN_STATIC_PROP_OP"
        ) && self.lines.get(k + 1).is_some_and(|d| d.op == "OP_DATA")
        {
            self.remove_instr(k + 1);
        }
        if let Some(value) = value {
            // An ASSIGN of the value.
            let l = &mut self.lines[k];
            l.op = "ASSIGN";
            l.op2 = Z::Const(value.clone());
            l.op2_var = false;
            l.ext.clear();
            l.xv = 0;
            self.changed = true;
            return;
        }
        // A dead array or object construction.
        if let Some(u) = op.op1_use {
            if has_uses(self.ssa, v) {
                // `zend_ssa_rename_var_uses`: only a no-val if both are.
                let no_val = self.vars.get(v as usize).is_some_and(|i| i.no_val);
                if let Some(i) = self.vars.get_mut(u as usize) {
                    i.no_val &= no_val;
                }
                rename_uses(&mut self.ssa.ops, &mut self.ssa.phis, v, u);
            }
        }
        self.ssa.ops[k].op1_def = None;
        self.remove_instr(k);
    }
}

/// The ops whose result `try_remove_definition` leaves unused when nothing
/// reads it.
fn result_may_go(op: &str) -> bool {
    matches!(
        op,
        "ASSIGN"
            | "ASSIGN_REF"
            | "ASSIGN_DIM"
            | "ASSIGN_OBJ"
            | "ASSIGN_OBJ_REF"
            | "ASSIGN_STATIC_PROP"
            | "ASSIGN_STATIC_PROP_REF"
            | "ASSIGN_OP"
            | "ASSIGN_DIM_OP"
            | "ASSIGN_OBJ_OP"
            | "ASSIGN_STATIC_PROP_OP"
            | "PRE_INC"
            | "PRE_DEC"
            | "PRE_INC_OBJ"
            | "PRE_DEC_OBJ"
            | "DO_ICALL"
            | "DO_UCALL"
            | "DO_FCALL_BY_NAME"
            | "DO_FCALL"
            | "INCLUDE_OR_EVAL"
            | "YIELD"
            | "YIELD_FROM"
            | "ASSERT_CHECK"
    )
}

/// Runs `sccp_optimize_op_array` on `lines`; whether an opline changed.
pub(super) fn sccp(
    f: &Func<'_, '_>,
    lines: &mut [ZLine],
    cfg: &Cfg,
    ssa: &mut Ssa,
    vars: &mut [Info],
) -> bool {
    let n = ssa.count as usize;
    // The variable slot of each SSA variable, for the alias check.
    let mut slot = vec![usize::MAX; n];
    for (v, s) in slot.iter_mut().enumerate().take(f.ncv.min(n)) {
        *s = v;
    }
    let mut op_uses = vec![Vec::new(); n];
    for (k, op) in ssa.ops.iter().enumerate() {
        let l = &lines[k];
        for u in [op.op1_use, op.op2_use, op.result_use]
            .into_iter()
            .flatten()
        {
            if let Some(us) = op_uses.get_mut(u as usize) {
                if us.last() != Some(&k) {
                    us.push(k);
                }
            }
        }
        for (d, z) in [
            (op.op1_def, &l.op1),
            (op.op2_def, &l.op2),
            (op.result_def, &l.res),
        ] {
            if let (Some(d), Some(s)) = (d, f.var(z)) {
                if let Some(x) = slot.get_mut(d as usize) {
                    *x = s;
                }
            }
        }
    }
    let mut phi_uses = vec![Vec::new(); n];
    let mut phi_at = vec![None; n];
    for (b, ps) in ssa.phis.iter().enumerate() {
        for (j, p) in ps.iter().enumerate() {
            if let Some(x) = phi_at.get_mut(p.ssa as usize) {
                *x = Some((b, j));
            }
            if let Some(x) = slot.get_mut(p.ssa as usize) {
                *x = p.var;
            }
            for s in p.sources.iter().flatten() {
                if let Some(us) = phi_uses.get_mut(*s as usize) {
                    us.push(p.ssa);
                }
            }
        }
    }
    // The function's initial variables are undefined: BOT keeps the
    // warning. So is one that `$http_response_header` may alias.
    let cv_names = &f.user_fn.code.cv_names;
    let values = (0..n)
        .map(|v| {
            let alias = cv_names
                .get(slot[v])
                .is_some_and(|c| c.as_bytes() == b"http_response_header");
            if v < f.ncv || alias {
                Val::Bot
            } else {
                Val::Top
            }
        })
        .collect();
    let blocks = cfg.blocks.len();
    let mut s = Solver {
        f,
        lines,
        cfg,
        ssa,
        vars,
        vals: values,
        op_uses,
        phi_uses,
        phi_at,
        instr_work: BTreeSet::new(),
        phi_work: BTreeSet::new(),
        block_work: BTreeSet::from([0]),
        executable: vec![false; blocks],
        feasible: cfg
            .blocks
            .iter()
            .map(|b| vec![false; b.preds.len()])
            .collect(),
    };
    if blocks > 0 {
        s.executable[0] = true;
        s.solve();
    }
    let values = s.vals;
    let mut r = Remover {
        f,
        lines,
        ssa,
        vars,
        vals: values,
        changed: false,
    };
    // `replace_constant_operands`, backwards, so a chain like INIT_ARRAY,
    // ADD_ARRAY_ELEMENT goes from its end.
    for v in (f.ncv..n).rev() {
        let v32 = u32::try_from(v).unwrap_or(u32::MAX);
        match r.vals[v].clone() {
            Val::Arr(_) | Val::Obj(_) => {
                r.vals[v] = Val::Bot;
                let no_val = r.vars.get(v).is_some_and(|i| i.no_val);
                if !has_uses(r.ssa, v32) || no_val {
                    r.try_remove_definition(v32, None);
                }
            }
            Val::Known(value) => r.try_remove_definition(v32, Some(&value)),
            Val::Top | Val::Bot => {}
        }
    }
    r.changed
}
