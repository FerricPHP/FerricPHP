//! The second scheme of backtracking. A failed test jumps straight
//! to the place that goes on, the state of a repeat lives in variables and
//! only repeated groups use the stack. The code counts at least as many
//! frames as the interpreter and turns back when a limit or the room ends.

use std::collections::HashMap;

use cranelift_codegen::entity::EntityRef;
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types::{I16, I32, I64, I8, I8X16};
use cranelift_codegen::ir::{
    AbiParam, Block, BlockArg, Function, InstBuilder, MemFlagsData, Signature, StackSlot,
    StackSlotData, StackSlotKind, Value,
};
use cranelift_codegen::isa::OwnedTargetIsa;
use cranelift_frontend::{FunctionBuilder, Variable};
use pcre2_oxide::raw::internal::{
    FirstUnits, Inst, Item, Program, RepMode, CTYPES_OFFSET, CTYPE_WORD, FCC_OFFSET, LCC_OFFSET,
    NATIVE_MATCH, NATIVE_NOMATCH, NONE, OP_KET, OP_KETRMAX, OP_KETRMIN, UNLIMITED,
};

use super::{Emitter, Entry, Newline, Place, Vars, NEAR_STARTS};
use crate::call::{off, Needs, BAIL, CALL_BYTES, F_EMPTY_FAILS, F_END_ANCHORED, ROOM};

/// The longest program that the second scheme takes.
const MOST_INSTS: usize = 80;
/// php-pcre: the longest one that has no code in the first scheme, which is
/// on the interpreter otherwise. A search makes code later the longer the
/// program is.
const MOST_ALONE: usize = 400;

/// The variables of the state of constructs that stay in registers. The
/// state of the others lives in slots of the frame, which keeps the work
/// of the register allocator on a long program down. php-pcre: three in
/// place of six, which makes the code of a page's patterns with fewer
/// instructions and runs it with as many.
const IN_REGISTERS: usize = 3;
/// The starts that the wide search looks at one by one first.
const NEAR: i64 = 4;

type Set = [bool; 256];

pub(crate) struct Second {
    pub func: Function,
    pub needs: Needs,
}

/// php-pcre: what a group has to put back that nothing goes back into once
/// it matched.
struct Cut {
    /// The height of the stack before the group, when the group pushes.
    level: Option<Variable>,
    /// The places of the captures inside, with their values from before the
    /// group, or `None` for those that are not set there.
    olds: Vec<(i32, Option<[Variable; 2]>)>,
}

/// php-pcre: the capture that an instruction sets.
fn sets(inst: &Inst) -> Option<u16> {
    match *inst {
        Inst::Ket { cap, .. } | Inst::CutKet { cap } if cap != 0 => Some(cap),
        _ => None,
    }
}

/// php-pcre: what is before a group that may be left out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Zero {
    /// Nothing, as the group has to match.
    No,
    /// `OP_BRAZERO`, the group first.
    Greedy,
    /// `OP_BRAMINZERO`, the way without the group first.
    Lazy,
}

struct Two<'p, 'f> {
    em: Emitter<'p, 'f>,
    tables: &'p [u8],
    /// The ket of the bracket at an index.
    kets: Vec<usize>,
    eptr: Variable,
    /// The frames left below the limit.
    left: Variable,
    start: Variable,
    /// The last start that the failed try rules out.
    skip: Variable,
    /// The place after the code unit that a match must have, up to which
    /// a try is known to have one.
    req: Variable,
    sp: Variable,
    buf: Value,
    stack_end: Value,
    reserve: i64,
    bail: Block,
    room: Block,
    room_used: bool,
    pushed: bool,
    matched: Block,
    /// Inside a repeated group, where the state goes to the stack.
    nested: bool,
    /// php-pcre: inside a repeated group, where a capture may be set
    /// already. Inside a group that nothing goes back into, the state stays
    /// in variables there too.
    looped: bool,
    /// Every match passes here, so a capture needs no undoing.
    sure: bool,
    /// php-pcre: the pattern reads its captures, so a try must not see
    /// those of the one before it.
    reads: bool,
    leads: Vec<usize>,
    /// php-pcre: a match has one start, so the code has no search for others.
    single: bool,
    /// The first and the last unit that a word boundary looked at, when
    /// the pattern has one, as the text that a match used.
    used: Option<(Variable, Variable)>,
    one_branch: bool,
    /// The slots of the variables past `IN_REGISTERS`.
    slots: HashMap<usize, StackSlot>,
    made: usize,
    /// The frames that the interpreter has here at most, finished iterations
    /// aside, and the most of them anywhere.
    live: usize,
    most: usize,
    /// The words that the code has on its stack here at least.
    low: usize,
    /// The most frames and the least words of a finished iteration, for the
    /// group with the most frames to a word.
    iteration: (usize, usize),
}

pub(crate) fn second(
    isa: &OwnedTargetIsa,
    prog: &Program,
    newline: Newline,
    tables: &[u8],
    single: bool,
) -> Option<Second> {
    let insts = prog.insts();
    let most = match insts.iter().any(Inst::is_alone) {
        true => MOST_ALONE,
        false => MOST_INSTS,
    };
    if insts.len() > most || insts.len() < 3 || isa.pointer_type() != I64 {
        return None;
    }
    // php-pcre: UTF mode and the word boundaries of a class have the code
    // of the first scheme.
    let boundary = |inst: &Inst| matches!(inst, Inst::Boundary { .. });
    if prog.utf() || insts.iter().any(boundary) {
        return None;
    }
    let mut kets = vec![usize::MAX; insts.len()];
    for (k, inst) in insts.iter().enumerate() {
        if let Inst::Ket { bra, .. } = *inst {
            *kets.get_mut(bra as usize)? = k;
        }
    }
    let reserve = 6 * insts.len() + 8;

    let mut sig = Signature::new(isa.default_call_conv());
    sig.params.push(AbiParam::new(I64));
    sig.returns.push(AbiParam::new(I32));
    let (mut func, mut fctx) = super::take_parts(sig.clone());
    let mut b = FunctionBuilder::new(&mut func, &mut fctx);
    let unused = b.import_signature(sig);
    let entry = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    let ctx = b.block_params(entry)[0];
    let mut load = |at: i32| b.ins().load(I64, MemFlagsData::trusted(), ctx, at);
    let e = Entry {
        ctx,
        subject: load(off::SUBJECT),
        len: load(off::LEN),
        true_end: load(off::TRUE_END),
        start_offset: load(off::START_OFFSET),
        tables: load(off::TABLES),
        classes: load(off::CLASSES),
        base: load(off::BASE),
        match_limit: load(off::MATCH_LIMIT),
        depth_limit: load(off::DEPTH_LIMIT),
        flags: load(off::FLAGS),
    };
    let buf = load(off::BUF);
    let stack = load(off::STACK);
    let stack_end = load(off::STACK_END);
    let first = load(off::START);
    let known = load(off::REQ);
    let eptr = b.declare_var(I64);
    let left = b.declare_var(I64);
    let start = b.declare_var(I64);
    let skip = b.declare_var(I64);
    let req = b.declare_var(I64);
    let sp = b.declare_var(I64);
    let peeks = insts
        .iter()
        .any(|inst| matches!(inst, Inst::WordBoundary(_)));
    let used = peeks.then(|| (b.declare_var(I64), b.declare_var(I64)));
    let bail = b.create_block();
    let room = b.create_block();
    let matched = b.create_block();
    let v = Vars {
        start: Place::Var(start),
        eptr: Place::Var(eptr),
        top: Place::Ctx(off::BASE),
        depth: Place::Ctx(off::DEPTH),
        calls: Place::Ctx(off::CALLS),
        last_used: Place::Ctx(off::LAST_USED),
        start_used: Place::Ctx(off::START_USED),
        otop: Place::Ctx(off::OTOP),
        group: Place::Ctx(off::GROUP),
        buf: Place::Ctx(off::BUF),
        cap: Place::Ctx(off::CAP),
        hot_limit: Place::Ctx(off::HOT_LIMIT),
        rec_eptr: Place::Ctx(off::REC_EPTR),
        rec_aux: Place::Ctx(off::REC_AUX),
        rec_group: Place::Ctx(off::REC_GROUP),
    };
    let em = Emitter {
        b,
        prog,
        newline,
        v,
        e,
        blocks: Vec::new(),
        fail: bail,
        back: bail,
        exit: bail,
        resumes: Vec::new(),
        numbers: HashMap::new(),
        room: unused,
        wide: unused,
        backoffs: HashMap::new(),
        outer_blocks: HashMap::new(),
        outer_pending: Vec::new(),
        reach: 0,
    };
    let mut two = Two {
        em,
        tables,
        kets,
        eptr,
        left,
        start,
        skip,
        req,
        sp,
        buf,
        stack_end,
        reserve: 8 * reserve as i64,
        bail,
        room,
        room_used: false,
        pushed: false,
        matched,
        nested: false,
        looped: false,
        sure: false,
        reads: insts
            .iter()
            .any(|inst| matches!(inst, Inst::Cref(_) | Inst::Ref { .. })),
        leads: Vec::new(),
        single,
        used,
        one_branch: false,
        slots: HashMap::new(),
        made: 0,
        live: 0,
        most: 0,
        low: 0,
        iteration: (0, 1),
    };
    two.leads = two.find_leads().unwrap_or_default();
    let spare = if two.leads.is_empty() {
        0
    } else {
        insts.len() as u32 + 2
    };
    two.set(start, first);
    two.set(req, known);
    two.set(sp, stack);
    two.tries()?;
    let needs = Needs {
        spare,
        reserve,
        depth: two.most,
        iteration: two.iteration,
        stackless: !two.pushed && !two.room_used && two.em.reach <= CALL_BYTES,
        call_only: two.em.reach <= CALL_BYTES,
    };
    two.em.b.seal_all_blocks();
    two.em.b.finalize(isa.frontend_config());
    super::PARTS.with(|parts| parts.builder.set(Some(fctx)));
    // php-pcre: see `drop_dead_loads()`.
    super::drop_dead_loads(&mut func);
    Some(Second { func, needs })
}

