// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Lowering of a [`crate::zend_execute::OpArray`] (C's `zend_op` array) directly
//! to [`ZLine`] for `opcache.opt_debug_level` dumps (`zend_dump_op_array`),
//! with zero dependency on the legacy `opcode::Op` instruction set.

#![allow(clippy::too_many_lines)]

use super::lower::{Lowered, Resolver};
use super::model::{StackOf, ZLine, Z};
use crate::class::ClassDecl;
use crate::func::UserFunction;
use crate::zend_execute::{OpArray as ZendOpArray, FLF_FUNCTIONS};
use crate::zend_op::{
    ex_var_to_num, op, rt_constant, zend_get_opcode_name, ZendOp, IS_CONST, IS_CV, IS_TMP_VAR,
    IS_UNUSED, IS_VAR,
};
use php_runtime::{Kind, Value, ZStr};

/// `ZEND_LAST_CATCH`.
const ZEND_LAST_CATCH: u32 = 1;
/// `ZEND_FREE_ON_RETURN`.
const ZEND_FREE_ON_RETURN: u32 = 1;
/// `ZEND_ISEMPTY`.
const ZEND_ISEMPTY: u32 = 1;
/// `ZEND_ARRAY_ELEMENT_REF`.
const ZEND_ARRAY_ELEMENT_REF: u32 = 1;
/// `ZEND_ARRAY_SIZE_SHIFT`.
const ZEND_ARRAY_SIZE_SHIFT: u32 = 2;
/// `ZEND_BIND_REF`.
const ZEND_BIND_REF: u32 = 1;
/// `ZEND_RETURNS_FUNCTION` / `ZEND_RETURNS_VALUE`.
const ZEND_RETURNS_FUNCTION: u32 = 1;
const ZEND_RETURNS_VALUE: u32 = 2;
/// `ZEND_FETCH_REF`.
const ZEND_FETCH_REF: u32 = 1;
/// `ZEND_FETCH_GLOBAL` / `ZEND_FETCH_LOCAL` / `ZEND_FETCH_GLOBAL_LOCK`.
const ZEND_FETCH_GLOBAL: u32 = 1 << 1;
const ZEND_FETCH_LOCAL: u32 = 1 << 2;
const ZEND_FETCH_GLOBAL_LOCK: u32 = 1 << 3;
/// `ZEND_FETCH_CLASS_*`.
const ZEND_FETCH_CLASS_SELF: u32 = 1;
const ZEND_FETCH_CLASS_PARENT: u32 = 2;
const ZEND_FETCH_CLASS_STATIC: u32 = 3;
const ZEND_FETCH_CLASS_MASK: u32 = 0x0f;
const ZEND_FETCH_CLASS_NO_AUTOLOAD: u32 = 0x80;
const ZEND_FETCH_CLASS_SILENT: u32 = 0x0100;
const ZEND_FETCH_CLASS_EXCEPTION: u32 = 0x0200;

/// Returns the jump targets (in `ZendOp` indices) of `opline` at index `at`.
fn zend_op_targets(ops: &[ZendOp], at: usize) -> Vec<u32> {
    let o = &ops[at];
    let decode = |node: u32| -> u32 { decode_jmp(at, node) };
    let mut out = Vec::new();
    match o.opcode {
        op::JMP | op::FAST_CALL => out.push(decode(o.op1)),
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
        | op::ASSERT_CHECK => out.push(decode(o.op2)),
        op::CATCH if o.extended_value & ZEND_LAST_CATCH == 0 => out.push(decode(o.op2)),
        op::FE_FETCH_R | op::FE_FETCH_RW => out.push(decode(o.extended_value)),
        op::SWITCH_LONG | op::SWITCH_STRING | op::MATCH => {
            if o.op2_type == IS_CONST {
                // SAFETY: `o` is inside `ops` of a valid `OpBlock`.
                let v = unsafe { &*rt_constant(std::ptr::from_ref(o), o.op2) };
                if let Some(arr) = v.as_array() {
                    for (_, tgt) in arr.iter() {
                        if let Some(off) = tgt.as_int() {
                            #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
                            out.push(decode(off as u32));
                        }
                    }
                }
            }
            out.push(decode(o.extended_value));
        }
        _ => {}
    }
    out
}

