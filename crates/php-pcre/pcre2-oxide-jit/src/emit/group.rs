//! Groups, their branches and captures, pcre2_match.c from `OP_BRA` to
//! `OP_KETRMIN`, `OP_BRAZERO` and `OP_SKIPZERO`.
//!
//! A branch other than the last leaves a point that runs the next one. A
//! group that captures or may match empty makes a point of a group for
//! each branch, and `group` names the record of that point, whose position
//! and group its end reads back. A capture keeps its old value in a record
//! that backtracking restores.

use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types::I64;
use cranelift_codegen::ir::{Block, BlockArg, InstBuilder, MemFlagsData, Value};
use pcre2_oxide::raw::internal::{Inst, NONE, OP_KET, OP_KETRMIN};
use pcre2_oxide::raw::PCRE2_ERROR_INTERNAL;

use super::char::advance_one;
use super::{Emitter, Resume};
use crate::call::{off, REC};

/// The point of the next branch of a group, or one that only fails after
/// the last branch.
fn next_or_fail(next: u32, at: fn(u32) -> Resume) -> Resume {
    if next == NONE {
        Resume::Fail
    } else {
        at(next)
    }
}

impl Emitter<'_, '_> {
    /// `OuterBra`, `Bra`, `Group`, `Alt`, `Ket`, `BraZero`, `BraMinZero`
    /// and `SkipZero` at `i`.
    pub(super) fn group_inst(&mut self, i: usize, inst: Inst) -> Option<()> {
        let eptr = self.get(self.v.eptr);
        let group = self.get(self.v.group);
        let zero = self.int(0);
        let mut to = self.next(i);
        match inst {
            // A frame for each branch, `GROUPLOOP` at depth 0.
            Inst::OuterBra { next } => return self.outer_entry(i + 1, next),
            // The last branch runs in place.
            Inst::Bra { next } => {
                if next != NONE {
                    self.push(Resume::BraNext(next), eptr, zero, group);
                }
            }
            Inst::Group { next } => {
                let at = self.get(self.v.top);
                self.push(next_or_fail(next, Resume::GroupNext), eptr, zero, group);
                self.set(self.v.group, at);
            }
            Inst::Alt { ket, .. } => to = self.blocks.get(ket as usize).copied(),
            Inst::Ket {
                kind,
                bra,
                cap,
                pops,
            } => return self.ket(i, kind, bra, cap, pops),
            Inst::BraZero { after } => {
                self.push(Resume::Goto(after), eptr, zero, group);
            }
            Inst::BraMinZero { after } => {
                self.push(Resume::Goto(i as u32 + 1), eptr, zero, group);
                to = self.blocks.get(after as usize).copied();
            }
            Inst::SkipZero { after } => to = self.blocks.get(after as usize).copied(),
            _ => return None,
        }
        self.b.ins().jump(to?, &[]);
        Some(())
    }

    /// The block that enters the branch of the whole pattern after the
    /// `Alt` at `alt`.
    fn outer_block(&mut self, alt: u32) -> Block {
        if let Some(&block) = self.outer_blocks.get(&alt) {
            return block;
        }
        let block = self.b.create_block();
        self.outer_blocks.insert(alt, block);
        self.outer_pending.push((alt, block));
        block
    }

    /// Enters the branch of the whole pattern whose first instruction is at
    /// `first`, with the `Alt` of the branch after it. A branch that fails
    /// at its first character costs what the frame that the original makes
    /// for it and leaves at once costs, and the next branch follows without
    /// a point. A frame that needs `room` or passes the match limit takes
    /// the general way, which stops where the original stops.
    pub(super) fn outer_entry(&mut self, first: usize, next: u32) -> Option<()> {
        let eptr = self.get(self.v.eptr);
        let group = self.get(self.v.group);
        let zero = self.int(0);
        let target = *self.blocks.get(first)?;
        let point = next_or_fail(next, Resume::OuterNext);
        let Some(&Inst::One(item)) = self.prog.insts().get(first) else {
            self.push(point, eptr, zero, group);
            self.b.ins().jump(target, &[]);
            return Some(());
        };
        let (real, miss, test) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.append_block_param(miss, I64);
        let at_end = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, eptr, self.e.len);
        self.b
            .ins()
            .brif(at_end, miss, &[BlockArg::Value(eptr)], test, &[]);
        self.b.switch_to_block(test);
        let unit = self.unit(eptr);
        let ok = self.test_one(item, unit, eptr)?;
        let fold = self.b.ins().iadd_imm_s(eptr, advance_one(item));
        self.b
            .ins()
            .brif(ok, real, &[], miss, &[BlockArg::Value(fold)]);

