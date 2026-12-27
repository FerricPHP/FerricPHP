//! Studies a compiled pattern for what lets a match fail early. After
//! pcre2_study.c.

use crate::code_unit::CodeUnit;
use crate::compile::{Header, RealCode};
use crate::consts::{PCRE2_MATCH_UNSET_BACKREF, PCRE2_UCP, PCRE2_UTF};
use crate::find_bracket::find_bracket;
use crate::internal::*;
use crate::levels::NoMemory;
use crate::levels::{on_demand, Below, Handover, Levels, NoBlocks};
use crate::reader::{self, imm2, link, op as at};

mod start_bits;

/// The highest number of a group whose least length is remembered for the
/// back references to it. A pattern with a reference to a higher group has
/// no least length. `MAX_CACHE_BACKREF` of the original.
const MAX_CACHE_BACKREF: usize = 128;

/// The highest least length. The compiled pattern has 16 bits for it.
const MAX_LENGTH: i32 = u16::MAX as i32;

/// Why a piece of code has no least length. The negative results of
/// `find_minlength()` of the original.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoLength {
    /// `\C` in UTF mode, (*ACCEPT), or a pattern that takes too long.
    Unknown,
    /// A back reference to a group that the code does not have.
    MissingGroup,
    /// An opcode that the scan does not know.
    UnknownOpcode,
    /// No memory for the scans that wait for another one.
    NoMemory,
}

impl From<NoMemory> for NoLength {
    fn from(_: NoMemory) -> Self {
        NoLength::NoMemory
    }
}

/// What the scan of a group waits for from the scan of another one. These
/// are the places where `find_minlength()` of the original calls itself.
#[derive(Clone, Copy)]
enum Wait {
    /// A group without a number in the branch.
    Group,
    /// A capture group in the branch.
    Capture,
    /// The group of a back reference by number.
    Reference { recno: usize },
    /// The group of one entry of a back reference by name. `next` is the
    /// index of the entry after it and `least` the shortest length of the
    /// entries before it.
    NamedReference {
        recno: usize,
        next: usize,
        least: i32,
    },
    /// The group that is called.
    Recurse,
}

/// The scan of one group, with the local variables of `find_minlength()`
/// of the original.
#[derive(Clone, Copy, Default)]
struct Frame {
    /// The group, when a reference or a call led to its scan. A reference
    /// or a call to it from inside this scan is a recursion.
    /// `recurse_check` of the original.
    referred: Option<usize>,
    length: i32,
    branchlength: i32,
    prev_cap_recno: usize,
    prev_cap_d: i32,
    prev_recurse_recno: usize,
    prev_recurse_d: i32,
    once_fudge: usize,
    had_recurse: bool,
    nextbranch: usize,
    cc: usize,
    /// The call that the scan waits for.
    wait: Option<Wait>,
}

/// The count of scans in one array of the list of scans. All 32 arrays
/// have room for more scans than the limit of 1000 lets wait.
const SCAN_ARRAY: usize = 32;

/// The scans that wait for the scan of another group, with the one that
/// runs on top.
type Scans<'s> = Levels<'s, Frame, NoBlocks, SCAN_ARRAY>;

/// The scans below the one that runs.
type Callers<'c> = Below<'c, Frame, SCAN_ARRAY>;

/// How a scan goes on.
enum Step {
    /// The group at `code` is scanned first, for a reference or a call
    /// when `referred` is set.
    Call { code: usize, referred: bool },
    /// The scan is complete with this length.
    Return(i32),
}

/// Where the length of what a back reference matches comes from.
enum Lookup {
    Length(i32),
    /// The scan of the group at this index.
    Group(usize),
}

/// The index of the opcode that closes the group at `index`, after its last
/// branch.
fn group_end<U: CodeUnit>(code: &[U], index: usize) -> Result<usize, NoLength> {
    // No code of the generator has a link of zero.
    reader::group_end(code, index).ok_or(NoLength::UnknownOpcode)
}

/// The index after a back reference whose repeat, if it has one, is at
/// `cc`, and the length of the branch with the least count of copies of
/// the `d` characters that the reference matches.
/// pcre2_study.c, REPEAT_BACK_REFERENCE.
fn repeated_reference<U: CodeUnit>(
    code: &[U],
    cc: usize,
    d: i32,
    branchlength: i32,
) -> (usize, i32) {
    let (min, next) = match at(code, cc) {
        OP_CRSTAR | OP_CRMINSTAR | OP_CRQUERY | OP_CRMINQUERY | OP_CRPOSSTAR | OP_CRPOSQUERY => {
            (0, cc + 1)
        }
        OP_CRPLUS | OP_CRMINPLUS | OP_CRPOSPLUS => (1, cc + 1),
        OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => {
            (imm2(code, cc + 1) as i64, cc + 1 + 2 * U::IMM2_SIZE)
        }
        _ => (1, cc),
    };
    // The product is wider than the length, so that it cannot overflow.
    let total = min * i64::from(d);
    if total > i64::from(MAX_LENGTH - branchlength) {
        (next, MAX_LENGTH)
    } else {
        (next, branchlength + total as i32)
    }
}

