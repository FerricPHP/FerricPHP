// Derived from php-src Zend/Optimizer/dfa_pass.c, Zend/Optimizer/zend_ssa.c. Similarity metric to original: 25%
//   dfa_pass.c: Copyright © The PHP Group and Contributors. Authors: Dmitry Stogov <dmitry@php.net>
//   zend_ssa.c: Copyright © The PHP Group and Contributors. Authors: Dmitry Stogov <dmitry@php.net>, Nikita Popov <nikic@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `zend_dfa_optimize_jmps`, which the DFA pass runs after SCCP and after
//! DCE: a jump to the next reachable block goes, a conditional one on a
//! constant becomes a jump or nothing, and a block left empty is unlinked
//! (`zend_ssa_unlink_block`) so the block before it is looked at again.

use super::{t, Cfg, Info, Ssa, BB_FOLLOW, BB_REACHABLE};
use crate::compiler::optimizer::dump::model::{ZLine, Z};
use crate::compiler::optimizer::dump::zopt::const_truthiness;
use php_runtime::Kind;

/// `ZEND_BB_UNREACHABLE_FREE`: an unreachable block that frees a loop
/// variable a reachable block made (`zend_optimizer_is_loop_var_free`).
fn unreachable_free(lines: &[ZLine], cfg: &Cfg, b: usize) -> bool {
    /// `ZEND_FREE_SWITCH`.
    const FREE_SWITCH: u32 = 1 << 1;
    let block = &cfg.blocks[b];
    block.flags & BB_REACHABLE == 0
        && lines[block.start..block.start + block.len]
            .iter()
            .any(|l| l.op == "FE_FREE" || (l.op == "FREE" && l.xv == FREE_SWITCH))
}

/// `compress_block`: the trailing `NOP`s leave the block.
fn compress_block(lines: &[ZLine], cfg: &mut Cfg, b: usize) {
    let block = &mut cfg.blocks[b];
    while block.len > 0 && lines[block.start + block.len - 1].op == "NOP" {
        block.len -= 1;
    }
}

/// `zend_ssa_rename_var_uses` (`update_types` false).
fn rename_var_uses(ssa: &mut Ssa, old: u32, new: u32) {
    super::dce::rename_uses(&mut ssa.ops, &mut ssa.phis, old, new);
}

use super::dce::remove_uses_of_var;

/// `zend_ssa_remove_predecessor`: block `from` no longer goes to `to`.
fn remove_predecessor(cfg: &mut Cfg, ssa: &mut Ssa, from: usize, to: usize) {
    let Some(off) = cfg.blocks[to].preds.iter().position(|&p| p == from) else {
        return;
    };
    let mut j = 0;
    while j < ssa.phis[to].len() {
        let p = &mut ssa.phis[to][j];
        if let Some(pi) = p.pi {
            if pi == from {
                let (var, src) = (p.ssa, p.sources.first().copied().flatten());
                ssa.phis[to].remove(j);
                if let Some(src) = src {
                    rename_var_uses(ssa, var, src);
                }
                continue;
            }
        } else if off < p.sources.len() {
            p.sources.remove(off);
        }
        j += 1;
    }
    cfg.blocks[to].preds.remove(off);
}

/// `take_successor_0`.
fn take_successor_0(cfg: &mut Cfg, ssa: &mut Ssa, b: usize) {
    let succ = cfg.blocks[b].succ.clone();
    if succ.len() == 2 {
        if succ[1] != succ[0] {
            remove_predecessor(cfg, ssa, b, succ[1]);
        }
        cfg.blocks[b].succ.truncate(1);
    }
}

/// `take_successor_1`.
fn take_successor_1(cfg: &mut Cfg, ssa: &mut Ssa, b: usize) {
    let succ = cfg.blocks[b].succ.clone();
    if succ.len() == 2 {
        if succ[1] != succ[0] {
            remove_predecessor(cfg, ssa, b, succ[0]);
            cfg.blocks[b].succ[0] = succ[1];
        }
        cfg.blocks[b].succ.truncate(1);
    }
}

/// `take_successor_ex`.
fn take_successor_ex(cfg: &mut Cfg, ssa: &mut Ssa, b: usize, target: usize) {
    let succ = cfg.blocks[b].succ.clone();
    for s in succ {
        if s != target {
            remove_predecessor(cfg, ssa, b, s);
        }
    }
    cfg.blocks[b].succ = vec![target];
}

