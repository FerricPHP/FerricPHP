//! The code generator. After `compile_branch()` and `compile_regex()` in
//! pcre2_compile.c.
//!
//! The generator runs twice over the parsed pattern. The first run finds
//! the length of the code. It writes each item into a workspace and
//! forgets it once its length is counted. The second run writes the code
//! into a block of that length.

// The escapes have the names of the original, in which the case of the last
// letter is the case of the escape.
#![allow(non_upper_case_globals)]

use super::cgroup::{find_dupname_details, find_named_group, NAMED_GROUP_IS_DUPNAME};
use super::errors::*;
use super::escape::{
    ESC_b, ESC_p, ESC_A, ESC_B, ESC_C, ESC_K, ESC_P, ESC_Z, MAX_GROUP_NUMBER, REPEAT_UNLIMITED,
};
use super::meta::*;
use super::parse_class::CLASS_IS_ECLASS;
use super::CompileBlock;
use crate::code_unit::ord2utf;
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::internal::*;
use crate::levels::{with_levels, Levels};
use crate::memory::{Heap, Memory};
use crate::reader;

/// No code unit was found yet.
pub(super) const REQ_UNSET: u32 = 0xffff_ffff;
/// What was found is no fixed code unit.
pub(super) const REQ_NONE: u32 = 0xffff_fffe;
/// The code unit is matched caselessly.
pub(super) const REQ_CASELESS: u32 = 0x0000_0001;
/// An item of variable length follows the code unit.
pub(super) const REQ_VARY: u32 = 0x0000_0002;

/// The size of the workspace of the first run, in code units,
/// `COMPILE_WORK_SIZE`.
pub(super) const fn compile_work_size(link_size: usize) -> usize {
    3000 * link_size
}
/// An item must start this far before the end of the workspace.
const WORK_SIZE_SAFETY_MARGIN: usize = 100;
/// The limit of the length counter. It leaves room for the code of the end
/// of a group, so that not every addition needs a check.
pub(super) const OFLOW_MAX: usize = i32::MAX as usize - 20;
/// The greatest length of the code, which a link can span,
/// `MAX_PATTERN_SIZE`. A link has 16 bits in the 8-bit and the 16-bit
/// library and 32 bits in the 32-bit one.
pub(super) const fn max_pattern_size<U: CodeUnit>() -> usize {
    if U::WIDTH == 32 {
        1 << 30
    } else {
        1 << 16
    }
}

/// What `compile_regex()` gives for the outermost group.
pub(super) struct Compiled {
    /// The pattern cannot match the empty string.
    pub nonempty: bool,
    /// Its first and required code units.
    pub cu: CodeUnits,
    /// The end of its code.
    pub code_end: usize,
    /// The length of the code that the first run counts.
    pub length: usize,
}

/// The first code unit of every match and a code unit that every match
/// has, as far as they are known, each with its flags. A flag value from
/// `REQ_NONE` on means that there is no such code unit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct CodeUnits {
    pub firstcu: u32,
    pub firstcuflags: u32,
    pub reqcu: u32,
    pub reqcuflags: u32,
}

impl CodeUnits {
    const UNSET: CodeUnits = CodeUnits {
        firstcu: 0,
        firstcuflags: REQ_UNSET,
        reqcu: 0,
        reqcuflags: REQ_UNSET,
    };
}

/// The state of `compile_regex()` for one group, whose branches are
/// compiled one after another.
#[derive(Clone, Copy, Default)]
struct Regex {
    /// The options at the start of a branch. A branch gives back the ones
    /// that its items changed.
    options: u32,
    xoptions: u32,
    /// The index in the code of the opcode that starts the group.
    start_bracket: usize,
    /// The count of code units that follow the link of the start.
    skipunits: usize,
    /// The index in the code at which the next branch goes.
    code: usize,
    /// The index in the code of the start of the last branch.
    last_branch: usize,
    /// The index in the parsed pattern.
    pptr: usize,
    /// Every branch so far must match at least one character.
    nonempty: bool,
    /// The code units of the group, by the branches so far.
    cu: CodeUnits,
    /// The length of the group for the first run. It is counted apart,
    /// because the items are not kept in the first run.
    length: usize,
    /// The length that the caller has for the group in the first run,
    /// `*lengthptr` of the original. For a group inside a branch it is
    /// the length of that item, which starts at zero.
    caller_length: usize,
    /// The group is a lookbehind, whose branches start with a step back.
    lookbehind: bool,
    /// The length of the next branch of a lookbehind.
    lookbehindlength: u32,
    /// The least length of the branches of a lookbehind.
    lookbehindminlength: u32,
    /// The group captures and is noted as open.
    is_capture: bool,
    /// The number of a capture group, and the count of assertions that
    /// were open at its start. (*ACCEPT) closes the capture groups of its
    /// own level of assertions.
    capture: u32,
    capture_assert_depth: u16,
}

/// What `GROUP_PROCESS` of `compile_branch()` keeps while the contents of
/// its group are compiled.
#[derive(Clone, Copy, Default)]
struct GroupStart {
    /// The opcode that starts the group.
    bravalue: u8,
    /// The count of code units that follow the link of the start.
    skipunits: usize,
    /// The contents tell whether the branch matches a character.
    /// Assertions and DEFINE groups do not.
    note_group_empty: bool,
    /// The mark of an item of variable length before the group.
    tempreqvary: u32,
}

/// A group inside a branch of another group, with the branch of its own
/// that is in work and with its start. In the original these are the
/// variables of one more call of `compile_regex()` on the stack.
#[derive(Clone, Copy, Default)]
struct Nested {
    regex: Regex,
    branch: Branch,
    start: GroupStart,
}

/// Why `compile_branch()` stops before the end of its branch.
enum Stop {
    /// An item starts a group, whose contents come next.
    Group(GroupStart),
    /// (*ACCEPT), which the caller compiles.
    Accept,
}

/// The count of groups in one array of the list of the open groups. 32
/// arrays have room for 256 groups, which is more than the default limit
/// on nesting lets open.
const OPEN_ARRAY: usize = 8;

/// The groups that are open, the innermost on top. Each one but the top
/// one waits for the group inside it.
type Open<'o, M> = Levels<'o, Nested, M, OPEN_ARRAY>;

/// The state of `compile_branch()` that its parts share.
#[derive(Clone, Copy, Default)]
pub(super) struct Branch {
    pub options: u32,
    pub xoptions: u32,
    /// The pattern is in UTF mode.
    pub utf: bool,
    /// Character types follow Unicode.
    pub ucp: bool,
    /// The index in the code at which the branch starts.
    pub orig_code: usize,
    /// The end of the code in the first run, which a quantifier of zero
    /// does not take back.
    pub last_code: usize,
    /// The index in the code at which the next item goes.
    pub code: usize,
    /// The index in the parsed pattern.
    pub pptr: usize,
    /// The branch must match at least one character.
    pub nonempty: bool,
    /// The code units of the branch so far.
    pub cu: CodeUnits,
    /// The code units to go back to when the item before is repeated zero
    /// times.
    pub zero: CodeUnits,
    /// `REQ_CASELESS` when matching is caseless.
    pub req_caseopt: u32,
    /// The item matches at least one character.
    pub matched_char: bool,
    /// Caseless matching is on for one character only.
    pub reset_caseful: bool,
    /// The first code unit of the branch came from the last group.
    pub groupsetfirstcu: bool,
    /// The offset in the pattern of the last item that has one, for the
    /// messages. Some items leave the one of an item before them.
    pub offset: usize,
    /// The length of the last group, for the first run.
    pub length_prevgroup: usize,
    /// The index in the code of the last item that is no quantifier.
    pub previous: Option<usize>,
    /// The item before the current one matches at least one character.
    pub previous_matched_char: bool,
    /// What the last group gave back. It is 1 for a group that must match
    /// a character and -1 for one that may match an empty string.
    pub group_return: i32,
    /// The branch has (*ACCEPT), after which nothing has to match.
    pub had_accept: bool,
}

pub(super) struct Generator<'a, 'b, U: CodeUnit = u8, M: Memory = Heap> {
    pub cb: &'b mut CompileBlock<'a, U>,
    /// The blocks that the first run asks the caller for, one for each
    /// class with ranges of characters and for each list of groups after a
    /// call. The second run meets them in the same order and gives each
    /// one back. `first_data` of the original. The blocks are taken from
    /// here while a class is compiled from one of them.
    pub data: Option<&'b mut M::Chain<u32>>,
    /// The memory functions of the caller.
    pub memory: &'b M,
    /// The code. In the first run it is the workspace, in the second one
    /// the place of the code in the block of the pattern.
    pub code: &'b mut [U],
    /// The table of names in the block of the pattern, which the second
    /// run reads.
    pub name_table: &'b [U],
    /// The place of the lists of characters in the block of the pattern,
    /// with the padding before them. The second run fills it from the end.
    pub char_lists: &'b mut [U],
    /// The first run, which finds the length of the code.
    pub lengthrun: bool,
    /// The map of the characters below 256 of the class that is being
    /// compiled.
    pub classbits: [u8; 32],
    /// A run wrote past its room, where the original would write past its
    /// workspace or its block. Such a write is left out. The first run ends
    /// with ERR52 then and the second one with ERR23.
    pub overflow: bool,
}

/// The opcodes of the verbs, in the order of their codes in a parsed
/// pattern from `META_MARK` on. `verbops` of the original.
const VERBOPS: [u8; 11] = [
    OP_MARK,
    OP_ACCEPT,
    OP_FAIL,
    OP_COMMIT,
    OP_COMMIT_ARG,
    OP_PRUNE,
    OP_PRUNE_ARG,
    OP_SKIP,
    OP_SKIP_ARG,
    OP_THEN,
    OP_THEN_ARG,
];