/// Decodes a `pass_two` relative byte jump offset at op index `at` into a
/// `ZendOp` index.
#[allow(
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation
)]
fn decode_jmp(at: usize, node: u32) -> u32 {
    let delta = (node as i32 as isize) / (size_of::<ZendOp>() as isize);
    (at as isize + delta).max(0) as u32
}

/// The dynamic function decl indices declared by `func`'s `ZendOp` array
/// (`DECLARE_FUNCTION`, `DECLARE_LAMBDA_FUNCTION`), sorted and deduplicated.
pub(crate) fn dyn_defs_of_zend(func: &UserFunction) -> Vec<u32> {
    let Some(oa) = func.code.zend.get() else {
        return Vec::new();
    };
    let mut v: Vec<u32> = oa
        .block
        .ops()
        .iter()
        .filter_map(|o| match o.opcode {
            op::DECLARE_FUNCTION | op::DECLARE_LAMBDA_FUNCTION => Some(o.op2),
            _ => None,
        })
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Whether op `i` of `main`'s `ZendOp` array is a top-level statement (not
/// crossed by any jump in `main`).
fn is_top_level_zend(main: &UserFunction, i: usize) -> bool {
    if !main.name.is_empty() {
        return false;
    }
    let Some(oa) = main.code.zend.get() else {
        return false;
    };
    let ops = oa.block.ops();
    for at in 0..ops.len() {
        for t in zend_op_targets(ops, at) {
            let t = t as usize;
            if at.min(t) < i && i < at.max(t) {
                return false;
            }
        }
    }
    true
}

/// Whether class `d` declared by op `i` of `main` binds at compile time
/// (`zend_compile_class_decl`).
fn binds_early_zend(main: &UserFunction, i: usize, d: &ClassDecl, bound: &[Vec<u8>]) -> bool {
    let parent = d.parent.as_ref().map(|p| p.as_bytes().to_ascii_lowercase());
    is_top_level_zend(main, i)
        && d.kind != crate::class::ClassKind::Enum
        && d.interfaces.is_empty()
        && d.traits.is_empty()
        && parent.as_ref().is_none_or(|p| bound.contains(p))
}

/// The lower-case names of the classes `main` binds at compile time, in
/// declaration order, determined directly from `main.code.zend`.
pub(crate) fn early_bound_classes_zend(main: &UserFunction) -> Vec<Vec<u8>> {
    let Some(oa) = main.code.zend.get() else {
        return Vec::new();
    };
    let mut bound: Vec<Vec<u8>> = Vec::new();
    let ops = oa.block.ops();
    for (i, o) in ops.iter().enumerate() {
        if o.opcode != op::DECLARE_CLASS {
            continue;
        }
        let Some(d) = main
            .code
            .decls
            .classes
            .borrow()
            .get(o.extended_value as usize)
            .cloned()
        else {
            continue;
        };
        if binds_early_zend(main, i, &d, &bound) {
            bound.push(d.name.as_bytes().to_ascii_lowercase());
        }
    }
    bound
}

/// Formats `ZEND_FETCH_CLASS_*` flags (the text `zend_dump_class_fetch_type` prints).
fn class_fetch_flags(xv: u32) -> String {
    let mut s = String::new();
    match xv & ZEND_FETCH_CLASS_MASK {
        ZEND_FETCH_CLASS_SELF => s.push_str(" (self)"),
        ZEND_FETCH_CLASS_PARENT => s.push_str(" (parent)"),
        ZEND_FETCH_CLASS_STATIC => s.push_str(" (static)"),
        _ => {}
    }
    if xv & ZEND_FETCH_CLASS_NO_AUTOLOAD != 0 {
        s.push_str(" (no-autoload)");
    }
    if xv & ZEND_FETCH_CLASS_SILENT != 0 {
        s.push_str(" (silent)");
    }
    if xv & ZEND_FETCH_CLASS_EXCEPTION != 0 {
        s.push_str(" (exception)");
    }
    s
}

/// Formats `ZEND_CAST`'s `extended_value` (`IS_*` type code).
fn cast_type_text(xv: u32) -> &'static str {
    use php_runtime::value::ty;
    match xv as u8 {
        ty::NULL => " (null)",
        ty::LONG => " (long)",
        ty::DOUBLE => " (double)",
        ty::STRING => " (string)",
        ty::ARRAY => " (array)",
        ty::OBJECT => " (object)",
        _ => "",
    }
}

