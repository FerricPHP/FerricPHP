// Derived from php-src Zend/Optimizer/dce.c, Zend/Optimizer/zend_inference.c. Similarity metric to original: 34%
//   dce.c: Copyright © The PHP Group and Contributors. Authors: Nikita Popov <nikic@php.net>, Dmitry Stogov <dmitry@php.net>
//   zend_inference.c: Copyright © The PHP Group and Contributors. Authors: Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Pass 14 of the DFA pass: `dce_optimize_op_array` on the dump's lowered
//! oplines, over the SSA form, types and escape states of [`super`].
//!
//! Every instruction and phi starts dead; those with side effects, or that
//! may throw (`zend_may_throw_ex`), are live, and liveness spreads to the
//! definitions of what they use. A dead instruction goes, or becomes the
//! `FREE` of a temporary it used that stays; a temporary result only a dead
//! instruction used is dropped from the instruction that makes it.

use super::{
    analyze, build_cfg, is_no_val_use, op_range, op_type_of, place_phis, rename, t, ClassEnt, Func,
    Info, Ssa, SsaOp, BB_REACHABLE,
};
use crate::compiler::optimizer::dump::model::{ZLine, Z};
use crate::compiler::optimizer::dump::passes;
use crate::compiler::optimizer::dump::zopt::ZOptCtx;
use crate::func::flags;

/// `MAY_HAVE_DTOR`.
const MAY_HAVE_DTOR: u32 = t::OBJECT
    | t::RESOURCE
    | (t::ARRAY << t::OF_SHIFT)
    | (t::OBJECT << t::OF_SHIFT)
    | (t::RESOURCE << t::OF_SHIFT);

/// What a destructor may run for when the last holder lets go (the
/// `MAY_BE_RC1` cases of `zend_may_throw_ex`; the dump does not infer
/// reference counts, and a value of these types may have a count of 1).
const MAY_DESTRUCT: u32 = t::OBJECT
    | t::RESOURCE
    | (t::OBJECT << t::OF_SHIFT)
    | (t::RESOURCE << t::OF_SHIFT)
    | (t::ARRAY << t::OF_SHIFT);

/// `MAY_BE_THROWING_KEY`: key types whose conversion to an array offset may
/// emit a diagnostic.
const THROWING_KEY: u32 = t::NULL | t::DOUBLE | t::ARRAY | t::OBJECT | t::RESOURCE;

/// `ZEND_FREE_VOID_CAST`.
const FREE_VOID_CAST: u32 = 1 << 2;
/// `ZEND_BIND_REF`, `ZEND_BIND_IMPLICIT` and `ZEND_BIND_EXPLICIT`.
const BIND_REF: u32 = 1;
const BIND_IMPLICIT: u32 = 2;
const BIND_EXPLICIT: u32 = 4;

/// Runs what `zend_dfa_optimize_op_array` runs of passes 8 and 14 (in
/// `level`) on `lines`. `None` when the DFA pass does not analyse the op
/// array (`zend_dfa_analyze_op_array` fails on indirect variable access);
/// otherwise whether an opline changed.
pub(in crate::compiler::optimizer::dump) fn run(
    lines: &mut [ZLine],
    ctx: &ZOptCtx<'_>,
    level: u32,
) -> Option<bool> {
    if ctx.has_try || !passes::dfa_allowed(lines) {
        return None;
    }
    let ncv = ctx.ncv;
    let tmps = lines
        .iter()
        .flat_map(|l| [&l.op1, &l.op2, &l.res])
        .filter_map(Z::tmp)
        .max()
        .map_or(0, |t| t as usize + 1);
    let f = Func {
        user_fn: ctx.func,
        is_main: ctx.is_main,
        scope: ctx.scope,
        res: ctx.res,
        ncv,
        nvars: ncv + tmps,
        ret_ref: ctx.func.flags & flags::RETURN_REF != 0,
    };
    // What earlier op arrays were inferred to return (`zend_get_func_info`),
    // for the analysis only: the passes before the DFA pass do not see it.
    let saved: Vec<Option<u32>> = lines.iter().map(|l| l.ret).collect();
    crate::compiler::optimizer::dump::apply_callee_returns(lines, ctx.res);
    let changed = analyse_and_eliminate(lines, &f, level);
    for (l, r) in lines.iter_mut().zip(saved) {
        if l.op.starts_with("DO_") {
            l.ret = r;
        }
    }
    changed
}

/// Builds the SSA form of `lines`, infers its types and runs what
/// `zend_dfa_optimize_op_array` runs of passes 8 and 14 on it: the jump
/// clean-up after SCCP, then DCE and the jump clean-up again.
fn analyse_and_eliminate(lines: &mut [ZLine], f: &Func<'_, '_>, level: u32) -> Option<bool> {
    let mut cfg = build_cfg(lines);
    // `zend_build_ssa` gives up on very big functions.
    if cfg.blocks.len().saturating_mul(f.nvars) > 4 * 1024 * 1024 {
        return None;
    }
    let mut phis = place_phis(f, lines, &cfg);
    let mut next = u32::try_from(f.ncv).unwrap_or(0);
    let ops = rename(f, lines, &cfg, &mut phis, &mut |_| {
        let v = next;
        next += 1;
        v
    });
    let mut ssa = Ssa {
        ops,
        phis,
        count: next,
    };
    let mut vars = analyze(f, lines, &cfg, &ssa).vars;
    let mut changed = false;
    if level & crate::compiler::optimizer::PASS_8 != 0 {
        changed |= super::sccp::sccp(f, lines, &cfg, &mut ssa, &mut vars);
        changed |= super::jmps::optimize_jmps(lines, &mut cfg, &mut ssa, &vars);
    }
    if level & crate::compiler::optimizer::PASS_14 != 0 {
        changed |= dce(f, lines, &cfg, &mut ssa, &vars);
        changed |= super::jmps::optimize_jmps(lines, &mut cfg, &mut ssa, &vars);
    }
    Some(changed)
}

