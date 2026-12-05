// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The tape: pre-decoded, specialised instructions for the frame-local loop.
//!
//! php-src decides at compile time which handler runs an instruction:
//! `zend_vm_gen.php` generates one handler per opcode and operand-kind
//! combination (`ZEND_ADD_SPEC_TMPVARCV_CONST`, the smart-branch variants
//! `ZEND_IS_SMALLER_SPEC_TMPVARCV_TMPVARCV_JMPNZ` ...), an operand is a byte
//! offset from the frame (`EX_VAR`), and an instruction costs a handful of
//! machine instructions before its real work (ref: `Zend/zend_vm_def.h`,
//! `Zend/zend_vm_execute.h`, `Zend/zend_execute.h`).
//!
//! [`Op`] is the opposite: one generic instruction per operation, whose
//! operand kinds ([`Operand`]), sub-operation (`++` or `--`, which
//! comparison) and fused successor are data that [`super::hot::step`] decodes
//! on every execution, through bounds-checked slot vectors. Measured on
//! `for ($i = 0; $i < $n; $i++) {}`, one fused op took 95 machine
//! instructions against 30 for php-src's two handlers, 80 of them overhead.
//!
//! The tape is the same program decoded once: [`lower`] turns each `Op` of
//! an op array into an [`Inst`] at the same index, whose opcode ([`TOp`])
//! names the operation *and* the kinds of its operands, and whose operand
//! fields are byte offsets into the frame's compiled-variable or temporary
//! slots (or an immediate integer). [`run_tape`] executes it with a `match`
//! on the opcode and unchecked slot access, polling for a safe point only
//! where a jump is taken.
//!
//! Only what cannot fail is specialised: plain numbers in plain slots. An
//! instruction whose operands are anything else (a string, a reference, an
//! undefined variable, an overflow) has changed nothing when it finds out
//! and hands the op to [`super::hot::step`], the bounds-checked fast path
//! that existed before, which in turn hands what it does not handle to the
//! generic op in `Vm::run`. Ops with no specialised form are [`TOp::Step`]
//! (run by `step`) or [`TOp::Exit`] (not hot ops: back to `Vm::run`), so a
//! tape always describes the whole op array and behaviour never depends on
//! what is specialised.
//!
//! # Families
//!
//! The numeric instructions (smart branches, `+ - *`, `++`/`--`, scalar
//! assignments) are generated here by [`tape_ops!`] from tables of operand
//! kinds. Every other specialised instruction belongs to a family module,
//! which decodes its ops (`lower`) and holds their handlers; a row of the
//! `family` table of the [`tape_ops!`] invocation gives each instruction
//! its opcode, its handler, the number of ops it covers and how it ends:
//!
//! * [`scalar`]: the rest of the frame-local scalar ops (bit operations,
//!   `%`, `/`, comparisons into a temporary, `!`, truth jumps, `??`, `?:`,
//!   the fused assign-and-branch forms);
//! * [`dims`]: array elements of a variable (`$a[k]` read, write, `op=`,
//!   `++`, `isset`, `foreach`);
//! * [`props`]: object and static properties, constants;
//! * [`strs`]: strings and the builtin ops (`.`, `.=`, `strlen()`,
//!   `count()`, type tests, `isset`/`empty`, casts);
//! * [`calls`]: calls and returns of user functions.
//!
//! A handler has the contract of a hot op's fast path
//! ([`super::hot`]): it completes its op without diagnostics, user code or
//! frame changes, or it changes nothing and says so, and the op then runs
//! through [`super::hot::step`]. A handler that may release a value or
//! allocate ends with a poll for a safe point (a queued destructor, a
//! delayed `memory_limit` violation), as every hot op does.
//!
//! # Safety
//!
//! Slot access is unchecked. It is sound because [`lower`] only emits a
//! specialised instruction when every slot offset in it is below the op
//! array's slot counts (`cv_names.len()`, `num_tmps`) or literal count and
//! every jump target is inside the tape, and [`run_tape`] only runs the tape
//! on a frame whose slot vectors are at least that long ([`usable`]). The
//! tape ends in an [`TOp::Exit`] sentinel, so an instruction pointer that
//! advances past the last op stops there.

use super::hot::{self, DECLINED, LEFT, NO_SAFE_POINT, SWITCHED};
use super::Num;
use crate::opcode::{BinKind, ClassSpec, Code, FetchMode, Op, OpArray, Operand};
use crate::vm::{CvSlot, Frame, Vm};
use php_runtime::{BinaryOp, Value};
use php_runtime::{Kind, Owned};
use std::cell::OnceCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, AtomicUsize};
use std::sync::OnceLock;

/// log2 of the size of a slot (a compiled variable, a temporary, a
/// literal): an operand's byte offset is its index shifted by this.
const SLOT_SHIFT: u32 = 4;

/// One more than the largest slot index a tape operand can name (its byte
/// offset then fits the operand field with room to spare).
const SLOT_LIMIT: u32 = 1 << 27;

// The layout the byte offsets rely on.
const _: () = {
    assert!(std::mem::size_of::<Value>() == 1 << SLOT_SHIFT);
    assert!(std::mem::size_of::<Value>() == 1 << SLOT_SHIFT);
    assert!(std::mem::size_of::<CvSlot>() == 1 << SLOT_SHIFT);
    assert!(std::mem::align_of::<CvSlot>() == std::mem::align_of::<Option<Value>>());
    assert!(std::mem::size_of::<Inst>() == 32);
};

/// An op array's tape ([`OpArray::tape`]), decoded when the op array first
/// runs in [`run_tape`].
///
/// Its buffer is kept out of `memory_get_usage()`, like the run-time cache
/// (php-src's handlers and operand offsets are part of the op array the
/// compiler allocated; decoding on first use must not show as memory the
/// script allocated between two readings).
#[derive(Default)]
pub(crate) struct Lowered {
    insts: OnceCell<Box<[Inst]>>,
}

impl Lowered {
    /// The instructions of `code` (whose they are), decoded on first use.
    #[inline]
    pub(crate) fn insts<'a>(&'a self, code: &OpArray) -> &'a [Inst] {
        self.insts
            .get_or_init(|| php_memlimit::persistent(|| lower(code)))
    }

    /// The instructions, if they are decoded yet.
    #[inline]
    pub(crate) fn get(&self) -> Option<&[Inst]> {
        self.insts.get().map(|t| &**t)
    }
}

impl Drop for Lowered {
    fn drop(&mut self) {
        if let Some(buf) = self.insts.take() {
            php_memlimit::persistent(|| drop(buf));
        }
    }
}

impl std::fmt::Debug for Lowered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.insts.get() {
            Some(t) => write!(f, "Lowered({} instructions)", t.len()),
            None => f.write_str("Lowered(not decoded)"),
        }
    }
}

/// What one thread keeps for an op array's tape ([`crate::opcode::Code`]):
/// the call plans, what `new` sites learned and the trace JIT's tables.
/// They name classes, functions and compiled traces of this thread, so
/// they are not shared with the instructions ([`Lowered`]).
#[derive(Default)]
pub(crate) struct Tape {
    /// Set once this thread made the plan slots and the JIT's tables for
    /// the instructions.
    prepared: OnceCell<()>,
    /// The trace JIT's per-instruction hot-loop tables (see [`jit`]),
    /// created when the tape is decoded with the JIT enabled. Their raw
    /// pointers sit beside the cell so [`run_tape`] reads them with two
    /// plain loads; `kill` nulls them (freeing the traces for later
    /// frames of this tape) while the cell keeps the arrays alive for
    /// frames already running.
    jit: OnceCell<jit::Tables>,
    jit_cnt: std::sync::atomic::AtomicPtr<AtomicI32>,
    jit_tr: std::sync::atomic::AtomicPtr<AtomicUsize>,
    /// A trace from this tape has proved useful (see [`Tape::jit_good`]).
    jit_good: std::sync::atomic::AtomicBool,
    /// What `calls::new_stored` found out about each `new` instruction that
    /// ran a constructor as stores, by the instruction's site number
    /// (`Inst.p`): see [`calls::NewSite`]. Grown outside the counted heap,
    /// like the op array's other run-time caches.
    new_sites: std::cell::RefCell<Vec<calls::NewSite>>,
    /// The call plans of this tape's [`calls::CALL_PLAN`] instructions, by
    /// op index (see [`calls::Plan`]).
    plans: OnceCell<Box<[calls::PlanSlot]>>,
    /// Whether a plan (or a site's "no plan" mark) may have been stored
    /// since [`Tape::clear_plans`] last ran: set by `calls::plan_store`,
    /// the only writer of the slots. A cached script's op arrays are
    /// cleared at every request that includes it, and most never ran since.
    plans_stored: std::cell::Cell<bool>,
    /// Hot ops of the op array run without its tape so far ([`Tape::ready`]),
    /// or `u32::MAX` once it is known to have a loop (taped at once).
    untaped_runs: std::cell::Cell<u32>,
    /// Whether the op array was looked at for a loop.
    loop_checked: std::cell::Cell<bool>,
}

impl Tape {
    /// Whether the tape is built, or now worth building: once the op array
    /// has run more hot ops without it than it has ops (a second call, or
    /// a loop going round). Building costs some 340 instructions per op,
    /// more than running the ops of a body that runs once (a file's main
    /// code, much of an application's bootstrap) the general way.
    #[inline]
    pub(crate) fn ready(&self, code: &OpArray) -> bool {
        if code.lowered.get().is_some() && self.prepared.get().is_some() {
            return true;
        }
        // An op array with a loop (a backward jump) is taped at once: its
        // loop is where a tape pays, and it may well run only once.
        if !self.loop_checked.replace(true) && has_backward_jump(code) {
            self.untaped_runs.set(u32::MAX);
        }
        let n = self.untaped_runs.get().saturating_add(1);
        self.untaped_runs.set(n);
        n as usize > code.ops.len()
    }

    /// The instructions, decoded from `code` on first use (by whichever
    /// thread runs it first), with this thread's plan slots and JIT tables
    /// made the first time this thread runs them.
    #[inline]
    pub(crate) fn get<'a>(&self, code: &'a OpArray) -> &'a [Inst] {
        let tape: &'a [Inst] = code.lowered.insts(code);
        self.prepared.get_or_init(|| {
            php_memlimit::persistent(|| {
                // A slot per call site that may get a plan.
                let sites = tape
                    .iter()
                    .filter(|i| i.op == TOp::CallInit && i.k == calls::CALL_PLAN)
                    .count();
                if sites != 0 {
                    let _ = self
                        .plans
                        .set((0..sites).map(|_| calls::PlanSlot::empty()).collect());
                }
                // Tables only for a tape that has a loop the JIT could
                // ever compile: without them `run_tape` picks the core
                // without the back-edge hook for every frame of it.
                if jit::enabled() && jit::has_loop_close(tape) {
                    self.jit_init(tape);
                }
            });
        });
        tape
    }

    /// Empties the call plans (see [`calls::PlanSlot`]): with the op
    /// array's other run-time caches, between requests.
    pub(crate) fn clear_plans(&self) {
        if !self.plans_stored.replace(false) {
            return;
        }
        if let Some(plans) = self.plans.get() {
            for slot in plans {
                slot.clear();
            }
        }
    }

    /// The hot-loop tables, created with the tape.
    fn jit_init(&self, tape: &[Inst]) {
        let jt = self.jit.get_or_init(|| jit::Tables::new(tape));
        self.jit_cnt
            .store(jt.cnt().cast_mut(), std::sync::atomic::Ordering::Relaxed);
        self.jit_tr
            .store(jt.tr().cast_mut(), std::sync::atomic::Ordering::Relaxed);
    }

    /// Stop arming traces for this tape (a trace was refused or its
    /// guards failed): frames entered after this run the tape fully
    /// interpreted, without the per-back-edge hook.
    pub(crate) fn jit_kill(&self) {
        self.jit_cnt
            .store(std::ptr::null_mut(), std::sync::atomic::Ordering::Relaxed);
        self.jit_tr
            .store(std::ptr::null_mut(), std::sync::atomic::Ordering::Relaxed);
    }

    /// This tape produced a trace that paid for itself (compiled, or ran
    /// to a poll/cap): never kill its tracing.
    pub(crate) fn jit_good(&self) {
        self.jit_good
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// A loop of this tape that was refused or whose trace failed its
    /// entry guards has run on for a while (`jit::back_edge` counts its
    /// back edges). If this tape has not produced a useful trace yet, stop
    /// hooking its back edges (frames entered after this run it fully
    /// interpreted); the per-back-edge hook is worth its cost once a trace
    /// has paid off. Returns whether the tape was killed (so callers can
    /// stop hooking their own back edges too).
    pub(crate) fn jit_bad(&self) -> bool {
        if self.jit_good.load(std::sync::atomic::Ordering::Relaxed) {
            return false;
        }
        self.jit_kill();
        true
    }
}

impl Drop for Tape {
    fn drop(&mut self) {
        let sites = self.new_sites.get_mut();
        if sites.capacity() != 0 {
            // The class handles go as the counted memory they pin, the
            // buffer as it came.
            sites.clear();
            let sites = std::mem::take(sites);
            php_memlimit::persistent(|| drop(sites));
        }
    }
}

impl std::fmt::Debug for Tape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.prepared.get().is_some() {
            f.write_str("Tape(ready)")
        } else {
            f.write_str("Tape(not run on this thread)")
        }
    }
}

/// Operand kind: a compiled variable (`a`/`b` is its byte offset among the
/// frame's compiled variables).
const KC: u8 = 0;
/// Operand kind: a temporary (byte offset among the frame's temporaries).
const KT: u8 = 1;
/// Operand kind: an integer literal that fits `i32`, stored in the operand
/// field itself.
const KI: u8 = 2;
/// Operand kind: any other numeric literal (byte offset in the literal
/// table).
const KL: u8 = 3;
/// Operand kind: a byte offset from `rdx`, the JIT's per-trace scratch
/// buffer holding an inlined callee's slots (JIT-only; no tape family
/// emits it).
const KR: u8 = 4;

/// One pre-decoded instruction (32 bytes, the size of an [`Op`] and of a
/// `zend_op`).
///
/// What the operand fields hold is the instruction's own business (its
/// family's `lower` writes them and its handler reads them), with one
/// rule: an instruction that jumps has its target in `c`, as a signed byte
/// offset from itself ([`rel`]).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Inst {
    /// What to do, operand kinds included.
    op: TOp,
    /// The comparison mask of a smart branch
    /// ([`crate::opcode::cmp_outcome`]); free for other instructions.
    k: u8,
    /// A small extra operand.
    #[allow(dead_code)] // for the family modules
    e: u8,
    /// First operand.
    a: u32,
    /// Second operand.
    b: u32,
    /// Result slot (byte offset), or the jump target.
    c: u32,
    /// Fourth operand.
    #[allow(dead_code)] // for the family modules
    d: u32,
    /// Set by [`lower`], not by the families: whether `Vm::run` enters the
    /// tape at this instruction ([`worth_entering`]).
    enter: bool,
    /// Set by [`lower`]: whether the op's old fast path is
    /// `hot::step_ext` (not one of `hot::step`'s own arms), where a
    /// declined instruction hands it.
    ext: bool,
    /// A pointer-sized operand (the address of something that lives as
    /// long as the op array, such as a cache entry the tape owns).
    #[allow(dead_code)] // for the family modules
    p: usize,
}

impl Inst {
    const fn plain(op: TOp) -> Inst {
        Inst {
            op,
            k: 0,
            e: 0,
            a: 0,
            b: 0,
            c: 0,
            d: 0,
            enter: false,
            ext: false,
            p: 0,
        }
    }
}

/// The bases the operand offsets of a frame's instructions are relative to.
#[derive(Clone, Copy)]
struct St {
    /// The frame's compiled variables (`[Value]`).
    cvs: *mut u8,
    /// The frame's temporaries (`[Value]`).
    tmps: *mut u8,
    /// The op array's literals (`[Value]`).
    lits: *const u8,
    /// The frame itself, for what is not a slot (`$this`, the op array).
    #[allow(dead_code)] // for the family modules
    f: *mut Frame,
}

/// The compiled-variable slot at byte offset `off`.
///
/// # Safety
/// `off` is a slot offset [`lower`] validated for the frame `st` is of.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always, clippy::cast_ptr_alignment)] // a slot offset from a slot vector's base
unsafe fn cv_slot<'a>(st: St, off: u32) -> &'a mut Value {
    // SAFETY: the caller's contract; a `CvSlot` is a transparent zval.
    unsafe { &mut *st.cvs.add(off as usize).cast::<Value>() }
}

/// The temporary slot at byte offset `off`.
///
/// # Safety
/// As [`cv_slot`].
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always, clippy::cast_ptr_alignment)] // a slot offset from a slot vector's base
unsafe fn tmp_slot<'a>(st: St, off: u32) -> &'a mut Value {
    // SAFETY: the caller's contract.
    unsafe { &mut *st.tmps.add(off as usize).cast::<Value>() }
}

/// The slot bases of frame `f`, as [`run_tape`] derives them: what a thin
/// handler (`fam_arm!`'s `_f` modes) reads its operands through.
///
/// # Safety
/// `f` is the current frame, whose slot vectors the tape's offsets fit.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // a few loads at the top of a thin handler
unsafe fn frame_st(f: *mut Frame) -> St {
    // SAFETY: the caller's contract.
    let fr = unsafe { &mut *f };
    St {
        cvs: fr.slots.cvs_mut().as_mut_ptr().cast(),
        tmps: fr.slots.tmps_mut().as_mut_ptr().cast(),
        lits: fr.code().literals.as_ptr().cast(),
        f,
    }
}

/// The number operand `x` of kind `K` holds; `None` when it holds anything
/// else (or is an undefined variable).
///
/// # Safety
/// As [`cv_slot`]; for [`KL`], `x` is a validated literal offset.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(
    clippy::inline_always,
    clippy::cast_possible_wrap,
    clippy::cast_ptr_alignment // a slot offset from a slot vector's base
)]
unsafe fn num<const K: u8>(st: St, x: u32) -> Option<Num> {
    // SAFETY: the caller's contract: `x` is a validated offset of the kind
    // `K` names.
    let v: &Value = unsafe {
        match K {
            // (`IS_UNDEF` is no number: no separate test.)
            KC => &*st.cvs.add(x as usize).cast::<Value>(),
            KT => &*st.tmps.add(x as usize).cast::<Value>(),
            KI => return Some(Num::Int(i64::from(x as i32))),
            _ => &*st.lits.add(x as usize).cast::<Value>(),
        }
    };
    crate::exec::hot::num_of_value(v)
}

/// Whether a temporary slot holds nothing to release (a store over it is a
/// plain write).
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
fn is_scalar(v: &Value) -> bool {
    v.ty_in(
        php_runtime::tymask::UNDEF
            | php_runtime::tymask::NULL
            | php_runtime::tymask::BOOL
            | php_runtime::tymask::LONG
            | php_runtime::tymask::DOUBLE,
    )
}

/// The scalar `v` holds, copied; `None` for anything reference-counted.
/// (Where the value is known to be a scalar, copying its 16 bytes with
/// `std::ptr::read` is cheaper: this rebuilds it variant by variant.)
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always, dead_code)] // for the family modules
fn scalar_of(v: &Value) -> Option<Value> {
    match v.kind() {
        Kind::Undef | Kind::Null => Some(Value::Null),
        Kind::Bool(b) => Some(Value::Bool(*b)),
        Kind::Int(i) => Some(Value::Int(*i)),
        Kind::Float(f) => Some(Value::Float(*f)),
        _ => None,
    }
}

/// Whether two ints compare as a smart branch whose mask has the int
/// outcomes `M` (`LESS` = 1, `EQUAL` = 2, `GREATER` = 4) takes its jump:
/// `(M & int_outcome(x, y)) != 0`, as one comparison.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
fn int_test<const M: u8>(x: i64, y: i64) -> bool {
    match M {
        1 => x < y,
        3 => x <= y,
        4 => x > y,
        6 => x >= y,
        2 => x == y,
        _ => x != y,
    }
}

macro_rules! int_arith {
    (Add, $x:expr, $y:expr) => {
        $x.checked_add($y)
    };
    (Sub, $x:expr, $y:expr) => {
        $x.checked_sub($y)
    };
    (Mul, $x:expr, $y:expr) => {
        $x.checked_mul($y)
    };
}

macro_rules! float_arith {
    (Add, $x:expr, $y:expr) => {
        $x + $y
    };
    (Sub, $x:expr, $y:expr) => {
        $x - $y
    };
    (Mul, $x:expr, $y:expr) => {
        $x * $y
    };
}

/// Why [`run_core`] stopped: the op at `ip` is not specialised, or its
/// operands are not what its instruction handles (nothing changed): it runs
/// through [`hot::step`].
const WHY_STEP: u8 = 0;
/// Why [`run_core`] stopped: the op at `ip` is not a hot op.
const WHY_EXIT: u8 = 1;
/// Why [`run_core`] stopped: the op at `ip` is a hot op outside
/// [`hot::step`]'s core arms: it runs through [`hot::step_ext`].
const WHY_EXT: u8 = 3;
/// Why [`run_core`] stopped: the op at `ip` starts a call or passes an
/// argument ([`calls`]), which [`run_tape`] runs with the VM at hand.
const WHY_CALL: u8 = 4;
/// Why [`run_core`] stopped: the jump at `at` was taken (to `ip`) and a safe
/// point is due.
const WHY_POLL: u8 = 2;
/// Why [`run_core`] stopped: the op at `ip` is one [`run_vm_op`] runs with
/// the VM at hand (a read through the global scope, a frameless call).
const WHY_VM: u8 = 5;

/// Where and why [`run_core`] stopped.
struct Out {
    ip: *const Inst,
    at: *const Inst,
    why: u8,
}

/// The truth of the temporary a jump tests, which the jump consumes
/// (`ZEND_JMPZ` / `ZEND_JMPNZ` of a `TMP`: `i_zend_is_true`, then the
/// operand's release): a bool, an int, a null, a float that is no NaN, a
/// string (released out of line), or an array or object whose release
/// frees nothing it holds (`scalar::rc_tmp_truth`). `None`, nothing
/// changed, for anything else: a NaN (the generic op reports it), an array
/// or an object the temporary alone holds (its release may queue a
/// destructor), a reference.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
// The test of the tape's jumps on a temporary; a float's truth is its
// comparison with zero.
#[allow(clippy::inline_always, clippy::float_cmp)]
fn tmp_truth(slot: &mut Value) -> Option<bool> {
    // The bool a comparison into the temporary left (`ZEND_IS_SMALLER` &
    // co. before the jump): nearly every jump of a temporary (measured on
    // WordPress: 97%), on a test of its own. As one case of the match
    // below, it was reached through a jump table on the tag, a second
    // indirect jump in the row.
    let t = slot.ty();
    if t == php_runtime::ty::TRUE || t == php_runtime::ty::FALSE {
        // A scalar owns nothing: overwritten without the drop glue.
        std::mem::forget(std::mem::take(slot));
        return Some(t == php_runtime::ty::TRUE);
    }
    std::hint::cold_path();
    let truth = match slot.kind() {
        Kind::Bool(b) => *b,
        Kind::Int(i) => *i != 0,
        Kind::Undef | Kind::Null => false,
        Kind::Float(x) if !x.is_nan() => *x != 0.0,
        Kind::Str(_) => return Some(str_truth(slot)),
        Kind::Array(_) | Kind::Object(_) => return scalar::rc_tmp_truth(slot),
        _ => return None,
    };
    // A scalar owns nothing: overwritten without the drop glue.
    std::mem::forget(std::mem::take(slot));
    Some(truth)
}

/// [`tmp_truth`] of a temporary holding a string, which is released: false
/// for `""` and `"0"` (`zend_is_true` of a string).
#[inline(never)]
fn str_truth(slot: &mut Value) -> bool {
    match std::mem::take(slot).into_owned() {
        Owned::Str(s) => !(s.is_empty() || s.as_bytes() == b"0"),
        // Not reached: the caller saw a string.
        _ => false,
    }
}

#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
fn step_out(ip: *const Inst) -> Out {
    Out {
        ip,
        at: ip,
        why: WHY_STEP,
    }
}

/// `interrupt::safe_point_due`, for the code of [`run_tape`],
/// [`run_core`] and [`light_run`]: `EG(vm_interrupt)`'s test, one compare
/// of the flag in place (under ZTS a constant-initialised thread-local
/// byte, addressed off the thread pointer: no lazy-initialisation test
/// and no pointer to load first, so nothing to set up on the way into the
/// loops either).
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // the per-instruction poll
fn due() -> bool {
    crate::interrupt::safe_point_due()
}

/// A row that declined (its operands are not what it handles): the way
/// out to the generic step, laid out off the core loop's straight path.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
fn declined(ip: *const Inst) -> Out {
    std::hint::cold_path();
    step_out(ip)
}

/// The instruction after a fused loop step that did not jump back (its
/// smart branch and jump op skipped): out of line and cold, so that the
/// compiler lays the loop's jump back out as the straight path (inline, it
/// put the jump out of line: one more instruction per iteration).
#[cold]
#[inline(never)]
fn loop_exit(ip: *const Inst) -> *const Inst {
    ip.wrapping_add(3)
}

/// Takes the jump of the instruction at `$ip` and polls for a safe point,
/// as `ZEND_VM_JMP` does (`ZEND_VM_INTERRUPT_CHECK`): the instructions
/// between two taken jumps are specialised ones, which queue no destructor
/// and allocate nothing, so only an asynchronous request (a signal, a
/// timeout) can be pending, and it is seen here.
macro_rules! take_jump {
    ($ip:ident, $inst:ident, $st:ident, $jit:expr, $ctx:expr) => {{
        let at = $ip;
        #[allow(clippy::cast_possible_wrap)]
        {
            $ip = $ip.byte_offset($inst.c as i32 as isize);
        }
        if php_runtime::hint::unexpected(due()) {
            return Out {
                ip: $ip,
                at,
                why: WHY_POLL,
            };
        }
        // The trace JIT: a backward jump onto a tape instruction is a loop
        // back edge (a jump of an instruction onto itself included: an
        // empty `for` loop is one fused step-compare-jump instruction),
        // and the hook counts it and may run (or compile and run) the
        // loop as machine code.  It returns the instruction to
        // continue at, which is the target itself when the loop is not
        // hot yet or cannot be compiled.  `$jit` is `run_core`'s const
        // generic: a frame without a live context runs the instantation
        // where the hook is compiled out entirely (its two-instruction
        // test measurably reshapes `run_core`: +114M instructions on
        // `fib`).  `$ctx` is `run_core`'s context parameter: non-null
        // exactly when `$jit` is true.
        if $jit && $ip <= at {
            // SAFETY: guaranteed by `$jit` and the test just made the
            // jump backward. (Reached from `run_core`'s `unsafe` block,
            // hence no `unsafe` here.)  The hook gets the frame, from
            // which it derives the slot bases when it needs them: `st`
            // is never passed by address (that keeps it a memory local
            // and demotes every slot-base access to the stack; measured:
            // +210M instructions on `fib`).
            $ip = jit::back_edge($st.f, &*$ctx, at, $ip);
            // A compiled loop leaves when the safe point comes due inside
            // it (at its head, at a nested loop's back edge, after a row
            // that allocates): it is serviced before the next instruction
            // runs, as the check above does for an interpreted jump, and
            // reported at the row the trace named.
            if php_runtime::hint::unexpected(due()) {
                return Out {
                    ip: $ip,
                    at: (&*$ctx).poll_at(at),
                    why: WHY_POLL,
                };
            }
        }
    }};
}

/// What a family handler that may jump decided. A trace calls such a
/// handler itself and reads the answer as a byte (`jit::Emitter::emit_row`):
/// the values are part of that contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Br {
    /// Done; execution goes on after the ops the instruction covers.
    Fall = 0,
    /// Its operands are not what it handles; nothing changed.
    Decline = 1,
    /// Done; execution goes on at the instruction's jump target.
    Jump = 2,
}

