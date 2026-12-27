//! A check of a compiled pattern that did not come from the compiler.
//!
//! The original trusts the code of a deserialized pattern, and damaged code
//! makes it read and jump anywhere. The port checks such a pattern before a
//! matcher sees it. One pass walks the items of the code by the lengths of
//! `PRIV(OP_lengths)` in pcre2_tables.c and the rules of the walks in
//! pcre2_printint_inc.h and pcre2_find_bracket.c. It keeps the open groups
//! in a list of its own, so that the depth of a pattern takes no stack.
//!
//! Every rule here holds for all code that the compiler of the original
//! writes. A rule that the compiler only happens to follow is left out, as
//! the check must refuse no pattern that was compiled.

use crate::code_unit::CodeUnit;
use crate::compile::RealCode;
use crate::consts::{PCRE2_BSR_ANYCRLF, PCRE2_NEWLINE_NUL, PCRE2_UTF};
use crate::internal::*;
use crate::levels::Levels;
use crate::memory::{Heap, Memory};
use crate::reader::{imm2, link};
use crate::xclass::{item as list_item, lists_size};

/// Why a pattern is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeError {
    /// The pattern is damaged. The text names the rule, and the number is
    /// the index of the item in the code, or zero for the header.
    Damaged(&'static str, usize),
    /// The lists of the check found no memory.
    NoMemory,
}

type Checked<T = ()> = Result<T, CodeError>;

fn damaged<T>(what: &'static str, at: usize) -> Checked<T> {
    Err(CodeError::Damaged(what, at))
}

/// Checks a compiled pattern, its header, its table of names and its code
/// with the lists of characters that the code refers to.
pub fn check<U: CodeUnit>(re: RealCode<'_, U>) -> Checked {
    check_in(re, &Heap)
}

/// `check()` with the memory functions for the lists of the walk beyond
/// their first arrays, which are on the stack. A pattern takes them with
/// more than 64 groups inside one another, 64 capture groups or 32 calls
/// of groups.
pub fn check_in<U: CodeUnit, M: Memory>(re: RealCode<'_, U>, memory: &M) -> Checked {
    header(re)?;
    names(re)?;
    let mut open: [Option<Open>; 64] = std::array::from_fn(|_| None);
    let mut captures: [Option<usize>; 64] = std::array::from_fn(|_| None);
    let mut calls: [Option<usize>; 32] = std::array::from_fn(|_| None);
    let mut walk = Walk {
        re,
        code: re.code,
        utf: re.overall_options & PCRE2_UTF != 0,
        top_bracket: u32::from(re.top_bracket),
        open: Levels::empty(memory),
        captures: Levels::empty(memory),
        calls: Levels::empty(memory),
        asserts: 0,
    };
    walk.open.add_array(&mut open);
    walk.captures.add_array(&mut captures);
    walk.calls.add_array(&mut calls);
    walk.run()
}

/// The fields of the header that the matchers and the functions for
/// information rely on.
fn header<U: CodeUnit>(re: RealCode<'_, U>) -> Checked {
    // Flags of another width are refused here. The original decodes them
    // and refuses the pattern with PCRE2_ERROR_BADMODE when it is used,
    // but a pattern block of the port must have the width of its code.
    // Other flags that no version defines change nothing in the original
    // and are let through.
    if re.flags & PCRE2_MODE_MASK != U::WIDTH / 8 {
        return damaged("flags", 0);
    }
    if !(1..=PCRE2_NEWLINE_NUL).contains(&u32::from(re.newline_convention))
        || !(1..=PCRE2_BSR_ANYCRLF).contains(&u32::from(re.bsr_convention))
    {
        return damaged("newline or \\R convention", 0);
    }
    if re.top_backref > re.top_bracket {
        return damaged("highest back reference", 0);
    }
    // A code unit that is set is one of this width.
    if (re.flags & PCRE2_FIRSTSET != 0 && re.first_codeunit > U::MAX_CHAR)
        || (re.flags & PCRE2_LASTSET != 0 && re.last_codeunit > U::MAX_CHAR)
    {
        return damaged("first or last code unit", 0);
    }
    if re.optimization_flags & !PCRE2_OPTIMIZATION_ALL != 0 {
        return damaged("optimization flags", 0);
    }
    Ok(())
}