/// The definition of an SSA variable while instructions go.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Def {
    /// An initial variable, or one whose definition went.
    None,
    Op(usize),
    /// The phi of block `.0`, index `.1`.
    Phi(usize, usize),
}

/// The state of `dce_optimize_op_array` (`context`).
struct Ctx<'a> {
    ncv: usize,
    vars: &'a [Info],
    def: Vec<Def>,
    instr_dead: Vec<bool>,
    phi_dead: Vec<bool>,
    instr_work: Vec<bool>,
    phi_work: Vec<bool>,
    phi_work_no_val: Vec<bool>,
}

impl Ctx<'_> {
    fn ty(&self, v: u32) -> u32 {
        self.vars
            .get(v as usize)
            .map_or(t::UNKNOWN | t::REF, |i| i.ty)
    }

    fn no_esc(&self, v: Option<u32>) -> bool {
        v.and_then(|v| self.vars.get(v as usize))
            .is_some_and(|i| i.no_esc)
    }

    /// `add_to_worklists`.
    fn add(&mut self, v: u32, check: bool) {
        match self.def.get(v as usize).copied() {
            Some(Def::Op(k)) if !check || self.instr_dead[k] => self.instr_work[k] = true,
            Some(Def::Phi(..)) if !check || self.phi_dead[v as usize] => {
                self.phi_work[v as usize] = true;
            }
            _ => {}
        }
    }

    /// `add_to_phi_worklist_no_val`.
    fn add_no_val(&mut self, v: u32) {
        if matches!(self.def.get(v as usize), Some(Def::Phi(..))) && self.phi_dead[v as usize] {
            self.phi_work_no_val[v as usize] = true;
        }
    }

    /// `add_operands_to_worklists`.
    fn add_operands(&mut self, l: &ZLine, op: &SsaOp, check: bool) {
        if let Some(u) = op.result_use {
            self.add(u, check);
        }
        if let Some(u) = op.op1_use {
            if !is_no_val_use(l, op, u) || (l.op == "ASSIGN" && self.ty(u) & t::REF != 0) {
                self.add(u, check);
            } else {
                self.add_no_val(u);
            }
        }
        if let Some(u) = op.op2_use {
            if !is_no_val_use(l, op, u) || (l.op == "FE_FETCH_R" && self.ty(u) & t::REF != 0) {
                self.add(u, check);
            } else {
                self.add_no_val(u);
            }
        }
    }

    /// `is_var_dead`.
    fn is_var_dead(&self, v: u32) -> bool {
        match self.def.get(v as usize).copied() {
            Some(Def::Phi(..)) => self.phi_dead[v as usize],
            Some(Def::Op(k)) => self.instr_dead[k],
            // Its definition went, or it is one of the function's initial
            // variables.
            _ => v as usize >= self.ncv,
        }
    }
}

/// `is_bad_mod`: a modification SSA does not track, or of a reference.
fn is_bad_mod(c: &Ctx<'_>, use_: Option<u32>, def: Option<u32>) -> bool {
    if def.is_none() {
        return true;
    }
    use_.is_some_and(|u| c.ty(u) & t::REF != 0)
}

/// `OP1_INFO()` and friends: an operand that is not a literal or variable
/// (`IS_UNUSED`) may be anything.
pub(super) fn info(z: &Z, u: Option<u32>, vars: &[Info]) -> u32 {
    match z {
        Z::Const(_) | Z::Cv(_) | Z::Tmp(_) => op_type_of(z, u, vars),
        _ => t::UNDEF | t::UNKNOWN | t::REF,
    }
}

fn is_tmp(z: &Z) -> bool {
    matches!(z, Z::Tmp(_))
}

