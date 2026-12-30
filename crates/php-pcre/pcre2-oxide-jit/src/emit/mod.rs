//! The IR of the tries of a match, made from the instructions of a program.
//!
//! When a try fails, the function looks for the next start whose code unit
//! can start a match and tries there, up to the last start of the `Ctx`. A
//! try runs the instructions in the order of `match()` in
//! pcre2_match.c. Each instruction is a block, and the state of the try
//! lives in variables of the builder. A backtracking point is a record of
//! four words in the buffer of the frames: the position, a word for the
//! instruction, the frame of the group and a tag. The tag of a point is
//! the number of its block of resumption shifted left by one. The tag of
//! the old value of a capture has the low bit set and its slot above it.
//! A test that fails goes to the block that pops the last record, restores
//! a capture or goes on at the block of a point.
//!
//! Each point counts as a frame of the original against the match limit
//! and the depth limit, and the buffer grows at the depth where the frames
//! of the original would outgrow it, so the limits stop a try where they
//! stop the original.

mod char;
mod group;
mod rep;
#[cfg(test)]
mod tests;
mod two;

use std::cell::Cell;
use std::collections::HashMap;

use cranelift_codegen::entity::EntityRef;
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types::{I32, I64};
use cranelift_codegen::ir::{
    AbiParam, Block, BlockArg, Function, InstBuilder, JumpTableData, MemFlagsData, SigRef,
    Signature, TrapCode, UserFuncName, Value,
};
use cranelift_codegen::isa::OwnedTargetIsa;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use pcre2_oxide::raw::internal::{
    FirstUnits, Inst, Program, MAX_INSTS, NATIVE_MATCH, NATIVE_NOMATCH,
};
use pcre2_oxide::raw::{PCRE2_ERROR_DEPTHLIMIT, PCRE2_ERROR_INTERNAL, PCRE2_ERROR_MATCHLIMIT};

pub(crate) use self::char::Newline;
pub(crate) use self::two::second;
use crate::call::{off, F_EMPTY_FAILS, F_END_ANCHORED, REC};

/// The trap of an access outside the subject or the buffer.
const OUTSIDE: TrapCode = TrapCode::unwrap_user(1);

/// The starts that the native code looks at for a pattern with one first
/// code unit before it leaves the search to Rust, which finds a rare code
/// unit faster.
const NEAR_STARTS: i64 = 32;

/// Where a backtracking point goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Resume {
    /// Nowhere. The point counts as a frame, and backtracking goes on
    /// before it.
    Fail,
    /// The branch of the whole pattern at an `Alt`.
    OuterNext(u32),
    /// The branch at an `Alt` of a group without a point of a group.
    BraNext(u32),
    /// The branch at an `Alt` of a group with a point of a group.
    GroupNext(u32),
    /// The instruction at an index.
    Goto(u32),
    /// One more character of the lazy repeat at an instruction.
    RepMin(u32),
    /// One character less of the greedy repeat of a character or a type.
    RepMax(u32),
    /// One character less of the greedy repeat of a class.
    RepClass(u32),
    // php-pcre: the points of assertions, which the original leaves to
    // the interpreter.
    /// The branch at an `Alt` of a positive assertion.
    AssertNext(u32),
    /// The branch at an `Alt` of a negative assertion.
    AssertNotNext(u32),
    /// The frame before a positive assertion that matched, which fails
    /// as the frames inside the assertion are gone. The depth goes back to
    /// that of the frame, in the second word.
    Cut,
}

/// Where a word of the state of a try lives.
#[derive(Clone, Copy)]
enum Place {
    Var(Variable),
    /// The field of the `Ctx` at an offset. Every variable is live in
    /// nearly every block, which costs the register allocator much time.
    Ctx(i32),
}

