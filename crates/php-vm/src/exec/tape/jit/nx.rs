// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Rows of a function compiled whole that are not plain int rows (x86-64
//! machine code): floats, comparisons that produce a bool, `!`, `&&` and
//! `||` as values, and the moves and returns of such values.
//!
//! A native frame never reads a slot's tag, so every slot is a raw 8-byte
//! payload whose meaning (an int, a double's bits, a bool as 0/1) is a
//! fact of the plan: [`resolve`] runs a forward analysis over the rows
//! that gives every slot a kind ([`NK_INT`], [`NK_FLT`], [`NK_BOOL`]) at
//! every op, or refuses the function when a row reads a slot whose kind
//! it does not know (or that is another kind on some path). The kinds of
//! the parameters come from the call (`sig`: bit k set, parameter k is a
//! float); anything else the function would need leaves the call to the
//! interpreter, the plan is refused.
//!
//! A row whose operands all turn out to be ints becomes the plain int
//! row the emitter always had, so a pure int function compiles exactly as
//! before.
//!
//! ref: `Zend/zend_operators.c` (`zend_compare`, `compare_function`: an
//! int and a double compare as `(double) lval`; a NaN compares as
//! "uncomparable", which `<=>` reports as 1 and every other comparison as
//! false but `!=` and `!==`), `Zend/zend_vm_def.h` (`ZEND_IS_SMALLER`,
//! `ZEND_JMPZ_EX`, `ZEND_BOOL_NOT`).

use super::*;
use crate::opcode::cmp_outcome::{EQUAL, GREATER, IDENTITY, LESS, MISMATCH, UNORDERED};

/// The kind of a slot holding an int.
pub(super) const NK_INT: u8 = 1;
/// A double (its bits).
pub(super) const NK_FLT: u8 = 2;
/// A bool (0 or 1).
pub(super) const NK_BOOL: u8 = 3;
/// Nothing known, or not the same on every path.
pub(super) const NK_TOP: u8 = 4;
/// The kind of a literal operand of an equality row that is no number:
/// `null`, a string, an empty array (never the kind of a slot).
const LK_NULL: u8 = 8;
const LK_OTHER: u8 = 9;

/// The kind of every slot at an op: variables first, then temporaries.
pub(super) type KState = [u8; NATIVE_MAX_SLOTS];

/// What a [`GRow`] does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GOp {
    /// `+` (0), `-` (1), `*` (2) of two numbers.
    Arith(u8),
    /// `/` of two numbers: a zero divisor, and an int quotient that is
    /// not an int (inexact, or `PHP_INT_MIN / -1`), leave the call to the
    /// interpreter.
    Div,
    /// A comparison into a bool.
    Cmp,
    /// `<=>` into an int.
    Cmp3,
    /// A comparison and the jump on it.
    CmpJmp,
    /// `!`
    Not,
    /// `(bool)`
    ToBool,
    /// `return value`
    Ret,
    /// `$tmp = value`
    Move,
    /// `$cv = $tmp` (the temporary is consumed).
    AssignT,
    /// `$cv = $cv2`, `$cv = <literal>`, or either with the result kept in
    /// a temporary (`res`; a source temporary is consumed).
    Assign,
    /// `==`, `!=`, `===`, `!==` of a slot and a literal null, bool, string
    /// or empty array, into a temporary or a variable (`dst`), or as a
    /// branch (`EqLitJmp`).
    EqLit,
    EqLitJmp,
    /// Jump when the value is false / true (a temporary is consumed).
    Jz,
    Jnz,
    /// `&&` / `||` as a value: jump when the value is false / true, the
    /// result being that value as a bool.
    JzEx,
    JnzEx,
}

/// An operand: a slot (`KC`/`KT`) or a literal (`KL`, its bits in `lit`
/// and its kind, an int or a float, in `lk`).
#[derive(Clone, Copy)]
pub(super) struct GArg {
    pub kind: u8,
    pub off: u32,
    pub lit: i64,
    pub lk: u8,
}

/// The destination of a row without one.
const NO_DST: (u8, u32) = (KT, u32::MAX);

/// One op of a function compiled whole whose code depends on the kinds
/// of its operands.
#[derive(Clone, Copy)]
pub(super) struct GRow {
    pub op: GOp,
    pub a: GArg,
    pub b: GArg,
    pub dst: (u8, u32),
    /// The op a jump goes to.
    pub target: usize,
    /// The ops the row covers.
    pub step: usize,
    /// The outcomes (`cmp_outcome`) a comparison is true for; the flags
    /// (`scalar::EQ_*`) of an equality row with a literal.
    pub mask: u8,
    /// The temporary (offset) an `Assign` that keeps its result writes;
    /// `u32::MAX` for none.
    pub res: u32,
    /// The plain int row this one is when its operands are ints.
    pub int_row: Option<(u16, JitMeta)>,
    /// The operands' kinds, set by [`resolve`].
    pub ka: u8,
    pub kb: u8,
}

/// The slot (variables first, then temporaries) of a slot operand.
fn slot(kind: u8, off: u32, ncvs: usize) -> Option<usize> {
    match kind {
        KC => Some((off >> SLOT_SHIFT) as usize),
        KT => Some(ncvs + (off >> SLOT_SHIFT) as usize),
        _ => None,
    }
}