/// `may_have_side_effects`.
fn may_have_side_effects(
    f: &Func<'_, '_>,
    c: &Ctx<'_>,
    lines: &[ZLine],
    ssa: &Ssa,
    k: usize,
) -> bool {
    let (l, op) = (&lines[k], &ssa.ops[k]);
    let t1 = || info(&l.op1, op.op1_use, c.vars);
    match l.op {
        "NOP"
        | "IS_IDENTICAL"
        | "IS_NOT_IDENTICAL"
        | "QM_ASSIGN"
        | "FE_FREE"
        | "TYPE_CHECK"
        | "DEFINED"
        | "ADD"
        | "SUB"
        | "MUL"
        | "POW"
        | "BW_OR"
        | "BW_AND"
        | "BW_XOR"
        | "CONCAT"
        | "FAST_CONCAT"
        | "DIV"
        | "MOD"
        | "BOOL_XOR"
        | "BOOL"
        | "BOOL_NOT"
        | "BW_NOT"
        | "SL"
        | "SR"
        | "IS_EQUAL"
        | "IS_NOT_EQUAL"
        | "IS_SMALLER"
        | "IS_SMALLER_OR_EQUAL"
        | "CASE"
        | "CASE_STRICT"
        | "CAST"
        | "ROPE_INIT"
        | "ROPE_ADD"
        | "INIT_ARRAY"
        | "SPACESHIP"
        | "STRLEN"
        | "COUNT"
        | "GET_TYPE"
        | "ISSET_ISEMPTY_THIS"
        | "ISSET_ISEMPTY_DIM_OBJ"
        | "FETCH_DIM_IS"
        | "ISSET_ISEMPTY_CV"
        | "ISSET_ISEMPTY_VAR"
        | "FETCH_IS"
        | "IN_ARRAY"
        | "FUNC_NUM_ARGS"
        | "FUNC_GET_ARGS"
        | "ARRAY_KEY_EXISTS"
        | "COPY_TMP" => false,
        "FREE" => l.xv == FREE_VOID_CAST,
        // Two temporaries cannot both be freed.
        "ADD_ARRAY_ELEMENT" => is_tmp(&l.op1) && is_tmp(&l.op2),
        "ASSIGN" => {
            if is_bad_mod(c, op.op1_use, op.op1_def) {
                return true;
            }
            // DCE might shorten a lifetime.
            !l.op2.is_const()
                && info(&l.op2, op.op2_use, c.vars) & MAY_HAVE_DTOR != 0
                && !c.no_esc(op.op2_use)
        }
        "UNSET_CV" => {
            // An unset breaks a reference, even one a later assignment makes
            // the unset look dead for.
            t1() & t::REF != 0
        }
        "PRE_INC" | "POST_INC" | "PRE_DEC" | "POST_DEC" => is_bad_mod(c, op.op1_use, op.op1_def),
        "ASSIGN_OP" => is_bad_mod(c, op.op1_use, op.op1_def) || !c.no_esc(op.op1_def),
        "ASSIGN_DIM" | "ASSIGN_OBJ" => {
            if is_bad_mod(c, op.op1_use, op.op1_def) || !c.no_esc(op.op1_def) {
                return true;
            }
            let Some(data) = lines.get(k + 1) else {
                return true;
            };
            !data.op1.is_const()
                && info(&data.op1, ssa.ops[k + 1].op1_use, c.vars) & MAY_HAVE_DTOR != 0
        }
        "PRE_INC_OBJ" | "PRE_DEC_OBJ" | "POST_INC_OBJ" | "POST_DEC_OBJ" => {
            is_bad_mod(c, op.op1_use, op.op1_def) || !c.no_esc(op.op1_def)
        }
        "BIND_STATIC" => {
            let has_statics = f
                .user_fn
                .code
                .zend
                .get()
                .is_some_and(|z| !z.static_variables.is_empty());
            // A closure's bound variables are its prologue, as `RECV` is,
            // and static variables are seen through reflection.
            has_statics
                && (l.xv & (BIND_IMPLICIT | BIND_EXPLICIT) != 0
                    || (l.xv & BIND_REF != 0 && !matches!(l.op2, Z::Unused)))
        }
        "CHECK_VAR" => t1() & t::UNDEF != 0,
        // The side effect, if the array may be empty, is `FE_FETCH`'s.
        "FE_RESET_R" | "FE_RESET_RW" => t1() & t::ANY != t::ARRAY,
        "YIELD_FROM" => !empty_array_only(t1()),
        // Jumps and branches, intrinsic side effects, calls, `RECV` (the
        // prologue skips it), and everything else.
        _ => true,
    }
}

/// `(t & (MAY_BE_ANY|MAY_BE_UNDEF)) == MAY_BE_ARRAY && MAY_BE_EMPTY_ONLY(t)`.
fn empty_array_only(t1: u32) -> bool {
    t1 & (t::ANY | t::UNDEF) == t::ARRAY && t1 & t::KEY_ANY == t::EMPTY
}