/// The state of a try.
struct Vars {
    /// The start of the try.
    start: Place,
    /// The position in the subject.
    eptr: Place,
    /// The words of the buffer in use, the captures and the records.
    top: Place,
    /// The points on the buffer.
    depth: Place,
    calls: Place,
    /// The furthest and the earliest positions that the try looked at.
    last_used: Place,
    start_used: Place,
    /// The words of the captures that are set.
    otop: Place,
    /// The record of the innermost group.
    group: Place,
    /// The buffer and its ready words, which change on a call of `room`.
    buf: Place,
    cap: Place,
    hot_limit: Place,
    /// The words of the point that backtracking popped.
    rec_eptr: Place,
    rec_aux: Place,
    rec_group: Place,
}

/// Values that the entry block loads from the `Ctx`. The entry block comes
/// before every other one, so each block can use them.
struct Entry {
    ctx: Value,
    subject: Value,
    len: Value,
    true_end: Value,
    start_offset: Value,
    tables: Value,
    classes: Value,
    base: Value,
    match_limit: Value,
    depth_limit: Value,
    flags: Value,
}

struct Emitter<'p, 'f> {
    b: FunctionBuilder<'f>,
    prog: &'p Program,
    newline: Newline,
    v: Vars,
    e: Entry,
    /// The block of each instruction.
    blocks: Vec<Block>,
    /// Notes its argument as a used position and backtracks.
    fail: Block,
    /// Pops the last record.
    back: Block,
    /// Returns its argument.
    exit: Block,
    /// The blocks of resumption in the order of their numbers.
    resumes: Vec<(Resume, Block)>,
    numbers: HashMap<Resume, usize>,
    room: SigRef,
    /// php-pcre: the signature of the call back for a test of a character
    /// above 255.
    wide: SigRef,
    /// The blocks that give back the characters of a greedy repeat, by
    /// its instruction.
    backoffs: HashMap<u32, Block>,
    /// The blocks that enter a branch of the whole pattern, by its `Alt`,
    /// and those whose body is still to make.
    outer_blocks: HashMap<u32, Block>,
    outer_pending: Vec<(u32, Block)>,
    /// The end of the furthest field of the `Ctx` that the code reads or
    /// writes after its entry.
    reach: i32,
}

/// The function of a try of `prog`, or `None` when it is too large.
pub(crate) fn function(isa: &OwnedTargetIsa, prog: &Program, newline: Newline) -> Option<Function> {
    let insts = prog.insts();
    if insts.len() > MAX_INSTS || isa.pointer_type() != I64 {
        return None;
    }
    // php-pcre: the newlines of Unicode above 127 have several code units,
    // which the tests of newlines do not read.
    if prog.utf() && newline == Newline::Any {
        return None;
    }
    let call_conv = isa.default_call_conv();
    let mut sig = Signature::new(call_conv);
    sig.params.push(AbiParam::new(I64));
    sig.returns.push(AbiParam::new(I32));
    let mut room = Signature::new(call_conv);
    room.params.extend([AbiParam::new(I64); 3]);
    room.returns.push(AbiParam::new(I32));

    let (mut func, mut fctx) = take_parts(sig);
    let mut b = FunctionBuilder::new(&mut func, &mut fctx);
    // php-pcre: `wide(ctx, test, at)` has the signature of `room`.
    let wide = b.import_signature(room.clone());
    let room = b.import_signature(room);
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
    let mut var = || Place::Var(b.declare_var(I64));
    let v = Vars {
        start: Place::Ctx(off::START),
        eptr: var(),
        top: var(),
        depth: Place::Ctx(off::DEPTH),
        calls: Place::Ctx(off::CALLS),
        last_used: Place::Ctx(off::LAST_USED),
        start_used: Place::Ctx(off::START_USED),
        otop: Place::Ctx(off::OTOP),
        group: Place::Ctx(off::GROUP),
        buf: var(),
        cap: Place::Ctx(off::CAP),
        hot_limit: Place::Ctx(off::HOT_LIMIT),
        rec_eptr: Place::Ctx(off::REC_EPTR),
        rec_aux: Place::Ctx(off::REC_AUX),
        rec_group: Place::Ctx(off::REC_GROUP),
    };
    let blocks = insts.iter().map(|_| b.create_block()).collect();
    let (fail, back, exit) = (b.create_block(), b.create_block(), b.create_block());
    b.append_block_param(fail, I64);
    b.append_block_param(exit, I32);

    let mut em = Emitter {
        b,
        prog,
        newline,
        v,
        e,
        blocks,
        fail,
        back,
        exit,
        resumes: Vec::new(),
        numbers: HashMap::new(),
        room,
        wide,
        backoffs: HashMap::new(),
        outer_blocks: HashMap::new(),
        outer_pending: Vec::new(),
        reach: 0,
    };
    em.entry()?;
    for i in 0..insts.len() {
        em.inst(i)?;
    }
    em.backtracking()?;
    em.b.seal_all_blocks();
    em.b.finalize(isa.frontend_config());
    PARTS.with(|parts| parts.builder.set(Some(fctx)));
    // php-pcre: see `drop_dead_loads()`.
    drop_dead_loads(&mut func);
    Some(func)
}