fn kind_of(a: &GArg, s: &KState, ncvs: usize) -> Option<u8> {
    match a.kind {
        KL => Some(a.lk),
        k => s.get(slot(k, a.off, ncvs)?).copied(),
    }
}

fn put_kind(s: &mut KState, d: (u8, u32), k: u8, ncvs: usize) -> Option<()> {
    *s.get_mut(slot(d.0, d.1, ncvs)?)? = k;
    Some(())
}

/// An operand from the tape's kind and offset: a slot, an inline int or
/// a literal that is an int or a float.
fn garg(cst: &St, kind: u8, off: u32) -> Option<GArg> {
    match kind {
        KC | KT => Some(GArg {
            kind,
            off,
            lit: 0,
            lk: 0,
        }),
        #[allow(clippy::cast_possible_wrap)]
        KI => Some(GArg {
            kind: KL,
            off: 0,
            lit: i64::from(off as i32),
            lk: NK_INT,
        }),
        KL => {
            // SAFETY: a validated literal offset into a table of `Value`s
            // (tag word then payload word, a `Bool`'s value in its byte),
            // alive as long as the op array.
            let (tag, bits) = unsafe {
                let p = cst.lits.add(off as usize);
                (
                    *p,
                    if *p == TAG_BOOL {
                        i64::from(*p.add(BOOL_BYTE as usize))
                    } else {
                        std::ptr::read_unaligned(p.add(PAYLOAD as usize).cast::<i64>())
                    },
                )
            };
            let lk = match tag {
                TAG_INT => NK_INT,
                TAG_FLOAT => NK_FLT,
                TAG_BOOL => NK_BOOL,
                _ => return None,
            };
            Some(GArg {
                kind: KL,
                off: 0,
                lit: bits,
                lk,
            })
        }
        _ => None,
    }
}

fn garg_op(code: &crate::opcode::OpArray, cst: &St, o: Operand) -> Option<GArg> {
    if let Operand::Lit(l) = o {
        // `src` has no operand for a bool literal (`return true;`).
        if let Some(php_runtime::Value::Bool(b)) = code.literals.get(l as usize) {
            return Some(GArg {
                kind: KL,
                off: 0,
                lit: i64::from(*b),
                lk: NK_BOOL,
            });
        }
    }
    let (kind, off) = src(code, o)?;
    garg(cst, kind, off)
}

/// The literal operand of an equality row at table offset `off`: its kind
/// (a bool's or [`LK_NULL`], [`LK_OTHER`] for a string or an array) and
/// value. `None` for any other literal.
fn eq_garg(cst: &St, off: u32) -> Option<GArg> {
    // SAFETY: as in `garg`.
    let (tag, bits) = unsafe {
        let p = cst.lits.add(off as usize);
        (
            *p,
            if *p == TAG_BOOL {
                i64::from(*p.add(BOOL_BYTE as usize))
            } else {
                0
            },
        )
    };
    let lk = match tag {
        TAG_NULL => LK_NULL,
        TAG_BOOL => NK_BOOL,
        TAG_STR | TAG_ARRAY => LK_OTHER,
        _ => return None,
    };
    Some(GArg {
        kind: KL,
        off: 0,
        lit: bits,
        lk,
    })
}

/// The simple comparisons the float code computes in one flag test, over
/// the outcomes `<`, `==`, `>` and "unordered".
const SIMPLE: [u8; 6] = [
    LESS,
    LESS | EQUAL,
    GREATER,
    GREATER | EQUAL,
    EQUAL,
    LESS | GREATER | UNORDERED,
];

/// How the float code computes a comparison true for `mask`: one of
/// [`SIMPLE`], negated or not. `None` for a mask that is neither.
fn fcmp_plan(mask: u8) -> Option<(u8, bool)> {
    let m = mask & (LESS | EQUAL | GREATER | UNORDERED);
    if SIMPLE.contains(&m) {
        return Some((m, false));
    }
    let c = !m & (LESS | EQUAL | GREATER | UNORDERED);
    SIMPLE.contains(&c).then_some((c, true))
}

fn row(op: GOp, a: GArg, b: GArg) -> GRow {
    GRow {
        op,
        a,
        b,
        dst: NO_DST,
        target: 0,
        step: 1,
        mask: 0,
        res: u32::MAX,
        int_row: None,
        ka: 0,
        kb: 0,
    }
}

const NO_ARG: GArg = GArg {
    kind: KL,
    off: 0,
    lit: 0,
    lk: NK_INT,
};

/// The row of `Op::Return` / `Op::Move`, which have no tape row of their
/// own here.
pub(super) fn decode_op(code: &crate::opcode::OpArray, cst: &St, op: &Op) -> Option<GRow> {
    match op {
        Op::Return { val } => Some(row(GOp::Ret, garg_op(code, cst, *val)?, NO_ARG)),
        Op::Move { src: from, dst } => {
            let mut r = row(GOp::Move, garg_op(code, cst, *from)?, NO_ARG);
            r.dst = (KT, tmp_off(code, *dst)?);
            Some(r)
        }
        _ => None,
    }
}