/// `zend_may_throw_ex`.
pub(super) fn may_throw(
    f: &Func<'_, '_>,
    vars: &[Info],
    lines: &[ZLine],
    ssa: &Ssa,
    k: usize,
) -> bool {
    const NUMERIC_ISH: u32 = t::STRING | t::ARRAY | t::OBJECT | t::RESOURCE;
    const INTISH: u32 = t::STRING | t::DOUBLE | t::ARRAY | t::OBJECT | t::RESOURCE;
    let (l, op) = (&lines[k], &ssa.ops[k]);
    let t1 = info(&l.op1, op.op1_use, vars);
    let t2 = info(&l.op2, op.op2_use, vars);
    match &l.op1 {
        Z::Cv(_) if t1 & t::UNDEF != 0 => match l.op {
            "ISSET_ISEMPTY_DIM_OBJ"
            | "ISSET_ISEMPTY_PROP_OBJ"
            | "ASSIGN"
            | "ASSIGN_DIM"
            | "ASSIGN_REF"
            | "BIND_GLOBAL"
            | "BIND_STATIC"
            | "BIND_INIT_STATIC_OR_JMP"
            | "FETCH_DIM_IS"
            | "FETCH_OBJ_IS"
            | "SEND_REF"
            | "UNSET_CV"
            | "ISSET_ISEMPTY_CV"
            | "MAKE_REF"
            | "FETCH_DIM_W" => {}
            // An undefined variable warning (`UNSET_VAR` and
            // `ISSET_ISEMPTY_VAR` included).
            _ => return true,
        },
        Z::Tmp(_) if t1 & MAY_DESTRUCT != 0 => match l.op {
            "CASE" | "CASE_STRICT" | "FE_FETCH_R" | "FE_FETCH_RW" | "FETCH_LIST_R"
            | "QM_ASSIGN" | "SEND_VAL" | "SEND_VAL_EX" | "SEND_VAR" | "SEND_VAR_EX"
            | "SEND_FUNC_ARG" | "SEND_VAR_NO_REF" | "SEND_VAR_NO_REF_EX" | "SEND_REF"
            | "SEPARATE" | "END_SILENCE" | "MAKE_REF" => {}
            // A destructor may be called.
            _ => return true,
        },
        _ => {}
    }
    match &l.op2 {
        Z::Cv(_)
            if t2 & t::UNDEF != 0
                && !matches!(l.op, "ASSIGN_REF" | "FE_FETCH_R" | "FE_FETCH_RW") =>
        {
            return true;
        }
        Z::Tmp(_)
            if t2 & MAY_DESTRUCT != 0
                && !matches!(l.op, "ASSIGN" | "FE_FETCH_R" | "FE_FETCH_RW") =>
        {
            return true;
        }
        _ => {}
    }
    let r2 = op_range(&l.op2, op.op2_use, vars);
    let may_be_zero = r2.is_none_or(|r| r.min <= 0 && r.max >= 0);
    let negative_shift = r2.is_none_or(|r| r.min < 0);
    let any = |x: u32, m: u32| x & m != 0;
    match l.op {
        "NOP" | "QM_ASSIGN" | "JMP" | "CHECK_VAR" | "MAKE_REF" | "BEGIN_SILENCE"
        | "END_SILENCE" | "FREE" | "FE_FREE" | "SEPARATE" | "TYPE_CHECK" | "DEFINED"
        | "ISSET_ISEMPTY_THIS" | "COALESCE" | "SWITCH_LONG" | "SWITCH_STRING" | "MATCH"
        | "ISSET_ISEMPTY_VAR" | "FUNC_NUM_ARGS" | "FUNC_GET_ARGS" | "COPY_TMP" | "JMP_NULL"
        | "JMP_FRAMELESS"
        // Resolved at compile time.
        | "INIT_FCALL" => false,
        // An array to array comparison may recurse.
        "IS_IDENTICAL" | "IS_NOT_IDENTICAL" | "CASE_STRICT" => {
            t1 & t2 & (t::ARRAY << t::OF_SHIFT) != 0
        }
        // Named arguments.
        "SEND_VAR" | "SEND_VAL" | "SEND_REF" | "SEND_VAR_EX" | "SEND_FUNC_ARG"
        | "CHECK_FUNC_ARG" => l.op2.is_const(),
        "BIND_GLOBAL" => {
            lines.get(k + 1).is_some_and(|n| n.op == "BIND_GLOBAL")
                && may_throw(f, vars, lines, ssa, k + 1)
        }
        "ADD" => {
            if t1 & t::ANY == t::ARRAY && t2 & t::ANY == t::ARRAY {
                return false;
            }
            any(t1, NUMERIC_ISH) || any(t2, NUMERIC_ISH)
        }
        "DIV" | "MOD" if may_be_zero => true,
        "DIV" | "SUB" | "MUL" | "POW" => any(t1, NUMERIC_ISH) || any(t2, NUMERIC_ISH),
        "MOD" | "SL" | "SR" => any(t1, INTISH) || any(t2, INTISH) || negative_shift,
        "CONCAT" | "FAST_CONCAT" => any(t1, t::ARRAY | t::OBJECT) || any(t2, t::ARRAY | t::OBJECT),
        "BW_OR" | "BW_AND" | "BW_XOR" => {
            if t1 & t::ANY == t::STRING && t2 & t::ANY == t::STRING {
                return false;
            }
            any(t1, INTISH) || any(t2, INTISH)
        }
        "BW_NOT" => any(
            t1,
            t::NULL | t::BOOL | t::DOUBLE | t::ARRAY | t::OBJECT | t::RESOURCE,
        ),
        "PRE_INC" | "POST_INC" => any(t1, t::BOOL | t::STRING | t::ARRAY | t::OBJECT | t::RESOURCE),
        // `null` warns: decrementing it has no effect.
        "PRE_DEC" | "POST_DEC" => any(
            t1,
            t::NULL | t::BOOL | t::STRING | t::ARRAY | t::OBJECT | t::RESOURCE,
        ),
        // A NAN cast to bool warns.
        "JMPZ" | "JMPNZ" | "JMPZ_EX" | "JMPNZ_EX" | "JMP_SET" => any(t1, t::OBJECT | t::DOUBLE),
        "ISSET_ISEMPTY_CV" => l.ext.contains("empty") && any(t1, t::OBJECT | t::DOUBLE),
        "BOOL" | "BOOL_NOT" => {
            any(t1, t::OBJECT)
                || (any(t1, t::DOUBLE) && op_range(&l.op1, op.op1_use, vars).is_none())
        }
        "BOOL_XOR" => any(t1, t::OBJECT) || any(t2, t::OBJECT),
        "IS_EQUAL"
        | "IS_NOT_EQUAL"
        | "IS_SMALLER"
        | "IS_SMALLER_OR_EQUAL"
        | "CASE"
        | "SPACESHIP" => {
            if t1 & t::ANY == t::NULL || t2 & t::ANY == t::NULL {
                return false;
            }
            let m = t::OBJECT | (t::ARRAY << t::OF_SHIFT) | (t::OBJECT << t::OF_SHIFT);
            any(t1, m) || any(t2, m)
        }
        "ASSIGN_OP" => {
            let name = super::assign_op_name(&l.ext).unwrap_or("");
            match name {
                "ADD" => {
                    if t1 & t::ANY == t::ARRAY && t2 & t::ANY == t::ARRAY {
                        return false;
                    }
                    any(t1, NUMERIC_ISH) || any(t2, NUMERIC_ISH)
                }
                "DIV" | "MOD" => may_be_zero || any(t1, NUMERIC_ISH) || any(t2, NUMERIC_ISH),
                "SUB" | "MUL" | "POW" => any(t1, NUMERIC_ISH) || any(t2, NUMERIC_ISH),
                "SL" | "SR" => any(t1, NUMERIC_ISH) || any(t2, NUMERIC_ISH) || negative_shift,
                "CONCAT" => any(t1, t::ARRAY | t::OBJECT) || any(t2, t::ARRAY | t::OBJECT),
                "BW_OR" | "BW_AND" | "BW_XOR" => {
                    if t1 & t::ANY == t::STRING && t2 & t::ANY == t::STRING {
                        return false;
                    }
                    any(t1, NUMERIC_ISH) || any(t2, NUMERIC_ISH)
                }
                _ => true,
            }
        }
        "ASSIGN" if t1 & t::REF != 0 => true,
        // A destructor may throw.
        "ASSIGN" | "UNSET_VAR" | "BIND_STATIC" | "BIND_INIT_STATIC_OR_JMP" => {
            any(t1, MAY_DESTRUCT)
        }
        "ASSIGN_DIM" => {
            if op_data_undef(lines, ssa, vars, k) {
                return true;
            }
            let of = (t::OBJECT | t::RESOURCE | t::ARRAY | t::REF) << t::OF_SHIFT;
            if any(t1, of) {
                return true;
            }
            any(
                t1,
                t::OBJECT | t::RESOURCE | t::BOOL | t::STRING | t::LONG | t::DOUBLE,
            ) || is_append(&l.op2)
                || any(t2, t::UNDEF | THROWING_KEY)
        }
        "ASSIGN_OBJ" => assign_obj_may_throw(f, lines, ssa, vars, k, t1),
        "ROPE_INIT" | "ROPE_ADD" | "ROPE_END" | "FETCH_IS" => any(t2, t::ARRAY | t::OBJECT),
        "INIT_ARRAY" => !matches!(l.op2, Z::Unused) && !is_append(&l.op2) && any(t2, THROWING_KEY),
        "ADD_ARRAY_ELEMENT" => is_append(&l.op2) || any(t2, THROWING_KEY),
        "STRLEN" => t1 & t::ANY != t::STRING,
        "COUNT" => t1 & t::ANY != t::ARRAY,
        "ISSET_ISEMPTY_DIM_OBJ" => any(t1, t::OBJECT) || any(t2, THROWING_KEY),
        // "Illegal string offset" for leading-numeric string offsets.
        "FETCH_DIM_IS" => {
            any(t1, t::OBJECT)
                || any(t2, THROWING_KEY)
                || (any(t1, t::STRING) && any(t2, t::STRING))
        }
        "CAST" => {
            let e = l.ext.as_str();
            if e.contains("(long)") {
                any(t1, t::DOUBLE | t::STRING | t::OBJECT)
            } else if e.contains("(double)") || e.contains("(array)") {
                any(t1, t::OBJECT)
            } else {
                e.contains("(string)") && any(t1, t::ARRAY | t::OBJECT)
            }
        }
        "ARRAY_KEY_EXISTS" => t2 & t::ANY != t::ARRAY || any(t1, THROWING_KEY),
        "FE_RESET_R" | "FE_RESET_RW" => t1 & (t::ANY | t::REF) != t::ARRAY,
        "FE_FETCH_R" => {
            if t1 & (t::ANY | t::REF) != t::ARRAY {
                return true;
            }
            matches!(l.op2, Z::Cv(_)) && any(t2, MAY_DESTRUCT)
        }
        "FETCH_DIM_W" | "FETCH_LIST_W" => {
            any(
                t1,
                t::BOOL | t::LONG | t::DOUBLE | t::STRING | t::OBJECT | t::RESOURCE | t::REF,
            ) || any(t2, THROWING_KEY)
                || is_append(&l.op2)
        }
        "YIELD_FROM" => !empty_array_only(t1),
        // `RECV_INIT` included.
        _ => true,
    }
}