/// The table of names. An entry has the number of a group and a name that
/// a zero ends inside the entry. The order of the entries is not checked.
/// The original sorts them by the bytes of their code units, which is no
/// order of the code units in the wide libraries.
fn names<U: CodeUnit>(re: RealCode<'_, U>) -> Checked {
    let (size, count) = (usize::from(re.name_entry_size), usize::from(re.name_count));
    if re.name_table.len() != size * count {
        return damaged("size of the table of names", 0);
    }
    if count == 0 {
        return Ok(());
    }
    if size < U::IMM2_SIZE + 2 {
        return damaged("size of a name entry", 0);
    }
    for entry in re.name_table.chunks_exact(size) {
        let number = imm2(entry, 0);
        if number == 0
            || number > u32::from(re.top_bracket)
            || entry[U::IMM2_SIZE] == U::default()
            || entry[size - 1] != U::default()
        {
            return damaged("name entry", 0);
        }
    }
    Ok(())
}

/// A group whose closing the walk has not reached.
#[derive(Clone, Copy, Default)]
struct Open {
    /// The index of the opening item.
    start: usize,
    /// Where the link of the current branch leads, the next `OP_ALT` or the
    /// closing of the group.
    next: usize,
    /// The group repeats possessively and closes with `OP_KETRPOS`.
    possessive: bool,
    /// The opcode of the group.
    op: u8,
    /// The index of the first item of the current branch.
    branch_first: usize,
}

/// What the item before allows or asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    Other,
    /// `OP_BRAZERO` and its kind and `OP_SKIPZERO` stand before a group.
    ZeroRepeat,
    /// A conditional group starts with its condition, which a callout may
    /// precede. The flag tells that the callout has passed.
    Condition(bool),
    /// A class or a back reference, which a repeat of the `OP_CR` kind may
    /// follow.
    Repeatable,
}

struct Walk<'a, 'l, U: CodeUnit, M: Memory> {
    re: RealCode<'a, U>,
    code: &'a [U],
    utf: bool,
    top_bracket: u32,
    open: Levels<'l, Open, M, 64>,
    /// The starts of the capture groups, in the order of the code.
    captures: Levels<'l, usize, M, 64>,
    /// The groups that `OP_RECURSE` items call, as indexes of the code. A
    /// call may stand before its group, so they are checked at the end.
    calls: Levels<'l, usize, M, 32>,
    /// The count of open assertions, `assert_depth` of the compiler.
    asserts: usize,
}

/// A list of the walk that cannot grow ends the check.
fn no_memory(_: crate::levels::NoMemory) -> CodeError {
    CodeError::NoMemory
}

fn is_group(op: u8) -> bool {
    (OP_ASSERT..=OP_SCOND).contains(&op)
}

/// The groups that count in `assert_depth` of the compiler.
fn is_assertion(op: u8) -> bool {
    (OP_ASSERT..=OP_ASSERT_SCS).contains(&op)
}

impl<U: CodeUnit, M: Memory> Walk<'_, '_, U, M> {
    /// The least length of an extended class, which has its opcode, its
    /// length and its flags.
    const CLASS_LEAST: usize = 1 + U::LINK_SIZE + 1;

    /// The value of a code unit inside an item whose end was checked.
    fn unit(&self, at: usize) -> u32 {
        self.code.get(at).map_or(0, |unit| unit.to_u32())
    }