/// The ranges of a set.
fn ranges(set: &Set) -> Vec<(u8, u8)> {
    let mut list = Vec::new();
    let mut c = 0;
    while c < 256 {
        if !set[c] {
            c += 1;
            continue;
        }
        let low = c;
        while c < 256 && set[c] {
            c += 1;
        }
        list.push((low as u8, (c - 1) as u8));
    }
    list
}

impl<'p> Two<'p, '_> {
    fn insts(&self) -> &'p [Inst] {
        let prog: &'p Program = self.em.prog;
        prog.insts()
    }

    fn block(&mut self) -> Block {
        self.em.b.create_block()
    }

    fn var(&mut self) -> Variable {
        let var = self.em.b.declare_var(I64);
        if self.made >= IN_REGISTERS {
            let data = StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3);
            let slot = self.em.b.create_sized_stack_slot(data);
            self.slots.insert(var.index(), slot);
        }
        self.made += 1;
        var
    }

    fn at(&mut self, block: Block) {
        self.em.b.switch_to_block(block);
    }

    fn get(&mut self, var: Variable) -> Value {
        match self.slots.get(&var.index()) {
            Some(&slot) => self.em.b.ins().stack_load(I64, I64, slot, 0),
            None => self.em.b.use_var(var),
        }
    }

    fn set(&mut self, var: Variable, value: Value) {
        match self.slots.get(&var.index()) {
            Some(&slot) => {
                self.em.b.ins().stack_store(I64, value, slot, 0);
            }
            None => self.em.b.def_var(var, value),
        }
    }

    fn jump(&mut self, to: Block) {
        self.em.b.ins().jump(to, &[]);
    }

    fn jump_with(&mut self, to: Block, value: Value) {
        self.em.b.ins().jump(to, &[BlockArg::Value(value)]);
    }

    fn br(&mut self, cond: Value, yes: Block, no: Block) {
        self.em.b.ins().brif(cond, yes, &[], no, &[]);
    }

    fn add(&mut self, value: Value, n: i64) -> Value {
        self.em.b.ins().iadd_imm_s(value, n)
    }

    fn cmp(&mut self, cc: IntCC, a: Value, b: Value) -> Value {
        self.em.b.ins().icmp(cc, a, b)
    }

    fn ret(&mut self, rc: i32) {
        let rc = self.em.b.ins().iconst(I32, i64::from(rc));
        self.em.b.ins().return_(&[rc]);
    }

    fn load(&mut self, addr: Value, at: i32) -> Value {
        self.em.b.ins().load(I64, MemFlagsData::trusted(), addr, at)
    }

    fn store(&mut self, value: Value, addr: Value, at: i32) {
        self.em
            .b
            .ins()
            .store(MemFlagsData::trusted(), value, addr, at);
    }

    fn with_param(&mut self) -> Block {
        let block = self.block();
        self.em.b.append_block_param(block, I64);
        block
    }

    fn param(&self, block: Block) -> Value {
        self.em.b.block_params(block)[0]
    }

    /// Goes on when `ok` is true.
    fn need(&mut self, ok: Value, fail: Block) {
        let next = self.block();
        self.br(ok, next, fail);
        self.at(next);
    }

    /// Counts a frame, and turns back at the limit.
    fn count(&mut self) {
        let n = self.get(self.left);
        let ok = self.block();
        self.br(n, ok, self.bail);
        self.at(ok);
        let n = self.add(n, -1);
        self.set(self.left, n);
        self.live += 1;
        self.most = self.most.max(self.live);
    }

    fn push(&mut self, words: &[Value]) {
        self.pushed = true;
        let sp = self.get(self.sp);
        // A debug build checks that the room test of the iteration left
        // enough words for the pushes after it.
        self.em
            .check_inside(sp, 8 * words.len() as i64, self.stack_end);
        for (k, &word) in words.iter().enumerate() {
            self.store(word, sp, 8 * k as i32);
        }
        let sp = self.add(sp, 8 * words.len() as i64);
        self.set(self.sp, sp);
        self.low += words.len();
    }

    fn pop<const N: usize>(&mut self) -> [Value; N] {
        let sp = self.get(self.sp);
        let sp = self.add(sp, -8 * N as i64);
        self.set(self.sp, sp);
        std::array::from_fn(|k| self.load(sp, 8 * k as i32))
    }

    /// Writes a block apart and goes on where the code was.
    fn aside(&mut self, block: Block, write: impl FnOnce(&mut Self)) {
        let on = self.block();
        self.jump(on);
        self.at(block);
        write(self);
        self.at(on);
    }

    /// Notes a number for the way back.
    fn mark(&mut self, var: Variable, n: i64) {
        let n = self.em.int(n);
        if self.nested {
            self.push(&[n]);
        } else {
            self.set(var, n);
        }
    }

    /// The branches of a bracket, each from its first instruction to the
    /// `Alt` or the ket after it.
    fn branches(&self, bra: usize, ket: usize) -> Option<Vec<(usize, usize)>> {
        let insts = self.insts();
        let (Inst::OuterBra { next }
        | Inst::Bra { next }
        | Inst::Group { next }
        | Inst::Assert { next, .. }
        | Inst::Once { next, .. }
        | Inst::Possessive { next, .. }) = *insts.get(bra)?
        else {
            return None;
        };
        let (mut next, mut from, mut list) = (next, bra + 1, Vec::new());
        while next != NONE {
            let alt = next as usize;
            list.push((from, alt));
            from = alt + 1;
            let Inst::Alt { next: n, .. } = *insts.get(alt)? else {
                return None;
            };
            next = n;
        }
        list.push((from, ket));
        Some(list)
    }

    /// Whether the instructions leave a place to go back to.
    fn has_choice(&self, from: usize, to: usize) -> bool {
        self.insts()[from..to].iter().any(|inst| match *inst {
            Inst::Rep { mode, min, max, .. } => min != max && mode != RepMode::Possessive,
            Inst::Alt { .. } | Inst::BraZero { .. } | Inst::BraMinZero { .. } => true,
            Inst::Ket { kind, .. } => kind != OP_KET,
            // php-pcre: the number of its branch.
            Inst::Cond { .. } => true,
            _ => false,
        })
    }

    fn has_capture(&self, from: usize, to: usize) -> bool {
        self.insts()[from..to]
            .iter()
            .any(|inst| sets(inst).is_some())
    }

    /// php-pcre: whether the instructions have a group that repeats.
    fn has_repeated(&self, from: usize, to: usize) -> bool {
        self.insts()[from..to]
            .iter()
            .any(|inst| matches!(*inst, Inst::Ket { kind, .. } if kind != OP_KET))
    }

    fn tries(&mut self) -> Option<()> {
        let ket = *self.kets.first()?;
        let branches = self.branches(0, ket)?;
        let last = branches.len() - 1;
        self.one_branch = last == 0;
        let (begin, again) = (self.block(), self.block());
        self.jump(begin);
        self.at(begin);
        let s = self.get(self.start);
        if !self.single {
            self.set(self.skip, s);
        }
        // `pcre2_match.c` sets both used pointers to each start of a try.
        if let Some((lo, hi)) = self.used {
            self.set(lo, s);
            self.set(hi, s);
        }
        self.required(s);
        // Already less one for the first frame.
        let limit = self.em.ctx_load(off::MATCH_LIMIT);
        self.set(self.left, limit);
        for (k, &(from, to)) in branches.iter().enumerate() {
            let next = if k == last { again } else { self.block() };
            let s = self.get(self.start);
            self.set(self.eptr, s);
            self.live = 0;
            self.count();
            self.sure = last == 0 && !self.reads;
            let fail = self.seq(from, to, next)?;
            self.end(fail);
            if k != last {
                self.at(next);
            }
        }
        self.next_start(again, begin);

        self.at(self.matched);
        let (e, s) = (self.get(self.eptr), self.get(self.start));
        self.em.ctx_store(e, off::END);
        self.em.ctx_store(s, off::START);
        let (first, last) = match self.used {
            Some((lo, hi)) => {
                let hi = self.get(hi);
                (self.get(lo), self.em.b.ins().umax(hi, e))
            }
            None => (s, e),
        };
        self.em.ctx_store(first, off::START_USED);
        self.em.ctx_store(last, off::LAST_USED);
        self.ret(NATIVE_MATCH);

        self.em.b.set_cold_block(self.bail);
        self.at(self.bail);
        self.ret(BAIL);

        if self.room_used {
            self.em.b.set_cold_block(self.room);
            self.at(self.room);
            let s = self.get(self.start);
            self.em.ctx_store(s, off::START);
            self.ret(ROOM);
        }
        Some(())
    }

    /// The search for the code unit that every match has after its first
    /// one, before a try at `s`, as `pcre2_match()` has it before a call of
    /// `match()`. A try before the place where one was found needs none.
    /// Without one no later start matches either.
    fn required(&mut self, s: Value) {
        // php-pcre: a single start fails without that code unit as well.
        if self.single {
            return;
        }
        let Some((a, b)) = self.em.prog.required() else {
            return;
        };
        let after = i64::from(matches!(self.em.prog.first(), FirstUnits::Unit(..)));
        let (ok, seek, inside, none) = (self.block(), self.block(), self.block(), self.block());
        let found = self.with_param();
        let from = self.add(s, after);
        let known = self.get(self.req);
        let have = self.cmp(IntCC::UnsignedLessThan, from, known);
        self.br(have, ok, seek);

        self.at(seek);
        let len = self.em.e.len;
        let before = self.cmp(IntCC::UnsignedLessThan, from, len);
        self.br(before, inside, none);
        self.at(inside);
        let last = self.add(len, -1);
        let set: Set = std::array::from_fn(|c| c == usize::from(a) || c == usize::from(b));
        let tail = self.wide_scan(from, last, &ranges(&set), &[], found);
        self.scan(tail, last, Some(&set), found);
        self.jump(none);

        self.em.b.set_cold_block(none);
        self.at(none);
        self.em.ctx_store(len, off::START);
        self.ret(NATIVE_NOMATCH);

        self.at(found);
        let at = self.param(found);
        let next = self.add(at, 1);
        self.set(self.req, next);
        self.jump(ok);
        self.at(ok);
    }

    /// The end of a branch of the pattern.
    fn end(&mut self, fail: Block) {
        let flags = self.em.ctx_load(off::FLAGS);
        self.em.e.flags = flags;
        let bits = (F_EMPTY_FAILS | F_END_ANCHORED) as i64;
        let bits = self.em.b.ins().band_imm_u(flags, bits);
        let check = self.block();
        self.em.b.set_cold_block(check);
        self.br(bits, check, self.matched);
        self.at(check);
        let (e, s, len) = (self.get(self.eptr), self.get(self.start), self.em.e.len);
        let empty = self.cmp(IntCC::Equal, e, s);
        // php-pcre: `flag()` gives a condition of 0 or 1, as `icmp` does, so
        // the original's compares of it with zero are left out.
        let fails = self.em.flag(F_EMPTY_FAILS);
        let one = self.em.b.ins().band(empty, fails);
        let before = self.cmp(IntCC::UnsignedLessThan, e, len);
        let anchored = self.em.flag(F_END_ANCHORED);
        let two = self.em.b.ins().band(before, anchored);
        let bad = self.em.b.ins().bor(one, two);
        self.br(bad, fail, self.matched);
    }

    /// The search of the next start after a failed try.
    fn next_start(&mut self, again: Block, begin: Block) {
        self.at(again);
        // php-pcre: the caller goes on where the code stopped, so code for
        // one start is right for any.
        if self.single {
            let done = self.get(self.start);
            self.em.ctx_store(done, off::START);
            self.ret(NATIVE_NOMATCH);
            return;
        }
        let done = self.get(self.skip);
        let last = self.em.ctx_load(off::LAST_START);
        let first = self.em.prog.first();
        let set: Option<Set> = match &first {
            FirstUnits::Any => None,
            FirstUnits::Unit(a, b) => Some(std::array::from_fn(|c| {
                c == usize::from(*a) || c == usize::from(*b)
            })),
            FirstUnits::Map(bits) => Some(std::array::from_fn(|c| bits[c / 8] >> (c % 8) & 1 != 0)),
        };
        let list = set.as_ref().map(ranges).unwrap_or_default();
        let wide = (1..=4).contains(&list.len());
        let last = if matches!(first, FirstUnits::Unit(..)) && !wide {
            // The search outside is faster over a long way.
            let near = self.add(done, NEAR_STARTS);
            self.em.b.ins().umin(last, near)
        } else {
            last
        };
        let found = self.with_param();
        let from = self.add(done, 1);
        if wide {
            // A few code units are rare in text, and the wide search starts
            // at once. More of them are often near.
            let few = set
                .as_ref()
                .is_some_and(|set| set.iter().filter(|on| **on).count() <= 8);
            let s = if few {
                from
            } else {
                let near = self.add(done, NEAR);
                let near = self.em.b.ins().umin(last, near);
                self.scan(from, near, set.as_ref(), found)
            };
            let second = self.second_units().map(|set| ranges(&set));
            let second = second.filter(|list| list.len() <= 4).unwrap_or_default();
            let tail = self.wide_scan(s, last, &list, &second, found);
            self.scan(tail, last, set.as_ref(), found);
        } else {
            self.scan(from, last, set.as_ref(), found);
        }
        let done = self.em.b.ins().umax(done, last);
        self.em.ctx_store(done, off::START);
        self.ret(NATIVE_NOMATCH);

        self.at(found);
        let s = self.param(found);
        self.set(self.start, s);
        self.jump(begin);
    }

    /// The code units that every match has right after its first one, when
    /// each branch starts with two characters.
    fn second_units(&self) -> Option<Set> {
        let ket = *self.kets.first()?;
        let insts = self.insts();
        let mut all = [false; 256];
        for (from, _) in self.branches(0, ket)? {
            let Inst::One(_) = *insts.get(from)? else {
                return None;
            };
            let set = match *insts.get(from + 1)? {
                Inst::One(item) => self.set_of(item, false)?,
                Inst::Rep { item, min, .. } if min > 0 => self.set_of(item, true)?,
                _ => return None,
            };
            for (one, on) in all.iter_mut().zip(set) {
                *one |= on;
            }
        }
        Some(all)
    }

    /// Looks at the starts from `from` up to `last` in blocks of 16, by the
    /// ranges of the first unit and of the one after it, when `second` has
    /// any. Goes on at the first start that no whole block covers.
    fn wide_scan(
        &mut self,
        from: Value,
        last: Value,
        list: &[(u8, u8)],
        second: &[(u8, u8)],
        found: Block,
    ) -> Value {
        // Constant vectors load from memory in the loop, which costs less
        // than a register for each of them.
        let mut vector = |byte: u8| {
            let handle = self.em.b.func.dfg.constants.insert(vec![byte; 16].into());
            self.em.b.ins().vconst(I8X16, handle)
        };
        let mut tests = |list: &[(u8, u8)]| -> Vec<_> {
            list.iter()
                .map(|&(lo, hi)| (vector(lo), (hi > lo).then(|| vector(hi - lo))))
                .collect()
        };
        let (firsts, seconds) = (tests(list), tests(second));
        let len = self.em.e.len;
        let last = if seconds.is_empty() {
            last
        } else {
            // The units after a block end before the subject does.
            let two = self.em.b.ins().iconst(I64, 2);
            let room = self.em.b.ins().umax(len, two);
            let room = self.em.b.ins().isub(room, two);
            self.em.b.ins().umin(last, room)
        };
        let (head, body, hit, tail) = (self.with_param(), self.block(), self.block(), self.block());
        self.jump_with(head, from);
        self.at(head);
        let s = self.param(head);
        let end = self.add(s, 15);
        let over = self.cmp(IntCC::UnsignedGreaterThan, end, last);
        self.br(over, tail, body);

        self.at(body);
        let wide = if seconds.is_empty() { 16 } else { 17 };
        self.em.check_inside(s, wide, len);
        let addr = self.em.b.ins().iadd(self.em.e.subject, s);
        let hits = self.block_hits(addr, 0, &firsts);
        let hits = if seconds.is_empty() {
            hits
        } else {
            let next = self.block_hits(addr, 1, &seconds);
            self.em.b.ins().band(hits, next)
        };
        let bits = self.em.b.ins().vhigh_bits(I32, hits);
        let next = self.add(s, 16);
        self.em
            .b
            .ins()
            .brif(bits, hit, &[], head, &[BlockArg::Value(next)]);

        self.at(hit);
        let n = self.em.b.ins().ctz(bits);
        let n = self.em.b.ins().uextend(I64, n);
        let at = self.em.b.ins().iadd(s, n);
        self.jump_with(found, at);
        self.at(tail);
        s
    }

    /// The lanes of the 16 units at `addr + offset` that are in one of the
    /// ranges of `tests`.
    fn block_hits(&mut self, addr: Value, offset: i32, tests: &[(Value, Option<Value>)]) -> Value {
        let units = self
            .em
            .b
            .ins()
            .load(I8X16, MemFlagsData::new().with_notrap(), addr, offset);
        let mut hits = None;
        for &(low, span) in tests {
            let one = match span {
                None => self.cmp(IntCC::Equal, units, low),
                Some(span) => {
                    let above = self.em.b.ins().isub(units, low);
                    self.cmp(IntCC::UnsignedLessThanOrEqual, above, span)
                }
            };
            hits = Some(match hits {
                None => one,
                Some(hits) => self.em.b.ins().bor(hits, one),
            });
        }
        hits.expect("a range")
    }

    /// Looks at the starts up to `last` one by one. Goes on after them with
    /// the value that it returns.
    fn scan(&mut self, from: Value, last: Value, set: Option<&Set>, found: Block) -> Value {
        let (head, look, done) = (self.with_param(), self.block(), self.block());
        self.jump_with(head, from);
        self.at(head);
        let s = self.param(head);
        let over = self.cmp(IntCC::UnsignedGreaterThan, s, last);
        self.br(over, done, look);
        self.at(look);
        match set {
            None => self.jump_with(found, s),
            Some(set) => {
                let unit = self.em.unit(s);
                let ok = self.test_first(set, unit);
                let next = self.add(s, 1);
                self.em.b.ins().brif(
                    ok,
                    found,
                    &[BlockArg::Value(s)],
                    head,
                    &[BlockArg::Value(next)],
                );
            }
        }
        self.at(done);
        s
    }

    fn test_first(&mut self, set: &Set, unit: Value) -> Value {
        if let Some(ok) = self.test_set(set, unit) {
            return ok;
        }
        if let [a, b] = ranges(set)[..] {
            let a = self.in_range(unit, a, true);
            let b = self.in_range(unit, b, true);
            return self.em.b.ins().bor(a, b);
        }
        // The map of the first units is after those of the classes.
        let n = self.em.prog.classes().len();
        self.em.in_map(n, unit)
    }

    /// The instructions of a branch. Returns the block that goes back into
    /// them after a failure behind them.
    fn seq(&mut self, mut i: usize, end: usize, mut fail: Block) -> Option<Block> {
        while i < end {
            match *self.insts().get(i)? {
                // php-pcre: caseless characters join the runs (`masked()`).
                Inst::One(item) if self.masked(item).is_some() => {
                    let text: Vec<(u8, u8)> = self.insts()[i..end]
                        .iter()
                        .map_while(|inst| match *inst {
                            Inst::One(item) => self.masked(item),
                            _ => None,
                        })
                        .collect();
                    self.literal(&text, fail);
                    i += text.len();
                }
                Inst::One(item) => {
                    self.one(item, fail)?;
                    i += 1;
                }
                Inst::Anchor(op) => {
                    self.anchor(op, fail)?;
                    i += 1;
                }
                Inst::WordBoundary(boundary) => {
                    self.word_boundary(boundary, fail);
                    i += 1;
                }
                Inst::Rep {
                    item,
                    mode,
                    min,
                    max,
                } => {
                    fail = self.rep(i, item, mode, min, max, fail)?;
                    i += 1;
                }
                Inst::Bra { .. } | Inst::Group { .. } => {
                    (fail, i) = self.group(i, Zero::No, fail)?;
                }
                // php-pcre: an atomic or a conditional group is the one
                // branch of a group of its own here.
                Inst::BraZero { after } | Inst::BraMinZero { after }
                    if matches!(
                        self.insts().get(i + 1),
                        Some(Inst::Once { .. } | Inst::Cond { .. })
                    ) =>
                {
                    self.count();
                    let after = after as usize;
                    let one = [(i + 1, after)];
                    fail = match self.insts()[i] {
                        Inst::BraZero { .. } => self.optional(&one, false, 0, fail)?,
                        _ => self.optional_lazily(&one, false, 0, fail)?,
                    };
                    i = after;
                }
                Inst::BraZero { .. } => (fail, i) = self.group(i + 1, Zero::Greedy, fail)?,
                Inst::BraMinZero { .. } => (fail, i) = self.group(i + 1, Zero::Lazy, fail)?,
                Inst::SkipZero { after } => i = after as usize,
                // php-pcre: assertions, `OP_REVERSE` and `OP_FAIL`.
                Inst::Assert { ket, not, .. } => {
                    let ket = ket as usize;
                    if not {
                        self.refused(i, ket, fail)?;
                    } else {
                        fail = self.once(i, ket, true, fail)?;
                    }
                    i = ket + 1;
                }
                // php-pcre: atomic, possessive and conditional groups.
                Inst::Once { ket, .. } => {
                    fail = self.once(i, ket as usize, false, fail)?;
                    i = ket as usize + 1;
                }
                Inst::Possessive { ket, zero, .. } => {
                    fail = self.possessive(i, ket as usize, zero, fail)?;
                    i = ket as usize + 1;
                }
                Inst::Cond { next, ket } => {
                    fail = self.cond(i, next, ket as usize, fail)?;
                    i = ket as usize + 1;
                }
                Inst::Ref { group, caseless } => {
                    self.reference(group, caseless, fail);
                    i += 1;
                }
                Inst::Reverse(count) => {
                    let e = self.get(self.eptr);
                    let count = i64::from(count);
                    let cc = IntCC::UnsignedGreaterThanOrEqual;
                    let ok = self.em.b.ins().icmp_imm_u(cc, e, count);
                    self.need(ok, fail);
                    let e = self.add(e, -count);
                    self.set(self.eptr, e);
                    i += 1;
                }
                // php-pcre: the call of a group is for the interpreter, which
                // takes the match from its beginning. Code that no match
                // could get through has no use.
                Inst::Leave { .. } if self.sure => return None,
                Inst::Leave { group } => {
                    self.call_of(group as usize, fail)?;
                    i += 1;
                }
                Inst::Fail => {
                    self.jump(fail);
                    let never = self.block();
                    self.at(never);
                    i += 1;
                }
                _ => return None,
            }
        }
        Some(fail)
    }

    /// php-pcre: notes what the group from `from` to `to`, that nothing goes
    /// back into once it matched, has to put back.
    fn enter(&mut self, from: usize, to: usize) -> Cut {
        let mut level = None;
        if self.has_repeated(from, to) {
            let (var, sp) = (self.var(), self.get(self.sp));
            self.set(var, sp);
            level = Some(var);
        }
        let insts = self.insts();
        let mut caps: Vec<u16> = insts[from..to].iter().filter_map(sets).collect();
        caps.sort_unstable();
        caps.dedup();
        let mut olds = Vec::new();
        for cap in caps {
            let outside = [&insts[..from], &insts[to..]].concat();
            let set = self.looped || outside.iter().any(|inst| sets(inst) == Some(cap));
            let at = 16 * (i32::from(cap) - 1);
            let old = set.then(|| {
                let vars = [self.var(), self.var()];
                for (var, at) in vars.into_iter().zip([at, at + 8]) {
                    let word = self.load(self.buf, at);
                    self.set(var, word);
                }
                vars
            });
            olds.push((at, old));
        }
        Cut { level, olds }
    }

    /// php-pcre: drops the words that a group left on the stack.
    fn drop_words(&mut self, cut: &Cut) {
        if let Some(level) = cut.level {
            let sp = self.get(level);
            self.set(self.sp, sp);
        }
    }

    /// php-pcre: puts the captures and the stack back to those before a
    /// group.
    fn put_back(&mut self, cut: &Cut) {
        for &(at, old) in &cut.olds {
            let [s, e] = match old {
                Some(vars) => vars.map(|var| self.get(var)),
                None => [self.em.int(-1); 2],
            };
            self.store(s, self.buf, at);
            self.store(e, self.buf, at + 8);
        }
        self.drop_words(cut);
    }

    /// php-pcre: goes on after a group that matched. Returns the block for a
    /// failure behind it, which puts back what the group did.
    fn leave(&mut self, cut: &Cut, fail: Block) -> Block {
        if cut.level.is_none() && cut.olds.is_empty() {
            return fail;
        }
        let olds = cut.olds.iter().filter_map(|&(_, old)| old).flatten();
        let vars: Vec<Variable> = cut.level.into_iter().chain(olds).collect();
        let nested = self.nested && !vars.is_empty();
        if nested {
            let words: Vec<Value> = vars.iter().map(|&var| self.get(var)).collect();
            self.push(&words);
        }
        let back = self.block();
        self.aside(back, |two| {
            if nested {
                let sp = two.get(two.sp);
                let sp = two.add(sp, -8 * vars.len() as i64);
                two.set(two.sp, sp);
                for (k, &var) in vars.iter().enumerate() {
                    let word = two.load(sp, 8 * k as i32);
                    two.set(var, word);
                }
            }
            two.put_back(cut);
            two.jump(fail);
        });
        back
    }

    /// php-pcre: the branches of a group that nothing goes back into once
    /// one of them matched, so their state stays in variables. Each branch
    /// that is tried counts as a frame. `then` writes the way on after a
    /// branch, and `none` is the one after the last branch failed. Returns
    /// the most frames and the least words at the end of a branch.
    fn cut_branches(
        &mut self,
        branches: &[(usize, usize)],
        start: Variable,
        none: Block,
        mut then: impl FnMut(&mut Self),
    ) -> Option<(usize, usize)> {
        let nested = std::mem::replace(&mut self.nested, false);
        let sure = std::mem::replace(&mut self.sure, false);
        let (live, low) = (self.live, self.low);
        let (mut most, mut least) = (live, usize::MAX);
        let last = branches.len() - 1;
        for (k, &(from, to)) in branches.iter().enumerate() {
            let next = if k == last { none } else { self.block() };
            (self.live, self.low) = (live, low);
            if k > 0 {
                let e = self.get(start);
                self.set(self.eptr, e);
            }
            self.count();
            self.seq(from, to, next)?;
            (most, least) = (most.max(self.live), least.min(self.low));
            then(self);
            if k != last {
                self.at(next);
            }
        }
        (self.nested, self.sure) = (nested, sure);
        (self.live, self.low) = (live, low);
        Some((most, least))
    }

    /// php-pcre: an atomic group, whose ket is at `ket`, or a positive
    /// assertion, which goes on where it started. The interpreter keeps the
    /// frames of the branch that matched, so the words of its repeated
    /// groups, whose number bounds that of the frames, stay as well.
    fn once(&mut self, i: usize, ket: usize, looks: bool, fail: Block) -> Option<Block> {
        let branches = self.branches(i, ket)?;
        let cut = self.enter(i + 1, ket);
        let (start, after) = (self.var(), self.block());
        let e = self.get(self.eptr);
        self.set(start, e);
        let ends = self.cut_branches(&branches, start, fail, |two| two.jump(after))?;
        (self.live, self.low) = ends;
        self.at(after);
        if looks {
            let e = self.get(start);
            self.set(self.eptr, e);
        }
        Some(self.leave(&cut, fail))
    }

    /// php-pcre: a negative assertion, whose ket is at `ket`.
    fn refused(&mut self, i: usize, ket: usize, fail: Block) -> Option<()> {
        let branches = self.branches(i, ket)?;
        let cut = self.enter(i + 1, ket);
        let (start, after) = (self.var(), self.block());
        let e = self.get(self.eptr);
        self.set(start, e);
        self.cut_branches(&branches, start, after, |two| {
            two.put_back(&cut);
            two.jump(fail);
        })?;
        self.at(after);
        let e = self.get(start);
        self.set(self.eptr, e);
        Some(())
    }

    /// php-pcre: a group with a possessive repeat, whose ket is at `ket`. An
    /// iteration gives its frames back, and an empty one is the last.
    fn possessive(&mut self, i: usize, ket: usize, zero: bool, fail: Block) -> Option<Block> {
        let branches = self.branches(i, ket)?;
        let cap = self.insts().get(ket).and_then(sets);
        let mut cut = self.enter(i + 1, ket + 1);
        let (start, once) = (self.var(), self.var());
        if !zero {
            let none = self.em.int(0);
            self.set(once, none);
        }
        let (head, none, after) = (self.block(), self.block(), self.block());
        self.jump(head);
        self.at(head);
        let e = self.get(self.eptr);
        self.set(start, e);
        let looped = std::mem::replace(&mut self.looped, true);
        self.cut_branches(&branches, start, none, |two| {
            two.drop_words(&cut);
            let (s, e) = (two.get(start), two.get(two.eptr));
            if let Some(cap) = cap {
                let at = 16 * (i32::from(cap) - 1);
                two.store(s, two.buf, at);
                two.store(e, two.buf, at + 8);
            }
            if !zero {
                let one = two.em.int(1);
                two.set(once, one);
            }
            let empty = two.cmp(IntCC::Equal, e, s);
            two.br(empty, after, head);
        })?;
        self.looped = looped;
        self.at(none);
        let e = self.get(start);
        self.set(self.eptr, e);
        if zero {
            self.jump(after);
        } else {
            let once = self.get(once);
            self.br(once, after, fail);
        }
        self.at(after);
        cut.level = None;
        Some(self.leave(&cut, fail))
    }

    /// php-pcre: a conditional group, whose ket is at `ket` and whose second
    /// branch is at `next`. Without one a false condition goes on after the
    /// group. The branch runs in place, and the frames of an assertion that
    /// is the condition are gone after it.
    fn cond(&mut self, i: usize, next: u32, ket: usize, fail: Block) -> Option<Block> {
        let (yes, no) = (self.block(), self.block());
        let (live, low) = (self.live, self.low);
        let mut start = None;
        let from = match *self.insts().get(i + 1)? {
            Inst::Cref(group) => {
                let s = self.load(self.buf, 16 * (i32::from(group) - 1));
                let unset = self.em.int(-1);
                let set = self.cmp(IntCC::NotEqual, s, unset);
                self.br(set, yes, no);
                i + 2
            }
            Inst::Assert { ket: end, not, .. } => {
                let end = end as usize;
                let branches = self.branches(i + 1, end)?;
                let cut = self.enter(i + 2, end);
                let (var, e) = (self.var(), self.get(self.eptr));
                self.set(var, e);
                let (hit, miss) = if not { (no, yes) } else { (yes, no) };
                self.cut_branches(&branches, var, miss, |two| {
                    two.drop_words(&cut);
                    two.jump(hit);
                })?;
                start = Some(var);
                end + 1
            }
            _ => return None,
        };
        let ends = match next {
            NONE => [(from, ket), (ket, ket)],
            alt => [(from, alt as usize), (alt as usize + 1, ket)],
        };
        let sure = std::mem::replace(&mut self.sure, false);
        let (joined, which) = (self.block(), self.var());
        let mut fails = [fail; 2];
        let (mut most, mut least) = (live, usize::MAX);
        for (k, (block, (from, to))) in [yes, no].into_iter().zip(ends).enumerate() {
            self.at(block);
            (self.live, self.low) = (live, low);
            if let Some(start) = start {
                let e = self.get(start);
                self.set(self.eptr, e);
            }
            fails[k] = self.seq(from, to, fail)?;
            self.mark(which, k as i64);
            (most, least) = (most.max(self.live), least.min(self.low));
            self.jump(joined);
        }
        self.sure = sure;
        (self.live, self.low) = (most, least);
        if !self.nested && fails == [fail; 2] {
            self.at(joined);
            return Some(fail);
        }
        let back = self.block();
        self.at(back);
        let n = if self.nested {
            self.pop::<1>()[0]
        } else {
            self.get(which)
        };
        self.br(n, fails[1], fails[0]);
        self.at(joined);
        Some(back)
    }

    /// php-pcre: the call of the group at `group`, which turns back. When the
    /// group has one branch, which starts with a character, the call fails
    /// here without that character: `(\((?:[^()]|(?1))*\))` tries it at each
    /// closing bracket. The interpreter makes a frame for the branch.
    fn call_of(&mut self, group: usize, fail: Block) -> Option<()> {
        let live = self.live;
        let one_branch = matches!(
            *self.insts().get(group)?,
            Inst::OuterBra { next: NONE } | Inst::Bra { next: NONE } | Inst::Group { next: NONE }
        );
        if let (true, Some(&Inst::One(item))) = (one_branch, self.insts().get(group + 1)) {
            self.count();
            self.one(item, fail)?;
        }
        self.jump(self.bail);
        let never = self.block();
        self.at(never);
        self.live = live;
        Some(())
    }

    /// php-pcre: a back reference, the text of a capture once more. One that
    /// is not set matches nothing.
    fn reference(&mut self, group: u16, caseless: bool, fail: Block) {
        let at = 16 * (i32::from(group) - 1);
        let (from, to) = (self.load(self.buf, at), self.load(self.buf, at + 8));
        let unset = self.em.int(-1);
        let set = self.cmp(IntCC::NotEqual, from, unset);
        self.need(set, fail);
        let (e, len) = (self.get(self.eptr), self.em.e.len);
        let on = self.em.b.ins().isub(e, from);
        let after = self.em.b.ins().iadd(to, on);
        let ok = self.cmp(IntCC::UnsignedLessThanOrEqual, after, len);
        self.need(ok, fail);
        let (head, look, done) = (self.with_param(), self.block(), self.block());
        self.jump_with(head, from);
        self.at(head);
        let p = self.param(head);
        let more = self.cmp(IntCC::UnsignedLessThan, p, to);
        self.br(more, look, done);
        self.at(look);
        let here = self.em.b.ins().iadd(p, on);
        let mut units = [self.em.unit(p), self.em.unit(here)];
        if caseless {
            units = units.map(|unit| self.em.table(LCC_OFFSET, unit));
        }
        let ok = self.cmp(IntCC::Equal, units[0], units[1]);
        let next = self.add(p, 1);
        self.em
            .b
            .ins()
            .brif(ok, head, &[BlockArg::Value(next)], fail, &[]);
        self.at(done);
        self.set(self.eptr, after);
    }

    /// php-pcre: a character as a code unit and a mask: a unit matches when
    /// it is the unit with the bits of the mask set. A caseless letter whose two
    /// cases differ in one bit has that bit as its mask. `None` for the
    /// other items.
    fn masked(&self, item: Item) -> Option<(u8, u8)> {
        match item {
            Item::Char(c) => Some((c, 0)),
            Item::CharI(c) => {
                let set = self.set_of(item, false)?;
                let mut units = (0..=255u8).filter(|&u| set[usize::from(u)]);
                let (one, other) = (units.next()?, units.next());
                match (other, units.next()) {
                    (None, _) => Some((c, 0)),
                    (Some(other), None) if (one ^ other).is_power_of_two() => {
                        let bit = one ^ other;
                        Some((one | bit, bit))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// A run of characters, each a code unit and a mask, compared by
    /// words. php-pcre: the original takes characters without case alone.
    fn literal(&mut self, text: &[(u8, u8)], fail: Block) {
        let (e, len) = (self.get(self.eptr), self.em.e.len);
        let after = self.add(e, text.len() as i64);
        let ok = self.cmp(IntCC::UnsignedLessThanOrEqual, after, len);
        self.need(ok, fail);
        self.em.check_inside(e, text.len() as i64, len);
        let addr = self.em.b.ins().iadd(self.em.e.subject, e);
        let flags = MemFlagsData::new().with_notrap();
        let mut k = 0;
        while k < text.len() {
            let rest = &text[k..];
            let (size, ty) = match rest.len() {
                8.. => (8, I64),
                4.. => (4, I32),
                2.. => (2, I16),
                _ => (1, I8),
            };
            let (mut word, mut bits) = ([0u8; 8], [0u8; 8]);
            for (j, &(unit, mask)) in rest[..size].iter().enumerate() {
                (word[j], bits[j]) = (unit, mask);
            }
            let want = u64::from_le_bytes(word) as i64;
            let mask = u64::from_le_bytes(bits) as i64;
            let ok = if size == 1 {
                let unit = self.em.b.ins().uload8(I64, flags, addr, k as i32);
                let unit = match mask {
                    0 => unit,
                    _ => self.em.b.ins().bor_imm_u(unit, mask),
                };
                self.em.b.ins().icmp_imm_u(IntCC::Equal, unit, want)
            } else {
                let units = self.em.b.ins().load(ty, flags, addr, k as i32);
                if size == 8 {
                    let units = match mask {
                        0 => units,
                        _ => {
                            let mask = self.em.int(mask);
                            self.em.b.ins().bor(units, mask)
                        }
                    };
                    let want = self.em.int(want);
                    self.cmp(IntCC::Equal, units, want)
                } else {
                    let units = match mask {
                        0 => units,
                        _ => self.em.b.ins().bor_imm_u(units, mask),
                    };
                    self.em.b.ins().icmp_imm_u(IntCC::Equal, units, want)
                }
            };
            self.need(ok, fail);
            k += size;
        }
        self.set(self.eptr, after);
    }

    fn one(&mut self, item: Item, fail: Block) -> Option<()> {
        let (e, len) = (self.get(self.eptr), self.em.e.len);
        let ok = self.cmp(IntCC::UnsignedLessThan, e, len);
        self.need(ok, fail);
        if item != Item::AllAny {
            let unit = self.em.unit(e);
            let ok = self.test(item, unit, e, false)?;
            self.need(ok, fail);
        }
        let e = self.add(e, 1);
        self.set(self.eptr, e);
        Some(())
    }

    fn anchor(&mut self, op: u8, fail: Block) -> Option<()> {
        let (shim, next) = (self.with_param(), self.block());
        self.em.fail = shim;
        // Loaded here, as the values of the entry would keep registers.
        let e = &self.em.e;
        let entry = (e.flags, e.true_end, e.start_offset);
        self.em.e.flags = self.em.ctx_load(off::FLAGS);
        self.em.e.true_end = self.em.ctx_load(off::TRUE_END);
        self.em.e.start_offset = self.em.ctx_load(off::START_OFFSET);
        self.em.anchor(op, next)?;
        let e = &mut self.em.e;
        (e.flags, e.true_end, e.start_offset) = entry;
        self.at(shim);
        self.jump(fail);
        self.at(next);
        Some(())
    }

    fn word_boundary(&mut self, boundary: bool, fail: Block) {
        let (e, len) = (self.get(self.eptr), self.em.e.len);
        let zero = self.em.int(0);
        let (behind, here) = (self.block(), self.with_param());
        self.em
            .b
            .ins()
            .brif(e, behind, &[], here, &[BlockArg::Value(zero)]);
        self.at(behind);
        let p = self.add(e, -1);
        // `pcre2_match.c`, OP_WORD_BOUNDARY notes the units it looks at.
        if let Some((lo, _)) = self.used {
            let first = self.get(lo);
            let first = self.em.b.ins().umin(first, p);
            self.set(lo, first);
        }
        let bit = self.word_bit(p);
        self.jump_with(here, bit);
        self.at(here);
        let before = self.param(here);
        let (look, done) = (self.block(), self.with_param());
        let inside = self.cmp(IntCC::UnsignedLessThan, e, len);
        self.em
            .b
            .ins()
            .brif(inside, look, &[], done, &[BlockArg::Value(zero)]);
        self.at(look);
        if let Some((_, hi)) = self.used {
            let after = self.add(e, 1);
            let last = self.get(hi);
            let last = self.em.b.ins().umax(last, after);
            self.set(hi, last);
        }
        let bit = self.word_bit(e);
        self.jump_with(done, bit);
        self.at(done);
        let now = self.param(done);
        let cc = if boundary {
            IntCC::NotEqual
        } else {
            IntCC::Equal
        };
        let ok = self.cmp(cc, before, now);
        self.need(ok, fail);
    }

    fn word_bit(&mut self, at: Value) -> Value {
        let unit = self.em.unit(at);
        let types = self.em.table(CTYPES_OFFSET, unit);
        self.em.b.ins().band_imm_u(types, i64::from(CTYPE_WORD))
    }

    /// The code units that an item takes. `None` for a dot with a newline
    /// of several units.
    fn set_of(&self, item: Item, repeated: bool) -> Option<Set> {
        let t = self.tables;
        let (lcc, fcc) = (&t[LCC_OFFSET..], &t[FCC_OFFSET..]);
        let classes = self.em.prog.classes();
        let mut set = [false; 256];
        for (c, on) in set.iter_mut().enumerate() {
            let u = c as u8;
            *on = match item {
                Item::Char(x) => u == x,
                Item::CharI(x) if repeated => u == x || u == fcc[usize::from(x)],
                Item::CharI(x) => lcc[c] == lcc[usize::from(x)],
                Item::Not(x) => u != x,
                Item::NotI(x) => u != x && u != fcc[usize::from(x)],
                Item::Any => match self.em.newline {
                    Newline::One(n) => u != n,
                    _ => return None,
                },
                Item::AllAny => true,
                Item::Ctype(bit, want) => (t[CTYPES_OFFSET + c] & bit != 0) == want,
                Item::Class(n) => classes.get(usize::from(n))?[c / 8] >> (c % 8) & 1 != 0,
                // php-pcre: only UTF mode has it, which this scheme leaves.
                Item::Chars(_) => return None,
            };
        }
        Some(set)
    }

    fn in_range(&mut self, unit: Value, (lo, hi): (u8, u8), inside: bool) -> Value {
        let (low, high) = (i64::from(lo), i64::from(hi));
        let below = if inside {
            IntCC::UnsignedLessThanOrEqual
        } else {
            IntCC::UnsignedGreaterThan
        };
        if lo == hi {
            let cc = if inside {
                IntCC::Equal
            } else {
                IntCC::NotEqual
            };
            self.em.b.ins().icmp_imm_u(cc, unit, low)
        } else if lo == 0 {
            self.em.b.ins().icmp_imm_u(below, unit, high)
        } else if hi == 255 {
            let cc = if inside {
                IntCC::UnsignedGreaterThanOrEqual
            } else {
                IntCC::UnsignedLessThan
            };
            self.em.b.ins().icmp_imm_u(cc, unit, low)
        } else {
            let above = self.add(unit, -low);
            self.em.b.ins().icmp_imm_u(below, above, high - low)
        }
    }

    /// A test of a set with one comparison. A bit that is set first joins
    /// the two cases of letters.
    fn test_set(&mut self, set: &Set, unit: Value) -> Option<Value> {
        let list = ranges(set);
        match list[..] {
            [] => return Some(self.em.b.ins().iconst(I8, 0)),
            [(0, 255)] => return Some(self.em.b.ins().iconst(I8, 1)),
            [one] => return Some(self.in_range(unit, one, true)),
            _ => {}
        }
        let other: Set = std::array::from_fn(|c| !set[c]);
        if let [one] = ranges(&other)[..] {
            return Some(self.in_range(unit, one, false));
        }
        for shift in [5u8, 0, 1, 2, 3, 4, 6, 7] {
            let bit = 1u8 << shift;
            let mut with = (0..=255u8).filter(|&c| set[usize::from(c)] && c & bit != 0);
            let Some(lo) = with.next() else { continue };
            let hi = with.next_back().unwrap_or(lo);
            if (0..=255u8).all(|c| set[usize::from(c)] == (lo..=hi).contains(&(c | bit))) {
                let joined = self.em.b.ins().bor_imm_u(unit, i64::from(bit));
                return Some(self.in_range(joined, (lo, hi), true));
            }
        }
        None
    }

    fn test(&mut self, item: Item, unit: Value, eptr: Value, repeated: bool) -> Option<Value> {
        if let Some(set) = self.set_of(item, repeated) {
            if let Some(ok) = self.test_set(&set, unit) {
                return Some(ok);
            }
            if !matches!(item, Item::Ctype(..)) {
                if let [a, b] = ranges(&set)[..] {
                    let a = self.in_range(unit, a, true);
                    let b = self.in_range(unit, b, true);
                    return Some(self.em.b.ins().bor(a, b));
                }
            }
        }
        if repeated {
            self.em.test_rep(item, unit, eptr)
        } else {
            self.em.test_one(item, unit, eptr)
        }
    }

    /// The least count of a repeat.
    fn least(&mut self, item: Item, min: u32, fail: Block) -> Option<()> {
        if min == 0 {
            return Some(());
        }
        let (e, len) = (self.get(self.eptr), self.em.e.len);
        let after = self.add(e, i64::from(min));
        let ok = self.cmp(IntCC::UnsignedLessThanOrEqual, after, len);
        self.need(ok, fail);
        if item == Item::AllAny {
        } else if min <= 8 {
            for k in 0..min {
                let p = self.add(e, i64::from(k));
                let unit = self.em.unit(p);
                let ok = self.test(item, unit, p, true)?;
                self.need(ok, fail);
            }
        } else {
            let (head, look, done) = (self.with_param(), self.block(), self.block());
            self.jump_with(head, e);
            self.at(head);
            let p = self.param(head);
            let over = self.cmp(IntCC::Equal, p, after);
            self.br(over, done, look);
            self.at(look);
            let unit = self.em.unit(p);
            let ok = self.test(item, unit, p, true)?;
            let next = self.add(p, 1);
            self.em
                .b
                .ins()
                .brif(ok, head, &[BlockArg::Value(next)], fail, &[]);
            self.at(done);
        }
        self.set(self.eptr, after);
        Some(())
    }

    /// The end of the run of an item up to `stop`.
    fn run(&mut self, item: Item, from: Value, stop: Value) -> Option<Value> {
        let (head, look, done) = (self.with_param(), self.block(), self.block());
        self.jump_with(head, from);
        self.at(head);
        let p = self.param(head);
        let inside = self.cmp(IntCC::UnsignedLessThan, p, stop);
        self.br(inside, look, done);
        self.at(look);
        let unit = self.em.unit(p);
        let ok = self.test(item, unit, p, true)?;
        let next = self.add(p, 1);
        self.em
            .b
            .ins()
            .brif(ok, head, &[BlockArg::Value(next)], done, &[]);
        self.at(done);
        Some(p)
    }

    /// A failed try rules out the starts inside the run that it began with.
    fn note_run(&mut self, end: Value) {
        let done = if self.one_branch {
            end
        } else {
            // Another branch can match right after the run.
            let before = self.add(end, -1);
            let s = self.get(self.start);
            self.em.b.ins().smax(before, s)
        };
        self.set(self.skip, done);
    }

    fn rep(
        &mut self,
        i: usize,
        item: Item,
        mode: RepMode,
        min: u32,
        max: u32,
        fail: Block,
    ) -> Option<Block> {
        self.least(item, min, fail)?;
        if min == max {
            return Some(fail);
        }
        let lead = self.leads.contains(&i);
        let (from, len) = (self.get(self.eptr), self.em.e.len);
        let stop = if max == UNLIMITED {
            len
        } else {
            let most = self.add(from, i64::from(max - min));
            self.em.b.ins().umin(most, len)
        };
        if mode == RepMode::Min {
            return self.lazy(item, from, stop, lead, fail);
        }
        let end = if item == Item::AllAny {
            stop
        } else {
            self.run(item, from, stop)?
        };
        if lead {
            self.note_run(end);
        }
        self.set(self.eptr, end);
        if mode == RepMode::Possessive {
            return Some(fail);
        }
        let nested = self.nested;
        let (lo, cur) = (self.var(), self.var());
        if nested {
            self.push(&[from, end]);
        } else {
            self.set(lo, from);
            self.set(cur, end);
        }
        self.count();
        let (after, back, more) = (self.block(), self.block(), self.block());
        self.jump(after);
        self.at(back);
        if nested {
            let sp = self.get(self.sp);
            let (low, now) = (self.load(sp, -16), self.load(sp, -8));
            let none = self.block();
            let is = self.cmp(IntCC::Equal, now, low);
            self.br(is, none, more);
            self.at(none);
            let under = self.add(sp, -16);
            self.set(self.sp, under);
            self.jump(fail);
            self.at(more);
            let now = self.add(now, -1);
            self.store(now, sp, -8);
            self.set(self.eptr, now);
        } else {
            let (low, now) = (self.get(lo), self.get(cur));
            let is = self.cmp(IntCC::Equal, now, low);
            self.br(is, fail, more);
            self.at(more);
            let now = self.add(now, -1);
            let now = match self.insts().get(i + 1) {
                Some(&Inst::One(next)) if next != Item::AllAny => {
                    self.back_to(next, now, low, fail)?
                }
                _ => now,
            };
            self.set(cur, now);
            self.set(self.eptr, now);
        }
        self.live -= 1;
        self.count();
        self.jump(after);
        self.at(after);
        Some(back)
    }

    /// Gives back the characters of a repeat from `now` down to `low` until
    /// the one that the item after the repeat matches, as `rep()` does with
    /// the rest of the pattern, which fails at once at the others. Each one
    /// given back counts as a frame.
    fn back_to(&mut self, next: Item, now: Value, low: Value, fail: Block) -> Option<Value> {
        let (head, step, found) = (self.with_param(), self.block(), self.block());
        self.jump_with(head, now);
        self.at(head);
        let p = self.param(head);
        let unit = self.em.unit(p);
        let ok = self.test(next, unit, p, false)?;
        self.br(ok, found, step);
        self.at(step);
        self.live -= 1;
        self.count();
        let is = self.cmp(IntCC::Equal, p, low);
        let on = self.block();
        self.br(is, fail, on);
        self.at(on);
        let lower = self.add(p, -1);
        self.jump_with(head, lower);
        self.at(found);
        Some(p)
    }

    fn lazy(
        &mut self,
        item: Item,
        from: Value,
        stop: Value,
        lead: bool,
        fail: Block,
    ) -> Option<Block> {
        let nested = self.nested;
        let (cur, top) = (self.var(), self.var());
        if nested {
            self.push(&[stop, from]);
        } else {
            self.set(cur, from);
            self.set(top, stop);
        }
        self.count();
        let (after, back, look, none) = (self.block(), self.block(), self.block(), self.block());
        self.jump(after);
        self.at(back);
        let (now, stop) = if nested {
            let sp = self.get(self.sp);
            (self.load(sp, -8), self.load(sp, -16))
        } else {
            (self.get(cur), self.get(top))
        };
        let inside = self.cmp(IntCC::UnsignedLessThan, now, stop);
        self.br(inside, look, none);
        self.at(look);
        if item != Item::AllAny {
            let unit = self.em.unit(now);
            let ok = self.test(item, unit, now, true)?;
            self.need(ok, none);
        }
        let next = self.add(now, 1);
        if nested {
            let sp = self.get(self.sp);
            self.store(next, sp, -8);
        } else {
            self.set(cur, next);
        }
        self.live -= 1;
        self.count();
        self.set(self.eptr, next);
        self.jump(after);
        self.at(none);
        if lead {
            self.note_run(now);
        }
        if nested {
            let sp = self.get(self.sp);
            let sp = self.add(sp, -16);
            self.set(self.sp, sp);
        }
        self.jump(fail);
        self.at(after);
        Some(back)
    }

    /// A bracket. Returns the block that goes back into it and the index
    /// after its ket.
    fn group(&mut self, bra: usize, zero: Zero, fail: Block) -> Option<(Block, usize)> {
        let ket = *self.kets.get(bra)?;
        let Inst::Ket {
            kind, cap, pops, ..
        } = *self.insts().get(ket)?
        else {
            return None;
        };
        let counts_all = matches!(self.insts().get(bra)?, Inst::Group { .. });
        let branches = self.branches(bra, ket)?;
        let choice = self.has_choice(bra + 1, ket);
        if zero != Zero::No {
            self.count();
        }
        let greedy = zero == Zero::Greedy;
        let back = match (kind, zero) {
            (OP_KET, Zero::No) => self.plain(&branches, counts_all, cap, choice, fail)?,
            (OP_KET, Zero::Greedy) => self.optional(&branches, counts_all, cap, fail)?,
            (OP_KET, Zero::Lazy) => self.optional_lazily(&branches, counts_all, cap, fail)?,
            (OP_KETRMAX, Zero::No | Zero::Greedy) => {
                let captures = self.has_capture(bra + 1, ket + 1);
                self.repeated(
                    &branches, counts_all, cap, pops, choice, captures, greedy, fail,
                )?
            }
            // php-pcre: the original leaves lazy groups to the first scheme.
            (OP_KETRMIN, Zero::No | Zero::Lazy) => {
                let zero = zero == Zero::Lazy;
                self.repeated_lazily(&branches, counts_all, cap, pops, choice, zero, fail)?
            }
            _ => return None,
        };
        Some((back, ket + 1))
    }

    /// The branches of a bracket that starts at `gstart`.
    fn body(
        &mut self,
        branches: &[(usize, usize)],
        counts_all: bool,
        gstart: Variable,
        fail: Block,
    ) -> Option<Block> {
        if let [(from, to)] = *branches {
            if counts_all {
                self.count();
            }
            return self.seq(from, to, fail);
        }
        let sure = std::mem::replace(&mut self.sure, false);
        let (joined, which) = (self.block(), self.var());
        let last = branches.len() - 1;
        let mut fails = Vec::new();
        let (live, low) = (self.live, self.low);
        let (mut most, mut least) = (live, usize::MAX);
        for (k, &(from, to)) in branches.iter().enumerate() {
            let next = if k == last { fail } else { self.block() };
            (self.live, self.low) = (live, low);
            if k > 0 {
                let s = self.get(gstart);
                self.set(self.eptr, s);
            }
            if counts_all || k != last {
                self.count();
            }
            fails.push(self.seq(from, to, next)?);
            self.mark(which, k as i64);
            (most, least) = (most.max(self.live), least.min(self.low));
            self.jump(joined);
            if k != last {
                self.at(next);
            }
        }
        (self.live, self.low) = (most, least);
        let back = self.block();
        self.at(back);
        let n = if self.nested {
            self.pop::<1>()[0]
        } else {
            self.get(which)
        };
        for (k, &into) in fails.iter().enumerate() {
            if k == last {
                self.jump(into);
            } else {
                let more = self.block();
                let is = self.em.b.ins().icmp_imm_u(IntCC::Equal, n, k as i64);
                self.br(is, into, more);
                self.at(more);
            }
        }
        self.at(joined);
        self.sure = sure;
        Some(back)
    }

    /// Sets a capture at the end of its bracket.
    fn capture(&mut self, cap: u16, gstart: Variable, fail: Block) -> Block {
        if cap == 0 {
            return fail;
        }
        let (at, buf) = (16 * (i32::from(cap) - 1), self.buf);
        let all = self.insts().iter().filter_map(sets);
        let twice = all.filter(|&c| c == cap).count() > 1;
        // php-pcre: the old value stays in variables outside a repeated group
        // and inside one that nothing goes back into.
        let keep = !self.sure && (self.looped || twice);
        let (nested, mut vars) = (self.nested, None);
        if keep {
            let old = [self.load(buf, at), self.load(buf, at + 8)];
            if nested {
                self.push(&old);
            } else {
                let [s, e] = *vars.insert([self.var(), self.var()]);
                self.set(s, old[0]);
                self.set(e, old[1]);
            }
        }
        let (s, e) = (self.get(gstart), self.get(self.eptr));
        self.store(s, buf, at);
        self.store(e, buf, at + 8);
        if self.sure {
            // Every match sets it again.
            return fail;
        }
        let back = self.block();
        self.aside(back, |two| {
            let [s, e] = if let Some(vars) = vars {
                vars.map(|var| two.get(var))
            } else if keep {
                two.pop::<2>()
            } else {
                let none = two.em.int(-1);
                [none, none]
            };
            two.store(s, buf, at);
            two.store(e, buf, at + 8);
            two.jump(fail);
        });
        back
    }

    /// A bracket that matches once.
    fn plain(
        &mut self,
        branches: &[(usize, usize)],
        counts_all: bool,
        cap: u16,
        choice: bool,
        fail: Block,
    ) -> Option<Block> {
        let gstart = self.var();
        let needs = cap != 0 || branches.len() > 1;
        let fail = if self.nested && needs && choice {
            let old = self.get(gstart);
            self.push(&[old]);
            let undo = self.block();
            self.aside(undo, |two| {
                let [old] = two.pop::<1>();
                two.set(gstart, old);
                two.jump(fail);
            });
            undo
        } else {
            fail
        };
        if needs {
            let e = self.get(self.eptr);
            self.set(gstart, e);
        }
        let back = self.body(branches, counts_all, gstart, fail)?;
        Some(self.capture(cap, gstart, back))
    }

    /// A bracket that matches once or not at all, the first rather.
    fn optional(
        &mut self,
        branches: &[(usize, usize)],
        counts_all: bool,
        cap: u16,
        fail: Block,
    ) -> Option<Block> {
        let (gstart, mark, nested) = (self.var(), self.var(), self.nested);
        if nested {
            let old = self.get(gstart);
            self.push(&[old]);
        }
        let e = self.get(self.eptr);
        self.set(gstart, e);
        let (none, after, back) = (self.block(), self.block(), self.block());
        let low = self.low;
        let sure = std::mem::replace(&mut self.sure, false);
        let into = self.body(branches, counts_all, gstart, none)?;
        let into = self.capture(cap, gstart, into);
        self.sure = sure;
        self.mark(mark, 1);
        self.jump(after);
        self.at(none);
        let e = self.get(gstart);
        self.set(self.eptr, e);
        self.low = low;
        self.mark(mark, 0);
        self.jump(after);
        self.at(back);
        if nested {
            let [m] = self.pop::<1>();
            let out = self.block();
            self.br(m, into, out);
            self.at(out);
            let [old] = self.pop::<1>();
            self.set(gstart, old);
            self.jump(fail);
        } else {
            let m = self.get(mark);
            self.br(m, into, fail);
        }
        self.at(after);
        Some(back)
    }

    /// php-pcre: a bracket that matches once or not at all, the second
    /// rather.
    fn optional_lazily(
        &mut self,
        branches: &[(usize, usize)],
        counts_all: bool,
        cap: u16,
        fail: Block,
    ) -> Option<Block> {
        let (gstart, mark, nested) = (self.var(), self.var(), self.nested);
        if nested {
            let old = self.get(gstart);
            self.push(&[old]);
        }
        let e = self.get(self.eptr);
        self.set(gstart, e);
        let (enter, none, after, back) = (self.block(), self.block(), self.block(), self.block());
        let (live, low) = (self.live, self.low);
        self.mark(mark, 0);
        let least = self.low;
        self.jump(after);

        // The way without the group failed.
        self.at(enter);
        let e = self.get(gstart);
        self.set(self.eptr, e);
        self.low = low;
        let sure = std::mem::replace(&mut self.sure, false);
        let into = self.body(branches, counts_all, gstart, none)?;
        let into = self.capture(cap, gstart, into);
        self.sure = sure;
        self.mark(mark, 1);
        self.jump(after);

        self.at(none);
        if nested {
            let [old] = self.pop::<1>();
            self.set(gstart, old);
        }
        self.jump(fail);
        self.at(back);
        let m = if nested {
            self.pop::<1>()[0]
        } else {
            self.get(mark)
        };
        self.br(m, into, enter);
        self.at(after);
        (self.live, self.low) = (live.max(self.live), least);
        Some(back)
    }

    /// php-pcre: a bracket with a lazy repeat without an upper limit. A word
    /// for each way on, after an iteration or before the first, has the
    /// place of it and says how it ends: 1 when nothing is before it, and 2
    /// after an empty iteration, which starts no other.
    #[allow(clippy::too_many_arguments)]
    fn repeated_lazily(
        &mut self,
        branches: &[(usize, usize)],
        counts_all: bool,
        cap: u16,
        pops: bool,
        choice: bool,
        zero: bool,
        fail: Block,
    ) -> Option<Block> {
        let needs = cap != 0 || branches.len() > 1 || pops;
        let save = needs && choice;
        let gstart = self.var();
        let (enter, enter_fail) = (self.block(), self.block());
        let (after, back) = (self.block(), self.block());
        let e = self.get(self.eptr);
        let word = self.em.b.ins().ishl_imm_u(e, 2);
        let word = self.add(word, 1);
        self.push(&[word]);
        let least = self.low;
        self.jump(if zero { after } else { enter });

        self.at(enter);
        let sp = self.get(self.sp);
        let top = self.add(sp, self.reserve);
        let ok = self.cmp(IntCC::UnsignedLessThanOrEqual, top, self.stack_end);
        self.need(ok, self.room);
        self.room_used = true;
        let (live, low) = (self.live, self.low);
        let outer = std::mem::replace(&mut self.nested, true);
        let looped = std::mem::replace(&mut self.looped, true);
        let sure = std::mem::replace(&mut self.sure, false);
        if save {
            let old = self.get(gstart);
            self.push(&[old]);
        }
        if needs {
            let e = self.get(self.eptr);
            self.set(gstart, e);
        }
        let into = self.body(branches, counts_all, gstart, enter_fail)?;
        let into = self.capture(cap, gstart, into);
        let words = self.low - low + 1;
        let e = self.get(self.eptr);
        if pops {
            let s = self.get(gstart);
            let (empty, more) = (self.block(), self.block());
            let is = self.cmp(IntCC::Equal, e, s);
            self.br(is, empty, more);
            self.at(empty);
            let none = self.em.int(2);
            self.push(&[none]);
            self.jump(after);
            self.at(more);
        }
        self.count();
        let frames = self.live - live;
        if frames * self.iteration.1 > self.iteration.0 * words {
            self.iteration = (frames, words);
        }
        let word = self.em.b.ins().ishl_imm_u(e, 2);
        self.push(&[word]);
        self.jump(after);
        self.nested = outer;
        self.looped = looped;
        self.sure = sure;

        // No iteration matches there. The one before goes on instead.
        self.at(enter_fail);
        if save {
            let [old] = self.pop::<1>();
            self.set(gstart, old);
        }
        let [word] = self.pop::<1>();
        let first = self.em.b.ins().band_imm_u(word, 1);
        self.br(first, fail, into);

        // The way on failed.
        self.at(back);
        let sp = self.get(self.sp);
        let word = self.load(sp, -8);
        let empty = self.em.b.ins().band_imm_u(word, 2);
        let (drop, more) = (self.block(), self.block());
        self.br(empty, drop, more);
        self.at(drop);
        let sp = self.add(sp, -8);
        self.set(self.sp, sp);
        self.jump(into);
        self.at(more);
        let e = self.em.b.ins().ushr_imm_u(word, 2);
        self.set(self.eptr, e);
        self.jump(enter);
        self.at(after);
        self.low = least;
        Some(back)
    }

    /// A bracket with a greedy repeat without an upper limit.
    #[allow(clippy::too_many_arguments)]
    fn repeated(
        &mut self,
        branches: &[(usize, usize)],
        counts_all: bool,
        cap: u16,
        pops: bool,
        choice: bool,
        captures: bool,
        zero: bool,
        fail: Block,
    ) -> Option<Block> {
        let needs = cap != 0 || branches.len() > 1 || pops;
        let save = needs && choice;
        // An iteration that leaves nothing behind goes back by its word
        // alone, and no iteration at all is one word more.
        let simple = !choice && !captures;
        let marks = zero && !simple;
        let gstart = self.var();
        let outside = self.low;
        let (iter, iter_fail, after) = (self.block(), self.block(), self.block());
        if save {
            let old = self.get(gstart);
            self.push(&[old]);
        }
        let e = self.get(self.eptr);
        if marks {
            let twice = self.em.b.ins().ishl_imm_u(e, 1);
            let word = self.add(twice, 1);
            self.push(&[word]);
        } else {
            let none = self.em.int(0);
            if zero {
                let word = self.add(e, 1);
                self.push(&[none, word]);
            } else {
                self.push(&[none]);
            }
        }
        self.jump(iter);

        self.at(iter);
        let sp = self.get(self.sp);
        let top = self.add(sp, self.reserve);
        let ok = self.cmp(IntCC::UnsignedLessThanOrEqual, top, self.stack_end);
        self.need(ok, self.room);
        self.room_used = true;
        let (live, low) = (self.live, self.low);
        let outer = std::mem::replace(&mut self.nested, true);
        let looped = std::mem::replace(&mut self.looped, true);
        let sure = std::mem::replace(&mut self.sure, false);
        if needs {
            let e = self.get(self.eptr);
            self.set(gstart, e);
        }
        let into = self.body(branches, counts_all, gstart, iter_fail)?;
        let into = self.capture(cap, gstart, into);
        let words = self.low - low + 1 + usize::from(save);
        let e = self.get(self.eptr);
        if pops {
            // An empty iteration leaves the group without a point.
            let s = self.get(gstart);
            let (empty, more) = (self.block(), self.block());
            let is = self.cmp(IntCC::Equal, e, s);
            self.br(is, empty, more);
            self.at(empty);
            if marks {
                let none = self.em.int(0);
                self.push(&[none]);
            }
            self.jump(after);
            self.at(more);
        }
        self.count();
        let frames = self.live - live;
        if frames * self.iteration.1 > self.iteration.0 * words {
            self.iteration = (frames, words);
        }
        if save {
            let s = self.get(gstart);
            self.push(&[s]);
        }
        let word = if marks {
            self.em.b.ins().ishl_imm_u(e, 1)
        } else {
            self.add(e, 1)
        };
        self.push(&[word]);
        self.jump(iter);
        self.nested = outer;
        self.looped = looped;
        self.sure = sure;

        self.at(iter_fail);
        let [word] = self.pop::<1>();
        if save {
            let [s] = self.pop::<1>();
            self.set(gstart, s);
        }
        if marks {
            let e = self.em.b.ins().ushr_imm_u(word, 1);
            self.set(self.eptr, e);
            let first = self.em.b.ins().band_imm_u(word, 1);
            self.push(&[first]);
            self.jump(after);
        } else {
            let leave = self.block();
            self.br(word, leave, fail);
            self.at(leave);
            let e = self.add(word, -1);
            self.set(self.eptr, e);
            self.jump(after);
        }
        let back = if marks {
            let back = self.block();
            self.at(back);
            let [first] = self.pop::<1>();
            self.br(first, fail, into);
            back
        } else {
            into
        };
        self.at(after);
        // The words before the first iteration make up for those that the
        // end of the last one takes back. Only an empty iteration leaves
        // frames that no finished one has.
        self.low = outside;
        if !pops {
            self.live = live;
        }
        Some(back)
    }

    /// The repeats that branches begin with, when a failed try rules out
    /// the starts inside their runs.
    fn find_leads(&self) -> Option<Vec<usize>> {
        // php-pcre: a later start gives a capture another text, and an
        // anchored pattern has none.
        if self.reads || self.single {
            return None;
        }
        let ket = *self.kets.first()?;
        let branches = self.branches(0, ket)?;
        let insts = self.insts();
        let (mut leads, mut sets) = (Vec::new(), Vec::<Set>::new());
        for &(from, _) in &branches {
            let mut i = from;
            while let Some(&(Inst::Bra { next: NONE } | Inst::Group { next: NONE })) = insts.get(i)
            {
                match *insts.get(*self.kets.get(i)?)? {
                    Inst::Ket { kind: OP_KET, .. } => i += 1,
                    _ => break,
                }
            }
            // A try that reaches the repeat has passed the test of its place,
            // so a match from a later start in the run gives one from this
            // start too.
            while let Some(Inst::WordBoundary(_)) = insts.get(i) {
                i += 1;
            }
            let (set, lead) = match *insts.get(i)? {
                Inst::One(item) => (self.set_of(item, false), false),
                Inst::Rep { item, min, max, .. } => {
                    let set = if min > 0 {
                        self.set_of(item, true)
                    } else {
                        None
                    };
                    (set, min <= 1 && max == UNLIMITED)
                }
                _ => (None, false),
            };
            if lead {
                leads.push(i);
            }
            if branches.len() > 1 {
                sets.push(set?);
            }
        }
        for (k, a) in sets.iter().enumerate() {
            for b in &sets[k + 1..] {
                if (0..256).any(|c| a[c] && b[c]) {
                    return None;
                }
            }
        }
        Some(leads)
    }
}