/// What the scans of one pattern share.
struct MinLength<'a, U: CodeUnit> {
    re: RealCode<'a, U>,
    utf: bool,
    /// The count of groups scanned so far. It limits the time that a large
    /// pattern takes.
    count: u32,
    /// The least lengths of the groups that back references refer to. The
    /// first entry is the number of the highest group that has one. A
    /// negative entry below it is a group without one.
    backref_cache: [i32; MAX_CACHE_BACKREF + 1],
}

impl<U: CodeUnit> MinLength<'_, U> {
    /// The count of code units that follow the code unit before `cc`, when
    /// that one starts a character of several code units.
    fn extra_length(&self, cc: usize) -> usize {
        if self.utf {
            self.re
                .code
                .get(cc.saturating_sub(1))
                .map_or(0, |&last| U::extra_units(last))
        } else {
            0
        }
    }

    /// Tells whether the reference or the call at `cc` to the group from
    /// `cs` to `ce` is a recursion. It is one inside the group, and when
    /// the group is being scanned for a reference or a call already.
    fn is_recursion(cs: usize, ce: usize, cc: usize, frame: &Frame, callers: &Callers<'_>) -> bool {
        (cc > cs && cc < ce)
            || frame.referred == Some(cs)
            || callers.iter().any(|caller| caller.referred == Some(cs))
    }

    /// Finds the least length of what the back reference at the place of
    /// the scan to the group `recno` matches. It is a known length, or the
    /// one that the scan of the group gives, which `remember()` gets then.
    /// pcre2_study.c, OP_REF and OP_DNREF.
    fn reference_length(
        &mut self,
        recno: usize,
        frame: &mut Frame,
        callers: &Callers<'_>,
    ) -> Result<Lookup, NoLength> {
        // `study` runs the scan only when all references fit.
        if recno > MAX_CACHE_BACKREF {
            return Err(NoLength::Unknown);
        }
        let top = self.backref_cache[0] as usize;
        if recno <= top && self.backref_cache[recno] >= 0 {
            return Ok(Lookup::Length(self.backref_cache[recno]));
        }

        // A reference to an unset group may match the empty string.
        if self.re.overall_options & PCRE2_MATCH_UNSET_BACKREF == 0 {
            let re = self.re;
            let number = recno as i32;
            let cs = find_bracket(re.code, 0, self.utf, number).ok_or(NoLength::MissingGroup)?;
            let ce = group_end(re.code, cs)?;
            // When several groups have the number, the one that the
            // reference gets is unknown, and the length stays zero.
            if re.flags & PCRE2_DUPCAPUSED == 0
                || find_bracket(re.code, ce, self.utf, number).is_none()
            {
                if !Self::is_recursion(cs, ce, frame.cc, frame, callers) {
                    return Ok(Lookup::Group(cs));
                }
                frame.had_recurse = true;
            }
        }
        self.remember(recno, 0);
        Ok(Lookup::Length(0))
    }

    /// Remembers the least length of the group `recno` for the next
    /// reference to it.
    fn remember(&mut self, recno: usize, d: i32) {
        // The scan of the group may have moved the top of the cache, so it
        // is read here, after it. It moves to this group even from a
        // higher one, as in the original.
        let top = self.backref_cache[0] as usize;
        self.backref_cache[recno] = d;
        if top + 1 < recno {
            self.backref_cache[top + 1..recno].fill(-1);
        }
        self.backref_cache[0] = recno as i32;
    }

    /// Moves the scan past the back reference at its place and its repeat,
    /// and adds the copies of the `d` characters that it matches.
    fn after_reference(&self, frame: &mut Frame, d: i32) {
        let units = self.re.code;
        let cc = frame.cc + U::OP_LENGTHS[usize::from(at(units, frame.cc))];
        (frame.cc, frame.branchlength) = repeated_reference(units, cc, d, frame.branchlength);
    }

    /// Goes through the groups of the back reference by name at the place
    /// of the scan, from the entry `index` of the name on. `d` is the
    /// shortest length of the entries before it. Gives the scan of a group
    /// whose length is not known yet. Without one the scan is past the
    /// reference. pcre2_study.c, OP_DNREF.
    fn named_reference(
        &mut self,
        frame: &mut Frame,
        callers: &Callers<'_>,
        index: usize,
        mut d: i32,
    ) -> Result<Option<Step>, NoLength> {
        let re = self.re;
        let first = imm2(re.code, frame.cc + 1) as usize;
        let count = imm2(re.code, frame.cc + 1 + U::IMM2_SIZE) as usize;
        let numbers = NameTable::of(re).numbers(first, count);
        for (entry, recno) in numbers.enumerate().skip(index) {
            // The shortest of the groups counts, and none is shorter than
            // an empty one.
            if d <= 0 {
                break;
            }
            let recno = recno as usize;
            match self.reference_length(recno, frame, callers)? {
                Lookup::Length(dd) => d = d.min(dd),
                Lookup::Group(code) => {
                    frame.wait = Some(Wait::NamedReference {
                        recno,
                        next: entry + 1,
                        least: d,
                    });
                    return Ok(Some(Step::Call {
                        code,
                        referred: true,
                    }));
                }
            }
        }
        self.after_reference(frame, d);
        Ok(None)
    }

    /// Starts the scan of the group at `code`, for a reference or a call
    /// when `referred` is set. Gives nothing for a group that could be
    /// empty, whose least length is zero. The start of `find_minlength()`
    /// of the original.
    fn open(&mut self, code: usize, referred: bool) -> Result<Option<Frame>, NoLength> {
        let units = self.re.code;
        let mut cc = code + 1 + U::LINK_SIZE;
        let group = at(units, code);
        if (OP_SBRA..=OP_SCOND).contains(&group) {
            return Ok(None);
        }
        // The number of a capture group is skipped.
        if group == OP_CBRA || group == OP_CBRAPOS {
            cc += U::IMM2_SIZE;
        }
        // A large pattern can take too long. The count also limits the
        // scans that wait for another one.
        let scanned = self.count;
        self.count += 1;
        if scanned > 1000 {
            return Err(NoLength::Unknown);
        }
        Ok(Some(Frame {
            referred: referred.then_some(code),
            length: -1,
            branchlength: 0,
            prev_cap_recno: usize::MAX,
            prev_cap_d: 0,
            prev_recurse_recno: usize::MAX,
            prev_recurse_d: 0,
            once_fudge: 0,
            had_recurse: false,
            nextbranch: code + link(units, code + 1),
            cc,
            wait: None,
        }))
    }

    /// The least count of characters that the group at `code` matches.
    /// The whole pattern is the group at the start of the code.
    /// `find_minlength()` of the original.
    ///
    /// The original calls itself for a group in a branch and for the group
    /// of a reference or a call. Here the scan of a group runs until it
    /// needs the length of another group. The scan of that group goes on
    /// top of it on a stack then, and it gets the length when that scan is
    /// complete. The order of the scans is the one of the calls in the
    /// original.
    ///
    /// The scans are on a list on the stack, which gets an array for more
    /// of them when a scan needs one, so the stack grows with the depth of
    /// the scans as it does in the original.
    fn find_minlength(&mut self, code: usize) -> Result<i32, NoLength> {
        let Some(whole) = self.open(code, false)? else {
            return Ok(0);
        };
        let mut calls = Handover::start(whole);
        on_demand(
            &NoBlocks,
            &Err(NoLength::NoMemory),
            &mut |scans: &mut Scans<'_>| self.minlength_scans(&mut calls, scans),
        )
    }

    /// The scans of `find_minlength()` on a list, from where `calls` is.
    /// A scan that the list has no room for ends them without memory, and
    /// they go on from it when the list has room. The function is not
    /// inlined, which keeps its variables out of the calls that set up the
    /// arrays of the list.
    #[inline(never)]
    fn minlength_scans(
        &mut self,
        calls: &mut Handover<Frame>,
        scans: &mut Scans<'_>,
    ) -> Result<i32, NoLength> {
        calls.resume(scans)?;
        // The length of the group whose scan was complete last. A scan
        // that waits for room on the list follows no such scan.
        let mut returned = None;
        while let Some((frame, callers)) = scans.split_top() {
            match self.scan(frame, &callers, returned.take())? {
                Step::Call { code, referred } => match self.open(code, referred)? {
                    Some(inner) => calls.call(inner, scans)?,
                    None => returned = Some(0),
                },
                Step::Return(length) => {
                    scans.pop();
                    returned = Some(length);
                }
            }
        }
        // The scan of the whole code was complete last.
        returned.ok_or(NoLength::Unknown)
    }

    /// Scans the group of `frame` until it is complete or needs the length
    /// of another group. `returned` is the length of the group that it
    /// waited for, and nothing at its start. The loop of
    /// `find_minlength()` of the original.
    fn scan(
        &mut self,
        frame: &mut Frame,
        callers: &Callers<'_>,
        returned: Option<i32>,
    ) -> Result<Step, NoLength> {
        let re = self.re;
        let units = re.code;
        let dupcapused = re.flags & PCRE2_DUPCAPUSED != 0;

        // The scan goes on after the call for which it waited.
        if let Some((wait, d)) = frame.wait.take().zip(returned) {
            match wait {
                Wait::Group => {
                    frame.branchlength += d;
                    frame.cc = group_end(units, frame.cc)? + 1 + U::LINK_SIZE;
                }
                Wait::Capture => {
                    frame.prev_cap_d = d;
                    frame.branchlength += d;
                    frame.cc = group_end(units, frame.cc)? + 1 + U::LINK_SIZE;
                }
                Wait::Reference { recno } => {
                    self.remember(recno, d);
                    self.after_reference(frame, d);
                }
                Wait::NamedReference { recno, next, least } => {
                    self.remember(recno, d);
                    if let Some(step) = self.named_reference(frame, callers, next, least.min(d))? {
                        return Ok(step);
                    }
                }
                Wait::Recurse => {
                    let cs = link(units, frame.cc + 1);
                    frame.prev_recurse_d = d;
                    frame.prev_recurse_recno = imm2(units, cs + 1 + U::LINK_SIZE) as usize;
                    frame.branchlength += d;
                    frame.cc += 1 + U::LINK_SIZE + frame.once_fudge;
                    frame.once_fudge = 0;
                }
            }
        }

        loop {
            // A branch that reaches the highest length is not scanned
            // further.
            if frame.branchlength >= MAX_LENGTH {
                frame.branchlength = MAX_LENGTH;
                frame.cc = frame.nextbranch;
            }

            let op = at(units, frame.cc);
            match op {
                OP_COND | OP_SCOND | OP_BRA | OP_ONCE | OP_SCRIPT_RUN | OP_SBRA | OP_BRAPOS
                | OP_SBRAPOS => {
                    // The branch that a condition with one branch implies
                    // is empty, so the condition adds nothing. This covers
                    // a DEFINE as well.
                    if op == OP_COND || op == OP_SCOND {
                        let cs = frame.cc + link(units, frame.cc + 1);
                        if at(units, cs) != OP_ALT {
                            frame.cc = cs + 1 + U::LINK_SIZE;
                            continue;
                        }
                    }
                    // A repeated call of a group is wrapped in a group. The
                    // call is handled at this level, where its length is
                    // remembered, and the end of the wrapper is skipped
                    // after it.
                    if op == OP_BRA
                        && at(units, frame.cc + 1 + U::LINK_SIZE) == OP_RECURSE
                        && at(units, frame.cc + 2 * (1 + U::LINK_SIZE)) == OP_KET
                    {
                        frame.once_fudge = 1 + U::LINK_SIZE;
                        frame.cc += 1 + U::LINK_SIZE;
                        continue;
                    }
                    frame.wait = Some(Wait::Group);
                    return Ok(Step::Call {
                        code: frame.cc,
                        referred: false,
                    });
                }

                // The length of a capture group is remembered for the next
                // repeat of it. With (?| the groups of one number differ.
                OP_CBRA | OP_SCBRA | OP_CBRAPOS | OP_SCBRAPOS => {
                    let recno = imm2(units, frame.cc + 1 + U::LINK_SIZE) as usize;
                    if dupcapused || recno != frame.prev_cap_recno {
                        frame.prev_cap_recno = recno;
                        frame.wait = Some(Wait::Capture);
                        return Ok(Step::Call {
                            code: frame.cc,
                            referred: false,
                        });
                    }
                    frame.branchlength += frame.prev_cap_d;
                    frame.cc = group_end(units, frame.cc)? + 1 + U::LINK_SIZE;
                }

                // (*ACCEPT) ends a match anywhere. `study` does not scan a
                // pattern that has it.
                OP_ACCEPT | OP_ASSERT_ACCEPT => return Err(NoLength::Unknown),

                // The end of a branch. The shortest branch gives the
                // length, and after an empty one the rest is not scanned.
                // A branch with a recursion counts only when it is the
                // first, because another branch must end the recursion.
                OP_ALT | OP_KET | OP_KETRMAX | OP_KETRMIN | OP_KETRPOS | OP_END => {
                    if frame.length < 0 || (!frame.had_recurse && frame.branchlength < frame.length)
                    {
                        frame.length = frame.branchlength;
                    }
                    if op != OP_ALT || frame.length == 0 {
                        return Ok(Step::Return(frame.length));
                    }
                    frame.nextbranch = frame.cc + link(units, frame.cc + 1);
                    frame.cc += 1 + U::LINK_SIZE;
                    frame.branchlength = 0;
                    frame.had_recurse = false;
                }

                // An assertion matches no characters.
                OP_ASSERT | OP_ASSERT_NOT | OP_ASSERTBACK | OP_ASSERTBACK_NOT | OP_ASSERT_NA
                | OP_ASSERT_SCS | OP_ASSERTBACK_NA => {
                    frame.cc = group_end(units, frame.cc)? + 1 + U::LINK_SIZE;
                }

                OP_REVERSE
                | OP_VREVERSE
                | OP_CREF
                | OP_DNCREF
                | OP_RREF
                | OP_DNRREF
                | OP_FALSE
                | OP_TRUE
                | OP_CALLOUT
                | OP_SOD
                | OP_SOM
                | OP_EOD
                | OP_EODN
                | OP_CIRC
                | OP_CIRCM
                | OP_DOLL
                | OP_DOLLM
                | OP_NOT_WORD_BOUNDARY
                | OP_WORD_BOUNDARY
                | OP_NOT_UCP_WORD_BOUNDARY
                | OP_UCP_WORD_BOUNDARY => frame.cc += U::OP_LENGTHS[usize::from(op)],

                OP_CALLOUT_STR => {
                    let size = link(units, frame.cc + 1 + 2 * U::LINK_SIZE);
                    if size == 0 {
                        return Err(NoLength::UnknownOpcode);
                    }
                    frame.cc += size;
                }

                // A group that may be skipped adds nothing.
                OP_BRAZERO | OP_BRAMINZERO | OP_BRAPOSZERO | OP_SKIPZERO => {
                    frame.cc += U::OP_LENGTHS[usize::from(op)];
                    frame.cc = group_end(units, frame.cc)? + 1 + U::LINK_SIZE;
                }

                // A character and a repeat of one or more.
                OP_CHAR | OP_CHARI | OP_NOT | OP_NOTI | OP_PLUS | OP_PLUSI | OP_MINPLUS
                | OP_MINPLUSI | OP_POSPLUS | OP_POSPLUSI | OP_NOTPLUS | OP_NOTPLUSI
                | OP_NOTMINPLUS | OP_NOTMINPLUSI | OP_NOTPOSPLUS | OP_NOTPOSPLUSI => {
                    frame.branchlength += 1;
                    frame.cc += 2;
                    frame.cc += self.extra_length(frame.cc);
                }

                OP_TYPEPLUS | OP_TYPEMINPLUS | OP_TYPEPOSPLUS => {
                    frame.branchlength += 1;
                    let item = at(units, frame.cc + 1);
                    frame.cc += if item == OP_PROP || item == OP_NOTPROP {
                        4
                    } else {
                        2
                    };
                }

                // An exact count is in characters.
                OP_EXACT | OP_EXACTI | OP_NOTEXACT | OP_NOTEXACTI => {
                    frame.branchlength += imm2(units, frame.cc + 1) as i32;
                    frame.cc += 2 + U::IMM2_SIZE;
                    frame.cc += self.extra_length(frame.cc);
                }

                OP_TYPEEXACT => {
                    frame.branchlength += imm2(units, frame.cc + 1) as i32;
                    let item = at(units, frame.cc + 1 + U::IMM2_SIZE);
                    frame.cc += 2 + U::IMM2_SIZE;
                    if item == OP_PROP || item == OP_NOTPROP {
                        frame.cc += 2;
                    }
                }

                // The items that match one character.
                OP_PROP | OP_NOTPROP => {
                    frame.branchlength += 1;
                    frame.cc += 3;
                }

                // A newline sequence can be two characters and can be one.
                OP_NOT_DIGIT | OP_DIGIT | OP_NOT_WHITESPACE | OP_WHITESPACE | OP_NOT_WORDCHAR
                | OP_WORDCHAR | OP_ANY | OP_ALLANY | OP_EXTUNI | OP_HSPACE | OP_NOT_HSPACE
                | OP_VSPACE | OP_NOT_VSPACE | OP_ANYNL => {
                    frame.branchlength += 1;
                    frame.cc += 1;
                }

                // A single code unit is a part of a character in UTF mode,
                // and characters cannot be counted.
                OP_ANYBYTE => {
                    if self.utf {
                        return Err(NoLength::Unknown);
                    }
                    frame.branchlength += 1;
                    frame.cc += 1;
                }

                // A repeat of a character type that may match nothing. A
                // property has two more code units.
                OP_TYPESTAR | OP_TYPEMINSTAR | OP_TYPEQUERY | OP_TYPEMINQUERY | OP_TYPEPOSSTAR
                | OP_TYPEPOSQUERY => {
                    let item = at(units, frame.cc + 1);
                    if item == OP_PROP || item == OP_NOTPROP {
                        frame.cc += 2;
                    }
                    frame.cc += U::OP_LENGTHS[usize::from(op)];
                }

                OP_TYPEUPTO | OP_TYPEMINUPTO | OP_TYPEPOSUPTO => {
                    let item = at(units, frame.cc + 1 + U::IMM2_SIZE);
                    if item == OP_PROP || item == OP_NOTPROP {
                        frame.cc += 2;
                    }
                    frame.cc += U::OP_LENGTHS[usize::from(op)];
                }

                // A class with the repeat that may follow it.
                OP_CLASS | OP_NCLASS | OP_XCLASS | OP_ECLASS => {
                    frame.cc += if op == OP_XCLASS || op == OP_ECLASS {
                        link(units, frame.cc + 1)
                    } else {
                        U::OP_LENGTHS[usize::from(OP_CLASS)]
                    };
                    match at(units, frame.cc) {
                        OP_CRPLUS | OP_CRMINPLUS | OP_CRPOSPLUS => {
                            frame.branchlength += 1;
                            frame.cc += 1;
                        }
                        OP_CRSTAR | OP_CRMINSTAR | OP_CRQUERY | OP_CRMINQUERY | OP_CRPOSSTAR
                        | OP_CRPOSQUERY => frame.cc += 1,
                        OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => {
                            frame.branchlength += imm2(units, frame.cc + 1) as i32;
                            frame.cc += 1 + 2 * U::IMM2_SIZE;
                        }
                        _ => frame.branchlength += 1,
                    }
                }

                // A back reference by a name that several groups have. The
                // shortest of the groups counts. With (?| or with
                // references that match unset groups the length is zero.
                OP_DNREF | OP_DNREFI => {
                    if dupcapused || re.overall_options & PCRE2_MATCH_UNSET_BACKREF != 0 {
                        self.after_reference(frame, 0);
                    } else if let Some(step) = self.named_reference(frame, callers, 0, i32::MAX)? {
                        return Ok(step);
                    }
                }

                // A back reference by number.
                OP_REF | OP_REFI => {
                    let recno = imm2(units, frame.cc + 1) as usize;
                    match self.reference_length(recno, frame, callers)? {
                        Lookup::Length(d) => self.after_reference(frame, d),
                        Lookup::Group(code) => {
                            frame.wait = Some(Wait::Reference { recno });
                            return Ok(Step::Call {
                                code,
                                referred: true,
                            });
                        }
                    }
                }

                // A call of a group refers to the first group with the
                // number, so the length of the last call is good for the
                // next one of the same group.
                OP_RECURSE => {
                    let cs = link(units, frame.cc + 1);
                    let recno = imm2(units, cs + 1 + U::LINK_SIZE) as usize;
                    if recno == frame.prev_recurse_recno {
                        frame.branchlength += frame.prev_recurse_d;
                    } else {
                        let ce = group_end(units, cs)?;
                        if !Self::is_recursion(cs, ce, frame.cc, frame, callers) {
                            frame.wait = Some(Wait::Recurse);
                            return Ok(Step::Call {
                                code: cs,
                                referred: true,
                            });
                        }
                        frame.had_recurse = true;
                    }
                    frame.cc += 1 + U::LINK_SIZE + frame.once_fudge;
                    frame.once_fudge = 0;
                }

                // A repeat of a character that may match nothing.
                OP_UPTO | OP_UPTOI | OP_NOTUPTO | OP_NOTUPTOI | OP_MINUPTO | OP_MINUPTOI
                | OP_NOTMINUPTO | OP_NOTMINUPTOI | OP_POSUPTO | OP_POSUPTOI | OP_NOTPOSUPTO
                | OP_NOTPOSUPTOI | OP_STAR | OP_STARI | OP_NOTSTAR | OP_NOTSTARI | OP_MINSTAR
                | OP_MINSTARI | OP_NOTMINSTAR | OP_NOTMINSTARI | OP_POSSTAR | OP_POSSTARI
                | OP_NOTPOSSTAR | OP_NOTPOSSTARI | OP_QUERY | OP_QUERYI | OP_NOTQUERY
                | OP_NOTQUERYI | OP_MINQUERY | OP_MINQUERYI | OP_NOTMINQUERY | OP_NOTMINQUERYI
                | OP_POSQUERY | OP_POSQUERYI | OP_NOTPOSQUERY | OP_NOTPOSQUERYI => {
                    frame.cc += U::OP_LENGTHS[usize::from(op)];
                    frame.cc += self.extra_length(frame.cc);
                }

                // A verb with a name has the length of the name.
                OP_MARK | OP_COMMIT_ARG | OP_PRUNE_ARG | OP_SKIP_ARG | OP_THEN_ARG => {
                    frame.cc +=
                        U::OP_LENGTHS[usize::from(op)] + reader::unit(units, frame.cc + 1) as usize;
                }

                OP_CLOSE | OP_COMMIT | OP_FAIL | OP_PRUNE | OP_SET_SOM | OP_SKIP | OP_THEN => {
                    frame.cc += U::OP_LENGTHS[usize::from(op)];
                }

                // Every opcode is listed above, so that a new one is
                // considered when it is added.
                _ => return Err(NoLength::UnknownOpcode),
            }
        }
    }
}

