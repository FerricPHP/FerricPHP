// Derived from php-src Zend/Optimizer/sccp.c. Similarity metric to original: 30%
//   Copyright © The PHP Group and Contributors. Authors: Nikita Popov <nikic@php.net>, Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause

//! Constant strings folded through a function's variables, the part of
//! `Zend/Optimizer/sccp.c` that string building needs: a text put together
//! from literals over several statements (concatenations, interpolated
//! strings, lists handed to `implode()`) becomes one literal
//! (`ct_eval_binary_op`, `ZEND_ROPE_*`, `ct_eval_add_array_elem`,
//! `ct_eval_func_call`).
//!
//! The walk is linear. A variable is followed only when every op naming it
//! is known to read it or to assign it by value; its value is forgotten
//! where paths meet, unless all its assignments are in the function's first
//! straight run of ops, which every later op comes after.

use super::{add_literal, compute_targets, cv_index, make_nop};
use crate::zend_compile::ZendCompile;
use crate::zend_op::{op, ZendOp, IS_CONST, IS_CV, IS_TMP_VAR, IS_UNUSED};
use php_runtime::{Kind, Value, ZStr};

/// The longest text folded into a literal.
const MAX_TEXT: usize = 1 << 16;

/// What an op does to a compiled variable it names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Touch {
    /// Reads its value.
    Read,
    /// Gives it another value (not through a reference).
    Write,
    /// Anything else: the variable is not followed.
    Other,
}

/// What `o` (after `prev`) does to a compiled variable as its first operand.
fn touch_op1(o: &ZendOp, prev: u8) -> Touch {
    match o.opcode {
        op::ASSIGN
        | op::ASSIGN_OP
        | op::ASSIGN_DIM
        | op::ASSIGN_DIM_OP
        | op::ASSIGN_OBJ
        | op::ASSIGN_OBJ_OP
        | op::PRE_INC
        | op::PRE_DEC
        | op::POST_INC
        | op::POST_DEC => Touch::Write,
        // (Bit 0: the element is a reference to the variable.)
        op::INIT_ARRAY | op::ADD_ARRAY_ELEMENT if o.extended_value & 1 == 0 => Touch::Read,
        op::OP_DATA
            if matches!(
                prev,
                op::ASSIGN_DIM
                    | op::ASSIGN_DIM_OP
                    | op::ASSIGN_OBJ
                    | op::ASSIGN_OBJ_OP
                    | op::FRAMELESS_ICALL_3
                    | op::ISSET_ISEMPTY_DIM2
            ) =>
        {
            Touch::Read
        }
        op::ECHO
        | op::RETURN
        | op::SEND_VAR
        | op::QM_ASSIGN
        | op::CAST
        | op::STRLEN
        | op::COUNT
        | op::TYPE_CHECK
        | op::BOOL
        | op::BOOL_NOT
        | op::JMPZ
        | op::JMPNZ
        | op::JMPZ_EX
        | op::JMPNZ_EX
        | op::ISSET_ISEMPTY_CV
        | op::ISSET_ISEMPTY_DIM2
        | op::FE_RESET_R
        | op::FRAMELESS_ICALL_1 => Touch::Read,
        _ if reads_both(o.opcode) => Touch::Read,
        _ => Touch::Other,
    }
}

/// The ops that only read both their operands.
fn reads_both(opcode: u8) -> bool {
    matches!(
        opcode,
        op::CONCAT
            | op::FAST_CONCAT
            | op::ROPE_INIT
            | op::ROPE_ADD
            | op::ROPE_END
            | op::ADD
            | op::SUB
            | op::MUL
            | op::DIV
            | op::MOD
            | op::IS_IDENTICAL
            | op::IS_NOT_IDENTICAL
            | op::IS_EQUAL
            | op::IS_NOT_EQUAL
            | op::IS_SMALLER
            | op::IS_SMALLER_OR_EQUAL
            | op::CASE
            | op::CASE_STRICT
            | op::FETCH_DIM_R
            | op::FETCH_DIM_IS
            | op::FETCH_OBJ_R
            | op::FETCH_OBJ_IS
            | op::ISSET_ISEMPTY_DIM_OBJ
            | op::ISSET_ISEMPTY_PROP_OBJ
            | op::IN_ARRAY
            | op::ARRAY_KEY_EXISTS
            | op::FRAMELESS_ICALL_2
            | op::FRAMELESS_ICALL_3
    )
}