/// An `IS_UNUSED` dimension: an append.
fn is_append(z: &Z) -> bool {
    matches!(z, Z::Unused) || matches!(z, Z::Text(s) if s == "NEXT")
}

/// The `OP_DATA` of opline `k` reads a variable that may be undefined.
fn op_data_undef(lines: &[ZLine], ssa: &Ssa, vars: &[Info], k: usize) -> bool {
    lines.get(k + 1).is_some_and(|d| {
        matches!(d.op1, Z::Cv(_)) && info(&d.op1, ssa.ops[k + 1].op1_use, vars) & t::UNDEF != 0
    })
}

/// The `ZEND_ASSIGN_OBJ` case of `zend_may_throw_ex`: a write that cannot
/// fail is one to a known class with the standard handlers and no parent,
/// `__get` or `__set`, of a declared property this scope may write that
/// takes the value as it is, or of a dynamic property the class allows.
fn assign_obj_may_throw(
    f: &Func<'_, '_>,
    lines: &[ZLine],
    ssa: &Ssa,
    vars: &[Info],
    k: usize,
    t1: u32,
) -> bool {
    use crate::class::cflags;
    if t1 & (t::ANY & !t::OBJECT) != 0 {
        return true;
    }
    if op_data_undef(lines, ssa, vars, k) {
        return true;
    }
    let l = &lines[k];
    let Some(ce) = ssa.ops[k]
        .op1_use
        .and_then(|u| vars.get(u as usize))
        .and_then(|i| i.ce.as_ref())
    else {
        return true;
    };
    if ce.instanceof {
        return true;
    }
    let ent = super::class_entry(f, &ce.name);
    let decl = match ent {
        Some(ClassEnt::User(d)) => d,
        // `stdClass`: no declared properties, dynamic ones allowed.
        Some(ClassEnt::Internal(c)) => {
            return !(c.plain && c.allow_dynamic);
        }
        None => return true,
    };
    let magic = [&b"__get"[..], b"__set"];
    if decl.parent.is_some()
        || !decl.traits.is_empty()
        || decl.methods.iter().any(|m| {
            magic
                .iter()
                .any(|n| m.name.as_bytes().eq_ignore_ascii_case(n))
        })
    {
        return true;
    }
    let Some(name) = l.op2.const_str() else {
        return true;
    };
    let name = name.as_bytes();
    if name.first() == Some(&0) {
        return true;
    }
    let Some(p) = decl.props.iter().find(|p| p.name.as_bytes() == name) else {
        return decl.flags & cflags::ALLOW_DYNAMIC == 0;
    };
    if p.flags & flags::STATIC != 0 {
        return true;
    }
    if let Some(ty) = &p.ty {
        use crate::types::mask as m;
        let mask = passes::decl_type(Some(ty));
        let scalar = t::NULL | t::BOOL | t::LONG | t::DOUBLE | t::STRING;
        let data = lines
            .get(k + 1)
            .map_or(t::UNKNOWN | t::UNDEF | t::REF, |d| {
                info(&d.op1, ssa.ops[k + 1].op1_use, vars)
            });
        // Only a single scalar type the value already has: the old value
        // has no destructor, and a reference to the property accepts it.
        if p.flags & (flags::READONLY | flags::SET_MASK) != 0
            || p.hooks.is_some()
            || !ty.classes.is_empty()
            || !ty.intersections.is_empty()
            || ty.mask & !(m::NULL | m::FALSE | m::TRUE | m::LONG | m::DOUBLE | m::STRING) != 0
            || mask & !scalar != 0
            || mask & mask.wrapping_sub(1) != 0
            || data & (t::ANY | t::UNDEF | t::REF) != mask
        {
            return true;
        }
    }
    p.flags & flags::PUBLIC == 0
        && f.scope != Some(decl.name.as_bytes().to_ascii_lowercase().as_slice())
}