/// The error of `study` when a scan has no memory for the scans of the
/// groups it is inside. The original keeps them on its stack.
pub(crate) const STUDY_NO_MEMORY: i32 = 4;

/// Studies a compiled pattern and records the least length of a match.
/// Returns the header of the pattern with what it found. An error is the
/// internal code of the original for a pattern whose code is broken, or
/// `STUDY_NO_MEMORY`. `_pcre2_study()` of the original.
pub(crate) fn study<U: CodeUnit>(re: RealCode<'_, U>) -> Result<Header, i32> {
    let mut header = *re.header;
    let utf = re.overall_options & PCRE2_UTF != 0;
    let ucp = re.overall_options & PCRE2_UCP != 0;

    // A pattern without a first code unit and not tied to the start of a
    // line gets the map of the code units that can start a match.
    if re.flags & (PCRE2_FIRSTSET | PCRE2_STARTLINE) == 0 {
        let mut scan = start_bits::StartBits {
            code: re.code,
            char_lists: re.char_lists,
            tables: &re.tables[..],
            utf,
            ucp,
            map: [0; 32],
            calls: 0,
        };
        let found = scan.set_start_bits(0);
        header.start_bitmap = scan.map;
        match found {
            start_bits::Found::Unknown => return Err(1),
            start_bits::Found::NoMemory => return Err(STUDY_NO_MEMORY),
            start_bits::Found::Done => use_start_bits::<U>(&mut header, re.tables, utf, ucp),
            _ => {}
        }
    }

    // A pattern that can match the empty string has its least length
    // already. With (*ACCEPT) or with a reference to a group above the ones
    // that are remembered no length is sought.
    if re.flags & (PCRE2_MATCH_EMPTY | PCRE2_HASACCEPT) == 0
        && usize::from(re.top_backref) <= MAX_CACHE_BACKREF
    {
        // The scans read none of the fields that the map of the start
        // has changed.
        let mut scan = MinLength {
            re,
            utf,
            count: 0,
            backref_cache: [0; MAX_CACHE_BACKREF + 1],
        };
        match scan.find_minlength(0) {
            Ok(min) => header.minlength = min.min(MAX_LENGTH) as u16,
            // The length stays zero.
            Err(NoLength::Unknown) => {}
            Err(NoLength::MissingGroup) => return Err(2),
            Err(NoLength::UnknownOpcode) => return Err(3),
            Err(NoLength::NoMemory) => return Err(STUDY_NO_MEMORY),
        }
    }
    Ok(header)
}