/// What `o` does to a compiled variable as its second operand.
fn touch_op2(o: &ZendOp) -> Touch {
    match o.opcode {
        op::ASSIGN
        | op::ASSIGN_OP
        | op::ASSIGN_DIM
        | op::ASSIGN_DIM_OP
        | op::ASSIGN_OBJ
        | op::ASSIGN_OBJ_OP
        | op::INIT_ARRAY
        | op::ADD_ARRAY_ELEMENT
        | op::ISSET_ISEMPTY_DIM2
        | op::FETCH_DIM_W
        | op::FETCH_DIM_RW
        | op::UNSET_DIM => Touch::Read,
        op::FE_FETCH_R => Touch::Write,
        _ if reads_both(o.opcode) => Touch::Read,
        _ => Touch::Other,
    }
}

/// The text of a string or an integer.
fn text(v: &Value) -> Option<ZStr> {
    match v.kind() {
        Kind::Str(s) => Some(s.clone()),
        Kind::Int(n) => Some(ZStr::from(n.to_string().into_bytes())),
        _ => None,
    }
}

/// What a temporary of the current run holds.
enum Tmp {
    /// A constant, made by the `QM_ASSIGN` at this op.
    Lit(usize, Value),
    /// A rope of constant parts so far, and its ops.
    Rope(Vec<usize>, Vec<u8>),
    /// A list of constants without keys so far, and its ops.
    List(Vec<usize>, Vec<Value>),
}

/// The walk's state.
struct Fold {
    /// The value of each followed variable.
    vars: Vec<Option<Value>>,
    /// Whether each variable is followed.
    follow: Vec<bool>,
    tmps: Vec<(u32, Tmp)>,
    /// How many ops define and how many read each temporary.
    defs: Vec<u32>,
    uses: Vec<u32>,
    changed: bool,
}

impl Fold {
    /// Whether temporary `t` has one definition and one read.
    fn single(&self, t: u32) -> bool {
        let t = t as usize;
        self.defs.get(t) == Some(&1) && self.uses.get(t) == Some(&1)
    }

    fn take(&mut self, t: u32) -> Option<Tmp> {
        let at = self.tmps.iter().position(|(n, _)| *n == t)?;
        Some(self.tmps.swap_remove(at).1)
    }

    /// The constant an operand is known to hold.
    fn known(&self, c: &ZendCompile, ty: u8, node: u32) -> Option<Value> {
        match ty {
            IS_CONST => c.literals.get(node as usize).cloned(),
            IS_CV => self.vars.get(cv_index(node, self.vars.len())?)?.clone(),
            IS_TMP_VAR => self.tmps.iter().find_map(|(n, t)| match t {
                Tmp::Lit(_, v) if *n == node => Some(v.clone()),
                _ => None,
            }),
            _ => None,
        }
    }

    /// The operand is replaced by a literal: what made the temporary goes.
    fn release(&mut self, c: &mut ZendCompile, ty: u8, node: u32) {
        if ty == IS_TMP_VAR {
            if let Some(Tmp::Lit(at, _)) = self.take(node) {
                make_nop(&mut c.ops[at]);
            }
        }
    }

    /// The first operand of op `i` becomes the literal `v`.
    fn set_op1(&mut self, c: &mut ZendCompile, i: usize, v: Value) {
        let (ty, node) = (c.ops[i].op1_type, c.ops[i].op1);
        if ty != IS_CONST {
            self.release(c, ty, node);
            c.ops[i].op1 = add_literal(&mut c.literals, v);
            c.ops[i].op1_type = IS_CONST;
            self.changed = true;
        }
    }

    /// The second operand of op `i` becomes the literal `v`.
    fn set_op2(&mut self, c: &mut ZendCompile, i: usize, v: Value) {
        let (ty, node) = (c.ops[i].op2_type, c.ops[i].op2);
        if ty != IS_CONST {
            self.release(c, ty, node);
            c.ops[i].op2 = add_literal(&mut c.literals, v);
            c.ops[i].op2_type = IS_CONST;
            self.changed = true;
        }
    }

    /// Op `i` only gives its result the constant `s`.
    fn becomes(&mut self, c: &mut ZendCompile, i: usize, s: Vec<u8>) {
        let v = Value::Str(ZStr::from(s));
        let (ty1, node1) = (c.ops[i].op1_type, c.ops[i].op1);
        let (ty2, node2) = (c.ops[i].op2_type, c.ops[i].op2);
        self.release(c, ty1, node1);
        self.release(c, ty2, node2);
        let lit = add_literal(&mut c.literals, v.clone());
        let o = &mut c.ops[i];
        o.opcode = op::QM_ASSIGN;
        (o.op1_type, o.op1) = (IS_CONST, lit);
        (o.op2_type, o.op2) = (IS_UNUSED, 0);
        o.extended_value = 0;
        self.holds(o.result_type, o.result, i, v);
        self.changed = true;
    }