/// php-pcre: the function and the context of its builder of the last pattern
/// of the thread, whose buffers the next one uses again.
struct Parts {
    func: Cell<Option<Box<Function>>>,
    builder: Cell<Option<FunctionBuilderContext>>,
}

thread_local! {
    static PARTS: Parts = const {
        Parts {
            func: Cell::new(None),
            builder: Cell::new(None),
        }
    };
}

/// php-pcre: frees the kept buffers.
pub(crate) fn release_parts() {
    PARTS.with(|parts| {
        parts.func.set(None);
        parts.builder.set(None);
    });
}

/// php-pcre: a function with no code and the context of its builder.
fn take_parts(sig: Signature) -> (Function, FunctionBuilderContext) {
    let (func, builder) = PARTS.with(|parts| (parts.func.take(), parts.builder.take()));
    let func = match func {
        Some(mut func) => {
            func.signature = sig;
            func.name = UserFuncName::default();
            *func
        }
        None => Function::with_name_signature(UserFuncName::default(), sig),
    };
    (func, builder.unwrap_or_default())
}

/// php-pcre: keeps the buffers of a function that was cleared.
pub(crate) fn keep_function(func: Function) {
    PARTS.with(|parts| parts.func.set(Some(Box::new(func))));
}

/// php-pcre: removes the loads whose values nothing uses, for which
/// Cranelift makes code all the same: the fields of the `Ctx` that the
/// entry reads and the pattern does not need. Every load of the code is
/// of memory that cannot trap.
pub(crate) fn drop_dead_loads(func: &mut Function) {
    let mut used = vec![false; func.dfg.num_values()];
    for block in func.layout.blocks() {
        for inst in func.layout.block_insts(block) {
            for v in func.dfg.inst_values(inst) {
                if let Some(on) = used.get_mut(func.dfg.resolve_aliases(v).index()) {
                    *on = true;
                }
            }
        }
    }
    let dead: Vec<_> = func
        .layout
        .blocks()
        .flat_map(|block| func.layout.block_insts(block))
        .filter(|&inst| {
            let data = &func.dfg.insts[inst];
            let quiet = data
                .memflags_data(&func.dfg)
                .is_some_and(|flags| flags.notrap() && !flags.volatile());
            data.opcode().can_load()
                && !data.opcode().can_store()
                && quiet
                && func
                    .dfg
                    .inst_results(inst)
                    .iter()
                    .all(|v| !used.get(v.index()).copied().unwrap_or(true))
        })
        .collect();
    for inst in dead {
        func.layout.remove_inst(inst);
    }
}

impl Emitter<'_, '_> {
    fn int(&mut self, n: i64) -> Value {
        self.b.ins().iconst(I64, n)
    }

    fn get(&mut self, from: Place) -> Value {
        match from {
            Place::Var(var) => self.b.use_var(var),
            Place::Ctx(at) => self.ctx_load(at),
        }
    }

    fn set(&mut self, to: Place, value: Value) {
        match to {
            Place::Var(var) => self.b.def_var(var, value),
            Place::Ctx(at) => self.ctx_store(value, at),
        }
    }

    fn ctx_load(&mut self, at: i32) -> Value {
        self.reach = self.reach.max(at + 8);
        self.b
            .ins()
            .load(I64, MemFlagsData::trusted(), self.e.ctx, at)
    }