    /// The whole pattern is one group of `OP_BRA`, and `OP_END` follows its
    /// closing as the last code unit.
    fn run(&mut self) -> Checked {
        let end = self.code.len();
        let mut pos = 0;
        let mut after = After::Other;
        loop {
            let Some(unit) = self.code.get(pos).map(|unit| unit.to_u32()) else {
                return damaged("code without an end", pos);
            };
            if unit >= OP_TABLE_LENGTH as u32 {
                return damaged("unknown opcode", pos);
            }
            let op = unit as u8;
            if self.open.is_empty() {
                if pos != 0 {
                    return if op == OP_END && pos + 1 == end {
                        self.check_calls()
                    } else {
                        damaged("code after the pattern", pos)
                    };
                }
                if op != OP_BRA {
                    return damaged("start of the pattern", pos);
                }
            }
            let fixed = U::OP_LENGTHS[usize::from(op)];
            if fixed > end - pos {
                return damaged("item past the end", pos);
            }
            let before = std::mem::replace(&mut after, After::Other);
            match before {
                After::ZeroRepeat if !is_group(op) => return damaged("repeat of no group", pos),
                After::Condition(callout) => match op {
                    OP_CREF | OP_DNCREF | OP_RREF | OP_DNRREF | OP_FALSE | OP_TRUE => {}
                    // An atomic lookaround, and `(?!)`, which is `OP_FAIL`.
                    OP_ASSERT | OP_ASSERT_NOT | OP_ASSERTBACK | OP_ASSERTBACK_NOT | OP_FAIL => {}
                    OP_CALLOUT | OP_CALLOUT_STR if !callout => after = After::Condition(true),
                    _ => return damaged("condition", pos),
                },
                _ => {}
            }

            let length = match op {
                OP_END => return damaged("end inside a group", pos),
                OP_DEFINE => return damaged("opcode of the compiler alone", pos),

                OP_PROP | OP_NOTPROP => {
                    self.property(pos + 1, pos)?;
                    fixed
                }
                OP_CHAR..=OP_NOTPOSUPTOI => {
                    fixed - 1 + self.character(pos + fixed - 1, end, self.utf, pos)?
                }
                OP_TYPESTAR..=OP_TYPEPOSUPTO => {
                    let kind = self.unit(pos + fixed - 1);
                    if !(u32::from(OP_NOT_DIGIT)..=u32::from(OP_EXTUNI)).contains(&kind) {
                        return damaged("repeated character type", pos);
                    }
                    if kind == u32::from(OP_PROP) || kind == u32::from(OP_NOTPROP) {
                        if fixed + 2 > end - pos {
                            return damaged("item past the end", pos);
                        }
                        self.property(pos + fixed, pos)?;
                        fixed + 2
                    } else {
                        fixed
                    }
                }

                OP_CRSTAR..=OP_CRPOSRANGE => {
                    if before != After::Repeatable {
                        return damaged("repeat of no class or reference", pos);
                    }
                    if matches!(op, OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE) {
                        // A maximum of zero stands for no limit.
                        let (min, max) = (imm2(self.code, pos + 1), self.imm2_after(pos + 1));
                        if max != 0 && min > max {
                            return damaged("repeat counts", pos);
                        }
                    }
                    fixed
                }
                OP_CLASS | OP_NCLASS => {
                    after = After::Repeatable;
                    fixed
                }
                OP_XCLASS => {
                    let length = link(self.code, pos + 1);
                    let length = self.item_length(pos, length, Self::CLASS_LEAST)?;
                    self.xclass(pos + 1 + U::LINK_SIZE, pos + length, pos)?;
                    after = After::Repeatable;
                    length
                }
                OP_ECLASS => {
                    let length = link(self.code, pos + 1);
                    let length = self.item_length(pos, length, Self::CLASS_LEAST)?;
                    self.eclass(pos + 1 + U::LINK_SIZE, pos + length, pos)?;
                    after = After::Repeatable;
                    length
                }

                OP_REF | OP_REFI => {
                    self.group_number(imm2(self.code, pos + 1), pos)?;
                    after = After::Repeatable;
                    fixed
                }
                OP_DNREF | OP_DNREFI => {
                    self.name_entries(pos)?;
                    after = After::Repeatable;
                    fixed
                }
                OP_DNCREF | OP_DNRREF => {
                    self.name_entries(pos)?;
                    fixed
                }
                // A list of groups may name the group zero.
                OP_CREF => {
                    if imm2(self.code, pos + 1) > self.top_bracket {
                        return damaged("group number", pos);
                    }
                    fixed
                }
                OP_RREF => {
                    let number = imm2(self.code, pos + 1);
                    if number != RREF_ANY && number > self.top_bracket {
                        return damaged("group number", pos);
                    }
                    fixed
                }
                OP_CLOSE => {
                    self.group_number(imm2(self.code, pos + 1), pos)?;
                    fixed
                }
                OP_RECURSE => {
                    self.calls
                        .push(link(self.code, pos + 1))
                        .map_err(no_memory)?;
                    fixed
                }

                OP_CALLOUT => {
                    if self.unit(pos + 1 + 2 * U::LINK_SIZE) > 255 {
                        return damaged("callout number", pos);
                    }
                    fixed
                }
                // The item has its length, a delimiter, the string and a
                // zero after it.
                OP_CALLOUT_STR => {
                    let head = 1 + 4 * U::LINK_SIZE;
                    if head > end - pos {
                        return damaged("item past the end", pos);
                    }
                    let length = link(self.code, pos + 1 + 2 * U::LINK_SIZE);
                    let length = self.item_length(pos, length, head + 2)?;
                    if self.unit(pos + length - 1) != 0 {
                        return damaged("callout string", pos);
                    }
                    length
                }
                // The name of a verb has its length before it and a zero
                // after it, which the length of the table counts.
                OP_MARK | OP_PRUNE_ARG | OP_SKIP_ARG | OP_THEN_ARG | OP_COMMIT_ARG => {
                    let name = self.unit(pos + 1) as usize;
                    let length = self.item_length(pos, fixed.saturating_add(name), fixed)?;
                    if self.unit(pos + length - 1) != 0 {
                        return damaged("name of a verb", pos);
                    }
                    length
                }

                OP_BRAZERO | OP_BRAMINZERO | OP_BRAPOSZERO | OP_SKIPZERO => {
                    after = After::ZeroRepeat;
                    fixed
                }
                OP_ASSERT..=OP_SCOND => {
                    self.open_group(pos, op, fixed)?;
                    if op == OP_COND || op == OP_SCOND {
                        after = After::Condition(false);
                    }
                    fixed
                }
                OP_ALT => {
                    let next = self.branch_end(pos, fixed)?;
                    match self.open.last_mut() {
                        Some(group) if group.next == pos => {
                            group.next = next;
                            group.branch_first = pos + fixed;
                        }
                        _ => return damaged("branch of no group", pos),
                    }
                    fixed
                }
                OP_KET | OP_KETRMAX | OP_KETRMIN | OP_KETRPOS => {
                    let Some(group) = self.open.pop().filter(|group| group.next == pos) else {
                        return damaged("closing of no group", pos);
                    };
                    if is_assertion(group.op) {
                        self.asserts -= 1;
                    }
                    // The whole pattern closes without a repeat.
                    if link(self.code, pos + 1) != pos - group.start
                        || group.possessive != (op == OP_KETRPOS)
                        || (self.open.is_empty() && op != OP_KET)
                    {
                        return damaged("closing of a group", pos);
                    }
                    fixed
                }

                // The step back of a lookbehind is the first item of its
                // branches, pcre2_compile.c, compile_regex(). A branch of
                // length zero has none.
                OP_REVERSE | OP_VREVERSE => {
                    let first = self.open.last_mut().is_some_and(|group| {
                        matches!(
                            group.op,
                            OP_ASSERTBACK | OP_ASSERTBACK_NOT | OP_ASSERTBACK_NA
                        ) && group.branch_first == pos
                    });
                    if !first {
                        return damaged("step back outside a lookbehind", pos);
                    }
                    fixed
                }
                // The compiler writes `OP_ASSERT_ACCEPT` inside assertions
                // and `OP_ACCEPT` outside, pcre2_compile.c, META_ACCEPT.
                OP_ACCEPT if self.asserts > 0 => return damaged("accept", pos),
                OP_ASSERT_ACCEPT if self.asserts == 0 => return damaged("accept", pos),

                // The other items have no data, or data that every reader
                // takes as it is, such as the count of a step back.
                _ => fixed,
            };
            pos += length;
        }
    }