    /// The result of the `QM_ASSIGN` at op `i` is the constant `v`.
    fn holds(&mut self, ty: u8, node: u32, i: usize, v: Value) {
        if ty == IS_TMP_VAR && self.single(node) {
            self.tmps.push((node, Tmp::Lit(i, v)));
        }
    }

    fn concat(&mut self, c: &mut ZendCompile, i: usize) {
        let o = &c.ops[i];
        let a = self.known(c, o.op1_type, o.op1).as_ref().and_then(text);
        let b = self.known(c, o.op2_type, o.op2).as_ref().and_then(text);
        match (a, b) {
            (Some(a), Some(b)) if a.len() + b.len() <= MAX_TEXT => {
                let both = [a.as_bytes(), b.as_bytes()].concat();
                self.becomes(c, i, both);
            }
            (Some(a), None) => self.set_op1(c, i, Value::Str(a)),
            (None, Some(b)) => self.set_op2(c, i, Value::Str(b)),
            _ => {}
        }
    }

    fn rope(&mut self, c: &mut ZendCompile, i: usize) {
        let o = &c.ops[i];
        let (opcode, op1, result) = (o.opcode, o.op1, o.result);
        let part = self.known(c, o.op2_type, o.op2).as_ref().and_then(text);
        let mut so_far = match opcode {
            op::ROPE_INIT => Some((Vec::new(), Vec::new())),
            _ => match self.take(op1) {
                Some(Tmp::Rope(ops, s)) => Some((ops, s)),
                _ => None,
            },
        };
        let Some(part) = part else { return };
        self.set_op2(c, i, Value::Str(part.clone()));
        let Some((mut ops, mut s)) = so_far.take() else {
            return;
        };
        s.extend_from_slice(part.as_bytes());
        if s.len() > MAX_TEXT {
            return;
        }
        if opcode == op::ROPE_END {
            for at in ops {
                make_nop(&mut c.ops[at]);
            }
            self.becomes(c, i, s);
        } else {
            ops.push(i);
            self.tmps.push((result, Tmp::Rope(ops, s)));
        }
    }

    fn element(&mut self, c: &mut ZendCompile, i: usize) {
        let o = &c.ops[i];
        let (opcode, result, keyed) = (o.opcode, o.result, o.op2_type != IS_UNUSED);
        let value = if o.extended_value & 1 == 0 {
            self.known(c, o.op1_type, o.op1).filter(is_text)
        } else {
            None
        };
        let so_far = match opcode {
            op::INIT_ARRAY => Some((Vec::new(), Vec::new())),
            _ => match self.take(result) {
                Some(Tmp::List(ops, items)) => Some((ops, items)),
                _ => None,
            },
        };
        let Some(value) = value else { return };
        self.set_op1(c, i, value.clone());
        if let (Some((mut ops, mut items)), false) = (so_far, keyed) {
            ops.push(i);
            items.push(value);
            self.tmps.push((result, Tmp::List(ops, items)));
        }
    }

    /// `implode($glue, $list)` of constants.
    fn implode(&mut self, c: &mut ZendCompile, i: usize) {
        let o = &c.ops[i];
        let (ty2, node2) = (o.op2_type, o.op2);
        let glue = match self.known(c, o.op1_type, o.op1) {
            Some(g) if g.as_str().is_some() => g,
            _ => return,
        };
        if ty2 != IS_TMP_VAR || self.uses.get(node2 as usize) != Some(&1) {
            return;
        }
        let Some(Tmp::List(ops, items)) = self.take(node2) else {
            return;
        };
        if self.defs.get(node2 as usize).copied() != u32::try_from(ops.len()).ok() {
            return;
        }
        let mut s = Vec::new();
        for (n, item) in items.iter().enumerate() {
            if n > 0 {
                s.extend_from_slice(glue.as_str().map_or(&[], |g| g.as_bytes()));
            }
            if let Some(t) = text(item) {
                s.extend_from_slice(t.as_bytes());
            }
            if s.len() > MAX_TEXT {
                return;
            }
        }
        for at in ops {
            make_nop(&mut c.ops[at]);
        }
        self.becomes(c, i, s);
    }

    fn assign(&mut self, c: &mut ZendCompile, i: usize) {
        let o = &c.ops[i];
        let (ty2, var) = (o.op2_type, cv_index(o.op1, self.vars.len()));
        let value = self.known(c, ty2, o.op2).filter(is_text);
        if let (IS_TMP_VAR, Some(v)) = (ty2, &value) {
            self.set_op2(c, i, v.clone());
        }
        if let Some(var) = var {
            self.vars[var] = value.filter(|_| self.follow[var]);
        }
    }
}