    fn ctx_store(&mut self, value: Value, at: i32) {
        self.reach = self.reach.max(at + 8);
        self.b
            .ins()
            .store(MemFlagsData::trusted(), value, self.e.ctx, at);
    }

    /// A flag of the `Ctx` as a condition.
    fn flag(&mut self, bit: u64) -> Value {
        let set = self.b.ins().band_imm_u(self.e.flags, bit as i64);
        self.b.ins().icmp_imm_u(IntCC::NotEqual, set, 0)
    }

    /// The block of the instruction after `i`.
    fn next(&self, i: usize) -> Option<Block> {
        self.blocks.get(i + 1).copied()
    }

    /// Goes on in a new block when `cond` is false.
    fn branch_if(&mut self, cond: Value, to: Block, args: &[BlockArg]) {
        let cont = self.b.create_block();
        self.b.ins().brif(cond, to, args, cont, &[]);
        self.b.switch_to_block(cont);
    }

    /// Fails with `fold` as a used position when `cond` is true.
    fn fail_if(&mut self, cond: Value, fold: Value) {
        self.branch_if(cond, self.fail, &[BlockArg::Value(fold)]);
    }

    /// Returns `rc` when `cond` is true.
    fn exit_if(&mut self, cond: Value, rc: i32) {
        let rc = self.b.ins().iconst(I32, i64::from(rc));
        self.branch_if(cond, self.exit, &[BlockArg::Value(rc)]);
    }

    fn exit_with(&mut self, rc: i32) {
        let rc = self.b.ins().iconst(I32, i64::from(rc));
        self.b.ins().jump(self.exit, &[BlockArg::Value(rc)]);
    }

    /// In a debug build, stops the program when `count` units from `at` are
    /// not below `end`. The fuzzers look for such a stop.
    fn check_inside(&mut self, at: Value, count: i64, end: Value) {
        if !cfg!(debug_assertions) {
            return;
        }
        // Two tests, as `at + count` can wrap.
        let outside = IntCC::UnsignedGreaterThanOrEqual;
        let first = self.b.ins().icmp(outside, at, end);
        let last = self.b.ins().iadd_imm_s(at, count - 1);
        let last = self.b.ins().icmp(outside, last, end);
        let bad = self.b.ins().bor(first, last);
        self.b.ins().trapnz(bad, OUTSIDE);
    }

    /// The address of the word `at` of the buffer, from which the code
    /// reads or writes `count` words.
    fn word(&mut self, at: Value, count: usize) -> Value {
        let cap = self.get(self.v.cap);
        self.check_inside(at, count as i64, cap);
        let buf = self.get(self.v.buf);
        let bytes = self.b.ins().ishl_imm_u(at, 3);
        self.b.ins().iadd(buf, bytes)
    }