/// The row of the tape instruction `inst` at op `i`, when it is one of
/// those here (the numeric rows over floats, comparisons into a bool,
/// the boolean ops); `None` otherwise.
pub(super) fn decode(cst: &St, tape: &[Inst], i: usize) -> Option<GRow> {
    let inst = tape.get(i)?;
    let truth_arg = |kind: u8| garg(cst, kind, inst.a);
    let r = match inst.op {
        // `a / b` into a temporary or a variable.
        TOp::NumBinT | TOp::NumBinC if inst.e == 0 => {
            let a = garg(cst, inst.k >> 4, inst.a)?;
            let b = garg(cst, inst.k & 0xf, inst.b)?;
            let mut r = row(GOp::Div, a, b);
            (r.dst, r.step) = if inst.op == TOp::NumBinT {
                ((KT, inst.c), 1)
            } else {
                ((KC, inst.d), 2)
            };
            r
        }
        // `$cv /= b`.
        TOp::NumAssignOpC if inst.e == 0 => {
            let a = garg(cst, inst.k >> 4, inst.a)?;
            if a.kind != KC {
                return None;
            }
            let mut r = row(GOp::Div, a, garg(cst, inst.k & 0xf, inst.b)?);
            r.dst = (KC, inst.a);
            r
        }
        TOp::NumBinT | TOp::NumBinC if (7..=13).contains(&inst.e) => {
            let a = garg(cst, inst.k >> 4, inst.a)?;
            let b = garg(cst, inst.k & 0xf, inst.b)?;
            let mut r = row(GOp::Cmp, a, b);
            (r.dst, r.step) = if inst.op == TOp::NumBinT {
                ((KT, inst.c), 1)
            } else {
                ((KC, inst.d), 2)
            };
            r.mask = match inst.e {
                7 => LESS,
                8 => LESS | EQUAL,
                9 => EQUAL,
                10 => LESS | GREATER | UNORDERED,
                11 => EQUAL | IDENTITY,
                12 => LESS | GREATER | UNORDERED | MISMATCH | IDENTITY,
                _ => {
                    // `<=>`: ints are the plain int row (x86-64 has its code).
                    r.op = GOp::Cmp3;
                    if cfg!(target_arch = "x86_64") {
                        r.int_row = classify(
                            cst,
                            &Inst {
                                e: NATIVE_SPACESHIP,
                                ..*inst
                            },
                        );
                    }
                    0
                }
            };
            r
        }
        op => {
            let meta = op.jit_meta();
            match meta {
                Some(m) if m.class == J_CMP => {
                    let mut r = row(
                        GOp::CmpJmp,
                        garg(cst, m.ka, inst.a)?,
                        garg(cst, m.kb, inst.b)?,
                    );
                    r.mask = inst.k;
                    r.target = jump_target(tape, i);
                    r.step = 2;
                    r.int_row = classify(cst, inst);
                    r
                }
                Some(m)
                    if m.class == J_ARITH_TMP
                        || m.class == J_ARITH_CV
                        || m.class == J_ASSIGN_OP =>
                {
                    let mut r = row(
                        GOp::Arith(m.arith),
                        garg(cst, m.ka, inst.a)?,
                        garg(cst, m.kb, inst.b)?,
                    );
                    (r.dst, r.step) = match m.class {
                        J_ARITH_TMP => ((KT, inst.c), 1),
                        J_ARITH_CV => ((KC, inst.c), 2),
                        // `$cv op= b` writes its first operand.
                        _ => ((KC, inst.a), 1),
                    };
                    r.int_row = classify(cst, inst);
                    r
                }
                Some(_) => return None,
                None => match op {
                    TOp::UnaryT | TOp::UnaryC => {
                        let kind = if op == TOp::UnaryT { KT } else { KC };
                        let mut r = row(
                            if inst.e == 1 { GOp::Not } else { GOp::ToBool },
                            truth_arg(kind)?,
                            NO_ARG,
                        );
                        r.dst = (KT, inst.d);
                        r
                    }
                    TOp::JmpZExT | TOp::JmpNzExT | TOp::JmpZExC | TOp::JmpNzExC => {
                        let kind = if matches!(op, TOp::JmpZExT | TOp::JmpNzExT) {
                            KT
                        } else {
                            KC
                        };
                        let mut r = row(
                            if matches!(op, TOp::JmpZExT | TOp::JmpZExC) {
                                GOp::JzEx
                            } else {
                                GOp::JnzEx
                            },
                            truth_arg(kind)?,
                            NO_ARG,
                        );
                        r.dst = (KT, inst.d);
                        r.target = jump_target(tape, i);
                        r
                    }
                    TOp::JmpZT | TOp::JmpNzT | TOp::JmpZC | TOp::JmpNzC => {
                        let kind = if matches!(op, TOp::JmpZT | TOp::JmpNzT) {
                            KT
                        } else {
                            KC
                        };
                        let mut r = row(
                            if matches!(op, TOp::JmpZT | TOp::JmpZC) {
                                GOp::Jz
                            } else {
                                GOp::Jnz
                            },
                            truth_arg(kind)?,
                            NO_ARG,
                        );
                        r.target = jump_target(tape, i);
                        r
                    }
                    TOp::AssignT => {
                        let mut r = row(GOp::AssignT, garg(cst, KT, inst.b)?, NO_ARG);
                        r.dst = (KC, inst.a);
                        r.int_row = classify(cst, inst);
                        r
                    }
                    // `$cv = $cv2`.
                    TOp::AssignC => {
                        let mut r = row(GOp::Assign, garg(cst, KC, inst.b)?, NO_ARG);
                        r.dst = (KC, inst.a);
                        r
                    }
                    // `$cv = <float or bool literal>` (an int literal is
                    // the int row's).
                    TOp::AssignL => {
                        let a = garg(cst, KL, inst.b)?;
                        if a.lk == NK_INT {
                            return None;
                        }
                        let mut r = row(GOp::Assign, a, NO_ARG);
                        r.dst = (KC, inst.a);
                        r
                    }
                    // `$cv = v` with the result kept in the temporary `c`.
                    TOp::AssignR => {
                        use super::super::scalar::{MOVE_CV, MOVE_LIT, MOVE_TMP};
                        let a = match inst.k {
                            MOVE_CV => garg(cst, KC, inst.b)?,
                            MOVE_TMP => garg(cst, KT, inst.b)?,
                            MOVE_LIT => garg(cst, KL, inst.b)?,
                            _ => return None,
                        };
                        let mut r = row(GOp::Assign, a, NO_ARG);
                        r.dst = (KC, inst.a);
                        r.res = inst.c;
                        r
                    }
                    TOp::EqLitJmpC
                    | TOp::EqLitJmpT
                    | TOp::EqLitTmpC
                    | TOp::EqLitTmpT
                    | TOp::EqLitCvC
                    | TOp::EqLitCvT => {
                        use super::super::scalar::EQ_IDENT;
                        let tmp = matches!(op, TOp::EqLitJmpT | TOp::EqLitTmpT | TOp::EqLitCvT);
                        let a = garg(cst, if tmp { KT } else { KC }, inst.a)?;
                        let b = eq_garg(cst, inst.b)?;
                        // `==` of a string or an array is the generic
                        // comparison's (a number against a string).
                        if inst.k & EQ_IDENT == 0 && b.lk == LK_OTHER {
                            return None;
                        }
                        let mut r = row(GOp::EqLit, a, b);
                        r.mask = inst.k;
                        match op {
                            TOp::EqLitJmpC | TOp::EqLitJmpT => {
                                r.op = GOp::EqLitJmp;
                                r.target = jump_target(tape, i);
                                r.step = 2;
                            }
                            TOp::EqLitTmpC | TOp::EqLitTmpT => r.dst = (KT, inst.c),
                            _ => {
                                r.dst = (KC, inst.c);
                                r.step = 2;
                            }
                        }
                        r
                    }
                    _ => return None,
                },
            }
        }
    };
    // A comparison the code cannot make is not a row here.
    if matches!(r.op, GOp::Cmp | GOp::CmpJmp) && fcmp_plan(r.mask).is_none() {
        return None;
    }
    Some(r)
}

