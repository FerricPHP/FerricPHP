//! Tests of one character, of a newline and of the edges of words, for
//! 8-bit code without UTF.
//!
//! php-pcre: and in UTF mode, where a character of UTF-8 below 128 takes
//! the test of its code unit, one below 256 the test of its code point,
//! and one above 255 the `Wide` test of its item. Native code reads
//! valid UTF-8 as the interpreter does. It stays inside the subject on
//! text that is not valid UTF-8, which a match checks unless it is told
//! not to, and gives there what it gives.

use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types::{I64, I8};
use cranelift_codegen::ir::{Block, BlockArg, InstBuilder, MemFlagsData, Value};
use pcre2_oxide::raw::internal::{
    Item, Wide, CTYPES_OFFSET, CTYPE_WORD, FCC_OFFSET, LCC_OFFSET, OP_CIRC, OP_CIRCM, OP_DOLL,
    OP_DOLLM, OP_EOD, OP_EODN, OP_SOD, OP_SOM,
};
use pcre2_oxide::raw::{
    PCRE2_NEWLINE_ANY, PCRE2_NEWLINE_ANYCRLF, PCRE2_NEWLINE_CR, PCRE2_NEWLINE_CRLF,
    PCRE2_NEWLINE_LF, PCRE2_NEWLINE_NUL,
};

use super::Emitter;
use crate::call::{off, F_DOLLAR_ENDONLY, F_NOTBOL, F_NOTEOL};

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

