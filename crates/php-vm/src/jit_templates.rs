// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause

//! Machine-code templates (x86-64 Linux) installed as the `handler` of
//! single ops. A template follows the handler
//! ABI of [`crate::zend_execute::Handler`] (`vm` in r12, the frame in r13,
//! the op in r14; it ends in a jump to the next op's handler), so entering
//! and leaving native code costs nothing and every case a template does not
//! take is a jump to the op's own handler with the registers untouched.
//! A template reads only what cannot change after the handlers are set and
//! addresses the op through r14, so a copied op array runs it as well, and
//! a frame may be running the ops when they get their templates.
//!
//! A template has its operands baked in, so nearly every op has code of its
//! own: a third fewer instructions in a loop, but an instruction-cache miss
//! per op in code that runs each op a few times, where the shared handlers
//! stay cached (warm Laravel pages: 3% fewer instructions, 17% more CPU
//! time, with templates everywhere). So a function gets its templates when
//! it is hot within one request. The handlers count down the frames entered
//! and the jumps back ([`countdown`]); each time the count runs out, the
//! function then running gets a strike (`zend_execute`'s `hot_sample`), and
//! with [`strikes_wanted`] of them its templates. A file's code counts as a
//! function's does. Nothing depends on time: a request counts alike every
//! time. Templates do not count; a call template passes a callee without
//! templates to the op's handler, which does.
//!
//! `BUZZS_JIT_TEMPLATES`: `0` never makes templates, `always` makes them at
//! a function's first call (the tests' full coverage), a number from 2 on
//! is the least strikes in place of [`MIN_STRIKES`].
//!
//! The code area is mapped read-execute. Only while templates are written
//! into it, under its lock, are the pages being filled writable as well
//! (they stay executable: other threads may be running templates), as
//! `zend_jit_unprotect()` and `zend_jit_protect()` do for the C JIT's buffer
//! in a thread-safe build (ref: ext/opcache/jit/zend_jit.c).

use crate::zend_op::ZendOp;
use std::sync::OnceLock;

/// The events from one sample to the next. A prime, so that the samples of
/// a loop whose round is a few events fall on each of them in turn.
const PERIOD: u32 = 61;
/// The least strikes that make a function hot: about 500 events of its own.
const MIN_STRIKES: u16 = 8;
/// The strikes that make a function hot whatever else runs: about 8,000
/// events.
const MAX_STRIKES: u16 = 128;
/// Between the two, a function is hot that has one in so many of the
/// request's samples (those of functions with templates left out): one whose
/// code is run again before others push it out of the instruction cache.
const SHARE: u32 = 8;

/// When a function gets its templates (`BUZZS_JIT_TEMPLATES`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Never.
    Off,
    /// At its first call.
    FirstCall,
    /// When it is hot, with at least so many strikes.
    Hot(u16),
}

fn mode_of(setting: Option<&str>) -> Mode {
    match setting {
        Some("0") => Mode::Off,
        Some("always") => Mode::FirstCall,
        Some(n) => {
            let least = n.parse::<u16>().ok().filter(|&n| n > 1);
            Mode::Hot(least.unwrap_or(MIN_STRIKES))
        }
        None => Mode::Hot(MIN_STRIKES),
    }
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        if cfg!(all(target_arch = "x86_64", target_os = "linux")) {
            mode_of(std::env::var("BUZZS_JIT_TEMPLATES").ok().as_deref())
        } else {
            Mode::Off
        }
    })
}

/// The events until the next sample (`Vm::hot_left`); when no function
/// becomes hot, as many as the count holds.
pub(crate) fn countdown() -> u32 {
    match mode() {
        Mode::Hot(_) => PERIOD,
        Mode::Off | Mode::FirstCall => u32::MAX,
    }
}

/// Whether a function gets its templates at its first call.
pub(crate) fn at_first_call() -> bool {
    mode() == Mode::FirstCall
}

/// The strikes that make a function hot after `samples` samples of the
/// request in functions without templates; `None` when none becomes hot.
pub(crate) fn strikes_wanted(samples: u32) -> Option<u16> {
    match mode() {
        Mode::Hot(least) => Some(wanted(least, samples)),
        Mode::Off | Mode::FirstCall => None,
    }
}

/// [`strikes_wanted`] with `least` for [`MIN_STRIKES`].
fn wanted(least: u16, samples: u32) -> u16 {
    u16::try_from(samples / SHARE)
        .unwrap_or(u16::MAX)
        .clamp(least, MAX_STRIKES.max(least))
}

/// The Rust handlers a template continues in.
pub(crate) struct Handlers {
    /// `LeaveResumeCvs`: the leave from the compiled variable in `EX(opline)` on.
    pub(crate) leave_resume: usize,
    /// `LeaveAfterCvs`: the leave with every compiled variable released.
    pub(crate) leave_after: usize,
    /// `LeaveRootThis`: the leave after `$this`, counted down, that is to
    /// become a possible root.
    pub(crate) leave_root_this: usize,
    /// `zend_interrupt_helper`: the safe point before the op in r14.
    pub(crate) interrupt: usize,
}

// The casts are of field offsets and slot offsets of fixed layouts (all far
// below 2^31) into displacements; a template is one straight listing.
#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::too_many_lines
)]
mod imp {
    use super::{Handlers, ZendOp};
    use crate::vm_stack::{call_info, ExecuteData, RawZval, VmStack, CALL_FRAME_SLOT};
    use crate::zend_op::{op, IS_CONST, IS_CV, IS_TMP_VAR, IS_VAR};
    use php_runtime::value::{ty, IS_TYPE_COLLECTABLE, IS_TYPE_REFCOUNTED, TYPE_OFFSET};
    use php_runtime::Value;
    use rustc_hash::FxHashMap as HashMap;
    use std::mem::offset_of;
    use std::sync::{Mutex, OnceLock};

    const RAX: u8 = 0;
    const RCX: u8 = 1;
    const RDX: u8 = 2;
    const RSI: u8 = 6;
    const RDI: u8 = 7;
    const R8: u8 = 8;
    /// `vm`.
    const R12: u8 = 12;
    /// The frame.
    const R13: u8 = 13;
    /// The op.
    const R14: u8 = 14;

    /// Condition codes of `jcc`.
    mod cc {
        pub(super) const O: u8 = 0;
        pub(super) const B: u8 = 2;
        pub(super) const AE: u8 = 3;
        pub(super) const E: u8 = 4;
        pub(super) const NE: u8 = 5;
        pub(super) const BE: u8 = 6;
        pub(super) const A: u8 = 7;
        pub(super) const L: u8 = 12;
        pub(super) const LE: u8 = 14;
    }

    /// A small assembler: memory operands are `[base + disp32]`.
    #[derive(Default)]
    struct Asm {
        c: Vec<u8>,
        labels: Vec<Option<usize>>,
        /// (position of a rel32, label).
        fix: Vec<(usize, usize)>,
        /// The jumps to an absolute address (`jmp_abs`): the position of
        /// each one's disp32, and the address. `Area::place` makes them.
        abs: Vec<(usize, usize)>,
    }

    impl Asm {
        fn label(&mut self) -> usize {
            self.labels.push(None);
            self.labels.len() - 1
        }
        fn bind(&mut self, l: usize) {
            self.labels[l] = Some(self.c.len());
        }
        #[inline]
        fn raw(&mut self, b: &[u8]) {
            self.c.extend_from_slice(b);
        }
        /// (The instruction is put together in a block of a fixed size and
        /// appended in one step: a template is some dozens of these, and
        /// an application's first request makes thousands of templates.)
        fn mem(&mut self, w: bool, opc: &[u8], reg: u8, base: u8, disp: i32) {
            let mut b = [0u8; 16];
            let mut n = 0;
            let rex = 0x40 | u8::from(w) << 3 | (reg >> 3) << 2 | (base >> 3);
            if rex != 0x40 {
                b[n] = rex;
                n += 1;
            }
            // (An opcode is one or two bytes here, three at most.)
            for &x in opc.iter().take(3) {
                b[n] = x;
                n += 1;
            }
            debug_assert!(opc.len() <= 3);
            b[n] = 0x80 | (reg & 7) << 3 | (base & 7);
            n += 1;
            if base & 7 == 4 {
                b[n] = 0x24;
                n += 1;
            }
            b[n..n + 4].copy_from_slice(&disp.to_le_bytes());
            n += 4;
            let len = self.c.len();
            self.c.extend_from_slice(&b);
            self.c.truncate(len + n);
        }
        fn load64(&mut self, reg: u8, base: u8, disp: i32) {
            self.mem(true, &[0x8B], reg, base, disp);
        }
        fn load32(&mut self, reg: u8, base: u8, disp: i32) {
            self.mem(false, &[0x8B], reg, base, disp);
        }
        fn load8(&mut self, reg: u8, base: u8, disp: i32) {
            self.mem(false, &[0x0F, 0xB6], reg, base, disp);
        }
        fn store64(&mut self, base: u8, disp: i32, reg: u8) {
            self.mem(true, &[0x89], reg, base, disp);
        }
        fn store32(&mut self, base: u8, disp: i32, reg: u8) {
            self.mem(false, &[0x89], reg, base, disp);
        }
        fn lea(&mut self, reg: u8, base: u8, disp: i32) {
            self.mem(true, &[0x8D], reg, base, disp);
        }
        fn test_mem32(&mut self, base: u8, disp: i32, imm: u32) {
            self.mem(false, &[0xF7], 0, base, disp);
            self.raw(&imm.to_le_bytes());
        }
        fn cmp_mem32(&mut self, base: u8, disp: i32, imm: u32) {
            self.mem(false, &[0x81], 7, base, disp);
            self.raw(&imm.to_le_bytes());
        }
        fn zero_mem64(&mut self, base: u8, disp: i32) {
            self.mem(true, &[0xC7], 0, base, disp);
            self.raw(&0u32.to_le_bytes());
        }
        fn jcc(&mut self, cond: u8, l: usize) {
            self.raw(&[0x0F, 0x80 + cond, 0, 0, 0, 0]);
            self.fix.push((self.c.len() - 4, l));
        }
        /// A register-to-register form `opc /r` (`reg` the source of a store form).
        fn rr(&mut self, w: bool, opc: u8, reg: u8, rm: u8) {
            let rex = 0x40 | u8::from(w) << 3 | (reg >> 3) << 2 | (rm >> 3);
            if rex != 0x40 {
                self.c.push(rex);
            }
            self.raw(&[opc, 0xC0 | (reg & 7) << 3 | (rm & 7)]);
        }
        fn shl(&mut self, reg: u8, n: u8) {
            self.raw(&[0x48 | (reg >> 3), 0xC1, 0xE0 | (reg & 7), n]);
        }
        fn cmp_mem8(&mut self, base: u8, disp: i32, imm: u8) {
            self.mem(false, &[0x80], 7, base, disp);
            self.raw(&[imm]);
        }
        fn zero_mem32(&mut self, base: u8, disp: i32) {
            self.mem(false, &[0xC7], 0, base, disp);
            self.raw(&0u32.to_le_bytes());
        }
        fn jmp(&mut self, l: usize) {
            self.raw(&[0xE9, 0, 0, 0, 0]);
            self.fix.push((self.c.len() - 4, l));
        }
        /// `jmp` to an absolute address: room for `jmp [rip + disp32]`.
        fn jmp_abs(&mut self, to: usize) {
            self.raw(&[0xFF, 0x25, 0, 0, 0, 0]);
            self.abs.push((self.c.len() - 4, to));
        }
        /// `ZEND_VM_NEXT_OPCODE`: `add r14, 32; jmp [r14]`.
        fn next_op(&mut self) {
            self.raw(&[0x49, 0x83, 0xC6, 0x20]);
            self.dispatch();
        }
        /// `jmp [r14]`.
        fn dispatch(&mut self) {
            self.raw(&[0x41, 0xFF, 0x26]);
        }
        /// Empties the assembler for the next template (its buffers kept).
        fn reset(&mut self) {
            self.c.clear();
            self.labels.clear();
            self.fix.clear();
            self.abs.clear();
        }
        /// Resolves the jumps within the template.
        fn finish(&mut self) -> Option<()> {
            // (Drained, not taken: the buffers serve the next template.)
            for (at, l) in self.fix.drain(..) {
                let to = self.labels[l]?;
                let rel = i32::try_from(to as i64 - (at as i64 + 4)).ok()?;
                self.c[at..at + 4].copy_from_slice(&rel.to_le_bytes());
            }
            Some(())
        }
    }