/// `may_throw_dce_exception`: an append the DCE may drop even though it may
/// throw (the array is dead, so the full-array error cannot be seen).
fn may_throw_dce_exception(c: &Ctx<'_>, l: &ZLine, op: &SsaOp) -> bool {
    l.op == "ADD_ARRAY_ELEMENT"
        && is_append(&l.op2)
        && !(matches!(l.op1, Z::Cv(_)) && op.op1_use.is_some_and(|u| c.ty(u) & t::UNDEF != 0))
}

/// `may_break_varargs`: the opline defines one of the declared parameters,
/// which `func_get_args()` reads.
fn may_break_varargs(f: &Func<'_, '_>, ssa_var_slot: &[usize], op: &SsaOp) -> bool {
    let num_args = f.user_fn.params.iter().filter(|p| !p.variadic).count();
    [op.op1_def, op.op2_def, op.result_def]
        .into_iter()
        .flatten()
        .any(|d| ssa_var_slot.get(d as usize).is_some_and(|&s| s < num_args))
}

fn may_be_refcounted(ty: u32) -> bool {
    ty & (t::STRING | t::ARRAY | t::OBJECT | t::RESOURCE | t::REF) != 0
}

/// `dce_optimize_op_array` (without reordering destructors).
fn dce(
    f: &Func<'_, '_>,
    lines: &mut [ZLine],
    cfg: &super::Cfg,
    ssa: &mut Ssa,
    vars: &[Info],
) -> bool {
    let n = lines.len();
    let nv = ssa.count as usize;
    let mut def = vec![Def::None; nv];
    // The variable slot of each SSA variable.
    let mut slot = vec![usize::MAX; nv];
    for (v, s) in slot.iter_mut().enumerate().take(f.ncv.min(nv)) {
        *s = v;
    }
    for (k, op) in ssa.ops.iter().enumerate() {
        let l = &lines[k];
        for (d, z) in [
            (op.op1_def, &l.op1),
            (op.op2_def, &l.op2),
            (op.result_def, &l.res),
        ] {
            if let Some(d) = d {
                if let Some(x) = def.get_mut(d as usize) {
                    *x = Def::Op(k);
                }
                if let (Some(s), Some(x)) = (f.var(z), slot.get_mut(d as usize)) {
                    *x = s;
                }
            }
        }
    }
    for (b, ps) in ssa.phis.iter().enumerate() {
        for (i, p) in ps.iter().enumerate() {
            if let Some(x) = def.get_mut(p.ssa as usize) {
                *x = Def::Phi(b, i);
            }
            if let Some(x) = slot.get_mut(p.ssa as usize) {
                *x = p.var;
            }
        }
    }
    let mut c = Ctx {
        ncv: f.ncv,
        vars,
        def,
        instr_dead: vec![false; n],
        phi_dead: vec![true; nv],
        instr_work: vec![false; n],
        phi_work: vec![false; nv],
        phi_work_no_val: vec![false; nv],
    };
    let has_varargs = lines.iter().any(|l| l.op == "FUNC_GET_ARGS");

    // Phis of temporaries are live: the instructions making their sources
    // combine the result with control flow.
    for ps in &ssa.phis {
        for p in ps {
            if p.var >= f.ncv && may_be_refcounted(c.ty(p.ssa)) {
                c.phi_dead[p.ssa as usize] = false;
                for s in phi_sources(p) {
                    c.add(s, false);
                }
            }
        }
    }

    // Reachable instructions without side effects are dead.
    for b in (0..cfg.blocks.len()).rev() {
        let block = &cfg.blocks[b];
        if block.flags & BB_REACHABLE == 0 {
            continue;
        }
        let mut op_data: Option<usize> = None;
        for i in (block.start..block.start + block.len).rev() {
            if lines[i].op == "OP_DATA" {
                op_data = Some(i);
                continue;
            }
            if c.instr_work[i] {
                c.instr_work[i] = false;
                c.add_operands(&lines[i], &ssa.ops[i], false);
                if let Some(d) = op_data {
                    c.add_operands(&lines[d], &ssa.ops[d], false);
                }
            } else if may_have_side_effects(f, &c, lines, ssa, i)
                || (may_throw(f, vars, lines, ssa, i)
                    && !may_throw_dce_exception(&c, &lines[i], &ssa.ops[i]))
                || (has_varargs && may_break_varargs(f, &slot, &ssa.ops[i]))
            {
                if lines[i].op == "NEW"
                    && lines.get(i + 1).is_some_and(|l| l.op == "DO_FCALL")
                    && c.no_esc(ssa.ops[i].result_def)
                {
                    c.instr_dead[i] = true;
                    c.instr_dead[i + 1] = true;
                } else {
                    c.add_operands(&lines[i], &ssa.ops[i], false);
                    if let Some(d) = op_data {
                        c.add_operands(&lines[d], &ssa.ops[d], false);
                    }
                }
            } else {
                c.instr_dead[i] = true;
                if let Some(d) = op_data {
                    c.instr_dead[d] = true;
                }
            }
            op_data = None;
        }
    }

    // Liveness spreads back to the definitions of what is used.
    loop {
        let mut progressed = false;
        while let Some(i) = c.instr_work.iter().position(|&w| w) {
            progressed = true;
            c.instr_work[i] = false;
            c.instr_dead[i] = false;
            c.add_operands(&lines[i], &ssa.ops[i], true);
            if i + 1 < n
                && (lines[i + 1].op == "OP_DATA"
                    || (lines[i].op == "NEW" && lines[i + 1].op == "DO_FCALL"))
            {
                c.instr_dead[i + 1] = false;
                c.add_operands(&lines[i + 1], &ssa.ops[i + 1], true);
            }
        }
        while let Some(v) = c.phi_work.iter().position(|&w| w) {
            progressed = true;
            c.phi_work[v] = false;
            c.phi_dead[v] = false;
            c.phi_work_no_val[v] = false;
            if let Def::Phi(b, j) = c.def[v] {
                for s in phi_sources(&ssa.phis[b][j]) {
                    c.add(s, true);
                }
            }
        }
        if !progressed {
            break;
        }
    }

    // The dead instructions go.
    let mut removed = vec![false; n];
    let mut changed = false;
    for i in 0..n {
        if c.instr_dead[i] {
            changed |= dce_instr(&mut c, lines, &mut ssa.ops, &mut ssa.phis, &mut removed, i);
        }
    }

    // A phi whose value only a no-value use reads stays, and so do the
    // phis it reads.
    while let Some(v) = c.phi_work_no_val.iter().position(|&w| w) {
        c.phi_work_no_val[v] = false;
        c.phi_dead[v] = false;
        if let Def::Phi(b, j) = c.def[v] {
            for s in phi_sources(&ssa.phis[b][j]) {
                c.add_no_val(s);
            }
        }
    }

    // The dead phis go, and those all of whose sources are one variable
    // (`try_remove_trivial_phi`).
    for b in 0..ssa.phis.len() {
        let mut j = 0;
        while j < ssa.phis[b].len() {
            let p = &ssa.phis[b][j];
            let v = p.ssa;
            if c.phi_dead[v as usize] {
                ssa.phis[b].remove(j);
                remove_uses_of_var(ssa, v);
                continue;
            }
            if p.pi.is_none() {
                let mut common: Option<u32> = None;
                let mut trivial = true;
                for s in p.sources.iter().flatten().copied().filter(|&s| s != v) {
                    match common {
                        None => common = Some(s),
                        Some(c0) if c0 != s => {
                            trivial = false;
                            break;
                        }
                        Some(_) => {}
                    }
                }
                if let (true, Some(src)) = (trivial, common) {
                    ssa.phis[b].remove(j);
                    rename_uses(&mut ssa.ops, &mut ssa.phis, v, src);
                    continue;
                }
            }
            j += 1;
        }
    }
    changed
}