/// The arm of a `family` row in [`run_core`]: `$h` is the handler, `$n`
/// the number of ops the instruction covers, and the first argument how it
/// ends:
///
/// * `plain`: `unsafe fn(St, &Inst) -> bool` (`false`: declined, nothing
///   changed); for handlers that neither release a value nor allocate;
/// * `poll`: the same, followed by a poll for a safe point (anything that
///   may release a value or allocate);
/// * `poll_vm_f`: `poll_f`, but a declined row is run by `run_vm_op`;
/// * `branch`: `unsafe fn(St, &Inst) -> Br`; a taken jump polls, as every
///   jump does;
/// * `branch_poll`: the same, polling on the fall-through path as well;
/// * `switch_f`: `unsafe fn(*mut Frame, &Inst) -> isize`, a jump to the
///   byte offset the handler answers (0: declined).
macro_rules! fam_arm {
    // The thin modes: the handler is called with the frame alone (`st.f`)
    // and reads any slot base from it (`frame_st`). Passed all four bases,
    // the calls raise their weight in the loop's register allocation: three
    // more such arms put the variables' base of every op on the stack.
    (plain_f, $h:expr, $n:literal, $st:ident, $inst:ident, $ip:ident, $ctx:ident) => {{
        if !($h)($st.f, $inst) {
            return declined($ip);
        }
        $ip = $ip.add($n);
    }};
    (poll_f, $h:expr, $n:literal, $st:ident, $inst:ident, $ip:ident, $ctx:ident) => {{
        if !($h)($st.f, $inst) {
            return declined($ip);
        }
        let at = $ip;
        $ip = $ip.add($n);
        if php_runtime::hint::unexpected(due()) {
            return Out {
                ip: $ip,
                at,
                why: WHY_POLL,
            };
        }
    }};
    // A handler that declines goes to the VM (`run_vm_op`), not the
    // generic step: the op has a fast path there that needs it.
    (poll_vm_f, $h:expr, $n:literal, $st:ident, $inst:ident, $ip:ident, $ctx:ident) => {{
        if !($h)($st.f, $inst) {
            return Out {
                ip: $ip,
                at: $ip,
                why: WHY_VM,
            };
        }
        let at = $ip;
        $ip = $ip.add($n);
        if php_runtime::hint::unexpected(due()) {
            return Out {
                ip: $ip,
                at,
                why: WHY_POLL,
            };
        }
    }};
    // As `branch_poll_f`, but a handler that declines goes to the VM
    // (`run_vm_op`), as `poll_vm_f`'s.
    (branch_poll_vm_f, $h:expr, $n:literal, $st:ident, $inst:ident, $ip:ident, $ctx:ident) => {{
        match ($h)($st.f, $inst) {
            Br::Decline => {
                return Out {
                    ip: $ip,
                    at: $ip,
                    why: WHY_VM,
                };
            }
            Br::Fall => {
                let at = $ip;
                $ip = $ip.add($n);
                if php_runtime::hint::unexpected(due()) {
                    return Out {
                        ip: $ip,
                        at,
                        why: WHY_POLL,
                    };
                }
            }
            Br::Jump => take_jump!($ip, $inst, $st, JIT, $ctx),
        }
    }};
    (branch_f, $h:expr, $n:literal, $st:ident, $inst:ident, $ip:ident, $ctx:ident) => {{
        match ($h)($st.f, $inst) {
            Br::Decline => return declined($ip),
            Br::Fall => $ip = $ip.add($n),
            Br::Jump => take_jump!($ip, $inst, $st, JIT, $ctx),
        }
    }};
    (branch_poll_f, $h:expr, $n:literal, $st:ident, $inst:ident, $ip:ident, $ctx:ident) => {{
        match ($h)($st.f, $inst) {
            Br::Decline => return declined($ip),
            Br::Fall => {
                let at = $ip;
                $ip = $ip.add($n);
                if php_runtime::hint::unexpected(due()) {
                    return Out {
                        ip: $ip,
                        at,
                        why: WHY_POLL,
                    };
                }
            }
            Br::Jump => take_jump!($ip, $inst, $st, JIT, $ctx),
        }
    }};
    // A jump to a target the handler picks (`scalar::match_jump`): it
    // answers the target's byte offset from the instruction, or 0 when it
    // declined. The targets are forward (no back edge for the JIT hook),
    // and a taken jump polls, as every jump does.
    (switch_f, $h:expr, $n:literal, $st:ident, $inst:ident, $ip:ident, $ctx:ident) => {{
        let off = ($h)($st.f, $inst);
        if off == 0 {
            return declined($ip);
        }
        let at = $ip;
        $ip = $ip.byte_offset(off);
        if php_runtime::hint::unexpected(due()) {
            return Out {
                ip: $ip,
                at,
                why: WHY_POLL,
            };
        }
    }};
    (plain, $h:expr, $n:literal, $st:ident, $inst:ident, $ip:ident, $ctx:ident) => {{
        if !($h)($st, $inst) {
            return declined($ip);
        }
        $ip = $ip.add($n);
    }};
    (poll, $h:expr, $n:literal, $st:ident, $inst:ident, $ip:ident, $ctx:ident) => {{
        if !($h)($st, $inst) {
            return declined($ip);
        }
        let at = $ip;
        $ip = $ip.add($n);
        if php_runtime::hint::unexpected(due()) {
            return Out {
                ip: $ip,
                at,
                why: WHY_POLL,
            };
        }
    }};
    (branch, $h:expr, $n:literal, $st:ident, $inst:ident, $ip:ident, $ctx:ident) => {{
        match ($h)($st, $inst) {
            Br::Decline => return declined($ip),
            Br::Fall => $ip = $ip.add($n),
            Br::Jump => take_jump!($ip, $inst, $st, JIT, $ctx),
        }
    }};
    (branch_poll, $h:expr, $n:literal, $st:ident, $inst:ident, $ip:ident, $ctx:ident) => {{
        match ($h)($st, $inst) {
            Br::Decline => return declined($ip),
            Br::Fall => {
                let at = $ip;
                $ip = $ip.add($n);
                if php_runtime::hint::unexpected(due()) {
                    return Out {
                        ip: $ip,
                        at,
                        why: WHY_POLL,
                    };
                }
            }
            Br::Jump => take_jump!($ip, $inst, $st, JIT, $ctx),
        }
    }};
}

/// Defines [`TOp`], the opcode lookups [`lower`] uses and [`run_core`] from
/// the tables of specialised instruction families.
macro_rules! tape_ops {
    (
        cmp { $( $cn:ident = ($cka:ident, $ckb:ident, $cm:literal), )* }
        inccmp { $( $in:ident = ($iinc:literal, $ikb:ident, $im:literal), )* }
        arith_tmp { $( $an:ident = ($aop:ident, $aka:ident, $akb:ident), )* }
        arith_cv { $( $vn:ident = ($vop:ident, $vka:ident, $vkb:ident), )* }
        assign_op { $( $on:ident = ($oop:ident, $okb:ident), )* }
        family { $( $fname:ident = ($fh:expr, $fskip:literal, $fmode:ident), )* }
    ) => {
        /// A tape opcode: the operation and the kinds of its operands
        /// (`C` compiled variable, `T` temporary, `I` small integer
        /// literal, `L` other numeric literal).
        #[repr(u16)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[allow(clippy::upper_case_acronyms)]
        pub(crate) enum TOp {
            /// Not a hot op (or the end of the tape): back to `Vm::run`.
            Exit,
            /// A core hot op with no specialised form: [`hot::step`] runs
            /// it.
            Step,
            /// Any other hot op with no specialised form:
            /// [`hot::step_ext`] runs it.
            Ext,
            /// `Op::InitFCall` without a namespace fallback ([`calls`]).
            CallInit,
            /// `Op::Send` of a value ([`calls`]).
            CallSend,
            /// An op that is no call but needs the VM ([`run_vm_op`]).
            VmOp,
            /// `global $name` (`ZEND_BIND_GLOBAL`): the warm bind in the
            /// core loop ([`bind_row`], when `k` is [`BIND_IN_CORE`]: the
            /// continuation's offset in `c`), else run with the VM at hand
            /// as [`TOp::VmOp`] is, but by [`run_tape`]'s VM exit itself
            /// ([`bind_global_row`]): the variable in `a`, the name's
            /// literal in `b`.
            BindGlobalV,
            /// `static $x` (`ZEND_BIND_STATIC`), as [`TOp::BindGlobalV`]
            /// ([`bind_static_row`]): the variable in `a`, the static's
            /// index in `b`, the op after its initialiser in `d`.
            BindStaticV,
            /// `echo` of a variable, a literal or a temporary (`ZEND_ECHO`),
            /// as [`TOp::BindGlobalV`] ([`echo_row`]): the operand's kind in
            /// `k` ([`ECHO_CV`], [`ECHO_LIT`], [`ECHO_TMP`]), its index in
            /// `a`.
            EchoV,
            /// `Op::Jmp`.
            Jmp,
            /// `Op::JmpZ` of a temporary (a bool, int or null on the tape).
            JmpZT,
            /// `Op::JmpNz` of a temporary (as [`TOp::JmpZT`]).
            JmpNzT,
            /// `++$cv` / `$cv++`, result unused.
            IncC,
            /// `--$cv` / `$cv--`, result unused.
            DecC,
            /// `++$cv` into a temporary.
            PreIncT,
            /// `--$cv` into a temporary.
            PreDecT,
            /// `$cv++` into a temporary.
            PostIncT,
            /// `$cv--` into a temporary.
            PostDecT,
            /// `$cv = $cv2`, result unused.
            AssignC,
            /// `$cv = TMP`, result unused.
            AssignT,
            /// `$cv = <small int literal>`, result unused.
            AssignI,
            /// `$cv = <scalar literal>`, result unused.
            AssignL,
            $(
                /// Smart branch (`Op::CmpJmp`).
                $cn,
            )*
            $(
                /// `++`/`--` of a compiled variable fused with the smart
                /// branch on it (`Op::IncDecCvCmpJmp` + `Op::CmpJmp`).
                $in,
            )*
            $(
                /// `Op::Bin` (`+`, `-`, `*`) into a temporary.
                $an,
            )*
            $(
                /// `Op::BinAssignCv` (`$cv = a op b`).
                $vn,
            )*
            $(
                /// `Op::AssignOpCv` (`$cv op= b`), result unused.
                $on,
            )*
            $(
                /// An instruction of a family module (see the `family`
                /// table).
                $fname,
            )*
        }

        impl TOp {
            fn cmp(ka: u8, kb: u8, m: u8) -> Option<TOp> {
                $( if ka == $cka && kb == $ckb && m == $cm { return Some(TOp::$cn); } )*
                None
            }
            fn inccmp(inc: bool, kb: u8, m: u8) -> Option<TOp> {
                $( if inc == $iinc && kb == $ikb && m == $im { return Some(TOp::$in); } )*
                None
            }
            fn arith_tmp(op: BinaryOp, ka: u8, kb: u8) -> Option<TOp> {
                $( if matches!(op, BinaryOp::$aop) && ka == $aka && kb == $akb { return Some(TOp::$an); } )*
                None
            }
            fn arith_cv(op: BinaryOp, ka: u8, kb: u8) -> Option<TOp> {
                $( if matches!(op, BinaryOp::$vop) && ka == $vka && kb == $vkb { return Some(TOp::$vn); } )*
                None
            }
            fn assign_op(op: BinaryOp, kb: u8) -> Option<TOp> {
                $( if matches!(op, BinaryOp::$oop) && kb == $okb { return Some(TOp::$on); } )*
                None
            }

            /// The trace JIT's [`jit::JitMeta`] for a fused row (see
            /// [`jit`]'s whitelist); `None` for every row the JIT does
            /// not compile in this version.
            pub(crate) fn jit_meta(self) -> Option<jit::JitMeta> {
                match self {
                    $(
                        TOp::$cn => Some(jit::JitMeta {
                            class: jit::J_CMP,
                            ka: $cka,
                            kb: $ckb,
                            mask: $cm,
                            ..jit::JitMeta::default()
                        }),
                    )*
                    $(
                        TOp::$in => Some(jit::JitMeta {
                            class: jit::J_INCCMP,
                            kb: $ikb,
                            mask: $im,
                            inc: $iinc,
                            ..jit::JitMeta::default()
                        }),
                    )*
                    $(
                        TOp::$vn => Some(jit::JitMeta {
                            class: jit::J_ARITH_CV,
                            ka: $vka,
                            kb: $vkb,
                            arith: jit::jit_arith_id!($vop),
                            ..jit::JitMeta::default()
                        }),
                    )*
                    $(
                        TOp::$an => Some(jit::JitMeta {
                            class: jit::J_ARITH_TMP,
                            ka: $aka,
                            kb: $akb,
                            arith: jit::jit_arith_id!($aop),
                            ..jit::JitMeta::default()
                        }),
                    )*
                    $(
                        TOp::$on => Some(jit::JitMeta {
                            class: jit::J_ASSIGN_OP,
                            ka: KC,
                            kb: $okb,
                            arith: jit::jit_arith_id!($oop),
                            ..jit::JitMeta::default()
                        }),
                    )*
                    _ => None,
                }
            }
        }

        /// Runs specialised instructions from `ip` until one stops it
        /// ([`Out`]): the loop of the tape. Inlined into [`run_tape`].
        ///
        /// # Safety
        /// `ip` points into a tape [`lower`] built for the op array the
        /// frame of `st` runs, and that frame is [`usable`].
        #[cfg_attr(not(debug_assertions), inline(always))]
        #[cfg_attr(debug_assertions, inline)]
        #[allow(
            clippy::inline_always,
            clippy::too_many_lines,
            clippy::float_arithmetic,
            // `x = x op y` comes out of `float_arith!` for every operator.
            clippy::assign_op_pattern,
            // Slot offsets are multiples of the 16-byte slot size from the
            // bases of `Vec<Value>` and `Vec<CvSlot>` buffers.
            clippy::cast_ptr_alignment
        )]
        unsafe fn run_core<const JIT: bool>(
            mut st: St,
            ctx: *const jit::JitCtx,
            mut ip: *const Inst,
        ) -> Out {
            // SAFETY: (the whole loop) `ip` stays inside the tape (every
            // instruction advances it by what `lower` validated: the next
            // op, the ops a fused instruction covers, or a jump target, and
            // the sentinel stops a run past the last op), and every slot
            // offset an instruction carries was validated by `lower` for
            // the slot vectors `st` points to.
            unsafe { loop {
                let inst = &*ip;
                match inst.op {
                    // `unset($cv)` ([`PL_UNSET_CV`]: [`place_row`]); a
                    // decline leaves for `Vm::run`, as a row without a
                    // kind. (The sentinel has none.)
                    TOp::Exit if inst.k != PL_NONE => {
                        if !place_row(inst) {
                            return Out { ip, at: ip, why: WHY_EXIT };
                        }
                        let at = ip;
                        ip = ip.add(1);
                        if php_runtime::hint::unexpected(due()) {
                            return Out { ip, at, why: WHY_POLL };
                        }
                    }
                    TOp::Exit => {
                        // The return of a callee entered here
                        // (`zend_leave_helper`): back to the caller.
                        if !JIT && inst.e != RET_NONE {
                            if let Some((nst, next)) = light_leave(st, ip) {
                                st = nst;
                                ip = next;
                                continue;
                            }
                        }
                        return Out { ip, at: ip, why: WHY_EXIT };
                    }
                    TOp::Step => return step_out(ip),
                    // `isset`/`empty` of an element of a temporary or of
                    // `$cv[...]` ([`isset_place_row`]); a decline is
                    // `hot::step_ext`'s, as for a row without a kind.
                    TOp::Ext if inst.k != PL_NONE => {
                        if !isset_place_row(st.f, inst) {
                            return Out { ip, at: ip, why: WHY_EXT };
                        }
                        let at = ip;
                        ip = ip.add(1);
                        if php_runtime::hint::unexpected(due()) {
                            return Out { ip, at, why: WHY_POLL };
                        }
                    }
                    TOp::Ext => {
                        return Out { ip, at: ip, why: WHY_EXT };
                    }
                    // A planned call of a leaf function: entered here, as
                    // `ZEND_INIT_FCALL` .. `ZEND_DO_UCALL` enter it in
                    // `execute_ex` ([`light_enter`]).
                    TOp::CallInit if !JIT && inst.k == calls::CALL_PLAN => {
                        if let Some((nst, next)) = light_enter(st, ip, inst) {
                            st = nst;
                            ip = next;
                            continue;
                        }
                        return Out { ip, at: ip, why: WHY_CALL };
                    }
                    TOp::CallInit | TOp::CallSend => {
                        // The start or an argument of a call the tape does
                        // not prepare: `ZEND_INIT_FCALL` / `ZEND_SEND_VAR`
                        // into the frame's pending call, here; a declined
                        // fast path goes to the generic op.
                        if inst.k == calls::CALL_GENERIC {
                            if php_runtime::hint::expected(calls::generic_row(st.f, inst)) {
                                ip = ip.add(1);
                                continue;
                            }
                            return Out { ip, at: ip, why: WHY_CALL };
                        }
                        // `new C` of a class without a constructor is no
                        // call: the object, then the jump over the
                        // constructor call's ops (with the jump's poll).
                        if inst.k != calls::CALL_NEW {
                            return Out { ip, at: ip, why: WHY_CALL };
                        }
                        match calls::new_plain(st.f, inst) {
                            calls::NEW_MADE => take_jump!(ip, inst, st, JIT, ctx),
                            // Made in the block of the object the assigned
                            // variable held: the assignment the jump goes
                            // to is done as well, so on past it, with the
                            // jump's poll.
                            calls::NEW_OVER => {
                                let at = ip;
                                #[allow(clippy::cast_possible_wrap)]
                                {
                                    ip = ip.byte_offset(inst.c as i32 as isize).add(1);
                                }
                                if php_runtime::hint::unexpected(due()) {
                                    return Out { ip, at, why: WHY_POLL };
                                }
                            }
                            _ => return Out { ip, at: ip, why: WHY_CALL },
                        }
                    }
                    // A nested place op with its one fast path named
                    // ([`place_row`]), run here as php-src runs its
                    // specialised handler; a decline is `run_vm_op`'s, as
                    // for a row without a kind. A value released by the
                    // op may have queued a destructor: the safe point
                    // after it, as after `run_vm_op`.
                    TOp::VmOp if inst.k != PL_NONE => {
                        if !place_row(inst) {
                            return Out { ip, at: ip, why: WHY_VM };
                        }
                        let at = ip;
                        ip = ip.add(1);
                        if php_runtime::hint::unexpected(due()) {
                            return Out { ip, at, why: WHY_POLL };
                        }
                    }
                    // `global $x` / `static $x` on the warm path
                    // ([`bind_row`]), here, as php-src's
                    // `ZEND_BIND_GLOBAL` / `ZEND_BIND_STATIC` handlers run
                    // in `execute_ex`: on to the row's continuation (`c`:
                    // the next op, or past the static's initialiser), with
                    // the safe point the VM exit had after it. A miss
                    // leaves for the VM exit's slow bind, as before.
                    TOp::BindGlobalV | TOp::BindStaticV if inst.k == BIND_IN_CORE => {
                        if !bind_row(inst) {
                            return Out { ip, at: ip, why: WHY_VM };
                        }
                        let at = ip;
                        #[allow(clippy::cast_possible_wrap)]
                        {
                            ip = ip.byte_offset(inst.c as i32 as isize);
                        }
                        if php_runtime::hint::unexpected(due()) {
                            return Out { ip, at, why: WHY_POLL };
                        }
                    }
                    TOp::VmOp | TOp::BindGlobalV | TOp::BindStaticV | TOp::EchoV => {
                        return Out { ip, at: ip, why: WHY_VM };
                    }
                    TOp::Jmp => take_jump!(ip, inst, st, JIT, ctx),
                    TOp::JmpZT => {
                        // The temporary is consumed ([`tmp_truth`]).
                        let Some(b) = tmp_truth(tmp_slot(st, inst.a)) else {
                            return step_out(ip);
                        };
                        if b {
                            ip = ip.add(1);
                        } else {
                            take_jump!(ip, inst, st, JIT, ctx);
                        }
                    }
                    TOp::JmpNzT => {
                        let Some(b) = tmp_truth(tmp_slot(st, inst.a)) else {
                            return step_out(ip);
                        };
                        if b {
                            take_jump!(ip, inst, st, JIT, ctx);
                        } else {
                            ip = ip.add(1);
                        }
                    }
                    TOp::IncC => {
                        let slot = cv_slot(st, inst.a);
                        if let Some(i) = slot.as_int_mut() {
                            let Some(n) = i.checked_add(1) else {
                                return declined(ip);
                            };
                            *i = n;
                        } else if let Some(x) = slot.as_float_mut() {
                            *x += 1.0;
                        } else {
                            // A `static` or `global` variable's reference.
                            let s = st.cvs.add(inst.a as usize).cast::<Value>();
                            if !super::spec::incdec_through(s, true, false, std::ptr::null_mut()) {
                                return step_out(ip);
                            }
                        }
                        ip = ip.add(1);
                    }
                    TOp::DecC => {
                        let slot = cv_slot(st, inst.a);
                        if let Some(i) = slot.as_int_mut() {
                            let Some(n) = i.checked_sub(1) else {
                                return declined(ip);
                            };
                            *i = n;
                        } else if let Some(x) = slot.as_float_mut() {
                            *x -= 1.0;
                        } else {
                            // A `static` or `global` variable's reference.
                            let s = st.cvs.add(inst.a as usize).cast::<Value>();
                            if !super::spec::incdec_through(s, false, false, std::ptr::null_mut()) {
                                return step_out(ip);
                            }
                        }
                        ip = ip.add(1);
                    }
                    TOp::PreIncT | TOp::PostIncT | TOp::PreDecT | TOp::PostDecT => {
                        let inc = matches!(inst.op, TOp::PreIncT | TOp::PostIncT);
                        let post = matches!(inst.op, TOp::PostIncT | TOp::PostDecT);
                        let d = tmp_slot(st, inst.c);
                        // An old value to release is the slow path's (it
                        // may queue a destructor, which wants its poll).
                        if !is_scalar(d) {
                            return step_out(ip);
                        }
                        let slot = cv_slot(st, inst.a);
                        if let Some(i) = slot.as_int_mut() {
                            let old = *i;
                            let n = if inc { old.checked_add(1) } else { old.checked_sub(1) };
                            let Some(n) = n else {
                                return declined(ip);
                            };
                            *i = n;
                            std::ptr::write(d, Value::Int(if post { old } else { n }));
                        } else if let Some(x) = slot.as_float_mut() {
                            let old = *x;
                            let n = if inc { old + 1.0 } else { old - 1.0 };
                            *x = n;
                            std::ptr::write(d, Value::Float(if post { old } else { n }));
                        } else {
                            // A `static` or `global` variable's reference
                            // (`d` holds a scalar: overwritten as it is).
                            let s = st.cvs.add(inst.a as usize).cast::<Value>();
                            if !super::spec::incdec_through(s, inc, post, d) {
                                return step_out(ip);
                            }
                        }
                        ip = ip.add(1);
                    }
                    // The scalar assignments copy the 16 bytes of the value
                    // (a scalar owns nothing, so its bits are its copy);
                    // rebuilding it variant by variant made the compiler
                    // shuffle it through the stack in pieces.
                    TOp::AssignC => {
                        let s = st.cvs.add(inst.b as usize).cast::<Value>();
                        let d = st.cvs.add(inst.a as usize).cast::<Value>();
                        if (*s).is_refcounted() || (*s).is_undef() || (*d).is_refcounted() {
                            // A string, an array or an object on either
                            // side: copied and released out of line, then
                            // the poll every releasing op ends with.
                            if !scalar::assign_cv_any(st.f, inst, false) {
                                return step_out(ip);
                            }
                            let at = ip;
                            ip = ip.add(1);
                            if php_runtime::hint::unexpected(due()) {
                                return Out { ip, at, why: WHY_POLL };
                            }
                            continue;
                        }
                        // The destination is undefined or a scalar: nothing
                        // to release. `copy`, not `copy_nonoverlapping`:
                        // `$x = $x` names one slot.
                        std::ptr::copy(s, d, 1);
                        ip = ip.add(1);
                    }
                    TOp::AssignT => {
                        let s = st.tmps.add(inst.b as usize).cast::<Value>();
                        let d = st.cvs.add(inst.a as usize).cast::<Value>();
                        // Any value but a reference moves out of the
                        // temporary (a string, an array or an object as
                        // well: `hot::assign_cv_in` moves them); the
                        // variable's old value must own nothing.
                        if (*s).is_reference() || (*d).is_refcounted() {
                            // As in `AssignC`.
                            if !scalar::assign_cv_any(st.f, inst, true) {
                                return step_out(ip);
                            }
                            let at = ip;
                            ip = ip.add(1);
                            if php_runtime::hint::unexpected(due()) {
                                return Out { ip, at, why: WHY_POLL };
                            }
                            continue;
                        }
                        std::ptr::write(d, std::ptr::read(s));
                        // The temporary is consumed (`std::mem::take` in
                        // `hot::assign_cv_in`).
                        std::ptr::write(s, Value::UNDEF);
                        ip = ip.add(1);
                    }
                    TOp::AssignI => {
                        let d = cv_slot(st, inst.a);
                        if d.is_refcounted() {
                            return step_out(ip);
                        }
                        #[allow(clippy::cast_possible_wrap)]
                        std::ptr::write(d, Value::Int(i64::from(inst.b as i32)));
                        ip = ip.add(1);
                    }
                    TOp::AssignL => {
                        // A scalar literal (`lower` emits this for nothing
                        // else).
                        let s = st.lits.add(inst.b as usize).cast::<Value>();
                        debug_assert!(is_scalar(&*s));
                        let d = cv_slot(st, inst.a);
                        if d.is_refcounted() {
                            return step_out(ip);
                        }
                        std::ptr::write(d, std::ptr::read(s));
                        ip = ip.add(1);
                    }
                    $(
                        TOp::$cn => {
                            let jump = match num::<{ $cka }>(st, inst.a) {
                                Some(Num::Int(x)) => match num::<{ $ckb }>(st, inst.b) {
                                    Some(Num::Int(y)) => int_test::<$cm>(x, y),
                                    Some(y) => hot::jump_of(Num::Int(x), y, inst.k),
                                    None => return step_out(ip),
                                },
                                Some(x) => match num::<{ $ckb }>(st, inst.b) {
                                    Some(y) => hot::jump_of(x, y, inst.k),
                                    None => return step_out(ip),
                                },
                                None => return step_out(ip),
                            };
                            if jump {
                                take_jump!(ip, inst, st, JIT, ctx);
                            } else {
                                // Past the jump op the comparison decided.
                                ip = ip.add(2);
                            }
                        }
                    )*
                    $(
                        TOp::$in => {
                            // Every test before the store: a declined
                            // instruction has changed nothing.
                            let Some(Num::Int(y)) = num::<{ $ikb }>(st, inst.b) else {
                                return step_out(ip);
                            };
                            let Some(i) = cv_slot(st, inst.a).as_int_mut() else {
                                return step_out(ip);
                            };
                            let n = if $iinc { i.checked_add(1) } else { i.checked_sub(1) };
                            let Some(n) = n else {
                                return declined(ip);
                            };
                            *i = n;
                            if int_test::<$im>(n, y) {
                                take_jump!(ip, inst, st, JIT, ctx);
                            } else {
                                // Past the smart branch and its jump op: the
                                // loop's exit, once per loop (the jump back
                                // is the common way; see `loop_exit`).
                                ip = loop_exit(ip);
                            }
                        }
                    )*
                    $(
                        TOp::$an => {
                            // The result is stored where it is computed
                            // (a tag and a payload store): merged into one
                            // `Value` first, it travelled in pieces. The
                            // destination is tested up front for that; it
                            // is addressed by raw pointer because it may be
                            // one of the operands.
                            let d = st.tmps.add(inst.c as usize).cast::<Value>();
                            if !is_scalar(&*d) {
                                return step_out(ip);
                            }
                            // Two ints and two floats each on a path of
                            // their own; an int with a float is widened
                            // (php-src's `(double)`). An int overflow is
                            // `num_bin`'s (a float).
                            #[allow(clippy::cast_precision_loss)]
                            match num::<{ $aka }>(st, inst.a) {
                                Some(Num::Int(x)) => match num::<{ $akb }>(st, inst.b) {
                                    Some(Num::Int(y)) => {
                                        let Some(r) = int_arith!($aop, x, y) else {
                                            return declined(ip);
                                        };
                                        std::ptr::write(d, Value::Int(r));
                                    }
                                    Some(Num::Float(y)) => {
                                        std::ptr::write(d, Value::Float(float_arith!($aop, x as f64, y)));
                                    }
                                    None => return step_out(ip),
                                },
                                Some(Num::Float(x)) => match num::<{ $akb }>(st, inst.b) {
                                    Some(Num::Float(y)) => {
                                        std::ptr::write(d, Value::Float(float_arith!($aop, x, y)));
                                    }
                                    Some(Num::Int(y)) => {
                                        std::ptr::write(d, Value::Float(float_arith!($aop, x, y as f64)));
                                    }
                                    None => return step_out(ip),
                                },
                                None => return step_out(ip),
                            }
                            ip = ip.add(1);
                        }
                    )*
                    $(
                        TOp::$vn => {
                            // As for the temporary result above.
                            #[allow(clippy::cast_precision_loss)]
                            let n = match num::<{ $vka }>(st, inst.a) {
                                Some(Num::Int(x)) => match num::<{ $vkb }>(st, inst.b) {
                                    Some(Num::Int(y)) => {
                                        let Some(r) = int_arith!($vop, x, y) else {
                                            return declined(ip);
                                        };
                                        Num::Int(r)
                                    }
                                    Some(Num::Float(y)) => Num::Float(float_arith!($vop, x as f64, y)),
                                    None => return step_out(ip),
                                },
                                Some(Num::Float(x)) => match num::<{ $vkb }>(st, inst.b) {
                                    Some(Num::Float(y)) => Num::Float(float_arith!($vop, x, y)),
                                    Some(Num::Int(y)) => Num::Float(float_arith!($vop, x, y as f64)),
                                    None => return step_out(ip),
                                },
                                None => return step_out(ip),
                            };
                            // Into the variable when it holds no array,
                            // object or reference (the `AssignCv` after the
                            // op is then done); else into the temporary,
                            // for that `AssignCv`.
                            let d = cv_slot(st, inst.c);
                            if d.is_refcounted() {
                                return step_out(ip);
                            }
                            std::ptr::write(d, match n {
                                Num::Int(i) => Value::Int(i),
                                Num::Float(x) => Value::Float(x),
                            });
                            ip = ip.add(2);
                        }
                    )*
                    $(
                        TOp::$on => {
                            let Some(y) = num::<{ $okb }>(st, inst.b) else {
                                return step_out(ip);
                            };
                            let slot = cv_slot(st, inst.a);
                            if let Some(i) = slot.as_int_mut() {
                                match y {
                                    Num::Int(y) => {
                                        // An overflow is `num_bin`'s (a float).
                                        let Some(r) = int_arith!($oop, *i, y) else {
                                            return declined(ip);
                                        };
                                        *i = r;
                                    }
                                    // An int variable and a float: the
                                    // variable becomes a float (an int:
                                    // nothing to release).
                                    Num::Float(y) => {
                                        #[allow(clippy::cast_precision_loss)] // php-src's (double) widening
                                        let r = float_arith!($oop, *i as f64, y);
                                        std::ptr::write(slot, Value::Float(r));
                                    }
                                }
                            } else if let Some(x) = slot.as_float_mut() {
                                #[allow(clippy::cast_precision_loss)] // php-src's (double) widening
                                let y = match y {
                                    Num::Float(y) => y,
                                    Num::Int(y) => y as f64,
                                };
                                *x = float_arith!($oop, *x, y);
                            } else {
                                return step_out(ip);
                            }
                            ip = ip.add(1);
                        }
                    )*
                    $(
                        TOp::$fname => fam_arm!($fmode, $fh, $fskip, st, inst, ip, ctx),
                    )*
                }
            } }
        }
    };
}