/// A string or an integer: the constants followed.
fn is_text(v: &Value) -> bool {
    matches!(v.kind(), Kind::Str(_) | Kind::Int(_))
}

/// Whether the function may have anything to fold: a string assigned to a
/// variable and an op joining strings, and no code that reaches its
/// variables by name.
fn worth_a_walk(c: &ZendCompile) -> bool {
    if c.function_name.is_empty() || !c.const_expr_ranges.is_empty() || c.vars.is_empty() {
        return false;
    }
    let assigned = c.ops.iter().any(|o| {
        o.opcode == op::ASSIGN
            && o.op1_type == IS_CV
            && o.op2_type == IS_CONST
            && c.literals.get(o.op2 as usize).is_some_and(is_text)
    });
    if !assigned {
        return false;
    }
    let mut joined = false;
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
            op::CONCAT | op::FAST_CONCAT | op::ROPE_INIT | op::ROPE_ADD | op::ROPE_END => {
                joined |= o.op1_type == IS_CV || o.op2_type == IS_CV;
            }
            _ => {}
        }
    }
    joined
        && !c.literals.iter().any(|v| {
            v.as_str()
                .is_some_and(|s| s.as_bytes().eq_ignore_ascii_case(b"extract"))
        })
}

/// Folds the function's constant strings (see the module documentation);
/// whether anything changed.
pub(super) fn fold(c: &mut ZendCompile) -> bool {
    if !worth_a_walk(c) {
        return false;
    }
    let nvars = c.vars.len();
    let targets = compute_targets(c);
    let mut f = Fold {
        vars: vec![None; nvars],
        follow: vec![true; nvars],
        tmps: Vec::new(),
        defs: vec![0; c.t as usize],
        uses: vec![0; c.t as usize],
        changed: false,
    };
    for (var, &by_ref) in c.ref_params.iter().enumerate().take(nvars) {
        f.follow[var] = !by_ref;
    }
    // The first run of ops: no path enters or leaves it before its end.
    let first = (0..c.ops.len())
        .find(|&i| targets[i] || (i > 0 && leaves_the_run(c.ops[i - 1].opcode)))
        .unwrap_or(c.ops.len());
    let mut written_later = vec![false; nvars];
    let mut prev = op::NOP;
    for (i, o) in c.ops.iter().enumerate() {
        let mut var = |node: u32, touch: Touch| {
            if let Some(v) = cv_index(node, nvars) {
                match touch {
                    Touch::Read => {}
                    Touch::Write => written_later[v] |= i >= first,
                    Touch::Other => f.follow[v] = false,
                }
            }
        };
        if o.opcode == op::NOP {
            continue;
        }
        if o.op1_type == IS_CV {
            var(o.op1, touch_op1(o, prev));
        }
        if o.op2_type == IS_CV {
            var(o.op2, touch_op2(o));
        }
        if o.result_type == IS_CV {
            var(o.result, Touch::Write);
        }
        let count = |ty: u8, t: u32, of: &mut Vec<u32>| {
            if let (IS_TMP_VAR, Some(n)) = (ty, of.get_mut(t as usize)) {
                *n += 1;
            }
        };
        count(o.op1_type, o.op1, &mut f.uses);
        count(o.op2_type, o.op2, &mut f.uses);
        count(o.result_type, o.result, &mut f.defs);
        prev = o.opcode;
    }

    let mut lasting: Vec<Option<Value>> = vec![None; nvars];
    for i in 0..c.ops.len() {
        if i == first {
            for var in 0..nvars {
                if !written_later[var] {
                    lasting[var].clone_from(&f.vars[var]);
                }
            }
        }
        if targets[i] {
            f.vars.clone_from(&lasting);
            f.tmps.clear();
        }
        let o = c.ops[i];
        match o.opcode {
            op::NOP => continue,
            op::CONCAT | op::FAST_CONCAT => f.concat(c, i),
            op::ROPE_INIT | op::ROPE_ADD | op::ROPE_END => f.rope(c, i),
            op::INIT_ARRAY | op::ADD_ARRAY_ELEMENT => f.element(c, i),
            op::QM_ASSIGN => {
                if let Some(v) = f.known(c, o.op1_type, o.op1).filter(is_text) {
                    f.set_op1(c, i, v.clone());
                    f.holds(o.result_type, o.result, i, v);
                }
            }
            op::FRAMELESS_ICALL_2
                if crate::zend_execute::FLF_FUNCTIONS
                    .get(o.extended_value as usize)
                    .is_some_and(|&(name, _)| name == "implode") =>
            {
                f.implode(c, i);
            }
            op::ASSIGN if o.op1_type == IS_CV => f.assign(c, i),
            _ => {
                if o.op1_type == IS_CV && touch_op1(&o, op::NOP) == Touch::Write {
                    if let Some(v) = cv_index(o.op1, nvars) {
                        f.vars[v] = None;
                    }
                }
                if o.op2_type == IS_CV && touch_op2(&o) == Touch::Write {
                    if let Some(v) = cv_index(o.op2, nvars) {
                        f.vars[v] = None;
                    }
                }
            }
        }
        if o.result_type == IS_CV {
            if let Some(v) = cv_index(o.result, nvars) {
                f.vars[v] = None;
            }
        }
    }
    f.changed
}

