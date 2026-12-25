//! Tests of one character, of a newline and of the edges of words, for
//! 8-bit code without UTF.

use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types::{I64, I8};
use cranelift_codegen::ir::{Block, BlockArg, InstBuilder, MemFlagsData, Value};
use pcre2_oxide::raw::internal::{
    Item, CTYPES_OFFSET, CTYPE_WORD, FCC_OFFSET, LCC_OFFSET, OP_CIRC, OP_CIRCM, OP_DOLL, OP_DOLLM,
    OP_EOD, OP_EODN, OP_SOD, OP_SOM,
};
use pcre2_oxide::raw::{
    PCRE2_NEWLINE_ANY, PCRE2_NEWLINE_ANYCRLF, PCRE2_NEWLINE_CR, PCRE2_NEWLINE_CRLF,
    PCRE2_NEWLINE_LF, PCRE2_NEWLINE_NUL,
};

use super::Emitter;
use crate::call::{F_DOLLAR_ENDONLY, F_NOTBOL, F_NOTEOL};

const CR: u8 = 0x0d;
const LF: u8 = 0x0a;

/// The newline of a pattern, which its code is made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Newline {
    /// One fixed code unit.
    One(u8),
    /// Two fixed code units, CRLF.
    Two(u8, u8),
    /// CR, LF or CRLF.
    AnyCrlf,
    /// Any of the newlines of Unicode below 256, and CRLF.
    Any,
}

impl Newline {
    /// The newline of a convention of the pattern, `PCRE2_NEWLINE_`.
    pub(crate) fn of_convention(convention: u32) -> Option<Newline> {
        Some(match convention {
            PCRE2_NEWLINE_CR => Newline::One(CR),
            PCRE2_NEWLINE_LF => Newline::One(LF),
            PCRE2_NEWLINE_NUL => Newline::One(0),
            PCRE2_NEWLINE_CRLF => Newline::Two(CR, LF),
            PCRE2_NEWLINE_ANYCRLF => Newline::AnyCrlf,
            PCRE2_NEWLINE_ANY => Newline::Any,
            _ => return None,
        })
    }
}

/// The positions after a failed test of an item that the original has
/// passed when it fails, which `RRETURN` notes as the last one used.
pub(super) fn advance_one(item: Item) -> i64 {
    i64::from(matches!(
        item,
        Item::Char(_) | Item::Not(_) | Item::NotI(_) | Item::Ctype(..) | Item::Class(_)
    ))
}

impl Emitter<'_, '_> {
    /// The code unit at a position that is inside the subject.
    pub(super) fn unit(&mut self, at: Value) -> Value {
        self.check_inside(at, 1, self.e.true_end);
        let addr = self.b.ins().iadd(self.e.subject, at);
        self.b.ins().uload8(I64, MemFlagsData::trusted(), addr, 0)
    }

    /// A byte of the character tables for a code unit.
    pub(super) fn table(&mut self, offset: usize, unit: Value) -> Value {
        let addr = self.b.ins().iadd(self.e.tables, unit);
        self.b
            .ins()
            .uload8(I64, MemFlagsData::trusted(), addr, offset as i32)
    }

    /// A byte of the character tables at a fixed place.
    pub(super) fn table_at(&mut self, at: usize) -> Value {
        self.b
            .ins()
            .uload8(I64, MemFlagsData::trusted(), self.e.tables, at as i32)
    }