/// `replace_predecessor`: `new_pred` replaces `old_pred` among the
/// predecessors of `block`.
fn replace_predecessor(
    cfg: &mut Cfg,
    ssa: &mut Ssa,
    block: usize,
    old_pred: usize,
    new_pred: usize,
) {
    let preds = &cfg.blocks[block].preds;
    let Some(old) = preds.iter().position(|&p| p == old_pred) else {
        return;
    };
    if !preds.contains(&new_pred) {
        cfg.blocks[block].preds[old] = new_pred;
        return;
    }
    cfg.blocks[block].preds.remove(old);
    let mut j = 0;
    while j < ssa.phis[block].len() {
        let p = &mut ssa.phis[block][j];
        if let Some(pi) = p.pi {
            if pi == old_pred || pi == new_pred {
                let (var, src) = (p.ssa, p.sources.first().copied().flatten());
                ssa.phis[block].remove(j);
                if let Some(src) = src {
                    rename_var_uses(ssa, var, src);
                }
                continue;
            }
        } else if old < p.sources.len() {
            p.sources.remove(old);
        }
        j += 1;
    }
}

/// `zend_ssa_replace_control_link`: block `from` goes to `new_to` where
/// it went to `to`.
fn replace_control_link(
    lines: &mut [ZLine],
    cfg: &mut Cfg,
    ssa: &mut Ssa,
    from: usize,
    to: usize,
    new_to: usize,
) {
    for s in &mut cfg.blocks[from].succ {
        if *s == to {
            *s = new_to;
        }
    }
    let (old_start, new_start) = (cfg.blocks[to].start, cfg.blocks[new_to].start);
    let src = &cfg.blocks[from];
    if src.len > 0 {
        let l = &mut lines[src.start + src.len - 1];
        for z in l.label_slots_mut() {
            if matches!(z, Z::ZLabel(x) if *x as usize == old_start) {
                *z = Z::ZLabel(u32::try_from(new_start).unwrap_or(u32::MAX));
            }
        }
    }
    replace_predecessor(cfg, ssa, new_to, to, from);
}

/// `zend_ssa_remove_block` with `zend_ssa_remove_block_from_cfg`.
fn remove_block(lines: &mut [ZLine], cfg: &mut Cfg, ssa: &mut Ssa, b: usize) {
    cfg.blocks[b].flags &= !BB_REACHABLE;
    for p in std::mem::take(&mut ssa.phis[b]) {
        remove_uses_of_var(ssa, p.ssa);
    }
    let block = &cfg.blocks[b];
    for k in block.start..block.start + block.len {
        if lines[k].op != "NOP" {
            lines[k] = ZLine::new("NOP");
            ssa.ops[k] = super::SsaOp::default();
        }
    }
    for s in cfg.blocks[b].succ.clone() {
        remove_predecessor(cfg, ssa, b, s);
    }
    for p in cfg.blocks[b].preds.clone() {
        cfg.blocks[p].succ.retain(|&s| s != b);
    }
    cfg.blocks[b].succ.clear();
    cfg.blocks[b].preds.clear();
}

/// `zend_ssa_unlink_block`: an empty block with one predecessor and no phi
/// is skipped by the jumps into it, then removed.
fn unlink_block(lines: &mut [ZLine], cfg: &mut Cfg, ssa: &mut Ssa, b: usize) {
    if cfg.blocks[b].preds.len() != 1 || !ssa.phis[b].is_empty() {
        return;
    }
    let Some(&succ) = cfg.blocks[b].succ.first() else {
        return;
    };
    let pred = cfg.blocks[b].preds[0];
    // The body of a `foreach` by value into a CV was removed.
    let mut fe_fetch: Option<usize> = None;
    if cfg.blocks[b].flags & BB_FOLLOW != 0 {
        let pb = &cfg.blocks[pred];
        if pb.len > 0 && pb.flags & BB_REACHABLE != 0 {
            let last = &lines[pb.start + pb.len - 1];
            if matches!(last.op, "FE_FETCH_R" | "FE_FETCH_RW") && matches!(last.op2, Z::Cv(_)) {
                fe_fetch = Some(pred);
            }
        }
    }
    for p in cfg.blocks[b].preds.clone() {
        replace_control_link(lines, cfg, ssa, p, b, succ);
    }
    remove_block(lines, cfg, ssa, b);
    if let Some(fb) = fe_fetch {
        let s = &cfg.blocks[fb].succ;
        if s.len() == 2 && s[0] == s[1] {
            let k = cfg.blocks[fb].start + cfg.blocks[fb].len - 1;
            if let Some(v) = ssa.ops[k].op2_def {
                remove_uses_of_var(ssa, v);
            }
        }
    }
}

/// The type of `op1` of opline `k` (`OP1_INFO()`).
fn op1_info(lines: &[ZLine], ssa: &Ssa, vars: &[Info], k: usize) -> u32 {
    super::dce::info(&lines[k].op1, ssa.ops[k].op1_use, vars)
}

/// `zend_ssa_remove_result_def`.
fn remove_result_def(lines: &mut [ZLine], ssa: &mut Ssa, k: usize) {
    lines[k].res = Z::Unused;
    lines[k].res_var = false;
    ssa.ops[k].result_def = None;
}