tape_ops! {
    cmp {
        CmpLtCC = (KC, KC, 1), CmpLeCC = (KC, KC, 3), CmpGtCC = (KC, KC, 4), CmpGeCC = (KC, KC, 6), CmpEqCC = (KC, KC, 2), CmpNeCC = (KC, KC, 5),
        CmpLtCT = (KC, KT, 1), CmpLeCT = (KC, KT, 3), CmpGtCT = (KC, KT, 4), CmpGeCT = (KC, KT, 6), CmpEqCT = (KC, KT, 2), CmpNeCT = (KC, KT, 5),
        CmpLtCI = (KC, KI, 1), CmpLeCI = (KC, KI, 3), CmpGtCI = (KC, KI, 4), CmpGeCI = (KC, KI, 6), CmpEqCI = (KC, KI, 2), CmpNeCI = (KC, KI, 5),
        CmpLtCL = (KC, KL, 1), CmpLeCL = (KC, KL, 3), CmpGtCL = (KC, KL, 4), CmpGeCL = (KC, KL, 6), CmpEqCL = (KC, KL, 2), CmpNeCL = (KC, KL, 5),
        CmpLtTC = (KT, KC, 1), CmpLeTC = (KT, KC, 3), CmpGtTC = (KT, KC, 4), CmpGeTC = (KT, KC, 6), CmpEqTC = (KT, KC, 2), CmpNeTC = (KT, KC, 5),
        CmpLtTT = (KT, KT, 1), CmpLeTT = (KT, KT, 3), CmpGtTT = (KT, KT, 4), CmpGeTT = (KT, KT, 6), CmpEqTT = (KT, KT, 2), CmpNeTT = (KT, KT, 5),
        CmpLtTI = (KT, KI, 1), CmpLeTI = (KT, KI, 3), CmpGtTI = (KT, KI, 4), CmpGeTI = (KT, KI, 6), CmpEqTI = (KT, KI, 2), CmpNeTI = (KT, KI, 5),
        CmpLtTL = (KT, KL, 1), CmpLeTL = (KT, KL, 3), CmpGtTL = (KT, KL, 4), CmpGeTL = (KT, KL, 6), CmpEqTL = (KT, KL, 2), CmpNeTL = (KT, KL, 5),
    }
    inccmp {
        IncLtC = (true, KC, 1), IncLeC = (true, KC, 3), IncGtC = (true, KC, 4), IncGeC = (true, KC, 6), IncEqC = (true, KC, 2), IncNeC = (true, KC, 5),
        IncLtI = (true, KI, 1), IncLeI = (true, KI, 3), IncGtI = (true, KI, 4), IncGeI = (true, KI, 6), IncEqI = (true, KI, 2), IncNeI = (true, KI, 5),
        DecLtC = (false, KC, 1), DecLeC = (false, KC, 3), DecGtC = (false, KC, 4), DecGeC = (false, KC, 6), DecEqC = (false, KC, 2), DecNeC = (false, KC, 5),
        DecLtI = (false, KI, 1), DecLeI = (false, KI, 3), DecGtI = (false, KI, 4), DecGeI = (false, KI, 6), DecEqI = (false, KI, 2), DecNeI = (false, KI, 5),
    }
    arith_tmp {
        AddCC = (Add, KC, KC), AddCT = (Add, KC, KT), AddCI = (Add, KC, KI), AddCL = (Add, KC, KL), AddTC = (Add, KT, KC), AddTT = (Add, KT, KT), AddTI = (Add, KT, KI), AddTL = (Add, KT, KL), AddIC = (Add, KI, KC), AddIT = (Add, KI, KT), AddLC = (Add, KL, KC), AddLT = (Add, KL, KT),
        SubCC = (Sub, KC, KC), SubCT = (Sub, KC, KT), SubCI = (Sub, KC, KI), SubCL = (Sub, KC, KL), SubTC = (Sub, KT, KC), SubTT = (Sub, KT, KT), SubTI = (Sub, KT, KI), SubTL = (Sub, KT, KL), SubIC = (Sub, KI, KC), SubIT = (Sub, KI, KT), SubLC = (Sub, KL, KC), SubLT = (Sub, KL, KT),
        MulCC = (Mul, KC, KC), MulCT = (Mul, KC, KT), MulCI = (Mul, KC, KI), MulCL = (Mul, KC, KL), MulTC = (Mul, KT, KC), MulTT = (Mul, KT, KT), MulTI = (Mul, KT, KI), MulTL = (Mul, KT, KL), MulIC = (Mul, KI, KC), MulIT = (Mul, KI, KT), MulLC = (Mul, KL, KC), MulLT = (Mul, KL, KT),
    }
    arith_cv {
        AddCCV = (Add, KC, KC), AddCTV = (Add, KC, KT), AddCIV = (Add, KC, KI), AddCLV = (Add, KC, KL), AddTCV = (Add, KT, KC), AddTTV = (Add, KT, KT), AddTIV = (Add, KT, KI), AddTLV = (Add, KT, KL), AddICV = (Add, KI, KC), AddITV = (Add, KI, KT), AddLCV = (Add, KL, KC), AddLTV = (Add, KL, KT),
        SubCCV = (Sub, KC, KC), SubCTV = (Sub, KC, KT), SubCIV = (Sub, KC, KI), SubCLV = (Sub, KC, KL), SubTCV = (Sub, KT, KC), SubTTV = (Sub, KT, KT), SubTIV = (Sub, KT, KI), SubTLV = (Sub, KT, KL), SubICV = (Sub, KI, KC), SubITV = (Sub, KI, KT), SubLCV = (Sub, KL, KC), SubLTV = (Sub, KL, KT),
        MulCCV = (Mul, KC, KC), MulCTV = (Mul, KC, KT), MulCIV = (Mul, KC, KI), MulCLV = (Mul, KC, KL), MulTCV = (Mul, KT, KC), MulTTV = (Mul, KT, KT), MulTIV = (Mul, KT, KI), MulTLV = (Mul, KT, KL), MulICV = (Mul, KI, KC), MulITV = (Mul, KI, KT), MulLCV = (Mul, KL, KC), MulLTV = (Mul, KL, KT),
    }
    assign_op {
        AddEqC = (Add, KC), AddEqT = (Add, KT), AddEqI = (Add, KI), AddEqL = (Add, KL),
        SubEqC = (Sub, KC), SubEqT = (Sub, KT), SubEqI = (Sub, KI), SubEqL = (Sub, KL),
        MulEqC = (Mul, KC), MulEqT = (Mul, KT), MulEqI = (Mul, KI), MulEqL = (Mul, KL),
    }
    // One row per instruction: `Opcode = (handler, ops covered, ending),`
    // where the ending is `plain`, `poll`, `branch` or `branch_poll`
    // (see `fam_arm!`). Each family adds its rows under its own heading.
    family {
        // ---- scalar (exec/tape/scalar.rs) ----
        Nop = (scalar::nop, 1, plain),
        JmpZC = (scalar::jmpz_cv, 1, branch),
        JmpNzC = (scalar::jmpnz_cv, 1, branch),
        NotJmpZC = (scalar::not_jmpz_cv, 2, branch),
        NotJmpNzC = (scalar::not_jmpnz_cv, 2, branch),
        UnaryT = (scalar::unary_bool_tmp, 1, plain),
        UnaryC = (scalar::unary_bool_cv, 1, plain),
        JmpZExC = (scalar::jmpz_ex_cv, 1, branch),
        JmpNzExC = (scalar::jmpnz_ex_cv, 1, branch),
        JmpZExT = (scalar::jmpz_ex_tmp, 1, branch),
        JmpNzExT = (scalar::jmpnz_ex_tmp, 1, branch),
        NumBinT = (scalar::num_bin_tmp, 1, plain_f),
        NumBinC = (scalar::num_bin_cv, 2, plain_f),
        NumAssignOpC = (scalar::num_assign_op_cv, 1, plain_f),
        AbsN = (scalar::abs_num, 2, plain_f),
        MoveT = (scalar::move_tmp, 1, plain_f),
        AssignR = (scalar::assign_res, 1, plain_f),
        JmpSetC = (scalar::jmp_set_cv, 1, branch_f),
        CoalesceC = (scalar::coalesce_cv, 1, branch_f),
        CoalesceT = (scalar::coalesce_tmp, 1, branch_f),
        TypeCheckX = (scalar::type_check, 1, poll_f),
        CountX = (scalar::count, 1, poll_f),
        InstanceOfX = (scalar::instance_of, 1, poll_f),
        FeResetA = (scalar::fe_reset, 1, branch_poll_f),
        FeFreeA = (scalar::fe_free, 1, poll_f),
        CastX = (scalar::cast, 1, poll_f),
        AssignLitC = (scalar::assign_lit_cv, 1, poll_f),
        EqLitJmpC = (scalar::eq_lit_jmp::<0>, 2, branch_f),
        EqLitJmpT = (scalar::eq_lit_jmp::<1>, 2, branch_f),
        EqLitJmpK = (scalar::eq_lit_jmp::<2>, 2, branch_f),
        EqLitTmpC = (scalar::eq_lit_tmp::<0>, 1, plain_f),
        EqLitTmpT = (scalar::eq_lit_tmp::<1>, 1, plain_f),
        EqLitTmpK = (scalar::eq_lit_tmp::<2>, 1, plain_f),
        EqLitCvC = (scalar::eq_lit_cv::<0>, 2, plain_f),
        EqLitCvT = (scalar::eq_lit_cv::<1>, 2, plain_f),
        EqLitCvK = (scalar::eq_lit_cv::<2>, 2, plain_f),
        JmpSetT = (scalar::jmp_set_tmp, 1, branch_poll_f),
        FreeT = (scalar::free_tmp, 1, poll_f),
        CloneC = (scalar::clone_cv, 1, poll_vm_f),
        MatchJ = (scalar::match_jump, 1, switch_f),
        FeFreeRetA = (scalar::fe_free_on_return, 1, poll_f),
        ConstT = (scalar::fetch_const, 1, poll_f),
        ConstTo = (scalar::fetch_const_to, 1, branch_poll_f),
        FuncNumArgsT = (scalar::func_num_args, 1, poll_f),

        // ---- end of scalar ----
        //
        //
        //
        // ---- dims (exec/tape/dims.rs) ----
        FetchDimC = (dims::fetch_dim_key, 1, branch_poll_f),
        FetchDimIC = (dims::fetch_dim_int, 1, branch_poll_f),
        FetchDimIT = (dims::fetch_dim_tmp, 1, branch_poll_f),
        FetchDimSC = (dims::fetch_dim_str, 1, branch_poll_f),
        FetchDimsC = (dims::fetch_dims, 1, branch_poll_f),
        IssetDimC = (dims::isset_dim, 1, poll_f),
        IssetDimL = (dims::isset_dim_lean, 1, poll_f),
        IssetDimsC = (dims::isset_dims, 1, poll_f),
        KeyExistsC = (dims::key_exists, 1, poll_f),
        AssignDimC = (dims::assign_dim_key, 1, poll_f),
        AssignDimIC = (dims::assign_dim_int, 1, poll_f),
        AssignDimsC = (dims::assign_dims, 1, poll_f),
        AssignOpDimC = (dims::assign_op_dim, 1, poll_f),
        AssignOpDimsC = (dims::assign_op_dims, 1, poll_f),
        IncDecDimC = (dims::incdec_dim, 1, poll_f),
        ConcatCv = (dims::concat_cv, 1, poll_f),
        ConcatT = (dims::concat_tmp, 1, poll_f),
        RopeT = (dims::rope_tmp, 1, poll_f),
        CastStrT = (dims::cast_str_tmp, 1, poll_f),
        InitArrayT = (dims::init_array, 1, poll_f),
        ArrayAddT = (dims::array_add, 1, poll_f),
        FeFetchA = (dims::fe_fetch, 1, branch_poll_f),
        FeFetchV = (dims::fe_fetch_v, 2, branch_poll_f),
        FeFetchKV = (dims::fe_fetch_kv, 3, branch_poll_f),
        InArrayX = (dims::in_array, 1, poll_f),

        // ---- end of dims ----
        //
        //
        //
        // ---- props (exec/tape/props.rs) ----
        FetchObjProp = (props::fetch_prop, 1, poll_f),
        FetchObjPropTo = (props::fetch_prop_to, 1, branch_poll_f),
        // A miss (another class at the site, an unfilled entry) goes to
        // `run_vm_op`, whose fast path refills the property cache; the
        // old fast path `hot::step_ext` has none for these ops (it
        // declined to `Vm::run`, which did the same).
        FetchObjPropDim = (props::fetch_prop_dim, 1, branch_poll_vm_f),
        AssignObjPropDim = (props::assign_prop_dim, 1, poll_vm_f),
        IssetObjPropDim = (props::isset_prop_dim, 1, poll_vm_f),
        AssignObjProp = (props::prop_in, 1, poll_f),
        AssignOpObjProp = (props::prop_in, 1, poll_f),
        IncDecObjProp = (props::prop_in, 1, poll_f),
        IssetObjProp = (props::prop_in, 1, poll_f),
        IncDecStatic = (props::incdec_static, 1, poll_f),
        ThisConst = (props::this_const, 2, poll_f),
        ThisConstTo = (props::this_const_to, 2, branch_poll_f),
        FetchThisT = (props::fetch_this, 1, poll_f),
        ConcatObjProp = (props::concat_prop, 1, poll_f),

        // ---- end of props ----
        //
        //
        //
        // ---- statics (this file: `lower_statics`) ----
        ClassConst = (statics_class_const, 1, poll_f),
        ClassConstTo = (statics_class_const_to, 1, branch_poll_f),
        StaticProp = (statics_static_prop, 1, poll_f),
        StaticPropTo = (statics_static_prop_to, 1, branch_poll_f),

        // ---- end of statics ----
        //
        //
        //
        // ---- strs (exec/tape/strs.rs) ----
        StrlenC = (strs::strlen_cv, 1, plain_f),
        CountC = (strs::count_cv, 1, plain_f),
        TypeCheckC = (strs::type_check_cv, 1, plain_f),
        TypeCheckJmpC = (strs::type_check_jmp_cv, 2, branch_f),
        IssetC = (strs::isset_cv, 1, plain_f),
        IssetJmpC = (strs::isset_jmp_cv, 2, branch_f),
        FramelessQ = (strs::frameless_quick, 1, branch_poll_f),

        // ---- end of strs ----
        //
        //
        //
        // ---- calls (exec/tape/calls.rs) ----


        // ---- end of calls ----
    }
}

/// [`hot::step`] out of line: the core loop must not carry its code. An
/// op its lean path declined because a variable holds a reference goes on
/// to [`super::spec::step_ref`] before the generic loop.
#[inline(never)]
fn step_slow(f: &mut Frame, ops: &[Op], lits: &[Value], at: usize) -> usize {
    // `$obj[$k] = $v` of an object: no step writes it (the `ArrayAccess`
    // write is `declined_vm_step`'s, which the caller tries next).
    if let Some(&Op::AssignDimCv { cv, .. }) = ops.get(at) {
        if matches!(
            f.slots
                .cvs()
                .get(cv as usize)
                .and_then(crate::vm::CvSlot::get)
                .map(Value::kind),
            Some(Kind::Object(_))
        ) {
            std::hint::cold_path();
            return DECLINED;
        }
    }
    // `(string) $obj`: no step converts an object (`declined_vm_step`'s).
    if let Some(&Op::Cast {
        kind: crate::opcode::CastKind::String,
        a,
        ..
    }) = ops.get(at)
    {
        let obj = match a {
            Operand::Cv(cv) => f
                .slots
                .cvs()
                .get(cv as usize)
                .and_then(crate::vm::CvSlot::get),
            Operand::Tmp(t) => f.slots.tmps().get(t as usize),
            _ => None,
        };
        if matches!(obj.map(Value::kind), Some(Kind::Object(_))) {
            std::hint::cold_path();
            return DECLINED;
        }
    }
    let next = hot::step(f, ops, lits, at);
    if next != DECLINED {
        return next;
    }
    super::spec::step_ref(f, ops, lits, at)
}

/// The kind and operand field of a numeric operand; `None` when it has no
/// specialised form (not a number literal, or out of range).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn src(code: &OpArray, o: Operand) -> Option<(u8, u32)> {
    match o {
        Operand::Cv(i) => Some((KC, cv_off(code, i)?)),
        Operand::Tmp(t) | Operand::TmpKeep(t) => Some((KT, tmp_off(code, t)?)),
        Operand::Lit(l) => match code.literals.get(l as usize)?.kind() {
            Kind::Int(v) => match i32::try_from(*v) {
                Ok(small) => Some((KI, small as u32)),
                Err(_) => Some((KL, lit_off(l)?)),
            },
            Kind::Float(_) => Some((KL, lit_off(l)?)),
            _ => None,
        },
        Operand::Unused => None,
    }
}

/// The byte offset of a compiled variable; `None` when out of range.
fn cv_off(code: &OpArray, cv: u32) -> Option<u32> {
    ((cv as usize) < code.cv_names.len() && cv < SLOT_LIMIT).then_some(cv << SLOT_SHIFT)
}

/// The byte offset of a temporary; `None` when out of range.
pub(crate) fn tmp_off(code: &OpArray, t: u32) -> Option<u32> {
    (t < code.num_tmps && t < SLOT_LIMIT).then_some(t << SLOT_SHIFT)
}

/// The byte offset of a literal the caller found in the literal table.
fn lit_off(l: u32) -> Option<u32> {
    (l < SLOT_LIMIT).then_some(l << SLOT_SHIFT)
}

/// The jump from instruction `from` to op index `to`, as a byte offset;
/// `None` when the target is outside the tape.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
fn rel(code: &OpArray, from: usize, to: u32) -> Option<u32> {
    if to as usize > code.ops.len() {
        return None;
    }
    let delta = (i64::from(to) - from as i64) * std::mem::size_of::<Inst>() as i64;
    i32::try_from(delta).ok().map(|d| d as u32)
}

/// The mask of a smart branch with its operands exchanged: `LESS` and
/// `GREATER` trade places; equal, unordered and the identity bits are
/// symmetric ([`crate::opcode::cmp_outcome`]).
const fn mirrored(mask: u8) -> u8 {
    use crate::opcode::cmp_outcome::{GREATER, LESS};
    let mut m = mask & !(LESS | GREATER);
    if mask & LESS != 0 {
        m |= GREATER;
    }
    if mask & GREATER != 0 {
        m |= LESS;
    }
    m
}

/// Whether the instructions of family `name` are switched off for this
/// process: the environment variable `PHPRUST_TAPE_OFF` lists families
/// (`numeric`, `scalar`, `dims`, `props`, `strs`, `calls`, or `all`),
/// separated by commas. A debugging aid, read once: it tells which family a
/// wrong result comes from without a rebuild (every op of a family that is
/// off runs through `hot::step`, as it did before the family existed).
fn switched_off(name: &str) -> bool {
    families_off().iter().any(|off| off == name || off == "all")
}

/// The families `PHPRUST_TAPE_OFF` lists (read once).
fn families_off() -> &'static [String] {
    static OFF: OnceLock<Vec<String>> = OnceLock::new();
    OFF.get_or_init(|| {
        std::env::var("PHPRUST_TAPE_OFF")
            .map(|list| list.split(',').map(|n| n.trim().to_owned()).collect())
            .unwrap_or_default()
    })
}

/// The specialised instruction of the op at `i`, if it has one: a numeric
/// one of this module, else one of a family's.
fn lower_op(code: &OpArray, i: usize) -> Option<Inst> {
    // No family switched off (the rule): no list lookup per family.
    let any_off = !families_off().is_empty();
    let family = |name: &str, lower: fn(&OpArray, usize) -> Option<Inst>| {
        if any_off && switched_off(name) {
            None
        } else {
            lower(code, i)
        }
    };
    family("numeric", lower_numeric)
        .or_else(|| family("scalar", scalar::lower))
        .or_else(|| family("dims", dims::lower))
        .or_else(|| family("props", props::lower))
        .or_else(|| family("statics", lower_statics))
        .or_else(|| family("strs", strs::lower))
        .or_else(|| family("calls", calls::lower))
        .or_else(|| family("places", lower_place))
        .or_else(|| family("calls", lower_entry))
}

/// [`calls::lower_entry`], with a bind row's continuation in `c` for the
/// core loop ([`bind_row`]): the byte offset to the op after it
/// (`global`) or past the initialiser (`static`, its `skip`), and
/// [`BIND_IN_CORE`] in `k`. A continuation the offset cannot hold leaves
/// the row as it was (`k` 0: the VM exit binds it).
fn lower_entry(code: &OpArray, i: usize) -> Option<Inst> {
    let mut inst = calls::lower_entry(code, i)?;
    let to = match inst.op {
        TOp::BindGlobalV => u32::try_from(i + 1).ok(),
        TOp::BindStaticV => Some(inst.d),
        _ => None,
    };
    if let Some(c) = to.and_then(|to| rel(code, i, to)) {
        inst.c = c;
        inst.k = BIND_IN_CORE;
    }
    Some(inst)
}

/// Whether `p` is a place one of the frame-local nested-access paths can
/// serve (`Vm::fetch_prop_dims_fast`, `Vm::fetch_global_dims_fast`,
/// `Vm::isset_prop_dims_fast`, `Vm::assign_prop_dims_fast`,
/// `Vm::unset_dims_fast`): `$this->p[$k]...` / `$cv->p[$k]...` (`dims`),
/// a chain ending in a property (`$this->a->b`, `$cv[$k]->b`), or
/// `$GLOBALS['name'][$k]...`; `cv_dims` admits `$cv[$k]...` too. Which
/// ones hit is decided when they run.
fn nested_place(p: &crate::opcode::Place, cv_dims: bool, chains: bool) -> bool {
    use crate::opcode::{PlaceBase, Seg};
    let segs = p.segs.as_slice();
    let prop_dims = matches!(p.base, PlaceBase::This | PlaceBase::Cv(_))
        && matches!(segs, [Seg::Prop(Operand::Lit(_)), Seg::Dim(_), ..]);
    let chain = chains
        && matches!(segs.last(), Some(Seg::Prop(Operand::Lit(_))))
        && segs.len() >= 2
        && matches!(p.base, PlaceBase::This | PlaceBase::Cv(_))
        && matches!(segs.first(), Some(Seg::Prop(Operand::Lit(_)) | Seg::Dim(_)));
    let globals = matches!(
        (&p.base, segs),
        (PlaceBase::Global(Operand::Lit(_)), [Seg::Dim(_), ..])
            | (
                PlaceBase::GlobalsArray,
                [Seg::Dim(Operand::Lit(_)), Seg::Dim(_), ..]
            )
    );
    let cv = cv_dims && matches!((&p.base, segs), (PlaceBase::Cv(_), [Seg::Dim(_), ..]));
    prop_dims || chain || globals || cv
}

/// An element of a temporary, a literal or a variable read as a value,
/// `tmp[d1]...[dn]` (`f()['k']`, `self::MAP[$k]`, the elements
/// `[$a, $b] = $x` reads): `spec::fetch_tmp_dims_in`.
fn tmp_dims_place(p: &crate::opcode::Place) -> bool {
    use crate::opcode::{PlaceBase, Seg};
    matches!(
        p.base,
        PlaceBase::Value(Operand::Tmp(_) | Operand::TmpKeep(_) | Operand::Lit(_) | Operand::Cv(_))
    ) && !p.segs.is_empty()
        && p.segs.iter().all(|s| matches!(s, Seg::Dim(_)))
}

/// Whether place `place` of the current frame's code starts at a static
/// property: the element fast paths of static properties are then tried
/// before the others.
#[inline]
fn static_base(vm: &Vm, place: crate::opcode::PlaceId) -> bool {
    vm.frames
        .last()
        .and_then(|f| f.code().places.get(place as usize))
        .is_some_and(|p| matches!(p.base, crate::opcode::PlaceBase::StaticProp { .. }))
}

/// An element of a static property, `A::$name[d1]...[dn]` (a literal
/// name, a class that is not dynamic): `spec::fetch_static_dims_in`,
/// `spec::isset_static_dims_in`, `spec::assign_static_dims_in`.
fn static_dims_place(p: &crate::opcode::Place) -> bool {
    use crate::opcode::{PlaceBase, Seg};
    matches!(
        p.base,
        PlaceBase::StaticProp {
            class: ClassSpec::Named(_)
                | ClassSpec::SelfClass
                | ClassSpec::Parent
                | ClassSpec::Static,
            name: Operand::Lit(_),
        }
    ) && !p.segs.is_empty()
        && p.segs.iter().all(|s| matches!(s, Seg::Dim(_)))
}

/// `$this->$name` / `$cv->$name`: a property named by a variable
/// (`Vm::fetch_dyn_prop_fast`, `Vm::assign_dyn_prop_fast`).
fn dyn_prop_place(p: &crate::opcode::Place) -> bool {
    use crate::opcode::{PlaceBase, Seg};
    matches!(p.base, PlaceBase::This | PlaceBase::Cv(_))
        && matches!(p.segs.as_slice(), [Seg::Prop(Operand::Cv(_))])
}