/// `zend_ssa_remove_uses_of_var`.
pub(super) fn remove_uses_of_var(ssa: &mut Ssa, v: u32) {
    for op in &mut ssa.ops {
        for u in [&mut op.op1_use, &mut op.op2_use, &mut op.result_use] {
            if *u == Some(v) {
                *u = None;
            }
        }
    }
    for p in ssa.phis.iter_mut().flatten() {
        for s in &mut p.sources {
            if *s == Some(v) {
                *s = None;
            }
        }
    }
}

/// The sources of phi `p` (a pi's is its first).
fn phi_sources(p: &super::Phi) -> Vec<u32> {
    let srcs: &[Option<u32>] = if p.pi.is_some() {
        &p.sources[..p.sources.len().min(1)]
    } else {
        &p.sources
    };
    srcs.iter().flatten().copied().collect()
}

/// The oplines still using SSA variable `v`, and whether a phi does.
fn uses_of(ops: &[SsaOp], removed: &[bool], phis: &[Vec<super::Phi>], v: u32) -> (usize, bool) {
    let n = ops
        .iter()
        .zip(removed)
        .filter(|(op, &r)| {
            !r && (op.op1_use == Some(v) || op.op2_use == Some(v) || op.result_use == Some(v))
        })
        .count();
    let phi = phis.iter().flatten().any(|p| p.sources.contains(&Some(v)));
    (n, phi)
}