    const TI: i32 = TYPE_OFFSET as i32;
    const CALL_INFO: i32 = (offset_of!(ExecuteData, this) + offset_of!(RawZval, type_info)) as i32;
    const _: () = assert!(size_of::<ZendOp>() == 32 && size_of::<Value>() == 16);
    /// `GC_INFO` of an array's block.
    const ARR_GC: i32 = php_runtime::ZArray::GC_INFO_OFFSET as i32;
    /// An object's `oflags`: the block's 16-byte header, then its `ObjectData`.
    const OBJ_FLAGS: i32 = 16 + offset_of!(crate::object::ObjectData, flags) as i32;
    const _: () = assert!(align_of::<crate::object::ObjectData>() <= 16);
    /// An object's class (the `Rc`'s one word).
    const OBJ_CLASS: i32 = 16 + offset_of!(crate::object::ObjectData, class) as i32;
    const _: () = assert!(size_of::<std::rc::Rc<crate::class::Class>>() == 8);
    /// The first four bytes of an op array that has its templates: `ty`,
    /// `templated` and no `strikes`. (Another kind of function differs in
    /// the first.)
    const TEMPLATED_FUNCTION: u32 =
        u32::from_le_bytes([crate::zend_execute::ZEND_USER_FUNCTION, 1, 0, 0]);
    const _: () = {
        use crate::zend_execute::OpArray;
        assert!(
            offset_of!(OpArray, ty) == 0
                && offset_of!(OpArray, templated) == 1
                && offset_of!(OpArray, strikes) == 2
        );
    };

    /// With a collectable value's type in `al` and its block in `rcx`:
    /// to `l_no` unless it is an array that is buffered already (and, with
    /// `objects`, an object that is a possible root already).
    fn buffered_or(a: &mut Asm, objects: bool, l_no: usize) {
        let (l_obj, l_ok) = (a.label(), a.label());
        a.raw(&[0x3C, ty::ARRAY]);
        a.jcc(cc::NE, l_obj);
        a.test_mem32(RCX, ARR_GC, php_runtime::ZArray::GC_INFO_BUFFERED);
        a.jcc(cc::E, l_no);
        a.jmp(l_ok);
        a.bind(l_obj);
        if objects {
            a.raw(&[0x3C, ty::OBJECT]);
            a.jcc(cc::NE, l_no);
            a.test_mem32(RCX, OBJ_FLAGS, crate::object::oflags::GC_ROOTED);
            a.jcc(cc::E, l_no);
        } else {
            a.jmp(l_no);
        }
        a.bind(l_ok);
    }

    /// The code area: one mapping, filled from the start, never freed.
    /// Read-execute, but for the pages from `writable_from` on while
    /// templates are being written (see [`Area::protect`]).
    struct Area {
        base: *mut u8,
        len: usize,
        used: usize,
        /// The offset (of a page) from which the area is writable now.
        writable_from: Option<usize>,
        /// Templates by (opcode, operand kind, baked operands, fallback).
        made: HashMap<(u8, u8, [u32; 3], usize), usize>,
        /// The safe-point flag, when generated code can test it.
        due: Option<Due>,
        /// The assembler every template is built in.
        asm: Asm,
    }

    /// Where the safe-point flag is.
    #[derive(Clone, Copy)]
    enum Due {
        /// At an address.
        Abs(usize),
        /// At an offset from the thread pointer (`fs`).
        Tls(i32),
    }

    fn thread_pointer() -> usize {
        let tp: usize;
        // SAFETY: on x86-64 Linux `fs:0` holds the thread pointer.
        unsafe {
            std::arch::asm!("mov {}, fs:0", out(reg) tp, options(nostack, readonly, preserves_flags));
        }
        tp
    }

    /// The flag's place, if it is the same for every thread: an address,
    /// or a thread-local at one offset from the thread pointer here and on
    /// a second thread (static TLS).
    fn due() -> Option<Due> {
        let (at, tls) = crate::interrupt::due_flag();
        if !tls {
            return Some(Due::Abs(at));
        }
        let off = || {
            let (at, _) = crate::interrupt::due_flag();
            i32::try_from(at as i64 - thread_pointer() as i64).ok()
        };
        let here = off()?;
        let there = std::thread::spawn(off).join().ok()??;
        (here == there).then_some(Due::Tls(here))
    }

    /// Whether a boxed slice's first word is its data pointer (what
    /// generated code reads of `OpArray::cache`).
    fn boxed_slice_starts_with_ptr() -> bool {
        let b: Box<[std::cell::Cell<u64>]> = vec![std::cell::Cell::new(0); 3].into_boxed_slice();
        let p = b.as_ptr() as usize;
        // SAFETY: a boxed slice is two words.
        let words: [usize; 2] = unsafe { std::mem::transmute_copy(&b) };
        words[0] == p
    }
    // SAFETY: the mapping is only written under the mutex.
    unsafe impl Send for Area {}

    /// The size of a page of memory (x86-64 Linux).
    const PAGE: usize = 4096;

    static AREA: OnceLock<Option<Mutex<Area>>> = OnceLock::new();
    /// The code area's start and length, to tell a template's address
    /// without taking the lock.
    static RANGE: OnceLock<(usize, usize)> = OnceLock::new();

    /// `len` bytes for code, mapped within 2 GB of this program's code, so
    /// that templates and handlers reach each other with direct jumps;
    /// anywhere when there is no room near.
    fn map_code(len: usize) -> Option<*mut u8> {
        const MB: usize = 1 << 20;
        let map = |at: usize, flags: i32| {
            // SAFETY: a fresh private anonymous mapping, at a given address
            // only where nothing is mapped (`MAP_FIXED_NOREPLACE`).
            let p = unsafe {
                libc::mmap(
                    at as *mut libc::c_void,
                    len,
                    libc::PROT_READ | libc::PROT_EXEC,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | flags,
                    -1,
                    0,
                )
            };
            (p != libc::MAP_FAILED).then_some(p)
        };
        let here: fn(usize) -> Option<*mut u8> = map_code;
        let here = here as usize & !(2 * MB - 1);
        // Below the program first; one linked low (non-PIE) has no room
        // there. Above it, far enough up to leave the heap (`brk`), which
        // starts behind the program, room to grow.
        let below = [4, 16, 64, 256].map(|mb| here.checked_sub(mb * MB));
        let above = [1024, 1280, 1536].map(|mb| here.checked_add(mb * MB));
        for at in below.into_iter().chain(above).flatten() {
            if at < MB {
                continue;
            }
            match map(at, libc::MAP_FIXED_NOREPLACE) {
                Some(p) if p as usize == at => return Some(p.cast()),
                // (A kernel before 4.17 takes the address as a hint.)
                // SAFETY: the mapping just made, which nothing uses.
                Some(p) => unsafe {
                    libc::munmap(p, len);
                },
                None => {}
            }
        }
        map(0, 0).map(<*mut libc::c_void>::cast)
    }

