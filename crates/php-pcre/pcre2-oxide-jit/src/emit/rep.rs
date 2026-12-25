//! Repeats of a character, a type or a class, and the points they leave
//! for backtracking, pcre2_match.c from `OP_STAR` to `OP_CRPOSRANGE`.
//!
//! A repeat takes its least count first. A lazy one then leaves a point
//! that takes one more character when backtracking reaches it. A greedy
//! one takes as many characters as it can and leaves a point that gives
//! them back one at a time.

use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types::I64;
use cranelift_codegen::ir::{Block, BlockArg, InstBuilder, Value};
use pcre2_oxide::raw::internal::{Inst, Item, RepMode, FCC_OFFSET};

use super::char::advance_one;
use super::{Emitter, Resume};

/// The positions after a failed test in the least count of a repeat that
/// the original has passed when it fails, `RRETURN`.
fn advance_min(item: Item) -> i64 {
    i64::from(matches!(
        item,
        Item::Char(_) | Item::Not(_) | Item::Class(_)
    ))
}

/// The same after a failed test in a step of a lazy repeat.
fn advance_step(item: Item) -> i64 {
    i64::from(matches!(
        item,
        Item::Char(_) | Item::Not(_) | Item::Ctype(..) | Item::Class(_)
    ))
}

impl Emitter<'_, '_> {
    /// Whether `unit` at `eptr` passes the test of an item in a repeat.
    /// A repeat of a caseless character takes the character and its other
    /// case, where a single one compares lower cases, pcre2_match.c,
    /// `OP_STARI`.
    pub(super) fn test_rep(&mut self, item: Item, unit: Value, eptr: Value) -> Option<Value> {
        let ok = match item {
            Item::CharI(c) => {
                let other = self.table_at(FCC_OFFSET + usize::from(c));
                let same = self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(c));
                let is_other = self.b.ins().icmp(IntCC::Equal, unit, other);
                self.b.ins().bor(same, is_other)
            }
            _ => self.test_one(item, unit, eptr)?,
        };
        Some(ok)
    }

    /// `Inst::Rep` at `i`.
    pub(super) fn rep(
        &mut self,
        i: usize,
        item: Item,
        mode: RepMode,
        min: u32,
        max: u32,
    ) -> Option<()> {
        let next = self.next(i)?;
        self.least(item, min)?;
        if min == max {
            self.b.ins().jump(next, &[]);
            return Some(());
        }
        let eptr = self.get(self.v.eptr);
        let group = self.get(self.v.group);
        let at = i as u32;
        if mode == RepMode::Min {
            let count = self.int(i64::from(min));
            self.push(Resume::RepMin(at), eptr, count, group);
            self.b.ins().jump(next, &[]);
            return Some(());
        }
        let from = eptr;
        let limit = self.b.ins().iadd_imm_s(from, i64::from(max - min));
        let stop = self.b.ins().umin(limit, self.e.len);
        let eptr = if item == Item::AllAny {
            stop
        } else {
            self.run(item, from, stop)?
        };
        self.set(self.v.eptr, eptr);
        if mode == RepMode::Max {
            if let Some(&Inst::One(after)) = self.prog.insts().get(i + 1) {
                let block = self.b.create_block();
                self.b.append_block_param(block, I64);
                self.b.append_block_param(block, I64);
                self.backoffs.insert(at, block);
                self.b
                    .ins()
                    .jump(block, &[BlockArg::Value(eptr), BlockArg::Value(from)]);
                return self.backoff(block, at, after, next);
            }
        }
        match mode {
            RepMode::Max => {
                let took = self.b.ins().icmp(IntCC::UnsignedGreaterThan, eptr, from);
                let (point, done) = (self.b.create_block(), self.b.create_block());
                self.b.ins().brif(took, point, &[], done, &[]);
                self.b.switch_to_block(point);
                self.push(Resume::RepMax(at), eptr, from, group);
                self.b.ins().jump(done, &[]);
                self.b.switch_to_block(done);
            }
            RepMode::MaxClass => self.push(Resume::RepClass(at), eptr, from, group),
            RepMode::Min | RepMode::Possessive => {}
        }
        self.b.ins().jump(next, &[]);
        Some(())
    }

    /// The least count of a repeat. A failed test fails the try.
    fn least(&mut self, item: Item, min: u32) -> Option<()> {
        if min == 0 {
            return Some(());
        }
        let eptr = self.get(self.v.eptr);
        let stop = self.b.ins().iadd_imm_s(eptr, i64::from(min));
        if item == Item::AllAny {
            let short = self
                .b
                .ins()
                .icmp(IntCC::UnsignedGreaterThan, stop, self.e.len);
            self.fail_if(short, eptr);
            self.set(self.v.eptr, stop);
            return Some(());
        }
        let (head, body, done) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.append_block_param(head, I64);
        self.b.ins().jump(head, &[BlockArg::Value(eptr)]);

        self.b.switch_to_block(head);
        let p = self.b.block_params(head)[0];
        let counted = self.b.ins().icmp(IntCC::Equal, p, stop);
        self.branch_if(counted, done, &[]);
        let at_end = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, p, self.e.len);
        self.fail_if(at_end, p);
        let unit = self.unit(p);
        let ok = self.test_rep(item, unit, p)?;
        let fold = self.b.ins().iadd_imm_s(p, advance_min(item));
        self.b
            .ins()
            .brif(ok, body, &[], self.fail, &[BlockArg::Value(fold)]);

        self.b.switch_to_block(body);
        let p = self.b.ins().iadd_imm_s(p, 1);
        self.b.ins().jump(head, &[BlockArg::Value(p)]);

        self.b.switch_to_block(done);
        self.set(self.v.eptr, stop);
        Some(())
    }

    /// The end of the run of characters from `from` up to `stop` that pass
    /// the test of an item.
    fn run(&mut self, item: Item, from: Value, stop: Value) -> Option<Value> {
        let (head, test, done) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.append_block_param(head, I64);
        self.b.append_block_param(done, I64);
        self.b.ins().jump(head, &[BlockArg::Value(from)]);

        self.b.switch_to_block(head);
        let p = self.b.block_params(head)[0];
        let ended = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, p, stop);
        self.b
            .ins()
            .brif(ended, done, &[BlockArg::Value(p)], test, &[]);

        self.b.switch_to_block(test);
        let unit = self.unit(p);
        let ok = self.test_rep(item, unit, p)?;
        let after = self.b.ins().iadd_imm_s(p, 1);
        self.b.ins().brif(
            ok,
            head,
            &[BlockArg::Value(after)],
            done,
            &[BlockArg::Value(p)],
        );

        self.b.switch_to_block(done);
        Some(self.b.block_params(done)[0])
    }

    /// The block `bo` that gives back the characters of the greedy repeat
    /// at `at`, from the position down to the start of its run, its two
    /// parameters, until the character `after` it passes. A position where
    /// `after` fails costs what the frame that the original makes there and
    /// leaves at once costs, `RMATCH` and `RRETURN`. A frame that needs
    /// `room` or passes the match limit takes the general way, which makes
    /// the point and stops where the original stops.
    fn backoff(&mut self, bo: Block, at: u32, after: Item, next: Block) -> Option<()> {
        let (miss, hit, test) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.append_block_param(miss, I64);
        self.b.switch_to_block(bo);
        let p = self.b.block_params(bo)[0];
        let from = self.b.block_params(bo)[1];
        let at_end = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, p, self.e.len);
        self.b
            .ins()
            .brif(at_end, miss, &[BlockArg::Value(p)], test, &[]);
        self.b.switch_to_block(test);
        let unit = self.unit(p);
        let ok = self.test_one(after, unit, p)?;
        let fold = self.b.ins().iadd_imm_s(p, advance_one(after));
        self.b
            .ins()
            .brif(ok, hit, &[], miss, &[BlockArg::Value(fold)]);

        self.b.switch_to_block(miss);
        let fold = self.b.block_params(miss)[0];
        let first = self.b.ins().icmp(IntCC::UnsignedLessThanOrEqual, p, from);
        self.fail_if(first, fold);
        let depth = self.get(self.v.depth);
        let depth = self.b.ins().iadd_imm_s(depth, 1);
        let hot_limit = self.get(self.v.hot_limit);
        let deep = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, depth, hot_limit);
        self.branch_if(deep, hit, &[]);
        let calls = self.get(self.v.calls);
        let over = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, calls, self.e.match_limit);
        self.branch_if(over, hit, &[]);
        let calls = self.b.ins().iadd_imm_s(calls, 1);
        self.set(self.v.calls, calls);
        let last_used = self.get(self.v.last_used);
        let last_used = self.b.ins().umax(last_used, fold);
        self.set(self.v.last_used, last_used);
        let lower = self.b.ins().iadd_imm_s(p, -1);
        self.b
            .ins()
            .jump(bo, &[BlockArg::Value(lower), BlockArg::Value(from)]);

        // The point at the position, as the repeat makes it without this
        // block.
        self.b.switch_to_block(hit);
        self.set(self.v.eptr, p);
        let took = self.b.ins().icmp(IntCC::UnsignedGreaterThan, p, from);
        let (point, done) = (self.b.create_block(), self.b.create_block());
        self.b.ins().brif(took, point, &[], done, &[]);
        self.b.switch_to_block(point);
        let group = self.get(self.v.group);
        self.push(Resume::RepMax(at), p, from, group);
        self.b.ins().jump(done, &[]);
        self.b.switch_to_block(done);
        self.b.ins().jump(next, &[]);
        Some(())
    }

    /// The point of a repeat at `at` that backtracking reached, at the
    /// position `rec_eptr` with the word `rec_aux`.
    pub(super) fn rep_resumption(&mut self, resume: Resume) -> Option<()> {
        let (Resume::RepMin(at) | Resume::RepMax(at) | Resume::RepClass(at)) = resume else {
            return None;
        };
        let Inst::Rep { item, max, .. } = *self.prog.insts().get(at as usize)? else {
            return None;
        };
        let next: Block = self.next(at as usize)?;
        let e = self.get(self.v.rec_eptr);
        let aux = self.get(self.v.rec_aux);
        let group = self.get(self.v.rec_group);
        let back = self.back;
        let eptr = match resume {
            // One more character, while the count is below the maximum.
            Resume::RepMin(_) => {
                let full =
                    self.b
                        .ins()
                        .icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, aux, i64::from(max));
                self.branch_if(full, back, &[]);
                let at_end = self
                    .b
                    .ins()
                    .icmp(IntCC::UnsignedGreaterThanOrEqual, e, self.e.len);
                self.branch_if(at_end, back, &[]);
                let unit = self.unit(e);
                let ok = self.test_rep(item, unit, e)?;
                let fold = self.b.ins().iadd_imm_s(e, advance_step(item));
                let cont = self.b.create_block();
                self.b
                    .ins()
                    .brif(ok, cont, &[], self.fail, &[BlockArg::Value(fold)]);
                self.b.switch_to_block(cont);
                let eptr = self.b.ins().iadd_imm_s(e, 1);
                let count = self.b.ins().iadd_imm_s(aux, 1);
                self.push(resume, eptr, count, group);
                eptr
            }
            // One character back, in the block that gives the run back
            // where the repeat has one.
            Resume::RepMax(_) if self.backoffs.contains_key(&at) => {
                let block = *self.backoffs.get(&at)?;
                let eptr = self.b.ins().iadd_imm_s(e, -1);
                self.set(self.v.group, group);
                self.b
                    .ins()
                    .jump(block, &[BlockArg::Value(eptr), BlockArg::Value(aux)]);
                return Some(());
            }
            // One character back, with a point for the next one while
            // the run has more.
            Resume::RepMax(_) => {
                let eptr = self.b.ins().iadd_imm_s(e, -1);
                let more = self.b.ins().icmp(IntCC::UnsignedGreaterThan, eptr, aux);
                let (point, done) = (self.b.create_block(), self.b.create_block());
                self.b.ins().brif(more, point, &[], done, &[]);
                self.b.switch_to_block(point);
                self.push(resume, eptr, aux, group);
                self.b.ins().jump(done, &[]);
                self.b.switch_to_block(done);
                eptr
            }
            // A class makes a point at the start of its run as well, which
            // fails.
            _ => {
                let first = self.b.ins().icmp(IntCC::UnsignedLessThanOrEqual, e, aux);
                self.branch_if(first, back, &[]);
                let eptr = self.b.ins().iadd_imm_s(e, -1);
                self.push(resume, eptr, aux, group);
                eptr
            }
        };
        self.set(self.v.eptr, eptr);
        self.set(self.v.group, group);
        self.b.ins().jump(next, &[]);
        Some(())
    }
}