/// php-pcre: the code units of a character of UTF-8 and their number,
/// `PRIV(ord2utf)`.
fn utf8(c: u32) -> Option<([u8; 4], usize)> {
    let mut units = [0; 4];
    let length = char::from_u32(c)?.encode_utf8(&mut units).len();
    Some((units, length))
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
        let at_end = self.short(item, eptr);
        self.fail_if(at_end, eptr);
        let (ok, after) = self.test_char(item, eptr, false)?;
        let fold = self.fold(item, eptr, after);
        let cont = self.b.create_block();
        self.b
            .ins()
            .brif(ok, cont, &[], self.fail, &[BlockArg::Value(fold)]);
        self.b.switch_to_block(cont);
        self.set(self.v.eptr, after);
        self.b.ins().jump(next, &[]);
        Some(())
    }

    /// Whether the subject has no room at `p` for the test of an item
    /// without repeat. php-pcre: in UTF mode the first code unit of a
    /// character of several needs room for all of them, which the original
    /// checks before it reads any, `OP_CHAR`, so such a test that fails
    /// there notes `p` as used.
    pub(super) fn short(&mut self, item: Item, p: Value) -> Value {
        match item {
            Item::Char(c) if self.prog.utf() && c >= 0xc0 => {
                let need = 2 + i64::from(c >= 0xe0) + i64::from(c >= 0xf0);
                let end = self.b.ins().iadd_imm_s(p, need);
                self.b
                    .ins()
                    .icmp(IntCC::UnsignedGreaterThan, end, self.e.len)
            }
            _ => self
                .b
                .ins()
                .icmp(IntCC::UnsignedGreaterThanOrEqual, p, self.e.len),
        }
    }

    /// php-pcre: the position that a failed test of an item at `eptr`
    /// notes as used, with the position `after` its character.
    pub(super) fn fold(&mut self, item: Item, eptr: Value, after: Value) -> Value {
        match advance_one(item) {
            0 => eptr,
            _ => after,
        }
    }

    /// php-pcre: the test of an item on the character at `p`, which is
    /// inside the subject, and the position after the character. `rep`
    /// takes the test of a repeat.
    pub(super) fn test_char(&mut self, item: Item, p: Value, rep: bool) -> Option<(Value, Value)> {
        if let Item::Chars(n) = item {
            return self.test_chars(n, p);
        }
        if !self.prog.utf() || item.is_unit() {
            let unit = self.unit(p);
            let ok = match rep {
                true => self.test_rep(item, unit, p)?,
                false => self.test_one(item, unit, p)?,
            };
            let after = self.b.ins().iadd_imm_s(p, 1);
            return Some((ok, after));
        }
        let unit = self.unit(p);
        let (ascii, multi, join) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.append_block_param(join, I8);
        self.b.append_block_param(join, I64);
        let is_ascii = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, unit, 0x80);
        self.b.ins().brif(is_ascii, ascii, &[], multi, &[]);

        self.b.switch_to_block(ascii);
        let ok = self.test_one(item, unit, p)?;
        let after = self.b.ins().iadd_imm_s(p, 1);
        self.b
            .ins()
            .jump(join, &[BlockArg::Value(ok), BlockArg::Value(after)]);

        // A character below 256 has two code units, and a code unit that
        // continues a character is one of its own, as the interpreter
        // reads them, `GETCHARINC`.
        self.b.switch_to_block(multi);
        self.b.set_cold_block(multi);
        let room = self.b.ins().isub(self.e.len, p);
        let (latin, wide) = (self.b.create_block(), self.b.create_block());
        let small = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, unit, 0xc4);
        self.b.ins().brif(small, latin, &[], wide, &[]);

        self.b.switch_to_block(latin);
        self.b.set_cold_block(latin);
        let stray = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, unit, 0xc0);
        let last = self.b.ins().iadd_imm_s(self.e.len, -1);
        let second = self.b.ins().iadd_imm_s(p, 1);
        let second = self.b.ins().umin(second, last);
        let next = self.unit(second);
        let high = self.b.ins().band_imm_u(unit, 0x1f);
        let high = self.b.ins().ishl_imm_u(high, 6);
        let low = self.b.ins().band_imm_u(next, 0x3f);
        let pair = self.b.ins().bor(high, low);
        let c = self.b.ins().select(stray, unit, pair);
        let two = self.int(2);
        let two = self.b.ins().umin(two, room);
        let one = self.int(1);
        let length = self.b.ins().select(stray, one, two);
        let after = self.b.ins().iadd(p, length);
        let ok = self.test_one(item, c, p)?;
        self.b
            .ins()
            .jump(join, &[BlockArg::Value(ok), BlockArg::Value(after)]);

        // A first code unit from 0xc4 on starts a character above 255.
        self.b.switch_to_block(wide);
        self.b.set_cold_block(wide);
        let three = self
            .b
            .ins()
            .icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, unit, 0xe0);
        let four = self
            .b
            .ins()
            .icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, unit, 0xf0);
        let three = self.b.ins().uextend(I64, three);
        let four = self.b.ins().uextend(I64, four);
        let length = self.b.ins().iadd(three, four);
        let length = self.b.ins().iadd_imm_s(length, 2);
        let length = self.b.ins().umin(length, room);
        let after = self.b.ins().iadd(p, length);
        let ok = self.wide_test(item, p)?;
        self.b
            .ins()
            .jump(join, &[BlockArg::Value(ok), BlockArg::Value(after)]);

        self.b.switch_to_block(join);
        let params = self.b.block_params(join);
        Some((params[0], params[1]))
    }

    /// php-pcre: the test of `Item::Chars` at `p`, which is inside the
    /// subject: the code units of its character where the subject has room
    /// for them, or else those of its other case, as a repeat compares them
    /// in UTF mode, `memcmp()`. A failed test gives `p` as the position
    /// after it.
    fn test_chars(&mut self, n: u16, p: Value) -> Option<(Value, Value)> {
        let [c, other] = self.prog.chars(n)?;
        let mut strings = vec![utf8(c)?];
        if other != c {
            strings.push(utf8(other)?);
        }
        let join = self.b.create_block();
        self.b.append_block_param(join, I8);
        self.b.append_block_param(join, I64);
        for (bytes, length) in strings {
            let miss = self.b.create_block();
            let end = self.b.ins().iadd_imm_s(p, length as i64);
            let short = self
                .b
                .ins()
                .icmp(IntCC::UnsignedGreaterThan, end, self.e.len);
            self.branch_if(short, miss, &[]);
            for (k, &byte) in bytes[..length].iter().enumerate() {
                let at = self.b.ins().iadd_imm_s(p, k as i64);
                let unit = self.unit(at);
                let same = self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(byte));
                self.branch_if_not(same, miss);
            }
            let yes = self.b.ins().iconst(I8, 1);
            self.b
                .ins()
                .jump(join, &[BlockArg::Value(yes), BlockArg::Value(end)]);
            self.b.switch_to_block(miss);
        }
        let no = self.b.ins().iconst(I8, 0);
        self.b
            .ins()
            .jump(join, &[BlockArg::Value(no), BlockArg::Value(p)]);
        self.b.switch_to_block(join);
        let params = self.b.block_params(join);
        Some((params[0], params[1]))
    }

    /// Goes on in a new block when `cond` is true, and to `to` otherwise.
    fn branch_if_not(&mut self, cond: Value, to: Block) {
        let cont = self.b.create_block();
        self.b.ins().brif(cond, cont, &[], to, &[]);
        self.b.switch_to_block(cont);
    }

    /// php-pcre: the test of an item on a character above 255 at `p`.
    fn wide_test(&mut self, item: Item, p: Value) -> Option<Value> {
        let pass = match item {
            Item::Not(_) | Item::NotI(_) | Item::Any | Item::AllAny => true,
            // The tables have no types above 255.
            Item::Ctype(_, want) => !want,
            Item::Class(n) => match self.prog.wide(n)? {
                Wide::No => false,
                Wide::All => true,
                Wide::Test(k) => {
                    let wide = self.ctx_load(off::WIDE);
                    let k = self.int(i64::from(k));
                    let call = self
                        .b
                        .ins()
                        .call_indirect(self.wide, wide, &[self.e.ctx, k, p]);
                    let rc = self.b.inst_results(call)[0];
                    return Some(self.b.ins().icmp_imm_u(IntCC::NotEqual, rc, 0));
                }
            },
            Item::Char(_) | Item::CharI(_) | Item::Chars(_) => return None,
        };
        Some(self.b.ins().iconst(I8, i64::from(pass)))
    }

    /// php-pcre: the first code unit of the character before `p`, not before
    /// `low`, `BACKCHAR_TO`. In UTF mode it moves back over the code units
    /// that continue a character.
    pub(super) fn back_char(&mut self, p: Value, low: Value) -> Value {
        let before = self.b.ins().iadd_imm_s(p, -1);
        if !self.prog.utf() {
            return before;
        }
        let (head, test, done) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.append_block_param(head, I64);
        self.b.append_block_param(done, I64);
        self.b.ins().jump(head, &[BlockArg::Value(before)]);
        self.b.switch_to_block(head);
        let q = self.b.block_params(head)[0];
        let above = self.b.ins().icmp(IntCC::UnsignedGreaterThan, q, low);
        self.b
            .ins()
            .brif(above, test, &[], done, &[BlockArg::Value(q)]);
        self.b.switch_to_block(test);
        let unit = self.unit(q);
        let top = self.b.ins().band_imm_u(unit, 0xc0);
        let continues = self.b.ins().icmp_imm_u(IntCC::Equal, top, 0x80);
        let lower = self.b.ins().iadd_imm_s(q, -1);
        self.b.ins().brif(
            continues,
            head,
            &[BlockArg::Value(lower)],
            done,
            &[BlockArg::Value(q)],
        );
        self.b.switch_to_block(done);
        self.b.block_params(done)[0]
    }

    /// php-pcre: `p` moved over the code units that continue a character,
    /// up to the end of the subject, `ACROSSCHAR`. Without UTF it is `p`.
    pub(super) fn across(&mut self, p: Value) -> Value {
        if !self.prog.utf() {
            return p;
        }
        let (head, test, done) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.append_block_param(head, I64);
        self.b.append_block_param(done, I64);
        self.b.ins().jump(head, &[BlockArg::Value(p)]);
        self.b.switch_to_block(head);
        let q = self.b.block_params(head)[0];
        let inside = self.b.ins().icmp(IntCC::UnsignedLessThan, q, self.e.len);
        self.b
            .ins()
            .brif(inside, test, &[], done, &[BlockArg::Value(q)]);
        self.b.switch_to_block(test);
        let unit = self.unit(q);
        let top = self.b.ins().band_imm_u(unit, 0xc0);
        let continues = self.b.ins().icmp_imm_u(IntCC::Equal, top, 0x80);
        let higher = self.b.ins().iadd_imm_s(q, 1);
        self.b.ins().brif(
            continues,
            head,
            &[BlockArg::Value(higher)],
            done,
            &[BlockArg::Value(q)],
        );
        self.b.switch_to_block(done);
        self.b.block_params(done)[0]
    }

    /// Whether `unit` at `eptr` passes the test of an item alone.
    /// php-pcre: in UTF mode `unit` is the code point of a character below
    /// 256 at `eptr`.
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
            // php-pcre: only `test_chars()` tests it.
            Item::Chars(_) => return None,
        })
    }

    /// Whether a code unit is in a map of the `Ctx`.
    pub(super) fn in_map(&mut self, n: usize, unit: Value) -> Value {
        // php-pcre: a map is a bit of a byte for each code unit
        // (`Ctx::classes`).
        let addr = self.b.ins().iadd(self.e.classes, unit);
        let set = self
            .b
            .ins()
            .uload8(I64, MemFlagsData::trusted(), addr, 256 * (n / 8) as i32);
        let set = self.b.ins().band_imm_u(set, 1 << (n % 8));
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

    /// php-pcre: `\b` when `boundary` is true, `\B` when it is false, with
    /// the word characters of a class, in UTF mode or with the word
    /// characters of Unicode, pcre2_match.c, `OP_UCP_WORD_BOUNDARY`.
    pub(super) fn boundary(&mut self, boundary: bool, class: u16, next: Block) -> Option<()> {
        let eptr = self.get(self.v.eptr);
        let no = self.b.ins().iconst(I8, 0);
        let word = Item::Class(class);

        let (before, before_done) = (self.b.create_block(), self.b.create_block());
        self.b.append_block_param(before_done, I8);
        let has_before = self.b.ins().icmp_imm_u(IntCC::NotEqual, eptr, 0);
        self.b
            .ins()
            .brif(has_before, before, &[], before_done, &[BlockArg::Value(no)]);
        self.b.switch_to_block(before);
        let zero = self.int(0);
        let last = self.back_char(eptr, zero);
        let start_used = self.get(self.v.start_used);
        let start_used = self.b.ins().umin(start_used, last);
        self.set(self.v.start_used, start_used);
        let (prev, _) = self.test_char(word, last, false)?;
        self.b.ins().jump(before_done, &[BlockArg::Value(prev)]);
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
        let after = self.across(after);
        let last_used = self.get(self.v.last_used);
        let last_used = self.b.ins().umax(last_used, after);
        self.set(self.v.last_used, last_used);
        let (cur, _) = self.test_char(word, eptr, false)?;
        self.b.ins().jump(here_done, &[BlockArg::Value(cur)]);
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
        Some(())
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
