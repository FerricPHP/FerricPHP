//! The lengths of lookbehind assertions. After `parsed_skip()`,
//! `get_grouplength()`, `get_branchlength()`, `set_lookbehind_lengths()`
//! and `check_lookbehinds()` in pcre2_compile.c.
//!
//! After the first pass every branch of a lookbehind gets its greatest
//! length, which goes into the low half of the item that starts the
//! branch. A branch without a limited length is an error.

// The escapes have the names of the original, in which the case of the last
// letter is the case of the escape.
#![allow(non_upper_case_globals)]

use super::cgroup::{find_named_group, NAMED_GROUP_IS_DUPNAME};
use super::errors::*;
use super::escape::{ESC_b, ESC_p, ESC_C, ESC_P, ESC_R, ESC_X, ESC_Z, REPEAT_UNLIMITED};
use super::meta::*;
use super::CompileBlock;
use crate::code_unit::CodeUnit;
use crate::consts::{PCRE2_MATCH_UNSET_BACKREF, PCRE2_UNSET, PCRE2_UTF};
use crate::internal::PCRE2_DUPCAPUSED;
use crate::levels::{on_demand, Below, Handover, Levels, NoMemory};
use crate::memory::Memory;

/// The greatest length of a lookbehind branch, and the mark of a
/// lookbehind whose branches all have a fixed length.
pub(crate) const LOOKBEHIND_MAX: i32 = u16::MAX as i32;

/// The length of the group is known, and it is limited. The original also
/// marks a group without a limited length, which only an error follows, so
/// the port has no such mark.
const GI_SET_FIXED_LENGTH: u32 = 0x8000_0000;
const GI_FIXED_LENGTH_MASK: u32 = 0x0000_ffff;

/// The number of branches that may be measured before a lookbehind counts
/// as too complicated. It limits the stack of waiting functions as well,
/// since each branch inside another adds a few of them.
const LOOP_LIMIT: u32 = 2000;

/// The count of levels in one array of the list of the check. 32 arrays
/// have room for 2048 levels.
const CHECK_ARRAY: usize = 64;

/// The functions that call one another, the innermost on top.
type Frames<'f, M> = Levels<'f, Frame, M, CHECK_ARRAY>;

/// The functions that wait for the one that runs.
type Callers<'c> = Below<'c, Frame, CHECK_ARRAY>;

/// The lengths of a branch or a group, in characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Lengths {
    max: i32,
    min: i32,
}

impl Lengths {
    /// The lengths of something that takes no character.
    const ZERO: Lengths = Lengths { max: 0, min: 0 };
    /// The lengths of a group before its first branch is measured.
    const NO_BRANCH: Lengths = Lengths {
        max: -1,
        min: i32::MAX,
    };
}

/// The variables of `check_lookbehinds()`.
#[derive(Clone, Copy)]
struct Scan {
    pptr: usize,
    nestlevel: i32,
}

/// The variables of `set_lookbehind_lengths()`.
#[derive(Clone, Copy)]
struct Lookbehind {
    /// The index of the lookbehind.
    gbptr: usize,
    /// The item that starts the branch being measured, which is the
    /// lookbehind or an alternation.
    bptr: usize,
    /// The place of the lookbehind in the pattern, for the messages.
    offset: usize,
    maxlength: i32,
    minlength: i32,
    variable: bool,
}

/// The variables of `get_grouplength()`.
#[derive(Clone, Copy)]
struct Group {
    /// The first element after the start of the group.
    pptr: usize,
    /// The number of a capture group, and zero for any other group.
    group: u32,
    /// False for a reference or a call, for which the end of the group
    /// need not be found.
    isinline: bool,
    lengths: Lengths,
}

/// The call in `get_branchlength()` that a branch waits for. It tells
/// where the branch goes on when the call returns.
#[derive(Clone, Copy)]
enum CallSite {
    /// `check_lookbehinds()` for a lookahead.
    Lookahead,
    /// `set_lookbehind_lengths()` for a lookbehind inside the branch.
    Lookbehind,
    /// `get_grouplength()` for a group in place.
    Group,
    /// `get_grouplength()` for the group of a reference or a call.
    Reference,
}

/// The variables of `get_branchlength()`.
#[derive(Clone, Copy)]
struct Branch {
    pptr: usize,
    branchlength: i32,
    branchminlength: i32,
    lastitemlength: u32,
    lastitemminlength: u32,
    /// The call that the branch waits for.
    site: Option<CallSite>,
}

impl Branch {
    /// A call of `get_branchlength()` for the branch whose first element
    /// is at `pptr`.
    fn call(pptr: usize) -> Action {
        Action::Call(Frame::Branch(Branch {
            pptr,
            branchlength: 0,
            branchminlength: 0,
            lastitemlength: 0,
            lastitemminlength: 0,
            site: None,
        }))
    }
}

/// One of the four functions of the original with its variables. In the
/// original they call one another as deep as the pattern nests and as far
/// as its references lead. Here they are on a stack of their own, so the
/// depth takes no more stack of the thread than its lists have.
#[derive(Clone, Copy)]
enum Frame {
    Scan(Scan),
    Lookbehind(Lookbehind),
    Group(Group),
    Branch(Branch),
}

/// The value of the free places of the list of functions.
impl Default for Frame {
    fn default() -> Self {
        Frame::Scan(Scan {
            pptr: 0,
            nestlevel: 0,
        })
    }
}

/// What a function gives back to the one that called it.
#[derive(Clone, Copy)]
struct Returned {
    /// The index in the parsed pattern at which the function stopped.
    end: usize,
    /// The lengths of the branch or the group that it measured.
    lengths: Lengths,
}

/// How a function stops running.
enum Action {
    /// It calls another function and waits for it.
    Call(Frame),
    /// It returns to its caller.
    Return(Returned),
}

struct Checker<'a, 'b, U: CodeUnit> {
    cb: &'b mut CompileBlock<'a, U>,
    /// Two elements for each capture group. The first has the flags and
    /// the greatest length of the group, the second its least length.
    groupinfo: &'b mut [u32],
    /// The count of branches measured so far.
    loopcount: u32,
}

/// Sets the lengths of all lookbehinds of the parsed pattern. On an error
/// its number is returned and `cb.erroroffset` is set. `groupinfo` is the
/// memory of `pcre2_compile()` for the lengths of the groups, zeros with
/// two elements for each capture group and for the whole pattern.
///
/// The functions that call one another are on a list whose first levels
/// are arrays on the stack. The list gets an array when a call needs one,
/// so the stack grows with the depth of the calls as it does in the
/// original. Levels past all arrays take memory of the caller, where the
/// original takes more of its stack.
pub(crate) fn check_lookbehinds<U: CodeUnit, M: Memory>(
    cb: &mut CompileBlock<U>,
    groupinfo: &mut [u32],
    memory: &M,
) -> Result<(), i32> {
    // The original has this error without memory for the lengths.
    if groupinfo.len() < 2 * (cb.bracount as usize + 1) {
        cb.erroroffset = 0;
        return Err(ERR21);
    }
    let mut checker = Checker {
        cb,
        groupinfo,
        loopcount: 0,
    };
    // `check_lookbehinds()` for the whole parsed pattern.
    let mut calls = Handover::start(Frame::Scan(Scan {
        pptr: 0,
        nestlevel: 0,
    }));
    let done = on_demand(memory, &Err(NoMemory), &mut |frames: &mut Frames<'_, M>| {
        checker.run(&mut calls, frames)
    });
    done.unwrap_or_else(|NoMemory| Err(checker.no_memory()))
}