/// The generic place ops whose nested shapes have a fast path that needs
/// the VM ([`nested_place`]): run with it at hand ([`run_vm_op`], which
/// declines to `Vm::run`'s generic op on a miss) instead of leaving the
/// tape for `Vm::run`. A read in `Read` or `Is` mode, `isset()` /
/// `empty()`, `unset()` and an assignment.
fn lower_place(code: &OpArray, i: usize) -> Option<Inst> {
    let place_of = |pid: u32| code.places.get(pid as usize);
    let in_range = |o: Operand| match o {
        Operand::Tmp(t) | Operand::TmpKeep(t) => t < code.num_tmps,
        Operand::Cv(c) => (c as usize) < code.cv_names.len(),
        Operand::Lit(l) => (l as usize) < code.literals.len(),
        Operand::Unused => false,
    };
    // `echo $cv` / `echo "lit"` / `echo $tmp`: written with the VM at
    // hand, from a row that carries the operand ([`TOp::EchoV`]).
    if let Op::Echo(a) = *code.ops.get(i)? {
        let (k, idx) = match a {
            Operand::Cv(c) => (ECHO_CV, c),
            Operand::Lit(l) => (ECHO_LIT, l),
            Operand::Tmp(t) => (ECHO_TMP, t),
            _ => {
                std::hint::cold_path();
                return None;
            }
        };
        return in_range(a).then(|| Inst {
            k,
            a: idx,
            ..Inst::plain(TOp::EchoV)
        });
    }
    let ok = match *code.ops.get(i)? {
        Op::Fetch { place, mode, dst } => {
            let p = place_of(place)?;
            dst < code.num_tmps
                && ((mode != FetchMode::List && nested_place(p, false, true))
                    || (matches!(mode, FetchMode::Read | FetchMode::Is | FetchMode::List)
                        && tmp_dims_place(p))
                    || (mode != FetchMode::List && static_dims_place(p))
                    || (matches!(mode, FetchMode::Read | FetchMode::Is) && dyn_prop_place(p)))
        }
        Op::Isset { place, dst } | Op::Empty { place, dst } => {
            let p = place_of(place)?;
            dst < code.num_tmps
                && (nested_place(p, false, true)
                    || static_dims_place(p)
                    || (matches!(code.ops.get(i)?, Op::Isset { .. })
                        && global_name_place(p, &in_range)))
        }
        Op::Unset { place } => nested_place(place_of(place)?, true, false),
        // `function () use (...) {...}` / `fn() => ...`
        // (`ZEND_DECLARE_LAMBDA_FUNCTION`): made with the VM at hand
        // (`run_vm_op`).
        Op::MakeClosure { idx, dst } => {
            (idx as usize) < code.decls.functions.borrow().len() && dst < code.num_tmps
        }
        // `defined('NAME')`: the op's run-time cache hit (`run_vm_op`).
        Op::Defined { name, dst } => {
            (name as usize) < code.literals.len() && dst.is_none_or(|d| d < code.num_tmps)
        }
        Op::Assign { place, val, dst } => {
            let p = place_of(place)?;
            in_range(val)
                && dst.is_none_or(|d| d < code.num_tmps)
                && (nested_place(p, true, true) || static_dims_place(p) || dyn_prop_place(p))
        }
        _ => false,
    };
    ok.then(|| Inst::plain(TOp::VmOp))
}

/// `$GLOBALS[$name]` / `$GLOBALS['name']` compiled to a global variable
/// by name (`ZEND_ISSET_ISEMPTY_VAR` on the global symbol table), whose
/// `isset()` [`Vm::isset_global_fast`] answers (`run_vm_op`).
fn global_name_place(p: &crate::opcode::Place, in_range: &dyn Fn(Operand) -> bool) -> bool {
    matches!(p.base, crate::opcode::PlaceBase::Global(n @ (Operand::Cv(_) | Operand::Lit(_))) if in_range(n))
        && p.segs.is_empty()
}

// ---- place rows: the nested place ops run in the core loop ----
//
// php-src gives each place op a handler of its own, specialised on its
// operands' kinds (`ZEND_FETCH_DIM_R_SPEC_*`, `ZEND_FETCH_OBJ_R_SPEC_*`,
// `ZEND_ISSET_ISEMPTY_DIM_OBJ_SPEC_*`, `ZEND_ISSET_ISEMPTY_PROP_OBJ_SPEC_*`,
// `ZEND_UNSET_DIM_SPEC_*`, `ZEND_UNSET_CV`, `ZEND_ASSIGN_DIM_SPEC_*`,
// `ZEND_ASSIGN_OBJ_SPEC_*`, `Zend/zend_vm_def.h`), which the executor
// runs where it is, without leaving `execute_ex`. Our nested forms of
// those ops (`$this->p[$k][$j]`, `$this->a->b`, `$GLOBALS['n'][$k]`,
// `A::$p[$k]`, `f()[$k]`, `$cv[$k][] = v`, `unset($cv[$k])`, ...) had a
// fast path only out of the core loop: [`run_vm_op`] (an exit, the op's
// decode and a cascade of fast paths, each looking at the place and
// declining but one) or `hot::step_ext`. A place row carries what the op
// is in the row itself, decided once by [`lower`]: which fast path serves
// the place's shape (`Inst::k`, one of the `PL_*` kinds), the place
// (`a`), the result temporary (`b`) and the mode or the `empty` flag
// (`e`); the core loop runs that one path in place ([`place_row`],
// [`isset_place_row`]). On a miss nothing has changed, and the row leaves
// as it did before it had a kind: a [`TOp::VmOp`] row to `run_vm_op`, a
// [`TOp::Ext`] row to `hot::step_ext`, which try every path and then the
// generic op (the slow path, as C's handlers have theirs out of line).

/// No place kind: the row leaves the core loop as its [`TOp`] says.
const PL_NONE: u8 = 0;
/// `Fetch` (`Read`/`Is`) of `$this->p[...]`, `$cv->p[...]` or a chain
/// ending in a property (`ZEND_FETCH_OBJ_R` + `ZEND_FETCH_DIM_R` & co.):
/// `Vm::fetch_prop_dims_fast`.
const PL_FETCH_PROP: u8 = 1;
/// `Fetch` (`Read`/`Is`) of `$GLOBALS['name'][...]` (`ZEND_FETCH_R` with
/// `ZEND_FETCH_GLOBAL`, then `ZEND_FETCH_DIM_R`): `Vm::fetch_global_dims_fast`.
const PL_FETCH_GLOBAL: u8 = 2;
/// `Fetch` (`Read`/`Is`) of `$this->$name` / `$cv->$name`
/// (`ZEND_FETCH_OBJ_R_SPEC_*_CV`): `Vm::fetch_dyn_prop_fast`.
const PL_FETCH_DYN: u8 = 3;
/// `Fetch` (`Read`/`Is`/`List`) of an element of a temporary, literal or
/// variable read as a value (`ZEND_FETCH_DIM_R_SPEC_TMPVAR_*`,
/// `ZEND_FETCH_LIST_R`): `spec::fetch_tmp_dims_in`.
const PL_FETCH_TMP: u8 = 4;
/// `Fetch` (`Read`/`Is`) of `A::$p[...]` (`ZEND_FETCH_STATIC_PROP_R` +
/// `ZEND_FETCH_DIM_R`): `Vm::static_dim_fast` (`Read`), then
/// `spec::fetch_static_dims_in`, in `run_vm_op`'s order.
const PL_FETCH_STATIC: u8 = 5;
/// `isset`/`empty` of a [`PL_FETCH_PROP`] place
/// (`ZEND_ISSET_ISEMPTY_DIM_OBJ` / `_PROP_OBJ` after `ZEND_FETCH_OBJ_IS`):
/// `Vm::isset_prop_dims_fast`.
const PL_ISSET_PROP: u8 = 6;
/// `isset($GLOBALS[$name])` (`ZEND_ISSET_ISEMPTY_VAR` with
/// `ZEND_FETCH_GLOBAL`): `Vm::isset_global_fast`.
const PL_ISSET_GLOBAL: u8 = 7;
/// `isset`/`empty` of `A::$p[...]`: `spec::isset_static_dims_in`.
const PL_ISSET_STATIC: u8 = 8;
/// `unset($cv[...])`, `unset($this->p[...])` (`ZEND_UNSET_DIM`, after
/// `ZEND_FETCH_DIM_UNSET` / `ZEND_FETCH_OBJ_UNSET`): `Vm::unset_dims_fast`.
const PL_UNSET_DIMS: u8 = 9;
/// `unset($cv)` (`ZEND_UNSET_CV`) of a function's variable holding no
/// value or one whose release runs nothing: [`unset_cv_row`].
const PL_UNSET_CV: u8 = 10;
/// `Assign` to a [`PL_FETCH_PROP`] place or to `$cv[...]...` with `[]` or
/// more than [`Op::AssignDimsCv`] covers (`ZEND_FETCH_OBJ_W` /
/// `ZEND_FETCH_DIM_W` chain + `ZEND_ASSIGN_DIM` / `ZEND_ASSIGN_OBJ`):
/// `Vm::assign_prop_dims_fast`.
const PL_ASSIGN_PROP: u8 = 11;
/// `Assign` to `A::$p[...]`: `spec::assign_static_dims_in`.
const PL_ASSIGN_STATIC: u8 = 12;
/// `Assign` to `$this->$name` / `$cv->$name`: `Vm::assign_dyn_prop_fast`.
const PL_ASSIGN_DYN: u8 = 13;
/// `isset`/`empty` of an element of a temporary ([`TOp::Ext`] row,
/// `ZEND_ISSET_ISEMPTY_DIM_OBJ_SPEC_TMPVAR_*`): `spec::isset_tmp_dims_in`.
const PL_ISSET_TMP: u8 = 14;
/// `isset`/`empty` of `$cv[...]` the dims rows leave ([`TOp::Ext`] row,
/// `ZEND_ISSET_ISEMPTY_DIM_OBJ_SPEC_CV_*`): `spec::isset_cv_dims_in`, the
/// variable in `d`.
const PL_ISSET_CV_DIMS: u8 = 15;

/// A place row's `b` when the op's result is unused.
const PL_NO_DST: u32 = u32::MAX;

/// A fetch mode as a place row's `e`.
const fn pl_mode_code(m: FetchMode) -> u8 {
    match m {
        FetchMode::Read => 0,
        FetchMode::Is => 1,
        FetchMode::List => 2,
    }
}

/// The fetch mode of a place row's `e`.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
fn pl_mode_of(e: u8) -> FetchMode {
    match e {
        0 => FetchMode::Read,
        1 => FetchMode::Is,
        _ => FetchMode::List,
    }
}

/// An assigned value's operand as a place row's `(e, d)`; `None` for
/// `Unused`.
const fn pl_val_code(o: Operand) -> Option<(u8, u32)> {
    match o {
        Operand::Tmp(t) => Some((0, t)),
        Operand::TmpKeep(t) => Some((1, t)),
        Operand::Cv(c) => Some((2, c)),
        Operand::Lit(l) => Some((3, l)),
        Operand::Unused => None,
    }
}

/// The operand of a place row's `(e, d)` ([`pl_val_code`]).
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)]
fn pl_val_of(e: u8, d: u32) -> Operand {
    match e {
        0 => Operand::Tmp(d),
        1 => Operand::TmpKeep(d),
        2 => Operand::Cv(d),
        _ => Operand::Lit(d),
    }
}

/// Whether `p` starts at `$this` or a variable.
fn this_or_cv(p: &crate::opcode::Place) -> bool {
    matches!(
        p.base,
        crate::opcode::PlaceBase::This | crate::opcode::PlaceBase::Cv(_)
    )
}

/// `$GLOBALS['name'][$k]...` (the global shape of [`nested_place`]).
fn globals_dims_place(p: &crate::opcode::Place) -> bool {
    use crate::opcode::{PlaceBase, Seg};
    matches!(
        (&p.base, p.segs.as_slice()),
        (PlaceBase::Global(Operand::Lit(_)), [Seg::Dim(_), ..])
            | (
                PlaceBase::GlobalsArray,
                [Seg::Dim(Operand::Lit(_)), Seg::Dim(_), ..]
            )
    )
}

/// The place row of the op at `i`, lowered to a `row` without a kind:
/// the kind of the one fast path its place's shape has (the first of
/// [`run_vm_op`]'s or `hot::step_ext`'s that does not decline the shape
/// outright, so a hit is the hit those would have had), and its operands.
/// `None`, the row as it is, for any other op or shape.
#[allow(clippy::too_many_lines)] // one arm per place op
fn place_row_inst(code: &OpArray, i: usize, row: TOp) -> Option<Inst> {
    use crate::opcode::{PlaceBase, Seg};
    let op = code.ops.get(i)?;
    let place_of = |pid: u32| code.places.get(pid as usize);
    let tmp_ok = |t: u32| t < code.num_tmps;
    let cv_ok = |c: u32| (c as usize) < code.cv_names.len();
    let in_range = |o: Operand| match o {
        Operand::Tmp(t) | Operand::TmpKeep(t) => t < code.num_tmps,
        Operand::Cv(c) => (c as usize) < code.cv_names.len(),
        Operand::Lit(l) => (l as usize) < code.literals.len(),
        Operand::Unused => false,
    };
    let (k, a, b, d, e) = match (row, op) {
        (TOp::VmOp, &Op::Fetch { place, mode, dst }) => {
            let p = place_of(place)?;
            if !tmp_ok(dst) {
                return None;
            }
            let read_is = matches!(mode, FetchMode::Read | FetchMode::Is);
            let k = if read_is && this_or_cv(p) && nested_place(p, false, true) {
                PL_FETCH_PROP
            } else if read_is && globals_dims_place(p) {
                PL_FETCH_GLOBAL
            } else if read_is && dyn_prop_place(p) {
                PL_FETCH_DYN
            } else if tmp_dims_place(p) {
                PL_FETCH_TMP
            } else if read_is && static_dims_place(p) {
                PL_FETCH_STATIC
            } else {
                return None;
            };
            (k, place, dst, 0, pl_mode_code(mode))
        }
        (TOp::VmOp, &(Op::Isset { place, dst } | Op::Empty { place, dst })) => {
            let empty = matches!(op, Op::Empty { .. });
            let p = place_of(place)?;
            if !tmp_ok(dst) {
                return None;
            }
            let k = if this_or_cv(p) && nested_place(p, false, true) {
                PL_ISSET_PROP
            } else if static_dims_place(p) {
                PL_ISSET_STATIC
            } else if !empty && global_name_place(p, &in_range) {
                PL_ISSET_GLOBAL
            } else {
                return None;
            };
            (k, place, dst, 0, u8::from(empty))
        }
        (TOp::VmOp, &Op::Unset { place }) => {
            let p = place_of(place)?;
            if !(this_or_cv(p) && nested_place(p, true, false)) {
                return None;
            }
            (PL_UNSET_DIMS, place, PL_NO_DST, 0, 0)
        }
        // `unset($cv)`: not a hot op, so the row stays an exit (the trace
        // JIT plans an exit row as a side exit; a `VmOp` row it would
        // refuse with its whole loop), run in place by the core loop.
        (TOp::Exit, &Op::Unset { place }) => {
            let p = place_of(place)?;
            let PlaceBase::Cv(cv) = p.base else {
                return None;
            };
            if !p.segs.is_empty() || !cv_ok(cv) {
                return None;
            }
            (PL_UNSET_CV, place, PL_NO_DST, cv, 0)
        }
        (TOp::VmOp, &Op::Assign { place, val, dst }) => {
            let p = place_of(place)?;
            if !in_range(val) || !dst.is_none_or(tmp_ok) {
                return None;
            }
            let k = if static_dims_place(p) {
                PL_ASSIGN_STATIC
            } else if dyn_prop_place(p) {
                PL_ASSIGN_DYN
            } else if this_or_cv(p) && nested_place(p, true, true) {
                PL_ASSIGN_PROP
            } else {
                return None;
            };
            let (e, d) = pl_val_code(val)?;
            (k, place, dst.unwrap_or(PL_NO_DST), d, e)
        }
        // `hot::step_ext`'s `isset`/`empty` of a place that is not a bare
        // variable: `isset_place_in`'s two shapes.
        (TOp::Ext, &(Op::Isset { place, dst } | Op::Empty { place, dst })) => {
            let empty = matches!(op, Op::Empty { .. });
            let p = place_of(place)?;
            if !tmp_ok(dst) {
                return None;
            }
            let (k, d) = match p.base {
                PlaceBase::Value(_) => (PL_ISSET_TMP, 0),
                PlaceBase::Cv(cv)
                    if cv_ok(cv)
                        && !p.segs.is_empty()
                        && p.segs.iter().all(|s| matches!(s, Seg::Dim(_))) =>
                {
                    (PL_ISSET_CV_DIMS, cv)
                }
                _ => return None,
            };
            (k, place, dst, d, u8::from(empty))
        }
        _ => return None,
    };
    Some(Inst {
        k,
        e,
        a,
        b,
        d,
        ..Inst::plain(row)
    })
}

/// Gives the place ops of `tape` (as [`lower_op`] left them: a
/// [`TOp::VmOp`], [`TOp::Ext`] or [`TOp::Exit`] row without a kind) their
/// place rows ([`place_row_inst`]). `PHPRUST_TAPE_OFF=places` leaves them.
fn place_rows(code: &OpArray, tape: &mut [Inst]) {
    if switched_off("places") {
        return;
    }
    for i in 0..code.ops.len() {
        let Some(inst) = tape.get(i) else {
            break;
        };
        if inst.k != PL_NONE || !matches!(inst.op, TOp::VmOp | TOp::Ext | TOp::Exit) {
            continue;
        }
        if let Some(row) = place_row_inst(code, i, inst.op) {
            tape[i] = row;
        }
    }
}

thread_local! {
    /// The VM whose frame [`run_core`] is running, for the place rows
    /// ([`place_row`]): set by [`run_tape`] before each entry of the core
    /// loop (`St` stays four words: the JIT builds it too). Only read while
    /// that core loop runs.
    static CORE_VM: std::cell::Cell<*mut Vm> = const { std::cell::Cell::new(std::ptr::null_mut()) };
}

/// A [`TOp::VmOp`] place row ([`place_row_inst`]), or the [`TOp::Exit`]
/// row of `unset($cv)`, in the core loop: the one fast path its kind
/// names, the result stored as `run_vm_op` stores it. `false`, nothing
/// changed, when that path declines (the row then goes to `run_vm_op`, or
/// to `Vm::run`, as before it had a kind).
///
/// # Safety
/// Called from [`run_core`] only, which [`run_tape`] entered after setting
/// [`CORE_VM`] to its VM; the core loop does not use its frame pointers
/// while this runs (the VM reaches the same frame through its stack), and
/// none of these paths replaces the frame's slot vectors (they run no user
/// code and attach no symbol table: `run_vm_op`'s contract for them).
#[inline(never)]
#[allow(clippy::too_many_lines)] // one short arm per kind
unsafe fn place_row(inst: &Inst) -> bool {
    let vm = CORE_VM.with(std::cell::Cell::get);
    if vm.is_null() {
        std::hint::cold_path();
        return false;
    }
    // SAFETY: the caller's contract: `run_tape`'s VM, suspended in its
    // call of the core loop.
    let vm = unsafe { &mut *vm };
    let place = inst.a;
    match inst.k {
        PL_FETCH_PROP | PL_FETCH_GLOBAL | PL_FETCH_DYN | PL_FETCH_TMP | PL_FETCH_STATIC => {
            let mode = pl_mode_of(inst.e);
            let v = match inst.k {
                PL_FETCH_PROP => vm.fetch_prop_dims_fast(place, mode),
                PL_FETCH_GLOBAL => vm.fetch_global_dims_fast(place, mode),
                PL_FETCH_DYN => vm.fetch_dyn_prop_fast(place, mode),
                PL_FETCH_TMP => {
                    super::spec::fetch_tmp_dims_in(vm.frame_mut(), place, mode == FetchMode::Is)
                }
                _ if mode == FetchMode::Read => vm
                    .static_dim_fast(place, false)
                    .or_else(|| super::spec::fetch_static_dims_in(vm.frame_mut(), place, false)),
                _ => super::spec::fetch_static_dims_in(vm.frame_mut(), place, true),
            };
            let Some(v) = v else {
                std::hint::cold_path();
                return false;
            };
            vm.set_tmp(inst.b, v);
            true
        }
        PL_ISSET_PROP | PL_ISSET_GLOBAL | PL_ISSET_STATIC => {
            let empty = inst.e != 0;
            let r = match inst.k {
                PL_ISSET_PROP => vm.isset_prop_dims_fast(place, empty),
                PL_ISSET_GLOBAL => vm.isset_global_fast(place, false),
                _ => super::spec::isset_static_dims_in(vm.frame_mut(), place, empty),
            };
            let Some(r) = r else {
                std::hint::cold_path();
                return false;
            };
            vm.set_tmp(inst.b, Value::Bool(r));
            true
        }
        PL_UNSET_DIMS => vm.unset_dims_fast(place),
        PL_UNSET_CV => unset_cv_row(vm.frame_mut(), inst.d),
        PL_ASSIGN_PROP | PL_ASSIGN_STATIC | PL_ASSIGN_DYN => {
            // The value as `run_vm_op` reads it (`read` + `copy_on_assign`).
            let val = pl_val_of(inst.e, inst.d);
            let Some(v) = super::spec::dim_value_in(vm.frame(), val) else {
                std::hint::cold_path();
                return false;
            };
            let stored = match inst.k {
                PL_ASSIGN_PROP => vm.assign_prop_dims_fast(place, v),
                PL_ASSIGN_STATIC => super::spec::assign_static_dims_in(vm.frame_mut(), place, v),
                _ => vm.assign_dyn_prop_fast(place, v),
            };
            // A decline hands the value back: released here, as
            // `run_vm_op` releases it (the generic op reads it afresh).
            let Ok(r) = stored else {
                std::hint::cold_path();
                return false;
            };
            // A consumed temporary, released once the store is done.
            if let Operand::Tmp(t) = val {
                vm.set_tmp(t, Value::Null);
            }
            vm.set_dst((inst.b != PL_NO_DST).then_some(inst.b), r);
            true
        }
        _ => {
            std::hint::cold_path();
            false
        }
    }
}

/// `ZEND_UNSET_CV` (`Zend/zend_vm_def.h`): the variable becomes undefined
/// and its old value is released. Only where that is all it does: a
/// function's frame (the main script's variables are the global scope's
/// as well) without an attached symbol table, and an old value whose
/// release runs nothing and buffers no GC root (none, null, a bool, a
/// number, a string: php-src's `!Z_REFCOUNTED` case, plus strings).
/// `false`, nothing changed, otherwise: a reference (`global`, `static`, a
/// by-reference parameter: only the binding goes), an array or an object
/// go to the generic op.
#[inline]
fn unset_cv_row(f: &mut Frame, cv: u32) -> bool {
    if f.symtab_attached() || f.kind() != crate::vm::FrameKind::Function {
        std::hint::cold_path();
        return false;
    }
    let Some(slot) = f.slots.cvs_mut().get_mut(cv as usize) else {
        std::hint::cold_path();
        return false;
    };
    if !super::spec::is_plain_slot(slot.value()) {
        std::hint::cold_path();
        return false;
    }
    // A scalar owns nothing (forgotten, without the drop glue's call); a
    // string's release has no side effect.
    if let Some(old) = slot.set(None) {
        if old.ty_in(
            php_runtime::tymask::UNDEF
                | php_runtime::tymask::NULL
                | php_runtime::tymask::BOOL
                | php_runtime::tymask::LONG
                | php_runtime::tymask::DOUBLE,
        ) {
            std::mem::forget(old);
        } else {
            drop(old);
        }
    }
    true
}

/// A [`TOp::Ext`] place row ([`PL_ISSET_TMP`], [`PL_ISSET_CV_DIMS`]) in
/// the core loop: `hot::step_ext`'s `isset`/`empty` of the place, on the
/// frame alone. `false`, nothing changed, when it declines (the row then
/// goes to `hot::step_ext`, as before it had a kind).
///
/// # Safety
/// `f` is the frame the core loop runs.
#[inline(never)]
unsafe fn isset_place_row(f: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *f };
    let empty = inst.e != 0;
    let r = match inst.k {
        PL_ISSET_TMP => super::spec::isset_tmp_dims_in(f, inst.a, empty),
        PL_ISSET_CV_DIMS => super::spec::isset_cv_dims_in(f, inst.d, inst.a, empty),
        _ => None,
    };
    let Some(r) = r else {
        std::hint::cold_path();
        return false;
    };
    hot::set_tmp_in(f, inst.b, Value::Bool(r));
    true
}

/// The numeric instruction ([`tape_ops!`]'s generated families) of the op
/// at `i`, if it has one.
#[allow(clippy::too_many_lines, clippy::many_single_char_names)]
fn lower_numeric(code: &OpArray, i: usize) -> Option<Inst> {
    let plain = Inst::plain;
    Some(match *code.ops.get(i)? {
        Op::Jmp(t) => Inst {
            c: rel(code, i, t)?,
            ..plain(TOp::Jmp)
        },
        Op::JmpZ(Operand::Tmp(t), target) => Inst {
            a: tmp_off(code, t)?,
            c: rel(code, i, target)?,
            ..plain(TOp::JmpZT)
        },
        Op::JmpNz(Operand::Tmp(t), target) => Inst {
            a: tmp_off(code, t)?,
            c: rel(code, i, target)?,
            ..plain(TOp::JmpNzT)
        },
        Op::CmpJmp {
            a, b, target, mask, ..
        } => {
            let (ka, fa) = src(code, a)?;
            let (kb, fb) = src(code, b)?;
            // A literal on the left (`$x > 5` is compiled as `5 < $x`, as
            // php-src does): the mirrored comparison of the slot with it.
            let (ka, fa, kb, fb, mask) = if matches!(ka, KI | KL) {
                (kb, fb, ka, fa, mirrored(mask))
            } else {
                (ka, fa, kb, fb, mask)
            };
            Inst {
                k: mask,
                a: fa,
                b: fb,
                c: rel(code, i, target)?,
                ..plain(TOp::cmp(ka, kb, mask & 7)?)
            }
        }
        Op::IncDecCvCmpJmp { cv, kind, .. } => {
            let Some(&Op::CmpJmp {
                a, b, target, mask, ..
            }) = code.ops.get(i + 1)
            else {
                return None;
            };
            // The variable against something else, which the fused form
            // reads before the store. `$i > 0` and `$n > $i` have the
            // variable on the right (compiled as `0 < $i`, `$i < $n`
            // mirrored): the mirrored comparison.
            let known = Operand::Cv(cv);
            let (other, mask) = match (a == known, b == known) {
                (true, false) => (b, mask),
                (false, true) => (a, mirrored(mask)),
                _ => return None,
            };
            let (kb, fb) = src(code, other)?;
            Inst {
                k: mask,
                a: cv_off(code, cv)?,
                b: fb,
                c: rel(code, i, target)?,
                ..plain(TOp::inccmp(kind.is_inc(), kb, mask & 7)?)
            }
        }
        Op::IncDecCv {
            cv,
            kind,
            dst: None,
            ..
        } => Inst {
            a: cv_off(code, cv)?,
            ..plain(if kind.is_inc() { TOp::IncC } else { TOp::DecC })
        },
        Op::IncDecCv {
            cv,
            kind,
            dst: Some(t),
            ..
        } => Inst {
            a: cv_off(code, cv)?,
            c: tmp_off(code, t)?,
            ..plain(match (kind.is_inc(), kind.is_post()) {
                (true, false) => TOp::PreIncT,
                (true, true) => TOp::PostIncT,
                (false, false) => TOp::PreDecT,
                (false, true) => TOp::PostDecT,
            })
        },
        Op::Bin {
            op: BinKind::Arith(op),
            a,
            b,
            dst,
        } => {
            let (ka, fa) = src(code, a)?;
            let (kb, fb) = src(code, b)?;
            Inst {
                a: fa,
                b: fb,
                c: tmp_off(code, dst)?,
                ..plain(TOp::arith_tmp(op, ka, kb)?)
            }
        }
        // Also the form the compiler fused with the `CmpJmp` after it (a
        // rotated loop's step and condition, `for (...; $i < $n; $i = $i +
        // 1)`): on the tape the step is this instruction, which covers the
        // kept `AssignCv`, and the comparison runs as its own instruction
        // right after. The `CmpJmp` stays in the op array (the loop is
        // entered at it), so the two are exactly what the fused op stands
        // for; left unlowered, the step left the core on every iteration.
        Op::BinAssignCv {
            op: BinKind::Arith(op),
            a,
            b,
            cv,
            ..
        }
        | Op::BinAssignCvCmpJmp {
            op: BinKind::Arith(op),
            a,
            b,
            cv,
            ..
        } => {
            let (ka, fa) = src(code, a)?;
            let (kb, fb) = src(code, b)?;
            Inst {
                a: fa,
                b: fb,
                c: cv_off(code, cv)?,
                ..plain(TOp::arith_cv(op, ka, kb)?)
            }
        }
        // As above for `$cv op= val` (`for (...; $k <= $n; $k += $i)`).
        Op::AssignOpCv {
            cv,
            op,
            val,
            dst: None,
            ..
        }
        | Op::AssignOpCvCmpJmp { cv, op, val, .. } => {
            let (kb, fb) = src(code, val)?;
            Inst {
                a: cv_off(code, cv)?,
                b: fb,
                ..plain(TOp::assign_op(op, kb)?)
            }
        }
        Op::AssignCv { cv, val, dst: None } => {
            let a = cv_off(code, cv)?;
            match val {
                Operand::Cv(s) => Inst {
                    a,
                    b: cv_off(code, s)?,
                    ..plain(TOp::AssignC)
                },
                Operand::Tmp(t) => Inst {
                    a,
                    b: tmp_off(code, t)?,
                    ..plain(TOp::AssignT)
                },
                Operand::Lit(l) => match code.literals.get(l as usize)?.kind() {
                    Kind::Int(v) => match i32::try_from(*v) {
                        #[allow(clippy::cast_sign_loss)]
                        Ok(small) => Inst {
                            a,
                            b: small as u32,
                            ..plain(TOp::AssignI)
                        },
                        Err(_) => Inst {
                            a,
                            b: lit_off(l)?,
                            ..plain(TOp::AssignL)
                        },
                    },
                    Kind::Undef | Kind::Null | Kind::Bool(_) | Kind::Float(_) => Inst {
                        a,
                        b: lit_off(l)?,
                        ..plain(TOp::AssignL)
                    },
                    _ => return None,
                },
                _ => return None,
            }
        }
        _ => return None,
    })
}