/// The result of opline `k` has no use.
fn result_unused(ssa: &Ssa, k: usize) -> bool {
    let Some(v) = ssa.ops[k].result_def else {
        return true;
    };
    let used = ssa
        .ops
        .iter()
        .any(|o| o.op1_use == Some(v) || o.op2_use == Some(v) || o.result_use == Some(v));
    !used
        && !ssa
            .phis
            .iter()
            .flatten()
            .any(|p| p.sources.contains(&Some(v)))
}

/// `zend_ssa_remove_instr`.
fn remove_instr(lines: &mut [ZLine], ssa: &mut Ssa, k: usize) {
    lines[k] = ZLine::new("NOP");
    ssa.ops[k] = super::SsaOp::default();
}

/// A conditional jump on `op1` dropped for its fall-through: a check of
/// a CV that may be undefined, nothing, or the `FREE` of what it read.
fn drop_condition(lines: &mut [ZLine], ssa: &mut Ssa, vars: &[Info], k: usize) -> bool {
    let info = op1_info(lines, ssa, vars, k);
    let cv = matches!(lines[k].op1, Z::Cv(_));
    if cv && info & t::UNDEF != 0 {
        let l = &mut lines[k];
        l.op = "CHECK_VAR";
        l.op2 = Z::Unused;
        false
    } else if cv || info & (t::STRING | t::ARRAY | t::OBJECT | t::RESOURCE | t::REF) == 0 {
        remove_instr(lines, ssa, k);
        true
    } else {
        let l = &mut lines[k];
        l.op = "FREE";
        l.op2 = Z::Unused;
        false
    }
}

/// What the last opline of a block was turned into.
enum Next {
    Done,
    Jmp,
    Jmpz,
    Jmpnz,
    Nop,
}

/// `zend_dfa_optimize_jmps`. Returns whether an opline went.
pub(super) fn optimize_jmps(
    lines: &mut [ZLine],
    cfg: &mut Cfg,
    ssa: &mut Ssa,
    vars: &[Info],
) -> bool {
    let nb = cfg.blocks.len();
    let mut removed = false;
    for b in 1..nb {
        if cfg.blocks[b].flags & BB_REACHABLE == 0 {
            continue;
        }
        compress_block(lines, cfg, b);
        if cfg.blocks[b].len == 0 {
            unlink_block(lines, cfg, ssa, b);
        }
    }
    let reachable = |cfg: &Cfg, b: usize| cfg.blocks[b].flags & BB_REACHABLE != 0;
    let mut b = (0..nb).find(|&b| reachable(cfg, b)).unwrap_or(nb);
    while b < nb {
        let mut next = b + 1;
        let mut can_follow = true;
        while next < nb && !reachable(cfg, next) {
            if unreachable_free(lines, cfg, next) {
                can_follow = false;
            }
            next += 1;
        }
        if cfg.blocks[b].len > 0 {
            let k = cfg.blocks[b].start + cfg.blocks[b].len - 1;
            let mut step = match lines[k].op {
                "JMP" => Next::Jmp,
                "JMPZ" => Next::Jmpz,
                "JMPNZ" => Next::Jmpnz,
                "NOP" => Next::Nop,
                "JMPZ_EX" | "JMPNZ_EX" => {
                    let z = lines[k].op == "JMPZ_EX";
                    if result_unused(ssa, k) {
                        lines[k].op = if z { "JMPZ" } else { "JMPNZ" };
                        remove_result_def(lines, ssa, k);
                        if z {
                            Next::Jmpz
                        } else {
                            Next::Jmpnz
                        }
                    } else {
                        if let Z::Const(c) = &lines[k].op1 {
                            if const_truthiness(c) == Some(z) {
                                lines[k].op = "BOOL";
                                lines[k].op2 = Z::Unused;
                                take_successor_1(cfg, ssa, b);
                            }
                        }
                        Next::Done
                    }
                }
                "JMP_SET" => {
                    if result_unused(ssa, k) {
                        lines[k].op = "JMPNZ";
                        remove_result_def(lines, ssa, k);
                        Next::Jmpnz
                    } else if matches!(&lines[k].op1, Z::Const(c) if const_truthiness(c) == Some(false))
                    {
                        remove_result_def(lines, ssa, k);
                        remove_instr(lines, ssa, k);
                        removed = true;
                        take_successor_1(cfg, ssa, b);
                        Next::Nop
                    } else {
                        Next::Done
                    }
                }
                "COALESCE" | "JMP_NULL" if result_unused(ssa, k) => {
                    let Z::Const(c) = &lines[k].op1 else {
                        b = next;
                        continue;
                    };
                    let null = matches!(c.kind(), Kind::Null);
                    // `COALESCE` goes on to its operand unless it is null;
                    // `JMP_NULL` jumps on null.
                    if null == (lines[k].op == "JMP_NULL") {
                        let target = lines[k].op2.clone();
                        remove_result_def(lines, ssa, k);
                        let l = &mut lines[k];
                        l.op = "JMP";
                        l.op1 = target;
                        l.op2 = Z::Unused;
                        l.ext.clear();
                        take_successor_0(cfg, ssa, b);
                        Next::Jmp
                    } else {
                        remove_result_def(lines, ssa, k);
                        remove_instr(lines, ssa, k);
                        removed = true;
                        take_successor_1(cfg, ssa, b);
                        Next::Nop
                    }
                }
                "SWITCH_LONG" | "SWITCH_STRING" | "MATCH" => {
                    match switch_on_constant(lines, cfg, ssa, b, k) {
                        Some(s) => {
                            removed |= matches!(s, Next::Nop);
                            s
                        }
                        None => Next::Done,
                    }
                }
                _ => Next::Done,
            };
            loop {
                step = match step {
                    Next::Done => break,
                    Next::Jmp => {
                        if cfg.blocks[b].succ.first() == Some(&next) && can_follow {
                            remove_instr(lines, ssa, k);
                            removed = true;
                            Next::Nop
                        } else {
                            Next::Done
                        }
                    }
                    Next::Jmpz | Next::Jmpnz => {
                        let z = matches!(step, Next::Jmpz);
                        if let Z::Const(c) = &lines[k].op1 {
                            match const_truthiness(c) {
                                Some(v) if v == z => {
                                    remove_instr(lines, ssa, k);
                                    removed = true;
                                    take_successor_1(cfg, ssa, b);
                                    Next::Nop
                                }
                                Some(_) => {
                                    let target = lines[k].op2.clone();
                                    let l = &mut lines[k];
                                    l.op = "JMP";
                                    l.op1 = target;
                                    l.op2 = Z::Unused;
                                    take_successor_0(cfg, ssa, b);
                                    Next::Jmp
                                }
                                None => Next::Done,
                            }
                        } else if (z || cfg.blocks[b].succ.len() == 2)
                            && cfg.blocks[b].succ.first() == Some(&next)
                            && can_follow
                        {
                            take_successor_0(cfg, ssa, b);
                            if drop_condition(lines, ssa, vars, k) {
                                removed = true;
                                Next::Nop
                            } else {
                                Next::Done
                            }
                        } else {
                            Next::Done
                        }
                    }
                    Next::Nop => {
                        compress_block(lines, cfg, b);
                        if cfg.blocks[b].len == 0 && b > 0 {
                            unlink_block(lines, cfg, ssa, b);
                            if let Some(back) = (0..b).rev().find(|&p| reachable(cfg, p)) {
                                b = back;
                                break;
                            }
                        }
                        Next::Done
                    }
                };
            }
            if matches!(step, Next::Done) {
                b = next;
            }
            continue;
        }
        b = next;
    }
    removed
}