/// Formats `ZEND_TYPE_CHECK`'s `extended_value` (`MAY_BE_*` mask).
fn type_mask_text(mask: u32) -> String {
    let mut names = Vec::new();
    for (bit, name) in [
        (1u32 << 1, "null"),
        (1u32 << 2, "false"),
        (1u32 << 3, "true"),
        (1u32 << 4, "long"),
        (1u32 << 5, "double"),
        (1u32 << 6, "string"),
        (1u32 << 7, "array"),
        (1u32 << 8, "object"),
        (1u32 << 9, "resource"),
    ] {
        if mask & bit != 0 {
            names.push(name);
        }
    }
    if names.is_empty() {
        String::new()
    } else {
        format!(" ({})", names.join(", "))
    }
}

/// Formats `ZEND_ASSIGN*_OP`'s `extended_value` (sub-opcode).
fn assign_op_text(xv: u32) -> String {
    #[allow(clippy::cast_possible_truncation)]
    let sub = xv as u8;
    let name = zend_get_opcode_name(sub)
        .and_then(|n| n.strip_prefix("ZEND_"))
        .unwrap_or("ADD");
    format!(" ({name})")
}

/// Formats `ZEND_INCLUDE_OR_EVAL`'s `extended_value`.
fn include_kind_text(xv: u32) -> &'static str {
    match xv {
        1 => " (eval)",
        2 => " (include)",
        4 => " (include_once)",
        8 => " (require)",
        16 => " (require_once)",
        _ => "",
    }
}

/// Formats `ZEND_FETCH_*` / `ZEND_UNSET_VAR`'s scope flags.
fn fetch_scope_text(xv: u32) -> &'static str {
    if xv & ZEND_FETCH_GLOBAL_LOCK != 0 {
        " (global lock)"
    } else if xv & ZEND_FETCH_GLOBAL != 0 {
        " (global)"
    } else if xv & ZEND_FETCH_LOCAL != 0 {
        " (local)"
    } else {
        ""
    }
}

/// Lowers `func`'s `ZendOp` array (`func.code.zend`) directly to [`Lowered`].
pub(crate) fn lower_zend(
    func: &UserFunction,
    scope: Option<Vec<u8>>,
    dyn_defs: &[u32],
    res: &Resolver<'_>,
) -> Lowered {
    let Some(oa) = func.code.zend.get() else {
        return Lowered {
            lines: Vec::new(),
            first_z: Vec::new(),
        };
    };
    LowerZend {
        func,
        oa,
        scope,
        dyn_defs,
        res,
        lines: Vec::new(),
        first_z: Vec::new(),
        calls: Vec::new(),
    }
    .run()
}

struct PendingCall {
    /// Known return type mask for `DO_*CALL`.
    ret: Option<u32>,
}

struct LowerZend<'a> {
    func: &'a UserFunction,
    oa: &'a ZendOpArray,
    scope: Option<Vec<u8>>,
    dyn_defs: &'a [u32],
    res: &'a Resolver<'a>,
    lines: Vec<ZLine>,
    first_z: Vec<u32>,
    calls: Vec<PendingCall>,
}