/// The ops execution may continue at after `r`, at op `i`: the next op in
/// line and a jump's target.
pub(super) fn succs(i: usize, r: &GRow) -> (Option<usize>, Option<usize>) {
    match r.op {
        GOp::Ret => (None, None),
        GOp::CmpJmp | GOp::EqLitJmp | GOp::Jz | GOp::Jnz | GOp::JzEx | GOp::JnzEx => {
            (Some(i + r.step), Some(r.target))
        }
        _ => (Some(i + r.step), None),
    }
}

/// What a row does to the slots' kinds.
struct Out {
    fall: KState,
    jump: KState,
    ka: u8,
    kb: u8,
    ret: u8,
}

fn num(k: u8) -> bool {
    k == NK_INT || k == NK_FLT
}

/// A kind with a truth value the code tests: a float is false for `0.0`
/// and `-0.0` only (a NaN is true).
fn truth(k: u8) -> bool {
    k == NK_INT || k == NK_BOOL || k == NK_FLT
}

/// The kinds after `r` given those before it (`s`), or `None` when it
/// reads a slot whose kind it cannot take.
fn transfer(r: &GRow, s: &KState, ncvs: usize) -> Option<Out> {
    let ka = kind_of(&r.a, s, ncvs)?;
    let kb = match r.op {
        GOp::Arith(_) | GOp::Div | GOp::Cmp | GOp::Cmp3 | GOp::CmpJmp => kind_of(&r.b, s, ncvs)?,
        _ => 0,
    };
    let mut f = *s;
    let mut j = *s;
    let mut ret = 0;
    match r.op {
        GOp::Arith(_) | GOp::Div => {
            if !num(ka) || !num(kb) {
                return None;
            }
            put_kind(
                &mut f,
                r.dst,
                if ka == NK_FLT || kb == NK_FLT {
                    NK_FLT
                } else {
                    NK_INT
                },
                ncvs,
            )?;
            j = f;
        }
        GOp::Cmp | GOp::Cmp3 => {
            if !num(ka) || !num(kb) {
                return None;
            }
            put_kind(
                &mut f,
                r.dst,
                if r.op == GOp::Cmp { NK_BOOL } else { NK_INT },
                ncvs,
            )?;
            j = f;
        }
        GOp::CmpJmp => {
            if !num(ka) || !num(kb) {
                return None;
            }
        }
        GOp::Not | GOp::ToBool => {
            if !truth(ka) {
                return None;
            }
            put_kind(&mut f, r.dst, NK_BOOL, ncvs)?;
            j = f;
        }
        GOp::Ret => {
            if !(num(ka) || ka == NK_BOOL) {
                return None;
            }
            ret = ka;
        }
        GOp::Move | GOp::AssignT => {
            if !(num(ka) || ka == NK_BOOL) {
                return None;
            }
            put_kind(&mut f, r.dst, ka, ncvs)?;
            if r.op == GOp::AssignT {
                put_kind(&mut f, (r.a.kind, r.a.off), NK_TOP, ncvs)?;
            }
            j = f;
        }
        GOp::Assign => {
            if !(num(ka) || ka == NK_BOOL) {
                return None;
            }
            if r.a.kind == KT {
                put_kind(&mut f, (r.a.kind, r.a.off), NK_TOP, ncvs)?;
            }
            put_kind(&mut f, r.dst, ka, ncvs)?;
            if r.res != u32::MAX {
                put_kind(&mut f, (KT, r.res), ka, ncvs)?;
            }
            j = f;
        }
        GOp::EqLit | GOp::EqLitJmp => {
            if !truth(ka) {
                return None;
            }
            if r.a.kind == KT {
                put_kind(&mut f, (r.a.kind, r.a.off), NK_TOP, ncvs)?;
            }
            j = f;
            if r.op == GOp::EqLit {
                put_kind(&mut f, r.dst, NK_BOOL, ncvs)?;
                j = f;
            }
        }
        GOp::Jz | GOp::Jnz | GOp::JzEx | GOp::JnzEx => {
            if !truth(ka) {
                return None;
            }
            if r.a.kind == KT {
                put_kind(&mut f, (r.a.kind, r.a.off), NK_TOP, ncvs)?;
            }
            j = f;
            if matches!(r.op, GOp::JzEx | GOp::JnzEx) {
                put_kind(&mut j, r.dst, NK_BOOL, ncvs)?;
            }
        }
    }
    Some(Out {
        fall: f,
        jump: j,
        ka,
        kb,
        ret,
    })
}