impl<U: CodeUnit> Checker<'_, '_, U> {
    /// The element of the parsed pattern at an index. Past the end it is
    /// the code that ends a parsed pattern.
    fn at(&self, index: usize) -> u32 {
        parsed_at(self.cb.parsed_pattern, index)
    }

    /// The offset into the pattern that is stored after an element.
    fn offset_after(&self, index: usize) -> usize {
        parsed_offset_after(self.cb.parsed_pattern, index)
    }

    /// Runs the functions of the check from where `calls` is. A function
    /// runs until it calls another one or returns, and this loop passes
    /// the call or the result on. The order of the work is the one of the
    /// calls in the original. A call that the list has no room for ends
    /// the loop without memory, and it goes on from the call when the list
    /// has room. The function is not inlined, which keeps its variables
    /// out of the calls that set up the arrays of the list.
    #[inline(never)]
    fn run<M: Memory>(
        &mut self,
        calls: &mut Handover<Frame>,
        frames: &mut Frames<'_, M>,
    ) -> Result<Result<(), i32>, NoMemory> {
        calls.resume(frames)?;
        // The result of the function that returned last. A call that
        // waits for room on the list follows no return.
        let mut returned = None;
        while let Some((frame, callers)) = frames.split_top() {
            let result = returned.take();
            let action = match frame {
                Frame::Scan(scan) => self.check(scan, result),
                Frame::Lookbehind(lookbehind) => self.set_lookbehind_lengths(lookbehind, result),
                Frame::Group(group) => self.get_grouplength(group, result),
                Frame::Branch(branch) => self.get_branchlength(branch, &callers, result),
            };
            match action {
                Ok(Action::Call(called)) => calls.call(called, frames)?,
                Ok(Action::Return(result)) => {
                    frames.pop();
                    returned = Some(result);
                }
                Err(code) => {
                    // The function that failed has no caller to tell.
                    frames.pop();
                    self.fail_callers(frames);
                    return Ok(Err(code));
                }
            }
        }
        Ok(Ok(()))
    }

    /// Passes an error through the functions that wait for a call, from
    /// the innermost one, as their returns do in the original. A lookbehind
    /// gives its place to an error that has no offset yet. A lookbehind
    /// further inside or the error itself may have set one. The marks that
    /// the original sets on the groups on the way are not kept, because
    /// the error ends the compilation.
    fn fail_callers<M: Memory>(&mut self, frames: &mut Frames<'_, M>) {
        while let Some(frame) = frames.pop() {
            if let Frame::Lookbehind(lookbehind) = frame {
                if self.cb.erroroffset == PCRE2_UNSET {
                    self.cb.erroroffset = lookbehind.offset;
                }
            }
        }
    }

    /// The error for a list that cannot grow. It is the error and the
    /// offset that the original has for the memory of this check.
    fn no_memory(&mut self) -> i32 {
        self.cb.erroroffset = 0;
        ERR21
    }

    /// Finds the lengths of a group inside a lookbehind,
    /// `get_grouplength()` of the original. It returns the lengths and the
    /// index of the closing of the group. `branch` is the result of the
    /// branch that was measured last, and nothing at the start.
    ///
    /// The lengths of a capture group are kept, because a group may be
    /// referred to many times. That is no good when two groups can have
    /// one number.
    fn get_grouplength(
        &mut self,
        group: &mut Group,
        branch: Option<Returned>,
    ) -> Result<Action, i32> {
        let gi = 2 * group.group as usize;
        let Some(branch) = branch else {
            if group.group > 0 && self.cb.external_flags & PCRE2_DUPCAPUSED == 0 {
                let groupinfo = self.groupinfo[gi];
                if groupinfo & GI_SET_FIXED_LENGTH != 0 {
                    let mut end = group.pptr;
                    if group.isinline {
                        end = parsed_skip(self.cb.parsed_pattern, end, Skip::Ket).ok_or(ERR90)?;
                    }
                    return Ok(Action::Return(Returned {
                        end,
                        lengths: Lengths {
                            max: (groupinfo & GI_FIXED_LENGTH_MASK) as i32,
                            min: self.groupinfo[gi + 1] as i32,
                        },
                    }));
                }
            }
            // Scan the group, which finds its end as well.
            return Ok(Branch::call(group.pptr));
        };

        group.lengths.max = group.lengths.max.max(branch.lengths.max);
        group.lengths.min = group.lengths.min.min(branch.lengths.min);
        if self.at(branch.end) != META_KET {
            return Ok(Branch::call(branch.end + 1));
        }

        if group.group > 0 {
            self.groupinfo[gi] |= GI_SET_FIXED_LENGTH | group.lengths.max as u32;
            self.groupinfo[gi + 1] = group.lengths.min as u32;
        }
        Ok(Action::Return(Returned {
            end: branch.end,
            lengths: group.lengths,
        }))
    }

    /// Calls `get_grouplength()` for the group that a back reference or a
    /// call refers to. `RECURSE_OR_BACKREF_LENGTH` in `get_branchlength()`
    /// of the original. The index of the branch is at the reference,
    /// `offset` is the place of the reference in the pattern.
    fn call_referenced_group(
        &mut self,
        branch: &mut Branch,
        callers: &Callers<'_>,
        group: u32,
        offset: usize,
    ) -> Result<Action, i32> {
        if group > self.cb.bracount {
            self.cb.erroroffset = offset;
            return Err(ERR15);
        }
        // A call of the whole pattern.
        if group == 0 {
            return Err(ERR25);
        }

        // The search looks at every element, as the original does.
        let mut gptr = 0;
        loop {
            let item = self.at(gptr);
            if item == META_END || item == META_CAPTURE | group {
                break;
            }
            if meta_code(item) == META_BIGVALUE {
                gptr += 1;
            }
            gptr += 1;
        }

        // The search for the end starts inside the group. A reference from
        // inside the group is a recursion, and so is a group that is being
        // measured already through a reference or a call. Those are the
        // groups that wait and are not in place, which the original has in
        // the chain of `parsed_recurse_check` that every function passes on.
        let gptrend = parsed_skip(self.cb.parsed_pattern, gptr + 1, Skip::Ket).ok_or(ERR90)?;
        if branch.pptr > gptr && branch.pptr < gptrend {
            return Err(ERR25);
        }
        let measured =
            |frame: &Frame| matches!(frame, Frame::Group(g) if !g.isinline && g.pptr == gptr + 1);
        if callers.iter().any(measured) {
            return Err(ERR25);
        }

        branch.site = Some(CallSite::Reference);
        Ok(Action::Call(Frame::Group(Group {
            pptr: gptr + 1,
            group,
            isinline: false,
            lengths: Lengths::NO_BRANCH,
        })))
    }