impl<'a> LowerZend<'a> {
    fn run(mut self) -> Lowered {
        let ops = self.oa.block.ops();
        self.first_z.reserve(ops.len() + 1);
        for i in 0..ops.len() {
            self.first_z
                .push(u32::try_from(self.lines.len()).unwrap_or(u32::MAX));
            self.lower_one(i);
        }
        self.first_z
            .push(u32::try_from(self.lines.len()).unwrap_or(u32::MAX));
        // `zend_compile_try` allocates the `finally` call temporary before the
        // `try` body; record it in `pre` so uncompacted temp numbering matches
        // php-src when `PASS_9` is off (`gh18107_1`/`gh18107_2`).
        for tc in &self.oa.try_catch {
            if tc.finally_op != 0 {
                let is_fast_ret = |o: &&ZendOp| {
                    o.opcode == op::FAST_RET && o.op1_type & (IS_TMP_VAR | IS_VAR) != 0
                };
                if let Some(fin_op) = ops
                    .get(tc.finally_end as usize)
                    .filter(is_fast_ret)
                    .or_else(|| {
                        ops.get((tc.finally_end as usize).saturating_sub(1))
                            .filter(is_fast_ret)
                    })
                {
                    let fin_t = ex_var_to_num(fin_op.op1) - self.oa.last_var;
                    if let Some(&zi) = self.first_z.get(tc.try_op as usize) {
                        if let Some(l) = self.lines.get_mut(zi as usize) {
                            if !l.pre.contains(&fin_t) {
                                l.pre.push(fin_t);
                            }
                        }
                    }
                }
            }
        }
        Lowered {
            lines: self.lines,
            first_z: self.first_z,
        }
    }

    fn decode_operand(&self, o: &ZendOp, ty: u8, node: u32) -> (Z, bool) {
        match ty & 0x0f {
            IS_UNUSED => (Z::Unused, false),
            IS_CONST => {
                // SAFETY: `o` is in `self.oa.block.ops()`.
                let v = unsafe { (*rt_constant(std::ptr::from_ref(o), node)).clone() };
                (Z::Const(v), false)
            }
            IS_CV => (Z::Cv(ex_var_to_num(node)), false),
            IS_TMP_VAR => (Z::Tmp(ex_var_to_num(node) - self.oa.last_var), false),
            IS_VAR => (Z::Tmp(ex_var_to_num(node) - self.oa.last_var), true),
            _ => (Z::Unused, false),
        }
    }

    fn dyn_index(&self, idx: u32) -> u32 {
        self.dyn_defs
            .iter()
            .position(|&d| d == idx)
            .and_then(|p| u32::try_from(p).ok())
            .unwrap_or(idx)
    }