/// Sets the flag of the map of the start. A map of one code unit, or of
/// the two cases of one character, becomes a first code unit instead. A
/// required code unit that is the same goes, because its search would start
/// at the first code unit. The end of `_pcre2_study()` in pcre2_study.c.
fn use_start_bits<U: CodeUnit>(
    re: &mut Header,
    tables: &[u8; TABLES_LENGTH],
    utf: bool,
    ucp: bool,
) {
    let mut first = None;
    let mut other_case = None;
    let only_one = 'scan: {
        for (i, &x) in re.start_bitmap.iter().enumerate() {
            if x == 0 {
                continue;
            }
            // More than one bit in a byte means more than two characters.
            if !x.is_power_of_two() {
                break 'scan false;
            }
            // In 16 and 32 bits the bit of 255 stands for every code unit
            // from 255 on.
            if U::WIDTH != 8 && i == 31 && x == 0x80 {
                break 'scan false;
            }
            let c = (i * 8) as u32 + x.trailing_zeros();
            // A byte above 127 in UTF-8 mode is part of a character.
            if U::WIDTH == 8 && utf && c > 127 {
                break 'scan false;
            }
            if first.is_none() {
                first = Some(c);
            } else if other_case.is_none() {
                let mut d = u32::from(tables[FCC_OFFSET + c as usize]);
                if utf || ucp {
                    if ucd_caseset(c) != 0 {
                        break 'scan false;
                    }
                    if c > 127 {
                        d = ucd_othercase(c);
                    }
                }
                if Some(d) != first {
                    break 'scan false;
                }
                other_case = Some(c);
            } else {
                break 'scan false;
            }
        }
        true
    };

    let mut flags = PCRE2_FIRSTMAPSET;
    if let (true, Some(a)) = (only_one, first) {
        if re.flags & PCRE2_LASTSET != 0
            && (re.last_codeunit == a || other_case == Some(re.last_codeunit))
        {
            re.flags &= !(PCRE2_LASTSET | PCRE2_LASTCASELESS);
            re.last_codeunit = 0;
        }
        re.first_codeunit = a;
        flags = PCRE2_FIRSTSET;
        if other_case.is_some() {
            flags |= PCRE2_FIRSTCASELESS;
        }
    }
    re.flags |= flags;
}