    /// `OP_CHAR` and the other tests of one character without repeat.
    pub(super) fn one(&mut self, item: Item, next: Block) -> Option<()> {
        let eptr = self.get(self.v.eptr);
        let at_end = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, eptr, self.e.len);
        self.fail_if(at_end, eptr);
        let unit = self.unit(eptr);
        let ok = self.test_one(item, unit, eptr)?;
        let fold = self.b.ins().iadd_imm_s(eptr, advance_one(item));
        let cont = self.b.create_block();
        self.b
            .ins()
            .brif(ok, cont, &[], self.fail, &[BlockArg::Value(fold)]);
        self.b.switch_to_block(cont);
        let eptr = self.b.ins().iadd_imm_s(eptr, 1);
        self.set(self.v.eptr, eptr);
        self.b.ins().jump(next, &[]);
        Some(())
    }

    /// Whether `unit` at `eptr` passes the test of an item alone.
    pub(super) fn test_one(&mut self, item: Item, unit: Value, eptr: Value) -> Option<Value> {
        Some(match item {
            Item::Char(c) => self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(c)),
            // Both sides go to lower case, pcre2_match.c, OP_CHARI.
            Item::CharI(c) => {
                let lower = self.table(LCC_OFFSET, unit);
                let wanted = self.table_at(LCC_OFFSET + usize::from(c));
                self.b.ins().icmp(IntCC::Equal, lower, wanted)
            }
            Item::Not(c) => self.b.ins().icmp_imm_u(IntCC::NotEqual, unit, i64::from(c)),
            Item::NotI(c) => {
                let other = self.table_at(FCC_OFFSET + usize::from(c));
                let not_c = self.b.ins().icmp_imm_u(IntCC::NotEqual, unit, i64::from(c));
                let not_other = self.b.ins().icmp(IntCC::NotEqual, unit, other);
                self.b.ins().band(not_c, not_other)
            }
            // The unit is in the subject, so a newline of one code unit or
            // one that starts with CR is there exactly when the unit is one.
            Item::Any => match self.newline {
                Newline::One(c) => self.b.ins().icmp_imm_u(IntCC::NotEqual, unit, i64::from(c)),
                Newline::AnyCrlf => {
                    let not_lf = self
                        .b
                        .ins()
                        .icmp_imm_u(IntCC::NotEqual, unit, i64::from(LF));
                    let not_cr = self
                        .b
                        .ins()
                        .icmp_imm_u(IntCC::NotEqual, unit, i64::from(CR));
                    self.b.ins().band(not_lf, not_cr)
                }
                // LF, VT, FF and CR, and NEL, which has one code unit
                // without UTF.
                Newline::Any => {
                    let from_lf = self.b.ins().iadd_imm_s(unit, -i64::from(LF));
                    let outside = self.b.ins().icmp_imm_u(
                        IntCC::UnsignedGreaterThan,
                        from_lf,
                        i64::from(CR - LF),
                    );
                    let not_nel = self.b.ins().icmp_imm_u(IntCC::NotEqual, unit, 0x85);
                    self.b.ins().band(outside, not_nel)
                }
                Newline::Two(..) => {
                    let length = self.newline_at(eptr);
                    self.b.ins().icmp_imm_u(IntCC::Equal, length, 0)
                }
            },
            Item::AllAny => self.b.ins().iconst(I8, 1),
            Item::Ctype(bit, want) => {
                let types = self.table(CTYPES_OFFSET, unit);
                let set = self.b.ins().band_imm_u(types, i64::from(bit));
                let cc = if want { IntCC::NotEqual } else { IntCC::Equal };
                self.b.ins().icmp_imm_u(cc, set, 0)
            }
            Item::Class(n) => {
                if usize::from(n) >= self.prog.classes().len() {
                    return None;
                }
                self.in_map(usize::from(n), unit)
            }
        })
    }

    /// Whether a code unit is in a bitmap of the `Ctx`.
    pub(super) fn in_map(&mut self, n: usize, unit: Value) -> Value {
        let byte = self.b.ins().ushr_imm_u(unit, 3);
        let addr = self.b.ins().iadd(self.e.classes, byte);
        let map = self
            .b
            .ins()
            .uload8(I64, MemFlagsData::trusted(), addr, 32 * n as i32);
        let bit = self.b.ins().band_imm_u(unit, 7);
        let map = self.b.ins().ushr(map, bit);
        let set = self.b.ins().band_imm_u(map, 1);
        self.b.ins().icmp_imm_u(IntCC::NotEqual, set, 0)
    }

    /// The length of the newline at `eptr`, or 0, `IS_NEWLINE`. The newline
    /// lies inside the subject up to its end.
    fn newline_at(&mut self, eptr: Value) -> Value {
        let done = self.b.create_block();
        self.b.append_block_param(done, I64);
        let [zero, one, two] = [0, 1, 2].map(|n| self.int(n));
        let ret = |v: Value| [BlockArg::Value(v)];
        let inside = self.b.create_block();
        let in_subject = self.b.ins().icmp(IntCC::UnsignedLessThan, eptr, self.e.len);
        self.b.ins().brif(in_subject, inside, &[], done, &ret(zero));
        self.b.switch_to_block(inside);
        let unit = self.unit(eptr);
        let after = self.b.ins().iadd_imm_s(eptr, 1);
        let room_for_two = self
            .b
            .ins()
            .icmp(IntCC::UnsignedLessThan, after, self.e.len);
        match self.newline {
            Newline::One(c) => {
                let is = self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(c));
                let length = self.b.ins().select(is, one, zero);
                self.b.ins().jump(done, &ret(length));
            }
            Newline::Two(first, second) => {
                let is_first = self
                    .b
                    .ins()
                    .icmp_imm_u(IntCC::Equal, unit, i64::from(first));
                let maybe = self.b.ins().band(is_first, room_for_two);
                let check = self.b.create_block();
                self.b.ins().brif(maybe, check, &[], done, &ret(zero));
                self.b.switch_to_block(check);
                let next = self.unit(after);
                let is = self
                    .b
                    .ins()
                    .icmp_imm_u(IntCC::Equal, next, i64::from(second));
                let length = self.b.ins().select(is, two, zero);
                self.b.ins().jump(done, &ret(length));
            }
            Newline::AnyCrlf | Newline::Any => {
                let single = if self.newline == Newline::Any {
                    // LF, VT and FF, and NEL, which has one code unit
                    // without UTF.
                    let from_lf = self.b.ins().iadd_imm_s(unit, -i64::from(LF));
                    let lf_to_ff =
                        self.b
                            .ins()
                            .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, from_lf, 2);
                    let nel = self.b.ins().icmp_imm_u(IntCC::Equal, unit, 0x85);
                    self.b.ins().bor(lf_to_ff, nel)
                } else {
                    self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(LF))
                };
                let is_cr = self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(CR));
                let (cr, other) = (self.b.create_block(), self.b.create_block());
                self.b.ins().brif(is_cr, cr, &[], other, &[]);
                self.b.switch_to_block(other);
                let length = self.b.ins().select(single, one, zero);
                self.b.ins().jump(done, &ret(length));
                self.b.switch_to_block(cr);
                let crlf = self.b.create_block();
                self.b.ins().brif(room_for_two, crlf, &[], done, &ret(one));
                self.b.switch_to_block(crlf);
                let next = self.unit(after);
                let is_lf = self.b.ins().icmp_imm_u(IntCC::Equal, next, i64::from(LF));
                let length = self.b.ins().select(is_lf, two, one);
                self.b.ins().jump(done, &ret(length));
            }
        }
        self.b.switch_to_block(done);
        self.b.block_params(done)[0]
    }

    /// The end of the subject or a newline at its end, `OP_EODN`.
    fn newline_or_end(&mut self, eptr: Value) -> Value {
        let at_end = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, eptr, self.e.true_end);
        let length = self.newline_at(eptr);
        let is_newline = self.b.ins().icmp_imm_u(IntCC::NotEqual, length, 0);
        let after = self.b.ins().iadd(eptr, length);
        let last = self.b.ins().icmp(IntCC::Equal, after, self.e.true_end);
        let last_newline = self.b.ins().band(is_newline, last);
        self.b.ins().bor(at_end, last_newline)
    }

    /// Whether a newline ends just before `eptr`, which is past the start
    /// of the subject, `WAS_NEWLINE`.
    ///
    /// php-pcre: new with `OP_CIRCM`.
    fn newline_before(&mut self, eptr: Value) -> Value {
        let before = self.b.ins().iadd_imm_s(eptr, -1);
        match self.newline {
            Newline::One(c) => {
                let unit = self.unit(before);
                self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(c))
            }
            Newline::Two(first, second) => {
                let done = self.b.create_block();
                self.b.append_block_param(done, I8);
                let check = self.b.create_block();
                let no = self.b.ins().iconst(I8, 0);
                let room = self
                    .b
                    .ins()
                    .icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, eptr, 2);
                self.b
                    .ins()
                    .brif(room, check, &[], done, &[BlockArg::Value(no)]);
                self.b.switch_to_block(check);
                let last = self.unit(before);
                let is_last = self
                    .b
                    .ins()
                    .icmp_imm_u(IntCC::Equal, last, i64::from(second));
                let at = self.b.ins().iadd_imm_s(eptr, -2);
                let unit = self.unit(at);
                let is_first = self
                    .b
                    .ins()
                    .icmp_imm_u(IntCC::Equal, unit, i64::from(first));
                let both = self.b.ins().band(is_first, is_last);
                self.b.ins().jump(done, &[BlockArg::Value(both)]);
                self.b.switch_to_block(done);
                self.b.block_params(done)[0]
            }
            Newline::AnyCrlf => {
                let unit = self.unit(before);
                let is_lf = self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(LF));
                let is_cr = self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(CR));
                self.b.ins().bor(is_lf, is_cr)
            }
            Newline::Any => {
                // LF, VT, FF and CR, and NEL, which has one code unit
                // without UTF.
                let unit = self.unit(before);
                let from_lf = self.b.ins().iadd_imm_s(unit, -i64::from(LF));
                let lf_to_cr = self
                    .b
                    .ins()
                    .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, from_lf, 3);
                let nel = self.b.ins().icmp_imm_u(IntCC::Equal, unit, 0x85);
                self.b.ins().bor(lf_to_cr, nel)
            }
        }
    }

    /// `^` of multiline, `OP_CIRCM`: the start of the subject without
    /// PCRE2_NOTBOL, or a place after a newline that is not its end.
    fn line_start(&mut self, eptr: Value) -> Value {
        let done = self.b.create_block();
        self.b.append_block_param(done, I8);
        let (start, later) = (self.b.create_block(), self.b.create_block());
        let at_start = self.b.ins().icmp_imm_u(IntCC::Equal, eptr, 0);
        self.b.ins().brif(at_start, start, &[], later, &[]);
        self.b.switch_to_block(start);
        let notbol = self.flag(F_NOTBOL);
        let bol = self.b.ins().bxor_imm_u(notbol, 1);
        self.b.ins().jump(done, &[BlockArg::Value(bol)]);
        self.b.switch_to_block(later);
        let at_end = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, eptr, self.e.len);
        let after_newline = self.newline_before(eptr);
        let ok = self.b.ins().band_not(after_newline, at_end);
        self.b.ins().jump(done, &[BlockArg::Value(ok)]);
        self.b.switch_to_block(done);
        let ok = self.b.block_params(done)[0];
        self.b.ins().icmp_imm_u(IntCC::NotEqual, ok, 0)
    }

    /// `^`, `$`, `\A`, `\G`, `\z` and `\Z`, and `^` and `$` of
    /// multiline (php-pcre: the original has no multiline).
    pub(super) fn anchor(&mut self, op: u8, next: Block) -> Option<()> {
        let eptr = self.get(self.v.eptr);
        let ok = match op {
            OP_CIRC => {
                let at_start = self.b.ins().icmp_imm_u(IntCC::Equal, eptr, 0);
                let notbol = self.flag(F_NOTBOL);
                let ok = self.b.ins().band_not(at_start, notbol);
                // `band_not` leaves the other bits of the flag test.
                self.b.ins().icmp_imm_u(IntCC::NotEqual, ok, 0)
            }
            OP_SOD => self.b.ins().icmp_imm_u(IntCC::Equal, eptr, 0),
            OP_SOM => self.b.ins().icmp(IntCC::Equal, eptr, self.e.start_offset),
            OP_EOD => self
                .b
                .ins()
                .icmp(IntCC::UnsignedGreaterThanOrEqual, eptr, self.e.true_end),
            OP_EODN => self.newline_or_end(eptr),
            OP_DOLL => {
                let noteol = self.flag(F_NOTEOL);
                self.fail_if(noteol, eptr);
                let (only_end, or_newline) = (self.b.create_block(), self.b.create_block());
                let endonly = self.flag(F_DOLLAR_ENDONLY);
                self.b.ins().brif(endonly, only_end, &[], or_newline, &[]);
                self.b.switch_to_block(only_end);
                let short = self
                    .b
                    .ins()
                    .icmp(IntCC::UnsignedLessThan, eptr, self.e.true_end);
                self.fail_if(short, eptr);
                self.b.ins().jump(next, &[]);
                self.b.switch_to_block(or_newline);
                self.newline_or_end(eptr)
            }
            OP_CIRCM => self.line_start(eptr),
            // A newline at `eptr`, or the end of the subject without
            // PCRE2_NOTEOL.
            OP_DOLLM => {
                let length = self.newline_at(eptr);
                let is_newline = self.b.ins().icmp_imm_u(IntCC::NotEqual, length, 0);
                let at_end = self
                    .b
                    .ins()
                    .icmp(IntCC::UnsignedGreaterThanOrEqual, eptr, self.e.len);
                let noteol = self.flag(F_NOTEOL);
                let end = self.b.ins().band_not(at_end, noteol);
                let ok = self.b.ins().bor(is_newline, end);
                self.b.ins().icmp_imm_u(IntCC::NotEqual, ok, 0)
            }
            _ => return None,
        };
        self.b
            .ins()
            .brif(ok, next, &[], self.fail, &[BlockArg::Value(eptr)]);
        Some(())
    }

    /// Whether a code unit is a character of a word.
    fn is_word(&mut self, unit: Value) -> Value {
        let types = self.table(CTYPES_OFFSET, unit);
        let set = self.b.ins().band_imm_u(types, i64::from(CTYPE_WORD));
        self.b.ins().icmp_imm_u(IntCC::NotEqual, set, 0)
    }

    /// `\b` when `boundary` is true, `\B` when it is false. Without UTF
    /// the character before is there from the second position on.
    pub(super) fn word_boundary(&mut self, boundary: bool, next: Block) {
        let eptr = self.get(self.v.eptr);
        let no = self.b.ins().iconst(I8, 0);

        let (before, before_done) = (self.b.create_block(), self.b.create_block());
        self.b.append_block_param(before_done, I8);
        let has_before = self.b.ins().icmp_imm_u(IntCC::NotEqual, eptr, 0);
        self.b
            .ins()
            .brif(has_before, before, &[], before_done, &[BlockArg::Value(no)]);
        self.b.switch_to_block(before);
        let last = self.b.ins().iadd_imm_s(eptr, -1);
        let start_used = self.get(self.v.start_used);
        let start_used = self.b.ins().umin(start_used, last);
        self.set(self.v.start_used, start_used);
        let unit = self.unit(last);
        let word = self.is_word(unit);
        self.b.ins().jump(before_done, &[BlockArg::Value(word)]);
        self.b.switch_to_block(before_done);
        let prev = self.b.block_params(before_done)[0];

        let (here, here_done) = (self.b.create_block(), self.b.create_block());
        self.b.append_block_param(here_done, I8);
        let has_here = self.b.ins().icmp(IntCC::UnsignedLessThan, eptr, self.e.len);
        self.b
            .ins()
            .brif(has_here, here, &[], here_done, &[BlockArg::Value(no)]);
        self.b.switch_to_block(here);
        let after = self.b.ins().iadd_imm_s(eptr, 1);
        let last_used = self.get(self.v.last_used);
        let last_used = self.b.ins().umax(last_used, after);
        self.set(self.v.last_used, last_used);
        let unit = self.unit(eptr);
        let word = self.is_word(unit);
        self.b.ins().jump(here_done, &[BlockArg::Value(word)]);
        self.b.switch_to_block(here_done);
        let cur = self.b.block_params(here_done)[0];

        let cc = if boundary {
            IntCC::NotEqual
        } else {
            IntCC::Equal
        };
        let ok = self.b.ins().icmp(cc, prev, cur);
        self.b
            .ins()
            .brif(ok, next, &[], self.fail, &[BlockArg::Value(eptr)]);
    }
}