    fn lower_one(&mut self, i: usize) {
        let ops = self.oa.block.ops();
        let o = &ops[i];
        let op_name = zend_get_opcode_name(o.opcode)
            .and_then(|n| n.strip_prefix("ZEND_"))
            .unwrap_or("NOP");

        // Early-bound top-level class declarations are bound at compile time
        // in php-src and emit no `DECLARE_CLASS` opline.
        if o.opcode == op::DECLARE_CLASS && self.func.name.is_empty() {
            if let Some(d) = self
                .func
                .code
                .decls
                .classes
                .borrow()
                .get(o.extended_value as usize)
                .cloned()
            {
                let lc = d.name.as_bytes().to_ascii_lowercase();
                if self.res.bound.iter().any(|b| b == &lc) {
                    return;
                }
            }
        }

        let (op1, op1_var) = self.decode_operand(o, o.op1_type, o.op1);
        let (op2, op2_var) = self.decode_operand(o, o.op2_type, o.op2);
        let (res, res_var) = self.decode_operand(o, o.result_type, o.result);

        let mut line = ZLine::new(op_name);
        line.op1 = op1;
        line.op1_var = op1_var;
        line.op2 = op2;
        line.op2_var = op2_var;
        line.res = res;
        line.res_var = res_var;

        match o.opcode {
            op::JMP | op::FAST_CALL => {
                line.op1 = Z::Label(decode_jmp(i, o.op1));
            }
            op::FE_RESET_R | op::FE_RESET_RW => {
                line.op2 = Z::Label(decode_jmp(i, o.op2));
                if o.opcode == op::FE_RESET_RW
                    || (o.opcode == op::FE_RESET_R
                        && i >= 2
                        && ops[i - 1].opcode == op::INIT_ARRAY
                        && ops[i - 2].opcode == op::TYPE_ASSERT)
                {
                    line.res_var = true;
                }
            }
            op::JMPZ
            | op::JMPNZ
            | op::JMPZ_EX
            | op::JMPNZ_EX
            | op::JMP_SET
            | op::COALESCE
            | op::JMP_NULL
            | op::BIND_INIT_STATIC_OR_JMP => {
                line.op2 = Z::Label(decode_jmp(i, o.op2));
            }
            op::ASSERT_CHECK => {
                line.op1 = Z::Label(decode_jmp(i, o.op2));
                line.op2 = Z::Unused;
            }
            op::JMP_FRAMELESS => {
                line.op2 = Z::Label(decode_jmp(i, o.op2));
            }
            op::CATCH => {
                if o.extended_value & ZEND_LAST_CATCH == 0 {
                    line.op2 = Z::Label(decode_jmp(i, o.op2));
                } else {
                    line.op2 = Z::Unused;
                }
            }
            op::FE_FETCH_R | op::FE_FETCH_RW => {
                line.ext_jmp = Some(Z::Label(decode_jmp(i, o.extended_value)));
            }
            op::SWITCH_LONG | op::SWITCH_STRING | op::MATCH => {
                let mut jt = Vec::new();
                if let Z::Const(v) = &line.op2 {
                    if let Some(arr) = v.as_array() {
                        for (k, tgt) in arr.iter() {
                            if let Some(off) = tgt.as_int() {
                                let kv = k.to_value();
                                #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
                                jt.push((kv, Z::Label(decode_jmp(i, off as u32))));
                            }
                        }
                    }
                }
                line.op2 = Z::Unused;
                line.jt = Some(jt);
                line.ext_jmp = Some(Z::Label(decode_jmp(i, o.extended_value)));
            }
            op::CAST => {
                line.ext = cast_type_text(o.extended_value).to_string();
            }
            op::TYPE_CHECK => {
                line.ext = type_mask_text(o.extended_value);
            }
            op::ASSIGN_OP | op::ASSIGN_DIM_OP | op::ASSIGN_OBJ_OP | op::ASSIGN_STATIC_PROP_OP => {
                line.ext = assign_op_text(o.extended_value);
            }
            op::ISSET_ISEMPTY_CV
            | op::ISSET_ISEMPTY_THIS
            | op::ISSET_ISEMPTY_DIM_OBJ
            | op::ISSET_ISEMPTY_PROP_OBJ
            | op::ISSET_ISEMPTY_STATIC_PROP => {
                line.ext = if o.extended_value & ZEND_ISEMPTY != 0 {
                    " (empty)".to_string()
                } else {
                    " (isset)".to_string()
                };
                if o.opcode == op::ISSET_ISEMPTY_PROP_OBJ && o.op1_type == IS_UNUSED {
                    line.op1 = Z::Text("THIS".to_string());
                }
                if o.opcode == op::ISSET_ISEMPTY_STATIC_PROP && o.op2_type == IS_UNUSED {
                    line.op2 = Z::Text(class_fetch_flags(o.op2).trim().to_string());
                }
            }
            op::ISSET_ISEMPTY_VAR => {
                let scope = fetch_scope_text(o.extended_value);
                let kind = if o.extended_value & ZEND_ISEMPTY != 0 {
                    " (empty)"
                } else {
                    " (isset)"
                };
                line.ext = format!("{scope}{kind}");
            }
            op::FETCH_R
            | op::FETCH_W
            | op::FETCH_RW
            | op::FETCH_IS
            | op::FETCH_FUNC_ARG
            | op::FETCH_UNSET
            | op::UNSET_VAR => {
                line.ext = fetch_scope_text(o.extended_value).to_string();
            }
            op::INCLUDE_OR_EVAL => {
                line.ext = include_kind_text(o.extended_value).to_string();
            }
            op::ROPE_INIT | op::ROPE_ADD | op::ROPE_END => {
                line.xv = o.extended_value;
                line.ext = format!(" {}", o.extended_value);
            }
            op::INIT_ARRAY => {
                let size = o.extended_value >> ZEND_ARRAY_SIZE_SHIFT;
                let packed = (o.extended_value & 2) == 0;
                let mut ext = format!(" {size}");
                if packed {
                    ext.push_str(" (packed)");
                }
                if o.extended_value & ZEND_ARRAY_ELEMENT_REF != 0 {
                    ext.push_str(" (ref)");
                }
                line.ext = ext;
                if o.op2_type == IS_UNUSED {
                    line.op2 = Z::Text("NEXT".to_string());
                }
            }
            op::ADD_ARRAY_ELEMENT => {
                if o.extended_value & ZEND_ARRAY_ELEMENT_REF != 0 {
                    line.ext = " (ref)".to_string();
                }
                if o.op2_type == IS_UNUSED {
                    line.op2 = Z::Text("NEXT".to_string());
                }
            }
            op::BIND_STATIC | op::BIND_LEXICAL => {
                if o.extended_value & ZEND_BIND_REF != 0 {
                    line.ext = " (ref)".to_string();
                }
            }
            op::RETURN_BY_REF => {
                if o.extended_value == ZEND_RETURNS_FUNCTION {
                    line.ext = " (function)".to_string();
                } else if o.extended_value == ZEND_RETURNS_VALUE {
                    line.ext = " (value)".to_string();
                }
            }
            op::FREE | op::FE_FREE => {
                line.free_on_return = o.extended_value & ZEND_FREE_ON_RETURN != 0;
            }
            op::RECV | op::RECV_INIT | op::RECV_VARIADIC => {
                line.op1 = Z::Num(o.op1);
            }
            op::SEND_VAL
            | op::SEND_VAL_EX
            | op::SEND_VAR
            | op::SEND_VAR_EX
            | op::SEND_VAR_NO_REF
            | op::SEND_VAR_NO_REF_EX
            | op::SEND_REF
            | op::SEND_FUNC_ARG
            | op::SEND_USER
            | op::CHECK_FUNC_ARG
            | op::SEND_PLACEHOLDER => {
                if o.op2_type == IS_UNUSED {
                    line.op2 = Z::Num(o.op2);
                }
            }
            op::SEND_ARRAY => {
                if o.op2_type != IS_UNUSED {
                    line.ext = format!(" {}", o.extended_value);
                }
            }
            op::INIT_FCALL => {
                let n = o.extended_value;
                line.ext = format!(" {n}");
                line.op1 = Z::Num(0);
                let mut ret = None;
                let stack = if let Z::Const(v) = &line.op2 {
                    if let Some(s) = v.as_str() {
                        let lc = s.as_bytes().to_ascii_lowercase();
                        if let Some(k) = self.res.function_pub(&lc, o.lineno) {
                            ret = Some(k.ret);
                            match k.user {
                                Some(u) => StackOf::User(u, n),
                                None => StackOf::Internal(n),
                            }
                        } else {
                            StackOf::Internal(n)
                        }
                    } else {
                        StackOf::Internal(n)
                    }
                } else {
                    StackOf::Internal(n)
                };
                line.stack = Some(stack);
                self.calls.push(PendingCall { ret });
            }
            op::INIT_FCALL_BY_NAME | op::INIT_NS_FCALL_BY_NAME => {
                let n = o.extended_value & 0x7fff_ffff;
                line.ext = format!(" {n}");
                self.calls.push(PendingCall { ret: None });
            }
            op::INIT_DYNAMIC_CALL => {
                let n = o.extended_value & 0x7fff_ffff;
                line.ext = format!(" {n}");
                self.calls.push(PendingCall { ret: None });
            }
            op::INIT_USER_CALL => {
                let n = o.extended_value;
                line.ext = format!(" {n}");
                line.op1 = Z::Num(o.op1);
                self.calls.push(PendingCall { ret: None });
            }
            op::INIT_METHOD_CALL => {
                let n = o.extended_value & 0x7fff_ffff;
                line.ext = format!(" {n}");
                if o.op1_type == IS_UNUSED {
                    line.op1 = Z::Text("THIS".to_string());
                }
                let ret = if o.op1_type == IS_UNUSED {
                    if let (Some(sc), Z::Const(v)) = (&self.scope, &line.op2) {
                        v.as_str().and_then(|m| {
                            let mlc = m.as_bytes().to_ascii_lowercase();
                            self.res.method_ret_pub(sc, &mlc)
                        })
                    } else {
                        None
                    }
                } else {
                    None
                };
                self.calls.push(PendingCall { ret });
            }
            op::INIT_STATIC_METHOD_CALL => {
                let n = o.extended_value & 0x7fff_ffff;
                line.ext = format!(" {n}");
                if o.op1_type == IS_UNUSED {
                    line.op1 = Z::Text(class_fetch_flags(o.op1).trim().to_string());
                }
                self.calls.push(PendingCall { ret: None });
            }
            op::INIT_PARENT_PROPERTY_HOOK_CALL => {
                let n = o.extended_value;
                line.ext = format!(" {n}");
                self.calls.push(PendingCall { ret: None });
            }
            op::NEW => {
                let n = o.extended_value;
                line.ext = format!(" {n}");
                if o.op1_type == IS_UNUSED {
                    let flags = o.op1 | ZEND_FETCH_CLASS_EXCEPTION;
                    line.op1 = Z::Text(class_fetch_flags(flags).trim().to_string());
                }
                self.calls.push(PendingCall { ret: None });
            }
            op::DO_FCALL | op::DO_ICALL | op::DO_UCALL | op::DO_FCALL_BY_NAME => {
                if let Some(c) = self.calls.pop() {
                    line.ret = c.ret;
                }
            }
            op::CALLABLE_CONVERT => {
                let _ = self.calls.pop();
                line.ext = " 0".to_string();
            }
            op::CALLABLE_CONVERT_PARTIAL => {
                let _ = self.calls.pop();
                line.ext = format!(" {}", o.extended_value);
                if o.op1_type == IS_UNUSED {
                    line.op1 = Z::Num(o.op1);
                }
            }
            op::FRAMELESS_ICALL_0
            | op::FRAMELESS_ICALL_1
            | op::FRAMELESS_ICALL_2
            | op::FRAMELESS_ICALL_3 => {
                if let Some(&(fname, _)) = FLF_FUNCTIONS.get(o.extended_value as usize) {
                    line.suffix = format!("({fname})");
                    if let Some(k) = self.res.function_pub(fname.as_bytes(), o.lineno) {
                        line.ret = Some(k.ret);
                    }
                }
            }
            op::FETCH_CLASS => {
                let flags = class_fetch_flags(o.op1);
                if o.op1_type == IS_UNUSED && !flags.is_empty() {
                    line.op1 = Z::Text(flags.trim().to_string());
                }
            }
            op::FETCH_CLASS_NAME => {
                if o.op1_type == IS_UNUSED {
                    line.op1 = Z::Text(class_fetch_flags(o.op1).trim().to_string());
                }
            }
            op::FETCH_CLASS_CONSTANT => {
                if o.op1_type == IS_UNUSED {
                    line.op1 = Z::Text(class_fetch_flags(o.op1).trim().to_string());
                }
            }
            op::INSTANCEOF => {
                if o.op2_type == IS_UNUSED {
                    line.op2 = Z::Text(class_fetch_flags(o.op2).trim().to_string());
                }
            }
            op::FETCH_OBJ_R
            | op::FETCH_OBJ_W
            | op::FETCH_OBJ_RW
            | op::FETCH_OBJ_IS
            | op::FETCH_OBJ_FUNC_ARG
            | op::FETCH_OBJ_UNSET
            | op::ASSIGN_OBJ
            | op::ASSIGN_OBJ_REF
            | op::UNSET_OBJ
            | op::PRE_INC_OBJ
            | op::PRE_DEC_OBJ
            | op::POST_INC_OBJ
            | op::POST_DEC_OBJ => {
                if o.op1_type == IS_UNUSED {
                    line.op1 = Z::Text("THIS".to_string());
                }
                if matches!(o.opcode, op::FETCH_OBJ_W | op::FETCH_OBJ_FUNC_ARG)
                    && o.extended_value & ZEND_FETCH_REF != 0
                {
                    line.ext = " (ref)".to_string();
                }
            }
            op::FETCH_STATIC_PROP_R
            | op::FETCH_STATIC_PROP_W
            | op::FETCH_STATIC_PROP_RW
            | op::FETCH_STATIC_PROP_IS
            | op::FETCH_STATIC_PROP_FUNC_ARG
            | op::FETCH_STATIC_PROP_UNSET
            | op::ASSIGN_STATIC_PROP
            | op::ASSIGN_STATIC_PROP_REF
            | op::UNSET_STATIC_PROP
            | op::PRE_INC_STATIC_PROP
            | op::PRE_DEC_STATIC_PROP
            | op::POST_INC_STATIC_PROP
            | op::POST_DEC_STATIC_PROP => {
                if o.op2_type == IS_UNUSED {
                    line.op2 = Z::Text(class_fetch_flags(o.op2).trim().to_string());
                }
                if matches!(
                    o.opcode,
                    op::FETCH_STATIC_PROP_W | op::FETCH_STATIC_PROP_FUNC_ARG
                ) && o.extended_value & ZEND_FETCH_REF != 0
                {
                    line.ext = " (ref)".to_string();
                }
            }
            op::DECLARE_FUNCTION => {
                let n = self.dyn_index(o.op2);
                line.op2 = Z::Num(n);
            }
            op::DECLARE_LAMBDA_FUNCTION => {
                let n = self.dyn_index(o.op2);
                let x = if o.extended_value == u32::MAX {
                    u32::MAX
                } else {
                    0
                };
                line.ext = format!(" {x}");
                line.op1 = Z::Unused;
                line.op2 = Z::Num(n);
            }
            op::DECLARE_CLASS => {
                if let Some(d) = self
                    .func
                    .code
                    .decls
                    .classes
                    .borrow()
                    .get(o.extended_value as usize)
                    .cloned()
                {
                    let lc = d.name.as_bytes().to_ascii_lowercase();
                    line.op1 = Z::Const(Value::Str(ZStr::from(lc)));
                    line.op2 = d.parent.as_ref().map_or(Z::Unused, |p| {
                        Z::Const(Value::Str(ZStr::from(p.as_bytes().to_ascii_lowercase())))
                    });
                }
            }
            op::DECLARE_ANON_CLASS => {
                line.res_var = true;
            }
            op::IN_ARRAY | op::TICKS | op::TYPE_ASSERT => {
                line.ext = format!(" {}", o.extended_value);
            }
            _ => {}
        }

        // Preserve `RETURN_BY_REF` vs `GENERATOR_RETURN` and `FETCH_DIM_R` etc.
        if o.opcode == op::FETCH_DIM_R
            || o.opcode == op::FETCH_DIM_W
            || o.opcode == op::FETCH_DIM_RW
            || o.opcode == op::FETCH_DIM_IS
            || o.opcode == op::FETCH_DIM_FUNC_ARG
            || o.opcode == op::FETCH_DIM_UNSET
        {
            if let Z::Const(v) = &line.op2 {
                if matches!(v.kind(), Kind::Undef) {
                    line.op2 = Z::Unused;
                }
            }
        }

        self.lines.push(line);
    }
}