    fn area() -> Option<&'static Mutex<Area>> {
        AREA.get_or_init(|| {
            let len = 4 << 20;
            let base = map_code(len)?;
            let _ = RANGE.set((base as usize, len));
            Some(Mutex::new(Area {
                base,
                len,
                used: 0,
                writable_from: None,
                made: HashMap::default(),
                asm: Asm::default(),
                due: if boxed_slice_starts_with_ptr() {
                    due()
                } else {
                    None
                },
            }))
        })
        .as_ref()
    }

    /// `ZEND_RECV` of argument `arg_num` into slot `result`: the argument
    /// was passed and its type bit is in the op's mask (`op2`, read from
    /// the op: it is set after the handlers are); else `slow`.
    /// Where an operand of type `t` lies: a slot of the frame, or a literal
    /// at its offset from the op.
    fn place(t: u8, node: u32) -> Option<(u8, i32)> {
        match t {
            IS_CV | IS_TMP_VAR | IS_VAR => Some((R13, node as i32)),
            IS_CONST => Some((R14, node as i32)),
            _ => None,
        }
    }

    /// To `l` unless the value at `at` is an int.
    fn int_or(a: &mut Asm, at: (u8, i32), l: usize) {
        a.cmp_mem8(at.0, at.1 + TI, ty::LONG);
        a.jcc(cc::NE, l);
    }

    /// The flags of "a safe point is due" (`ne`: it is).
    fn due_test(a: &mut Asm, due: Due) {
        match due {
            Due::Abs(at) => {
                a.raw(&[0x48, 0xBE]); // mov rsi, imm64
                a.raw(&(at as u64).to_le_bytes());
                a.raw(&[0x80, 0x3E, 0x00]); // cmp byte [rsi], 0
            }
            Due::Tls(off) => {
                a.raw(&[0x64, 0x80, 0x3C, 0x25]); // cmp byte fs:[off], 0
                a.raw(&off.to_le_bytes());
                a.raw(&[0x00]);
            }
        }
    }

    /// The number at `at` as a double in `xmm`: a double, or an int
    /// converted (`(double) Z_LVAL_P(op)`); to `l` if it is neither.
    fn load_num(a: &mut Asm, xmm: u8, at: (u8, i32), l: usize) {
        let (l_double, l_done) = (a.label(), a.label());
        a.cmp_mem8(at.0, at.1 + TI, ty::DOUBLE);
        a.jcc(cc::E, l_double);
        a.cmp_mem8(at.0, at.1 + TI, ty::LONG);
        a.jcc(cc::NE, l);
        a.raw(&[0xF2]);
        a.mem(true, &[0x0F, 0x2A], xmm, at.0, at.1); // cvtsi2sd xmm, [at]
        a.jmp(l_done);
        a.bind(l_double);
        a.raw(&[0xF2]);
        a.mem(false, &[0x0F, 0x10], xmm, at.0, at.1); // movsd xmm, [at]
        a.bind(l_done);
    }

    /// `[r13 + dst] = x <opc> y` of two numbers that are not both ints, as
    /// doubles; to `l` if one is no number.
    fn float_op(
        a: &mut Asm,
        opc: u8,
        x: (u8, i32),
        y: (u8, i32),
        dst: i32,
        l: usize,
    ) -> Option<()> {
        load_num(a, 0, x, l);
        load_num(a, 1, y, l);
        a.raw(&[
            0xF2,
            0x0F,
            match opc {
                op::ADD => 0x58,
                op::SUB => 0x5C,
                op::MUL => 0x59,
                _ => return None,
            },
            0xC1,
        ]); // addsd/subsd/mulsd xmm0, xmm1
        a.raw(&[0xF2]);
        a.mem(false, &[0x0F, 0x11], 0, R13, dst); // movsd [dst], xmm0
        a.mem(false, &[0xC7], 0, R13, dst + TI);
        a.raw(&u32::from(ty::DOUBLE).to_le_bytes());
        a.next_op();
        Some(())
    }

    /// `rax = rax <opc> [at]` of two ints, to `l` on overflow
    /// (`fast_long_add_function` and its like: the double is the handler's).
    fn int_op(a: &mut Asm, opc: u8, at: (u8, i32), l: usize) -> Option<()> {
        match opc {
            op::ADD => a.mem(true, &[0x03], RAX, at.0, at.1),
            op::SUB => a.mem(true, &[0x2B], RAX, at.0, at.1),
            op::MUL => a.mem(true, &[0x0F, 0xAF], RAX, at.0, at.1),
            _ => return None,
        }
        a.jcc(cc::O, l);
        Some(())
    }

    /// `ZEND_PRE_INC`, `ZEND_PRE_DEC`, `ZEND_POST_INC`, `ZEND_POST_DEC` of a
    /// compiled variable holding an int that does not overflow; `result`
    /// the slot of a post form's old value.
    fn inc_dec_code(
        a: &mut Asm,
        opcode: u8,
        var: u32,
        result: Option<u32>,
        slow: usize,
    ) -> Option<()> {
        a.reset();
        let l_slow = a.label();
        let at = (R13, var as i32);
        int_or(a, at, l_slow);
        a.load64(RAX, at.0, at.1);
        if result.is_some() {
            a.rr(true, 0x89, RAX, RCX); // mov rcx, rax
        }
        if opcode == op::PRE_INC || opcode == op::POST_INC {
            a.raw(&[0x48, 0x83, 0xC0, 0x01]); // add rax, 1
        } else {
            a.raw(&[0x48, 0x83, 0xE8, 0x01]); // sub rax, 1
        }
        a.jcc(cc::O, l_slow);
        a.store64(at.0, at.1, RAX);
        if let Some(r) = result {
            a.store64(R13, r as i32, RCX);
            a.mem(false, &[0xC7], 0, R13, r as i32 + TI);
            a.raw(&u32::from(ty::LONG).to_le_bytes());
        }
        a.next_op();
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    /// `ZEND_ADD`, `ZEND_SUB`, `ZEND_MUL` of two ints into a temporary.
    fn arith_code(a: &mut Asm, opcode: u8, types: u8, v: [u32; 3], slow: usize) -> Option<()> {
        let (x, y) = (place(types & 15, v[0])?, place(types >> 4, v[1])?);
        a.reset();
        let (l_slow, l_float) = (a.label(), a.label());
        int_or(a, x, l_float);
        int_or(a, y, l_float);
        a.load64(RAX, x.0, x.1);
        int_op(a, opcode, y, l_slow)?;
        a.store64(R13, v[2] as i32, RAX);
        a.mem(false, &[0xC7], 0, R13, v[2] as i32 + TI);
        a.raw(&u32::from(ty::LONG).to_le_bytes());
        a.next_op();
        a.bind(l_float);
        float_op(a, opcode, x, y, v[2] as i32, l_slow)?;
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    /// `ZEND_ASSIGN_OP` (`+=`, `-=`, `*=`) of a compiled variable holding an
    /// int with an int, the result unused.
    fn assign_op_code(
        a: &mut Asm,
        binop: u8,
        t2: u8,
        var: u32,
        value: u32,
        slow: usize,
    ) -> Option<()> {
        let (x, y) = ((R13, var as i32), place(t2, value)?);
        a.reset();
        let (l_slow, l_float) = (a.label(), a.label());
        int_or(a, x, l_float);
        int_or(a, y, l_float);
        a.load64(RAX, x.0, x.1);
        int_op(a, binop, y, l_slow)?;
        a.store64(x.0, x.1, RAX);
        a.next_op();
        a.bind(l_float);
        float_op(a, binop, x, y, x.1, l_slow)?;
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    /// With the flags of a comparison: the bool of `holds` into the slot
    /// `result`, then the next op.
    fn bool_result(a: &mut Asm, holds: u8, result: i32) {
        a.raw(&[0x0F, 0x90 + holds, 0xC0]); // setcc al
        a.raw(&[0x0F, 0xB6, 0xC0]); // movzx eax, al
        a.raw(&[0x83, 0xC0, ty::FALSE]); // add eax, IS_FALSE
        a.store32(R13, result + TI, RAX);
        a.next_op();
    }

    /// A comparison of two ints with the jump after it (a smart branch;
    /// `jmpnz`: the jump is `ZEND_JMPNZ`): the op after the jump, or the
    /// jump's target after the test for a due safe point.
    fn compare_code(
        a: &mut Asm,
        opcode: u8,
        types: u8,
        v: [u32; 3],
        slow: usize,
        h: &Handlers,
        due: Due,
    ) -> Option<()> {
        let (lhs, rhs) = (place(types & 15, v[0])?, place(types >> 4, v[1])?);
        let holds = match opcode {
            op::IS_EQUAL => cc::E,
            op::IS_NOT_EQUAL => cc::NE,
            op::IS_SMALLER => cc::L,
            op::IS_SMALLER_OR_EQUAL => cc::LE,
            _ => return None,
        };
        let (mode, result) = (v[2] & 3, (v[2] >> 2) as i32);
        let jmpnz = mode == 1;
        a.reset();
        let (l_slow, l_taken, l_int) = (a.label(), a.label(), a.label());
        // (`==` and `!=` of doubles are the handler's: the unordered case.)
        let ordered = matches!(opcode, op::IS_SMALLER | op::IS_SMALLER_OR_EQUAL);
        let l_float = if ordered { a.label() } else { l_slow };
        int_or(a, lhs, l_float);
        int_or(a, rhs, l_float);
        a.load64(RAX, lhs.0, lhs.1);
        a.mem(true, &[0x3B], RAX, rhs.0, rhs.1); // cmp rax, [rhs]
        if mode == 2 {
            bool_result(a, holds, result);
        } else {
            a.jcc(if jmpnz { holds } else { holds ^ 1 }, l_taken);
            a.raw(&[0x49, 0x83, 0xC6, 0x40]); // add r14, 64
            a.dispatch();
        }
        if ordered {
            // `rhs > lhs` (above) or `rhs >= lhs` (above or equal): false
            // of a NAN, as the comparison is.
            a.bind(l_float);
            load_num(a, 0, lhs, l_slow);
            load_num(a, 1, rhs, l_slow);
            a.raw(&[0x66, 0x0F, 0x2E, 0xC8]); // ucomisd xmm1, xmm0
            let holds = if opcode == op::IS_SMALLER {
                cc::A
            } else {
                cc::AE
            };
            if mode == 2 {
                bool_result(a, holds, result);
            } else {
                a.jcc(if jmpnz { holds } else { holds ^ 1 }, l_taken);
                a.raw(&[0x49, 0x83, 0xC6, 0x40]); // add r14, 64
                a.dispatch();
            }
        }
        a.bind(l_taken);
        // `OP_JMP_ADDR(opline + 1, (opline + 1)->op2)`.
        a.mem(true, &[0x63], RAX, R14, 32 + offset_of!(ZendOp, op2) as i32); // movsxd
        a.raw(&[0x4D, 0x8D, 0x74, 0x06, 0x20]); // lea r14, [r14 + rax + 32]
        due_test(a, due);
        a.jcc(cc::NE, l_int);
        a.dispatch();
        a.bind(l_int);
        a.jmp_abs(h.interrupt);
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    /// The jump of the op in r14 by the offset in its operand at `node`
    /// (`OP_JMP_ADDR`), after the test for a due safe point.
    fn jump_by(a: &mut Asm, node: i32, h: &Handlers, due: Due) {
        let l_int = a.label();
        a.mem(true, &[0x63], RAX, R14, node); // movsxd rax, [r14 + node]
        a.raw(&[0x49, 0x01, 0xC6]); // add r14, rax
        due_test(a, due);
        a.jcc(cc::NE, l_int);
        a.dispatch();
        a.bind(l_int);
        a.jmp_abs(h.interrupt);
    }

    /// `ZEND_JMP`.
    fn jmp_code(a: &mut Asm, h: &Handlers, due: Due) -> Option<()> {
        a.reset();
        jump_by(a, offset_of!(ZendOp, op1) as i32, h, due);
        a.finish()
    }

    /// `ZEND_JMPZ` (`z`) and `ZEND_JMPNZ` of a slot holding a bool, null or
    /// an int (an undefined variable and every other type: the handler's).
    fn jmpz_code(
        a: &mut Asm,
        z: bool,
        cv: bool,
        var: u32,
        slow: usize,
        h: &Handlers,
        due: Due,
    ) -> Option<()> {
        a.reset();
        let (l_slow, l_true, l_more, l_false) = (a.label(), a.label(), a.label(), a.label());
        a.load8(RAX, R13, var as i32 + TI);
        a.raw(&[0x3C, ty::TRUE]); // cmp al, IS_TRUE
        a.jcc(cc::E, l_true);
        a.jcc(cc::A, l_more);
        if cv {
            a.raw(&[0x85, 0xC0]); // test eax, eax
            a.jcc(cc::E, l_slow);
        }
        a.bind(l_false);
        if z {
            jump_by(a, offset_of!(ZendOp, op2) as i32, h, due);
        } else {
            a.next_op();
        }
        a.bind(l_more);
        a.raw(&[0x3C, ty::LONG]); // cmp al, IS_LONG
        a.jcc(cc::NE, l_slow);
        a.mem(true, &[0x83], 7, R13, var as i32);
        a.raw(&[0x00]); // cmp qword [var], 0
        a.jcc(cc::E, l_false);
        a.bind(l_true);
        if z {
            a.next_op();
        } else {
            jump_by(a, offset_of!(ZendOp, op2) as i32, h, due);
        }
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    /// `ZEND_ASSIGN` to a compiled variable holding nothing counted, the
    /// result unused: of a temporary as it is, of a literal or a defined
    /// variable holding nothing counted.
    fn assign_code(a: &mut Asm, t2: u8, var: u32, value: u32, slow: usize) -> Option<()> {
        let (to, from) = ((R13, var as i32), place(t2, value)?);
        a.reset();
        let l_slow = a.label();
        // `SAVE_OPLINE()`, as the handler's first step.
        a.store64(R13, offset_of!(ExecuteData, opline) as i32, R14);
        a.mem(false, &[0xF6], 0, to.0, to.1 + TI + 1);
        a.raw(&[IS_TYPE_REFCOUNTED]); // test byte [to.flags], IS_TYPE_REFCOUNTED
        a.jcc(cc::NE, l_slow);
        if t2 != IS_TMP_VAR {
            a.mem(false, &[0xF6], 0, from.0, from.1 + TI + 1);
            a.raw(&[IS_TYPE_REFCOUNTED]);
            a.jcc(cc::NE, l_slow);
        }
        if t2 == IS_CV {
            a.cmp_mem8(from.0, from.1 + TI, ty::UNDEF);
            a.jcc(cc::E, l_slow);
        }
        a.load64(RAX, from.0, from.1);
        a.load32(RCX, from.0, from.1 + TI);
        a.store64(to.0, to.1, RAX);
        a.store32(to.0, to.1 + TI, RCX);
        a.next_op();
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    /// What a `ZEND_RECV` with the type mask `mask` tests of a passed
    /// argument, in four bits: 0 nothing (every type), 15 "no reference"
    /// (`mixed`), a type's number for a mask of that one type; `None` for
    /// any other mask (its template tests the mask).
    fn recv_check(mask: u32) -> Option<u32> {
        let m = mask & 0x7fe;
        if m == 0x7fe {
            Some(0)
        } else if m == 0x3fe {
            Some(15)
        } else if m.is_power_of_two() {
            Some(m.trailing_zeros())
        } else {
            None
        }
    }

    /// The run of `ZEND_RECV`s from `ops[0]` on (consecutive parameters in
    /// consecutive slots, each with a [`recv_check`], eight at most): its
    /// length and the checks, four bits each. `None` if `ops[0]` has none.
    fn recv_run(ops: &[ZendOp]) -> Option<(u32, u32)> {
        let first = ops.first()?;
        // (The template's key holds the parameter's number in 16 bits.)
        if first.op1 > 0xff00 {
            return None;
        }
        let (mut n, mut checks) = (0u32, 0u32);
        for o in ops.iter().take(8) {
            if o.opcode != op::RECV || o.op1 != first.op1 + n || o.result != first.result + 16 * n {
                break;
            }
            let Some(c) = recv_check(o.op2) else { break };
            checks |= c << (4 * n);
            n += 1;
        }
        (n > 0).then_some((n, checks))
    }

    /// A run of `n` `ZEND_RECV`s as one template (the parameters from
    /// `arg_num` on, the first in the slot `result`, `checks` of
    /// [`recv_run`]): all passed and each of its type, the op after the
    /// run; an argument of another type, that parameter's own op; fewer
    /// arguments, the first op's handler.
    fn recv_run_code(
        a: &mut Asm,
        arg_num: u32,
        n: u32,
        result: u32,
        checks: u32,
        slow: usize,
    ) -> Option<()> {
        let num_args = (offset_of!(ExecuteData, this) + offset_of!(RawZval, num_args)) as i32;
        a.reset();
        let l_slow = a.label();
        let own: Vec<usize> = (0..n)
            .map(|i| if i == 0 { l_slow } else { a.label() })
            .collect();
        a.cmp_mem32(R13, num_args, arg_num + n - 1);
        a.jcc(cc::B, l_slow);
        for i in 0..n {
            let ty_at = (result + 16 * i) as i32 + TI;
            match checks >> (4 * i) & 15 {
                0 => {}
                15 => {
                    a.cmp_mem8(R13, ty_at, ty::REFERENCE);
                    a.jcc(cc::E, own[i as usize]);
                }
                t => {
                    a.cmp_mem8(R13, ty_at, t as u8);
                    a.jcc(cc::NE, own[i as usize]);
                }
            }
        }
        a.raw(&[0x49, 0x81, 0xC6]); // add r14, 32 * n
        a.raw(&(32 * n).to_le_bytes());
        a.dispatch();
        for i in 1..n {
            a.bind(own[i as usize]);
            a.raw(&[0x49, 0x81, 0xC6]); // add r14, 32 * i
            a.raw(&(32 * i).to_le_bytes());
            a.dispatch();
        }
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    fn recv_code(a: &mut Asm, arg_num: u32, result: u32, slow: usize) -> Option<()> {
        let num_args = (offset_of!(ExecuteData, this) + offset_of!(RawZval, num_args)) as i32;
        a.reset();
        let l_slow = a.label();
        a.cmp_mem32(R13, num_args, arg_num);
        a.jcc(cc::B, l_slow);
        a.load8(RCX, R13, result as i32 + TI);
        a.load32(RAX, R14, offset_of!(ZendOp, op2) as i32);
        a.raw(&[0x0F, 0xA3, 0xC8]); // bt eax, ecx
        a.jcc(cc::AE, l_slow);
        a.next_op();
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    /// `i_free_compiled_variables` of `last_var` variables but the one at
    /// `skip`: a count above one goes down (of an array or object only when
    /// it is buffered already); the rest is the handler's, from that
    /// variable on (`resumes`: the exit's label and the variable).
    fn free_cvs(a: &mut Asm, last_var: u32, skip: Option<i32>, resumes: &mut Vec<(usize, i32)>) {
        for i in 0..last_var {
            let at = ((CALL_FRAME_SLOT + i as usize) * size_of::<Value>()) as i32;
            if skip == Some(at) {
                continue;
            }
            let (l_next, l_out) = (a.label(), a.label());
            a.load32(RAX, R13, at + TI);
            a.raw(&[0xF6, 0xC4, IS_TYPE_REFCOUNTED]);
            a.jcc(cc::E, l_next);
            a.load64(RCX, R13, at);
            a.load32(RDX, RCX, 0);
            a.raw(&[0x83, 0xFA, 0x01]); // cmp edx, 1
            a.jcc(cc::BE, l_out);
            let l_dec = a.label();
            a.raw(&[0xF6, 0xC4, IS_TYPE_COLLECTABLE]);
            a.jcc(cc::E, l_dec);
            buffered_or(a, true, l_out);
            a.bind(l_dec);
            a.raw(&[0xFF, 0xCA]); // dec edx
            a.store32(RCX, 0, RDX);
            a.bind(l_next);
            resumes.push((l_out, at));
        }
    }

    /// `ZEND_RECV_INIT` of an argument that was passed and whose type bit
    /// is in `mask` (the parameter's, all bits without a type): nothing to
    /// do; a missing argument's default and the rest are `slow`'s.
    fn recv_init_code(
        a: &mut Asm,
        arg_num: u32,
        result: u32,
        mask: u32,
        slow: usize,
    ) -> Option<()> {
        let num_args = (offset_of!(ExecuteData, this) + offset_of!(RawZval, num_args)) as i32;
        a.reset();
        let l_slow = a.label();
        a.cmp_mem32(R13, num_args, arg_num);
        a.jcc(cc::B, l_slow);
        if mask != u32::MAX {
            a.load8(RCX, R13, result as i32 + TI);
            a.raw(&[0xB8]); // mov eax, mask
            a.raw(&mask.to_le_bytes());
            a.raw(&[0x0F, 0xA3, 0xC8]); // bt eax, ecx
            a.jcc(cc::AE, l_slow);
        }
        a.next_op();
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    /// `ZEND_INIT_FCALL_BY_NAME` and `ZEND_INIT_NS_FCALL_BY_NAME` at a site
    /// whose cache has the function, the frame (sized from the function, as
    /// `zend_vm_calc_used_stack` does) fitting the stack's page: the frame
    /// pushed; else `slow`.
    fn init_by_name_code(a: &mut Asm, cache: u32, argc: u32, slow: usize) -> Option<()> {
        use crate::zend_execute::OpArray;
        const THIS: i32 = offset_of!(ExecuteData, this) as i32;
        const EX_CALL: i32 = offset_of!(ExecuteData, call) as i32;
        a.reset();
        let (l_slow, l_internal, l_have, l_min) = (a.label(), a.label(), a.label(), a.label());
        let slots = argc.checked_add(CALL_FRAME_SLOT as u32)?;
        a.load64(RAX, R13, offset_of!(ExecuteData, run_time_cache) as i32);
        a.load64(RAX, RAX, cache as i32);
        a.raw(&[0x48, 0x85, 0xC0]); // test rax, rax
        a.jcc(cc::E, l_slow);
        a.cmp_mem8(RAX, 0, crate::zend_execute::ZEND_INTERNAL_FUNCTION);
        a.jcc(cc::E, l_internal);
        // `argc + T + last_var - min(num_args, argc)` slots after the header.
        a.load32(RSI, RAX, offset_of!(OpArray, num_args) as i32);
        a.raw(&[0x81, 0xFE]); // cmp esi, argc
        a.raw(&argc.to_le_bytes());
        a.jcc(cc::BE, l_min);
        a.raw(&[0xBE]); // mov esi, argc
        a.raw(&argc.to_le_bytes());
        a.bind(l_min);
        a.load32(RCX, RAX, offset_of!(OpArray, t) as i32);
        a.mem(
            false,
            &[0x03],
            RCX,
            RAX,
            offset_of!(OpArray, last_var) as i32,
        ); // add ecx, [..]
        a.raw(&[0x29, 0xF1]); // sub ecx, esi
        a.raw(&[0x81, 0xC1]); // add ecx, slots
        a.raw(&slots.to_le_bytes());
        a.jmp(l_have);
        a.bind(l_internal);
        a.raw(&[0xB9]); // mov ecx, slots
        a.raw(&slots.to_le_bytes());
        a.bind(l_have);
        a.shl(RCX, 4);
        a.load64(RDI, R12, offset_of!(crate::vm::Vm, vm_stack) as i32);
        a.load64(RDX, RDI, VmStack::TOP_OFFSET as i32);
        a.load64(R8, RDI, VmStack::END_OFFSET as i32);
        a.rr(true, 0x29, RDX, R8); // sub r8, rdx
        a.raw(&[0x49, 0x39, 0xC8]); // cmp r8, rcx
        a.jcc(cc::B, l_slow);
        a.raw(&[0x48, 0x8D, 0x34, 0x0A]); // lea rsi, [rdx + rcx]
        a.store64(RDI, VmStack::TOP_OFFSET as i32, RSI);
        a.store64(RDX, offset_of!(ExecuteData, func) as i32, RAX);
        a.zero_mem64(RDX, THIS);
        a.zero_mem32(RDX, CALL_INFO);
        a.mem(
            false,
            &[0xC7],
            0,
            RDX,
            THIS + offset_of!(RawZval, num_args) as i32,
        );
        a.raw(&argc.to_le_bytes());
        a.load64(RSI, R13, EX_CALL);
        a.store64(RDX, offset_of!(ExecuteData, prev_execute_data) as i32, RSI);
        a.store64(R13, EX_CALL, RDX);
        a.next_op();
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    /// `ZEND_INIT_FCALL` at a site whose cache has the function, the frame
    /// (`used` bytes) fitting the stack's page: the frame pushed; else `slow`.
    fn init_fcall_code(a: &mut Asm, used: u32, cache: u32, argc: u32, slow: usize) -> Option<()> {
        const THIS: i32 = offset_of!(ExecuteData, this) as i32;
        const EX_CALL: i32 = offset_of!(ExecuteData, call) as i32;
        a.reset();
        let l_slow = a.label();
        a.load64(RAX, R13, offset_of!(ExecuteData, run_time_cache) as i32);
        a.load64(RAX, RAX, cache as i32);
        a.raw(&[0x48, 0x85, 0xC0]); // test rax, rax
        a.jcc(cc::E, l_slow);
        a.load64(RDI, R12, offset_of!(crate::vm::Vm, vm_stack) as i32);
        a.load64(RDX, RDI, VmStack::TOP_OFFSET as i32);
        a.load64(R8, RDI, VmStack::END_OFFSET as i32);
        a.rr(true, 0x29, RDX, R8); // sub r8, rdx
        a.raw(&[0x49, 0x81, 0xF8]); // cmp r8, used
        a.raw(&i32::try_from(used).ok()?.to_le_bytes());
        a.jcc(cc::B, l_slow);
        a.lea(RSI, RDX, used as i32);
        a.store64(RDI, VmStack::TOP_OFFSET as i32, RSI);
        a.store64(RDX, offset_of!(ExecuteData, func) as i32, RAX);
        a.zero_mem64(RDX, THIS);
        a.zero_mem32(RDX, CALL_INFO);
        a.mem(
            false,
            &[0xC7],
            0,
            RDX,
            THIS + offset_of!(RawZval, num_args) as i32,
        );
        a.raw(&argc.to_le_bytes());
        a.load64(RSI, R13, EX_CALL);
        a.store64(RDX, offset_of!(ExecuteData, prev_execute_data) as i32, RSI);
        a.store64(R13, EX_CALL, RDX);
        a.next_op();
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    /// `ZEND_RETURN` (a result wanted or not), and the leave of a plain frame
    /// (`zend_leave_helper`'s fast path) with `last_var` compiled variables:
    /// what `Return` and `LeaveFast` do without a call. `slow` (the op's
    /// handler) while nothing is changed; then the leave's own exits.
    fn return_code(
        a: &mut Asm,
        kind: u8,
        op1: u32,
        tail: usize,
        tail_all: usize,
        slow: usize,
    ) -> Option<()> {
        a.reset();
        let (l_slow, l_noret, l_cvs) = (a.label(), a.label(), a.label());
        let src = op1 as i32;
        a.load64(RDX, R13, offset_of!(ExecuteData, return_value) as i32);
        a.raw(&[0x48, 0x85, 0xD2]); // test rdx, rdx
        a.jcc(cc::E, l_noret);
        a.test_mem32(
            R13,
            CALL_INFO,
            call_info::CODE
                | call_info::TOP
                | call_info::HAS_SYMBOL_TABLE
                | call_info::FREE_EXTRA_ARGS
                | call_info::ALLOCATED
                | call_info::HAS_EXTRA_NAMED_PARAMS,
        );
        a.jcc(cc::NE, l_slow);
        let base = if kind == IS_CONST { R14 } else { R13 };
        a.load64(RAX, base, src + TI);
        match kind {
            IS_CV => {
                a.raw(&[0x84, 0xC0]); // test al, al (undefined)
                a.jcc(cc::E, l_slow);
                a.raw(&[0x3C, ty::REFERENCE]); // cmp al, IS_REFERENCE
                a.jcc(cc::E, l_slow);
                // (An array or object may have to become a possible root.)
                let l_ok = a.label();
                a.raw(&[0xF6, 0xC4, IS_TYPE_COLLECTABLE]); // test ah, ..
                a.jcc(cc::E, l_ok);
                a.load64(RCX, R13, src);
                buffered_or(a, false, l_slow);
                a.bind(l_ok);
            }
            IS_TMP_VAR => {
                a.raw(&[0x3C, ty::REFERENCE]);
                a.jcc(cc::E, l_slow);
            }
            _ => {
                a.raw(&[0xF6, 0xC4, IS_TYPE_REFCOUNTED]);
                a.jcc(cc::NE, l_slow);
            }
        }
        a.load64(RCX, base, src);
        a.store64(RDX, 0, RCX);
        a.store64(RDX, TI, RAX);
        if kind != IS_CONST {
            a.zero_mem64(R13, src + TI);
        }
        // The variables' release and the leave: code shared by the returns
        // of every function with as many variables.
        a.bind(l_cvs);
        a.jmp_abs(tail);
        // No result wanted: nothing to store (a counted temporary is the
        // handler's to release).
        a.bind(l_noret);
        a.test_mem32(
            R13,
            CALL_INFO,
            call_info::CODE
                | call_info::TOP
                | call_info::HAS_SYMBOL_TABLE
                | call_info::FREE_EXTRA_ARGS
                | call_info::ALLOCATED
                | call_info::HAS_EXTRA_NAMED_PARAMS,
        );
        a.jcc(cc::NE, l_slow);
        match kind {
            IS_CV => {
                a.load32(RAX, R13, src + TI);
                a.raw(&[0x84, 0xC0]); // test al, al
                a.jcc(cc::E, l_slow);
                a.jmp_abs(tail_all);
            }
            IS_TMP_VAR => {
                a.load32(RAX, R13, src + TI);
                a.raw(&[0xF6, 0xC4, IS_TYPE_REFCOUNTED]);
                a.jcc(cc::NE, l_slow);
                a.zero_mem64(R13, src + TI);
                a.jmp(l_cvs);
            }
            _ => a.jmp(l_cvs),
        }
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    /// The rest of a plain frame's leave after the result is stored: the
    /// `last_var` compiled variables released (but the one at `skip`, moved
    /// into the result), `$this` or the closure let go, and the caller
    /// resumed. Its exits are the leave's own.
    fn leave_code(a: &mut Asm, last_var: u32, skip: Option<i32>, h: &Handlers) -> Option<()> {
        a.reset();
        let (l_resume, l_after, l_leave) = (a.label(), a.label(), a.label());
        let mut resumes = Vec::new();
        free_cvs(a, last_var, skip, &mut resumes);
        // `OBJ_RELEASE(Z_OBJ(EX(This)))` of an object that stays and is a
        // possible root already; a closure's and the rest are the handler's.
        a.test_mem32(R13, CALL_INFO, call_info::RELEASE_THIS | call_info::CLOSURE);
        a.jcc(cc::E, l_leave);
        let l_closure = a.label();
        a.test_mem32(R13, CALL_INFO, call_info::CLOSURE);
        a.jcc(cc::NE, l_closure);
        a.load64(RCX, R13, offset_of!(ExecuteData, this) as i32);
        a.load32(RDX, RCX, 0);
        a.raw(&[0x83, 0xFA, 0x01]); // cmp edx, 1
        a.jcc(cc::BE, l_after);
        a.raw(&[0xFF, 0xCA]); // dec edx
        a.store32(RCX, 0, RDX);
        // (Not a possible root yet: it becomes one, and a collection that
        // this makes due runs before the caller goes on.)
        let l_root = a.label();
        a.test_mem32(RCX, OBJ_FLAGS, crate::object::oflags::GC_ROOTED);
        a.jcc(cc::E, l_root);
        a.bind(l_leave);
        // `EG(current_execute_data) = EX(prev_execute_data)`, the block
        // popped, `LOAD_NEXT_OPLINE`, `ZEND_VM_LEAVE`.
        a.load64(RAX, R13, offset_of!(ExecuteData, prev_execute_data) as i32);
        a.store64(
            R12,
            offset_of!(crate::vm::Vm, current_execute_data) as i32,
            RAX,
        );
        a.load64(RCX, R12, offset_of!(crate::vm::Vm, vm_stack) as i32);
        a.store64(RCX, VmStack::TOP_OFFSET as i32, R13);
        a.raw(&[0x49, 0x89, 0xC5]); // mov r13, rax
        a.load64(R14, R13, offset_of!(ExecuteData, opline) as i32);
        a.next_op();
        // The call's hold on its closure: counted down when the closure
        // stays and is a possible root already.
        a.bind(l_closure);
        a.load64(RAX, R13, offset_of!(ExecuteData, func) as i32);
        a.load64(
            RCX,
            RAX,
            offset_of!(crate::zend_execute::OpArray, closure_obj) as i32,
        );
        a.load32(RDX, RCX, 0);
        a.raw(&[0x83, 0xFA, 0x01]); // cmp edx, 1
        a.jcc(cc::BE, l_after);
        a.test_mem32(RCX, OBJ_FLAGS, crate::object::oflags::GC_ROOTED);
        a.jcc(cc::E, l_after);
        a.raw(&[0xFF, 0xCA]); // dec edx
        a.store32(RCX, 0, RDX);
        a.jmp(l_leave);
        for (l, at) in resumes {
            a.bind(l);
            a.lea(RAX, R13, at);
            a.jmp(l_resume);
        }
        a.bind(l_resume);
        a.store64(R13, offset_of!(ExecuteData, opline) as i32, RAX);
        a.jmp_abs(h.leave_resume);
        a.bind(l_after);
        a.jmp_abs(h.leave_after);
        a.bind(l_root);
        a.jmp_abs(h.leave_root_this);
        a.finish()
    }

    /// `ZEND_SEND_VAL` of a literal that is not counted or of a temporary,
    /// `ZEND_SEND_VAR` of a compiled variable that is defined and no
    /// reference, and `ZEND_SEND_VAR_EX` of one for a parameter `arg_num`
    /// the callee's `ref_args` word says is by value; else `slow`.
    fn send_code(
        a: &mut Asm,
        opcode: u8,
        kind: u8,
        op1: u32,
        result: u32,
        arg_num: u32,
        slow: usize,
    ) -> Option<()> {
        a.reset();
        let l_slow = a.label();
        let (src, dst) = (op1 as i32, result as i32);
        a.load64(RDX, R13, offset_of!(ExecuteData, call) as i32);
        if opcode == op::SEND_VAR_EX || opcode == op::SEND_VAL_EX {
            a.load64(RAX, RDX, offset_of!(ExecuteData, func) as i32);
            a.mem(false, &[0x80], 7, RAX, 0); // cmp byte [rax], ZEND_USER_FUNCTION
            a.raw(&[crate::zend_execute::ZEND_USER_FUNCTION]);
            a.jcc(cc::A, l_slow);
            a.load64(RCX, RAX, 8);
            a.raw(&[
                0x48,
                0x0F,
                0xBA,
                0xE1,
                u8::try_from(arg_num.checked_sub(1)?).ok()?,
            ]); // bt rcx, n
            a.jcc(cc::B, l_slow);
        }
        match (opcode, kind) {
            (op::SEND_VAL, IS_CONST) => {
                a.load32(RAX, R14, src + TI);
                a.raw(&[0xF6, 0xC4, IS_TYPE_REFCOUNTED]);
                a.jcc(cc::NE, l_slow);
                a.load64(RCX, R14, src);
                a.store64(RDX, dst, RCX);
                a.store32(RDX, dst + TI, RAX);
            }
            (op::SEND_VAL_EX, IS_CONST) => {
                // `ZVAL_COPY`.
                let l_done = a.label();
                a.load32(RAX, R14, src + TI);
                a.load64(RCX, R14, src);
                a.store64(RDX, dst, RCX);
                a.store32(RDX, dst + TI, RAX);
                a.raw(&[0xF6, 0xC4, IS_TYPE_REFCOUNTED]);
                a.jcc(cc::E, l_done);
                a.raw(&[0xFF, 0x01]); // inc dword [rcx]
                a.bind(l_done);
            }
            (op::SEND_VAL | op::SEND_VAL_EX, _) => {
                a.load64(RAX, R13, src + TI);
                a.load64(RCX, R13, src);
                a.store64(RDX, dst, RCX);
                a.store64(RDX, dst + TI, RAX);
                a.zero_mem64(R13, src + TI);
            }
            _ => {
                let l_done = a.label();
                a.load32(RAX, R13, src + TI);
                a.raw(&[0x84, 0xC0]); // test al, al
                a.jcc(cc::E, l_slow);
                a.raw(&[0x3C, ty::REFERENCE]);
                a.jcc(cc::E, l_slow);
                a.load64(RCX, R13, src);
                a.store64(RDX, dst, RCX);
                a.store32(RDX, dst + TI, RAX);
                a.raw(&[0xF6, 0xC4, IS_TYPE_REFCOUNTED]);
                a.jcc(cc::E, l_done);
                a.raw(&[0xFF, 0x01]); // inc dword [rcx]
                a.bind(l_done);
            }
        }
        a.next_op();
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    /// `ZEND_DO_FCALL`, `ZEND_DO_FCALL_BY_NAME` and `ZEND_DO_UCALL` of a
    /// user function that has its templates (one without is entered by the
    /// handler, which counts the call), with no more arguments than
    /// parameters, neither deprecated nor `#[\\NoDiscard]`, its run-time
    /// cache of this request: the frame entered as the handlers' common
    /// path enters it (`i_init_func_execute_data`), the result in slot
    /// `result` or not wanted; else `slow`.
    fn call_code(
        a: &mut Asm,
        result: Option<u32>,
        slow: usize,
        h: &Handlers,
        due: Due,
    ) -> Option<()> {
        use crate::zend_execute::OpArray;
        const EX_CALL: i32 = offset_of!(ExecuteData, call) as i32;
        const EX_PREV: i32 = offset_of!(ExecuteData, prev_execute_data) as i32;
        a.reset();
        let (l_slow, l_hints, l_done, l_loop, l_int) =
            (a.label(), a.label(), a.label(), a.label(), a.label());
        a.load64(RDX, R13, EX_CALL);
        a.load64(RAX, RDX, offset_of!(ExecuteData, func) as i32);
        a.cmp_mem32(RAX, 0, TEMPLATED_FUNCTION);
        a.jcc(cc::NE, l_slow);
        a.test_mem32(
            RAX,
            offset_of!(OpArray, fn_flags) as i32,
            crate::func::flags::DEPRECATED | crate::func::flags::NODISCARD,
        );
        a.jcc(cc::NE, l_slow);
        a.load32(
            RCX,
            RDX,
            (offset_of!(ExecuteData, this) + offset_of!(RawZval, num_args)) as i32,
        );
        a.mem(
            false,
            &[0x3B],
            RCX,
            RAX,
            offset_of!(OpArray, num_args) as i32,
        ); // cmp ecx, [..]
        a.jcc(cc::A, l_slow);
        a.load64(RSI, RAX, offset_of!(OpArray, cache_epoch) as i32);
        a.mem(
            true,
            &[0x3B],
            RSI,
            R12,
            offset_of!(crate::vm::Vm, cache_epoch) as i32,
        );
        a.jcc(cc::NE, l_slow);
        // The caller's side: `SAVE_OPLINE`, `EX(call) = call->prev_execute_data`.
        a.store64(R13, offset_of!(ExecuteData, opline) as i32, R14);
        a.load64(RSI, RDX, EX_PREV);
        a.store64(R13, EX_CALL, RSI);
        a.store64(RDX, EX_PREV, R13);
        a.zero_mem64(RDX, EX_CALL);
        match result {
            None => a.zero_mem64(RDX, offset_of!(ExecuteData, return_value) as i32),
            Some(r) => {
                a.lea(RSI, R13, r as i32);
                a.store64(RDX, offset_of!(ExecuteData, return_value) as i32, RSI);
            }
        }
        // The first op: past the passed arguments' `ZEND_RECV`s unless a
        // parameter has a type.
        a.load64(
            R14,
            RAX,
            (offset_of!(OpArray, block) + crate::zend_opcode::OpBlock::BASE_OFFSET) as i32,
        );
        a.cmp_mem8(RAX, offset_of!(OpArray, has_type_hints) as i32, 0);
        a.jcc(cc::NE, l_hints);
        a.rr(false, 0x89, RCX, RSI); // mov esi, ecx
        a.shl(RSI, 5);
        a.rr(true, 0x01, RSI, R14); // add r14, rsi
        a.bind(l_hints);
        // `zend_init_cvs`.
        a.load32(RSI, RAX, offset_of!(OpArray, last_var) as i32);
        a.rr(false, 0x39, RSI, RCX); // cmp ecx, esi
        a.jcc(cc::AE, l_done);
        a.shl(RCX, 4);
        a.rr(true, 0x01, RDX, RCX); // add rcx, rdx
        a.shl(RSI, 4);
        a.rr(true, 0x01, RDX, RSI); // add rsi, rdx
        a.bind(l_loop);
        a.zero_mem32(RCX, (CALL_FRAME_SLOT * size_of::<Value>()) as i32 + TI);
        a.raw(&[0x48, 0x83, 0xC1, 0x10]); // add rcx, 16
        a.rr(true, 0x39, RSI, RCX); // cmp rcx, rsi
        a.jcc(cc::B, l_loop);
        a.bind(l_done);
        a.load64(RSI, RAX, offset_of!(OpArray, cache) as i32);
        a.store64(RDX, offset_of!(ExecuteData, run_time_cache) as i32, RSI);
        a.store64(RDX, offset_of!(ExecuteData, opline) as i32, R14);
        a.store64(
            R12,
            offset_of!(crate::vm::Vm, current_execute_data) as i32,
            RDX,
        );
        a.rr(true, 0x89, RDX, R13); // mov r13, rdx
                                    // `ZEND_VM_ENTER_EX`: the interrupt check, then the first op.
        due_test(a, due);
        a.jcc(cc::NE, l_int);
        a.dispatch();
        a.bind(l_int);
        a.jmp_abs(h.interrupt);
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    /// `ZEND_INIT_METHOD_CALL` of a literal name on `$this` (`op1` unused)
    /// or on a compiled variable, when the site's cache holds the object's
    /// class and a plain method (a user function's op array) and the frame
    /// fits the stack's page: the frame pushed with the object (borrowed
    /// from `$this`, else counted and `ZEND_CALL_RELEASE_THIS`); else `slow`.
    fn init_method_code(
        a: &mut Asm,
        kind: u8,
        op1: u32,
        cache: u32,
        argc: u32,
        slow: usize,
    ) -> Option<()> {
        use crate::zend_execute::OpArray;
        const THIS: i32 = offset_of!(ExecuteData, this) as i32;
        const EX_CALL: i32 = offset_of!(ExecuteData, call) as i32;
        a.reset();
        let l_slow = a.label();
        let (src, cache) = (if kind == IS_CV { op1 as i32 } else { THIS }, cache as i32);
        // `SAVE_OPLINE()`.
        a.store64(R13, offset_of!(ExecuteData, opline) as i32, R14);
        a.cmp_mem8(R13, src + TI, ty::OBJECT);
        a.jcc(cc::NE, l_slow);
        a.load64(RCX, R13, src);
        a.load64(RAX, R13, offset_of!(ExecuteData, run_time_cache) as i32);
        a.load64(RDX, RCX, OBJ_CLASS);
        a.mem(true, &[0x3B], RDX, RAX, cache); // cmp rdx, [rax + cache]
        a.jcc(cc::NE, l_slow);
        a.load64(RAX, RAX, cache + 8);
        a.raw(&[0xA8, 0x07]); // test al, 7 (a trampoline, a builtin or a static method)
        a.jcc(cc::NE, l_slow);
        // The frame's size: the header, the arguments, the temporaries and
        // the variables that are no passed parameter.
        a.load32(RDX, RAX, offset_of!(OpArray, num_args) as i32);
        a.raw(&[0xBE]); // mov esi, argc
        a.raw(&argc.to_le_bytes());
        a.rr(false, 0x39, RSI, RDX); // cmp edx, esi
        a.raw(&[0x0F, 0x47, 0xD6]); // cmova edx, esi
        a.load32(RSI, RAX, offset_of!(OpArray, t) as i32);
        a.mem(
            false,
            &[0x03],
            RSI,
            RAX,
            offset_of!(OpArray, last_var) as i32,
        ); // add esi, [..]
        a.raw(&[0x81, 0xC6]); // add esi, imm32
        a.raw(&(argc.checked_add(CALL_FRAME_SLOT as u32)?).to_le_bytes());
        a.rr(false, 0x29, RDX, RSI); // sub esi, edx
        a.shl(RSI, 4);
        a.load64(RDI, R12, offset_of!(crate::vm::Vm, vm_stack) as i32);
        a.load64(RDX, RDI, VmStack::TOP_OFFSET as i32);
        a.load64(R8, RDI, VmStack::END_OFFSET as i32);
        a.rr(true, 0x29, RDX, R8); // sub r8, rdx
        a.rr(true, 0x39, RSI, R8); // cmp r8, rsi
        a.jcc(cc::B, l_slow);
        a.rr(true, 0x01, RDX, RSI); // add rsi, rdx
        a.store64(RDI, VmStack::TOP_OFFSET as i32, RSI);
        a.store64(RDX, offset_of!(ExecuteData, func) as i32, RAX);
        a.store64(RDX, THIS, RCX);
        let info = if kind == IS_CV {
            call_info::RELEASE_THIS
        } else {
            0
        };
        a.mem(false, &[0xC7], 0, RDX, CALL_INFO); // mov dword [..], imm32
        a.raw(&(info | u32::from(ty::OBJECT)).to_le_bytes());
        a.mem(
            false,
            &[0xC7],
            0,
            RDX,
            THIS + offset_of!(RawZval, num_args) as i32,
        );
        a.raw(&argc.to_le_bytes());
        if kind == IS_CV {
            a.raw(&[0xFF, 0x01]); // inc dword [rcx]
        }
        a.load64(RSI, R13, EX_CALL);
        a.store64(RDX, offset_of!(ExecuteData, prev_execute_data) as i32, RSI);
        a.store64(R13, EX_CALL, RDX);
        a.next_op();
        a.bind(l_slow);
        a.jmp_abs(slow);
        a.finish()
    }

    impl Area {
        /// Copies the template in `asm` into the area, its jumps to absolute
        /// addresses made for where it comes to lie: `jmp rel32` to one
        /// within reach, else through a literal after the code. Its address
        /// there; `None` when the area is full or cannot be made writable (a
        /// system that allows no memory both writable and executable).
        fn place(&mut self, asm: &mut Asm) -> Option<usize> {
            let start = self.base as usize + self.used;
            for (at, to) in asm.abs.drain(..) {
                // (The disp32 at `at`, after two bytes of opcode; `jmp
                // rel32` has one, and ends a byte sooner.)
                let end = start + at + 3;
                if let Ok(rel) = i32::try_from(to as i64 - end as i64) {
                    asm.c[at - 2] = 0xE9;
                    asm.c[at - 1..at + 3].copy_from_slice(&rel.to_le_bytes());
                    asm.c[at + 3] = 0xCC; // int3, never reached
                } else {
                    let rel = i32::try_from(asm.c.len() - (at + 4)).ok()?;
                    asm.c[at..at + 4].copy_from_slice(&rel.to_le_bytes());
                    asm.c.extend_from_slice(&(to as u64).to_le_bytes());
                }
            }
            let code = &asm.c;
            if self.used + code.len() > self.len {
                return None;
            }
            self.unprotect()?;
            // SAFETY: `used + code.len() <= self.len`: inside the mapping,
            // writable from `used`'s page on, which nothing else writes
            // while the lock is held.
            unsafe {
                std::ptr::copy_nonoverlapping(code.as_ptr(), self.base.add(self.used), code.len());
            }
            self.used += code.len().next_multiple_of(16);
            Some(start)
        }

        /// Makes the area writable from the page of the next template on
        /// (the code before it stays read-execute), until
        /// [`Area::protect`]. Execute stays: another thread may be
        /// running a template of these pages.
        fn unprotect(&mut self) -> Option<()> {
            if self.writable_from.is_some() {
                return Some(());
            }
            let from = self.used & !(PAGE - 1);
            // SAFETY: `from .. len` is whole pages of the area's own
            // mapping; only their protection changes.
            let r = unsafe {
                libc::mprotect(
                    self.base.add(from).cast(),
                    self.len - from,
                    libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                )
            };
            (r == 0).then(|| self.writable_from = Some(from))
        }

        /// Read-execute again, once the templates of an op array are
        /// written. (Should the change fail the pages are tried again
        /// after the next op array's.)
        fn protect(&mut self) {
            let Some(from) = self.writable_from else {
                return;
            };
            // SAFETY: as in `unprotect`.
            let r = unsafe {
                libc::mprotect(
                    self.base.add(from).cast(),
                    self.len - from,
                    libc::PROT_READ | libc::PROT_EXEC,
                )
            };
            if r == 0 {
                self.writable_from = None;
            }
        }
    }

    /// The address of the leave code for `last_var` variables and `skip`
    /// (`leave_code`), made at its first use.
    fn leave_at(
        a: &mut Area,
        asm: &mut Asm,
        last_var: u32,
        skip: Option<i32>,
        h: &Handlers,
    ) -> Option<usize> {
        // (Opcode 0, `ZEND_NOP`, has no template of its own.)
        let key = (
            0,
            0,
            [last_var, skip.map_or(u32::MAX, i32::cast_unsigned), 0],
            0,
        );
        if let Some(&at) = a.made.get(&key) {
            return Some(at);
        }
        leave_code(asm, last_var, skip, h)?;
        let at = a.place(asm)?;
        a.made.insert(key, at);
        Some(at)
    }

    pub(super) fn install(
        ops: &mut [ZendOp],
        last_var: u32,
        h: &Handlers,
        arg_mask: &dyn Fn(u32) -> Option<u32>,
    ) {
        let Some(area) = area() else { return };
        // Ops that have been through here for another op array (a closure
        // object's copy of its declaration's): their last op, a
        // `ZEND_RETURN`, is a template already.
        if let (Some(o), Some(&(base, len))) = (ops.last(), RANGE.get()) {
            if o.handler.wrapping_sub(base) < len {
                return;
            }
        }
        let Ok(mut a) = area.lock() else { return };
        for i in 0..ops.len() {
            // (A run of `ZEND_RECV`s is read from the ops after this one,
            // which are as they were: only the ops before it are written.)
            let run = if ops[i].opcode == op::RECV {
                recv_run(&ops[i..])
            } else {
                None
            };
            let o = &mut ops[i];
            // (A template already: ops shared with an op array that has been
            // through here.)
            if o.handler.wrapping_sub(a.base as usize) < a.len {
                continue;
            }
            let (kind, v) = match o.opcode {
                op::RECV => match run {
                    Some((n, checks)) => (1, [o.op1 | n << 16, o.result, checks]),
                    None => (0, [o.op1, o.result, 0]),
                },
                op::RECV_INIT => match arg_mask(o.op1) {
                    Some(m) if m != 0 => (0, [o.op1, o.result, m]),
                    _ => continue,
                },
                op::INIT_FCALL => (0, [o.op1, o.result, o.extended_value]),
                op::INIT_FCALL_BY_NAME | op::INIT_NS_FCALL_BY_NAME => {
                    (0, [0, o.result, o.extended_value])
                }
                op::SEND_VAL_EX if o.op2_type != IS_CONST && (1..=63).contains(&o.op2) => {
                    match o.op1_type {
                        IS_CONST => (IS_CONST, [o.op1, o.result, o.op2]),
                        IS_TMP_VAR | IS_VAR => (IS_TMP_VAR, [o.op1, o.result, o.op2]),
                        _ => continue,
                    }
                }
                op::RETURN if last_var <= 16 => match o.op1_type {
                    IS_CONST => (IS_CONST, [o.op1, last_var, 0]),
                    IS_TMP_VAR | IS_VAR => (IS_TMP_VAR, [o.op1, last_var, 0]),
                    IS_CV => (IS_CV, [o.op1, last_var, 0]),
                    _ => continue,
                },
                // (A named argument has its name in `op2`.)
                op::SEND_VAL if o.op2_type != IS_CONST => match o.op1_type {
                    IS_CONST => (IS_CONST, [o.op1, o.result, 0]),
                    IS_TMP_VAR | IS_VAR => (IS_TMP_VAR, [o.op1, o.result, 0]),
                    _ => continue,
                },
                op::SEND_VAR if o.op1_type == IS_CV && o.op2_type != IS_CONST => {
                    (IS_CV, [o.op1, o.result, 0])
                }
                op::SEND_VAR_EX
                    if o.op1_type == IS_CV
                        && o.op2_type != IS_CONST
                        && (1..=63).contains(&o.op2) =>
                {
                    (IS_CV, [o.op1, o.result, o.op2])
                }
                op::INIT_METHOD_CALL
                    if o.op2_type == IS_CONST
                        && (o.op1_type == IS_CV || o.op1_type == crate::zend_op::IS_UNUSED) =>
                {
                    (o.op1_type, [o.op1, o.result, o.extended_value])
                }
                op::PRE_INC | op::PRE_DEC
                    if o.op1_type == IS_CV && o.result_type == crate::zend_op::IS_UNUSED =>
                {
                    (0, [o.op1, 0, 0])
                }
                op::POST_INC | op::POST_DEC
                    if o.op1_type == IS_CV && matches!(o.result_type, IS_TMP_VAR | IS_VAR) =>
                {
                    (1, [o.op1, o.result, 0])
                }
                op::ADD | op::SUB | op::MUL
                    if matches!(o.result_type, IS_TMP_VAR | IS_VAR)
                        && place(o.op1_type, 0).is_some()
                        && place(o.op2_type, 0).is_some() =>
                {
                    (o.op1_type | o.op2_type << 4, [o.op1, o.op2, o.result])
                }
                op::ASSIGN_OP
                    if o.op1_type == IS_CV
                        && o.result_type == crate::zend_op::IS_UNUSED
                        && place(o.op2_type, 0).is_some()
                        && matches!(
                            u8::try_from(o.extended_value),
                            Ok(op::ADD | op::SUB | op::MUL)
                        ) =>
                {
                    (o.op2_type, [o.op1, o.op2, o.extended_value])
                }
                op::IS_EQUAL | op::IS_NOT_EQUAL | op::IS_SMALLER | op::IS_SMALLER_OR_EQUAL
                    if a.due.is_some()
                        && place(o.op1_type, 0).is_some()
                        && place(o.op2_type, 0).is_some() =>
                {
                    let sb = o.result_type
                        & (crate::zend_op::IS_SMART_BRANCH_JMPZ
                            | crate::zend_op::IS_SMART_BRANCH_JMPNZ);
                    let mode = if sb == crate::zend_op::IS_SMART_BRANCH_JMPNZ {
                        1
                    } else if sb == crate::zend_op::IS_SMART_BRANCH_JMPZ {
                        0
                    } else if sb == 0 && matches!(o.result_type, IS_TMP_VAR | IS_VAR) {
                        2 | o.result << 2
                    } else {
                        continue;
                    };
                    (o.op1_type | o.op2_type << 4, [o.op1, o.op2, mode])
                }
                op::JMP if a.due.is_some() => (0, [0, 0, 0]),
                op::JMPZ | op::JMPNZ
                    if a.due.is_some() && matches!(o.op1_type, IS_CV | IS_TMP_VAR | IS_VAR) =>
                {
                    (u8::from(o.op1_type == IS_CV), [o.op1, 0, 0])
                }
                op::ASSIGN
                    if o.op1_type == IS_CV
                        && o.result_type == crate::zend_op::IS_UNUSED
                        && matches!(o.op2_type, IS_CONST | IS_TMP_VAR | IS_CV) =>
                {
                    (o.op2_type, [o.op1, o.op2, 0])
                }
                op::DO_FCALL | op::DO_FCALL_BY_NAME | op::DO_UCALL if a.due.is_some() => {
                    let r = if o.result_type == crate::zend_op::IS_UNUSED {
                        u32::MAX
                    } else {
                        o.result
                    };
                    (0, [r, 0, 0])
                }
                _ => continue,
            };
            if crate::observer::has_user_opcode_handler(o.opcode) {
                continue;
            }
            let key = (o.opcode, kind, v, o.handler);
            if let Some(&at) = a.made.get(&key) {
                o.handler = at;
                continue;
            }
            let mut asm = std::mem::take(&mut a.asm);
            let tails = if o.opcode == op::RETURN {
                let all = leave_at(&mut a, &mut asm, last_var, None, h);
                let moved = if kind == IS_CV {
                    leave_at(&mut a, &mut asm, last_var, Some(v[0] as i32), h)
                } else {
                    all
                };
                let (Some(moved), Some(all)) = (moved, all) else {
                    a.asm = asm;
                    continue;
                };
                (moved, all)
            } else {
                (0, 0)
            };
            let made = match o.opcode {
                op::RECV if kind == 1 => {
                    recv_run_code(&mut asm, v[0] & 0xffff, v[0] >> 16, v[1], v[2], o.handler)
                }
                op::RECV => recv_code(&mut asm, v[0], v[1], o.handler),
                op::RECV_INIT => recv_init_code(&mut asm, v[0], v[1], v[2], o.handler),
                op::INIT_FCALL => init_fcall_code(&mut asm, v[0], v[1], v[2], o.handler),
                op::INIT_FCALL_BY_NAME | op::INIT_NS_FCALL_BY_NAME => {
                    init_by_name_code(&mut asm, v[1], v[2], o.handler)
                }
                op::RETURN => return_code(&mut asm, kind, v[0], tails.0, tails.1, o.handler),
                op::INIT_METHOD_CALL => {
                    init_method_code(&mut asm, kind, v[0], v[1], v[2], o.handler)
                }
                op::PRE_INC | op::PRE_DEC | op::POST_INC | op::POST_DEC => inc_dec_code(
                    &mut asm,
                    o.opcode,
                    v[0],
                    (kind == 1).then_some(v[1]),
                    o.handler,
                ),
                op::ADD | op::SUB | op::MUL => arith_code(&mut asm, o.opcode, kind, v, o.handler),
                op::ASSIGN_OP => assign_op_code(&mut asm, v[2] as u8, kind, v[0], v[1], o.handler),
                op::ASSIGN => assign_code(&mut asm, kind, v[0], v[1], o.handler),
                op::JMP | op::JMPZ | op::JMPNZ => {
                    let Some(due) = a.due else {
                        a.asm = asm;
                        continue;
                    };
                    if o.opcode == op::JMP {
                        jmp_code(&mut asm, h, due)
                    } else {
                        jmpz_code(
                            &mut asm,
                            o.opcode == op::JMPZ,
                            kind == 1,
                            v[0],
                            o.handler,
                            h,
                            due,
                        )
                    }
                }
                op::IS_EQUAL | op::IS_NOT_EQUAL | op::IS_SMALLER | op::IS_SMALLER_OR_EQUAL => {
                    let Some(due) = a.due else {
                        a.asm = asm;
                        continue;
                    };
                    compare_code(&mut asm, o.opcode, kind, v, o.handler, h, due)
                }
                op::DO_FCALL | op::DO_FCALL_BY_NAME | op::DO_UCALL => {
                    let Some(due) = a.due else {
                        a.asm = asm;
                        continue;
                    };
                    call_code(
                        &mut asm,
                        (v[0] != u32::MAX).then_some(v[0]),
                        o.handler,
                        h,
                        due,
                    )
                }
                _ => send_code(&mut asm, o.opcode, kind, v[0], v[1], v[2], o.handler),
            };
            let at = made.and_then(|()| a.place(&mut asm));
            a.asm = asm;
            let Some(at) = at else { continue };
            a.made.insert(key, at);
            o.handler = at;
        }
        a.protect();
    }
}

/// Gives the ops of `ops` (an op array with `last_var` compiled variables,
/// its handlers set and no observer or user opcode handler in the way) that
/// have a template its code as their handler. Nothing where the code area
/// cannot be mapped.
pub(crate) fn install(
    ops: &mut [ZendOp],
    last_var: u32,
    h: &Handlers,
    arg_mask: &dyn Fn(u32) -> Option<u32>,
) {
    #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
    imp::install(ops, last_var, h, arg_mask);
    #[cfg(not(all(target_arch = "x86_64", target_os = "linux")))]
    let _ = (ops, last_var, h, arg_mask);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_says_when_templates_are_made() {
        assert_eq!(mode_of(None), Mode::Hot(MIN_STRIKES));
        assert_eq!(mode_of(Some("1")), Mode::Hot(MIN_STRIKES));
        assert_eq!(mode_of(Some("yes")), Mode::Hot(MIN_STRIKES));
        assert_eq!(mode_of(Some("2")), Mode::Hot(2));
        assert_eq!(mode_of(Some("0")), Mode::Off);
        assert_eq!(mode_of(Some("always")), Mode::FirstCall);
    }

    #[test]
    fn a_function_is_hot_with_an_eighth_of_the_samples() {
        // The first samples: the least strikes.
        assert_eq!(wanted(MIN_STRIKES, 1), 8);
        assert_eq!(wanted(MIN_STRIKES, 64), 8);
        // A web page's few hundred: its share of them.
        assert_eq!(wanted(MIN_STRIKES, 328), 41);
        // A long run: a hot function is not measured against all of it.
        assert_eq!(wanted(MIN_STRIKES, 1024), 128);
        assert_eq!(wanted(MIN_STRIKES, u32::MAX), 128);
        // A setting above the most.
        assert_eq!(wanted(1000, 5000), 1000);
    }
}