    /// The state at the start of the first try, of which the `Ctx` has the
    /// rest, and its first frame, which
    /// counts as `NEW_FRAME` does without `MATCH_RECURSE`.
    fn entry(&mut self) -> Option<()> {
        let start = self.get(self.v.start);
        self.set(self.v.eptr, start);
        self.set(self.v.top, self.e.base);
        self.reload_buffer();

        let calls = self.get(self.v.calls);
        let over = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, calls, self.e.match_limit);
        self.exit_if(over, PCRE2_ERROR_MATCHLIMIT);
        let calls = self.b.ins().iadd_imm_s(calls, 1);
        self.set(self.v.calls, calls);
        let no_depth = self.b.ins().icmp_imm_u(IntCC::Equal, self.e.depth_limit, 0);
        self.exit_if(no_depth, PCRE2_ERROR_DEPTHLIMIT);
        let first = *self.blocks.first()?;
        self.b.ins().jump(first, &[]);
        Some(())
    }

    /// The number of the block of a resumption.
    fn resume(&mut self, at: Resume) -> i64 {
        let n = match self.numbers.get(&at) {
            Some(&n) => n,
            None => {
                let n = self.resumes.len();
                let block = self.b.create_block();
                self.resumes.push((at, block));
                self.numbers.insert(at, n);
                n
            }
        };
        n as i64
    }

    /// A point that goes on at `at`, `RMATCH`. The new frame counts as in
    /// `MATCH_RECURSE` and `NEW_FRAME`: the buffer grows where the frame
    /// would pass its end, then the match limit and the depth limit stop
    /// the try.
    fn push(&mut self, at: Resume, eptr: Value, aux: Value, group: Value) {
        let tag = self.resume(at) << 1;
        let depth = self.get(self.v.depth);
        let depth = self.b.ins().iadd_imm_s(depth, 1);
        self.set(self.v.depth, depth);
        let top = self.get(self.v.top);
        let cap = self.get(self.v.cap);
        let hot_limit = self.get(self.v.hot_limit);
        let deep = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, depth, hot_limit);
        let after = self.b.ins().iadd_imm_s(top, REC as i64);
        let full = self.b.ins().icmp(IntCC::UnsignedGreaterThan, after, cap);
        let slow_path = self.b.ins().bor(deep, full);
        let (slow, fast, store) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.ins().brif(slow_path, slow, &[], fast, &[]);

        self.b.switch_to_block(slow);
        self.b.set_cold_block(slow);
        let room = self.ctx_load(off::ROOM);
        let call = self
            .b
            .ins()
            .call_indirect(self.room, room, &[self.e.ctx, depth, top]);
        let rc = self.b.inst_results(call)[0];
        let failed = self.b.ins().icmp_imm_u(IntCC::NotEqual, rc, 0);
        self.branch_if(failed, self.exit, &[BlockArg::Value(rc)]);
        self.reload_buffer();
        self.limits(depth, true);
        self.b.ins().jump(store, &[]);

        self.b.switch_to_block(fast);
        self.limits(depth, false);
        self.b.ins().jump(store, &[]);

        self.b.switch_to_block(store);
        let calls = self.get(self.v.calls);
        let calls = self.b.ins().iadd_imm_s(calls, 1);
        self.set(self.v.calls, calls);
        let addr = self.word(top, REC);
        let tag = self.int(tag);
        for (k, value) in [eptr, aux, group, tag].into_iter().enumerate() {
            self.b
                .ins()
                .store(MemFlagsData::trusted(), value, addr, 8 * k as i32);
        }
        self.set(self.v.top, after);
    }

    /// The buffer after a call of `room`, which may move it.
    fn reload_buffer(&mut self) {
        let buf = self.ctx_load(off::BUF);
        self.set(self.v.buf, buf);
    }

    /// The match limit, and the depth limit when the depth has reached
    /// the lower of it and the depth of growth.
    fn limits(&mut self, depth: Value, with_depth: bool) {
        let calls = self.get(self.v.calls);
        let over = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, calls, self.e.match_limit);
        self.exit_if(over, PCRE2_ERROR_MATCHLIMIT);
        if with_depth {
            let over =
                self.b
                    .ins()
                    .icmp(IntCC::UnsignedGreaterThanOrEqual, depth, self.e.depth_limit);
            self.exit_if(over, PCRE2_ERROR_DEPTHLIMIT);
        }
    }

    fn inst(&mut self, i: usize) -> Option<()> {
        self.b.switch_to_block(*self.blocks.get(i)?);
        match *self.prog.insts().get(i)? {
            Inst::End => self.end(),
            Inst::One(item) => {
                let next = self.next(i)?;
                self.one(item, next)?;
            }
            Inst::Anchor(op) => {
                let next = self.next(i)?;
                self.anchor(op, next)?;
            }
            Inst::WordBoundary(boundary) => {
                let next = self.next(i)?;
                self.word_boundary(boundary, next);
            }
            // php-pcre: the word boundaries of UTF mode and of Unicode.
            Inst::Boundary { boundary, class } => {
                let next = self.next(i)?;
                self.boundary(boundary, class, next)?;
            }
            Inst::Rep {
                item,
                mode,
                min,
                max,
            } => self.rep(i, item, mode, min, max)?,
            inst @ (Inst::OuterBra { .. }
            | Inst::Bra { .. }
            | Inst::Group { .. }
            | Inst::Alt { .. }
            | Inst::Ket { .. }
            | Inst::BraZero { .. }
            | Inst::BraMinZero { .. }
            | Inst::SkipZero { .. }) => self.group_inst(i, inst)?,
            // php-pcre: assertions, `OP_REVERSE` and `OP_FAIL`.
            Inst::Assert { next, ket, not } => self.assert(i, next, ket, not)?,
            Inst::AssertKet { not } => self.assert_ket(i, not)?,
            Inst::Reverse(count) => {
                let next = self.next(i)?;
                self.reverse(count, next);
            }
            // `RRETURN(MATCH_NOMATCH)`.
            Inst::Fail => {
                let eptr = self.get(self.v.eptr);
                self.b.ins().jump(self.fail, &[BlockArg::Value(eptr)]);
            }
            // php-pcre: only the second scheme has code for these.
            Inst::Once { .. }
            | Inst::Possessive { .. }
            | Inst::CutKet { .. }
            | Inst::Cond { .. }
            | Inst::Cref(_)
            | Inst::CondKet
            | Inst::Ref { .. }
            | Inst::Leave { .. } => return None,
        }
        Some(())
    }

    /// `OP_END`, as `end()` of the interpreter has it.
    fn end(&mut self) {
        let eptr = self.get(self.v.eptr);
        let start = self.get(self.v.start);
        let empty = self.b.ins().icmp(IntCC::Equal, eptr, start);
        let refused = self.flag(F_EMPTY_FAILS);
        let empty_refused = self.b.ins().band(empty, refused);
        self.fail_if(empty_refused, eptr);
        let short = self.b.ins().icmp(IntCC::UnsignedLessThan, eptr, self.e.len);
        let anchored = self.flag(F_END_ANCHORED);
        let short_anchored = self.b.ins().band(short, anchored);
        self.fail_if(short_anchored, eptr);
        self.ctx_store(eptr, off::END);
        self.exit_with(NATIVE_MATCH);
    }

    /// The blocks that fail, backtrack, resume and exit.
    fn backtracking(&mut self) -> Option<()> {
        // A failed test notes how far it looked, `RRETURN`.
        self.b.switch_to_block(self.fail);
        let fold = self.b.block_params(self.fail)[0];
        let last_used = self.get(self.v.last_used);
        let last_used = self.b.ins().umax(last_used, fold);
        self.set(self.v.last_used, last_used);
        self.b.ins().jump(self.back, &[]);

        // The last record goes. A capture gets its old value back, and a
        // point goes on at its block.
        self.b.switch_to_block(self.back);
        let top = self.get(self.v.top);
        let empty = self
            .b
            .ins()
            .icmp(IntCC::UnsignedLessThanOrEqual, top, self.e.base);
        let failed = self.b.create_block();
        self.branch_if(empty, failed, &[]);
        let top = self.b.ins().iadd_imm_s(top, -(REC as i64));
        self.set(self.v.top, top);
        let addr = self.word(top, REC);
        let [eptr, aux, group, tag] =
            [0, 8, 16, 24].map(|at| self.b.ins().load(I64, MemFlagsData::trusted(), addr, at));
        let (restore, point) = (self.b.create_block(), self.b.create_block());
        let is_capture = self.b.ins().band_imm_u(tag, 1);
        self.b.ins().brif(is_capture, restore, &[], point, &[]);

        self.b.switch_to_block(restore);
        let slot = self.b.ins().ushr_imm_u(tag, 1);
        let addr = self.word(slot, 2);
        self.b.ins().store(MemFlagsData::trusted(), eptr, addr, 0);
        self.b.ins().store(MemFlagsData::trusted(), aux, addr, 8);
        self.set(self.v.otop, group);
        self.b.ins().jump(self.back, &[]);

        self.b.switch_to_block(point);
        let depth = self.get(self.v.depth);
        let depth = self.b.ins().iadd_imm_s(depth, -1);
        self.set(self.v.depth, depth);
        self.set(self.v.rec_eptr, eptr);
        self.set(self.v.rec_aux, aux);
        self.set(self.v.rec_group, group);
        let number = self.b.ins().ushr_imm_u(tag, 1);
        let number = self.b.ins().ireduce(I32, number);
        // The table of the blocks of resumption is made last, as a
        // resumption may make new ones.
        let dispatch = self.b.create_block();
        self.b.append_block_param(dispatch, I32);
        self.b.ins().jump(dispatch, &[BlockArg::Value(number)]);

        // A resumption may need the entry of a branch, whose point may need
        // a new resumption.
        let mut n = 0;
        loop {
            while let Some(&(at, block)) = self.resumes.get(n) {
                self.b.switch_to_block(block);
                self.resumption(at)?;
                n += 1;
            }
            let Some((alt, block)) = self.outer_pending.pop() else {
                break;
            };
            self.b.switch_to_block(block);
            let Inst::Alt { next, .. } = *self.prog.insts().get(alt as usize)? else {
                return None;
            };
            self.outer_entry(alt as usize + 1, next)?;
        }

        let internal = self.b.create_block();
        self.b.switch_to_block(internal);
        self.exit_with(PCRE2_ERROR_INTERNAL);
        let table: Vec<_> = self
            .resumes
            .iter()
            .map(|&(_, block)| self.b.func.dfg.block_call(block, &[]))
            .collect();
        let default = self.b.func.dfg.block_call(internal, &[]);
        let table = self
            .b
            .create_jump_table(JumpTableData::new(default, &table));
        self.b.switch_to_block(dispatch);
        let number = self.b.block_params(dispatch)[0];
        self.b.ins().br_table(number, table);

        self.b.switch_to_block(failed);
        self.next_try()?;

        self.b.switch_to_block(self.exit);
        let rc = self.b.block_params(self.exit)[0];
        self.b.ins().return_(&[rc]);
        Some(())
    }

    /// The next start after a try that failed, and the state of its try. The
    /// captures are unset again and the depth is 0, as every record was
    /// popped. The first frame needs no check, as the limits let the one of
    /// the first try pass.
    fn next_try(&mut self) -> Option<()> {
        let done = self.get(self.v.start);
        let mut last = self.ctx_load(off::LAST_START);
        let first = self.prog.first();
        if let FirstUnits::Unit(..) = first {
            let near = self.b.ins().iadd_imm_s(done, NEAR_STARTS);
            last = self.b.ins().umin(last, near);
        }
        let done = self.skip_run(done, last);
        let (look, begin) = (self.b.create_block(), self.b.create_block());
        self.b.append_block_param(look, I64);
        self.b.ins().jump(look, &[BlockArg::Value(done)]);

        // The starts up to the parameter of the block are done with.
        self.b.switch_to_block(look);
        let done = self.b.block_params(look)[0];
        self.set(self.v.start, done);
        let no_more = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, done, last);
        self.exit_if(no_more, NATIVE_NOMATCH);
        let start = self.b.ins().iadd_imm_s(done, 1);
        // php-pcre: in UTF mode the next start is the next character, which
        // may lie past the last start.
        let start = if self.prog.utf() {
            let start = self.across(start);
            let past = self.b.ins().icmp(IntCC::UnsignedGreaterThan, start, last);
            self.exit_if(past, NATIVE_NOMATCH);
            start
        } else {
            start
        };
        let can_start = match first {
            FirstUnits::Any => None,
            FirstUnits::Unit(a, b) => {
                let unit = self.unit(start);
                let is_a = self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(a));
                Some(if a == b {
                    is_a
                } else {
                    let is_b = self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(b));
                    self.b.ins().bor(is_a, is_b)
                })
            }
            FirstUnits::Map(_) => {
                let unit = self.unit(start);
                Some(self.in_map(self.prog.classes().len(), unit))
            }
        };
        match can_start {
            Some(ok) => {
                let again = [BlockArg::Value(start)];
                self.b.ins().brif(ok, begin, &[], look, &again);
            }
            None => {
                self.b.ins().jump(begin, &[]);
            }
        }

        self.b.switch_to_block(begin);
        for var in [
            self.v.start,
            self.v.eptr,
            self.v.last_used,
            self.v.start_used,
        ] {
            self.set(var, start);
        }
        let (one, none) = (self.int(1), self.int(-1));
        self.set(self.v.calls, one);
        self.set(self.v.group, none);
        self.b.ins().jump(*self.blocks.first()?, &[]);
        Some(())
    }

    /// The last start that a run of the first item of a branch rules out
    /// after a failed try at `done`, up to `last`. A later start in the run
    /// reaches nothing that the try at `done` did not, as `Leads` in the
    /// core has it, so that a search in native code skips as one without.
    fn skip_run(&mut self, done: Value, last: Value) -> Value {
        let (maps, single) = self.prog.runs();
        if maps.is_empty() {
            return done;
        }
        let count = maps.len();
        let base = self.prog.classes().len()
            + usize::from(matches!(self.prog.first(), FirstUnits::Map(_)));
        let out = self.b.create_block();
        self.b.append_block_param(out, I64);
        let check = self.b.create_block();
        let inside = self.b.ins().icmp(IntCC::UnsignedLessThan, done, self.e.len);
        self.b
            .ins()
            .brif(inside, check, &[], out, &[BlockArg::Value(done)]);
        self.b.switch_to_block(check);
        let unit = self.unit(done);
        let after = self.b.ins().iadd_imm_s(done, 1);
        for k in 0..count {
            let (scan, ends, other) = (
                self.b.create_block(),
                self.b.create_block(),
                self.b.create_block(),
            );
            self.b.append_block_param(scan, I64);
            self.b.append_block_param(ends, I64);
            let is = self.in_map(base + k, unit);
            self.b
                .ins()
                .brif(is, scan, &[BlockArg::Value(after)], other, &[]);

            // The run goes on up to the first code unit outside the map.
            self.b.switch_to_block(scan);
            let p = self.b.block_params(scan)[0];
            let more = self.b.create_block();
            let at_end = self
                .b
                .ins()
                .icmp(IntCC::UnsignedGreaterThanOrEqual, p, self.e.len);
            self.b
                .ins()
                .brif(at_end, ends, &[BlockArg::Value(p)], more, &[]);
            self.b.switch_to_block(more);
            let u = self.unit(p);
            let still = self.in_map(base + k, u);
            let next = self.b.ins().iadd_imm_s(p, 1);
            self.b.ins().brif(
                still,
                scan,
                &[BlockArg::Value(next)],
                ends,
                &[BlockArg::Value(p)],
            );

            // A run longer than the first try reaches is not skipped, as
            // `MAX_RUN` in the core.
            self.b.switch_to_block(ends);
            let p = self.b.block_params(ends)[0];
            let run = self.b.ins().isub(p, done);
            let long =
                self.b
                    .ins()
                    .icmp_imm_u(IntCC::UnsignedGreaterThan, run, i64::from(u32::MAX));
            let skip = self.b.ins().iadd_imm_s(p, i64::from(single) - 1);
            let skip = self.b.ins().umin(skip, last);
            let skip = self.b.ins().select(long, done, skip);
            self.b.ins().jump(out, &[BlockArg::Value(skip)]);
            self.b.switch_to_block(other);
        }
        self.b.ins().jump(out, &[BlockArg::Value(done)]);
        self.b.switch_to_block(out);
        self.b.block_params(out)[0]
    }

    /// The body of a block of resumption.
    fn resumption(&mut self, at: Resume) -> Option<()> {
        match at {
            Resume::Fail => {
                self.b.ins().jump(self.back, &[]);
            }
            Resume::OuterNext(_)
            | Resume::BraNext(_)
            | Resume::GroupNext(_)
            | Resume::Goto(_)
            | Resume::AssertNext(_)
            | Resume::AssertNotNext(_) => self.group_resumption(at)?,
            // php-pcre: the frame before a positive assertion.
            Resume::Cut => {
                let depth = self.get(self.v.rec_aux);
                self.set(self.v.depth, depth);
                self.b.ins().jump(self.back, &[]);
            }
            Resume::RepMin(_) | Resume::RepMax(_) | Resume::RepClass(_) => {
                self.rep_resumption(at)?;
            }
        }
        Some(())
    }
}