    /// The length of an item that has it in the code, which must cover the
    /// `least` code units that the item needs and end inside the code.
    fn item_length(&self, pos: usize, length: usize, least: usize) -> Checked<usize> {
        if length < least || length > self.code.len() - pos {
            return damaged("length of an item", pos);
        }
        Ok(length)
    }

    /// The second of two numbers of `IMM2_SIZE` code units.
    fn imm2_after(&self, at: usize) -> u32 {
        imm2(self.code, at + U::IMM2_SIZE)
    }

    /// The number of a capture group, which the pattern must have.
    fn group_number(&self, number: u32, pos: usize) -> Checked {
        if number == 0 || number > self.top_bracket {
            return damaged("group number", pos);
        }
        Ok(())
    }

    /// The entries of the table of names that an item refers to by the
    /// index of the first one and their count.
    fn name_entries(&self, pos: usize) -> Checked {
        let (first, count) = (imm2(self.code, pos + 1), self.imm2_after(pos + 1));
        if u64::from(first) + u64::from(count) > u64::from(self.re.name_count) {
            return damaged("entries of the table of names", pos);
        }
        Ok(())
    }

    /// The type and the value of a Unicode property. Both are small numbers
    /// in every width, as the 8-bit library keeps them in a byte each.
    fn property(&self, at: usize, pos: usize) -> Checked {
        if self.unit(at) > u32::from(PT_PXXDIGIT) || self.unit(at + 1) > 255 {
            return damaged("property", pos);
        }
        Ok(())
    }

    /// The count of code units of the character at `at`, which lies before
    /// `end`. In UTF form the first code unit tells how many follow it, and
    /// they must be there as code units that continue a character. Whether
    /// the character is one of Unicode is not checked. A pattern that was
    /// compiled without the UTF check or with surrogate escapes has others.
    fn character(&self, at: usize, end: usize, utf: bool, pos: usize) -> Checked<usize> {
        let Some(&first) = self.code.get(at).filter(|_| at < end) else {
            return damaged("character", pos);
        };
        let extra = if utf { U::extra_units(first) } else { 0 };
        if extra > 0 {
            let rest = self
                .code
                .get(at + 1..at + 1 + extra)
                .filter(|_| extra < end - at);
            if !rest.is_some_and(|rest| rest.iter().all(|&unit| U::not_first_cu(unit))) {
                return damaged("character", pos);
            }
        }
        Ok(1 + extra)
    }