/// An exit that is no `Return` with an operand [`light_leave`] takes.
pub(super) const RET_NONE: u8 = 0;
/// A `Return` of a compiled variable (index in `a`).
pub(super) const RET_CV: u8 = 1;
/// A `Return` of a temporary.
pub(super) const RET_TMP: u8 = 2;
/// A `Return` of a literal.
pub(super) const RET_LIT: u8 = 3;
/// A `Return` without a value (`null`).
pub(super) const RET_UNUSED: u8 = 4;

/// Decodes `code` into its tape: one [`Inst`] per op, at the op's index,
/// and an [`TOp::Exit`] sentinel after the last one.
pub(crate) fn lower(code: &OpArray) -> Box<[Inst]> {
    let mut tape = Vec::with_capacity(code.ops.len() + 1);
    for (i, op) in code.ops.iter().enumerate() {
        tape.push(lower_op(code, i).unwrap_or_else(|| {
            Inst::plain(if !hot::is_hot(op) {
                TOp::Exit
            } else if hot::is_core(op) {
                TOp::Step
            } else {
                TOp::Ext
            })
        }));
    }
    tape.push(Inst::plain(TOp::Exit));
    // A `Return`'s exit carries its operand (`RET_*` in `e`, the index in
    // `a`): the return of a callee the core loop entered reads it there
    // ([`light_leave`]), as php-src's `ZEND_RETURN` handler is specialised
    // by its operand's type.
    for (inst, op) in tape.iter_mut().zip(&code.ops) {
        if let (TOp::Exit, Op::Return { val }) = (inst.op, op) {
            let (e, a) = match *val {
                Operand::Cv(c) => (RET_CV, c),
                Operand::Tmp(t) => (RET_TMP, t),
                Operand::Lit(l) => (RET_LIT, l),
                Operand::Unused => (RET_UNUSED, 0),
                Operand::TmpKeep(_) => (RET_NONE, 0),
            };
            inst.e = e;
            inst.a = a;
        }
    }
    place_rows(code, &mut tape);
    dims::shape_literals(code, &mut tape);
    calls::number_new_sites(&mut tape);
    calls::number_plan_sites(&mut tape);
    // Entering the tape costs a call, a look at the frame and the way back
    // (about what one unspecialised hot op costs): worth it at a
    // specialised instruction when the tape also runs what follows it.
    for i in 0..code.ops.len() {
        let follows = likely_next(code, i);
        tape[i].ext = !hot::is_core(&code.ops[i]);
        // A `Return` after it counts as tape work too: the tape makes the
        // return itself (`Vm::return_simple`), or, at the base of a nested
        // execution, `Vm::run_base_on_tape` makes it right after the tape
        // (`__toString()`'s `return $this->name;`, a property read and the
        // return, called from native code). So does a `DoCall` (its row an
        // exit the tape takes itself, `run_call`): a call without
        // arguments right after its start, as in a callback's
        // `return $item->getName();`.
        tape[i].enter = !matches!(tape[i].op, TOp::Exit | TOp::Step | TOp::Ext)
            && (tape.get(follows).is_some_and(|next| next.op != TOp::Exit)
                || matches!(
                    code.ops.get(follows),
                    Some(Op::Return { .. } | Op::DoCall { .. })
                ));
    }
    tape.into_boxed_slice()
}

/// The op that most likely runs after the op at `i`: the target of a
/// backward jump (a loop goes round), the fall-through of a forward one,
/// the op after the ops a fused op covers.
fn likely_next(code: &OpArray, i: usize) -> usize {
    let after = |target: u32, fall: usize| {
        if target as usize <= i {
            target as usize
        } else {
            fall
        }
    };
    match code.ops.get(i) {
        Some(&Op::Jmp(t)) => t as usize,
        Some(&(Op::JmpZ(_, t) | Op::JmpNz(_, t))) => after(t, i + 1),
        Some(&Op::CmpJmp { target, .. }) => after(target, i + 2),
        Some(Op::IncDecCvCmpJmp { .. } | Op::AssignOpCvCmpJmp { .. }) => {
            match code.ops.get(i + 1) {
                Some(&Op::CmpJmp { target, .. }) => after(target, i + 3),
                _ => i + 1,
            }
        }
        Some(Op::BinAssignCvCmpJmp { .. }) => match code.ops.get(i + 2) {
            Some(&Op::CmpJmp { target, .. }) => after(target, i + 4),
            _ => i + 1,
        },
        Some(Op::BinAssignCv { .. }) => i + 2,
        _ => i + 1,
    }
}

/// Whether `Vm::run` enters the tape at the op at `at` of `code` at once
/// (the tape is decoded on first use): it has a specialised instruction
/// and so has the op that most likely follows it ([`lower`] works that
/// out). Any other hot op `Vm::run` runs itself first (`hot::step`), and
/// it enters the tape when the op after that one is a hot op too.
#[inline]
/// Whether an op of `code` jumps back to it or to an earlier op.
fn has_backward_jump(code: &OpArray) -> bool {
    code.ops.iter().enumerate().any(|(i, op)| {
        let mut back = false;
        crate::compiler::optimizer::for_each_label(op, |&t| back |= (t as usize) <= i);
        back
    })
}

pub(super) fn worth_entering(code: &Code, at: usize) -> bool {
    code.tape.ready(code) && code.tape.get(code).get(at).is_some_and(|inst| inst.enter)
}

/// Whether the tape of `code` may run on frame `f`: its slots are where
/// the tape's offsets point (see the module's safety notes), and no symbol
/// table mirrors its compiled variables (a write would have to be copied
/// there: `hot::step` does that).
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // three tests on the way into the loop
fn usable(f: &Frame, code: &OpArray) -> bool {
    !f.symtab_attached()
        && f.slots.cvs().len() >= code.cv_names.len()
        && f.slots.tmps().len() >= code.num_tmps as usize
}

/// Runs the hot ops of the current frame (the one `code` belongs to) from
/// `ip`, and the plain user calls and returns among them
/// (`ZEND_DO_UCALL`, `ZEND_RETURN`: [`Vm::push_simple_ucall`],
/// [`Vm::return_simple`]), going on in the callee's or the caller's frame
/// in place of returning to `Vm::run` to reload it, and the plain builtin
/// calls by name (`ZEND_DO_ICALL`: `calls::call_native`). Specialised
/// instructions run in [`run_core`]; a hot op without one, or whose
/// instruction declined, runs through [`hot::step`] or
/// [`hot::step_ext`]; a frame the tape cannot run on ([`usable`]) has its
/// hot ops run by [`hot::run_steps`]. Returns:
///
/// * `(ip, NO_SAFE_POINT)` when the op at `ip` must run in `Vm::run` (not
///   a hot op, or its fast path declined, having changed nothing; a
///   `DoCall` or `Return` here was declined by its fast path);
/// * `(ip, at)` when the safe point after the op at `at` is due, `ip`
///   being where execution continues;
/// * either with [`SWITCHED`] set in `ip` when the current frame changed
///   since the call (`ip` and `at` are then the new frame's);
/// * `(_, LEFT)` when a call or return changed the frame and the safe
///   point after it is due ([`LEFT`]);
/// * `(_, THREW)` when a builtin it called (`calls::call_native`) threw or
///   exited ([`hot::THREW`]): the throw is in `Vm::tape_throw`, the
///   current frame's resume point stored as for `Vm::run`'s generic
///   `DoCall` (`SAVE_OPLINE`), so the exception unwinds from the call.
///
/// `base` is `Vm::run`'s: the frame at that index is never returned from
/// here (`Vm::return_simple` declines it). The calls and returns are
/// exactly what `Vm::run`'s fast `DoCall` and `Return` arms do, in the
/// same order: those push or pop only plain user frames (no observer,
/// generator, by-reference return, attached symbol table, named or spread
/// arguments, coercion, deep recursion: anything else is declined and runs
/// as the generic op), and run no user code; the frame's `ip` is stored as
/// there, and a due safe point is run by `Vm::run` right after the call or
/// return, as there. Every frame entered is looked at afresh: a callee
/// runs on the tape whatever its caller ran on.
///
/// Never inlined: the loop's state (instruction pointer, slot bases) lives
/// in its own registers, which is also why it is one function.
#[inline(never)]
#[allow(clippy::too_many_lines)]
pub(super) fn run_tape(vm: &mut Vm, base: usize, ip: usize) -> (usize, usize) {
    let mut switched = 0;
    // The current frame's code: taken from the frame on the first round,
    // which looks the frame up anyway.
    let mut code: *const Code = std::ptr::null();
    let mut ip = ip;
    // The call `calls::prepare` readied in the current frame, until its
    // `DoCall` enters it. Turned back into the generic pending call
    // (`flush`) before anything else could see the caller's calls: an op
    // handed to the generic code that passes an argument, and every way
    // out of this function.
    let mut prep: Option<calls::Prepared> = None;
    // Whether the current frame was just pushed by a call made below: its
    // slots are sized for its code and no symbol table is attached
    // (`usable` holds without the test).
    let mut fresh = false;
    // Whether a call or return just changed the current frame: its resume
    // point and code are read below from the frame the loop looks up
    // anyway (`LOAD_OPLINE()`), instead of a lookup of their own at each
    // switch (two lookups of the top frame per switch cost ~13
    // instructions each).
    let mut reload = false;
    // The plain return just tried in the loop declined: not tried again.
    let mut ret_declined = false;
    // The generic user call's push just tried in the loop declined: not
    // tried again.
    let mut call_declined = false;
    'frames: loop {
        let Some(f) = vm.frames.last_mut() else {
            if reload {
                return (0, LEFT);
            }
            flush(vm, &mut prep);
            return (ip | switched, NO_SAFE_POINT);
        };
        if reload {
            reload = false;
            ip = f.ip();
            code = std::rc::Rc::as_ptr(f.code());
        } else if code.is_null() {
            code = std::rc::Rc::as_ptr(f.code());
        }
        // SAFETY: as in `Vm::run`: the op array is owned by `Rc`s, one of
        // them held by the current frame, so its heap block stays where it
        // is while that frame is current. Until the next call or return
        // below (after which it is reloaded from the new current frame),
        // only hot ops run, which neither push nor pop frames nor replace
        // a frame's `code`; and `Vm::run`, which gets this frame's `ip`
        // back with `SWITCHED`, reloads the op array from the frame itself.
        let mut c: &Code = unsafe { &*code };
        let mut ops: &[Op] = &c.ops;
        let mut lits: &[Value] = &c.literals;
        // (A frame entered by a call or return here whose op array has no
        // tape yet, and is not worth one yet, runs as an unusable one.)
        let can = fresh || usable(f, c);
        fresh = false;
        if can && !c.tape.ready(c) {
            // An op array not worth a tape yet: `Vm::run` runs it op by op,
            // counting them ([`Tape::ready`]); `run_steps` below would run
            // its loops without a count.
            flush(vm, &mut prep);
            return (ip | switched, NO_SAFE_POINT);
        }
        let at = if can {
            let tape: &[Inst] = c.tape.get(c);
            debug_assert_eq!(tape.len(), ops.len() + 1);
            let mut tbase = tape.as_ptr();
            // The trace JIT's tables for this tape (see [`jit`]): `take_jump!`
            // counts hot back edges through them and may run or compile a
            // trace. Built once per frame entry (two relaxed loads off the
            // op array); dead when the JIT is off or this tape's tracing
            // was killed.
            let jctx = jit::JitCtx::maybe_for_tape(&c.tape, tape);
            // SAFETY: `ip` is an op index of this op array (`Vm::run`'s, a
            // frame's stored resume point, or what a hot op continued at),
            // at most `ops.len()`: inside the tape, whose last element is
            // the sentinel.
            let mut p = unsafe { tbase.add(ip.min(ops.len())) };
            // The current frame by raw pointer: the call instructions need
            // the VM (the frame stack), and the frame is looked up again
            // after each of them.
            let mut fp: *mut Frame = f;
            loop {
                // SAFETY: `fp` is the current frame (`vm.frames`' last
                // live one), derived after the last use of the VM.
                let f = unsafe { &mut *fp };
                // The slot vectors are read again after every hot op run
                // out of the core (none of them resizes one, but none is
                // bound not to replace its buffer).
                let st = St {
                    cvs: f.slots.cvs_mut().as_mut_ptr().cast(),
                    tmps: f.slots.tmps_mut().as_mut_ptr().cast(),
                    lits: lits.as_ptr().cast(),
                    f: std::ptr::from_mut(f),
                };
                // The place rows reach the VM through `CORE_VM`
                // ([`place_row`]): named before each entry.
                let core_vm = std::ptr::from_mut(vm);
                CORE_VM.with(|c| c.set(core_vm));
                // SAFETY: the frame is `usable` for this tape (tested
                // above; a hot op that attaches a symbol table sends the
                // frame back through that test below), and `p` points into
                // the tape.  The `JIT` parameter picks the instantation:
                // with a dead (or absent) context the back-edge hook is
                // compiled out of the loop entirely.
                let out = match &jctx {
                    Some(j) => {
                        // For the rows of a compiled loop that read through
                        // the global scope (`jit::JitCtx::set_vm`).
                        j.set_vm(std::ptr::from_mut(vm));
                        // SAFETY: as above; `j` is this tape's live context.
                        unsafe { run_core::<true>(st, std::ptr::from_ref(j), p) }
                    }
                    // SAFETY: as above; no context, so no back-edge hook.
                    None => unsafe { run_core::<false>(st, std::ptr::null(), p) },
                };
                // The core stopped inside a callee it entered
                // (`light_enter`): its real frame, taken up from where it
                // stopped, as after a light call `light_run` could not
                // finish.
                let lex = LIGHT.with(std::cell::Cell::get);
                if php_runtime::hint::unexpected(!lex.is_null()) {
                    LIGHT.with(|c| c.set(std::ptr::null_mut()));
                    // SAFETY: the light frame's block; its plan lives
                    // until it is made real.
                    let lplan: &calls::Plan = unsafe { &*(*lex).func.cast() };
                    let (_, ltape, _, _, _) = lplan.leaf_parts();
                    // SAFETY: both point into the callee's tape.
                    #[allow(clippy::cast_sign_loss)]
                    let lat = unsafe { out.ip.offset_from(ltape) } as usize;
                    // SAFETY: the light frame's block and plan, as
                    // `light_run` passes them.
                    unsafe {
                        calls::light_materialize(
                            vm,
                            lplan,
                            crate::vm_stack::ExecuteData::var_num(lex, 0),
                            lat,
                            lex,
                        );
                    }
                    fresh = true;
                    switched = SWITCHED;
                    if php_runtime::hint::unexpected(due()) {
                        return (0, LEFT);
                    }
                    reload = true;
                    continue 'frames;
                }
                // SAFETY: both point into the tape.
                #[allow(clippy::cast_sign_loss)]
                let at = unsafe { out.ip.offset_from(tbase) } as usize;
                let next = match out.why {
                    WHY_CALL => {
                        // SAFETY: `out.ip` points into the tape (the
                        // instruction that stopped the core).
                        // A call site with a plan: the whole call, from
                        // its init to the callee's first op.
                        // (`call_plain` looks the site's plan up itself and
                        // declines, having changed nothing, when it has
                        // none: no test of the plan beforehand, which
                        // borrowed the site's slot a second time on every
                        // planned call.)
                        // SAFETY: `out.ip` points into the tape.
                        let site = unsafe { (*out.ip).p };
                        let planned = unsafe { (*out.ip).k } == calls::CALL_PLAN
                            && prep.is_none()
                            && calls::call_plain(vm, c, at, site);
                        // The callee's tape taken up right here, without a
                        // round through the frame loop (`ZEND_VM_ENTER`):
                        // only from a tape without the JIT's back-edge
                        // hook, into one without it.
                        if planned && jctx.is_none() {
                            switched = SWITCHED;
                            // SAFETY: the callee's frame (or the caller's,
                            // after a light call) is current, made so by
                            // the call (`FRESH`).
                            if let Some((nc, nf, nb, np)) = unsafe { take_up::<UP_FRESH>(vm) } {
                                code = nc;
                                // SAFETY: held by the frame `nf`.
                                c = unsafe { &*nc };
                                ops = &c.ops;
                                lits = &c.literals;
                                tbase = nb;
                                fp = nf;
                                p = np;
                                continue;
                            }
                        }
                        let next = if planned {
                            ENTERED
                        } else {
                            // SAFETY: as above.
                            run_call(vm, &mut prep, c, ops, lits, at, unsafe { &*out.ip })
                        };
                        if next == ENTERED {
                            // The call was entered: the tape goes on in the
                            // callee's frame, as after an entered `DoCall`
                            // below (sized for its code, no symbol table).
                            fresh = true;
                            switched = SWITCHED;
                            if php_runtime::hint::unexpected(due()) {
                                return (0, LEFT);
                            }
                            reload = true;
                            continue 'frames;
                        }
                        let Some(f) = vm.frames.last_mut() else {
                            flush(vm, &mut prep);
                            return (0, NO_SAFE_POINT);
                        };
                        fp = f;
                        if next & (CALLED | CALL_THREW) == 0 || next == DECLINED {
                            next
                        } else if next & CALL_THREW != 0 {
                            // As after the `DoCall` arm's call below.
                            return ((next & !CALL_THREW) | switched, hot::THREW);
                        } else {
                            // The builtin call was made: the safe point
                            // after its `DoCall`, as the arm below; then
                            // the op after it (the loop looks at the frame
                            // afresh: the handler may have attached its
                            // symbol table).
                            let d = next & !CALLED;
                            if php_runtime::hint::unexpected(due()) {
                                return ((d + 1) | switched, d);
                            }
                            d + 1
                        }
                    }
                    WHY_VM => {
                        // The interrupt check after a frameless call's
                        // handler is a safe point: a call being prepared
                        // becomes the pending call first. (The reads run
                        // no user code and leave the frame stack alone.)
                        if matches!(ops.get(at), Some(Op::FramelessICall(_))) {
                            flush(vm, &mut prep);
                        }
                        // A bind's row carries its operands: made without
                        // the op's decode and `run_vm_op`'s dispatch.
                        // SAFETY: `out.ip` points into the tape.
                        let vinst = unsafe { &*out.ip };
                        let next = match vinst.op {
                            TOp::BindGlobalV => bind_global_row(vm, vinst, at),
                            TOp::BindStaticV => bind_static_row(vm, vinst),
                            TOp::EchoV => echo_row(vm, vinst, at),
                            _ => run_vm_op(vm, ops, at),
                        };
                        let Some(f) = vm.frames.last_mut() else {
                            flush(vm, &mut prep);
                            return (0, NO_SAFE_POINT);
                        };
                        fp = f;
                        if next != DECLINED && next & CALL_THREW != 0 {
                            // As after a builtin's call that threw.
                            return ((next & !CALL_THREW) | switched, hot::THREW);
                        }
                        next
                    }
                    WHY_EXT => {
                        // An argument the generic `Send` passes goes to the
                        // newest pending call: the prepared one becomes it.
                        if prep.is_some() && matches!(ops.get(at), Some(Op::Send { .. })) {
                            flush(vm, &mut prep);
                        }
                        // SAFETY: `fp` is current (`flush` only changed
                        // the frame's pending calls).
                        hot::step_ext(unsafe { &mut *fp }, ops, lits, at)
                    }
                    // A declined instruction: the op's old fast path, by
                    // the shortest route (a family op is not one of
                    // `hot::step`'s own arms; `ext`, worked out by
                    // `lower`).
                    // SAFETY: `out.ip` points into the tape (as above).
                    WHY_STEP if unsafe { (*out.ip).ext } => hot::step_ext(f, ops, lits, at),
                    WHY_STEP => step_slow(f, ops, lits, at),
                    // The base frame of the nested execution
                    // `Vm::run_base_on_tape` runs (a callback native code
                    // called) ends the execution here: the return below
                    // would decline it (`placed`) and the `Return` arm
                    // after the loop would repeat it as the base's.
                    WHY_EXIT
                        if f.plain()
                            && prep.is_none()
                            && vm.tape_base == base + 1
                            && vm.frames.len() == base + 1
                            && matches!(ops.get(at), Some(Op::Return { .. })) =>
                    {
                        let Some(&Op::Return { val }) = ops.get(at) else {
                            break at;
                        };
                        if vm.return_plain::<true>(val, base, at + 1) {
                            return (0, hot::BASE_RETURNED);
                        }
                        ret_declined = true;
                        break at;
                    }
                    // `ZEND_RETURN` of a plain call's frame into a caller
                    // on a tape without the JIT's back-edge hook: the
                    // caller's tape taken up right here (`ZEND_VM_LEAVE`).
                    WHY_EXIT
                        if jctx.is_none()
                            && f.plain()
                            && prep.is_none()
                            && matches!(ops.get(at), Some(Op::Return { .. })) =>
                    {
                        let Some(&Op::Return { val }) = ops.get(at) else {
                            break at;
                        };
                        // (Read before the release clears it: whether the
                        // caller made this call from its tape.)
                        let taped = f.caller_taped();
                        if !vm.return_plain::<false>(val, base, at + 1) {
                            ret_declined = true;
                            break at;
                        }
                        switched = SWITCHED;
                        // SAFETY: the caller's frame is current; with
                        // `taped`, it made the call just returned from, from
                        // its tape (`call_info::CALLER_TAPED`, set by the
                        // planned call alone).
                        let up = if taped {
                            unsafe { take_up::<UP_LEAVE>(vm) }
                        } else {
                            unsafe { take_up::<UP_RETURN>(vm) }
                        };
                        if let Some((nc, nf, nb, np)) = up {
                            code = nc;
                            // SAFETY: held by the frame `nf`.
                            c = unsafe { &*nc };
                            ops = &c.ops;
                            lits = &c.literals;
                            tbase = nb;
                            fp = nf;
                            p = np;
                            continue;
                        }
                        if php_runtime::hint::unexpected(due()) {
                            return (0, LEFT);
                        }
                        reload = true;
                        continue 'frames;
                    }
                    // `ZEND_DO_FCALL` of the frame's newest pending call, none
                    // being prepared (a call `InitFCall` & co. started as the
                    // generic pending call: `calls::generic_row`), made right
                    // here as php-src's handler specialised on the callee
                    // makes it.
                    WHY_EXIT
                        if prep.is_none() && matches!(ops.get(at), Some(Op::DoCall { .. })) =>
                    {
                        let Some(&Op::DoCall { dst }) = ops.get(at) else {
                            break at;
                        };
                        if pending_builtin(vm) {
                            // `ZEND_DO_ICALL` (or `ZEND_FRAMELESS_ICALL_n`):
                            // the handler runs here (`Vm::op_do_call`, the
                            // resume point stored first: `SAVE_OPLINE()`),
                            // and the tape goes on after the call, as after a
                            // builtin's call `run_call` made (the frame is
                            // looked at afresh below: the handler may have
                            // attached its symbol table).
                            if let Some(f) = vm.frames.last_mut() {
                                f.set_ip(at + 1);
                            }
                            match vm.op_do_call(dst) {
                                Ok(false) => {}
                                // (A user frame pushed after all: as after
                                // the `DoCall` arm's call below.)
                                Ok(true) => {
                                    std::hint::cold_path();
                                    switched = SWITCHED;
                                    if php_runtime::hint::unexpected(due()) {
                                        return (0, LEFT);
                                    }
                                    reload = true;
                                    continue 'frames;
                                }
                                Err(t) => {
                                    keep_throw(vm, t);
                                    return (at | switched, hot::THREW);
                                }
                            }
                            let Some(f) = vm.frames.last_mut() else {
                                return (0, NO_SAFE_POINT);
                            };
                            fp = f;
                            at + 1
                        } else {
                            // `ZEND_DO_UCALL`: the callee's frame pushed
                            // (`Vm::push_simple_ucall`) and, from a tape
                            // without the JIT's back-edge hook into one
                            // without it, its tape taken up right here
                            // (`ZEND_VM_ENTER`), as a planned call's.
                            if !vm.push_simple_ucall(dst, at + 1) {
                                call_declined = true;
                                break at;
                            }
                            switched = SWITCHED;
                            if jctx.is_none() {
                                // SAFETY: the callee's frame, just pushed
                                // (sized for its code, no symbol table: the
                                // `fresh` below), is current.
                                if let Some((nc, nf, nb, np)) = unsafe { take_up::<UP_FRESH>(vm) } {
                                    code = nc;
                                    // SAFETY: held by the frame `nf`.
                                    c = unsafe { &*nc };
                                    ops = &c.ops;
                                    lits = &c.literals;
                                    tbase = nb;
                                    fp = nf;
                                    p = np;
                                    continue;
                                }
                            }
                            if php_runtime::hint::unexpected(due()) {
                                return (0, LEFT);
                            }
                            // As after the `DoCall` arm's call below: the
                            // callee's frame is sized for its code, with no
                            // symbol table.
                            fresh = true;
                            reload = true;
                            continue 'frames;
                        }
                    }
                    WHY_POLL => {
                        flush(vm, &mut prep);
                        // SAFETY: as above.
                        #[allow(clippy::cast_sign_loss)]
                        let last = unsafe { out.at.offset_from(tbase) } as usize;
                        return (at | switched, last);
                    }
                    _ => break at,
                };
                let next = if next == DECLINED {
                    // A dimension of an `ArrayAccess` object (`$obj[$k] = $v`,
                    // `$obj[$k]`), `$a += $b` of arrays: run here, with the VM
                    // at hand, rather than leaving the tape for one op of
                    // `Vm::run` (`declined_vm_step`).
                    let alt = declined_vm_step(vm, &mut prep, ops, at);
                    if alt == DECLINED {
                        break at;
                    }
                    let Some(f) = vm.frames.last_mut() else {
                        return (0, NO_SAFE_POINT);
                    };
                    fp = f;
                    if alt & CALL_THREW != 0 {
                        return ((alt & !CALL_THREW) | switched, hot::THREW);
                    }
                    alt
                } else {
                    next
                };
                if php_runtime::hint::unexpected(due()) {
                    flush(vm, &mut prep);
                    return (next | switched, at);
                }
                // SAFETY: as above; `fp` is current.
                if php_runtime::hint::unexpected(unsafe { (*fp).symtab_attached() }) {
                    // The op attached a symbol table: the frame leaves the
                    // tape.
                    flush(vm, &mut prep);
                    ip = next;
                    continue 'frames;
                }
                // SAFETY: a hot op continues at an op index of this op
                // array (the next op or a jump target).
                p = unsafe { tbase.add(next.min(ops.len())) };
            }
        } else {
            let (next, last) = hot::run_steps(f, ops, lits, ip);
            if last != NO_SAFE_POINT {
                flush(vm, &mut prep);
                return (next | switched, last);
            }
            next
        };
        // `ZEND_DO_UCALL` / `ZEND_RETURN` of a plain user function: the
        // prepared call entered directly (`calls::enter`), or the fast
        // arms of `Vm::run`, which store `at + 1` as the frame's resume
        // point (`SAVE_OPLINE`).
        let changed = match ops.get(at) {
            Some(&Op::DoCall { dst }) => {
                fresh = true;
                match prep.take() {
                    // `ZEND_DO_ICALL` of the prepared builtin call: the
                    // handler runs here, and the caller goes on after the
                    // call, looked at afresh (the handler may have attached
                    // its symbol table), with the safe point after the call
                    // when it is due, as after `Vm::run`'s generic `DoCall`.
                    // Tested before `enter`, which would only hand the call
                    // back: called for builtins too, it was taken out of
                    // line and cost each builtin call ~75 instructions.
                    Some(call) if call.is_native() => {
                        fresh = false;
                        match calls::call_native(vm, call, dst, at + 1) {
                            Ok(Ok(())) => {
                                if php_runtime::hint::unexpected(due()) {
                                    return ((at + 1) | switched, at);
                                }
                                ip = at + 1;
                                continue 'frames;
                            }
                            Ok(Err(t)) => {
                                keep_throw(vm, t);
                                return (at | switched, hot::THREW);
                            }
                            Err(call) => {
                                calls::materialize(vm, call);
                                false
                            }
                        }
                    }
                    // A function compiled whole: the call is made in
                    // machine code and is done, as the builtin's above.
                    Some(call) if calls::compiled(vm, &call, dst) => {
                        fresh = false;
                        if php_runtime::hint::unexpected(due()) {
                            return ((at + 1) | switched, at);
                        }
                        ip = at + 1;
                        continue 'frames;
                    }
                    Some(call) => match calls::enter(vm, call, dst, at + 1) {
                        Ok(()) => true,
                        Err(call) => {
                            calls::materialize(vm, call);
                            vm.push_simple_ucall(dst, at + 1)
                        }
                    },
                    // The pending call the generic path made (a frame the
                    // tape could not run on; or a user call whose push the
                    // loop's `DoCall` arm just saw decline, which then
                    // leaves for `Vm::run`'s generic `DoCall`).
                    None => {
                        let tried = std::mem::take(&mut call_declined);
                        if pending_builtin(vm) {
                            // `ZEND_DO_ICALL` / `ZEND_FRAMELESS_ICALL_n` of a
                            // builtin the generic call path made pending
                            // (a method of a builtin class, a function its
                            // `InitFCall` left pending): run here as
                            // `Vm::run`'s generic `DoCall` arm runs it,
                            // instead of a way out to `Vm::run` and back.
                            fresh = false;
                            if let Some(f) = vm.frames.last_mut() {
                                f.set_ip(at + 1);
                            }
                            match vm.op_do_call(dst) {
                                Ok(false) => {
                                    if php_runtime::hint::unexpected(due()) {
                                        return ((at + 1) | switched, at);
                                    }
                                    ip = at + 1;
                                    continue 'frames;
                                }
                                Ok(true) => true,
                                Err(t) => {
                                    keep_throw(vm, t);
                                    return (at | switched, hot::THREW);
                                }
                            }
                        } else {
                            !tried && vm.push_simple_ucall(dst, at + 1)
                        }
                    }
                }
            }
            Some(&Op::Return { val }) => {
                flush(vm, &mut prep);
                fresh = false;
                // (The mark is tested here: a frame without it pays no
                // call for the attempt.)
                let plain = vm.frames.last().is_some_and(super::super::vm::Frame::plain);
                // (Declined in the loop just now: not tried again.)
                let tried = std::mem::take(&mut ret_declined);
                (plain && !tried && vm.return_plain::<false>(val, base, at + 1)) || {
                    // The base frame of the nested execution
                    // `Vm::run_base_on_tape` runs: it ends here.
                    if plain
                        && vm.tape_base == base + 1
                        && vm.return_plain::<true>(val, base, at + 1)
                    {
                        return (0, hot::BASE_RETURNED);
                    }
                    vm.return_simple(val, base, at + 1).is_some()
                }
            }
            _ => false,
        };
        if !changed {
            flush(vm, &mut prep);
            return (at | switched, NO_SAFE_POINT);
        }
        // The frame's op array may be freed with it: `ops`, `lits` and
        // the op are not read again before they are reloaded above.
        switched = SWITCHED;
        if php_runtime::hint::unexpected(due()) {
            return (0, LEFT);
        }
        // `LOAD_OPLINE()` of the new current frame, as `Vm::run` does: at
        // the top of the loop.
        reload = true;
    }
}