fn merge(into: &mut KState, from: &KState) -> bool {
    let mut changed = false;
    for (d, s) in into.iter_mut().zip(from) {
        if *d != *s && *d != NK_TOP {
            *d = NK_TOP;
            changed = true;
        }
    }
    changed
}

/// The kinds after a plain int row, by what it reads, writes and leaves.
fn legacy_out(
    row: NRow,
    inst: &Inst,
    s: &KState,
    ncvs: usize,
) -> Result<(KState, KState), &'static str> {
    let (reads, writes, kills) = native_effects(row, inst, ncvs);
    if reads.iter().any(|b| s.get(*b) != Some(&NK_INT)) {
        return Err("reads a slot that is not an int on every path");
    }
    let mut out = *s;
    for b in kills {
        if let Some(k) = out.get_mut(b) {
            *k = NK_TOP;
        }
    }
    for b in writes {
        if let Some(k) = out.get_mut(b) {
            *k = NK_INT;
        }
    }
    Ok((out, out))
}

/// The row `r` of kinds `ka`, `kb` as the plan keeps it: the plain int
/// row it is when its operands are ints, else itself.
fn finish(r: &GRow, ka: u8, kb: u8) -> Result<NRow, &'static str> {
    let ints = ka == NK_INT && kb == NK_INT;
    let g = GRow { ka, kb, ..*r };
    Ok(match r.op {
        GOp::Arith(_) | GOp::Cmp3 if ints => match r.int_row {
            Some((c, m)) => NRow::Op(c, m),
            None => return Err("an int row that has no code here"),
        },
        GOp::AssignT if ka == NK_INT => match r.int_row {
            Some((c, m)) => NRow::Op(c, m),
            None => return Err("an int row that has no code here"),
        },
        GOp::CmpJmp if ints && r.int_row.is_some_and(|(_, m)| jcc_for(m.mask).is_some()) => {
            match r.int_row {
                Some((_, m)) => NRow::Cmp(m, r.target),
                None => return Err("an int row that has no code here"),
            }
        }
        GOp::Ret if ka == NK_INT => NRow::Ret(Arg {
            kind: r.a.kind,
            off: r.a.off,
            lit: r.a.lit,
            chk: false,
        }),
        GOp::Move if ka == NK_INT => NRow::Move(
            Arg {
                kind: r.a.kind,
                off: r.a.off,
                lit: r.a.lit,
                chk: false,
            },
            r.dst.1,
        ),
        _ => NRow::G(g),
    })
}