/// A caseless back reference follows the restriction of caseless matching.
const REFI_FLAG_CASELESS_RESTRICT: u8 = 0x1;
/// A caseless back reference follows the Turkish rules.
const REFI_FLAG_TURKISH_CASING: u8 = 0x2;

/// Whether a code of a parsed pattern is a quantifier.
fn is_quantifier(meta: u32) -> bool {
    (META_FIRST_QUANTIFIER..=META_LAST_QUANTIFIER).contains(&meta)
}

impl<'a, 'b, U: CodeUnit, M: Memory> Generator<'a, 'b, U, M> {
    /// A generator for a run that writes its code to `code`. The first
    /// run has no table of names and no place for lists of characters.
    /// `data` has the blocks of the first run.
    pub(super) fn new(
        cb: &'b mut CompileBlock<'a, U>,
        code: &'b mut [U],
        lengthrun: bool,
        data: &'b mut M::Chain<u32>,
        memory: &'b M,
    ) -> Self {
        Generator {
            cb,
            data: Some(data),
            memory,
            code,
            name_table: &[],
            char_lists: &mut [],
            lengthrun,
            classbits: [0; 32],
            overflow: false,
        }
    }
    /// The element of the parsed pattern at an index. Past the end it is
    /// the code that ends a parsed pattern.
    pub(super) fn at(&self, index: usize) -> u32 {
        parsed_at(self.cb.parsed_pattern, index)
    }

    /// Writes a code unit. The first run keeps inside its workspace by
    /// checks between the items, and the second run has the room that the
    /// first one counted. A write past the room is an error of the
    /// compiler itself, which `overflow` notes.
    pub(super) fn put(&mut self, index: usize, value: impl Into<u32>) {
        match self.code.get_mut(index) {
            Some(unit) => *unit = U::from_u32(value.into()),
            None => self.overflow = true,
        }
    }

    /// Reads a code unit. Past the end it is zero.
    pub(super) fn unit(&self, index: usize) -> U {
        self.code.get(index).copied().unwrap_or_default()
    }

    /// Reads an opcode or another value below 256 in the code. Past the end
    /// it is zero.
    pub(super) fn get(&self, index: usize) -> u8 {
        reader::op(self.code, index)
    }

    /// Writes a number of `count` code units, the high part first. In 16 and
    /// 32 bits the number has one code unit.
    fn put_number(&mut self, index: usize, value: u32, count: usize) {
        if count == 1 {
            self.put(index, value);
            return;
        }
        for i in 0..count {
            let shift = 8 * (count - 1 - i);
            self.put(index + i, (value >> shift) & 0xff);
        }
    }

    /// Writes a link, `PUT`.
    pub(super) fn put_link(&mut self, index: usize, value: u32) {
        self.put_number(index, value, U::LINK_SIZE);
    }

    /// Writes a value of `IMM2_SIZE` code units, `PUT2`.
    pub(super) fn put_imm2(&mut self, index: usize, value: u32) {
        self.put_number(index, value, U::IMM2_SIZE);
    }

    /// Reads a link, `GET`.
    pub(super) fn get_link(&self, index: usize) -> u32 {
        reader::link(self.code, index) as u32
    }

    /// Reads a value of `IMM2_SIZE` code units, `GET2`.
    pub(super) fn get_imm2(&self, index: usize) -> u32 {
        reader::imm2(self.code, index)
    }