    /// Opens a group. The link of its first branch leads to an item after
    /// it, which the walk must reach as the next branch or the closing.
    fn open_group(&mut self, pos: usize, op: u8, fixed: usize) -> Checked {
        let next = self.branch_end(pos, fixed)?;
        if matches!(op, OP_CBRA | OP_CBRAPOS | OP_SCBRA | OP_SCBRAPOS) {
            self.group_number(imm2(self.code, pos + 1 + U::LINK_SIZE), pos)?;
            self.captures.push(pos).map_err(no_memory)?;
        }
        let possessive = matches!(op, OP_BRAPOS | OP_CBRAPOS | OP_SBRAPOS | OP_SCBRAPOS);
        if is_assertion(op) {
            self.asserts += 1;
        }
        self.open
            .push(Open {
                start: pos,
                next,
                possessive,
                op,
                branch_first: pos + fixed,
            })
            .map_err(no_memory)
    }

    /// Where the link of the branch that starts at `pos` leads. It skips
    /// the item of `fixed` code units at least and stays inside the code.
    fn branch_end(&self, pos: usize, fixed: usize) -> Checked<usize> {
        let length = link(self.code, pos + 1);
        if length < fixed || length >= self.code.len() - pos {
            return damaged("link of a branch", pos);
        }
        Ok(pos + length)
    }

    /// Every call leads to the start of a capture group, or to the start of
    /// the code for a call of the whole pattern.
    fn check_calls(&self) -> Checked {
        let captures = &self.captures;
        for target in (0..self.calls.len()).filter_map(|at| self.calls.get(at).copied()) {
            // The starts of the capture groups are in order.
            let (mut low, mut high) = (0, captures.len());
            while low < high {
                let middle = low + (high - low) / 2;
                if captures.get(middle).is_some_and(|&start| start < target) {
                    low = middle + 1;
                } else {
                    high = middle;
                }
            }
            let found = captures.get(low) == Some(&target);
            if target != 0 && !found {
                return damaged("call of no group", target);
            }
        }
        Ok(())
    }

    /// The data of an extended class from its flags at `at` to `end`. It
    /// has an optional map, properties, and then either single characters
    /// and ranges up to `XCL_END` or the place of its lists of characters.
    /// `PRIV(xclass)` of pcre2_xclass.c reads it in this order.
    fn xclass(&self, at: usize, end: usize, pos: usize) -> Checked {
        let bad = || damaged("extended class", pos);
        let flags = self.unit(at);
        if at >= end || flags > u32::from(XCL_NOT | XCL_MAP | XCL_HASPROP) {
            return bad();
        }
        let mut p = at + 1;
        if flags & u32::from(XCL_MAP) != 0 {
            p += U::CLASS_MAP_SIZE;
        }
        let is_property = |tag: u32| tag == u32::from(XCL_PROP) || tag == u32::from(XCL_NOTPROP);
        while p < end && is_property(self.unit(p)) {
            if 3 > end - p {
                return bad();
            }
            self.property(p + 1, pos)?;
            p += 3;
        }
        if p >= end {
            return bad();
        }

        // The item for the lists has their kinds, in two code units in the
        // 8-bit library, and the distance of the lists from their end.
        let tag = self.unit(p);
        if tag >= U::XCL_LIST {
            let (kinds, kind_units) = if U::WIDTH == 8 {
                ((tag << 8) | self.unit(p + 1), 2)
            } else {
                (tag, 1)
            };
            if kinds & !XCL_TYPE_MASK != U::XCL_LIST << (8 * (kind_units - 1))
                || p + kind_units + U::LINK_SIZE != end
            {
                return bad();
            }
            return self.char_lists(kinds & XCL_TYPE_MASK, link(self.code, p + kind_units), pos);
        }

        // The characters are in UTF-8 in every mode of the 8-bit library.
        let utf = U::WIDTH == 8 || self.utf;
        loop {
            let tag = self.unit(p);
            p += 1;
            if tag == u32::from(XCL_END) {
                return if p == end { Ok(()) } else { bad() };
            }
            if tag != u32::from(XCL_SINGLE) && tag != u32::from(XCL_RANGE) {
                return bad();
            }
            p += self.character(p, end, utf, pos)?;
            if tag == u32::from(XCL_RANGE) {
                p += self.character(p, end, utf, pos)?;
            }
            if p >= end {
                return bad();
            }
        }
    }