/// `try_remove_var_def`: when opline `k` is the only user of temporary
/// `v`, made by an instruction that has its effect anyway, that
/// instruction stops making it.
fn try_remove_var_def(
    c: &mut Ctx<'_>,
    lines: &mut [ZLine],
    ops: &mut [SsaOp],
    removed: &[bool],
    phis: &[Vec<super::Phi>],
    v: u32,
) -> bool {
    let (users, phi) = uses_of(ops, removed, phis, v);
    if users != 1 || phi {
        return false;
    }
    let Def::Op(d) = c.def[v as usize] else {
        return false;
    };
    if ops[d].result_def != Some(v) {
        return false;
    }
    if !matches!(
        lines[d].op,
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
    ) {
        return false;
    }
    lines[d].res = Z::Unused;
    lines[d].res_var = false;
    ops[d].result_def = None;
    c.def[v as usize] = Def::None;
    true
}

/// `dce_instr`: removes dead opline `k`, or makes it the `FREE` of a
/// temporary it uses that is not dead. Returns whether it changed.
fn dce_instr(
    c: &mut Ctx<'_>,
    lines: &mut [ZLine],
    ops: &mut [SsaOp],
    phis: &mut [Vec<super::Phi>],
    removed: &mut [bool],
    k: usize,
) -> bool {
    let l = &lines[k];
    if l.op == "NOP" {
        return false;
    }
    let op = ops[k];
    // `is_free_of_live_var`: a `FREE` is only dead with what it frees.
    if matches!(l.op, "FREE" | "FE_FREE") {
        if let Some(u) = op.op1_use {
            let ty = c.ty(u);
            let plain =
                l.op == "FREE" && ty & (t::REF | t::ANY | t::UNDEF) != 0 && !may_be_refcounted(ty);
            if !plain && !c.is_var_dead(u) {
                return false;
            }
        }
    }
    let mut free: Option<(u32, Z, bool)> = None;
    if is_tmp(&l.op1) {
        if let Some(u) = op.op1_use {
            if !c.is_var_dead(u)
                && !try_remove_var_def(c, lines, ops, removed, phis, u)
                && may_be_refcounted(c.ty(u))
                && !matches!(lines[k].op, "CASE" | "CASE_STRICT" | "COPY_TMP")
            {
                free = Some((u, lines[k].op1.clone(), lines[k].op1_var));
            }
        }
    }
    if is_tmp(&lines[k].op2) {
        if let Some(u) = op.op2_use {
            if !c.is_var_dead(u)
                && !try_remove_var_def(c, lines, ops, removed, phis, u)
                && may_be_refcounted(c.ty(u))
            {
                if free.is_some() {
                    // Two temporaries cannot both be freed: it stays.
                    c.instr_dead[k] = false;
                    return false;
                }
                free = Some((u, lines[k].op2.clone(), lines[k].op2_var));
            }
        }
    }
    // `zend_ssa_rename_defs_of_instr`: what read a definition reads the
    // value before it; then `zend_ssa_remove_instr`.
    for (d, u) in [
        (op.op1_def, op.op1_use),
        (op.op2_def, op.op2_use),
        (op.result_def, op.result_use),
    ] {
        let Some(d) = d else {
            continue;
        };
        if let Some(u) = u {
            rename_uses(ops, phis, d, u);
        }
        if let Some(x) = c.def.get_mut(d as usize) {
            *x = Def::None;
        }
    }
    let lineno = lines[k].lineno;
    removed[k] = true;
    ops[k] = SsaOp::default();
    match free {
        Some((u, z, is_var)) => {
            let mut fr = ZLine::new("FREE").a(z);
            fr.op1_var = is_var;
            fr.lineno = lineno;
            lines[k] = fr;
            removed[k] = false;
            ops[k] = SsaOp {
                op1_use: Some(u),
                ..SsaOp::default()
            };
        }
        None => {
            lines[k] = ZLine::new("NOP");
        }
    }
    true
}

/// `zend_ssa_rename_var_uses`: every use of `old` becomes one of `new`.
pub(super) fn rename_uses(ops: &mut [SsaOp], phis: &mut [Vec<super::Phi>], old: u32, new: u32) {
    for op in ops.iter_mut() {
        for u in [&mut op.op1_use, &mut op.op2_use, &mut op.result_use] {
            if *u == Some(old) {
                *u = Some(new);
            }
        }
    }
    for p in phis.iter_mut().flatten() {
        for s in &mut p.sources {
            if *s == Some(old) {
                *s = Some(new);
            }
        }
    }
}