/// Give every slot a kind at every op (the kinds of the parameters from
/// `sig`), check what every row reads, and settle the rows: plain int
/// rows where the operands are ints, else rows with their kinds. The
/// result is the kind the function returns (the same on every path), or
/// the reason it is refused.
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve(
    rows: &mut [Option<NRow>],
    tape: &[Inst],
    ncvs: usize,
    nparams: usize,
    start: usize,
    sig: u8,
) -> Result<u8, String> {
    let nops = rows.len();
    let mut ins: Vec<Option<KState>> = vec![None; nops];
    let mut first = [NK_TOP; NATIVE_MAX_SLOTS];
    for (k, f) in first.iter_mut().take(nparams).enumerate() {
        *f = if sig & (1 << k) != 0 { NK_FLT } else { NK_INT };
    }
    ins[start] = Some(first);
    let mut work = vec![start];
    while let Some(i) = work.pop() {
        let (Some(row), Some(s)) = (rows[i], ins[i]) else {
            continue;
        };
        let (fall, jump) = match row {
            NRow::G(g) => match transfer(&g, &s, ncvs) {
                Some(o) => (o.fall, o.jump),
                None => return Err(format!("op {i} reads a slot of a kind it cannot take")),
            },
            row => legacy_out(row, &tape[i], &s, ncvs).map_err(|e| format!("op {i} {e}"))?,
        };
        let (next, target) = native_succs(i, row);
        for (succ, out) in [(next, &fall), (target, &jump)] {
            let Some(t) = succ else { continue };
            if t >= nops {
                return Err(format!("op {i} runs off the function"));
            }
            let changed = match &mut ins[t] {
                Some(have) => merge(have, out),
                none => {
                    *none = Some(*out);
                    true
                }
            };
            if changed {
                work.push(t);
            }
        }
    }
    let mut ret = 0;
    for i in 0..nops {
        let (Some(row), Some(s)) = (rows[i], ins[i]) else {
            continue;
        };
        if let NRow::G(g) = row {
            let Some(o) = transfer(&g, &s, ncvs) else {
                return Err(format!("op {i} reads a slot of a kind it cannot take"));
            };
            if o.ret != 0 {
                if ret != 0 && ret != o.ret {
                    return Err("the function returns more than one kind".to_string());
                }
                ret = o.ret;
            }
            rows[i] = Some(finish(&g, o.ka, o.kb).map_err(|e| format!("op {i}: {e}"))?);
        }
    }
    if ret == 0 {
        return Err("the function returns nothing".to_string());
    }
    Ok(ret)
}

/// Whether the plan holds a row only the x86-64 emitter has code for.
pub(super) fn has_g(rows: &[Option<NRow>]) -> bool {
    rows.iter().flatten().any(|r| matches!(r, NRow::G(_)))
}

/// `setcc al` for the jcc opcode `jcc` (the second byte of `0F 8x`).
fn setcc_of(jcc: u8) -> u8 {
    jcc + 0x10
}

impl Emitter {
    /// The operand into `xmm0` as a double, through `rax`.
    fn g_xmm0(&mut self, a: &GArg, k: u8) {
        self.to_rax(a.kind, a.off, a.lit);
        if k == NK_FLT {
            self.put(&[0x66, REX_W, 0x0F, 0x6E, 0xC0]); // movq xmm0, rax
        } else {
            self.cvtsi2sd_rax(0);
        }
    }

    /// The operand into `xmm1` as a double, through `r9`.
    fn g_xmm1(&mut self, b: &GArg, k: u8) {
        self.to_r9(b.kind, b.off, b.lit);
        if k == NK_FLT {
            self.put(&[0x66, REX_W | REX_B, 0x0F, 0x6E, 0xC9]); // movq xmm1, r9
        } else {
            self.put(&[0xF2, REX_W | REX_B, 0x0F, 0x2A, 0xC9]); // cvtsi2sd xmm1, r9
        }
    }

    /// The operand's truth into the flags: ZF is set when it is false. A
    /// float is false for `+0.0` and `-0.0`, whose bits are zero once the
    /// sign is shifted out (`shl rax, 1` sets ZF from the result); a NaN
    /// keeps a non-zero fraction or exponent, so it is true.
    fn g_truth_flags(&mut self, a: &GArg, k: u8) {
        self.to_rax(a.kind, a.off, a.lit);
        if k == NK_FLT {
            self.put(&[REX_W, 0xD1, 0xE0]); // shl rax, 1
        } else {
            self.put(&[REX_W, 0x85, 0xC0]); // test rax, rax
        }
    }

    /// `a / b` of two numbers (`r.ka`, `r.kb`) into `rax` as an int (both
    /// ints: `zend_operators.c` `div_function_base` gives an int only for an
    /// exact quotient) or a double's bits (`movq rax, xmm0`). A zero
    /// divisor (`DivisionByZeroError`) and an int quotient that is no int
    /// (inexact, or `PHP_INT_MIN / -1`) go to `bail`: the interpreter
    /// makes the call, and throws or makes the float.
    fn g_div_rax(&mut self, r: &GRow, bail: Target) {
        if r.ka == NK_INT && r.kb == NK_INT {
            self.to_rax(r.a.kind, r.a.off, r.a.lit);
            self.to_r9(r.b.kind, r.b.off, r.b.lit);
            self.put(&[0x4D, 0x85, 0xC9]); // test r9, r9
            self.jcc(0x84, bail); // jz: division by zero
                                  // `a / -1` is `-a` unless `a` is `PHP_INT_MIN` (a float), and
                                  // `idiv` would trap on it: the interpreter's.
            self.put(&[0x49, 0x83, 0xF9, 0xFF]); // cmp r9, -1
            self.jcc(0x84, bail); // je
            self.put(&[0x48, 0x99]); // cqo
            self.put(&[0x49, 0xF7, 0xF9]); // idiv r9
            self.put(&[0x48, 0x85, 0xD2]); // test rdx, rdx: a remainder is a float quotient
            self.jcc(0x85, bail); // jne
            return;
        }
        self.g_xmm0(&r.a, r.ka);
        self.g_xmm1(&r.b, r.kb);
        // r9 holds the divisor as given: zero (an int) or zero bits with the
        // sign shifted out (`+0.0`, `-0.0`) is a zero divisor; a NaN is not.
        self.put(&[0x4C, 0x89, 0xCA]); // mov rdx, r9
        if r.kb == NK_FLT {
            self.put(&[REX_W, 0xD1, 0xE2]); // shl rdx, 1
        } else {
            self.put(&[REX_W, 0x85, 0xD2]); // test rdx, rdx
        }
        self.jcc(0x84, bail); // jz: division by zero
        self.put(&[0xF2, 0x0F, 0x5E, 0xC1]); // divsd xmm0, xmm1
        self.put(&[0x66, REX_W, 0x0F, 0x7E, 0xC0]); // movq rax, xmm0
    }