#[cfg(test)]
mod tests {
    use crate::compile::compile;
    use crate::consts::*;

    /// The least length of a pattern. The expected values in the tests are
    /// the ones of the original.
    fn minlength(pattern: &[u8], options: u32) -> u16 {
        compile(pattern, options, None)
            .expect("the pattern compiles")
            .real_code()
            .minlength
    }

    #[test]
    fn shortest_branch_gives_the_length() {
        assert_eq!(minlength(b"abc", 0), 3);
        assert_eq!(minlength(b"a|bcd", 0), 1);
        assert_eq!(minlength(b"(?:ab|cde)(?:f|gh)", 0), 3);
        assert_eq!(minlength(b"(abc)+x", 0), 4);
        assert_eq!(minlength(b"[ab]{3,5}x[^c]+[d-f]*", 0), 5);
        assert_eq!(minlength(b"(?>ab)++c(?:de)?f", 0), 4);
    }

    #[test]
    fn assertions_and_verbs_add_nothing() {
        assert_eq!(minlength(b"(?=abc)a(?<=a)(?!x)b", 0), 2);
        assert_eq!(minlength(b"a(*MARK:name)b(*SKIP)c(*PRUNE:x)d", 0), 4);
    }

    #[test]
    fn pattern_that_is_not_studied_has_the_length_of_its_code_units() {
        assert_eq!(minlength(b"abc", PCRE2_NO_START_OPTIMIZE), 0);
        assert_eq!(minlength(b"a*", 0), 0);
        assert_eq!(minlength(b"ab(*ACCEPT)cd", 0), 1);
    }