    /// Adds the lengths of an item to its branch and goes to the next
    /// item. The end of the loop of `get_branchlength()` in the original.
    /// The limit is the one for any lookbehind. The smaller limit for a
    /// lookbehind of variable length is checked later.
    fn add_item(branch: &mut Branch, itemlength: u32, itemminlength: u32) -> Result<(), i32> {
        if i32::MAX.wrapping_sub(branch.branchlength) < itemlength as i32 {
            return Err(ERR87);
        }
        branch.branchlength = branch.branchlength.wrapping_add(itemlength as i32);
        if branch.branchlength > LOOKBEHIND_MAX {
            return Err(ERR87);
        }
        branch.branchminlength = branch.branchminlength.wrapping_add(itemminlength as i32);

        // A quantifier that follows repeats this item.
        branch.lastitemlength = itemlength;
        branch.lastitemminlength = itemminlength;
        branch.pptr += 1;
        Ok(())
    }

    /// Finds the lengths of a branch of a lookbehind, `get_branchlength()`
    /// of the original. It returns the lengths and the index of the
    /// alternation or the closing that ends the branch. `called` is the
    /// result of the call that the branch waited for, and nothing at the
    /// start.
    fn get_branchlength(
        &mut self,
        b: &mut Branch,
        callers: &Callers<'_>,
        called: Option<Returned>,
    ) -> Result<Action, i32> {
        match b.site.take().zip(called) {
            // A large pattern can take too long. That happens more with
            // groups that reset the numbers, whose lengths cannot be kept.
            None => {
                let count = self.loopcount;
                self.loopcount += 1;
                if count > LOOP_LIMIT {
                    return Err(ERR35);
                }
            }

            // The item that the call was made for is complete.
            Some((site, called)) => {
                let mut lengths = Lengths::ZERO;
                match site {
                    // The scan ends at the closing of the lookahead. At
                    // the end of the pattern the index stays, as in the
                    // original. Quantifiers after a lookahead are ignored.
                    CallSite::Lookahead => {
                        if meta_code(self.at(called.end)) == META_KET {
                            b.pptr = called.end;
                        }
                        match self.at(b.pptr + 1) {
                            META_ASTERISK | META_ASTERISK_PLUS | META_ASTERISK_QUERY
                            | META_PLUS | META_PLUS_PLUS | META_PLUS_QUERY | META_QUERY
                            | META_QUERY_PLUS | META_QUERY_QUERY => b.pptr += 1,
                            META_MINMAX | META_MINMAX_PLUS | META_MINMAX_QUERY => b.pptr += 3,
                            _ => {}
                        }
                    }
                    CallSite::Lookbehind => b.pptr = called.end,
                    CallSite::Group => {
                        b.pptr = called.end;
                        lengths = called.lengths;
                    }
                    // The index stays at the reference.
                    CallSite::Reference => lengths = called.lengths,
                }
                Self::add_item(b, lengths.max as u32, lengths.min as u32)?;
            }
        }

        loop {
            let mut group = 0;
            let mut itemlength: u32 = 0;
            let mut itemminlength: u32 = 0;
            let item = self.at(b.pptr);
            let meta = meta_code(item);

            // What a quantifier repeats, when the item is one.
            let mut repeat = None;
            // The item is a group to measure, which starts at the index.
            let mut is_group = false;

            if item < META_END {
                itemlength = 1;
                itemminlength = 1;
            } else {
                match meta {
                    META_KET | META_ALT => break,

                    // (*ACCEPT) and (*FAIL) end the branch. Its real end is
                    // still to find.
                    META_ACCEPT | META_FAIL => {
                        b.pptr =
                            parsed_skip(self.cb.parsed_pattern, b.pptr, Skip::Alt).ok_or(ERR90)?;
                        break;
                    }

                    META_MARK | META_COMMIT_ARG | META_PRUNE_ARG | META_SKIP_ARG
                    | META_THEN_ARG => b.pptr += self.at(b.pptr + 1) as usize + 1,

                    META_CIRCUMFLEX | META_COMMIT | META_DOLLAR | META_PRUNE | META_SKIP
                    | META_THEN => {}

                    META_OPTIONS => b.pptr += 2,

                    META_BIGVALUE => {
                        itemlength = 1;
                        itemminlength = 1;
                        b.pptr += 1;
                    }

                    META_CLASS | META_CLASS_NOT => {
                        itemlength = 1;
                        itemminlength = 1;
                        b.pptr = parsed_skip(self.cb.parsed_pattern, b.pptr, Skip::Class)
                            .ok_or(ERR90)?;
                    }

                    META_CLASS_EMPTY_NOT | META_DOT => {
                        itemlength = 1;
                        itemminlength = 1;
                    }

                    META_CALLOUT_NUMBER => b.pptr += 3,
                    META_CALLOUT_STRING => b.pptr += 3 + SIZEOFFSET,

                    // Only some escapes take a character. \R takes one or
                    // two. \X takes an unknown number, and \C takes a part
                    // of a character in UTF mode.
                    META_ESCAPE => {
                        let escape = meta_data(item) as i32;
                        if escape == ESC_X {
                            return Err(ERR25);
                        }
                        if escape == ESC_R {
                            itemminlength = 1;
                            itemlength = 2;
                        } else if escape > ESC_b && escape < ESC_Z {
                            // In UTF-32 \C is one character.
                            if U::WIDTH != 32
                                && self.cb.external_options & PCRE2_UTF != 0
                                && escape == ESC_C
                            {
                                return Err(ERR36);
                            }
                            itemlength = 1;
                            itemminlength = 1;
                            if escape == ESC_p || escape == ESC_P {
                                b.pptr += 1;
                            }
                        }
                    }

                    // A lookahead adds no length, but it may contain
                    // lookbehinds.
                    META_LOOKAHEAD | META_LOOKAHEADNOT | META_LOOKAHEAD_NA | META_SCS => {
                        b.site = Some(CallSite::Lookahead);
                        return Ok(Action::Call(Frame::Scan(Scan {
                            pptr: b.pptr + 1,
                            nestlevel: 0,
                        })));
                    }

                    // A lookbehind inside adds no length either. Its own
                    // lengths are set, which leaves the index at its
                    // closing.
                    META_LOOKBEHIND | META_LOOKBEHINDNOT | META_LOOKBEHIND_NA => {
                        b.site = Some(CallSite::Lookbehind);
                        return Ok(self.call_lookbehind(b.pptr));
                    }

                    // References and calls by name. The list of names tells
                    // the number of the first group with the name, and
                    // whether the name has duplicates.
                    META_BACKREF_BYNAME | META_RECURSE_BYNAME => {
                        if meta == META_BACKREF_BYNAME
                            && self.cb.external_options & PCRE2_MATCH_UNSET_BACKREF != 0
                        {
                            return Err(ERR25);
                        }
                        b.pptr += 1;
                        let length = self.at(b.pptr) as usize;
                        let offset = self.offset_after(b.pptr);
                        b.pptr += SIZEOFFSET;

                        let name = self.cb.upattern.get(offset..offset.saturating_add(length));
                        let found = name
                            .and_then(|name| {
                                find_named_group(self.cb.upattern, self.cb.named_groups, name)
                            })
                            .map(|ng| (ng.number, ng.hash_dup & NAMED_GROUP_IS_DUPNAME != 0));
                        let Some((number, is_dupname)) = found else {
                            self.cb.erroroffset = offset;
                            return Err(ERR15);
                        };

                        // A call is measured like one by number. So is a
                        // reference when one group only can have the name.
                        if meta != META_RECURSE_BYNAME
                            && (is_dupname || self.cb.external_flags & PCRE2_DUPCAPUSED != 0)
                        {
                            return Err(ERR25);
                        }
                        return self.call_referenced_group(b, callers, number, offset);
                    }

                    // A reference by number has a length when one group
                    // only can have the number. The offsets of references
                    // to the groups below 10 are kept apart.
                    META_BACKREF | META_RECURSE => {
                        if meta == META_BACKREF
                            && (self.cb.external_options & PCRE2_MATCH_UNSET_BACKREF != 0
                                || self.cb.external_flags & PCRE2_DUPCAPUSED != 0)
                        {
                            return Err(ERR25);
                        }
                        let number = meta_data(item);
                        let offset = if meta == META_BACKREF && number < 10 {
                            self.cb.small_ref_offset[number as usize]
                        } else {
                            let offset = self.offset_after(b.pptr);
                            b.pptr += SIZEOFFSET;
                            offset
                        };
                        return self.call_referenced_group(b, callers, number, offset);
                    }

                    // A DEFINE group is never run in place, so it adds no
                    // length.
                    META_COND_DEFINE => {
                        b.pptr = parsed_skip(self.cb.parsed_pattern, b.pptr + 1, Skip::Ket)
                            .ok_or(ERR90)?;
                    }

                    // The other groups. The index goes past the data of
                    // the start of the group.
                    META_COND_NAME | META_COND_NUMBER | META_COND_RNAME | META_COND_RNUMBER => {
                        b.pptr += 2 + SIZEOFFSET;
                        is_group = true;
                    }
                    META_COND_ASSERT => {
                        b.pptr += 1;
                        is_group = true;
                    }
                    META_COND_VERSION => {
                        b.pptr += 4;
                        is_group = true;
                    }
                    META_CAPTURE => {
                        group = meta_data(item);
                        b.pptr += 1;
                        is_group = true;
                    }
                    META_ATOMIC | META_NOCAPTURE | META_SCRIPT_RUN => {
                        b.pptr += 1;
                        is_group = true;
                    }

                    META_QUERY | META_QUERY_PLUS | META_QUERY_QUERY => repeat = Some((0, 1)),
                    META_MINMAX | META_MINMAX_PLUS | META_MINMAX_QUERY => {
                        repeat = Some((self.at(b.pptr + 1), self.at(b.pptr + 2)));
                        b.pptr += 2;
                    }

                    // Any other item means that the branch has no limited
                    // length.
                    _ => return Err(ERR25),
                }
            }

            if is_group {
                b.site = Some(CallSite::Group);
                return Ok(Action::Call(Frame::Group(Group {
                    pptr: b.pptr,
                    group,
                    isinline: true,
                    lengths: Lengths::NO_BRANCH,
                })));
            }

            // A repeat with a limit is fine. The item before is counted
            // once already. A repeat of zero takes its length away again.
            if let Some((min, max)) = repeat {
                if max == REPEAT_UNLIMITED {
                    return Err(ERR25);
                }
                if b.lastitemlength != 0
                    && max != 0
                    && (i32::MAX - b.branchlength) as u32 / b.lastitemlength < max - 1
                {
                    return Err(ERR87);
                }
                if min == 0 {
                    b.branchminlength = b.branchminlength.wrapping_sub(b.lastitemminlength as i32);
                } else {
                    itemminlength = (min - 1).wrapping_mul(b.lastitemminlength);
                }
                if max == 0 {
                    b.branchlength = b.branchlength.wrapping_sub(b.lastitemlength as i32);
                } else {
                    itemlength = (max - 1).wrapping_mul(b.lastitemlength);
                }
            }

            Self::add_item(b, itemlength, itemminlength)?;
        }

        Ok(Action::Return(Returned {
            end: b.pptr,
            lengths: Lengths {
                max: b.branchlength,
                min: b.branchminlength,
            },
        }))
    }