    /// A comparison of two numbers true for `r.mask`: `Some(b)` when its
    /// outcome is known without looking (an int against a float under
    /// `===`), else the result (0 or 1) in `al`.
    fn g_cmp_al(&mut self, r: &GRow) -> Option<bool> {
        let (ka, kb) = (r.ka, r.kb);
        if (ka == NK_INT) != (kb == NK_INT) && r.mask & IDENTITY != 0 {
            return Some(r.mask & MISMATCH != 0);
        }
        if ka == NK_INT && kb == NK_INT {
            self.to_rax(r.a.kind, r.a.off, r.a.lit);
            self.to_r9(r.b.kind, r.b.off, r.b.lit);
            self.put(&[REX_W | REX_R, 0x39, 0xC8]); // cmp rax, r9
            let jcc = jcc_for(r.mask & 7).unwrap_or(0x85);
            self.put(&[0x0F, setcc_of(jcc), 0xC0]); // setcc al
            return None;
        }
        self.g_xmm0(&r.a, ka);
        self.g_xmm1(&r.b, kb);
        let (simple, invert) = fcmp_plan(r.mask).unwrap_or((EQUAL, false));
        // `ucomisd` leaves CF=1 for "below" and for "unordered" alike, ZF=1
        // for "equal" and "unordered", PF=1 for "unordered": `a < b` is
        // `b > a` by CF alone (`seta`), which is false when unordered.
        if simple == LESS || simple == LESS | EQUAL {
            self.put(&[0x66, 0x0F, 0x2E, 0xC8]); // ucomisd xmm1, xmm0
        } else {
            self.put(&[0x66, 0x0F, 0x2E, 0xC1]); // ucomisd xmm0, xmm1
        }
        match simple {
            LESS | GREATER => self.put(&[0x0F, 0x97, 0xC0]), // seta al
            s if s == LESS | EQUAL || s == GREATER | EQUAL => {
                self.put(&[0x0F, 0x93, 0xC0]); // setae al
            }
            EQUAL => {
                self.put(&[0x0F, 0x94, 0xC0]); // sete al
                self.put(&[0x0F, 0x9B, 0xC1]); // setnp cl
                self.put(&[0x20, 0xC8]); // and al, cl
            }
            _ => {
                self.put(&[0x0F, 0x95, 0xC0]); // setne al
                self.put(&[0x0F, 0x9A, 0xC1]); // setp cl
                self.put(&[0x08, 0xC8]); // or al, cl
            }
        }
        if invert {
            self.put(&[0x34, 0x01]); // xor al, 1
        }
        None
    }

    /// An equality row with a literal (`r.b`: a bool, `null`, or a string
    /// or an empty array under `===`), of a slot of a known kind. Compared
    /// with a bool or `null` as `zend_compare` does (a number is converted
    /// to bool, a NaN is true), the answer is whether the slot's truth is
    /// the literal's; under `===` only a bool slot can be the same type, and
    /// a number, a string or an empty array is never identical to the others.
    /// The result goes to `r.dst` as a bool, or decides the jump to `target`.
    fn g_eq_lit(&mut self, r: &GRow, target: Target) {
        use super::super::scalar::{EQ_IDENT, EQ_JMP_IF, EQ_NEG};
        let (ident, neg) = (r.mask & EQ_IDENT != 0, r.mask & EQ_NEG != 0);
        // The truth the slot must have for the two to be equal, if it can be
        // equal at all.
        let want = match (r.b.lk, ident) {
            (LK_NULL, false) => Some(false),
            (NK_BOOL, false) => Some(r.b.lit != 0),
            (NK_BOOL, true) if r.ka == NK_BOOL => Some(r.b.lit != 0),
            _ => None,
        };
        let jump = r.op == GOp::EqLitJmp;
        let jump_if = r.mask & EQ_JMP_IF != 0;
        let Some(want) = want else {
            // Never equal: the result is `neg`.
            if jump {
                if neg == jump_if {
                    self.jmp(target);
                }
            } else {
                self.put(&[0xB8, u8::from(neg), 0, 0, 0]); // mov eax, neg
                self.store_int(r.dst.0, r.dst.1);
            }
            return;
        };
        self.g_truth_flags(&r.a, r.ka);
        // The result is "truth == x".
        let x = want != neg;
        if jump {
            // Jump when the result is `jump_if`: truth == x == jump_if.
            let y = if jump_if { x } else { !x };
            self.jcc(if y { 0x85 } else { 0x84 }, target); // jne / je
        } else {
            self.put(&[0x0F, if x { 0x95 } else { 0x94 }, 0xC0]); // setne / sete al
            self.put(&[0x0F, 0xB6, 0xC0]); // movzx eax, al
            self.store_int(r.dst.0, r.dst.1);
        }
    }