/// `ZEND_SWITCH_LONG`, `ZEND_SWITCH_STRING` and `ZEND_MATCH` on a
/// constant: the jump it takes, or nothing for a switch on a value of
/// another type (its fall-back chain of comparisons decides).
fn switch_on_constant(
    lines: &mut [ZLine],
    cfg: &mut Cfg,
    ssa: &mut Ssa,
    b: usize,
    k: usize,
) -> Option<Next> {
    let Z::Const(v) = &lines[k].op1 else {
        return None;
    };
    let op = lines[k].op;
    let (is_long, is_str) = (
        matches!(v.kind(), Kind::Int(_)),
        matches!(v.kind(), Kind::Str(_)),
    );
    let correct = (op == "SWITCH_LONG" && is_long)
        || (op == "SWITCH_STRING" && is_str)
        || (op == "MATCH" && (is_long || is_str));
    if !correct && op != "MATCH" {
        let last = *cfg.blocks[b].succ.last()?;
        remove_instr(lines, ssa, k);
        take_successor_ex(cfg, ssa, b, last);
        return Some(Next::Nop);
    }
    let default = lines[k].ext_jmp.clone()?;
    let target = if correct {
        lines[k]
            .jt
            .as_ref()?
            .iter()
            .find(|(key, _)| crate::compiler::optimizer::dump::zopt::same_constant(key, v))
            .map_or(default, |(_, z)| z.clone())
    } else {
        default
    };
    let Z::ZLabel(t) = target else {
        return None;
    };
    let tb = *cfg.block_of.get(t as usize)?;
    let l = &mut lines[k];
    l.op = "JMP";
    l.op1 = Z::ZLabel(t);
    l.op2 = Z::Unused;
    l.jt = None;
    l.ext_jmp = None;
    l.ext.clear();
    take_successor_ex(cfg, ssa, b, tb);
    Some(Next::Jmp)
}