    /// The lists of characters of a class lie inside the lists of the
    /// pattern. `offset` counts units of two bytes back from their end.
    /// The two lists of the low characters have items of two bytes, the
    /// others of four, and a list has its count in its kind or before its
    /// items.
    fn char_lists(&self, mut kinds: u32, offset: usize, pos: usize) -> Checked {
        let lists = self.re.char_lists;
        let bad = || damaged("lists of characters", pos);
        let Some(mut start) = offset
            .checked_mul(2)
            .and_then(|bytes| lists_size(lists).checked_sub(bytes))
        else {
            return bad();
        };
        let mut index = 0;
        while kinds != 0 {
            let width = if index > 1 { 4 } else { 2 };
            let mut count = kinds & XCL_ITEM_COUNT_MASK;
            if count == XCL_ITEM_COUNT_MASK {
                let Some(first) = list_item(lists, start, 0, width) else {
                    return bad();
                };
                count = first;
                start += width;
            }
            let after = (count as usize)
                .checked_mul(width)
                .and_then(|bytes| start.checked_add(bytes))
                .filter(|&after| after <= lists_size(lists));
            let Some(after) = after else {
                return bad();
            };
            start = after;
            kinds >>= XCL_TYPE_BIT_LEN;
            index += 1;
        }
        Ok(())
    }

    /// The data of a class with set operations from its flags at `at` to
    /// `end`. It has an optional map and then operands and operators in
    /// reverse Polish notation, which leave one value.
    fn eclass(&self, at: usize, end: usize, pos: usize) -> Checked {
        let bad = || damaged("class with set operations", pos);
        let flags = self.unit(at);
        if at >= end || flags > u32::from(ECL_MAP) {
            return bad();
        }
        let mut p = at + 1;
        if flags != 0 {
            p += U::CLASS_MAP_SIZE;
        }
        let mut depth = 0usize;
        while p < end {
            match self.unit(p) {
                tag if tag == u32::from(ECL_XCLASS) => {
                    // The length of the nested class counts from its tag.
                    let length = link(self.code, p + 1);
                    if length < Self::CLASS_LEAST || length > end - p {
                        return bad();
                    }
                    self.xclass(p + 1 + U::LINK_SIZE, p + length, pos)?;
                    depth += 1;
                    p += length;
                }
                tag if tag == u32::from(ECL_NOT) => {
                    if depth < 1 {
                        return bad();
                    }
                    p += 1;
                }
                tag if (u32::from(ECL_AND)..=u32::from(ECL_XOR)).contains(&tag) => {
                    if depth < 2 {
                        return bad();
                    }
                    depth -= 1;
                    p += 1;
                }
                _ => return bad(),
            }
        }
        if p != end || depth != 1 {
            return bad();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::{Code, Header};
    use crate::consts::{PCRE2_CASELESS, PCRE2_UCP};
    use crate::internal::TABLES_LENGTH;

    fn compiled(pattern: &str, options: u32) -> Code {
        crate::compile(pattern.as_bytes(), options, None).expect("a valid pattern")
    }

    /// The parts of a compiled pattern, which a test changes.
    struct Parts {
        header: Header,
        tables: [u8; TABLES_LENGTH],
        name_table: Vec<u8>,
        char_lists: Vec<u8>,
        code: Vec<u8>,
    }

    impl Parts {
        fn real_code(&self) -> RealCode<'_> {
            RealCode {
                header: &self.header,
                tables: &self.tables,
                name_table: &self.name_table,
                char_lists: &self.char_lists,
                code: &self.code,
            }
        }
    }

    /// The rule that refuses a pattern after a change.
    fn refusal(pattern: &str, options: u32, change: impl FnOnce(&mut Parts)) -> &'static str {
        let code = compiled(pattern, options);
        let re = code.real_code();
        assert_eq!(check(re), Ok(()), "{pattern}");
        let mut re = Parts {
            header: *re.header,
            tables: *code.tables,
            name_table: re.name_table.to_vec(),
            char_lists: re.char_lists.to_vec(),
            code: re.code.to_vec(),
        };
        change(&mut re);
        match check(re.real_code()) {
            Err(CodeError::Damaged(what, _)) => what,
            other => panic!("{pattern} is not refused: {other:?}"),
        }
    }

    /// The index of the first item with an opcode.
    fn find(re: &Parts, op: u8) -> usize {
        let utf = re.header.overall_options & PCRE2_UTF != 0;
        let mut pos = 0;
        while crate::reader::op(&re.code, pos) != op {
            assert!(pos < re.code.len(), "no opcode {op}");
            pos = crate::reader::next_item(&re.code, pos, utf);
        }
        pos
    }