    /// A call of `set_lookbehind_lengths()` for the lookbehind at `pptr`.
    fn call_lookbehind(&self, pptr: usize) -> Action {
        Action::Call(Frame::Lookbehind(Lookbehind {
            gbptr: pptr,
            bptr: pptr,
            offset: self.offset_after(pptr),
            maxlength: 0,
            minlength: i32::MAX,
            variable: false,
        }))
    }

    /// Sets the lengths in the branches of a lookbehind,
    /// `set_lookbehind_lengths()` of the original. It returns the index of
    /// the closing of the lookbehind. `branch` is the result of the branch
    /// that was measured last, and nothing at the start.
    ///
    /// Each branch gets its greatest length. The least length of all
    /// branches takes the place of the first half of the offset after the
    /// lookbehind, when the branches vary in length. Otherwise the mark of
    /// a fixed length goes there.
    fn set_lookbehind_lengths(
        &mut self,
        lookbehind: &mut Lookbehind,
        branch: Option<Returned>,
    ) -> Result<Action, i32> {
        let Some(branch) = branch else {
            // The first branch starts after the offset.
            return Ok(Branch::call(lookbehind.gbptr + SIZEOFFSET + 1));
        };

        let Lengths { max, min } = branch.lengths;
        if max != min {
            lookbehind.variable = true;
        }
        lookbehind.minlength = lookbehind.minlength.min(min);
        lookbehind.maxlength = lookbehind.maxlength.max(max);
        self.cb.max_lookbehind = self.cb.max_lookbehind.max(max);
        if let Some(start) = self.cb.parsed_pattern.get_mut(lookbehind.bptr) {
            *start |= max as u32;
        }
        lookbehind.bptr = branch.end;
        if meta_code(self.at(lookbehind.bptr)) == META_ALT {
            return Ok(Branch::call(lookbehind.bptr + 1));
        }

        let marker = if lookbehind.variable {
            lookbehind.minlength as u32
        } else {
            LOOKBEHIND_MAX as u32
        };
        if let Some(element) = self.cb.parsed_pattern.get_mut(lookbehind.gbptr + 1) {
            *element = marker;
        }
        if lookbehind.variable && lookbehind.maxlength as u32 > self.cb.max_varlookbehind {
            self.cb.erroroffset = lookbehind.offset;
            return Err(ERR100);
        }
        Ok(Action::Return(Returned {
            end: lookbehind.bptr,
            lengths: Lengths::ZERO,
        }))
    }