    /// The machine code of the row `r` at op `i` (`frame`: the size of
    /// the native frame a `return` pops).
    pub(super) fn emit_g(&mut self, r: &GRow, i: usize, frame: u32, bail: Target) {
        let next = Target::Label(i + r.step);
        let target = Target::Label(r.target);
        match r.op {
            GOp::Arith(sub) => {
                // Only a row with a float operand is left here.
                self.g_xmm0(&r.a, r.ka);
                self.g_xmm1(&r.b, r.kb);
                let code = match sub {
                    0 => 0x58, // addsd
                    1 => 0x5C, // subsd
                    _ => 0x59, // mulsd
                };
                self.put(&[0xF2, 0x0F, code, 0xC1]); // op xmm0, xmm1
                self.put(&[0x66, REX_W, 0x0F, 0x7E, 0xC0]); // movq rax, xmm0
                self.store_int(r.dst.0, r.dst.1);
            }
            GOp::Div => {
                self.g_div_rax(r, bail);
                self.store_int(r.dst.0, r.dst.1);
            }
            GOp::Assign => {
                self.to_rax(r.a.kind, r.a.off, r.a.lit);
                self.store_int(r.dst.0, r.dst.1);
                if r.res != u32::MAX {
                    self.store_int(KT, r.res);
                }
            }
            GOp::EqLit | GOp::EqLitJmp => self.g_eq_lit(r, target),
            GOp::Cmp => {
                match self.g_cmp_al(r) {
                    Some(b) => self.put(&[0xB8, u8::from(b), 0, 0, 0]), // mov eax, b
                    None => self.put(&[0x0F, 0xB6, 0xC0]),              // movzx eax, al
                }
                self.store_int(r.dst.0, r.dst.1);
            }
            GOp::Cmp3 => {
                // Only a row with a float operand is left here: 1 when
                // unordered, as `zend_compare` of a NaN.
                self.g_xmm0(&r.a, r.ka);
                self.g_xmm1(&r.b, r.kb);
                self.put(&[0x66, 0x0F, 0x2E, 0xC1]); // ucomisd xmm0, xmm1
                self.put(&[0x0F, 0x9B, 0xC2]); // setnp dl
                self.put(&[0x0F, 0x92, 0xC0]); // setb al
                self.put(&[0x0F, 0x94, 0xC1]); // sete cl
                self.put(&[0x20, 0xD0]); // and al, dl
                self.put(&[0x20, 0xD1]); // and cl, dl
                self.put(&[0x00, 0xC0]); // add al, al
                self.put(&[0x00, 0xC8]); // add al, cl
                self.put(&[0x0F, 0xB6, 0xC0]); // movzx eax, al
                self.put(&[0xB9, 1, 0, 0, 0]); // mov ecx, 1
                self.put(&[0x29, 0xC1]); // sub ecx, eax
                self.put(&[0x48, 0x63, 0xC1]); // movsxd rax, ecx
                self.store_int(r.dst.0, r.dst.1);
            }
            GOp::CmpJmp => match self.g_cmp_al(r) {
                Some(true) => self.jmp(target),
                Some(false) => {}
                None => {
                    self.put(&[0x84, 0xC0]); // test al, al
                    self.jcc(0x85, target); // jne
                }
            },
            GOp::Not | GOp::ToBool => {
                self.g_truth_flags(&r.a, r.ka);
                let cc = if r.op == GOp::Not { 0x94 } else { 0x95 };
                self.put(&[0x0F, cc, 0xC0]); // sete / setne al
                self.put(&[0x0F, 0xB6, 0xC0]); // movzx eax, al
                self.store_int(r.dst.0, r.dst.1);
            }
            GOp::Ret => {
                self.to_rax(r.a.kind, r.a.off, r.a.lit);
                self.put(&[0x48, 0x81, 0xC4]); // add rsp, frame
                self.put(&frame.to_le_bytes());
                self.put(&[0x5E, 0x5F, 0xC3]); // pop rsi; pop rdi; ret
            }
            GOp::Move | GOp::AssignT => {
                self.to_rax(r.a.kind, r.a.off, r.a.lit);
                self.store_int(r.dst.0, r.dst.1);
            }
            GOp::Jz | GOp::Jnz => {
                self.g_truth_flags(&r.a, r.ka);
                self.jcc(if r.op == GOp::Jz { 0x84 } else { 0x85 }, target);
            }
            GOp::JzEx | GOp::JnzEx => {
                self.g_truth_flags(&r.a, r.ka);
                // The jump is taken on the value the op stores.
                let jump_on_zero = r.op == GOp::JzEx;
                self.jcc(if jump_on_zero { 0x85 } else { 0x84 }, next);
                self.store_imm_base(r.dst.0, r.dst.1, i32::from(!jump_on_zero));
                self.jmp(target);
            }
        }
    }
}