/// The throw of a call [`run_tape`] made, kept for `Vm::run` to raise
/// (with [`hot::THREW`]): out of line, with the release of the slot's old
/// value, off the loop's code (`ZEND_COLD`, as C's exception paths).
#[cold]
#[inline(never)]
fn keep_throw(vm: &mut Vm, t: crate::vm::Throw) {
    vm.tape_throw = Some(t);
}

/// [`take_up`] of a frame a call just made current.
const UP_FRESH: u8 = 0;
/// [`take_up`] of the caller a return just made current, which made the
/// call from its tape (`Frame::caller_taped`).
const UP_LEAVE: u8 = 1;
/// [`take_up`] of the caller a return just made current, of any call.
const UP_RETURN: u8 = 2;

/// The current frame of `vm`, which a call or a return just made current,
/// for [`run_tape`]'s loop to go on in without a round through its frame
/// loop: its op array, the frame, its tape and the instruction at its
/// resume point. `None` when a safe point is due, its tape has the JIT's
/// tables (the loop then needs the back-edge hook) or the frame is not
/// [`usable`].
///
/// `MODE` [`UP_FRESH`]: the frame was just made current by a call
/// (`ZEND_VM_ENTER`): pushed for the callee, sized for its code with no
/// symbol table, or the caller after a light call, which ran on the tape
/// before it and which a leaf callee cannot change; [`usable`] holds
/// without its three tests, as for the frame loop's `fresh`.
///
/// [`UP_LEAVE`]: a return (`ZEND_VM_LEAVE`) made current the caller of a
/// call made from its tape (`call_info::CALLER_TAPED`): its op array was
/// lowered and this thread's tape state prepared then, and its slots fit
/// its code; none of that changes while the caller is live below its
/// callee (a live frame's slots are not refitted, a tape's state is never
/// undone), so only what a callee can change is tested: a symbol table
/// attached to the caller (the global scope's, by `$GLOBALS`), and the
/// JIT's tables, which a call made from the hooked core does not rule out.
///
/// [`UP_RETURN`]: a return made current the caller of any call, which
/// takes all the tests.
///
/// # Safety
/// The op array returned is held by the frame; it is valid while the frame
/// stays current, as `run_tape`'s `code` is. With [`UP_LEAVE`], the
/// current frame made the call the return just returned from, from its
/// tape (as above).
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // three times in `run_tape`, a few loads
unsafe fn take_up<const MODE: u8>(
    vm: &mut Vm,
) -> Option<(*const Code, *mut Frame, *const Inst, *const Inst)> {
    if php_runtime::hint::unexpected(due()) {
        std::hint::cold_path();
        return None;
    }
    let f = vm.frames.last_mut()?;
    let code = std::rc::Rc::as_ptr(f.code());
    // SAFETY: held by the frame.
    let c: &Code = unsafe { &*code };
    let tape = c.lowered.get()?;
    // This thread's tape state exists once it ran the tape here.
    if MODE == UP_LEAVE {
        debug_assert!(
            c.tape.prepared.get().is_some(),
            "a taped caller's tape is prepared"
        );
        debug_assert!(
            f.slots.cvs().len() >= c.cv_names.len() && f.slots.tmps().len() >= c.num_tmps as usize,
            "a taped caller's slots fit its code"
        );
    } else {
        c.tape.prepared.get()?;
    }
    debug_assert!(
        MODE != UP_FRESH || usable(f, c),
        "a frame a call made current is usable"
    );
    let unusable = match MODE {
        UP_FRESH => false,
        UP_LEAVE => f.symtab_attached(),
        _ => !usable(f, c),
    };
    if !c
        .tape
        .jit_cnt
        .load(std::sync::atomic::Ordering::Relaxed)
        .is_null()
        || unusable
    {
        std::hint::cold_path();
        return None;
    }
    let base = tape.as_ptr();
    // SAFETY: a resume point is an op index of the op array, at most the
    // index of the tape's sentinel.
    let p = unsafe { base.add(f.ip().min(c.ops.len())) };
    Some((code, std::ptr::from_mut(f), base, p))
}

thread_local! {
    /// The block of the leaf callee the core loop entered and has not
    /// returned from ([`light_enter`]), null when none: set on entry,
    /// cleared at its return; still set when the core stops inside it,
    /// for [`run_tape`] to make its real frame (`calls::light_materialize`).
    /// Its header holds what the return needs, where C keeps it: `func`
    /// the call's plan, `opline` the caller's op after the call,
    /// `prev_execute_data` the caller's block.
    static LIGHT: std::cell::Cell<*mut crate::vm_stack::ExecuteData> =
        const { std::cell::Cell::new(std::ptr::null_mut()) };
}

/// `ZEND_INIT_FCALL`, the `ZEND_SEND_*`s and `ZEND_DO_UCALL` of a planned
/// call of a leaf function (`calls::light_settle`), in the core loop as
/// `execute_ex` runs them: the callee's block pushed on the VM stack
/// (`zend_vm_stack_push_call_frame`), the arguments written into it
/// (`calls::light_call`), and the loop switched to the callee's slots and
/// tape (`ZEND_VM_ENTER`); the caller's bases and resume point kept for
/// the return ([`light_leave`]). `None`, nothing changed, when the call is
/// not one for this (the plan unsettled, an interrupt due, an observer).
///
/// # Safety
/// `st` is the current frame's; `ip`/`inst` its `INIT` instruction.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // the call's straight path
#[allow(clippy::cast_ptr_alignment)] // the slot bases are 16-byte slots
unsafe fn light_enter(st: St, ip: *const Inst, inst: &Inst) -> Option<(St, *const Inst)> {
    if php_runtime::hint::unexpected(
        due() || jit::OBSERVER_ON.load(std::sync::atomic::Ordering::Relaxed),
    ) {
        return None;
    }
    let caller = st.f;
    let stack = crate::vm_stack::current();
    // Only on top of the caller's own block: not while a prepared call's
    // block is pushed above it (`run_tape` holds the call, whose pooled
    // frame the callee's real frame would need if it stopped,
    // `calls::light_materialize`), nor from a frame off the VM stack (a
    // generator's).
    // SAFETY: `caller` is the current frame; its temporaries end its
    // block; the current stack is live.
    if unsafe {
        let ntmp = (*caller).slots.tmps().len();
        st.tmps.cast::<Value>().add(ntmp) != (*stack).top()
    } {
        return None;
    }
    // SAFETY: `st.f` is the current frame; its code holds the plan.
    let code: &crate::opcode::Code = unsafe { (*caller).code() };
    // SAFETY: no request ends and no unit is taken up before the return.
    let plan = unsafe { calls::site_plan(code, inst.p) }?;
    if plan.leaf_state() != 1 {
        // Settled by the general path (`calls::call_plain`) first.
        return None;
    }
    let (_, ltape, llits, ncv, ntmp) = plan.leaf_parts();
    // SAFETY: the current stack is live; the block has `ncv + ntmp` slots.
    let ex = unsafe {
        (*stack).push_call_frame(
            crate::vm_stack::CALL_FRAME_SLOT + ncv as usize + ntmp as usize,
            crate::vm_stack::call_info::NESTED,
            std::ptr::null(),
            u32::from(plan.arg_count()),
            0,
        )
    };
    // SAFETY: as above.
    let slots: *mut Value = unsafe { crate::vm_stack::ExecuteData::var_num(ex, 0) };
    // SAFETY: the slots are the block's; the bases are the current
    // frame's.
    if !unsafe {
        calls::light_send(
            caller,
            st.cvs.cast(),
            st.tmps.cast(),
            st.lits.cast(),
            plan,
            slots,
        )
    } {
        std::hint::cold_path();
        // SAFETY: `ex` is the top frame, pushed above.
        unsafe { (*stack).free_call_frame(ex) };
        return None;
    }
    // The caller's resume point (`light_materialize`, backtraces).
    // SAFETY: the current frame.
    unsafe { (*caller).set_ip(plan.done()) };
    // SAFETY: the header of the block pushed above.
    unsafe {
        (*ex).func = std::ptr::from_ref(plan).cast();
        // The caller's op after the call (php-src keeps it in the caller's
        // `EX(opline)`; the caller's block is `prev_execute_data`).
        (*ex).opline = ip.add(plan.resume_offset()).cast();
        (*ex).prev_execute_data = st.cvs.sub(size_of::<crate::vm_stack::ExecuteData>()).cast();
    }
    LIGHT.with(|l| l.set(ex));
    let nst = St {
        cvs: slots.cast(),
        // SAFETY: within the block (`ncv + ntmp` slots).
        tmps: unsafe { slots.add(ncv as usize) }.cast(),
        lits: llits,
        f: caller,
    };
    // SAFETY: the callee's tape, from its first op.
    Some((nst, unsafe { ltape.add(plan.first_op()) }))
}

/// `ZEND_RETURN` of a callee [`light_enter`] entered: the result written
/// to the caller (`calls::light_return`), the block freed
/// (`zend_vm_stack_free_call_frame`), and the loop back on the caller's
/// slots at its op after the call (`zend_leave_helper`). `None` when no
/// such callee runs, or its return is not one this finishes (the core
/// then stops, and [`run_tape`] makes the callee's real frame).
///
/// # Safety
/// `ip` is the `Exit` instruction the core is at.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // the call's straight path
#[allow(clippy::cast_ptr_alignment)] // the slot bases are 16-byte slots
unsafe fn light_leave(st: St, ip: *const Inst) -> Option<(St, *const Inst)> {
    let ex = LIGHT.with(std::cell::Cell::get);
    if ex.is_null() {
        return None;
    }
    // SAFETY: `ip` is the instruction the core is at (a `Return`'s exit,
    // tested by the caller).
    let inst = unsafe { &*ip };
    // SAFETY: the callee's block; its plan lives while it runs
    // (`light_enter`).
    let plan: &calls::Plan = unsafe { &*(*ex).func.cast() };
    let caller = st.f;
    // SAFETY: the block's slots.
    let slots = unsafe { crate::vm_stack::ExecuteData::var_num(ex, 0) };
    // The caller's bases, as `run_tape` takes them from its frame.
    // SAFETY: `caller` is the frame the callee was entered from.
    let f = unsafe { &mut *caller };
    let ctmps: *mut Value = f.slots.tmps_mut().as_mut_ptr();
    // SAFETY: the block's slots and the caller's temporaries.
    if !unsafe { calls::light_ret(ctmps, plan, slots, inst.e, inst.a) } {
        return None;
    }
    // SAFETY: the header `light_enter` wrote.
    let (resume, prev) = unsafe { ((*ex).opline.cast::<Inst>(), (*ex).prev_execute_data) };
    // SAFETY: `ex` is the current stack's top frame (a leaf pushes none).
    unsafe { (*crate::vm_stack::current()).free_call_frame(ex) };
    LIGHT.with(|c| c.set(std::ptr::null_mut()));
    let nst = St {
        // SAFETY: `prev` is `st.cvs` less a header (`light_enter`).
        cvs: unsafe {
            prev.cast::<u8>()
                .add(size_of::<crate::vm_stack::ExecuteData>())
        },
        tmps: ctmps.cast(),
        lits: f.code().literals.as_ptr().cast(),
        f: caller,
    };
    Some((nst, resume))
}

/// [`light_run`]: no light frame was made (nothing changed).
pub(super) const LIGHT_NONE: usize = usize::MAX;
/// [`light_run`]: the light frame became the real frame on top, which the
/// frame loop takes up from its resume point.
const LIGHT_FRAME: usize = usize::MAX - 1;

/// The planned call `plan` of a site of `code` (the current frame's) made on
/// a light frame (`calls::light_call`) and run to its return on a core of
/// its own, which takes the callee's slots at fixed offsets of the VM's
/// light slot block: no frame is readied, pushed, released or popped.
/// Returns the caller's op after the call (its resume point, stored),
/// [`LIGHT_FRAME`] when the callee stopped at something a light frame
/// cannot run and its real frame was made (`calls::light_materialize`),
/// or [`LIGHT_NONE`] when the call is not one for a light frame.
///
/// Called by `calls::call_plain`, which reports the call as entered: the
/// tape then takes up the current frame (the caller, at its stored resume
/// point after the call, or the real frame made). Out of line, with its own
/// copy of [`run_core`]: [`run_tape`] is not changed at all (a test of the
/// light call in its loop cost every other planned call ~20 instructions
/// of register shuffling).
///
/// One function from the call to the return, as php-src's
/// `ZEND_INIT_FCALL` .. `ZEND_DO_UCALL` and `ZEND_RETURN`'s
/// `zend_leave_helper` are one straight path through `execute_ex`: the
/// caller's frame is found once, the argument copies
/// (`calls::light_call`) and the return (`calls::light_return`) are inline
/// here, and only making the real frame (`calls::light_materialize`) is
/// out of line. The interrupt test is `ZEND_VM_ENTER`'s
/// `ZEND_VM_INTERRUPT_CHECK`.
///
/// # Safety
/// No light frame is running (they never nest: a leaf makes no call).
#[inline(never)]
unsafe fn light_run(vm: &mut Vm, code: &OpArray, plan: &calls::Plan) -> usize {
    if php_runtime::hint::unexpected(due() || vm.observer.enabled) {
        return LIGHT_NONE;
    }
    let Some(caller) = vm.frames.last_mut() else {
        std::hint::cold_path();
        return LIGHT_NONE;
    };
    // The caller stays the current frame, boxed (its address is stable),
    // until the light frame returns or is made real: the instructions a
    // leaf runs push, pop and move no frame (`leaf_safe`).
    let caller: *mut Frame = caller;
    if plan.leaf_state() != 1 && !calls::light_settle(plan) {
        return LIGHT_NONE;
    }
    // `zend_vm_stack_push_call_frame`: the callee's block (the header, its
    // compiled variables, its temporaries) on the VM stack, the arguments
    // sent straight into it.
    let (_, _, _, ncv0, ntmp0) = plan.leaf_parts();
    let stack = crate::vm_stack::current();
    // SAFETY: the current stack is live; the block has `ncv + ntmp` slots.
    let ex = unsafe {
        (*stack).push_call_frame(
            crate::vm_stack::CALL_FRAME_SLOT + ncv0 as usize + ntmp0 as usize,
            crate::vm_stack::call_info::NESTED,
            std::ptr::null(),
            u32::from(plan.arg_count()),
            0,
        )
    };
    // SAFETY: as above.
    let slots: *mut Value = unsafe { crate::vm_stack::ExecuteData::var_num(ex, 0) };
    // SAFETY: the slots are the block's; `caller` is the current frame,
    // not otherwise borrowed.
    if !unsafe { calls::light_call(&mut *caller, code, plan, slots) } {
        // SAFETY: `ex` is the top frame, pushed above.
        unsafe { (*stack).free_call_frame(ex) };
        return LIGHT_NONE;
    }
    let (lcode, ltape, lits, ncv, _) = plan.leaf_parts();
    let st = St {
        cvs: slots.cast(),
        // SAFETY: within the light slots (`ncv + ntmp` fit).
        tmps: unsafe { slots.add(ncv as usize) }.cast(),
        lits,
        // (Not read by the instructions a leaf has: `leaf_safe`.)
        f: caller,
    };
    // SAFETY: the callee's tape, from its first op; the light slots are
    // sized for its code.
    let out = unsafe { run_core::<false>(st, std::ptr::null(), ltape.add(plan.first_op())) };
    // SAFETY: both point into the callee's tape.
    #[allow(clippy::cast_sign_loss)]
    let at = unsafe { out.ip.offset_from(ltape) } as usize;
    if out.why == WHY_EXIT {
        // SAFETY: the callee's op array, held by its function.
        let lc: &OpArray = unsafe { &*lcode };
        if let Some(&Op::Return { val }) = lc.ops.get(at) {
            // SAFETY: the light frame's slots; `caller` as above (the core
            // holds no reference to it any more).
            if unsafe { calls::light_return(&mut *caller, plan, slots, val) } {
                // `zend_vm_stack_free_call_frame`.
                // SAFETY: `ex` is the top frame, pushed above.
                unsafe { (*stack).free_call_frame(ex) };
                return plan.done();
            }
        }
    }
    // SAFETY: as above.
    unsafe { calls::light_materialize(vm, plan, slots, at, ex) };
    LIGHT_FRAME
}

/// Whether the instruction `inst` of op `op` may run on a light frame
/// (`calls::light_call`): it needs neither the frame (`St::f`) nor the VM,
/// and runs no user code: the numeric core instructions, jumps, and the
/// return.
pub(super) fn leaf_safe(inst: &Inst, op: &Op) -> bool {
    match inst.op {
        TOp::Exit => matches!(op, Op::Return { .. }),
        TOp::Jmp
        | TOp::JmpZT
        | TOp::JmpNzT
        | TOp::IncC
        | TOp::DecC
        | TOp::PreIncT
        | TOp::PreDecT
        | TOp::PostIncT
        | TOp::PostDecT => true,
        o => o.jit_meta().is_some(),
    }
}

/// Whether the current frame's newest pending call is of a builtin.
#[inline]
fn pending_builtin(vm: &Vm) -> bool {
    vm.frames
        .last()
        .and_then(|f| f.calls().last())
        .is_some_and(|c| matches!(c.func, crate::func::Func::Builtin(_)))
}

/// Turns a prepared call back into the generic pending call
/// ([`calls::materialize`]).
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // a test on every way out of the loop
fn flush(vm: &mut Vm, prep: &mut Option<calls::Prepared>) {
    // Tested first: `take` would store `None` back on every way out.
    if prep.is_some() {
        flush_cold(vm, prep);
    }
}

/// [`flush`] of a prepared call, out of line.
#[cold]
#[inline(never)]
fn flush_cold(vm: &mut Vm, prep: &mut Option<calls::Prepared>) {
    if let Some(call) = prep.take() {
        calls::materialize(vm, call);
    }
}

