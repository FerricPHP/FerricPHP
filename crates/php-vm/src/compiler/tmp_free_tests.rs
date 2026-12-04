// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Every temporary is freed before the `RETURN` that leaves its function,
//! as php-src's compiler arranges (`zend_leave_helper` frees none): by the
//! op that reads it (`FREE_OP1`), by a `FREE` of an unused result
//! (`zend_do_free`), or, for one live across the `return`, by the `FE_FREE`
//! of a `foreach` or the `FREE` of a `switch` subject that
//! `zend_handle_loops_and_finally` emits before it.

use super::{compile, CompileOptions};
use crate::opcode::{Op, Operand};
use std::rc::Rc;

/// The ops of the first function `src` declares.
fn first_function(src: &str) -> Vec<Op> {
    let program =
        php_parser::parse(src.as_bytes(), &php_parser::ParseOptions::default()).expect("parse");
    let opts = CompileOptions {
        filename: "t.php".into(),
        ..CompileOptions::default()
    };
    let unit = compile(&program, Rc::from(src.as_bytes()), opts).expect("compile");
    let f = unit.decls.functions.borrow()[0].clone();
    f.code.ops.clone()
}

/// Whether `op` reads temporary `t` as an operand (consumed or kept).
fn reads_tmp(op: &Op, t: u32) -> bool {
    let s = format!("{op:?}");
    s.contains(&format!("Tmp({t})")) || s.contains(&format!("TmpKeep({t})"))
}

/// `return` inside a `foreach`: `FE_FREE` (`ZEND_FREE_ON_RETURN`) of the
/// loop's iterator right before the `RETURN`.
#[test]
fn return_from_foreach_frees_the_iterator() {
    let ops = first_function(
        "<?php function f($a) { foreach ($a as $v) { if ($v) { return $v; } } return 0; }",
    );
    let at = ops
        .iter()
        .position(|op| matches!(op, Op::FeFreeOnReturn { .. }))
        .unwrap_or_else(|| panic!("no FE_FREE before the return: {ops:?}"));
    assert!(
        matches!(ops.get(at + 1), Some(Op::Return { .. })),
        "{ops:?}"
    );
    // Its iterator is the loop's.
    let (
        Some(Op::FeFreeOnReturn { iter, .. }),
        Some(Op::FeReset {
            iter: loop_iter, ..
        }),
    ) = (
        ops.get(at),
        ops.iter().find(|op| matches!(op, Op::FeReset { .. })),
    )
    else {
        panic!("{ops:?}");
    };
    assert_eq!(iter, loop_iter);
}

/// `return` inside a `switch` on a temporary subject: the subject is read
/// without being consumed by each case (`TmpKeep`) and freed (`FREE`) right
/// before the `RETURN`, as `zend_free_foreach_and_switch_variables` frees
/// it.
#[test]
fn return_from_switch_frees_the_subject() {
    let ops = first_function(
        "<?php function f($a) { switch (g($a)) { case 1: return 2; case 'x': break; } return 3; }",
    );
    let kept: Vec<u32> = ops
        .iter()
        .filter_map(|op| {
            let s = format!("{op:?}");
            let i = s.find("TmpKeep(")? + "TmpKeep(".len();
            s[i..].split(')').next()?.parse().ok()
        })
        .collect();
    let subject = *kept
        .first()
        .unwrap_or_else(|| panic!("no kept subject: {ops:?}"));
    let frees: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| matches!(op, Op::Free(Operand::Tmp(t)) if *t == subject))
        .map(|(i, _)| i)
        .collect();
    // One before the `return` inside the switch, one at its end.
    assert!(frees.len() >= 2, "{ops:?}");
    assert!(
        frees
            .iter()
            .any(|&i| matches!(ops.get(i + 1), Some(Op::Return { .. }))),
        "{ops:?}"
    );
}

/// An unused call result is not kept (`zend_op_may_elide_result`: the
/// call has no result), and an unused `new` is freed (`zend_do_free`).
#[test]
fn unused_results_are_freed_or_elided() {
    let ops = first_function("<?php function f() { g(); new A; return 1; }");
    assert!(
        ops.iter().any(|op| matches!(op, Op::DoCall { dst: None })),
        "{ops:?}"
    );
    let Some(&Op::New { dst, .. }) = ops.iter().find(|op| matches!(op, Op::New { .. })) else {
        panic!("{ops:?}");
    };
    let free_at = ops
        .iter()
        .position(|op| matches!(op, Op::Free(Operand::Tmp(t)) if *t == dst))
        .unwrap_or_else(|| panic!("the new object is not freed: {ops:?}"));
    let ret_at = ops
        .iter()
        .position(|op| matches!(op, Op::Return { .. }))
        .unwrap_or(usize::MAX);
    assert!(free_at < ret_at, "{ops:?}");
}

/// `if (strchr(...))`: the condition jump consumes the call's temporary
/// (`ZEND_JMPZ`'s `FREE_OP1`), and nothing reads it afterwards, so the
/// jump's handler is what frees the string.
#[test]
fn if_condition_consumes_its_temporary() {
    let ops =
        first_function("<?php function f($a) { if (strchr($a, 'x')) { return 1; } return 0; }");
    let (at, t) = ops
        .iter()
        .enumerate()
        .find_map(|(i, op)| match op {
            Op::JmpZ(Operand::Tmp(t), _) | Op::JmpNz(Operand::Tmp(t), _) => Some((i, *t)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no jump on a consumed temporary: {ops:?}"));
    assert!(
        !ops[at + 1..].iter().any(|op| reads_tmp(op, t)),
        "the condition's temporary is read again: {ops:?}"
    );
}