    #[test]
    fn back_reference_has_the_length_of_its_group() {
        assert_eq!(minlength(b"(abc)\\1", 0), 6);
        assert_eq!(minlength(b"(a)(bc)\\2\\1{3}", 0), 8);
        assert_eq!(minlength(b"(a)(bc)\\2*\\1+", 0), 4);
        // A reference inside its group and one to a group of another
        // branch.
        assert_eq!(minlength(b"(a\\1b|cd)e", 0), 3);
        assert_eq!(minlength(b"(?:(a)|b)\\1", 0), 2);
        // The group that a reference gets is unknown with (?|.
        assert_eq!(minlength(b"(?|(a)|(bc))\\1x", 0), 2);
        // A reference to an unset group may match nothing.
        assert_eq!(minlength(b"(abc)\\1", PCRE2_MATCH_UNSET_BACKREF), 3);
    }

    #[test]
    fn reference_by_a_name_of_several_groups_has_the_shortest_length() {
        let pattern = b"(?:(?<n>aaa)|(?<n>bb))\\k<n>";
        assert_eq!(minlength(pattern, PCRE2_DUPNAMES), 4);
        assert_eq!(
            minlength(pattern, PCRE2_DUPNAMES | PCRE2_MATCH_UNSET_BACKREF),
            2
        );
        assert_eq!(
            minlength(b"(?:(?<n>aaa)|(?<n>bb))\\k<n>{2}x", PCRE2_DUPNAMES),
            7
        );
        assert_eq!(minlength(b"(a)(?<n>b)(?<n>cc)\\k<n>\\1", PCRE2_DUPNAMES), 6);
    }