/// Runs the call instruction at `at` ([`WHY_CALL`]) with the VM:
/// `InitFCall` prepares the call ([`calls::prepare`]), `Send` writes into
/// the prepared call ([`calls::send`]); when they do not apply (the call
/// is first turned back into a pending call), the op's generic fast path
/// (`hot::step_ext`: `init_fcall_in`, `send_in`). Returns where execution
/// continues, or [`DECLINED`].
#[inline(never)]
#[allow(clippy::too_many_lines)] // one arm per call op
fn run_call(
    vm: &mut Vm,
    prep: &mut Option<calls::Prepared>,
    code: &Code,
    ops: &[Op],
    lits: &[Value],
    at: usize,
    inst: &Inst,
) -> usize {
    // A generic call's row whose fast path the core loop ran and saw
    // decline (`calls::generic_row`: a run-time cache miss, an argument
    // by reference, ...): the generic op, as after `hot::step_ext`'s
    // decline, without running that fast path again.
    if inst.k == calls::CALL_GENERIC {
        std::hint::cold_path();
        return DECLINED;
    }
    match ops.get(at) {
        Some(&Op::InitFCall {
            name,
            fallback: Some(_),
            ..
        }) => {
            flush(vm, prep);
            // A site that may get a call plan (a namespaced user function):
            // worked out once its cache is filled.
            if inst.k == calls::CALL_PLAN && calls::plan_missing(code, inst.p) {
                calls::plan_build_fcall(code, at, inst.p);
            }
            if let Some(call) = calls::prepare_ns(vm, name, lits.len() + at + 1) {
                // A leaf builtin with plain arguments: called at once.
                if call.is_native() {
                    if let Some(next) = calls::leaf_now(vm, ops, &call, at, CALLED, CALL_THREW) {
                        return next;
                    }
                }
                return send_and_enter(vm, prep, call, ops, at);
            }
            // `ZEND_INIT_NS_FCALL_BY_NAME` as the pending call
            // (`hot::step_ext`'s arm, without its dispatch).
            let Some(f) = vm.frames.last_mut() else {
                std::hint::cold_path();
                return DECLINED;
            };
            return if crate::call::init_ns_fcall_in(f, name, lits.len() + at + 1) {
                at + 1
            } else {
                DECLINED
            };
        }
        Some(&Op::InitFCall { name, .. }) => {
            flush(vm, prep);
            if inst.k == calls::CALL_PLAN && calls::plan_missing(code, inst.p) {
                calls::plan_build_fcall(code, at, inst.p);
            }
            // `f(<expression>)` of a builtin that needs no handler: nothing
            // to ready; its `Send` makes the call.
            if inst.k == calls::CALL_QUICK {
                if let Some(call) = calls::prepare_quick(vm, name, inst.e, inst.d, at) {
                    *prep = Some(call);
                    return at + 1;
                }
            }
            // A by-reference array function of a variable
            // (`sort($a)`, `array_pop($a)`): done in place, with no call
            // readied (`CALL_IN_PLACE`, set where the tape was built).
            if inst.e == calls::CALL_IN_PLACE {
                if let Some(next) = calls::in_place_now(vm, ops, name, at, CALLED) {
                    return next;
                }
            }
            // A builtin with a direct function, its arguments at hand
            // (`CALL_DIRECT`, set where the tape was built).
            if inst.e == calls::CALL_DIRECT {
                if let Some(next) = calls::direct_now(vm, ops, name, at, CALLED) {
                    return next;
                }
            }
            // A builtin with no shortcut, its arguments at hand: called at
            // once (`calls::generic_now`).
            if let Some(next) = calls::generic_now(vm, ops, name, at, CALLED, CALL_THREW) {
                return next;
            }
            if let Some(call) = calls::prepare(vm, name) {
                if call.is_native() {
                    if let Some(next) = calls::leaf_now(vm, ops, &call, at, CALLED, CALL_THREW) {
                        return next;
                    }
                }
                return send_and_enter(vm, prep, call, ops, at);
            }
            // `ZEND_INIT_FCALL` as the pending call (`hot::step_ext`'s arm,
            // without its dispatch).
            let Some(f) = vm.frames.last_mut() else {
                std::hint::cold_path();
                return DECLINED;
            };
            return if crate::call::init_fcall_in(f, name) {
                at + 1
            } else {
                DECLINED
            };
        }
        Some(&Op::InitMethodCall {
            obj,
            name: Operand::Lit(lit),
        }) => {
            flush(vm, prep);
            // A user method that only returns a property of `$this` or a
            // literal: its value, without the call. Its lookup of the
            // site's method is handed on.
            // (Tried at a site until its first call settles what it
            // calls, then only where that is an accessor.)
            let (site_user, site_accessor) = vm
                .frames
                .last()
                .map_or((false, 1), |f| crate::call::method_site_kind(f.code(), at));
            // A site settled as calling a getter gets a plan too: its call
            // is then the plan's frameless read (`calls::getter_call`).
            if site_accessor == 2 && inst.k == calls::CALL_PLAN && calls::plan_missing(code, inst.p)
            {
                plan_method_site(vm, obj, lit, at, inst.p);
            }
            let resolved = if site_accessor == 1 {
                None
            } else {
                match calls::accessor_now(vm, ops, obj, lit, at, site_accessor == 2) {
                    calls::MethodNow::Done(next) => return next,
                    calls::MethodNow::Resolved(entry) => Some(entry),
                    calls::MethodNow::Unknown => None,
                }
            };
            // A pure builtin method with arguments at hand
            // (`$m->getName()`, `$m->getAttributes(A::class)`): called at
            // once, past its `DoCall`. (Not at a site that calls a user
            // method: the test costs a few instructions, the attempt ~100
            // every call.)
            let user_site = match &resolved {
                Some((func, ..)) => matches!(func, crate::func::Func::User(_)),
                None => site_user,
            };
            if !user_site {
                if let Some(next) = calls::pure_method_now(vm, ops, obj, lit, at) {
                    return next;
                }
            } else if inst.k == calls::CALL_PLAN
                && site_accessor == 1
                && calls::plan_missing(code, inst.p)
            {
                // A site that may get a call plan (a user method that is
                // no accessor): worked out for this object's class.
                plan_method_site(vm, obj, lit, at, inst.p);
            }
            if let Some(call) = calls::prepare_method(vm, obj, lit, at, resolved) {
                return send_and_enter(vm, prep, call, ops, at);
            }
            // Not a hot op: its generic fast path (`Vm::run`'s pre-match
            // arm), else the generic op in `Vm::run`.
            // A miss of a site that sees several classes (a base class's
            // method run for many subclasses): the generic op's body here
            // (`init_dyn_method_call_vm`), which refills the site.
            return if vm.init_method_call_fast(obj, lit, at) {
                at + 1
            } else {
                init_dyn_method_call_vm(vm, obj, Operand::Lit(lit), at)
            };
        }
        // `$obj->$name()` (`calls::lower`): the site's method cache hit,
        // pushed as the pending call; else the generic op in `Vm::run`.
        Some(&Op::InitMethodCall { obj, name }) => {
            flush(vm, prep);
            let Some(f) = vm.frames.last_mut() else {
                std::hint::cold_path();
                return DECLINED;
            };
            return if super::spec::init_dyn_method_call_in(f, obj, name, at) {
                at + 1
            } else {
                init_dyn_method_call_vm(vm, obj, name, at)
            };
        }
        Some(&Op::New {
            class: ClassSpec::Named(lit),
            dst,
            skip,
        }) => {
            flush(vm, prep);
            match calls::new_object(vm, lit, dst, skip) {
                Some(calls::NewDone::Skip(target)) => return target,
                Some(calls::NewDone::Prepared(call)) => {
                    return send_and_enter(vm, prep, call, ops, at);
                }
                Some(calls::NewDone::Pending) => return at + 1,
                // The generic `New` (`hot::step_ext`, then `Vm::run`).
                None => {}
            }
        }
        Some(Op::InitStaticCall { class, name }) => {
            flush(vm, prep);
            // `Class::name()` by the call site's cache; `self::`,
            // `parent::` and `static::` by the op's slot of the method
            // cache. Not a hot op: else the generic op in `Vm::run`.
            // `$c::name()`: a declared class's public static method
            // (`calls::init_dyn_static_call`), pushed as the pending call.
            if let (&ClassSpec::Dyn(c), &Operand::Lit(lit)) = (class, name) {
                return if calls::init_dyn_static_call(vm, c, lit) {
                    at + 1
                } else {
                    DECLINED
                };
            }
            let call = match (class, name) {
                (ClassSpec::Named(_), _) => calls::prepare_static(vm, at),
                (_, &Operand::Lit(lit)) => calls::prepare_relative_static(vm, class, lit, at),
                _ => None,
            };
            // A site that may get a call plan: worked out once its cache
            // holds what this call resolved.
            if call.is_some() && inst.k == calls::CALL_PLAN && calls::plan_missing(code, inst.p) {
                calls::plan_build_static(code, at, inst.p);
            }
            return match call {
                Some(call) => send_and_enter(vm, prep, call, ops, at),
                None => DECLINED,
            };
        }
        Some(&Op::InitDynCall {
            callee: Operand::Cv(cv),
        }) => {
            flush(vm, prep);
            if let Some(call) = calls::prepare_closure(vm, cv) {
                return send_and_enter(vm, prep, call, ops, at);
            }
            // Not a hot op: its generic fast path (`Vm::run`'s pre-match
            // arm), else the generic op in `Vm::run`.
            // `$f()` of a function's name (`calls::init_dyn_call_named`).
            return if vm.init_closure_call_fast(cv) || calls::init_dyn_call_named(vm, cv) {
                at + 1
            } else {
                DECLINED
            };
        }
        // `call_user_func[_array]()` written by name: not hot ops, so a
        // call not prepared here is the generic op's in `Vm::run`.
        Some(&Op::InitUserCall { callee, array }) => {
            flush(vm, prep);
            return init_user_call(vm, prep, callee, array, ops, at);
        }
        Some(&Op::SendUser { src, n }) => {
            if let Some(call) = prep.as_mut() {
                if calls::send_user(vm, call, src, n) {
                    return at + 1;
                }
            }
            flush(vm, prep);
            return DECLINED;
        }
        Some(&Op::SendArray {
            src,
            len: Operand::Unused,
            skip: 0,
        }) => {
            if let Some(call) = prep.as_mut() {
                if calls::send_array(vm, call, src) {
                    return at + 1;
                }
            }
            flush(vm, prep);
            return DECLINED;
        }
        // `call_user_func_array($f, array_slice($args, 0, $n))`, its length
        // computed after the call started.
        Some(&Op::SendArray { src, len, skip }) => {
            if let Some(call) = prep.as_mut() {
                if calls::send_array_slice(vm, call, src, len, skip) {
                    return at + 1;
                }
            }
            flush(vm, prep);
            return DECLINED;
        }
        Some(Op::Send { src }) => {
            if let Some(call) = prep.as_mut() {
                if let Some(id) = call.quick_id() {
                    // The argument and the call at once, past the `DoCall`.
                    if let Some(next) = calls::quick_send(vm, id, src, ops, at) {
                        *prep = None;
                        return next;
                    }
                } else if calls::send(vm, call, src) || calls::send_ref(vm, call, src) {
                    // The call's arguments right after this one, and the
                    // call itself when its `DoCall` follows them, as
                    // `send_and_enter` makes them after the call's start:
                    // without a way out of the core and back for each (an
                    // argument computed by ops of its own, `f($x, $o->p,
                    // $y)`, left the remaining `Send`s and the `DoCall` to
                    // a round trip apiece). Nothing runs in between (a
                    // `Send` moves or copies a value), as from the start.
                    if matches!(ops.get(at + 1), Some(Op::Send { .. } | Op::DoCall { .. })) {
                        if let Some(mut call) = prep.take() {
                            let next = if !matches!(ops.get(at + 1), Some(Op::Send { .. })) {
                                at + 1
                            } else if call.is_native() {
                                calls::send_native_run(vm, &mut call, ops, at + 1)
                            } else {
                                send_following(vm, &mut call, ops, at)
                            };
                            return enter_after_sends(vm, prep, call, ops, next);
                        }
                    }
                    return at + 1;
                }
            }
            flush(vm, prep);
            // `ZEND_SEND_VAL` / `ZEND_SEND_VAR` into the pending call
            // (`hot::step_ext`'s arm, without its dispatch).
            let Some(f) = vm.frames.last_mut() else {
                std::hint::cold_path();
                return DECLINED;
            };
            return if crate::call::send_in(f, src) {
                at + 1
            } else {
                DECLINED
            };
        }
        _ => {}
    }
    let Some(f) = vm.frames.last_mut() else {
        std::hint::cold_path();
        return DECLINED;
    };
    hot::step_ext(f, ops, lits, at)
}

/// Works out the call plan of the method call site at `at` for the class
/// of the object `obj` holds now and the calling scope
/// ([`calls::plan_build_method`]).
#[cold]
#[inline(never)]
fn plan_method_site(vm: &Vm, obj: Operand, lit: u32, at: usize, site: usize) {
    let Some(f) = vm.frames.last() else {
        return;
    };
    let o = match obj {
        Operand::Cv(cv) => f
            .slots
            .cvs()
            .get(cv as usize)
            .and_then(crate::vm::CvSlot::get),
        Operand::Tmp(t) => f.slots.tmps().get(t as usize),
        _ => None,
    };
    let o = match (obj, o.map(Value::kind)) {
        (Operand::Unused, _) => f.this(),
        (_, Some(Kind::Object(o))) => Some(o),
        _ => None,
    };
    let Some(o) = o else {
        return;
    };
    let cls_addr = Rc::as_ptr(crate::object::class_of(o)) as usize;
    let scope_addr = f.scope().map_or(0, |s| Rc::as_ptr(s) as usize);
    calls::plan_build_method(f.code(), at, site, obj, cls_addr, scope_addr, lit);
}

/// `$obj->$name()` (`Op::InitMethodCall` with a variable or temporary
/// name) whose call site's method cache missed: a site whose name changes
/// from call to call (`$this->$method($value)` over a list of options)
/// misses every time it changes. The generic op's body
/// (`Vm::op_init_method_call_op`, which looks the method up in the VM's
/// method cache and refills the site's) runs here, after `SAVE_OPLINE()`,
/// so the call's `Send`s and `DoCall` stay on the tape. Only an object and
/// a string name are taken; anything else (its errors) is `Vm::run`'s
/// (`DECLINED`). `at | CALL_THREW` with `tape_throw` set when the lookup
/// threw (an undefined or inaccessible method).
#[cold]
#[inline(never)]
fn init_dyn_method_call_vm(vm: &mut Vm, obj: Operand, name: Operand, at: usize) -> usize {
    let Some(f) = vm.frames.last() else {
        std::hint::cold_path();
        return DECLINED;
    };
    if f.symtab_attached() {
        std::hint::cold_path();
        return DECLINED;
    }
    let peek = |o: Operand| match o {
        Operand::Cv(cv) => f
            .slots
            .cvs()
            .get(cv as usize)
            .and_then(crate::vm::CvSlot::get),
        Operand::Tmp(t) => f.slots.tmps().get(t as usize),
        _ => None,
    };
    let obj_ok = match obj {
        Operand::Unused => f.this().is_some(),
        o => matches!(peek(o).map(Value::kind), Some(Kind::Object(_))),
    };
    let name_ok = match name {
        Operand::Lit(l) => matches!(
            f.code().literals.get(l as usize).map(Value::kind),
            Some(Kind::Str(_))
        ),
        n => matches!(peek(n).map(Value::kind), Some(Kind::Str(_))),
    };
    if !obj_ok || !name_ok {
        std::hint::cold_path();
        return DECLINED;
    }
    vm.frame_mut().set_ip(at + 1);
    let r = vm
        .method_object(obj)
        .and_then(|o| vm.op_init_method_call_op(o, name));
    match r {
        Ok(()) => at + 1,
        Err(t) => {
            vm.tape_throw = Some(t);
            at | CALL_THREW
        }
    }
}

/// A declined `Op::AssignOpCv` `+=` of two arrays (`Vm::array_union_cv`), or
/// a declined `Op::AssignDimCv` / `Op::FetchDimCv` whose variable holds an
/// object with user `ArrayAccess` methods (`zend_std_write_dimension` /
/// `zend_std_read_dimension`): the method called as `Vm::run`'s arm calls
/// it (`Vm::assign_dim_array_access`, `Vm::fetch_dim_array_access`), after
/// the resume point is saved (`SAVE_OPLINE()`: the method's backtrace and
/// warnings name this line) and a call being prepared became the pending
/// one (the method runs in a nested execution above this frame). Returns
/// the op to go on at, `at | CALL_THREW` with `tape_throw` set when the
/// method threw, or `DECLINED`, nothing changed, for anything else (the
/// op then runs in `Vm::run`). Out of line and cold: the tape's loop
/// carries only the call.
#[inline(never)]
fn declined_vm_step(
    vm: &mut Vm,
    prep: &mut Option<calls::Prepared>,
    ops: &[Op],
    at: usize,
) -> usize {
    if matches!(
        ops.get(at),
        Some(Op::AssignDimCv { .. } | Op::FetchDimCv { .. })
    ) {
        return declined_dim_object(vm, prep, ops, at);
    }
    if matches!(
        ops.get(at),
        Some(Op::Cast {
            kind: crate::opcode::CastKind::String,
            ..
        })
    ) {
        return declined_cast_object(vm, prep, ops, at);
    }
    // `$cv += $array` (`Vm::array_union_cv`, `Vm::run`'s arm's fast path):
    // the frame's own data only, no user code.
    if let Some(&Op::AssignOpCv {
        cv,
        op: php_runtime::BinaryOp::Add,
        val,
        dst,
        ..
    }) = ops.get(at)
    {
        return if vm.array_union_cv(cv, val, dst) {
            at + 1
        } else {
            DECLINED
        };
    }
    // `$obj->name` whose site cache holds another class (a method of a base
    // class running for several subclasses): the read and the cache's
    // refill (`Vm::fetch_obj_prop_fast`: a hit, else `prop_cache_read`)
    // here, rather than `Vm::run`'s arm after a trip out of the tape. No
    // user code runs (a miss that needs `__get()` declines).
    if let Some(&Op::FetchObjProp {
        place,
        dst,
        to,
        mode,
    }) = ops.get(at)
    {
        flush(vm, prep);
        return match vm.fetch_obj_prop_fast(place, dst, to, mode) {
            Some(skipped) => at + 1 + usize::from(skipped),
            None => DECLINED,
        };
    }
    // `$obj->name[dim]` the tape's own read (`props::fetch_prop_dim`)
    // declined: the VM's hit and the cache's refill
    // (`Vm::fetch_obj_prop_dim_fast`, the read this op took as a `VmOp`
    // row before it had a row of its own). No user code runs.
    if let Some(&Op::FetchObjPropDim {
        place,
        dim,
        dst,
        to,
        mode,
    }) = ops.get(at)
    {
        flush(vm, prep);
        return match vm.fetch_obj_prop_dim_fast(place, dim, dst, to, mode) {
            Some(skipped) => at + 1 + usize::from(skipped),
            None => DECLINED,
        };
    }
    // `isset($obj->name[dim])` the tape's own test declined: the VM's
    // (`Vm::isset_obj_prop_dim_fast`), as the `VmOp` row ran it.
    if let Some(&Op::IssetObjPropDim {
        place,
        dim,
        dst,
        empty,
    }) = ops.get(at)
    {
        flush(vm, prep);
        return match vm.isset_obj_prop_dim_fast(place, dim, empty) {
            Some(r) => {
                vm.set_tmp(dst, Value::Bool(r));
                at + 1
            }
            None => DECLINED,
        };
    }
    // `$this->name = $v` whose site cache holds other classes (a base
    // class's or a trait's method writing for many subclasses): the write
    // and the cache's refill (`Vm::assign_obj_prop_fast`, `Vm::run`'s
    // pre-match arm) here. The old value's release may run a destructor:
    // the resume point is saved first and a call being prepared becomes
    // the pending one. A write needing `__set()` or failing a type test
    // declines (nothing changed).
    if let Some(&Op::AssignObjProp { place, val, dst }) = ops.get(at) {
        flush(vm, prep);
        vm.frame_mut().set_ip(at + 1);
        return if vm.assign_obj_prop_fast(place, val, dst) {
            at + 1
        } else {
            DECLINED
        };
    }
    // `$this->p[] = $v` / `$this->p[$k] = $v` of a property holding an
    // `ArrayAccess` object (Lodata's ObjectArray): its `offsetSet()` called
    // here (`Vm::assign_prop_dim_array_access`), after the resume point is
    // saved and a call being prepared became the pending one.
    if let Some(&Op::AssignObjPropDim {
        place,
        dim,
        val,
        dst,
    }) = ops.get(at)
    {
        flush(vm, prep);
        vm.frame_mut().set_ip(at + 1);
        // The VM's hit and the cache's refill first (the write this op
        // took as a `VmOp` row before it had a row of its own).
        if vm.assign_obj_prop_dim_fast(place, dim, val, dst) {
            return at + 1;
        }
        return match vm.assign_prop_dim_array_access(place, dim, val, dst) {
            Ok(true) => at + 1,
            Ok(false) => DECLINED,
            Err(t) => {
                vm.tape_throw = Some(t);
                at | CALL_THREW
            }
        };
    }
    // `$class::NAME` of a class named by a string (Lodata's
    // `$factory::underlyingType`; the run-time cache answers only an
    // object's class): `Vm::run`'s arm (`Vm::fetch_class_const_cached`)
    // here, after `SAVE_OPLINE()` (the class may be autoloaded, a constant
    // expression evaluated).
    if let Some(&Op::FetchClassConst {
        class: ClassSpec::Dyn(c),
        name: Operand::Lit(name),
        dst,
    }) = ops.get(at)
    {
        flush(vm, prep);
        vm.frame_mut().set_ip(at + 1);
        return match vm.fetch_class_const_cached(&ClassSpec::Dyn(c), Operand::Lit(name)) {
            Ok(v) => {
                vm.set_tmp(dst, v);
                at + 1
            }
            Err(t) => {
                vm.tape_throw = Some(t);
                at | CALL_THREW
            }
        };
    }
    // `A::m(...)`, `static::m(...)` not prepared on the tape (an argument
    // is itself a call, or a superglobal): `Vm::run`'s arm
    // (`Vm::op_init_static_call`, the call pending), here, after
    // `SAVE_OPLINE()` (the class may be autoloaded). Its `Send`s and
    // `DoCall` follow on the tape.
    if let Some(Op::InitStaticCall {
        class:
            class @ (ClassSpec::Named(_) | ClassSpec::SelfClass | ClassSpec::Parent | ClassSpec::Static),
        name: name @ Operand::Lit(_),
    }) = ops.get(at)
    {
        let name = *name;
        flush(vm, prep);
        vm.frame_mut().set_ip(at + 1);
        return match vm.op_init_static_call(class, name) {
            Ok(()) => at + 1,
            Err(t) => {
                vm.tape_throw = Some(t);
                at | CALL_THREW
            }
        };
    }
    // `new self(...)`, `new static(...)`, `new $class(...)` (not prepared on
    // the tape): `Vm::run`'s arm (`Vm::op_new`: the object, and its
    // constructor's call pending), here, after `SAVE_OPLINE()`: the class
    // may be autoloaded, and the constructor's `Send`s and `DoCall` follow
    // on the tape.
    if let Some(Op::New { class, dst, skip }) = ops.get(at) {
        if matches!(class, ClassSpec::Named(_)) {
            std::hint::cold_path();
            return DECLINED;
        }
        let (dst, skip) = (*dst, *skip);
        flush(vm, prep);
        vm.frame_mut().set_ip(at + 1);
        return match vm.op_new(class, dst) {
            Ok(has_ctor) if !has_ctor && skip != 0 => skip as usize,
            Ok(_) => at + 1,
            Err(t) => {
                vm.tape_throw = Some(t);
                at | CALL_THREW
            }
        };
    }
    DECLINED
}

/// [`declined_vm_step`] of `(string) $obj` (`ZEND_CAST` calling
/// `__toString()`: Lodata's `$this->array[(string) $key] = $value`):
/// `Vm::run`'s arm, here, tried before the other ops' arms. `DECLINED`,
/// nothing changed, for anything else.
fn declined_cast_object(
    vm: &mut Vm,
    prep: &mut Option<calls::Prepared>,
    ops: &[Op],
    at: usize,
) -> usize {
    // `(string) $obj` (`ZEND_CAST` calling `__toString()`: Lodata's
    // `$this->array[(string) $key] = $value`): `Vm::run`'s arm, here.
    if let Some(&Op::Cast {
        kind: crate::opcode::CastKind::String,
        a,
        dst,
    }) = ops.get(at)
    {
        let is_object = {
            let Some(f) = vm.frames.last() else {
                std::hint::cold_path();
                return DECLINED;
            };
            !f.symtab_attached()
                && match a {
                    Operand::Cv(cv) => matches!(
                        f.slots
                            .cvs()
                            .get(cv as usize)
                            .and_then(crate::vm::CvSlot::get)
                            .map(Value::kind),
                        Some(Kind::Object(_))
                    ),
                    Operand::Tmp(t) => {
                        matches!(
                            f.slots.tmps().get(t as usize).map(Value::kind),
                            Some(Kind::Object(_))
                        )
                    }
                    _ => false,
                }
        };
        if !is_object {
            std::hint::cold_path();
            return DECLINED;
        }
        flush(vm, prep);
        vm.frame_mut().set_ip(at + 1);
        let r = vm.read(a).and_then(|x| {
            // A user `__toString()` called at once (`zend_std_cast_object_tostring`),
            // without the runtime's conversion layers; a class with a
            // cast handler of its own, or without the method, as `Vm::cast`
            // converts it.
            if let Some(o) = x.as_object() {
                if crate::ext::hooks_of(o).and_then(|h| h.cast).is_none() {
                    if let Some(s) = vm.object_to_string_opt(o)? {
                        return Ok(Value::Str(s));
                    }
                }
            }
            vm.cast(crate::opcode::CastKind::String, a, x)
        });
        return match r {
            Ok(v) => {
                vm.set_tmp(dst, v);
                at + 1
            }
            Err(t) => {
                vm.tape_throw = Some(t);
                at | CALL_THREW
            }
        };
    }
    DECLINED
}

/// [`declined_vm_step`] of a dimension of an object (`$obj[$k] = $v`,
/// `$obj[$k]`): the class's user `ArrayAccess` method
/// (`Vm::assign_dim_array_access`, `Vm::fetch_dim_array_access`), tried
/// before the other ops' arms. `DECLINED`, nothing changed, for anything
/// else.
fn declined_dim_object(
    vm: &mut Vm,
    prep: &mut Option<calls::Prepared>,
    ops: &[Op],
    at: usize,
) -> usize {
    let cv = if let Some(&Op::AssignDimCv { cv, .. } | &Op::FetchDimCv { cv, .. }) = ops.get(at) {
        cv
    } else {
        std::hint::cold_path();
        return DECLINED;
    };
    let is_object = vm
        .frames
        .last()
        .and_then(|f| f.slots.cvs().get(cv as usize))
        .and_then(crate::vm::CvSlot::get)
        .is_some_and(|v| v.ty_in(php_runtime::tymask::OBJECT));
    if !is_object {
        std::hint::cold_path();
        return DECLINED;
    }
    flush(vm, prep);
    vm.frame_mut().set_ip(at + 1);
    let r = match ops[at] {
        Op::AssignDimCv { cv, dim, val, .. } => vm
            .assign_dim_array_access(cv, dim, val)
            .map(|done| done.then_some(at + 1)),
        Op::FetchDimCv {
            cv,
            dim,
            dst,
            to,
            mode,
            ..
        } => vm
            .fetch_dim_array_access(cv, dim, dst, to, mode)
            .map(|r| r.map(|skipped| at + 1 + usize::from(skipped))),
        _ => Ok(None),
    };
    match r {
        Ok(Some(next)) => next,
        Ok(None) => DECLINED,
        Err(t) => {
            vm.tape_throw = Some(t);
            at | CALL_THREW
        }
    }
}

/// Runs the op at `at` that needs the VM without being a call's start
/// ([`WHY_VM`]), on the fast path `Vm::run`'s own arm takes for it.
/// Returns where execution continues, [`DECLINED`] (nothing changed: the
/// generic op in `Vm::run`), or the op's index with [`CALL_THREW`] when a
/// frameless call's handler threw (the throw is in `Vm::tape_throw`).
///
/// A function of its own, and small: inside [`run_call`], whose frame the
/// calls' many paths make large, each of these reads paid for all of it.
#[inline(never)]
#[allow(clippy::too_many_lines)] // one short arm per op
fn run_vm_op(vm: &mut Vm, ops: &[Op], at: usize) -> usize {
    if let Some(op) = ops.get(at) {
        crate::callstats::note_op("vmop", op);
    }
    match ops.get(at) {
        // `ZEND_ASSERT_CHECK`, as `Vm::run`'s arm makes it: with
        // assertions off at run time, `true` and past the assertion.
        Some(&Op::InstanceOf {
            a: Operand::Cv(a),
            class: ClassSpec::Dyn(Operand::Cv(b)),
            dst,
        }) => match vm.instanceof_cv_fast(a, b) {
            Some(r) => {
                vm.set_tmp(dst, Value::Bool(r));
                at + 1
            }
            None => DECLINED,
        },
        Some(&Op::Clone {
            a: Operand::Cv(a),
            dst,
        }) => match vm.clone_cv_plain(a) {
            Some(v) => {
                vm.set_tmp(dst, v);
                at + 1
            }
            None => DECLINED,
        },
        Some(Op::FetchClassName { class, dst, .. }) => match vm.class_name_fast(class) {
            Some(v) => {
                vm.set_tmp(*dst, v);
                at + 1
            }
            None => DECLINED,
        },
        Some(&Op::Echo(a)) => {
            if vm.echo_op_fast(a) {
                at + 1
            } else {
                DECLINED
            }
        }
        Some(&Op::AssertCheck { dst, skip }) => {
            if crate::builtins::assert_ini(vm).0 == 1 {
                at + 1
            } else {
                vm.set_tmp(dst, Value::Bool(true));
                skip as usize
            }
        }
        // A global variable by name: its run-time cache hit, the value
        // into the temporary or straight into the variable of the
        // `AssignCv` folded behind the op (then skipped).
        Some(&Op::FetchGlobal {
            place,
            dst,
            to,
            mode,
        }) => match vm.fetch_global_hit(place, mode, dst, to) {
            Some(stored) => at + 1 + usize::from(stored),
            None => fetch_global_slow(vm, place, dst, to, mode, at),
        },
        // A superglobal read as a whole, or a nested read the tape lowered
        // here (`lower_place`): `$this->p[$k][$j]`, `$this->a->b`,
        // `$GLOBALS['name'][$k]`.
        Some(&Op::Fetch { place, mode, dst }) => {
            let fast = match mode {
                FetchMode::Read => vm.fetch_place_fast(place),
                // `[$a, $b] = $x`: only an element of a value (`lower_place`).
                FetchMode::List => {
                    return match super::spec::fetch_tmp_dims_in(vm.frame_mut(), place, false) {
                        Some(v) => {
                            vm.set_tmp(dst, v);
                            at + 1
                        }
                        None => DECLINED,
                    };
                }
                _ => None,
            };
            // An element of a static property first, when the place is
            // one: the attempts below each looked at the place and
            // declined before its turn came (~250 instructions a read of
            // a static cache).
            let fast = fast.or_else(|| {
                if !matches!(mode, FetchMode::Read | FetchMode::Is) || !static_base(vm, place) {
                    std::hint::cold_path();
                    return None;
                }
                super::spec::fetch_static_dims_in(vm.frame_mut(), place, mode == FetchMode::Is)
            });
            match fast
                .or_else(|| vm.fetch_prop_dims_fast(place, mode))
                .or_else(|| vm.fetch_global_dims_fast(place, mode))
                .or_else(|| vm.fetch_dyn_prop_fast(place, mode))
                .or_else(|| match mode {
                    FetchMode::Read | FetchMode::Is => {
                        let is = mode == FetchMode::Is;
                        let f = vm.frame_mut();
                        super::spec::fetch_tmp_dims_in(f, place, is)
                            .or_else(|| super::spec::fetch_static_dims_in(f, place, is))
                    }
                    _ => None,
                }) {
                Some(v) => {
                    vm.set_tmp(dst, v);
                    at + 1
                }
                None => DECLINED,
            }
        }
        // `isset()` / `empty()` of `$this->p[$k][$j]` & co. (`lower_place`).
        Some(&Op::Isset { place, dst }) => match vm
            .isset_global_fast(place, false)
            .or_else(|| {
                static_base(vm, place)
                    .then(|| super::spec::isset_static_dims_in(vm.frame_mut(), place, false))
                    .flatten()
            })
            .or_else(|| vm.isset_prop_dims_fast(place, false))
            .or_else(|| super::spec::isset_static_dims_in(vm.frame_mut(), place, false))
        {
            Some(r) => {
                vm.set_tmp(dst, Value::Bool(r));
                at + 1
            }
            None => DECLINED,
        },
        Some(&Op::Empty { place, dst }) => match vm
            .isset_prop_dims_fast(place, true)
            .or_else(|| super::spec::isset_static_dims_in(vm.frame_mut(), place, true))
        {
            Some(r) => {
                vm.set_tmp(dst, Value::Bool(r));
                at + 1
            }
            None => DECLINED,
        },
        // `defined('NAME')` (`ZEND_DEFINED`) on a hit of its run-time
        // cache slot; a miss is the generic op, which fills it.
        Some(&Op::Defined { name, dst }) => match vm.defined_hit(name) {
            Some(r) => {
                vm.set_dst(dst, Value::Bool(r));
                at + 1
            }
            None => DECLINED,
        },
        // `ZEND_DECLARE_LAMBDA_FUNCTION` (`Vm::make_closure`: the bound
        // variables, `$this` and the called scope, the cached closure of a
        // static one), when no variable bound by value is undefined (its
        // warning is the generic op's) and the frame has no attached symbol
        // table. A throw is the op's ([`CALL_THREW`]).
        Some(&Op::MakeClosure { idx, dst }) => {
            let f = vm.frame();
            if f.symtab_attached() {
                std::hint::cold_path();
                return DECLINED;
            }
            let Some(func) = f.code().decls.functions.borrow().get(idx as usize).cloned() else {
                std::hint::cold_path();
                return DECLINED;
            };
            let undefined = |cv: u32| {
                f.slots
                    .cvs()
                    .get(cv as usize)
                    .and_then(crate::vm::CvSlot::get)
                    .is_none()
            };
            if func
                .uses
                .iter()
                .any(|u| !u.by_ref && !u.implicit && undefined(u.parent_cv))
            {
                std::hint::cold_path();
                return DECLINED;
            }
            match vm.make_closure(&func) {
                Ok(c) => {
                    vm.set_tmp(dst, c);
                    at + 1
                }
                Err(t) => {
                    vm.tape_throw = Some(t);
                    at | CALL_THREW
                }
            }
        }
        // `unset($a[$k])`, `unset($this->p[$k][$j])` & co. (`lower_place`).
        Some(&Op::Unset { place }) => {
            if vm.unset_dims_fast(place) {
                at + 1
            } else {
                DECLINED
            }
        }
        // `$this->p[$k][$j] = v`, `$a[$k][] = v`, `$this->a->b = v` & co.
        // (`lower_place`): the value as `Vm::run` reads it for a plain,
        // array or object operand (`read` + `copy_on_assign`), a consumed
        // temporary released once the store is done.
        Some(&Op::Assign { place, val, dst }) => {
            let Some(v) = super::spec::dim_value_in(vm.frame(), val) else {
                std::hint::cold_path();
                return DECLINED;
            };
            let first = if static_base(vm, place) {
                super::spec::assign_static_dims_in(vm.frame_mut(), place, v)
            } else {
                Err(v)
            };
            match first
                .or_else(|v| vm.assign_prop_dims_fast(place, v))
                .or_else(|v| super::spec::assign_static_dims_in(vm.frame_mut(), place, v))
                .or_else(|v| vm.assign_dyn_prop_fast(place, v))
            {
                Ok(r) => {
                    if let Operand::Tmp(t) = val {
                        vm.set_tmp(t, Value::Null);
                    }
                    vm.set_dst(dst, r);
                    at + 1
                }
                Err(_) => DECLINED,
            }
        }
        // An element of an object's property, on a property cache hit
        // (`Vm::run`'s own arms for these ops): a read into its temporary
        // or the variable of the `AssignCv` folded behind it (then
        // skipped), a write, a compound write, `++`/`--`, `isset`/`empty`.
        Some(&Op::FetchObjPropDim {
            place,
            dim,
            dst,
            to,
            mode,
        }) => match vm.fetch_obj_prop_dim_fast(place, dim, dst, to, mode) {
            Some(stored) => at + 1 + usize::from(stored),
            None => DECLINED,
        },
        Some(&Op::AssignObjPropDim {
            place,
            dim,
            val,
            dst,
        }) => {
            if vm.assign_obj_prop_dim_fast(place, dim, val, dst) {
                at + 1
            } else {
                DECLINED
            }
        }
        Some(&Op::AssignOpObjPropDim {
            place,
            dim,
            op,
            val,
            dst,
        }) => {
            if vm.assign_op_obj_prop_dim_fast(place, dim, op, val, dst) {
                at + 1
            } else {
                DECLINED
            }
        }
        Some(&Op::IncDecObjPropDim {
            place,
            dim,
            kind,
            dst,
        }) => match vm.incdec_obj_prop_dim_fast(place, dim, kind) {
            Some(r) => {
                vm.set_dst(dst, r);
                at + 1
            }
            None => DECLINED,
        },
        Some(&Op::IssetObjPropDim {
            place,
            dim,
            dst,
            empty,
        }) => match vm.isset_obj_prop_dim_fast(place, dim, empty) {
            Some(r) => {
                vm.set_tmp(dst, Value::Bool(r));
                at + 1
            }
            None => DECLINED,
        },
        // `global $name` on a warm run-time cache (`Vm::bind_global_cached`),
        // `static $x` once initialised (`Vm::bind_static_cached`: then on
        // past the initialiser), `...$args` of an untyped variadic
        // parameter (`Vm::recv_variadic_plain`).
        // Each only over a variable whose old value releases nothing that
        // could run a destructor or buffer a cycle root: the tape goes on
        // without the safe point after the op where `Vm::run` would run
        // them (`$o = new D; global $o;` destructs before the next
        // statement).
        Some(&Op::Global { cv, name }) => bind_global(vm, cv, name, at),
        Some(&Op::BindStatic { cv, idx, skip }) => bind_static(vm, cv, idx, skip),
        Some(&Op::RecvVariadic { n, cv }) => {
            if bind_target_plain(vm, cv) && vm.recv_variadic_plain(n, cv) {
                at + 1
            } else {
                DECLINED
            }
        }
        // `ZEND_FRAMELESS_ICALL_n` in place (`Vm::frameless_icall_op`),
        // past the `Nop`s of the call ops it replaced.
        Some(Op::FramelessICall(fc)) => match vm.frameless_icall_op(fc, at + 1) {
            Some(Ok(())) => at + 1 + fc.tail(),
            Some(Err(t)) => {
                vm.tape_throw = Some(t);
                at | CALL_THREW
            }
            None => DECLINED,
        },
        _ => DECLINED,
    }
}