    #[test]
    fn compiled_patterns_pass() {
        let patterns = [
            ("", 0),
            ("^(a|bc)+(?<n>x)\\k<n>$", 0),
            ("\\((?>[^()]+|(?R))*\\)", 0),
            (
                "(?C\"s\")\\p{L}+(?=\\d)(*MARK:m)[\\x{100}-\\x{200}]z",
                PCRE2_UTF,
            ),
            ("(?<=ab|c)d{2,5}?e++(?C7)", 0),
            ("(a)?(?(1)b|c)(*THEN)d|\\bx*+", PCRE2_CASELESS),
            ("(?i)\u{100}+[^a-c]{2}\\X", PCRE2_UTF | PCRE2_UCP),
            (
                "(?|(?<a>x)|(?<a>y))\\k<a>(?(<a>)p|q)(a){0}(?1)*+",
                crate::PCRE2_DUPNAMES,
            ),
            // php-pcre: without (*scs:), which the 10.44 parser refuses.
            (
                "[\\w--[a-f]]+(?:b)*+(?(?=a)b)()",
                crate::PCRE2_ALT_EXTENDED_CLASS,
            ),
        ];
        for (pattern, options) in patterns {
            assert_eq!(
                check(compiled(pattern, options).real_code()),
                Ok(()),
                "{pattern}"
            );
        }
    }

    #[test]
    fn damaged_items_are_refused() {
        assert_eq!(refusal("ab", 0, |re| re.code[3] = 200), "unknown opcode");
        assert_eq!(
            // php-pcre: a reference outside a scan of a substring, which
            // the 10.44 parser refuses.
            refusal(r"(x)(y)(\2)\w*", 0, |re| {
                let reference = find(re, OP_REF);
                re.code[reference] = OP_REVERSE;
            }),
            "step back outside a lookbehind"
        );
        assert_eq!(
            refusal(r"(a)(?<=a\1)", 0, |re| {
                let reference = find(re, OP_REF);
                re.code[reference] = OP_REVERSE;
            }),
            "step back outside a lookbehind"
        );
        assert_eq!(
            // php-pcre: (*ACCEPT) in a lookahead, as the 10.44 parser
            // refuses (*scs:).
            refusal("x(?<=(..)x)(?=.(*ACCEPT))", 0, |re| {
                let accept = find(re, OP_ASSERT_ACCEPT);
                re.code[accept] = OP_ACCEPT;
            }),
            "accept"
        );
        assert_eq!(
            refusal("a(*ACCEPT)", 0, |re| {
                let accept = find(re, OP_ACCEPT);
                re.code[accept] = OP_ASSERT_ACCEPT;
            }),
            "accept"
        );
        assert_eq!(
            refusal("ab", 0, |re| re.code[3] = OP_DEFINE),
            "opcode of the compiler alone"
        );
        assert_eq!(
            refusal("ab", 0, |re| {
                re.code.pop();
            }),
            "code without an end"
        );
        assert_eq!(
            refusal("ab", 0, |re| re.code.push(OP_END)),
            "code after the pattern"
        );
        assert_eq!(
            refusal("ab", 0, |re| re.code[0] = OP_SBRA),
            "start of the pattern"
        );
        assert_eq!(
            refusal("a|b", 0, |re| re.code[2] += 1),
            "branch of no group"
        );
        assert_eq!(
            refusal("(a)b", 0, |re| re.code[5] += 2),
            "closing of no group"
        );
        assert_eq!(
            refusal("(a)b", 0, |re| {
                let ket = find(re, OP_KET);
                re.code[ket + 2] -= 1;
            }),
            "closing of a group"
        );
        assert_eq!(
            refusal("(a)*b", 0, |re| {
                let ket = find(re, OP_KETRMAX);
                re.code[ket] = OP_KETRPOS;
            }),
            "closing of a group"
        );
        assert_eq!(
            refusal("(a)b", 0, |re| re.code[2] = 200),
            "link of a branch"
        );
        assert_eq!(refusal("(a)b", 0, |re| re.code[7] = 2), "group number");
        assert_eq!(
            refusal("(a)\\1", 0, |re| re.header.top_bracket = 0),
            "highest back reference"
        );
        assert_eq!(
            refusal("(a)(?1)", 0, |re| {
                let call = find(re, OP_RECURSE);
                re.code[call + 2] += 1;
            }),
            "call of no group"
        );
        assert_eq!(
            refusal("a?(?:b)?", 0, |re| {
                let zero = find(re, OP_BRAZERO);
                re.code[zero + 1] = OP_ANY;
            }),
            "repeat of no group"
        );
        assert_eq!(
            refusal("(a)(?(1)b)", 0, |re| {
                let condition = find(re, OP_CREF);
                re.code[condition] = OP_CLOSE;
            }),
            "condition"
        );
        assert_eq!(
            refusal("(a)\\1+", 0, |re| {
                let reference = find(re, OP_REF);
                re.code[reference] = OP_CLOSE;
            }),
            "repeat of no class or reference"
        );
        assert_eq!(
            refusal("\\d+", 0, |re| re.code[4] = OP_CHAR),
            "repeated character type"
        );
        assert_eq!(refusal("\\p{Lu}", 0, |re| re.code[4] = 40), "property");
        assert_eq!(
            refusal("(*MARK:ab)c", 0, |re| re.code[4] = 3),
            "name of a verb"
        );
        assert_eq!(
            refusal("(*MARK:ab)c", 0, |re| re.code[4] = 250),
            "length of an item"
        );
        assert_eq!(
            refusal("(?C'ab')c", 0, |re| {
                let end = re.code.len();
                re.code[end - 7] = b'x';
            }),
            "callout string"
        );
        assert_eq!(
            refusal("\u{100}b", PCRE2_UTF, |re| re.code[5] = b'a'),
            "character"
        );
        assert_eq!(
            refusal("[\\x{100}\\x{102}]", PCRE2_UTF, |re| {
                let class = find(re, OP_XCLASS);
                let end = class + link(&re.code, class + 1);
                re.code[end - 2] = b'a';
            }),
            "character"
        );
    }