/// Whether the op after an op may be reached without it, or not reached
/// after it.
fn leaves_the_run(opcode: u8) -> bool {
    matches!(
        opcode,
        op::JMP
            | op::JMPZ
            | op::JMPNZ
            | op::JMPZ_EX
            | op::JMPNZ_EX
            | op::JMP_SET
            | op::JMP_NULL
            | op::JMP_FRAMELESS
            | op::COALESCE
            | op::ASSERT_CHECK
            | op::BIND_INIT_STATIC_OR_JMP
            | op::FE_RESET_R
            | op::FE_RESET_RW
            | op::FE_FETCH_R
            | op::FE_FETCH_RW
            | op::SWITCH_LONG
            | op::SWITCH_STRING
            | op::MATCH
            | op::RETURN
            | op::RETURN_BY_REF
            | op::GENERATOR_RETURN
            | op::THROW
            | op::FAST_CALL
            | op::FAST_RET
            | op::CATCH
    )
}

#[cfg(test)]
mod tests {
    use crate::zend_compile::ZendCompile;
    use crate::zend_op::{op, IS_CONST};
    use php_runtime::ZStr;

    /// The ops of the one function of `src` after the optimizer, and the
    /// literal its `return` gives, if it is one.
    fn optimized(src: &str) -> (Vec<u8>, Option<String>) {
        let p = php_parser::parse(src.as_bytes(), &php_parser::ParseOptions::default())
            .expect("parses");
        let mut c = ZendCompile::compile_script(&p.statements).expect("compiles");
        let mut f = c.functions.remove(0).1;
        crate::zend_opt::optimize(&mut f, 0x7FFE_BFFF, &[]);
        let ret = f
            .ops
            .iter()
            .find(|o| o.opcode == op::RETURN && o.op1_type == IS_CONST)
            .and_then(|o| f.literals[o.op1 as usize].as_str())
            .map(ZStr::to_string_lossy);
        (f.ops.iter().map(|o| o.opcode).collect(), ret)
    }

    #[test]
    fn a_text_built_from_literals_is_one_literal() {
        let (ops, ret) = optimized(
            "<?php function f() { $a = 'x'; $b = '[' . $a . ']'; $c = \"{$a}1$b\"; return $c . $b . 7; }",
        );
        assert_eq!(ret.as_deref(), Some("x1[x][x]7"));
        assert!(!ops.contains(&op::CONCAT) && !ops.contains(&op::ROPE_INIT));
    }

    /// A condition of `&&` and `||` is plain jumps (`JMPZ_EX`, `BOOL` and
    /// the test of their result gone); a value of them keeps its result.
    #[test]
    fn a_condition_is_plain_jumps() {
        let (ops, _) = optimized(
            "<?php function f($a, $b, $c) { if ((!$a || $b === 2) && isset($c)) { echo 1; } }",
        );
        assert!(!ops.contains(&op::JMPZ_EX) && !ops.contains(&op::JMPNZ_EX));
        assert!(!ops.contains(&op::BOOL) && !ops.contains(&op::BOOL_NOT));
        let (ops, _) = optimized("<?php function f($a, $b) { return $a && $b; }");
        assert!(ops.contains(&op::JMPZ_EX) && ops.contains(&op::BOOL));
    }

    #[test]
    fn a_variable_something_else_may_change_is_not_followed() {
        for src in [
            "<?php function f() { $a = 'x'; $r = &$a; $r = 'y'; return $a . 'z'; }",
            "<?php function f($c) { $a = 'x'; if ($c) { $a = 'y'; } return $a . 'z'; }",
            "<?php function f() { static $a; $a = 'x'; return $a . 'z'; }",
            "<?php function f() { $a = 'x'; include 'q'; return $a . 'z'; }",
        ] {
            assert_eq!(optimized(src).1, None, "{src}");
        }
    }
}