    #[test]
    fn call_has_the_length_of_its_group_and_a_recursion_has_none() {
        assert_eq!(minlength(b"(?1)(abc)", 0), 6);
        assert_eq!(minlength(b"(?1){3}(abc)", 0), 12);
        assert_eq!(minlength(b"(?(DEFINE)(abc))x(?1)", 0), 4);
        assert_eq!(minlength(b"x(ab(?1)?cd)", 0), 5);
        assert_eq!(minlength(b"x(ab|c(?1)d)", 0), 3);
        assert_eq!(minlength(b"x(c(?1)d|ab)", 0), 3);
        assert_eq!(minlength(b"a(?R)?b", 0), 2);
    }

    #[test]
    fn condition_with_one_branch_adds_nothing() {
        assert_eq!(minlength(b"(?(?=a)ab|c)d", 0), 2);
        assert_eq!(minlength(b"(?(?=a)ab)d", 0), 1);
        assert_eq!(minlength(b"(a)?(?(1)bb|c)d", 0), 2);
    }

    #[test]
    fn length_counts_characters_in_utf_mode() {
        let pattern = b"\xc3\xa9{2}\xe2\x82\xac+x";
        assert_eq!(minlength(pattern, PCRE2_UTF), 4);
        assert_eq!(minlength(pattern, 0), 7);
        assert_eq!(minlength(b"\\pL+\\PN{2,}\\pL*", PCRE2_UTF), 3);
        assert_eq!(minlength(b"\\d+\\pL{2}\\X\\R\\w?", PCRE2_UCP), 5);
        // A single code unit cannot be counted in UTF mode. The first and
        // the required code unit give the length.
        assert_eq!(minlength(b"a\\Cb", PCRE2_UTF), 2);
        assert_eq!(minlength(b"x\\C", PCRE2_UTF), 1);
        assert_eq!(minlength(b"a\\Cb", 0), 3);
    }

    #[test]
    fn length_and_count_of_groups_have_limits() {
        assert_eq!(minlength(b"a{60000}b{60000}", 0), 65535);
        assert_eq!(minlength(b"(a{60000})\\1{3}", 0), 65535);
        assert_eq!(minlength(&b"(?:a|b)".repeat(400), 0), 400);
        // Past a thousand groups the scan gives up, and the first and the
        // required code unit give the length.
        assert_eq!(minlength(&b"(a)".repeat(1100), 0), 2);
    }
}