    #[test]
    fn damaged_classes_are_refused() {
        let class = "[\\x{100}-\\x{200}\\p{Lu}]";
        let at = |re: &Parts| find(re, OP_XCLASS);
        assert_eq!(
            refusal(class, PCRE2_UTF, |re| {
                let pos = at(re);
                re.code[pos + 3] = 8;
            }),
            "extended class"
        );
        assert_eq!(
            refusal(class, PCRE2_UTF, |re| {
                let pos = at(re);
                re.code[pos + 2] -= 1;
            }),
            "extended class"
        );
        assert_eq!(
            refusal(class, PCRE2_UTF, |re| {
                let pos = at(re);
                re.code[pos + 2] = 2;
            }),
            "length of an item"
        );
        // A class with many ranges has lists of characters.
        let lists = "[\\x{100}\\x{102}\\x{104}\\x{106}\\x{108}\\x{10a}\\x{10c}\\x{10e}\\x{110}]";
        assert_eq!(
            refusal(lists, PCRE2_UTF, |re| {
                assert!(!re.char_lists.is_empty());
                re.char_lists.truncate(4);
            }),
            "lists of characters"
        );
        let operators = "[\\p{L}--\\p{Greek}]";
        assert_eq!(
            refusal(
                operators,
                crate::PCRE2_ALT_EXTENDED_CLASS | PCRE2_UTF,
                |re| {
                    let pos = find(re, OP_ECLASS);
                    let end = pos + link(&re.code, pos + 1);
                    re.code[end - 1] = ECL_NOT;
                }
            ),
            "class with set operations"
        );
    }

    #[test]
    fn damaged_headers_are_refused() {
        let named = "(?<name>a)(?<other>b)";
        assert_eq!(
            refusal("a", 0, |re| re.header.flags ^= PCRE2_MODE16),
            "flags"
        );
        assert_eq!(
            refusal("a", 0, |re| re.header.newline_convention = 7),
            "newline or \\R convention"
        );
        assert_eq!(
            refusal("a", 0, |re| re.header.bsr_convention = 0),
            "newline or \\R convention"
        );
        assert_eq!(
            refusal("ab", 0, |re| re.header.first_codeunit = 0x100),
            "first or last code unit"
        );
        assert_eq!(
            refusal(named, 0, |re| re.header.name_count = 1),
            "size of the table of names"
        );
        assert_eq!(refusal(named, 0, |re| re.name_table[1] = 3), "name entry");
        assert_eq!(
            refusal(named, 0, |re| {
                let size = usize::from(re.header.name_entry_size);
                re.name_table[size - 1] = b'x';
            }),
            "name entry"
        );
        assert_eq!(
            refusal("(?<n>a)(?<n>b)\\k<n>", crate::PCRE2_DUPNAMES, |re| {
                let reference = find(re, OP_DNREF);
                re.code[reference + 4] = 3;
            }),
            "entries of the table of names"
        );
    }
}