/// `global $name` into variable `cv` (the op at `at`): the warm bind
/// (`Vm::bind_global_cached`) over a variable whose old value releases
/// nothing (see [`run_vm_op`]); the op after it, else [`DECLINED`].
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // twice: the row and `run_vm_op`
fn bind_global(vm: &mut Vm, cv: u32, name: u32, at: usize) -> usize {
    if bind_target_plain(vm, cv) && vm.bind_global_cached(cv, name) {
        at + 1
    } else {
        DECLINED
    }
}

/// `static $x` into variable `cv` once initialised (`Vm::bind_static_cached`),
/// as [`bind_global`]: `skip`, past the initialiser, else [`DECLINED`].
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // twice: the row and `run_vm_op`
fn bind_static(vm: &mut Vm, cv: u32, idx: u32, skip: u32) -> usize {
    if bind_target_plain(vm, cv) && vm.bind_static_cached(cv, idx) {
        skip as usize
    } else {
        DECLINED
    }
}

/// [`TOp::EchoV`]'s operand kinds (`k`).
const ECHO_CV: u8 = 0;
const ECHO_LIT: u8 = 1;
const ECHO_TMP: u8 = 2;

/// [`TOp::EchoV`]: `echo` of the row's operand on the fast path
/// (`Vm::echo_op_fast`), without the op's decode and `run_vm_op`'s
/// dispatch: the op after it, else [`DECLINED`] (the generic op).
#[inline(never)]
fn echo_row(vm: &mut Vm, inst: &Inst, at: usize) -> usize {
    let a = match inst.k {
        ECHO_CV => Operand::Cv(inst.a),
        ECHO_LIT => Operand::Lit(inst.a),
        _ => Operand::Tmp(inst.a),
    };
    if vm.echo_op_fast(a) {
        at + 1
    } else {
        DECLINED
    }
}

/// A bind row's `k` ([`lower_entry`]): its `c` holds the continuation,
/// and the core loop binds on the warm path itself ([`bind_row`]).
const BIND_IN_CORE: u8 = 1;

/// A [`TOp::BindGlobalV`] / [`TOp::BindStaticV`] row in the core loop:
/// [`bind_global`] / [`bind_static`]'s warm bind (`Vm::bind_global_cached`,
/// `Vm::bind_static_cached`, over a variable whose old value releases
/// nothing). `false`, nothing changed, when it declines: the row then
/// leaves for [`run_tape`]'s VM exit ([`bind_global_row`],
/// [`bind_static_row`]), which tries the same and runs the generic op.
///
/// # Safety
/// As [`place_row`]'s: called from [`run_core`] only, after [`run_tape`]
/// set [`CORE_VM`]; the warm binds run no user code, attach no symbol
/// table and replace no slot vector (they write the variable's slot in
/// place).
#[inline(never)]
unsafe fn bind_row(inst: &Inst) -> bool {
    let vm = CORE_VM.with(std::cell::Cell::get);
    if vm.is_null() {
        std::hint::cold_path();
        return false;
    }
    // SAFETY: the caller's contract: `run_tape`'s VM, suspended in its
    // call of the core loop.
    let vm = unsafe { &mut *vm };
    if !bind_target_plain(vm, inst.a) {
        std::hint::cold_path();
        return false;
    }
    if inst.op == TOp::BindGlobalV {
        vm.bind_global_cached(inst.a, inst.b)
    } else {
        vm.bind_static_cached(inst.a, inst.b)
    }
}

/// [`TOp::BindGlobalV`]: [`bind_global`] of the row's operands.
#[inline(never)]
fn bind_global_row(vm: &mut Vm, inst: &Inst, at: usize) -> usize {
    bind_global(vm, inst.a, inst.b, at)
}

/// [`TOp::BindStaticV`]: [`bind_static`] of the row's operands.
#[inline(never)]
fn bind_static_row(vm: &mut Vm, inst: &Inst) -> usize {
    bind_static(vm, inst.a, inst.b, inst.d)
}

/// Whether compiled variable `cv` of the current frame is undefined or
/// holds a value whose release runs nothing (null, a bool, a number, a
/// string): what [`run_vm_op`]'s binds require of the variable they bind.
#[inline]
fn bind_target_plain(vm: &Vm, cv: u32) -> bool {
    vm.frames
        .last()
        .and_then(|f| f.slots.cvs().get(cv as usize))
        .is_some_and(|slot| {
            matches!(
                slot.get().map(Value::kind),
                None | Some(
                    Kind::Undef
                        | Kind::Null
                        | Kind::Bool(_)
                        | Kind::Int(_)
                        | Kind::Float(_)
                        | Kind::Str(_)
                )
            )
        })
}

/// The address of the slot the read through the global scope at op `at`
/// of frame `f` reads now, for a compiled loop that copies the value out
/// itself (`jit::C_GREAD`): the main frame's variable or the global store's
/// slot the run-time cache of an [`Op::FetchGlobal`] names
/// (`Vm::fetch_global_hit`'s two cases), or the slot of a superglobal read
/// as a whole (`Vm::fetch_place_fast`: its cached slot). 0 when the cache
/// holds nothing for the op, the slot does not exist, or the op is no such
/// read. The address holds while nothing adds a global variable or
/// replaces the main frame's variables.
pub(super) fn global_slot_addr(vm: &Vm, f: &Frame, at: usize) -> usize {
    use crate::rtcache::GlobalSlot;
    let store_slot = match f.code().ops.get(at) {
        Some(&Op::FetchGlobal { place, .. }) => {
            let cached = f
                .code()
                .rt_cache
                .globals
                .try_borrow()
                .ok()
                .and_then(|c| c.get(place as usize).copied());
            match cached {
                Some(GlobalSlot::GlobalCv(cv)) => {
                    return vm
                        .frames
                        .pooled(0)
                        .and_then(|main| main.slots.cvs().get(cv as usize))
                        .map_or(0, |slot| std::ptr::from_ref(slot) as usize);
                }
                Some(GlobalSlot::GlobalStore(idx)) => Some(idx),
                _ => None,
            }
        }
        Some(&Op::Fetch {
            place,
            mode: FetchMode::Read,
            ..
        }) => auto_global_of(f.code(), place)
            .and_then(|i| vm.ext.auto_globals.cached_slots.get(i).copied().flatten()),
        _ => None,
    };
    let Some(idx) = store_slot else {
        return 0;
    };
    let Ok(globals) = vm.globals.try_borrow() else {
        return 0;
    };
    globals
        .slots
        .get(idx as usize)
        .map_or(0, |slot| std::ptr::from_ref(slot) as usize)
}

/// The registration index of the superglobal `place` names as a whole
/// (`$_GET` is 0), as `Vm::fetch_place_fast` finds it; `None` for any
/// other place.
fn auto_global_of(code: &OpArray, place: u32) -> Option<usize> {
    let p = code.places.get(place as usize)?;
    if !p.segs.is_empty() {
        std::hint::cold_path();
        return None;
    }
    let crate::opcode::PlaceBase::Global(Operand::Lit(lit)) = &p.base else {
        std::hint::cold_path();
        return None;
    };
    let Kind::Str(name) = code.literals.get(*lit as usize)?.kind() else {
        std::hint::cold_path();
        return None;
    };
    let name = name.as_bytes();
    if name == b"_GET" {
        Some(0)
    } else if name.first() == Some(&b'_') {
        crate::auto_globals::index(name)
    } else {
        None
    }
}

/// The reads of [`run_vm_op`] on their fast paths alone, for a compiled
/// loop (`jit::jit_row_vm_read`): the run-time cache hit of
/// [`Op::FetchGlobal`] (`mode` given), or a superglobal read as a whole
/// (`Op::Fetch`, no `mode`), the value into `dst` or the variable `to`.
/// `Some(stored in the variable)`; `None`, nothing changed, when the
/// interpreted row has to decide (a miss, an undefined variable read with a
/// warning).
pub(super) fn vm_read(
    vm: &mut Vm,
    place: u32,
    dst: u32,
    to: Option<u32>,
    mode: Option<FetchMode>,
) -> Option<bool> {
    if let Some(mode) = mode {
        return vm.fetch_global_hit(place, mode, dst, to);
    }
    let v = vm.fetch_place_fast(place)?;
    vm.set_tmp(dst, v);
    Some(false)
}

/// [`Op::FetchGlobal`] on a cache miss: the name is resolved and the slot
/// filled (`Vm::fetch_global_fast`).
#[cold]
#[inline(never)]
fn fetch_global_slow(
    vm: &mut Vm,
    place: u32,
    dst: u32,
    to: Option<u32>,
    mode: FetchMode,
    at: usize,
) -> usize {
    match vm.fetch_global_fast(place, mode) {
        Some(v) => at + 1 + usize::from(vm.store_fetched(dst, to, v)),
        None => DECLINED,
    }
}

/// [`run_call`]'s answer when it entered the call it prepared: the
/// callee's frame is the current one.
const ENTERED: usize = usize::MAX - 1;

/// Set in [`run_call`]'s answer (with the `DoCall`'s index) when it made
/// the builtin call it prepared ([`calls::call_native`]): the caller goes
/// on after the `DoCall`.
const CALLED: usize = 1 << (usize::BITS - 2);

/// Set in [`run_call`]'s answer (with the `DoCall`'s index) when the
/// builtin call it made threw ([`calls::call_native`]; the throw is in
/// `Vm::tape_throw`).
const CALL_THREW: usize = 1 << (usize::BITS - 3);

/// The `Send`s after the op at `at` that started `call`
/// ([`send_following`]), and the call itself when its `DoCall` comes right
/// after them and it is a user one (`ZEND_DO_UCALL`: [`calls::enter`]),
/// without another round trip through the loop: [`ENTERED`]. Otherwise the
/// call is kept in `prep` for its `DoCall` (a builtin's, one `enter`
/// declines, or one whose `Send`s were not all passed here), and the op
/// where the tape goes on is returned.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // one copy per kind of call start
fn send_and_enter(
    vm: &mut Vm,
    prep: &mut Option<calls::Prepared>,
    mut call: calls::Prepared,
    ops: &[Op],
    at: usize,
) -> usize {
    // A builtin's arguments in one pass (`calls::send_native_run`).
    let next = if call.is_native() {
        calls::send_native_run(vm, &mut call, ops, at + 1)
    } else {
        send_following(vm, &mut call, ops, at)
    };
    enter_after_sends(vm, prep, call, ops, next)
}

/// The rest of [`send_and_enter`] once the arguments are passed: the call
/// made when the op at `next` is its `DoCall`, else kept in `prep`.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // one copy per kind of call start
fn enter_after_sends(
    vm: &mut Vm,
    prep: &mut Option<calls::Prepared>,
    mut call: calls::Prepared,
    ops: &[Op],
    next: usize,
) -> usize {
    if let Some(&Op::DoCall { dst }) = ops.get(next) {
        if call.is_native() {
            // `ZEND_DO_ICALL` at once (as the loop's `DoCall` arm runs it).
            match calls::call_native(vm, call, dst, next + 1) {
                Ok(Ok(())) => return next | CALLED,
                Ok(Err(t)) => {
                    vm.tape_throw = Some(t);
                    return next | CALL_THREW;
                }
                Err(back) => call = back,
            }
        } else {
            // A function compiled whole: the call is made in machine code
            // and is done, as a builtin's is.
            if calls::compiled(vm, &call, dst) {
                return next | CALLED;
            }
            match calls::enter(vm, call, dst, next + 1) {
                Ok(()) => return ENTERED,
                Err(back) => call = back,
            }
        }
    }
    *prep = Some(call);
    next
}

/// The `Send`s right after the op at `at`, which started the prepared
/// `call`, passed at once ([`calls::send`]): they are its arguments (an
/// argument's own call would start with its own op), and nothing runs in
/// between, so each loop round trip saved changes nothing else. Returns
/// where the tape goes on: the op after the last one passed (the `DoCall`,
/// or a `Send` `calls::send` declined, which then runs as before).
///
/// The run is [`calls::send_run`]'s, which splits the frame stack once for
/// all of them; a call without arguments does not call it.
#[inline]
fn send_following(vm: &mut Vm, call: &mut calls::Prepared, ops: &[Op], at: usize) -> usize {
    let next = at + 1;
    if matches!(ops.get(next), Some(Op::Send { .. })) {
        calls::send_run(vm, call, ops, next)
    } else {
        next
    }
}

/// `ZEND_INIT_USER_CALL` of `callee` at `at` ([`run_call`]; `array`: of
/// `call_user_func_array()`): the call prepared on the call site's cache
/// hit ([`calls::prepare_user_call`]); on a miss, the callback resolved
/// as the generic op resolves it (`Vm::user_call_pending`: the
/// deprecations, the `TypeError`, the cache filled) and the call it makes
/// prepared ([`calls::prepare_pending`]), or pushed as the pending call
/// when it is not one the tape makes. Then its `SendUser`s / `SendArray`
/// right after it are passed and the call is made at its `DoCall` as
/// [`send_and_enter`] makes other calls. A throw of the resolution is the
/// op's ([`CALL_THREW`]). Out of line: `run_call`'s other arms keep their
/// frame.
#[inline(never)]
fn init_user_call(
    vm: &mut Vm,
    prep: &mut Option<calls::Prepared>,
    callee: Operand,
    array: bool,
    ops: &[Op],
    at: usize,
) -> usize {
    let mut call = match calls::prepare_user_call(vm, callee, at) {
        Some(call) => call,
        None => match user_call_miss(vm, callee, array, at) {
            Ok(call) => call,
            Err(next) => return next,
        },
    };
    let mut next = at + 1;
    loop {
        let sent = match ops.get(next) {
            Some(&Op::SendUser { src, n }) => calls::send_user(vm, &mut call, src, n),
            Some(&Op::SendArray {
                src,
                len: Operand::Unused,
                skip: 0,
            }) => calls::send_array(vm, &mut call, src),
            Some(&Op::SendArray { src, len, skip }) => {
                calls::send_array_slice(vm, &mut call, src, len, skip)
            }
            _ => false,
        };
        if !sent {
            break;
        }
        next += 1;
    }
    enter_after_sends(vm, prep, call, ops, next)
}

/// [`init_user_call`] on a miss of the call site's cache: the call the
/// generic op would push, prepared; `Err` with where the tape goes on
/// when it is not (pushed as the pending call: the op after this one), or
/// when the resolution threw (the op's index with [`CALL_THREW`], the
/// throw in `Vm::tape_throw`). Not cold: a hook list's call site sees
/// another callback on nearly every call, so the callbacks such a list
/// holds (a function's name, `[$object, 'method']`) are resolved by one
/// table lookup ([`calls::user_call_quick`]) before the generic
/// resolution ([`user_call_resolve`]).
#[inline(never)]
fn user_call_miss(
    vm: &mut Vm,
    callee: Operand,
    array: bool,
    at: usize,
) -> Result<calls::Prepared, usize> {
    let pending = match calls::user_call_quick(vm, callee, at) {
        Some(pending) => pending,
        None => user_call_resolve(vm, callee, array, at)?,
    };
    match calls::prepare_pending(vm, pending) {
        Ok(call) => Ok(call),
        Err(pending) => {
            if let Some(f) = vm.frames.last_mut() {
                f.calls_mut().push(pending);
            }
            Err(at + 1)
        }
    }
}

/// [`user_call_miss`]'s generic resolution (`Vm::user_call_pending`: the
/// deprecations, the `TypeError`, the cache filled); `Err` with the op's
/// index and [`CALL_THREW`] when it threw (the throw in `Vm::tape_throw`).
#[cold]
#[inline(never)]
fn user_call_resolve(
    vm: &mut Vm,
    callee: Operand,
    array: bool,
    at: usize,
) -> Result<crate::vm::PendingCall, usize> {
    vm.user_call_pending(callee, array, at).map_err(|t| {
        vm.tape_throw = Some(t);
        at | CALL_THREW
    })
}

// ---- statics: class constants and static properties ----
//
// `Name::C`, `self::C`, `parent::C`, `static::C` and `A::$x` reads on a
// hit of the op's run-time cache (php-src's `ZEND_FETCH_CLASS_CONSTANT`
// and `ZEND_FETCH_STATIC_PROP_R`/`_IS` with `CACHED_PTR`,
// `Zend/zend_vm_def.h`): the hits `hot::step_ext` takes
// (`spec::fetch_class_const_in`, `spec::fetch_static_prop_in`), as rows of
// their own, so that a hit stays in the tape's loop instead of leaving it
// for the second-level dispatch. A miss declines, having changed nothing,
// and `hot::step_ext` (the row's `ext` flag), then the generic op, run it.

/// The `e` field of a class-constant row: how the class is named.
const SC_NAMED: u8 = 0;
/// `self::`
const SC_SELF: u8 = 1;
/// `parent::`
const SC_PARENT: u8 = 2;
/// `static::`
const SC_STATIC: u8 = 3;

/// The `e` field of a static-property row: its fetch mode.
const SP_READ: u8 = 0;
/// `FetchMode::Is`
const SP_IS: u8 = 1;
/// `FetchMode::List`
const SP_LIST: u8 = 2;

/// The class operand of a class-constant row: `e` with, for a named
/// class, its literal in `p`.
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always, clippy::cast_possible_truncation)] // one match in a thin handler
fn statics_class(inst: &Inst) -> ClassSpec {
    match inst.e {
        SC_SELF => ClassSpec::SelfClass,
        SC_PARENT => ClassSpec::Parent,
        SC_STATIC => ClassSpec::Static,
        // `p` came from a `u32` literal index (`lower_statics`).
        _ => ClassSpec::Named(inst.p as u32),
    }
}

/// The fetch mode of a static-property row (`e`).
#[cfg_attr(not(debug_assertions), inline(always))]
#[cfg_attr(debug_assertions, inline)]
#[allow(clippy::inline_always)] // one match in a thin handler
fn statics_mode(inst: &Inst) -> FetchMode {
    match inst.e {
        SP_IS => FetchMode::Is,
        SP_LIST => FetchMode::List,
        _ => FetchMode::Read,
    }
}

/// The class-constant and static-property instruction of the op at `i`:
/// a literal constant name and a class that is not dynamic (`$obj::C`
/// stays `hot::step_ext`'s; `$this::C` is `props`' `ThisConst`), a static
/// property read in any mode. Fields: `a` the name literal (constant) or
/// the place (property), `b` the result temporary, `e` the class kind or
/// the fetch mode, `p` a named class's literal; a `To` form jumps (`c`)
/// past its folded `AssignCv` when the value went into that op's variable
/// `d`.
fn lower_statics(code: &OpArray, i: usize) -> Option<Inst> {
    let plain = Inst::plain;
    let to_row = |inst: Inst, cv: u32| -> Option<Inst> {
        if (cv as usize) >= code.cv_names.len() {
            return None;
        }
        Some(Inst {
            c: rel(code, i, u32::try_from(i + 2).ok()?)?,
            d: cv,
            ..inst
        })
    };
    let class_kind = |class: &ClassSpec| -> Option<(u8, usize)> {
        Some(match *class {
            ClassSpec::Named(l) if (l as usize) < code.literals.len() => (SC_NAMED, l as usize),
            ClassSpec::SelfClass => (SC_SELF, 0),
            ClassSpec::Parent => (SC_PARENT, 0),
            ClassSpec::Static => (SC_STATIC, 0),
            _ => return None,
        })
    };
    match *code.ops.get(i)? {
        Op::FetchClassConst {
            ref class,
            name: Operand::Lit(name),
            dst,
        } => {
            let (e, p) = class_kind(class)?;
            if dst >= code.num_tmps || (name as usize) >= code.literals.len() {
                return None;
            }
            Some(Inst {
                a: name,
                b: dst,
                e,
                p,
                ..plain(TOp::ClassConst)
            })
        }
        Op::FetchClassConstTo {
            ref class,
            name,
            dst,
            to,
        } => {
            let (e, p) = class_kind(class)?;
            if dst >= code.num_tmps || (name as usize) >= code.literals.len() {
                return None;
            }
            to_row(
                Inst {
                    a: name,
                    b: dst,
                    e,
                    p,
                    ..plain(TOp::ClassConstTo)
                },
                to,
            )
        }
        Op::FetchStaticProp {
            place,
            dst,
            to,
            mode,
        } => {
            if (place as usize) >= code.places.len() || dst >= code.num_tmps {
                return None;
            }
            let e = match mode {
                FetchMode::Read => SP_READ,
                FetchMode::Is => SP_IS,
                FetchMode::List => SP_LIST,
            };
            let inst = Inst {
                a: place,
                b: dst,
                e,
                ..plain(TOp::StaticProp)
            };
            match to {
                None => Some(inst),
                Some(cv) => to_row(
                    Inst {
                        op: TOp::StaticPropTo,
                        ..inst
                    },
                    cv,
                ),
            }
        }
        _ => None,
    }
}

/// [`TOp::ClassConst`]: the cached value of the class constant into its
/// temporary `b` (`spec::fetch_class_const_in`, the hit `hot::step_ext`
/// takes).
///
/// # Safety
/// `inst` is an instruction [`lower_statics`] built for `frame`, the
/// current frame.
#[inline(never)]
unsafe fn statics_class_const(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    super::spec::fetch_class_const_in(f, &statics_class(inst), inst.a, inst.b, None).is_some()
}

/// [`TOp::ClassConstTo`]: as [`statics_class_const`], into the folded
/// `AssignCv`'s variable `d` when that holds nothing to release (the jump
/// past it), else into the temporary (falling through to the `AssignCv`).
///
/// # Safety
/// As [`statics_class_const`].
#[inline(never)]
unsafe fn statics_class_const_to(frame: *mut Frame, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    match super::spec::fetch_class_const_in(f, &statics_class(inst), inst.a, inst.b, Some(inst.d)) {
        Some(true) => Br::Jump,
        Some(false) => Br::Fall,
        None => Br::Decline,
    }
}

/// [`TOp::StaticProp`]: the static property's cached cell read into the
/// temporary `b` (`spec::fetch_static_prop_in`).
///
/// # Safety
/// As [`statics_class_const`].
#[inline(never)]
unsafe fn statics_static_prop(frame: *mut Frame, inst: &Inst) -> bool {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    super::spec::fetch_static_prop_in(f, inst.a, inst.b, None, statics_mode(inst)).is_some()
}

/// [`TOp::StaticPropTo`]: as [`statics_static_prop`], into the folded
/// `AssignCv`'s variable `d` when it can (see [`statics_class_const_to`]).
///
/// # Safety
/// As [`statics_class_const`].
#[inline(never)]
unsafe fn statics_static_prop_to(frame: *mut Frame, inst: &Inst) -> Br {
    // SAFETY: the caller's contract.
    let f = unsafe { &mut *frame };
    match super::spec::fetch_static_prop_in(f, inst.a, inst.b, Some(inst.d), statics_mode(inst)) {
        Some(true) => Br::Jump,
        Some(false) => Br::Fall,
        None => Br::Decline,
    }
}

pub(crate) mod calls;
mod dims;
pub(crate) mod jit;
mod props;
mod scalar;
mod strs;

#[cfg(test)]
mod tests;