    /// Scans a parsed pattern for lookbehinds and sets their lengths,
    /// `check_lookbehinds()` of the original. From the start of a
    /// lookahead the scan ends at the closing of the lookahead, whose
    /// index is returned. `lookbehind` is the result of the lookbehind
    /// that was found last, and nothing at the start.
    fn check(&mut self, scan: &mut Scan, lookbehind: Option<Returned>) -> Result<Action, i32> {
        match lookbehind {
            // The lookbehind left the index at its closing.
            Some(lookbehind) => scan.pptr = lookbehind.end + 1,
            None => self.cb.erroroffset = PCRE2_UNSET,
        }

        loop {
            let item = self.at(scan.pptr);
            if item == META_END {
                break;
            }
            if item > META_END {
                match meta_code(item) {
                    META_ESCAPE => {
                        let escape = meta_data(item) as i32;
                        if escape == ESC_P || escape == ESC_p {
                            scan.pptr += 1;
                        }
                    }

                    META_KET => {
                        scan.nestlevel -= 1;
                        if scan.nestlevel < 0 {
                            break;
                        }
                    }

                    META_ATOMIC | META_CAPTURE | META_COND_ASSERT | META_SCS | META_LOOKAHEAD
                    | META_LOOKAHEADNOT | META_LOOKAHEAD_NA | META_NOCAPTURE | META_SCRIPT_RUN => {
                        scan.nestlevel += 1
                    }

                    META_ACCEPT | META_ALT | META_ASTERISK | META_ASTERISK_PLUS
                    | META_ASTERISK_QUERY | META_BACKREF | META_CIRCUMFLEX | META_CLASS
                    | META_CLASS_EMPTY | META_CLASS_EMPTY_NOT | META_CLASS_END | META_CLASS_NOT
                    | META_COMMIT | META_DOLLAR | META_DOT | META_ECLASS_AND | META_ECLASS_NOT
                    | META_ECLASS_OR | META_ECLASS_SUB | META_ECLASS_XOR | META_FAIL
                    | META_PLUS | META_PLUS_PLUS | META_PLUS_QUERY | META_PRUNE | META_QUERY
                    | META_QUERY_PLUS | META_QUERY_QUERY | META_RANGE_ESCAPED
                    | META_RANGE_LITERAL | META_SKIP | META_THEN => {}

                    META_OFFSET | META_RECURSE => scan.pptr += SIZEOFFSET,

                    META_BACKREF_BYNAME | META_RECURSE_BYNAME => scan.pptr += 1 + SIZEOFFSET,

                    META_COND_DEFINE => {
                        scan.pptr += SIZEOFFSET;
                        scan.nestlevel += 1;
                    }

                    META_COND_NAME | META_COND_NUMBER | META_COND_RNAME | META_COND_RNUMBER => {
                        scan.pptr += 1 + SIZEOFFSET;
                        scan.nestlevel += 1;
                    }

                    META_COND_VERSION => {
                        scan.pptr += 3;
                        scan.nestlevel += 1;
                    }

                    META_CALLOUT_STRING => scan.pptr += 3 + SIZEOFFSET,

                    META_BIGVALUE | META_POSIX | META_POSIX_NEG | META_CAPTURE_NAME
                    | META_CAPTURE_NUMBER => scan.pptr += 1,

                    META_MINMAX | META_MINMAX_QUERY | META_MINMAX_PLUS | META_OPTIONS => {
                        scan.pptr += 2
                    }

                    META_CALLOUT_NUMBER => scan.pptr += 3,

                    META_MARK | META_COMMIT_ARG | META_PRUNE_ARG | META_SKIP_ARG
                    | META_THEN_ARG => scan.pptr += 1 + self.at(scan.pptr + 1) as usize,

                    // The scan goes on after the closing of the lookbehind.
                    META_LOOKBEHIND | META_LOOKBEHINDNOT | META_LOOKBEHIND_NA => {
                        return Ok(self.call_lookbehind(scan.pptr));
                    }

                    // An unknown code. The offset is a safe one.
                    _ => {
                        self.cb.erroroffset = 0;
                        return Err(ERR70);
                    }
                }
            }
            scan.pptr += 1;
        }

        Ok(Action::Return(Returned {
            end: scan.pptr,
            lengths: Lengths::ZERO,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use super::*;
    use crate::consts::*;

    const KET: u32 = META_KET;
    const FIXED: u32 = LOOKBEHIND_MAX as u32;
    const D: u32 = b'd' as u32;

    /// Parses a pattern and sets the lengths of its lookbehinds. Returns
    /// the compile block, or the error with its offset.
    fn checked_block(pattern: &[u8], options: u32) -> Result<CompileBlock<'_>, (i32, usize)> {
        let mut cb = block(pattern, LF);
        cb.external_options = options;
        parse_regex(0, options, 0, &mut cb).map_err(|code| (code, cb.erroroffset))?;
        assert!(cb.has_lookbehind, "the pattern has no lookbehind");
        check(&mut cb).map_err(|code| (code, cb.erroroffset))?;
        Ok(cb)
    }

    /// Sets the lengths of the lookbehinds with memory of the test for the
    /// lengths of the groups.
    fn check(cb: &mut CompileBlock<'_>) -> Result<(), i32> {
        let mut groupinfo = vec![0; 2 * (cb.bracount as usize + 1)];
        check_lookbehinds(cb, &mut groupinfo, &crate::memory::Heap)
    }

    /// The parsed pattern with the lengths of its lookbehinds, without the
    /// final `META_END`.
    fn checked_with(pattern: &[u8], options: u32) -> Result<Vec<u32>, (i32, usize)> {
        let mut parsed = checked_block(pattern, options)?.parsed_pattern.to_vec();
        assert_eq!(parsed.pop(), Some(META_END));
        Ok(parsed)
    }

    fn checked(pattern: &[u8]) -> Result<Vec<u32>, (i32, usize)> {
        checked_with(pattern, 0)
    }

    /// The lengths of the first lookbehind of a pattern, which must stand
    /// at its start. They are the greatest length of the first branch and
    /// the least length of all branches, or `FIXED`.
    fn lengths(pattern: &[u8]) -> Result<(u32, u32), (i32, usize)> {
        let parsed = checked(pattern)?;
        assert_eq!(meta_code(parsed[0]), META_LOOKBEHIND);
        Ok((meta_data(parsed[0]), parsed[1]))
    }

    /// The length of the longest lookbehind of a pattern.
    fn max_lookbehind(pattern: &[u8]) -> i32 {
        checked_block(pattern, 0).unwrap().max_lookbehind
    }

    #[test]
    fn branch_of_a_lookbehind_gets_its_length() {
        assert_eq!(
            checked(b"(?<=abc)d"),
            Ok(vec![META_LOOKBEHIND | 3, FIXED, 0, A, B, C, KET, D])
        );
        assert_eq!(
            checked(b"d(?<!ab)"),
            Ok(vec![D, META_LOOKBEHINDNOT | 2, FIXED, 1, A, B, KET])
        );
        assert_eq!(
            checked(b"(?<*a)"),
            Ok(vec![META_LOOKBEHIND_NA | 1, FIXED, 0, A, KET])
        );
        assert_eq!(checked(b"(?<=)"), Ok(vec![META_LOOKBEHIND, FIXED, 0, KET]));
    }

    #[test]
    fn every_branch_has_a_length_of_its_own() {
        // Branches of different fixed lengths make no variable lookbehind.
        assert_eq!(
            checked(b"(?<=ab|c|)"),
            Ok(vec![
                META_LOOKBEHIND | 2,
                FIXED,
                0,
                A,
                B,
                META_ALT | 1,
                C,
                META_ALT,
                KET
            ])
        );
    }

    #[test]
    fn variable_lookbehind_keeps_the_least_length_of_all_branches() {
        assert_eq!(
            checked(b"(?<=ab?|abc)"),
            Ok(vec![
                META_LOOKBEHIND | 2,
                1,
                0,
                A,
                B,
                META_QUERY,
                META_ALT | 3,
                A,
                B,
                C,
                KET
            ])
        );
        assert_eq!(lengths(b"(?<=a{2,4})"), Ok((4, 2)));
        assert_eq!(lengths(b"(?<=a{0,3}b)"), Ok((4, 1)));
        assert_eq!(lengths(b"(?<=ab??)"), Ok((2, 1)));
        assert_eq!(lengths(b"(?<=ab?+)"), Ok((2, 1)));
        assert_eq!(lengths(b"(?<=a{1,2}+b{2,3}?)"), Ok((5, 3)));
    }

    #[test]
    fn exact_repeat_keeps_the_length_fixed() {
        assert_eq!(lengths(b"(?<=a{3})"), Ok((3, FIXED)));
        assert_eq!(lengths(b"(?<=ab{0}c)"), Ok((2, FIXED)));
        assert_eq!(lengths(b"(?<=(?:ab){2}c)"), Ok((5, FIXED)));
        assert_eq!(lengths(b"(?<=(?:ab|c){3})"), Ok((6, 3)));
        assert_eq!(lengths(b"(?<=(?:ab|c){0})"), Ok((0, FIXED)));
    }

    #[test]
    fn single_items_count_one_character() {
        assert_eq!(lengths(b"(?<=.\\d\\W\\N\\h\\V)"), Ok((6, FIXED)));
        assert_eq!(lengths(b"(?<=[ab][^c][[:alpha:]\\d])"), Ok((3, FIXED)));
        assert_eq!(lengths(b"(?<=\\C)"), Ok((1, FIXED)));
        // \R is one or two characters.
        assert_eq!(lengths(b"(?<=a\\R)"), Ok((3, 2)));
        assert_eq!(
            checked_with(b"(?<=[^])", PCRE2_ALLOW_EMPTY_CLASS),
            Ok(vec![
                META_LOOKBEHIND | 1,
                FIXED,
                0,
                META_CLASS_EMPTY_NOT,
                KET
            ])
        );
    }

    #[test]
    fn items_without_width_add_nothing() {
        assert_eq!(lengths(b"(?<=^a$\\b\\B\\A\\G\\Z\\z)"), Ok((1, FIXED)));
        assert_eq!(lengths(b"(?<=a(?i)b)"), Ok((2, FIXED)));
        assert_eq!(lengths(b"(?<=a(?C1)b(?C'x')c)"), Ok((3, FIXED)));
        assert_eq!(
            lengths(b"(?<=a(*MARK:xyz)b(*PRUNE:x)(*SKIP:y)(*THEN:z)(*COMMIT:w))"),
            Ok((2, FIXED))
        );
        assert_eq!(
            lengths(b"(?<=a(*COMMIT)(*PRUNE)(*SKIP)(*THEN)b)"),
            Ok((2, FIXED))
        );
    }

    #[test]
    fn accept_and_fail_end_the_branch() {
        assert_eq!(
            checked(b"(?<=ab(*ACCEPT)cd|c)"),
            Ok(vec![
                META_LOOKBEHIND | 2,
                FIXED,
                0,
                A,
                B,
                META_ACCEPT,
                C,
                D,
                META_ALT | 1,
                C,
                KET
            ])
        );
        // What follows is not measured, not even an unlimited repeat or a
        // group with branches.
        assert_eq!(lengths(b"(?<=a(*FAIL)b+(c|dd))"), Ok((1, FIXED)));
        assert_eq!(lengths(b"(?<=a(?!)b+)"), Err((ERR25, 0)));
    }

    #[test]
    fn unlimited_items_are_refused_at_the_lookbehind() {
        // Cases of testinput2.
        assert_eq!(checked(b"(?<=a+)b"), Err((ERR25, 0)));
        assert_eq!(checked(b"(?<!((?:[^()]+|(?1))+))a"), Err((ERR25, 0)));
        assert_eq!(checked(b"a(?<=b*)"), Err((ERR25, 1)));
        assert_eq!(checked(b"ab(?<=c{2,})"), Err((ERR25, 2)));
        assert_eq!(checked(b"(?<=a*?)"), Err((ERR25, 0)));
        assert_eq!(checked(b"(?<=a++)"), Err((ERR25, 0)));
        assert_eq!(checked(b"(?<=a\\X)"), Err((ERR25, 0)));
        assert_eq!(
            checked_with(b"(?<=[])", PCRE2_ALLOW_EMPTY_CLASS),
            Err((ERR25, 0))
        );
    }

    #[test]
    fn error_is_at_the_innermost_lookbehind() {
        assert_eq!(checked(b"(?<=ab(?<=c+)d)"), Err((ERR25, 6)));
        assert_eq!(checked(b"(?<=ab(?=x(?<=c+))d)"), Err((ERR25, 10)));
        assert_eq!(checked(b"(?<=ab(?:(?<!c+))d)"), Err((ERR25, 9)));
    }

    #[test]
    fn code_unit_escape_is_refused_in_utf_mode() {
        assert_eq!(checked_with(b"(?<=a\\C)", PCRE2_UTF), Err((ERR36, 0)));
        assert_eq!(checked_with(b"ab(?<!\\C)", PCRE2_UTF), Err((ERR36, 2)));
    }

    #[test]
    fn groups_inside_are_measured_by_their_branches() {
        assert_eq!(lengths(b"(?<=(ab)c)"), Ok((3, FIXED)));
        assert_eq!(lengths(b"(?<=(?>ab)(?:c)(*sr:d))"), Ok((4, FIXED)));
        assert_eq!(lengths(b"(?<=(ab|c)d)"), Ok((3, 2)));
        assert_eq!(lengths(b"(?<=(a(b(c|dd))))"), Ok((4, 3)));
        assert_eq!(checked(b"(?<=(ab+)c)"), Err((ERR25, 0)));
    }

    #[test]
    fn lookarounds_inside_add_nothing_and_are_checked() {
        assert_eq!(
            checked(b"(?<=a(?=bc)d)"),
            Ok(vec![
                META_LOOKBEHIND | 2,
                FIXED,
                0,
                A,
                META_LOOKAHEAD,
                B,
                C,
                KET,
                D,
                KET
            ])
        );
        assert_eq!(lengths(b"(?<=a(?!b+)(?*c*)d)"), Ok((2, FIXED)));
        // A quantifier after a lookahead is passed over.
        assert_eq!(lengths(b"(?<=a(?=b)*c)"), Ok((2, FIXED)));
        assert_eq!(lengths(b"(?<=a(?=b)+?c)"), Ok((2, FIXED)));
        assert_eq!(lengths(b"(?<=a(?=b){2,}c)"), Ok((2, FIXED)));
        assert_eq!(lengths(b"(?<=a(?!b){1,3}+c)"), Ok((2, FIXED)));
        // A lookbehind inside gets lengths of its own.
        assert_eq!(
            checked(b"(?<=a(?<!bcd|c)d)"),
            Ok(vec![
                META_LOOKBEHIND | 2,
                FIXED,
                0,
                A,
                META_LOOKBEHINDNOT | 3,
                FIXED,
                5,
                B,
                C,
                D,
                META_ALT | 1,
                C,
                KET,
                D,
                KET
            ])
        );
        assert_eq!(
            checked(b"(?<=a(?=b(?<=cd?))d)"),
            Ok(vec![
                META_LOOKBEHIND | 2,
                FIXED,
                0,
                A,
                META_LOOKAHEAD,
                B,
                META_LOOKBEHIND | 2,
                1,
                9,
                C,
                D,
                META_QUERY,
                KET,
                KET,
                D,
                KET
            ])
        );
    }

    #[test]
    fn lookbehinds_outside_of_lookbehinds_are_found_everywhere() {
        assert_eq!(
            checked(b"a|(b(?=(?<=cd)))"),
            Ok(vec![
                A,
                META_ALT,
                META_CAPTURE | 1,
                B,
                META_LOOKAHEAD,
                META_LOOKBEHIND | 2,
                FIXED,
                7,
                C,
                D,
                KET,
                KET,
                KET
            ])
        );
        for pattern in [
            &b"(?(1)a|(?<=bc))"[..],
            b"(?(<n>)(?<=bc))(?<n>)",
            b"(?(R)(?<=bc))",
            b"(?(R&n)(?<=bc))(?<n>)",
            b"(?(DEFINE)(?<=bc))",
            b"(?(VERSION>=10)(?<=bc))",
            b"(?(?=a)(?<=bc))",
            b"(?>(?<=bc))",
            b"(*sr:(?<=bc))",
            // php-pcre: no (*scs:), which the 10.44 parser refuses.
            b"\\1(?1)\\k<n>(?&n)(?<n>(?<=bc))",
            b"[a-z\\d[:alpha:]]{2,3}(?C1)(?C'x')(*MARK:m)(*F)(?<=bc)",
            b"(?i)\\x{ff}(?<=bc)",
        ] {
            assert_eq!(max_lookbehind(pattern), 2, "{pattern:?}");
        }
    }

    #[test]
    fn longest_lookbehind_is_remembered() {
        assert_eq!(max_lookbehind(b"(?<=abc)|(?<=de)"), 3);
        assert_eq!(max_lookbehind(b"(?<=a(?<=bcde))"), 4);
        assert_eq!(max_lookbehind(b"(?<=a|bc?d)"), 3);
    }

    #[test]
    fn condition_is_measured_by_its_branches() {
        assert_eq!(lengths(b"(?<=(?(1)ab|c))()"), Ok((2, 1)));
        assert_eq!(lengths(b"(?<=(?(<n>)ab|cd))(?<n>)"), Ok((2, FIXED)));
        assert_eq!(lengths(b"(?<=(?(R)ab|cd)e)"), Ok((3, FIXED)));
        assert_eq!(lengths(b"(?<=(?(R&n)ab)e)(?<n>)"), Ok((3, FIXED)));
        assert_eq!(lengths(b"(?<=(?(VERSION>=10)ab|c)e)"), Ok((3, 2)));
        // The assertion of a condition adds nothing.
        assert_eq!(lengths(b"(?<=(?(?=xyz)ab|cd)e)"), Ok((3, FIXED)));
        assert_eq!(lengths(b"(?<=(?(?<=xyz)ab|cd)e)"), Ok((3, FIXED)));
        // A DEFINE group is passed over, whatever it contains.
        assert_eq!(lengths(b"(?<=a(?(DEFINE)b+(c|d)*)e)"), Ok((2, FIXED)));
    }

    #[test]
    fn back_reference_has_the_length_of_its_group() {
        assert_eq!(
            checked(b"(ab)(?<=\\1c)"),
            Ok(vec![
                META_CAPTURE | 1,
                A,
                B,
                KET,
                META_LOOKBEHIND | 3,
                FIXED,
                4,
                META_BACKREF | 1,
                C,
                KET
            ])
        );
        assert_eq!(lengths(b"(?<=\\1\\1)(ab|c)"), Ok((4, 2)));
        assert_eq!(
            lengths(b"(?<=\\g{10})(a)(b)(c)(d)(e)(f)(g)(h)(i)(jkl)"),
            Ok((3, FIXED))
        );
        assert_eq!(lengths(b"(?<=\\k<n>d)(?<n>abc)"), Ok((4, FIXED)));
        assert_eq!(lengths(b"(?<=(?P=n))(?<n>ab?)"), Ok((2, 1)));
    }

    #[test]
    fn call_of_a_group_has_the_length_of_the_group() {
        assert_eq!(lengths(b"(?<=(?1)c)(ab)"), Ok((3, FIXED)));
        assert_eq!(lengths(b"(?<=(?&n)(?&n))(?<n>ab|c)"), Ok((4, 2)));
        assert_eq!(
            lengths(b"(?<=(?10))(a)(b)(c)(d)(e)(f)(g)(h)(i)(jkl)"),
            Ok((3, FIXED))
        );
        // A call may go through other calls.
        assert_eq!(lengths(b"(?<=(?1))(a(?2))(b(?3))(cd)"), Ok((4, FIXED)));
        // The length of a group is kept, also when it has none.
        assert_eq!(lengths(b"(?<=(?1)(?1)(?1))(ab)"), Ok((6, FIXED)));
        assert_eq!(checked(b"(?<=a|(?1))(b+)(?<=(?1))"), Err((ERR25, 0)));
    }

    #[test]
    fn recursion_has_no_length() {
        assert_eq!(checked(b"(?<=(?R))"), Err((ERR25, 0)));
        assert_eq!(checked(b"(?<=a(?0))"), Err((ERR25, 0)));
        // A call from inside the group, also through another group.
        assert_eq!(checked(b"(a(?<=(?1)))"), Err((ERR25, 2)));
        assert_eq!(checked(b"(?<=(?1))(a(?1))"), Err((ERR25, 0)));
        assert_eq!(checked(b"(?<=(?1))(a(?2))(b(?1))"), Err((ERR25, 0)));
        assert_eq!(checked(b"(a\\1(?<=\\1))"), Err((ERR25, 4)));
    }

    #[test]
    fn reference_to_a_missing_group_is_reported_at_the_reference() {
        assert_eq!(checked(b"(?<=(?5))"), Err((ERR15, 7)));
        assert_eq!(checked(b"ab(?<=\\3)"), Err((ERR15, 7)));
        assert_eq!(checked(b"(?<=\\g{12})"), Err((ERR15, 9)));
        assert_eq!(checked(b"(?<=\\k<nn>)"), Err((ERR15, 7)));
        assert_eq!(checked(b"(?<=(?&nn))"), Err((ERR15, 7)));
        assert_eq!(checked(b"(?<=(?P>nn))(?<n>)"), Err((ERR15, 8)));
    }

    #[test]
    fn reference_has_no_length_when_groups_share_a_number_or_a_name() {
        assert_eq!(checked(b"(?|(a)|(b))(?<=\\1)"), Err((ERR25, 11)));
        assert_eq!(
            checked_with(b"(?<n>a)(?<n>b)(?<=\\k<n>)", PCRE2_DUPNAMES),
            Err((ERR25, 14))
        );
        assert_eq!(checked(b"(?|(?<n>a)|(?<n>b))(?<=\\k<n>)"), Err((ERR25, 19)));
        // A call takes the first group with the number or the name.
        assert_eq!(lengths(b"(?<=(?1))(?|(a)|(bc))"), Ok((1, FIXED)));
        assert_eq!(
            checked_with(b"(?<=(?&n))(?<n>a)(?<n>bc)", PCRE2_DUPNAMES).map(|parsed| parsed[0]),
            Ok(META_LOOKBEHIND | 1)
        );
        // A group that may be unset matches the empty string.
        assert_eq!(
            checked_with(b"(a)(?<=\\1)", PCRE2_MATCH_UNSET_BACKREF),
            Err((ERR25, 3))
        );
        assert_eq!(
            checked_with(b"(?<n>a)(?<=\\k<n>)", PCRE2_MATCH_UNSET_BACKREF),
            Err((ERR25, 7))
        );
        assert_eq!(
            checked_with(b"(?<n>a)(?<=(?&n))", PCRE2_MATCH_UNSET_BACKREF).map(|parsed| parsed[3]),
            Ok(META_LOOKBEHIND | 1)
        );
    }

    #[test]
    fn length_of_a_branch_is_limited() {
        assert_eq!(lengths(b"(?<=a{65535})"), Ok((65535, FIXED)));
        assert_eq!(checked(b"(?<=a{65535}b)"), Err((ERR87, 0)));
        assert_eq!(checked(b"(?<=(?:a{65535}){2})"), Err((ERR87, 0)));
        assert_eq!(checked(b"(?<=(?:(?:a{65535}){1}){65535})"), Err((ERR87, 0)));
        assert_eq!(checked(b"x(?<=(a{300}){300})"), Err((ERR87, 1)));
    }

    #[test]
    fn length_of_a_variable_lookbehind_has_a_smaller_limit() {
        assert_eq!(lengths(b"(?<=a{1,255})"), Ok((255, 1)));
        assert_eq!(checked(b"(?<=a{1,256})"), Err((ERR100, 0)));
        assert_eq!(checked(b"ab(?<=c|d{1,256})"), Err((ERR100, 2)));
        // A fixed length has the greater limit only.
        assert_eq!(lengths(b"(?<=a{256})"), Ok((256, FIXED)));
        // The limit comes from the context.
        let mut cb = block(b"(?<=ab?)", LF);
        cb.max_varlookbehind = 1;
        parse_regex(0, 0, 0, &mut cb).unwrap();
        assert_eq!(check(&mut cb), Err(ERR100));
        assert_eq!(cb.erroroffset, 0);
    }

    #[test]
    fn too_many_branches_are_too_complicated() {
        let branches = |count: usize| {
            let mut pattern = b"(?<=".to_vec();
            pattern.extend(std::iter::repeat_n(&b"a|"[..], count - 1).flatten());
            pattern.extend(b"a)");
            pattern
        };
        assert_eq!(lengths(&branches(2001)), Ok((1, FIXED)));
        assert_eq!(checked(&branches(2002)), Err((ERR35, 0)));
        // The count is one for the whole pattern.
        let mut pattern = branches(1001);
        pattern.extend(branches(1001));
        assert_eq!(checked(&pattern), Err((ERR35, 2006)));
    }

    /// Parses a pattern and sets the lengths of its lookbehinds in a thread
    /// with a stack of 64 KiB, which is too small for a function that
    /// calls itself for each level. Returns the length of the longest
    /// lookbehind, or the error with its offset.
    fn on_small_stack(pattern: &[u8]) -> Result<i32, (i32, usize)> {
        let mut cb = block(pattern, LF);
        cb.parens_nest_limit = 5000;
        parse_regex(0, 0, 0, &mut cb).map_err(|code| (code, cb.erroroffset))?;
        let result = with_small_stack(|| check(&mut cb));
        match result {
            Ok(()) => Ok(cb.max_lookbehind),
            Err(code) => Err((code, cb.erroroffset)),
        }
    }

    #[test]
    fn long_chain_of_calls_is_measured() {
        // Each group calls the next one.
        let chain = |count: usize| {
            let mut pattern = b"(?<=(?1))".to_vec();
            for group in 1..count {
                pattern.extend(format!("(a(?{}))", group + 1).bytes());
            }
            pattern.extend(b"(a)");
            pattern
        };
        assert_eq!(lengths(&chain(299)), Ok((299, FIXED)));
        // The count of branches limits the chain.
        assert_eq!(on_small_stack(&chain(2000)), Ok(2000));
        assert_eq!(on_small_stack(&chain(2001)), Err((ERR35, 0)));
        // A group without a length ends the measuring from any depth.
        let mut endless = chain(1999);
        endless.truncate(endless.len() - 3);
        endless.extend(b"(a+)");
        assert_eq!(on_small_stack(&endless), Err((ERR25, 0)));
    }

    #[test]
    fn deep_nesting_takes_no_stack() {
        // Groups inside one another, each with one branch.
        let groups = |count: usize, inside: &[u8]| {
            let mut pattern = b"(?<=".to_vec();
            pattern.extend(b"(".repeat(count));
            pattern.extend(inside);
            pattern.extend(b")".repeat(count + 1));
            pattern
        };
        assert_eq!(on_small_stack(&groups(2000, b"ab")), Ok(2));
        assert_eq!(on_small_stack(&groups(2001, b"ab")), Err((ERR35, 0)));
        assert_eq!(on_small_stack(&groups(2000, b"a+")), Err((ERR25, 0)));
        assert_eq!(on_small_stack(&groups(1999, b"a|bc")), Ok(2));
        assert_eq!(on_small_stack(&groups(2000, b"a|bc")), Err((ERR35, 0)));

        // Lookbehinds inside lookaheads inside groups inside lookbehinds.
        // An error is at the innermost lookbehind that has begun.
        let assertions = |count: usize, inside: &[u8]| {
            let mut pattern = b"(?<=((((((((((a(?=".repeat(count);
            pattern.extend(inside);
            pattern.extend(b")".repeat(12 * count));
            pattern
        };
        assert_eq!(on_small_stack(&assertions(180, b"(?<=bcd)")), Ok(3));
        assert_eq!(
            on_small_stack(&assertions(180, b"(?<=b+)")),
            Err((ERR25, 18 * 180))
        );
        assert_eq!(
            on_small_stack(&assertions(182, b"(?<=b)")),
            Err((ERR35, 18 * 181))
        );
    }
}