        self.b.switch_to_block(miss);
        let fold = self.b.block_params(miss)[0];
        let depth = self.get(self.v.depth);
        let depth = self.b.ins().iadd_imm_s(depth, 1);
        // The depth here is 0, and a depth limit of 1 stops the first try
        // in the core, but the check keeps the frame exact for any limit.
        let hot_limit = self.get(self.v.hot_limit);
        let deep = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, depth, hot_limit);
        self.branch_if(deep, real, &[]);
        let calls = self.get(self.v.calls);
        let over = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, calls, self.e.match_limit);
        self.branch_if(over, real, &[]);
        let calls = self.b.ins().iadd_imm_s(calls, 1);
        self.set(self.v.calls, calls);
        if next == NONE {
            self.b.ins().jump(self.fail, &[BlockArg::Value(fold)]);
        } else {
            let last_used = self.get(self.v.last_used);
            let last_used = self.b.ins().umax(last_used, fold);
            self.set(self.v.last_used, last_used);
            let block = self.outer_block(next);
            self.b.ins().jump(block, &[]);
        }

        self.b.switch_to_block(real);
        self.push(point, eptr, zero, group);
        self.b.ins().jump(target, &[]);
        Some(())
    }

    /// `OP_KET`, `OP_KETRMAX` and `OP_KETRMIN`. The point of the group is
    /// the one before the point that started its branch, pcre2_match.c,
    /// `OP_KET`.
    fn ket(&mut self, i: usize, kind: u8, bra: u32, cap: u16, pops: bool) -> Option<()> {
        let next = self.next(i)?;
        let eptr = self.get(self.v.eptr);
        let start = if pops {
            let group = self.get(self.v.group);
            let top = self.get(self.v.top);
            // The record of the group is below the top.
            let after = self.b.ins().iadd_imm_s(group, REC as i64);
            let above = self
                .b
                .ins()
                .icmp(IntCC::UnsignedGreaterThanOrEqual, group, top);
            let past = self.b.ins().icmp(IntCC::UnsignedGreaterThan, after, top);
            let outside = self.b.ins().bor(above, past);
            self.exit_if(outside, PCRE2_ERROR_INTERNAL);
            let addr = self.word(group, REC);
            let start = self.b.ins().load(I64, MemFlagsData::trusted(), addr, 0);
            let outer = self.b.ins().load(I64, MemFlagsData::trusted(), addr, 16);
            self.set(self.v.group, outer);
            Some(start)
        } else {
            None
        };
        if cap != 0 {
            let start = match start {
                Some(start) => start,
                None => self.int(-1),
            };
            self.capture(cap, start, eptr);
        }
        if kind == OP_KET {
            self.b.ins().jump(next, &[]);
            return Some(());
        }
        // A group that matched empty does not repeat.
        let (again, done) = (self.b.create_block(), self.b.create_block());
        match start {
            Some(start) => {
                let empty = self.b.ins().icmp(IntCC::Equal, eptr, start);
                self.b.ins().brif(empty, done, &[], again, &[]);
            }
            None => {
                self.b.ins().jump(again, &[]);
            }
        }
        self.b.switch_to_block(again);
        let group = self.get(self.v.group);
        let zero = self.int(0);
        let bra_block = *self.blocks.get(bra as usize)?;
        if kind == OP_KETRMIN {
            self.push(Resume::Goto(bra), eptr, zero, group);
            self.b.ins().jump(next, &[]);
        } else {
            self.push(Resume::Goto(i as u32 + 1), eptr, zero, group);
            self.b.ins().jump(bra_block, &[]);
        }
        self.b.switch_to_block(done);
        self.b.ins().jump(next, &[]);
        Some(())
    }

    /// Sets capture `cap` to `start..end` and keeps its old value in a
    /// record, which is no point and counts against no limit.
    fn capture(&mut self, cap: u16, start: Value, end: Value) {
        let slot = 2 * i64::from(cap) - 2;
        // The captures are the first `base` words of the buffer.
        let past = self
            .b
            .ins()
            .icmp_imm_u(IntCC::UnsignedLessThan, self.e.base, slot + 2);
        self.exit_if(past, PCRE2_ERROR_INTERNAL);

        let top = self.get(self.v.top);
        let cap_words = self.get(self.v.cap);
        let after = self.b.ins().iadd_imm_s(top, REC as i64);
        let full = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThan, after, cap_words);
        let (slow, store) = (self.b.create_block(), self.b.create_block());
        self.b.ins().brif(full, slow, &[], store, &[]);

        // Depth 0 asks for room without a new point.
        self.b.switch_to_block(slow);
        self.b.set_cold_block(slow);
        let room = self.ctx_load(off::ROOM);
        let zero = self.int(0);
        let call = self
            .b
            .ins()
            .call_indirect(self.room, room, &[self.e.ctx, zero, top]);
        let rc = self.b.inst_results(call)[0];
        let failed = self.b.ins().icmp_imm_u(IntCC::NotEqual, rc, 0);
        self.branch_if(failed, self.exit, &[BlockArg::Value(rc)]);
        self.reload_buffer();
        self.b.ins().jump(store, &[]);

        self.b.switch_to_block(store);
        let slot_at = self.int(slot);
        let pair = self.word(slot_at, 2);
        let flags = MemFlagsData::trusted();
        let old_start = self.b.ins().load(I64, flags, pair, 0);
        let old_end = self.b.ins().load(I64, flags, pair, 8);
        let otop = self.get(self.v.otop);
        let rec = self.word(top, REC);
        let tag = self.int((slot << 1) | 1);
        for (k, value) in [old_start, old_end, otop, tag].into_iter().enumerate() {
            self.b.ins().store(flags, value, rec, 8 * k as i32);
        }
        self.set(self.v.top, after);
        self.b.ins().store(flags, start, pair, 0);
        self.b.ins().store(flags, end, pair, 8);
        let used = self.int(slot + 2);
        let otop = self.b.ins().umax(otop, used);
        self.set(self.v.otop, otop);
    }

    /// The point of a group at a branch or a goto that backtracking
    /// reached, at the position `rec_eptr` in the group `rec_group`.
    pub(super) fn group_resumption(&mut self, resume: Resume) -> Option<()> {
        let e = self.get(self.v.rec_eptr);
        let group = self.get(self.v.rec_group);
        let zero = self.int(0);
        self.set(self.v.eptr, e);
        self.set(self.v.group, group);
        if let Resume::OuterNext(alt) = resume {
            let block = self.outer_block(alt);
            self.b.ins().jump(block, &[]);
            return Some(());
        }
        let to = match resume {
            Resume::Goto(at) => self.blocks.get(at as usize).copied(),
            // The last branch runs in place.
            Resume::BraNext(alt) => {
                let Inst::Alt { next, .. } = *self.prog.insts().get(alt as usize)? else {
                    return None;
                };
                if next != NONE {
                    self.push(Resume::BraNext(next), e, zero, group);
                }
                self.next(alt as usize)
            }
            Resume::GroupNext(alt) => {
                let Inst::Alt { next, .. } = *self.prog.insts().get(alt as usize)? else {
                    return None;
                };
                let at = self.get(self.v.top);
                self.push(next_or_fail(next, Resume::GroupNext), e, zero, group);
                self.set(self.v.group, at);
                self.next(alt as usize)
            }
            _ => None,
        };
        self.b.ins().jump(to?, &[]);
        Some(())
    }
}