    /// Compiles a group of branches, `compile_regex()` of the original.
    ///
    /// `codeptr` is the index of the opcode that starts the group, which
    /// is in place already. `pptrptr` is the index after the start of the
    /// group in the parsed pattern. Both are left after the group, the
    /// second one at its closing or at the end of the pattern. `skipunits`
    /// is the count of code units that follow the link of the start.
    ///
    /// In the first run the length of the group is added to `lengthptr`.
    /// Returns whether the group must match at least one character, and
    /// its code units.
    ///
    /// In the original `compile_branch()` calls this function for a group
    /// inside the branch, as deep as the pattern nests. Here the groups
    /// that are open are on a list of their own, whose first levels are
    /// arrays on the stack for the depth that the parser found. A pattern
    /// that nests deeper than the arrays go takes memory for the list from
    /// the caller and no more stack of the thread. The order of the work
    /// is the one of the original, and so is the depth that the guard of
    /// the caller sees.
    ///
    /// The outermost group starts at the start of the code and of the
    /// parsed pattern. `length` is the length that the first run counts
    /// before it.
    pub(super) fn compile_regex(
        &mut self,
        options: u32,
        xoptions: u32,
        length: usize,
    ) -> Result<Compiled, i32> {
        self.check_stack()?;
        let mut regex = self.open_regex(options, xoptions, 0, 0, 0);
        regex.caller_length = length;
        let branch = self.open_branch(&mut regex);
        let outermost = Nested {
            regex,
            branch,
            start: GroupStart::default(),
        };
        let levels = usize::from(self.cb.nest_max) + 2;
        let memory = self.memory;
        with_levels(levels, memory, |open: &mut Open<'_, M>| {
            self.compile_groups(outermost, open)
        })
    }

    /// The loop of `compile_regex()` over the outermost group and the
    /// groups inside it. The group in work is the one on top of `open`.
    fn compile_groups(
        &mut self,
        outermost: Nested,
        open: &mut Open<'_, M>,
    ) -> Result<Compiled, i32> {
        // Without memory for the list the error is the one that
        // `pcre2_compile()` has for its other memory.
        if open.push(outermost).is_err() {
            self.cb.erroroffset = 0;
            return Err(ERR21);
        }
        loop {
            let Some(top) = open.last_mut() else {
                return Err(ERR89);
            };
            let (regex, b) = (&mut top.regex, &mut top.branch);

            match self.compile_branch(regex, b)? {
                // An item of the branch starts a group. The call of
                // `compile_regex()` in `GROUP_PROCESS`.
                Some(Stop::Group(start)) => {
                    let (options, xoptions, code, pptr) = (b.options, b.xoptions, b.code, b.pptr);
                    self.check_stack()?;
                    let mut regex = self.open_regex(options, xoptions, code, pptr, start.skipunits);
                    let branch = self.open_branch(&mut regex);
                    let inner = Nested {
                        regex,
                        branch,
                        start,
                    };
                    if open.push(inner).is_err() {
                        self.cb.erroroffset = 0;
                        return Err(ERR21);
                    }
                    continue;
                }
                Some(Stop::Accept) => {
                    self.accept(open);
                    continue;
                }
                None => {}
            }

            // The branch ended.
            let Some((nonempty, cu)) = self.close_branch(regex, b)? else {
                *b = self.open_branch(regex);
                continue;
            };

            // The group ended. What `compile_regex()` gives to its caller.
            let (tempcode, pptr, length) = (regex.code, regex.pptr, regex.caller_length);
            let start = top.start;
            open.pop();
            let Some(outer) = open.last_mut() else {
                return Ok(Compiled {
                    nonempty,
                    cu,
                    code_end: tempcode,
                    length,
                });
            };

            // The branch around the group goes on after it.
            let b = &mut outer.branch;
            b.pptr = pptr;
            b.length_prevgroup = length;
            let lengthptr = &mut outer.regex.length;
            self.close_group(b, &start, tempcode, nonempty, cu, lengthptr)?;
            b.pptr += 1;
        }
    }

    /// Compiles (*ACCEPT) in the branch of the group on top of `open`. It
    /// closes the capture groups that are open at its level of assertions.
    /// In an assertion it ends the assertion only. After it there is no
    /// first code unit. The branch goes on after it.
    #[inline(never)]
    fn accept(&mut self, open: &mut Open<'_, M>) {
        let Some(top) = open.last_mut() else {
            return;
        };
        let (mut b, mut length) = (top.branch, top.regex.length);
        self.cb.had_accept = true;
        b.had_accept = true;
        let depth = self.cb.assert_depth;
        // The open capture groups, the innermost first. `open_capitem` of
        // the original.
        let captures = (0..open.len())
            .rev()
            .filter_map(|at| open.get(at))
            .map(|nested| &nested.regex)
            .filter(|group| group.is_capture)
            .take_while(|group| group.capture_assert_depth >= depth);
        for group in captures {
            // Many nested groups could fill the workspace, so the first run
            // only counts. The original counts the opcode in bytes,
            // `CU2BYTES(1) + IMM2_SIZE`.
            if self.lengthrun {
                length += U::WIDTH as usize / 8 + U::IMM2_SIZE;
            } else {
                self.emit(&mut b, OP_CLOSE);
                self.emit_imm2(&mut b, group.capture);
            }
        }
        let op = if depth > 0 {
            OP_ASSERT_ACCEPT
        } else {
            OP_ACCEPT
        };
        self.emit(&mut b, op);
        if b.cu.firstcuflags == REQ_UNSET {
            b.cu.firstcuflags = REQ_NONE;
        }
        b.pptr += 1;
        if let Some(top) = open.last_mut() {
            (top.branch, top.regex.length) = (b, length);
        }
    }

    /// Calls the guard of the caller, which can stop a pattern that nests
    /// too deeply for its stack. The start of `compile_regex()`.
    fn check_stack(&mut self) -> Result<(), i32> {
        if let Some(guard) = self.cb.stack_guard {
            if guard(u32::from(self.cb.parens_depth)) {
                self.cb.erroroffset = 0;
                return Err(ERR33);
            }
        }
        Ok(())
    }

    /// Starts a group of branches, the part of `compile_regex()` before
    /// its loop. `start_bracket` is the index of the opcode that starts
    /// the group and `pptr` the index after the start of the group in the
    /// parsed pattern. The length of the caller starts at zero.
    fn open_regex(
        &mut self,
        options: u32,
        xoptions: u32,
        start_bracket: usize,
        mut pptr: usize,
        skipunits: usize,
    ) -> Regex {
        // A lookbehind has the lengths of its first branch at its start.
        let opcode = self.get(start_bracket);
        let lookbehind =
            opcode == OP_ASSERTBACK || opcode == OP_ASSERTBACK_NOT || opcode == OP_ASSERTBACK_NA;
        let mut lookbehindlength = 0;
        let mut lookbehindminlength = 0;
        if lookbehind {
            lookbehindlength = meta_data(self.at(pptr.wrapping_sub(1)));
            lookbehindminlength = self.at(pptr);
            pptr += SIZEOFFSET;
        }

        // A capture group is noted as open while its contents are compiled.
        let is_capture = opcode == OP_CBRA;
        let capture = if is_capture {
            self.get_imm2(start_bracket + 1 + U::LINK_SIZE)
        } else {
            0
        };

        // A link of zero marks the group as still open.
        self.put_link(start_bracket + 1, 0);

        Regex {
            options,
            xoptions,
            start_bracket,
            skipunits,
            code: start_bracket + 1 + U::LINK_SIZE + skipunits,
            last_branch: start_bracket,
            pptr,
            nonempty: true,
            cu: CodeUnits::UNSET,
            // The start and the end of the group.
            length: 2 + 2 * U::LINK_SIZE + skipunits,
            caller_length: 0,
            lookbehind,
            lookbehindlength,
            lookbehindminlength,
            is_capture,
            capture,
            capture_assert_depth: self.cb.assert_depth,
        }
    }

    /// Starts the next branch of a group, the start of the loop of
    /// `compile_regex()` and of `compile_branch()`.
    // Inlined, because a call for each branch costs as much as the work.
    #[inline(always)]
    fn open_branch(&mut self, regex: &mut Regex) -> Branch {
        // A lookbehind steps back first. When all its branches have a
        // fixed length, or this one has, the step has one length.
        if regex.lookbehind && regex.lookbehindlength > 0 {
            if regex.lookbehindminlength == super::lookbehind::LOOKBEHIND_MAX as u32
                || regex.lookbehindminlength == regex.lookbehindlength
            {
                self.put(regex.code, OP_REVERSE);
                self.put_imm2(regex.code + 1, regex.lookbehindlength);
                regex.code += 1 + U::IMM2_SIZE;
                regex.length += 1 + U::IMM2_SIZE;
            } else {
                self.put(regex.code, OP_VREVERSE);
                self.put_imm2(regex.code + 1, regex.lookbehindminlength);
                self.put_imm2(regex.code + 1 + U::IMM2_SIZE, regex.lookbehindlength);
                regex.code += 1 + 2 * U::IMM2_SIZE;
                regex.length += 1 + 2 * U::IMM2_SIZE;
            }
        }

        Branch {
            options: regex.options,
            xoptions: regex.xoptions,
            // UTF and UCP cannot change inside a pattern.
            utf: regex.options & PCRE2_UTF != 0,
            ucp: regex.options & PCRE2_UCP != 0,
            orig_code: regex.code,
            last_code: regex.code,
            code: regex.code,
            pptr: regex.pptr,
            nonempty: false,
            cu: CodeUnits::UNSET,
            zero: CodeUnits::UNSET,
            // The mark for a code unit that is matched caselessly.
            req_caseopt: if regex.options & PCRE2_CASELESS != 0 {
                REQ_CASELESS
            } else {
                0
            },
            matched_char: false,
            reset_caseful: false,
            groupsetfirstcu: false,
            offset: 0,
            length_prevgroup: 0,
            previous: None,
            previous_matched_char: false,
            group_return: 0,
            had_accept: false,
        }
    }

    /// Ends a branch of a group, the part of the loop of `compile_regex()`
    /// after `compile_branch()`. Another branch may follow. At the end of
    /// the group the length of the group is added to the length of the
    /// caller in the first run, and what `compile_regex()` returns is
    /// given back.
    fn close_branch(
        &mut self,
        regex: &mut Regex,
        b: &Branch,
    ) -> Result<Option<(bool, CodeUnits)>, i32> {
        // If a branch can match an empty string, so can the group.
        if !b.nonempty {
            regex.nonempty = false;
        }

        if !self.lengthrun {
            if self.get(regex.last_branch) != OP_ALT {
                // The first branch gives the code units of the group.
                regex.cu = b.cu;
            } else {
                // A later branch must agree with the ones before it.
                let cu = &mut regex.cu;
                let mut branch = b.cu;

                // A first code unit that differs is dropped. It becomes
                // the required one when there was none.
                if cu.firstcuflags != branch.firstcuflags || cu.firstcu != branch.firstcu {
                    if cu.firstcuflags < REQ_NONE && cu.reqcuflags >= REQ_NONE {
                        cu.reqcu = cu.firstcu;
                        cu.reqcuflags = cu.firstcuflags;
                    }
                    cu.firstcuflags = REQ_NONE;
                }

                // Without a first code unit of the group, the one of
                // the branch becomes its required one when it has none.
                if cu.firstcuflags >= REQ_NONE
                    && branch.firstcuflags < REQ_NONE
                    && branch.reqcuflags >= REQ_NONE
                {
                    branch.reqcu = branch.firstcu;
                    branch.reqcuflags = branch.firstcuflags;
                }

                // The required code units must be the same.
                if (cu.reqcuflags & !REQ_VARY) != (branch.reqcuflags & !REQ_VARY)
                    || cu.reqcu != branch.reqcu
                {
                    cu.reqcuflags = REQ_NONE;
                } else {
                    cu.reqcu = branch.reqcu;
                    cu.reqcuflags |= branch.reqcuflags;
                }
            }
        }

        // The end of the group or of the pattern.
        if meta_code(self.at(regex.pptr)) != META_ALT {
            // The links of the branches point backwards while the group
            // is open. Now each one gets the distance to the next
            // branch, and the start gets the distance to the first
            // alternative or to the end.
            if !self.lengthrun {
                let mut last_branch = regex.last_branch;
                let mut branch_length = (regex.code - last_branch) as u32;
                loop {
                    let prev_length = self.get_link(last_branch + 1);
                    self.put_link(last_branch + 1, branch_length);
                    branch_length = prev_length;
                    last_branch = last_branch.saturating_sub(branch_length as usize);
                    if branch_length == 0 {
                        break;
                    }
                }
            }

            // The closing has the length of the whole group.
            self.put(regex.code, OP_KET);
            self.put_link(regex.code + 1, (regex.code - regex.start_bracket) as u32);
            regex.code += 1 + U::LINK_SIZE;

            if self.lengthrun {
                let most = max_pattern_size::<U>();
                if regex.caller_length > most || most - regex.caller_length < regex.length {
                    return Err(ERR20);
                }
                regex.caller_length += regex.length;
            }
            return Ok(Some((regex.nonempty, regex.cu)));
        }

        // Another branch follows.
        if self.lengthrun {
            // Each branch is compiled as if it were the only one.
            regex.code = regex.start_bracket + 1 + U::LINK_SIZE + regex.skipunits;
            regex.length += 1 + U::LINK_SIZE;
            let most = max_pattern_size::<U>();
            if regex.caller_length > most || most - regex.caller_length < regex.length {
                self.cb.erroroffset = 0;
                return Err(ERR20);
            }
            regex.caller_length += regex.length;
            regex.length = 0;
        } else {
            // The link points back to the branch before.
            self.put(regex.code, OP_ALT);
            self.put_link(regex.code + 1, (regex.code - regex.last_branch) as u32);
            regex.last_branch = regex.code;
            regex.code += 1 + U::LINK_SIZE;
        }

        // The length of the next branch of a lookbehind.
        regex.lookbehindlength = meta_data(self.at(regex.pptr));
        regex.pptr += 1;
        Ok(None)
    }

    /// Compiles the items of a branch, `compile_branch()` of the original.
    ///
    /// At an item that starts a group the start of the group is written
    /// and given back. The caller compiles the contents of the group and
    /// ends it, and then comes back for the items after it. At the end of
    /// the branch nothing is given back.
    ///
    /// At the end of the branch the places in the code and in the parsed
    /// pattern go to the group, with the options that an item of the
    /// branch changed, because they stay for the following branches.
    ///
    /// In the first run the length of the items is added to the length of
    /// the group. At (*ACCEPT) the caller compiles it and comes back for
    /// the items after it, as it needs the groups that are open.
    // Inlined into its one caller. A call for each branch, and one more
    // after each group inside it, makes a pattern with groups compile a
    // tenth slower.
    #[inline(always)]
    fn compile_branch(&mut self, regex: &mut Regex, b: &mut Branch) -> Result<Option<Stop>, i32> {
        let (utf, ucp) = (b.utf, b.ucp);
        let lengthptr = &mut regex.length;

        loop {
            let item = self.at(b.pptr);
            let meta = meta_code(item);
            let meta_arg = meta_data(item);

            // A write past the room of the code leaves code that makes no
            // sense, so the run stops here.
            if self.overflow {
                self.cb.erroroffset = 0;
                return Err(if self.lengthrun { ERR52 } else { ERR23 });
            }

            // In the first run the length of the item before is counted
            // here, unless a quantifier follows it.
            if self.lengthrun {
                if b.code >= compile_work_size(U::LINK_SIZE) {
                    self.cb.erroroffset = 0;
                    return Err(ERR52);
                }
                if b.code > compile_work_size(U::LINK_SIZE) - WORK_SIZE_SAFETY_MARGIN {
                    self.cb.erroroffset = 0;
                    return Err(ERR86);
                }

                // A quantifier of zero can take an item away again. The
                // room for it was needed all the same, so the length never
                // goes down.
                if b.code < b.last_code {
                    b.code = b.last_code;
                }

                if !is_quantifier(meta) {
                    let used = b.code - b.orig_code;
                    if *lengthptr > OFLOW_MAX || OFLOW_MAX - *lengthptr < used {
                        self.cb.erroroffset = 0;
                        return Err(ERR20);
                    }
                    *lengthptr += used;
                    if *lengthptr > max_pattern_size::<U>() {
                        self.cb.erroroffset = 0;
                        return Err(ERR20);
                    }
                    b.code = b.orig_code;
                }
                b.last_code = b.code;
            }

            // An item that is no quantifier may be repeated by the next
            // one, so its start is remembered.
            if !is_quantifier(meta) {
                b.previous = Some(b.code);
                if b.matched_char && !b.had_accept {
                    b.nonempty = true;
                }
            }
            b.previous_matched_char = b.matched_char;
            b.matched_char = false;

            match meta {
                // The branch ends at the end of the pattern, at | or at ).
                META_END | META_ALT | META_KET => {
                    regex.options = b.options;
                    regex.xoptions = b.xoptions;
                    regex.code = b.code;
                    regex.pptr = b.pptr;
                    return Ok(None);
                }

                // In multiline mode a circumflex stops a following
                // character from being the first code unit.
                META_CIRCUMFLEX => {
                    if b.options & PCRE2_MULTILINE != 0 {
                        if b.cu.firstcuflags == REQ_UNSET {
                            b.cu.firstcuflags = REQ_NONE;
                            b.zero.firstcuflags = REQ_NONE;
                        }
                        self.emit(b, OP_CIRCM);
                    } else {
                        self.emit(b, OP_CIRC);
                    }
                }

                META_DOLLAR => {
                    let op = if b.options & PCRE2_MULTILINE != 0 {
                        OP_DOLLM
                    } else {
                        OP_DOLL
                    };
                    self.emit(b, op);
                }

                // After a dot at the start there is no first code unit,
                // whatever repeat follows. The required one stays.
                META_DOT => {
                    b.matched_char = true;
                    if b.cu.firstcuflags == REQ_UNSET {
                        b.cu.firstcuflags = REQ_NONE;
                    }
                    b.zero = b.cu;
                    let op = if b.options & PCRE2_DOTALL != 0 {
                        OP_ALLANY
                    } else {
                        OP_ANY
                    };
                    self.emit(b, op);
                }

                // An empty class matches nothing, and it has no opcode of
                // its own. The negated empty class matches any character.
                META_CLASS_EMPTY | META_CLASS_EMPTY_NOT => {
                    b.matched_char = true;
                    if meta == META_CLASS_EMPTY_NOT {
                        self.emit(b, OP_ALLANY);
                    } else {
                        self.emit_empty_class(b);
                    }
                    if b.cu.firstcuflags == REQ_UNSET {
                        b.cu.firstcuflags = REQ_NONE;
                    }
                    b.zero.firstcu = b.cu.firstcu;
                    b.zero.firstcuflags = b.cu.firstcuflags;
                }

                // A change of options, which stays for the rest of the
                // group.
                META_OPTIONS => {
                    b.options = self.at(b.pptr + 1);
                    b.xoptions = self.at(b.pptr + 2);
                    b.pptr += 2;
                    b.req_caseopt = if b.options & PCRE2_CASELESS != 0 {
                        REQ_CASELESS
                    } else {
                        0
                    };
                }

                META_ESCAPE => self.escape(b, meta_arg as i32, utf)?,

                META_CLASS | META_CLASS_NOT => self.class(b, item, utf, ucp, lengthptr)?,

                // A capture group has its number after the link.
                META_CAPTURE => {
                    self.put_imm2(b.code + 1 + U::LINK_SIZE, meta_arg);
                    return Ok(Some(Stop::Group(self.open_group(
                        b,
                        OP_CBRA,
                        U::IMM2_SIZE,
                        true,
                    ))));
                }
                META_NOCAPTURE => {
                    return Ok(Some(Stop::Group(self.open_group(b, OP_BRA, 0, true))))
                }
                META_ATOMIC => return Ok(Some(Stop::Group(self.open_group(b, OP_ONCE, 0, true)))),
                META_SCRIPT_RUN => {
                    return Ok(Some(Stop::Group(self.open_group(
                        b,
                        OP_SCRIPT_RUN,
                        0,
                        true,
                    ))))
                }

                META_LOOKAHEAD => return Ok(Some(Stop::Group(self.open_assertion(b, OP_ASSERT)))),
                META_LOOKAHEAD_NA => {
                    return Ok(Some(Stop::Group(self.open_assertion(b, OP_ASSERT_NA))))
                }
                META_LOOKBEHIND => {
                    return Ok(Some(Stop::Group(self.open_assertion(b, OP_ASSERTBACK))))
                }
                META_LOOKBEHINDNOT => {
                    return Ok(Some(Stop::Group(self.open_assertion(b, OP_ASSERTBACK_NOT))))
                }
                META_LOOKBEHIND_NA => {
                    return Ok(Some(Stop::Group(self.open_assertion(b, OP_ASSERTBACK_NA))))
                }
                META_SCS => return Ok(Some(Stop::Group(self.open_assertion(b, OP_ASSERT_SCS)))),

                // (?!) is compiled like (*FAIL), unless it has a
                // quantifier. Perl allows that for all assertions.
                META_LOOKAHEADNOT => {
                    if self.at(b.pptr + 1) == META_KET && !is_quantifier(self.at(b.pptr + 2)) {
                        self.emit(b, OP_FAIL);
                        b.pptr += 1;
                    } else {
                        return Ok(Some(Stop::Group(self.open_assertion(b, OP_ASSERT_NOT))));
                    }
                }

                // The conditions of conditional groups. What a condition
                // tests stands after the link of the group.
                META_COND_RNUMBER | META_COND_NAME | META_COND_RNAME => {
                    let skipunits = self.named_condition(b, meta, meta_arg)?;
                    return Ok(Some(Stop::Group(
                        self.open_group(b, OP_COND, skipunits, true),
                    )));
                }

                // The condition of a DEFINE group is always false. Its
                // contents may never be run, so they do not tell whether
                // the branch matches a character.
                META_COND_DEFINE => {
                    b.offset = self.offset_after(b.pptr);
                    b.pptr += SIZEOFFSET;
                    self.put(b.code + 1 + U::LINK_SIZE, OP_DEFINE);
                    return Ok(Some(Stop::Group(self.open_group(b, OP_COND, 1, false))));
                }

                // The test whether a group is set.
                META_COND_NUMBER => {
                    b.offset = self.offset_after(b.pptr);
                    b.pptr += SIZEOFFSET + 1;
                    let groupnumber = self.at(b.pptr);
                    if groupnumber > self.cb.bracount {
                        self.cb.erroroffset = b.offset;
                        return Err(ERR15);
                    }
                    self.cb.top_backref = self.cb.top_backref.max(groupnumber);

                    // For the message about too many branches the offset is
                    // the one of the parenthesis.
                    b.offset = b.offset.wrapping_sub(2);
                    self.put(b.code + 1 + U::LINK_SIZE, OP_CREF);
                    self.put_imm2(b.code + 2 + U::LINK_SIZE, groupnumber);
                    return Ok(Some(Stop::Group(self.open_group(
                        b,
                        OP_COND,
                        1 + U::IMM2_SIZE,
                        true,
                    ))));
                }

                // The test of the version is decided here.
                META_COND_VERSION => {
                    let (major, minor) = (self.at(b.pptr + 2), self.at(b.pptr + 3));
                    let holds = if self.at(b.pptr + 1) > 0 {
                        crate::PCRE2_MAJOR > major
                            || (crate::PCRE2_MAJOR == major && crate::PCRE2_MINOR >= minor)
                    } else {
                        crate::PCRE2_MAJOR == major && crate::PCRE2_MINOR == minor
                    };
                    self.put(
                        b.code + 1 + U::LINK_SIZE,
                        if holds { OP_TRUE } else { OP_FALSE },
                    );
                    b.pptr += 3;
                    return Ok(Some(Stop::Group(self.open_group(b, OP_COND, 1, true))));
                }

                // The condition is an assertion, which is the first item
                // of the group. A callout may stand before it.
                META_COND_ASSERT => {
                    return Ok(Some(Stop::Group(self.open_group(b, OP_COND, 0, true))))
                }

                // A literal that is as big as the codes of a parsed
                // pattern.
                META_BIGVALUE => {
                    b.pptr += 1;
                    let c = self.at(b.pptr);
                    self.normal_char(b, c, utf, ucp);
                }

                // (*ACCEPT) closes the capture groups that are open at its
                // level of assertions. In an assertion it ends the
                // assertion only. After it there is no first code unit.
                META_ACCEPT => return Ok(Some(Stop::Accept)),

                // The verbs without a name.
                META_PRUNE | META_SKIP | META_COMMIT | META_FAIL | META_THEN => {
                    match meta {
                        META_PRUNE | META_SKIP => self.cb.had_pruneorskip = true,
                        META_THEN => self.cb.external_flags |= PCRE2_HASTHEN,
                        _ => {}
                    }
                    self.emit(b, VERBOPS[((meta - META_MARK) >> 16) as usize]);
                }

                // The verbs with a name. The name follows the opcode with
                // its length in code units before it and a zero after it.
                // The first run only counts the name, which could fill the
                // workspace.
                META_THEN_ARG | META_PRUNE_ARG | META_SKIP_ARG | META_MARK | META_COMMIT_ARG => {
                    match meta {
                        META_PRUNE_ARG | META_SKIP_ARG => self.cb.had_pruneorskip = true,
                        META_THEN_ARG => self.cb.external_flags |= PCRE2_HASTHEN,
                        _ => {}
                    }
                    self.emit(b, VERBOPS[((meta - META_MARK) >> 16) as usize]);
                    b.pptr += 1;
                    let verbarglen = self.at(b.pptr);
                    let lengthindex = b.code;
                    b.code += 1;
                    let mut verbculen = 0;
                    for _ in 0..verbarglen {
                        b.pptr += 1;
                        let c = self.at(b.pptr);
                        let mut mcbuffer = [U::default(); 6];
                        let mclength = if utf {
                            ord2utf(c, &mut mcbuffer)
                        } else {
                            mcbuffer[0] = U::from_u32(c);
                            1
                        };
                        if self.lengthrun {
                            *lengthptr += mclength;
                        } else {
                            for &unit in &mcbuffer[..mclength] {
                                self.emit(b, unit.to_u32());
                            }
                            verbculen += mclength;
                        }
                    }
                    self.put(lengthindex, verbculen as u32);
                    self.emit(b, 0u8);
                }

                // A callout with a number has the offset of the next item
                // in the pattern and the length of that item.
                META_CALLOUT_NUMBER => {
                    self.put(b.code, OP_CALLOUT);
                    self.put_link(b.code + 1, self.at(b.pptr + 1));
                    self.put_link(b.code + 1 + U::LINK_SIZE, self.at(b.pptr + 2));
                    self.put(b.code + 1 + 2 * U::LINK_SIZE, self.at(b.pptr + 3) as u8);
                    b.pptr += 3;
                    b.code += U::OP_LENGTHS[usize::from(OP_CALLOUT)];
                }

                // A callout with a string. The first run only counts. The
                // count has both delimiters and takes doubled delimiters
                // twice, which is more than the code needs.
                META_CALLOUT_STRING => {
                    if self.lengthrun {
                        // A string can be longer than the length can tell.
                        let length = *lengthptr as u64
                            + u64::from(self.at(b.pptr + 3))
                            + (1 + 4 * U::LINK_SIZE) as u64;
                        if length > OFLOW_MAX as u64 {
                            self.cb.erroroffset = 0;
                            return Err(ERR20);
                        }
                        *lengthptr = length as usize;
                        b.pptr += 3 + SIZEOFFSET;
                    } else {
                        self.callout_string(b);
                    }
                }

                // A back reference by number. The offset of a reference to
                // a group below 10 is kept apart.
                META_BACKREF => {
                    if meta_arg < 10 {
                        b.offset = self.cb.small_ref_offset[meta_arg as usize];
                    } else {
                        b.offset = self.offset_after(b.pptr);
                        b.pptr += SIZEOFFSET;
                    }
                    if meta_arg > self.cb.bracount {
                        self.cb.erroroffset = b.offset;
                        return Err(ERR15);
                    }
                    self.single_reference(b, meta_arg);
                }

                // A back reference or a call by name.
                META_BACKREF_BYNAME | META_RECURSE_BYNAME => {
                    self.named_reference(b, meta, lengthptr)?;
                }

                // A call of a group by number.
                META_RECURSE => {
                    b.offset = self.offset_after(b.pptr);
                    b.pptr += SIZEOFFSET;
                    if meta_arg > self.cb.bracount {
                        self.cb.erroroffset = b.offset;
                        return Err(ERR15);
                    }
                    self.numerical_recursion(b, meta_arg, lengthptr)?;
                }

                // The quantifiers. The parser sorted out their kinds.
                META_MINMAX | META_MINMAX_PLUS | META_MINMAX_QUERY => {
                    let (min, max) = (self.at(b.pptr + 1), self.at(b.pptr + 2));
                    b.pptr += 2;
                    self.repeat(b, meta, min, max, utf, lengthptr)?;
                }
                META_ASTERISK | META_ASTERISK_PLUS | META_ASTERISK_QUERY => {
                    self.repeat(b, meta, 0, REPEAT_UNLIMITED, utf, lengthptr)?;
                }
                META_PLUS | META_PLUS_PLUS | META_PLUS_QUERY => {
                    self.repeat(b, meta, 1, REPEAT_UNLIMITED, utf, lengthptr)?;
                }
                META_QUERY | META_QUERY_PLUS | META_QUERY_QUERY => {
                    self.repeat(b, meta, 0, 1, utf, lengthptr)?;
                }

                // The list of groups at the start of a scan of a substring.
                META_OFFSET => {
                    if self.lengthrun {
                        b.pptr = self.parse_scan_substr_args(b.pptr, lengthptr)?;
                    } else {
                        self.scan_substr_list(b)?;
                    }
                }

                // The parser writes no other meta code.
                _ if meta >= META_END => return Err(ERR89),

                // A literal character.
                _ => self.normal_char(b, item, utf, ucp),
            }

            b.pptr += 1;
        }
    }

    /// Writes a callout with a string in the second run. The string goes
    /// into the code with its opening delimiter, so that the caller of the
    /// callout can see it, and with a zero at its end. A doubled delimiter
    /// inside becomes one.
    fn callout_string(&mut self, b: &mut Branch) {
        let start = b.code;
        let mut out = start + 1 + 4 * U::LINK_SIZE;
        let mut length = self.at(b.pptr + 3);
        self.put(start, OP_CALLOUT_STR);
        self.put_link(start + 1, self.at(b.pptr + 1));
        self.put_link(start + 1 + U::LINK_SIZE, self.at(b.pptr + 2));
        b.pptr += 3;
        b.offset = self.offset_after(b.pptr);
        b.pptr += SIZEOFFSET;

        let pattern = self.cb.upattern;
        let unit = |index: usize| reader::unit(pattern, index);
        let mut pp = b.offset;
        let opening = unit(pp);
        pp += 1;
        self.put(out, opening);
        out += 1;
        let delimiter = if opening == u32::from(b'{') {
            u32::from(b'}')
        } else {
            opening
        };

        // The offset of the string after its delimiter.
        self.put_link(start + 1 + 3 * U::LINK_SIZE, (b.offset + 1) as u32);

        // The length has both delimiters. The opening one is done, and the
        // closing one is not copied.
        length = length.saturating_sub(1);
        while length > 1 {
            if unit(pp) == delimiter && unit(pp + 1) == delimiter {
                self.put(out, delimiter);
                pp += 2;
                length -= 1;
            } else {
                self.put(out, unit(pp));
                pp += 1;
            }
            out += 1;
            length = length.saturating_sub(1);
        }
        self.put(out, 0u8);
        out += 1;

        // The length of the whole item.
        self.put_link(start + 1 + 2 * U::LINK_SIZE, (out - start) as u32);
        b.code = out;
    }

    /// The flags of a caseless back reference.
    fn refi_flags(b: &Branch) -> u8 {
        let mut flags = 0;
        if b.xoptions & PCRE2_EXTRA_CASELESS_RESTRICT != 0 {
            flags |= REFI_FLAG_CASELESS_RESTRICT;
        }
        if b.xoptions & PCRE2_EXTRA_TURKISH_CASING != 0 {
            flags |= REFI_FLAG_TURKISH_CASING;
        }
        flags
    }

    /// `find_dupname_details` for the name of an entry of the list of groups
    /// with names.
    fn dupname_details_of(&mut self, group: usize) -> Option<(usize, usize)> {
        let pattern = self.cb.upattern;
        let ng = self.cb.named_groups.get(group)?;
        let name = pattern.get(ng.name..ng.name + usize::from(ng.length))?;
        find_dupname_details(self.cb, self.name_table, name)
    }

    /// Notes a group that a back reference refers to.
    fn note_backref(&mut self, number: u32) {
        self.cb.backref_map |= if number < 32 { 1 << number } else { 1 };
        self.cb.top_backref = self.cb.top_backref.max(number);
    }

    /// Writes the list of groups at the start of a scan of a substring in
    /// the second run, as `OP_CREF` for a group and `OP_DNCREF` for a name
    /// with duplicates. The first run left a zero for a group that is in
    /// the list already. The index in the parsed pattern is left at the
    /// last element of the list. The case `META_OFFSET` of
    /// `compile_branch()` in the original.
    fn scan_substr_list(&mut self, b: &mut Branch) -> Result<(), i32> {
        loop {
            match meta_code(self.at(b.pptr)) {
                META_OFFSET => b.pptr += 1 + SIZEOFFSET,
                META_CAPTURE_NAME => {
                    let group = self.at(b.pptr + 1) as usize;
                    let Some((index, count)) = self.dupname_details_of(group) else {
                        return Err(ERR53);
                    };
                    b.pptr += 2;
                    self.put(b.code, OP_DNCREF);
                    self.put_imm2(b.code + 1, index as u32);
                    self.put_imm2(b.code + 1 + U::IMM2_SIZE, count as u32);
                    b.code += 1 + 2 * U::IMM2_SIZE;
                }
                META_CAPTURE_NUMBER => {
                    let number = self.at(b.pptr + 1);
                    b.pptr += 2;
                    if number != 0 {
                        self.put(b.code, OP_CREF);
                        self.put_imm2(b.code + 1, number);
                        b.code += 1 + U::IMM2_SIZE;
                    }
                }
                _ => break,
            }
        }
        b.pptr -= 1;
        Ok(())
    }

    /// Writes a back reference to one group, `HANDLE_SINGLE_REFERENCE` of
    /// the original. After a back reference at the start there is no first
    /// code unit. Otherwise (?=(\w+))\1: would take the colon as one.
    fn single_reference(&mut self, b: &mut Branch, number: u32) {
        if b.cu.firstcuflags == REQ_UNSET {
            b.cu.firstcuflags = REQ_NONE;
            b.zero.firstcuflags = REQ_NONE;
        }
        let caseless = b.options & PCRE2_CASELESS != 0;
        self.emit(b, if caseless { OP_REFI } else { OP_REF });
        self.emit_imm2(b, number);
        if caseless {
            self.emit(b, Self::refi_flags(b));
        }
        self.note_backref(number);
    }

    /// Handles a back reference or a call by name. The index in the parsed
    /// pattern is left at the last element of the item.
    ///
    /// A call goes to the first group with the name. A reference to a name
    /// with duplicates has an opcode of its own, with the index of the
    /// first entry of the name in the table of names and the count of its
    /// entries. The table is there in the second run only.
    fn named_reference(
        &mut self,
        b: &mut Branch,
        meta: u32,
        lengthptr: &mut usize,
    ) -> Result<(), i32> {
        let length = self.at(b.pptr + 1) as usize;
        b.offset = self.offset_after(b.pptr + 1);
        b.pptr += 1 + SIZEOFFSET;
        let offset = b.offset;
        let pattern = self.cb.upattern;
        let name = pattern.get(offset..offset.saturating_add(length));
        let found = name
            .and_then(|name| find_named_group(pattern, self.cb.named_groups, name))
            .copied();
        let (Some(name), Some(ng)) = (name, found) else {
            self.cb.erroroffset = offset;
            return Err(ERR15);
        };

        if meta == META_RECURSE_BYNAME {
            return self.numerical_recursion(b, ng.number, lengthptr);
        }

        self.note_backref(ng.number);
        if ng.hash_dup & NAMED_GROUP_IS_DUPNAME == 0 {
            self.single_reference(b, ng.number);
            return Ok(());
        }

        let (mut index, mut count) = (0, 0);
        if !self.lengthrun {
            let Some(found) = find_dupname_details(self.cb, self.name_table, name) else {
                self.cb.erroroffset = offset;
                return Err(ERR53);
            };
            (index, count) = found;
        }

        if b.cu.firstcuflags == REQ_UNSET {
            b.cu.firstcuflags = REQ_NONE;
        }
        let caseless = b.options & PCRE2_CASELESS != 0;
        self.emit(b, if caseless { OP_DNREFI } else { OP_DNREF });
        self.emit_imm2(b, index as u32);
        self.emit_imm2(b, count as u32);
        if caseless {
            self.emit(b, Self::refi_flags(b));
        }
        Ok(())
    }

    /// Writes a call of a group, `HANDLE_NUMERICAL_RECURSION` of the
    /// original. The call has the number of the group. After the second
    /// run the numbers are replaced by the offsets of the groups, which
    /// are not known before, because groups are copied and moved. After a
    /// call at the start there is no first code unit.
    ///
    /// A list of groups after the call names the groups whose captures the
    /// call gives back. It becomes a row of `OP_CREF` after `OP_RECURSE`.
    /// The first run works the list out in a block of the caller and
    /// counts its length. The second run writes the list from the block
    /// and gives the block back, as the original does with its compile
    /// data.
    fn numerical_recursion(
        &mut self,
        b: &mut Branch,
        number: u32,
        lengthptr: &mut usize,
    ) -> Result<(), i32> {
        self.put(b.code, OP_RECURSE);
        self.put_link(b.code + 1, number);
        b.code += 1 + U::LINK_SIZE;

        // A quantifier needs the length of the call in the first run.
        b.length_prevgroup = 1 + U::LINK_SIZE;

        let next = meta_code(self.at(b.pptr + 1));
        if next == META_OFFSET || next == META_CAPTURE_NAME || next == META_CAPTURE_NUMBER {
            let data = self.data.take().ok_or(ERR53)?;
            let args = if self.lengthrun {
                self.parse_recurse_args(b.pptr, b.offset, data)
            } else {
                self.write_recurse_args(b, data)
            };
            self.data = Some(data);
            let (count, skip_size) = args?;
            if self.lengthrun {
                *lengthptr += count * (1 + U::IMM2_SIZE);
            }
            b.length_prevgroup += count * (1 + U::IMM2_SIZE);
            b.pptr += skip_size;
        }

        b.groupsetfirstcu = false;
        self.cb.had_recurse = true;
        if number == 0 {
            self.cb.had_whole_pattern_recurse = true;
        }
        if b.cu.firstcuflags == REQ_UNSET {
            b.cu.firstcuflags = REQ_NONE;
        }
        b.zero.firstcu = b.cu.firstcu;
        b.zero.firstcuflags = b.cu.firstcuflags;
        Ok(())
    }

    /// The offset into the pattern that is stored after an element of
    /// the parsed pattern.
    pub(super) fn offset_after(&self, index: usize) -> usize {
        parsed_offset_after(self.cb.parsed_pattern, index)
    }

    /// Changes an element of the parsed pattern.
    pub(super) fn set_parsed(&mut self, index: usize, value: u32) {
        if let Some(element) = self.cb.parsed_pattern.get_mut(index) {
            *element = value;
        }
    }

    /// Handles the condition of a group that tests a name. Returns the
    /// count of code units that the condition takes after the link of the
    /// group. The index in the parsed pattern is left at the last element
    /// of the condition.
    ///
    /// The name of a group tests whether the group is set, `R&name`
    /// whether the group is being called. R with digits is a test for a
    /// call of a group by number, unless a group has that name.
    ///
    /// The first run looks the name up and leaves what it finds in the
    /// parsed pattern for the second run. That is the number of the group,
    /// or for a name with duplicates the index of its entry in the list of
    /// names and a mark in the item.
    fn named_condition(&mut self, b: &mut Branch, meta: u32, meta_arg: u32) -> Result<usize, i32> {
        if !self.lengthrun {
            let data = self.at(b.pptr + 1);
            b.pptr += 1 + SIZEOFFSET;
            if meta == META_COND_RNUMBER || meta_arg == 0 {
                let op = if meta == META_COND_NAME {
                    OP_CREF
                } else {
                    OP_RREF
                };
                self.put(b.code + 1 + U::LINK_SIZE, op);
                self.put_imm2(b.code + 2 + U::LINK_SIZE, data);
                return Ok(1 + U::IMM2_SIZE);
            }

            // A name with duplicates. The condition has the index of its
            // first entry in the table of names and the count of entries.
            let Some((index, count)) = self.dupname_details_of(data as usize) else {
                self.cb.erroroffset = b.offset;
                return Err(ERR53);
            };
            let op = if meta == META_COND_RNAME {
                OP_DNRREF
            } else {
                OP_DNCREF
            };
            self.put(b.code + 1 + U::LINK_SIZE, op);
            self.put_imm2(b.code + 2 + U::LINK_SIZE, index as u32);
            self.put_imm2(b.code + 2 + U::LINK_SIZE + U::IMM2_SIZE, count as u32);
            return Ok(1 + 2 * U::IMM2_SIZE);
        }

        let start_pptr = b.pptr;
        let length = self.at(b.pptr + 1) as usize;
        b.offset = self.offset_after(b.pptr + 1);
        b.pptr += 1 + SIZEOFFSET;
        let offset = b.offset;
        let pattern = self.cb.upattern;
        let name = pattern.get(offset..offset.saturating_add(length));
        let found = name
            .and_then(|name| find_named_group(pattern, self.cb.named_groups, name))
            .copied();

        let Some(ng) = found else {
            // Without a group of that name, R with digits is a test for a
            // call by number, and anything else is a bad reference.
            let mut groupnumber: u32 = 0;
            if meta == META_COND_RNUMBER {
                for (i, &digit) in name.unwrap_or_default().iter().enumerate().skip(1) {
                    groupnumber = groupnumber * 10 + digit.to_u32().wrapping_sub(u32::from(b'0'));
                    if groupnumber > MAX_GROUP_NUMBER {
                        self.cb.erroroffset = offset + i;
                        return Err(ERR61);
                    }
                }
            }
            if meta != META_COND_RNUMBER || groupnumber > self.cb.bracount {
                self.cb.erroroffset = offset;
                return Err(ERR15);
            }

            // Zero, which is what (?(R) gives, means a call of any group.
            if groupnumber == 0 {
                groupnumber = RREF_ANY;
            }
            self.set_parsed(start_pptr + 1, groupnumber);
            return Ok(1 + U::IMM2_SIZE);
        };

        // There is a group of that name, so R with digits is a name too.
        let meta = if meta == META_COND_RNUMBER {
            META_COND_NAME
        } else {
            meta
        };
        if ng.hash_dup & NAMED_GROUP_IS_DUPNAME == 0 {
            self.cb.top_backref = self.cb.top_backref.max(ng.number);
            self.set_parsed(start_pptr, meta);
            self.set_parsed(start_pptr + 1, ng.number);
            return Ok(1 + U::IMM2_SIZE);
        }
        let index = self
            .cb
            .named_groups
            .iter()
            .position(|group| *group == ng)
            .unwrap_or(0);
        self.set_parsed(start_pptr, meta | 1);
        self.set_parsed(start_pptr + 1, index as u32);
        Ok(1 + 2 * U::IMM2_SIZE)
    }

    /// Starts an assertion, which counts as open while its contents are
    /// compiled.
    fn open_assertion(&mut self, b: &mut Branch, bravalue: u8) -> GroupStart {
        self.cb.assert_depth = self.cb.assert_depth.saturating_add(1);
        self.open_group(b, bravalue, 0, false)
    }

    /// Starts a group, the part of `GROUP_PROCESS` of the original before
    /// the contents of the group. `bravalue` is the opcode that starts it
    /// and `skipunits` the count of code units that follow its link. The
    /// index in the parsed pattern is at the last element of the start of
    /// the group and is left after it.
    ///
    /// `note_group_empty` is set for the groups whose contents tell
    /// whether the branch matches a character. Assertions and DEFINE
    /// groups do not.
    fn open_group(
        &mut self,
        b: &mut Branch,
        bravalue: u8,
        skipunits: usize,
        note_group_empty: bool,
    ) -> GroupStart {
        self.put(b.code, bravalue);
        b.pptr += 1;
        b.length_prevgroup = 0;

        // The depth is kept for the guard of the caller.
        self.cb.parens_depth = self.cb.parens_depth.wrapping_add(1);
        GroupStart {
            bravalue,
            skipunits,
            note_group_empty,
            tempreqvary: self.cb.req_varyopt,
        }
    }

    /// Ends a group, the part of `GROUP_PROCESS` after the contents of the
    /// group. `tempcode` is the index in the code after the group.
    /// `group_nonempty` tells whether the group must match at least one
    /// character, and `sub` has its code units. The index in the parsed
    /// pattern is at the closing of the group.
    fn close_group(
        &mut self,
        b: &mut Branch,
        group: &GroupStart,
        tempcode: usize,
        group_nonempty: bool,
        mut sub: CodeUnits,
        lengthptr: &mut usize,
    ) -> Result<(), i32> {
        let GroupStart {
            mut bravalue,
            note_group_empty,
            tempreqvary,
            ..
        } = *group;
        self.cb.parens_depth = self.cb.parens_depth.wrapping_sub(1);

        b.group_return = if group_nonempty { 1 } else { -1 };

        // A group that is no condition and must match a character makes
        // the item match one. Conditions are handled below.
        if note_group_empty && bravalue != OP_COND && group_nonempty {
            b.matched_char = true;
        }
        if (OP_ASSERT..=OP_ASSERT_SCS).contains(&bravalue) {
            self.cb.assert_depth = self.cb.assert_depth.saturating_sub(1);
        }

        // A conditional group has two branches at most, and a DEFINE group
        // has one. This is checked in the second run, when the whole group
        // is there.
        if bravalue == OP_COND && !self.lengthrun {
            let mut tc = b.code;
            let mut condcount = 0;
            loop {
                condcount += 1;
                let link = self.get_link(tc + 1) as usize;
                tc += link;
                if link == 0 || self.get(tc) == OP_KET {
                    break;
                }
            }

            if self.get(b.code + U::LINK_SIZE + 1) == OP_DEFINE {
                // A DEFINE group is never run in place. Its condition is
                // false, and the code units of its contents do not count.
                if condcount > 1 {
                    self.cb.erroroffset = b.offset;
                    return Err(ERR54);
                }
                self.put(b.code + U::LINK_SIZE + 1, OP_FALSE);
                bravalue = OP_DEFINE;
            } else {
                if condcount > 2 {
                    self.cb.erroroffset = b.offset;
                    return Err(ERR27);
                }
                // One branch stands for an empty second one, so its code
                // units do not count and it may match nothing.
                if condcount == 1 {
                    sub.firstcuflags = REQ_NONE;
                    sub.reqcuflags = REQ_NONE;
                } else if group_nonempty {
                    b.matched_char = true;
                }
            }
        }

        // In the first run the length of the group is counted, without
        // its start and its end. What stays in the workspace is an empty
        // group, so that a quantifier that copies it needs little room.
        if self.lengthrun {
            let inside = b.length_prevgroup.saturating_sub(2 + 2 * U::LINK_SIZE);
            if OFLOW_MAX.saturating_sub(*lengthptr) < inside {
                return Err(ERR20);
            }
            *lengthptr += inside;
            self.put_link(b.code + 1, (1 + U::LINK_SIZE) as u32);
            self.put(b.code + 1 + U::LINK_SIZE, OP_KET);
            self.put_link(b.code + 2 + U::LINK_SIZE, (1 + U::LINK_SIZE) as u32);
            b.code += 2 + 2 * U::LINK_SIZE;
            return Ok(());
        }

        b.code = tempcode;
        if bravalue == OP_DEFINE {
            return Ok(());
        }

        // The code units of the group go into the ones of the branch. A
        // repeat of zero after the group takes them back.
        b.zero = b.cu;
        b.groupsetfirstcu = false;

        if bravalue >= OP_ONCE {
            // The group is no assertion. Without a first code unit so far,
            // the branch takes the one of the group, or has none when the
            // group has none.
            if b.cu.firstcuflags == REQ_UNSET && sub.firstcuflags != REQ_UNSET {
                if sub.firstcuflags < REQ_NONE {
                    b.cu.firstcu = sub.firstcu;
                    b.cu.firstcuflags = sub.firstcuflags;
                    b.groupsetfirstcu = true;
                } else {
                    b.cu.firstcuflags = REQ_NONE;
                }
                b.zero.firstcuflags = REQ_NONE;
            } else if sub.firstcuflags < REQ_NONE && sub.reqcuflags >= REQ_NONE {
                // With a first code unit already, the one of the group is
                // a required one when the group has no other.
                sub.reqcu = sub.firstcu;
                sub.reqcuflags = sub.firstcuflags | tempreqvary;
            }

            if sub.reqcuflags < REQ_NONE {
                b.cu.reqcu = sub.reqcu;
                b.cu.reqcuflags = sub.reqcuflags;
            }
        } else if (bravalue == OP_ASSERT || bravalue == OP_ASSERT_NA)
            && sub.reqcuflags < REQ_NONE
            && sub.firstcuflags < REQ_NONE
        {
            // A lookahead gives its required code unit when it has a first
            // one as well. Its first one cannot be taken, because the
            // character after the assertion may be the same.
            b.cu.reqcu = sub.reqcu;
            b.cu.reqcuflags = sub.reqcuflags;
        }
        Ok(())
    }

    /// Adds a code unit to the code of a branch.
    pub(super) fn emit(&mut self, b: &mut Branch, value: impl Into<u32>) {
        self.put(b.code, value);
        b.code += 1;
    }

    /// Adds a value of `IMM2_SIZE` code units to the code of a branch.
    pub(super) fn emit_imm2(&mut self, b: &mut Branch, value: u32) {
        self.put_imm2(b.code, value);
        b.code += U::IMM2_SIZE;
    }

    /// Adds a link to the code of a branch, `PUTINC`.
    pub(super) fn emit_link(&mut self, b: &mut Branch, value: u32) {
        self.put_link(b.code, value);
        b.code += U::LINK_SIZE;
    }

    /// Writes the bitmap of a class, 32 bytes in the code units of the
    /// width. The room is tested once for the whole map, which the
    /// original copies with `memcpy()`.
    pub(super) fn put_map(&mut self, index: usize, bits: &[u8; 32]) {
        if !U::put_class_map(self.code, index, bits) {
            self.overflow = true;
        }
    }

    /// Reads the bitmap of a class that `put_map` wrote.
    pub(super) fn get_map(&self, index: usize) -> [u8; 32] {
        let mut bits = [0; 32];
        let units = self
            .code
            .get(index..index + U::CLASS_MAP_SIZE)
            .unwrap_or_default();
        for (k, byte) in bits.iter_mut().enumerate() {
            *byte = U::byte_of(units, k).unwrap_or(0);
        }
        bits
    }

    /// Copies a part of the code to another place, which may overlap it.
    pub(super) fn copy_code(&mut self, from: usize, to: usize, length: usize) {
        if from.max(to) + length > self.code.len() {
            self.overflow = true;
            return;
        }
        self.code.copy_within(from..from + length, to);
    }

    /// Adds a class that matches nothing.
    fn emit_empty_class(&mut self, b: &mut Branch) {
        self.emit(b, OP_CLASS);
        for _ in 0..U::CLASS_MAP_SIZE {
            self.emit(b, 0u8);
        }
    }

    /// Handles a class. A class of one character is compiled like the
    /// character, or like a negated character. A class of the two cases of
    /// a letter is compiled like the letter in caseless matching. Any
    /// other class becomes a class item.
    fn class(
        &mut self,
        b: &mut Branch,
        item: u32,
        utf: bool,
        ucp: bool,
        lengthptr: &mut usize,
    ) -> Result<(), i32> {
        let meta = meta_code(item);
        b.matched_char = true;

        if item & CLASS_IS_ECLASS != 0 {
            self.compile_class_nested(b.options, b.xoptions, &mut b.pptr, &mut b.code, lengthptr)?;
            Self::class_end(b);
            return Ok(());
        }

        let c = self.at(b.pptr + 1);
        let second = self.at(b.pptr + 2);
        let caseless = b.options & PCRE2_CASELESS != 0;

        if c < META_END && second == META_CLASS_END {
            b.pptr += 2;
            if meta == META_CLASS {
                self.normal_char(b, c, utf, ucp);
                return Ok(());
            }

            // A negated class of one character. After it at the start
            // there is no first code unit, whatever repeat follows.
            b.zero.reqcu = b.cu.reqcu;
            b.zero.reqcuflags = b.cu.reqcuflags;
            if b.cu.firstcuflags == REQ_UNSET {
                b.cu.firstcuflags = REQ_NONE;
            }
            b.zero.firstcu = b.cu.firstcu;
            b.zero.firstcuflags = b.cu.firstcuflags;

            // A character with more than one other case is refused by the
            // set of its cases.
            if (utf || ucp) && caseless {
                let caseset = caseset_of(b.xoptions, c);
                if caseset != 0 {
                    self.emit(b, OP_NOTPROP);
                    self.emit(b, PT_CLIST);
                    self.emit(b, caseset as u8);
                    return Ok(());
                }
            }

            self.emit(b, if caseless { OP_NOTI } else { OP_NOT });
            if utf && c > 127 {
                let mut buffer = [U::default(); 6];
                let length = ord2utf(c, &mut buffer);
                for &unit in &buffer[..length] {
                    self.emit(b, unit.to_u32());
                }
            } else {
                self.emit(b, c);
            }
            return Ok(());
        }

        // A positive class of two characters that are the two cases of one
        // letter. With a restriction of caseless matching a set of cases
        // is ignored when both characters are ASCII. With the Turkish
        // rules the letter i has no such partner.
        if meta == META_CLASS
            && c < META_END
            && second < META_END
            && self.at(b.pptr + 3) == META_CLASS_END
        {
            let turkish = PCRE2_EXTRA_TURKISH_CASING;
            let restrict = PCRE2_EXTRA_CASELESS_RESTRICT;
            if (ucd_caseset(c) == 0 || (b.xoptions & restrict != 0 && c < 128 && second < 128))
                && !(b.xoptions & (turkish | restrict) == turkish && ucd_any_i(c))
            {
                let d = if (utf || ucp) && c > 127 {
                    ucd_othercase(c)
                } else {
                    self.cb
                        .fcc
                        .get(c as usize)
                        .map_or(c, |&other| u32::from(other))
                };
                if c != d && second == d {
                    b.pptr += 3;
                    if !caseless {
                        b.reset_caseful = true;
                        b.options |= PCRE2_CASELESS;
                        b.req_caseopt = REQ_CASELESS;
                    }
                    self.single_char(b, c, utf);
                    return Ok(());
                }
            }
        }

        b.pptr = self.compile_class_not_nested(
            b.options,
            b.xoptions,
            b.pptr + 1,
            &mut b.code,
            meta == META_CLASS_NOT,
            None,
            lengthptr,
        )?;
        Self::class_end(b);
        Ok(())
    }

    /// After a class at the start there is no first code unit, whatever
    /// repeat follows. The required code unit stays after any repeat.
    fn class_end(b: &mut Branch) {
        if b.cu.firstcuflags == REQ_UNSET {
            b.cu.firstcuflags = REQ_NONE;
        }
        b.zero = b.cu;
    }

    /// Handles an escape that is left in the parsed pattern, such as `\d`,
    /// `\b` or `\p`. For most of them the opcode has the value of the
    /// escape.
    fn escape(&mut self, b: &mut Branch, mut escape: i32, utf: bool) -> Result<(), i32> {
        // The escapes that take a character lie between \b and \Z. After
        // one of them at the start there is no first code unit.
        if escape > ESC_b && escape < ESC_Z {
            b.matched_char = true;
            if b.cu.firstcuflags == REQ_UNSET {
                b.cu.firstcuflags = REQ_NONE;
            }
        }

        // What a repeat of zero goes back to.
        b.zero = b.cu;

        if escape == ESC_P || escape == ESC_p {
            b.pptr += 1;
            let data = self.at(b.pptr);
            let ptype = data >> 16;
            let pdata = data & 0xffff;

            // php-pcre: 10.44 keeps \p{Lu}, \p{Ll} and \p{Lt} as they are in
            // caseless matching; 10.45 made each of them any cased letter.

            // \p{Any} is compiled like a dot that matches all, and \P{Any}
            // like an empty class, for the benefit of the anchoring code.
            if ptype == u32::from(PT_ANY) {
                if escape == ESC_P {
                    self.emit_empty_class(b);
                } else {
                    self.emit(b, OP_ALLANY);
                }
            } else {
                self.emit(b, if escape == ESC_p { OP_PROP } else { OP_NOTPROP });
                self.emit(b, ptype as u8);
                self.emit(b, pdata as u8);
            }
            return Ok(());
        }

        // \K is not allowed in a lookaround, as in Perl, unless an option
        // asks for it.
        if self.cb.assert_depth > 0
            && escape == ESC_K
            && b.xoptions & PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK == 0
        {
            return Err(ERR99);
        }

        match escape {
            // Without UTF \C is a dot that matches all, so that it works in
            // lookbehinds and with the other matching function.
            ESC_C => {
                self.cb.external_flags |= PCRE2_HASBKC;
                // In 32 bits a code unit is a character also in UTF mode.
                if !utf || U::WIDTH == 32 {
                    escape = i32::from(OP_ALLANY);
                }
            }

            // \b and \B look at the character before, and \A behaves as if
            // it did. With UCP the boundaries have opcodes of their own,
            // unless words are kept to ASCII.
            ESC_B | ESC_b | ESC_A => {
                if escape != ESC_A
                    && b.options & PCRE2_UCP != 0
                    && b.xoptions & PCRE2_EXTRA_ASCII_BSW == 0
                {
                    escape = i32::from(if escape == ESC_B {
                        OP_NOT_UCP_WORD_BOUNDARY
                    } else {
                        OP_UCP_WORD_BOUNDARY
                    });
                }
                if self.cb.max_lookbehind == 0 {
                    self.cb.max_lookbehind = 1;
                }
            }

            ESC_K => self.cb.external_flags |= PCRE2_HASBSK,

            _ => {}
        }

        self.emit(b, escape as u8);
        Ok(())
    }

    /// Handles a literal character, `NORMAL_CHAR_SET` of the original.
    fn normal_char(&mut self, b: &mut Branch, c: u32, utf: bool, ucp: bool) {
        b.matched_char = true;

        // In caseless UTF or UCP mode a character with more than one other
        // case is matched by the set of its cases. A restriction of
        // caseless matching ignores a set that starts with an ASCII
        // character. The Turkish rules have fixed sets for the letter i.
        if (utf || ucp) && b.options & PCRE2_CASELESS != 0 {
            let caseset = caseset_of(b.xoptions, c);
            if caseset != 0 {
                self.emit(b, OP_PROP);
                self.emit(b, PT_CLIST);
                self.emit(b, caseset as u8);
                if b.cu.firstcuflags == REQ_UNSET {
                    b.cu.firstcuflags = REQ_NONE;
                    b.zero.firstcuflags = REQ_NONE;
                }
                return;
            }
        }

        self.single_char(b, c, utf);
    }

    /// Adds a character that is matched casefully, or caselessly with one
    /// other case at most. `CLASS_CASELESS_CHAR` of the original.
    fn single_char(&mut self, b: &mut Branch, c: u32, utf: bool) {
        // The code units of the character.
        let mut mcbuffer = [U::default(); 6];
        let mclength = if utf {
            ord2utf(c, &mut mcbuffer)
        } else {
            mcbuffer[0] = U::from_u32(c);
            1
        };

        let op = if b.options & PCRE2_CASELESS != 0 {
            OP_CHARI
        } else {
            OP_CHAR
        };
        self.emit(b, op);
        for &unit in &mcbuffer[..mclength] {
            self.emit(b, unit.to_u32());
        }
        let last = mcbuffer[mclength - 1].to_u32();

        // Remember that \r or \n was seen.
        if mcbuffer[0].to_u32() == 0x0d || mcbuffer[0].to_u32() == 0x0a {
            self.cb.external_flags |= PCRE2_HASCRORLF;
        }

        if b.cu.firstcuflags == REQ_UNSET {
            // This character gives the first code unit. A repeat of zero
            // takes it away again.
            b.zero.firstcuflags = REQ_NONE;
            b.zero.reqcu = b.cu.reqcu;
            b.zero.reqcuflags = b.cu.reqcuflags;

            // A character of more than one code unit gives a first code
            // unit only when it is matched casefully.
            if mclength == 1 || b.req_caseopt == 0 {
                b.cu.firstcu = mcbuffer[0].to_u32();
                b.cu.firstcuflags = b.req_caseopt;
                if mclength != 1 {
                    b.cu.reqcu = last;
                    b.cu.reqcuflags = self.cb.req_varyopt;
                }
            } else {
                b.cu.firstcuflags = REQ_NONE;
                b.cu.reqcuflags = REQ_NONE;
            }
        } else {
            // There is a first code unit already. This character gives the
            // required one when it has one code unit or is matched
            // casefully.
            b.zero = b.cu;
            if mclength == 1 || b.req_caseopt == 0 {
                b.cu.reqcu = last;
                b.cu.reqcuflags = b.req_caseopt | self.cb.req_varyopt;
            }
        }

        // Caseless matching that was on for this character only.
        if b.reset_caseful {
            b.options &= !PCRE2_CASELESS;
            b.req_caseopt = 0;
            b.reset_caseful = false;
        }
    }
}

/// The set of the cases of a character that has more than one other
/// case, as an offset into the table of such sets, or zero. A
/// restriction of caseless matching ignores a set that starts with an
/// ASCII character. The Turkish rules have fixed sets for the letter i.
pub(super) fn caseset_of(xoptions: u32, c: u32) -> u32 {
    let turkish = PCRE2_EXTRA_TURKISH_CASING;
    let restrict = PCRE2_EXTRA_CASELESS_RESTRICT;
    if xoptions & (turkish | restrict) == turkish && ucd_any_i(c) {
        return UCD_TURKISH_DOTTED_I_CASESET + if ucd_dotted_i(c) { 0 } else { 3 };
    }
    let caseset = u32::from(ucd_caseset(c));
    if caseset != 0
        && xoptions & restrict != 0
        && UCD_CASELESS_SETS
            .get(caseset as usize)
            .is_some_and(|&first| first < 128)
    {
        return 0;
    }
    caseset
}
