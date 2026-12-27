//! The code of a pattern decoded for native code.
//!
//! A pattern of the common opcodes of 8-bit code without UTF is decoded once
//! into a vector of instructions whose links are indexes. A native engine
//! runs the instructions in the order of `match()` in pcre2_match.c. A
//! pattern with any other opcode has no program and always runs in the
//! engine of the frames.
//!
//! php-pcre: a pattern in UTF mode, with Unicode properties or with the
//! word boundaries of Unicode has a program as well. Its classes, extended
//! classes and properties are maps of the characters below 256 with a test
//! of the characters above (`Wide`), which only UTF mode has.

use super::repeat_char::{REPTYPE_MAX, REPTYPE_MIN, REPTYPE_POS, REP_MAX, REP_MIN, REP_TYP};
use crate::code_unit::CodeUnit;
use crate::compile::RealCode;
use crate::consts::*;
use crate::internal::*;
use crate::r#match::StartUnits;
use crate::reader;

/// No instruction, such as the next branch after the last one.
pub const NONE: u32 = u32::MAX;

/// No maximum of a repeat.
pub const UNLIMITED: u32 = u32::MAX;

/// The most instructions of a program. The time of a compiler of native
/// code grows faster than the size of the function, so a larger pattern
/// stays on the interpreter. The limit also bounds the decoding, in which
/// each alternative walks the rest of its group.
pub const MAX_INSTS: usize = 1000;

/// The counts and kinds of the repeats of a character or a type, from
/// `OP_STAR` to `OP_POSUPTO`, `rep_min`, `rep_max` and `rep_typ` of the
/// original with the repeats that have a count. A count of 1 is the
/// maximum in the code, and 2 is both counts.
const ONE_MIN: [u32; 13] = [0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0];
const ONE_MAX: [u32; 13] = [
    UNLIMITED, UNLIMITED, UNLIMITED, UNLIMITED, 1, 1, 0, 0, 0, UNLIMITED, UNLIMITED, 1, 0,
];
const ONE_TYP: [u8; 13] = [
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_MAX,
    REPTYPE_POS,
    REPTYPE_POS,
    REPTYPE_POS,
    REPTYPE_POS,
];
const ONE_COUNT: [u8; 13] = [0, 0, 0, 0, 0, 0, 1, 1, 2, 0, 0, 0, 1];

/// A test of one character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    /// `OP_CHAR`.
    Char(u8),
    /// `OP_CHARI`, with the character as the code has it.
    CharI(u8),
    /// `OP_NOT`.
    Not(u8),
    /// `OP_NOTI`.
    NotI(u8),
    /// `OP_ANY`, any character but a newline.
    Any,
    /// `OP_ALLANY` and `OP_ANYBYTE`.
    AllAny,
    /// A bit of the table of character types, and whether it is wanted,
    /// `\d \s \w` and their negations.
    Ctype(u8, bool),
    /// An index of a bitmap in `Program::classes`, `OP_CLASS` and
    /// `OP_NCLASS`. php-pcre: also `OP_XCLASS`, `OP_PROP` and
    /// `OP_NOTPROP`, and the characters above 255 in UTF mode take the
    /// test of `Program::wide()`. php-pcre: also a character from 128 on
    /// of `OP_CHARI`, `OP_NOT` and `OP_NOTI` in UTF mode, and of the
    /// repeats of the last two.
    Class(u16),
    /// php-pcre: a repeated character from 128 on in UTF mode, of `OP_STAR`
    /// to `OP_POSUPTOI`, and its other case after a caseless one, at an
    /// index of `Program::chars()`. The original compares the code units
    /// of each with the subject, so a failed test reads nothing past the
    /// subject and passes nothing.
    Chars(u16),
}

impl Item {
    /// php-pcre: whether the item tests one code unit in UTF mode as well,
    /// where the others test a character. A character of the code below
    /// 128 is one code unit, and its other case too, and a character of
    /// several code units is a string of them.
    pub fn is_unit(self) -> bool {
        matches!(self, Item::Char(_) | Item::CharI(_))
    }
}

/// php-pcre: the test of a class on a character above 255, which only UTF
/// mode has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wide {
    /// No such character is in the class, `OP_CLASS`.
    No,
    /// Every one is, `OP_NCLASS`.
    All,
    /// The test of `Program::tests()` at the index, which native code
    /// calls back for.
    Test(u16),
}

/// php-pcre: a test of a character that native code leaves to Rust, for
/// the characters above 255.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WideTest {
    /// An extended class, `OP_XCLASS`.
    XClass {
        /// The data of the class from its flags on.
        data: Box<[u8]>,
        /// The lists of characters of the pattern.
        lists: Box<[u8]>,
        /// Whether the class is in UTF mode.
        utf: bool,
    },
    /// A property, `OP_PROP` and `OP_NOTPROP`.
    Prop {
        /// The type of the property, `PT_`.
        ptype: u8,
        /// Its value.
        value: u8,
        /// True for `OP_PROP` and false for `OP_NOTPROP`.
        has: bool,
    },
    /// A character of a word in Unicode, `OP_UCP_WORD_BOUNDARY`.
    Word,
    /// A character from 128 on and its other case, the same twice for
    /// one case, or any other character, of `OP_CHARI`, `OP_NOT` and
    /// `OP_NOTI` in UTF mode.
    Chars {
        /// The character and its other case.
        chars: [u32; 2],
        /// True for the two, false for the others.
        has: bool,
    },
}

impl WideTest {
    /// Whether a character passes the test.
    pub fn matches(&self, c: u32) -> bool {
        match self {
            WideTest::XClass { data, lists, utf } => crate::xclass::xclass(c, data, lists, *utf),
            WideTest::Prop { ptype, value, has } => {
                super::property::has_prop(c, *ptype, *value) == Some(*has)
            }
            WideTest::Word => {
                let chartype = crate::ucd::ucd_chartype(c);
                let category = crate::ucd::ucd_category(c);
                category == crate::ucd::UCP_L
                    || category == crate::ucd::UCP_N
                    || chartype == crate::ucd::UCP_MN
                    || chartype == crate::ucd::UCP_PC
            }
            WideTest::Chars { chars, has } => chars.contains(&c) == *has,
        }
    }

    /// Whether the character of UTF-8 at `at` passes the test, read as the
    /// interpreter reads it, `GETCHARINC`. The position is inside the
    /// subject.
    pub fn matches_at(&self, subject: &[u8], at: usize) -> bool {
        let mut end = at;
        let c = crate::utf::get_char_inc(subject, &mut end, true);
        self.matches(c)
    }

    /// The bitmap of the characters below 256 that pass the test.
    fn map(&self) -> [u8; 32] {
        let mut map = [0; 32];
        for c in 0..256u32 {
            if self.matches(c) {
                map[c as usize / 8] |= 1 << (c % 8);
            }
        }
        map
    }
}

/// How a repeat backtracks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepMode {
    /// A lazy repeat takes one more character at a time.
    Min,
    /// A greedy repeat of a character or a type gives back one character
    /// at a time and goes on in place at the start of its run.
    Max,
    /// A greedy repeat of a class gives back one character at a time and
    /// makes a frame at the start of its run as well, which fails.
    MaxClass,
    /// A possessive repeat gives nothing back.
    Possessive,
}

/// An instruction. The links are indexes of instructions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inst {
    /// `OP_END`.
    End,
    /// A character without repeat.
    One(Item),
    /// `OP_SOD`, `OP_SOM`, `OP_EODN`, `OP_EOD`, `OP_DOLL` and `OP_CIRC`,
    /// and `OP_DOLLM` and `OP_CIRCM` of multiline.
    Anchor(u8),
    /// `\b` when true, `\B` when false.
    WordBoundary(bool),
    /// php-pcre: `\b` or `\B` in UTF mode or with the word characters of
    /// Unicode.
    Boundary {
        /// True for `\b` and false for `\B`.
        boundary: bool,
        /// The class at an index of `Program::classes` that tests a
        /// character of a word.
        class: u16,
    },
    /// A repeated character, type or class.
    Rep {
        /// The test of a character.
        item: Item,
        /// How the repeat backtracks.
        mode: RepMode,
        /// The least count.
        min: u32,
        /// The most count, `UNLIMITED` for no maximum.
        max: u32,
    },
    /// The bracket of the whole pattern, which makes a frame for each
    /// branch, `GROUPLOOP` at depth 0.
    OuterBra {
        /// The `Alt` of the next branch, or `NONE`.
        next: u32,
    },
    /// A group without capture, whose last branch runs in place.
    Bra {
        /// The `Alt` of the next branch, or `NONE`.
        next: u32,
    },
    /// A capture group or a group that may match empty, which makes a
    /// frame of a group for each branch.
    Group {
        /// The `Alt` of the next branch, or `NONE`.
        next: u32,
    },
    /// The start of a branch after the first, where the branch before it
    /// goes on to the end of the group.
    Alt {
        /// The `Ket` of the group.
        ket: u32,
        /// The `Alt` of the next branch, or `NONE`.
        next: u32,
    },
    /// The end of a group.
    Ket {
        /// `OP_KET`, `OP_KETRMAX` or `OP_KETRMIN`.
        kind: u8,
        /// The instruction of the start of the group.
        bra: u32,
        /// The number of the capture, or 0.
        cap: u16,
        /// Whether the group made a frame of a group, which the end pops.
        pops: bool,
    },
    /// `OP_BRAZERO`, before a group.
    BraZero {
        /// The instruction after the group.
        after: u32,
    },
    /// `OP_BRAMINZERO`, before a group.
    BraMinZero {
        /// The instruction after the group.
        after: u32,
    },
    /// `OP_SKIPZERO`, before a group that never runs.
    SkipZero {
        /// The instruction after the group.
        after: u32,
    },
    // php-pcre: the assertions, `OP_REVERSE` and `OP_FAIL`, which the
    // original leaves to the engine of the frames.
    /// `OP_ASSERT`, `OP_ASSERTBACK`, `OP_ASSERT_NOT` and
    /// `OP_ASSERTBACK_NOT`, which make a frame of a group for each branch.
    Assert {
        /// The `Alt` of the next branch, or `NONE`.
        next: u32,
        /// The `AssertKet` of the assertion.
        ket: u32,
        /// Whether the assertion is negative.
        not: bool,
    },
    /// The `OP_KET` of an assertion.
    AssertKet {
        /// Whether the assertion is negative.
        not: bool,
    },
    /// `OP_REVERSE` at the start of a branch of a lookbehind, which moves
    /// back by a count of code units.
    Reverse(u32),
    /// `OP_FAIL`, as `(?!)` compiles.
    Fail,
    /// php-pcre: `OP_ONCE`, an atomic group, which makes a frame of a group
    /// for each branch and ends at a `CutKet`.
    Once {
        /// The `Alt` of the next branch, or `NONE`.
        next: u32,
        /// The `CutKet` of the group.
        ket: u32,
    },
    /// php-pcre: `OP_BRAPOS` and its kin, a group with a possessive repeat
    /// without an upper limit. An iteration makes a frame of a group for
    /// each branch, which its end gives back.
    Possessive {
        /// The `Alt` of the next branch, or `NONE`.
        next: u32,
        /// The `CutKet` of the group.
        ket: u32,
        /// Whether no iteration will do, `OP_BRAPOSZERO`.
        zero: bool,
    },
    /// php-pcre: the end of a `Once` or of a `Possessive`.
    CutKet {
        /// The number of the capture, or 0.
        cap: u16,
    },
    /// php-pcre: `OP_COND`, a conditional group. The instruction after it is
    /// the condition, a `Cref` or an assertion without captures.
    Cond {
        /// The `Alt` of the second branch, or `NONE`.
        next: u32,
        /// The `CondKet` of the group.
        ket: u32,
    },
    /// php-pcre: `OP_CREF`, whether a capture is set.
    Cref(u16),
    /// php-pcre: the end of a `Cond`.
    CondKet,
    /// php-pcre: `OP_REF` and `OP_REFI`, a back reference without a repeat.
    Ref {
        /// The number of the capture.
        group: u16,
        /// Whether the case does not matter, as the tables have it.
        caseless: bool,
    },
    /// php-pcre: `OP_RECURSE`, the call of a group, where native code turns
    /// back and leaves the whole match to the engine of the frames.
    Leave {
        /// The instruction of the start of the group that is called.
        group: u32,
    },
}

impl Inst {
    /// php-pcre: whether only the code for the direct way of a match knows
    /// the instruction, which makes no code for UTF mode.
    pub fn is_alone(&self) -> bool {
        matches!(
            self,
            Inst::Once { .. }
                | Inst::Possessive { .. }
                | Inst::Cond { .. }
                | Inst::Ref { .. }
                | Inst::Leave { .. }
        )
    }
}

/// The code units that can start a match, as the optimizations of the
/// start know them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstUnits {
    /// Nothing is known, or the optimizations are off.
    Any,
    /// One code unit, in its two cases.
    Unit(u8, u8),
    /// The code units of a bitmap.
    Map([u8; 32]),
}

/// The decoded code of a pattern.
#[derive(Clone, Debug)]
pub struct Program {
    first: FirstUnits,
    /// The code unit that every match has after its first one, in its two
    /// cases.
    required: Option<(u8, u8)>,
    insts: Vec<Inst>,
    classes: Vec<[u8; 32]>,
    /// php-pcre: the test of each class on the characters above 255, and
    /// the tests that the native code calls back for.
    wides: Vec<Wide>,
    tests: Vec<WideTest>,
    /// php-pcre: the repeated characters of UTF mode and their other cases.
    chars: Vec<[u32; 2]>,
    /// php-pcre: the characters are those of UTF-8.
    utf: bool,
    fit: Fit,
    /// A search skips runs of a property at the start of the pattern,
    /// which the native code does not do when it tries the starts by
    /// itself.
    skips_runs: bool,
    /// The maps of the items whose runs the native code skips after a
    /// failed try, and whether a start right after a run fails as well.
    runs: Vec<[u8; 32]>,
    run_single: bool,
}

/// What a program takes from its pattern, which the pattern must still
/// have when a match runs the native code of the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fit {
    code_len: usize,
    top_bracket: u16,
    /// php-pcre: PCRE2_UTF and PCRE2_UCP of the pattern.
    unicode: u32,
}

impl Fit {
    /// Whether the program still fits the pattern. No option that it
    /// leaves to the engine of the frames was set after the program was
    /// made, as `pcre2_jit_compile()` sets `PCRE2_MATCH_INVALID_UTF`.
    #[inline]
    pub(crate) fn fits<U: CodeUnit>(&self, re: &RealCode<'_, U>) -> bool {
        U::WIDTH == 8
            && re.code.len() == self.code_len
            && re.top_bracket == self.top_bracket
            && re.overall_options & (PCRE2_UTF | PCRE2_UCP | PCRE2_MATCH_INVALID_UTF)
                == self.unicode
            && re.flags & (PCRE2_HASTHEN | PCRE2_HASACCEPT) == 0
    }
}

impl Program {
    /// Decodes the code of a pattern, or gives `None` when it has an
    /// opcode that only the engine of the frames runs.
    pub fn build<U: CodeUnit>(re: &RealCode<'_, U>) -> Option<Program> {
        let unicode = re.overall_options & (PCRE2_UTF | PCRE2_UCP);
        let fit = Fit {
            code_len: re.code.len(),
            top_bracket: re.top_bracket,
            unicode,
        };
        if !fit.fits(re) {
            return None;
        }
        let code = U::as_bytes(re.code)?;
        if reader::op(code, 0) != OP_BRA {
            return None;
        }
        // php-pcre: UTF mode and the cases of Unicode.
        let utf = unicode & PCRE2_UTF != 0;
        let unicode_case = unicode != 0;

        // The first pass finds where the instructions start. php-pcre: a
        // character of several code units is an instruction for each.
        let mut index = vec![NONE; code.len()];
        let mut starts = Vec::new();
        let mut count = 0usize;
        let mut pos = 0;
        loop {
            *index.get_mut(pos)? = u32::try_from(count).ok().filter(|&i| i != NONE)?;
            starts.push(pos);
            count += match reader::op(code, pos) {
                OP_CHAR if utf => 1 + crate::utf::extra_units(*code.get(pos + 1)?),
                // php-pcre: a part of the group after it.
                OP_BRAPOSZERO => 0,
                _ => 1,
            };
            if count > MAX_INSTS {
                return None;
            }
            if reader::op(code, pos) == OP_END {
                break;
            }
            pos = pos.checked_add(length(code, pos, utf)?)?;
        }

        let target = |pos: usize| index.get(pos).copied().filter(|&i| i != NONE);
        let next_alt = |pos: usize| {
            let link = reader::link(code, pos + 1);
            let next = pos.checked_add(link).filter(|_| link != 0)?;
            let i = target(next)?;
            Some(if reader::op(code, next) == OP_ALT {
                i
            } else {
                NONE
            })
        };
        let after_group = |pos: usize| {
            if !matches!(
                reader::op(code, pos),
                OP_BRA | OP_CBRA | OP_SBRA | OP_SCBRA | OP_ONCE | OP_COND
            ) {
                return None;
            }
            target(reader::group_end(code, pos)? + 1 + U::LINK_SIZE)
        };

        let runs = super::leads::native_runs(re);
        let units = StartUnits::of(*re, utf, unicode & PCRE2_UCP != 0);
        let optimized = re.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE != 0;
        let mut prog = Program {
            first: units.program(re.header),
            required: units
                .required
                .filter(|_| optimized)
                .map(|(cu, cu2)| (cu as u8, cu2 as u8)),
            insts: Vec::with_capacity(count),
            classes: Vec::new(),
            wides: Vec::new(),
            tests: Vec::new(),
            chars: Vec::new(),
            utf,
            fit,
            skips_runs: runs.is_err(),
            runs: Vec::new(),
            run_single: false,
        };
        if let Ok((maps, single)) = runs {
            (prog.runs, prog.run_single) = (maps, single);
        }
        // php-pcre: the end of the last assertion that is a condition. The
        // interpreter keeps the captures inside a negative one that matched,
        // so a capture inside stays on the engine of the frames.
        let mut condition = 0;
        for &p in &starts {
            let op = reader::op(code, p);
            let inst = match op {
                OP_END => Inst::End,
                OP_SOD | OP_SOM | OP_EODN | OP_EOD | OP_DOLL | OP_CIRC => Inst::Anchor(op),
                // php-pcre: the original leaves multiline to the engine of
                // the frames. `^` of PCRE2_ALT_CIRCUMFLEX, which PHP never
                // sets, also matches at the end of the subject after a
                // newline, and stays there.
                OP_CIRCM if re.overall_options & PCRE2_ALT_CIRCUMFLEX != 0 => return None,
                OP_DOLLM | OP_CIRCM => Inst::Anchor(op),
                OP_NOT_WORD_BOUNDARY | OP_WORD_BOUNDARY if !utf => {
                    Inst::WordBoundary(op == OP_WORD_BOUNDARY)
                }
                // php-pcre: the word characters of the tables, which UTF
                // mode reads as characters, and those of Unicode.
                OP_NOT_WORD_BOUNDARY | OP_WORD_BOUNDARY => {
                    let mut map = [0; 32];
                    for c in 0..256 {
                        if re.tables.get(CTYPES_OFFSET + c)? & CTYPE_WORD != 0 {
                            map[c / 8] |= 1 << (c % 8);
                        }
                    }
                    Inst::Boundary {
                        boundary: op == OP_WORD_BOUNDARY,
                        class: prog.add_class(map, Wide::No)?,
                    }
                }
                OP_NOT_UCP_WORD_BOUNDARY | OP_UCP_WORD_BOUNDARY => Inst::Boundary {
                    boundary: op == OP_UCP_WORD_BOUNDARY,
                    class: prog.add_test(WideTest::Word)?,
                },
                // php-pcre: `\C` of UTF mode, which leaves the position
                // inside a character.
                OP_ANYBYTE if utf => return None,
                OP_NOT_DIGIT..=OP_ANYBYTE => Inst::One(type_item(op)?),
                // php-pcre: properties.
                OP_PROP | OP_NOTPROP => Inst::One(prog.prop(op, code, p + 1, false)?),
                // php-pcre: a character of several code units in UTF mode
                // is a test of each, as the original compares them.
                OP_CHAR if utf => {
                    let extra = crate::utf::extra_units(*code.get(p + 1)?);
                    for k in 0..extra {
                        prog.insts
                            .push(Inst::One(Item::Char(*code.get(p + 1 + k)?)));
                    }
                    Inst::One(Item::Char(*code.get(p + 1 + extra)?))
                }
                // php-pcre: a character from 128 on in UTF mode, caseless
                // or negated, which the original reads whole and compares
                // with the character and its other case, is a class.
                OP_CHARI..=OP_NOTI if utf && reader::op(code, p + 1) >= 0x80 => {
                    Inst::One(Item::Class(prog.char_class(op, code, p + 1)?))
                }
                OP_CHAR..=OP_NOTI => {
                    let c = reader::op(code, p + 1);
                    if !one_unit(op, c, utf, unicode_case) {
                        return None;
                    }
                    Inst::One(char_item(op, c))
                }
                OP_STAR..=OP_NOTPOSUPTOI => {
                    let r = usize::from((op - OP_STAR) % 13);
                    let item_op = OP_CHAR + (op - OP_STAR) / 13;
                    let (min, max, at) = counts(code, p, r);
                    let c = reader::op(code, at);
                    let item = match item_op {
                        // php-pcre: the repeats of a character from 128 on in
                        // UTF mode, which the original compares code unit
                        // by code unit, and those of a negated one, which
                        // it reads whole, as a class reads them.
                        OP_CHAR | OP_CHARI if utf && c >= 0x80 => {
                            Item::Chars(prog.repeated_char(item_op, code, at)?)
                        }
                        OP_NOT | OP_NOTI if utf && c >= 0x80 => {
                            Item::Class(prog.char_class(item_op, code, at)?)
                        }
                        _ if !one_unit(item_op, c, utf, unicode_case) => return None,
                        _ => char_item(item_op, c),
                    };
                    repeat(item, ONE_TYP[r], min, max, RepMode::Max)?
                }
                OP_TYPESTAR..=OP_TYPEPOSUPTO => {
                    let r = usize::from(op - OP_TYPESTAR);
                    let (min, max, at) = counts(code, p, r);
                    let item = match reader::op(code, at) {
                        // php-pcre: repeats of properties.
                        t @ (OP_PROP | OP_NOTPROP) => prog.prop(t, code, at + 1, true)?,
                        OP_ANYBYTE if utf => return None,
                        t => type_item(t)?,
                    };
                    repeat(item, ONE_TYP[r], min, max, RepMode::Max)?
                }
                // php-pcre: extended classes, whose repeats are those of a
                // class.
                OP_CLASS | OP_NCLASS | OP_XCLASS => {
                    let (item, cr_at) = if op == OP_XCLASS {
                        let length = reader::link(code, p + 1);
                        let data = code.get(p + 1 + U::LINK_SIZE..p.checked_add(length)?)?;
                        let lists = U::as_bytes(re.char_lists)?;
                        let test = WideTest::XClass {
                            data: data.into(),
                            lists: lists.into(),
                            utf,
                        };
                        (Item::Class(prog.add_test(test)?), p + length)
                    } else {
                        let map: [u8; 32] = code.get(p + 1..p + 33)?.try_into().ok()?;
                        let wide = if op == OP_NCLASS { Wide::All } else { Wide::No };
                        (Item::Class(prog.add_class(map, wide)?), p + 33)
                    };
                    let cr = reader::op(code, cr_at);
                    match cr {
                        OP_CRSTAR..=OP_CRPOSRANGE => {
                            let i = usize::from(cr - OP_CRSTAR);
                            let (mut min, mut max) = (REP_MIN[i], REP_MAX[i]);
                            if matches!(cr, OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE) {
                                min = reader::imm2(code, cr_at + 1);
                                max = reader::imm2(code, cr_at + 3);
                                // A maximum of 0 is no maximum, pcre2_match.c, OP_CRRANGE.
                                if max == 0 {
                                    max = UNLIMITED;
                                }
                            }
                            repeat(item, REP_TYP[i], min, max, RepMode::MaxClass)?
                        }
                        _ => Inst::One(item),
                    }
                }
                OP_ALT => Inst::Alt {
                    ket: target(reader::group_end(code, p)?)?,
                    next: next_alt(p)?,
                },
                OP_KET | OP_KETRMAX | OP_KETRMIN | OP_KETRPOS => {
                    let link = reader::link(code, p + 1);
                    let bra = p.checked_sub(link).filter(|_| link != 0)?;
                    let bra_op = reader::op(code, bra);
                    if reader::group_end(code, bra)? != p {
                        return None;
                    }
                    if matches!(bra_op, OP_ASSERT..=OP_ASSERTBACK_NOT) {
                        // php-pcre: the end of an assertion.
                        if op != OP_KET {
                            return None;
                        }
                        prog.insts.push(Inst::AssertKet {
                            not: matches!(bra_op, OP_ASSERT_NOT | OP_ASSERTBACK_NOT),
                        });
                        continue;
                    }
                    // php-pcre: the ends of atomic, possessive and
                    // conditional groups. Another repeat of an atomic or a
                    // conditional group stays on the engine of the frames.
                    let (possessive, plain) = match bra_op {
                        OP_BRA | OP_CBRA | OP_SBRA | OP_SCBRA => (false, false),
                        OP_BRAPOS | OP_CBRAPOS | OP_SBRAPOS | OP_SCBRAPOS => (true, false),
                        OP_ONCE | OP_COND => (false, true),
                        _ => return None,
                    };
                    if possessive != (op == OP_KETRPOS) || (plain || bra == 0) && op != OP_KET {
                        return None;
                    }
                    let mut cap = 0;
                    if matches!(bra_op, OP_CBRA | OP_SCBRA | OP_CBRAPOS | OP_SCBRAPOS) {
                        let number = reader::imm2(code, bra + 1 + U::LINK_SIZE);
                        if number == 0 || number > u32::from(re.top_bracket) || p < condition {
                            return None;
                        }
                        cap = u16::try_from(number).ok()?;
                    }
                    if bra_op == OP_COND {
                        Inst::CondKet
                    } else if possessive || bra_op == OP_ONCE {
                        Inst::CutKet { cap }
                    } else {
                        Inst::Ket {
                            kind: op,
                            bra: target(bra)?,
                            cap,
                            pops: bra_op != OP_BRA,
                        }
                    }
                }
                OP_BRA if p == 0 => Inst::OuterBra { next: next_alt(p)? },
                OP_BRA => Inst::Bra { next: next_alt(p)? },
                OP_CBRA | OP_SBRA | OP_SCBRA => Inst::Group { next: next_alt(p)? },
                OP_BRAZERO => Inst::BraZero {
                    after: after_group(p + 1)?,
                },
                OP_BRAMINZERO => Inst::BraMinZero {
                    after: after_group(p + 1)?,
                },
                OP_SKIPZERO => Inst::SkipZero {
                    after: after_group(p + 1)?,
                },
                // php-pcre: assertions and the fixed moves back of their
                // branches.
                OP_ASSERT..=OP_ASSERTBACK_NOT => Inst::Assert {
                    next: next_alt(p)?,
                    ket: target(reader::group_end(code, p)?)?,
                    not: matches!(op, OP_ASSERT_NOT | OP_ASSERTBACK_NOT),
                },
                // php-pcre: atomic, possessive and conditional groups.
                OP_ONCE => Inst::Once {
                    next: next_alt(p)?,
                    ket: target(reader::group_end(code, p)?)?,
                },
                OP_BRAPOSZERO => continue,
                OP_BRAPOS | OP_CBRAPOS | OP_SBRAPOS | OP_SCBRAPOS => Inst::Possessive {
                    next: next_alt(p)?,
                    ket: target(reader::group_end(code, p)?)?,
                    zero: p > 0 && index[p - 1] == index[p],
                },
                OP_COND => {
                    let test = p + 1 + U::LINK_SIZE;
                    match reader::op(code, test) {
                        OP_CREF => {}
                        OP_ASSERT..=OP_ASSERTBACK_NOT => {
                            condition = condition.max(reader::group_end(code, test)?);
                        }
                        _ => return None,
                    }
                    Inst::Cond {
                        next: next_alt(p)?,
                        ket: target(reader::group_end(code, p)?)?,
                    }
                }
                OP_CREF => {
                    let number = reader::imm2(code, p + 1);
                    if number == 0 || number > u32::from(re.top_bracket) {
                        return None;
                    }
                    Inst::Cref(u16::try_from(number).ok()?)
                }
                // php-pcre: a back reference, which matches nothing when its
                // group is not set. The cases of Unicode stay on the engine
                // of the frames, and so does a repeat, whose opcode comes
                // next.
                OP_REF | OP_REFI => {
                    let number = reader::imm2(code, p + 1);
                    let caseless = op == OP_REFI;
                    if number == 0
                        || number > u32::from(re.top_bracket)
                        || re.overall_options & PCRE2_MATCH_UNSET_BACKREF != 0
                        || caseless && (unicode_case || reader::op(code, p + 3) != 0)
                    {
                        return None;
                    }
                    Inst::Ref {
                        group: u16::try_from(number).ok()?,
                        caseless,
                    }
                }
                OP_REVERSE => Inst::Reverse(reader::imm2(code, p + 1)),
                OP_FAIL => Inst::Fail,
                // php-pcre: the call of a group.
                OP_RECURSE => Inst::Leave {
                    group: target(reader::link(code, p + 1))?,
                },
                _ => return None,
            };
            prog.insts.push(inst);
        }
        // php-pcre: with a program, the pattern would count its searches
        // toward native code that it cannot get.
        if utf && prog.insts.iter().any(Inst::is_alone) {
            return None;
        }
        Some(prog)
    }

    /// The instructions, the first one at the start of the pattern.
    pub fn insts(&self) -> &[Inst] {
        &self.insts
    }

    /// php-pcre: whether the characters are those of UTF-8.
    pub fn utf(&self) -> bool {
        self.utf
    }

    /// php-pcre: the test of the class at an index on the characters above
    /// 255.
    pub fn wide(&self, class: u16) -> Option<Wide> {
        self.wides.get(usize::from(class)).copied()
    }

    /// php-pcre: the tests that native code calls back for.
    pub fn tests(&self) -> &[WideTest] {
        &self.tests
    }

    /// php-pcre: the character of `Item::Chars` at an index and its other
    /// case, the same twice for one case.
    pub fn chars(&self, n: u16) -> Option<[u32; 2]> {
        self.chars.get(usize::from(n)).copied()
    }

    /// php-pcre: the character of UTF-8 of the code at `at` and its other
    /// case after `OP_CHARI` or `OP_NOTI` and their repeats, the same
    /// twice after the others. The other case of a character from 128 on
    /// is that of Unicode, `UCD_OTHERCASE`, in the original.
    fn char_cases(op: u8, code: &[u8], at: usize) -> Option<[u32; 2]> {
        code.get(at)?;
        let mut end = at;
        let c = crate::utf::get_char_inc(code, &mut end, true);
        let other = match op {
            OP_CHARI | OP_NOTI if c >= 0x80 => crate::ucd::ucd_othercase(c),
            _ => c,
        };
        Some([c, other])
    }

    /// php-pcre: the class of a character from 128 on of `OP_CHARI`,
    /// `OP_NOT` or `OP_NOTI` in UTF mode, or of a repeat of the last two:
    /// the character and its other case, or every other character.
    fn char_class(&mut self, op: u8, code: &[u8], at: usize) -> Option<u16> {
        let chars = Self::char_cases(op, code, at)?;
        let test = WideTest::Chars {
            chars,
            has: op == OP_CHARI,
        };
        if chars.iter().any(|&c| c > 255) {
            return self.add_test(test);
        }
        let wide = if op == OP_CHARI { Wide::No } else { Wide::All };
        self.add_class(test.map(), wide)
    }

    /// php-pcre: the index of `Item::Chars` for a repeat of a character
    /// from 128 on of `OP_CHAR` or `OP_CHARI` in UTF mode.
    fn repeated_char(&mut self, op: u8, code: &[u8], at: usize) -> Option<u16> {
        let n = u16::try_from(self.chars.len()).ok()?;
        self.chars.push(Self::char_cases(op, code, at)?);
        Some(n)
    }

    /// php-pcre: a class of a map and its test above 255.
    fn add_class(&mut self, map: [u8; 32], wide: Wide) -> Option<u16> {
        let n = u16::try_from(self.classes.len()).ok()?;
        self.classes.push(map);
        self.wides.push(wide);
        Some(n)
    }

    /// php-pcre: a class of a test, which native code calls back for above
    /// 255.
    fn add_test(&mut self, test: WideTest) -> Option<u16> {
        let map = test.map();
        let k = u16::try_from(self.tests.len()).ok()?;
        self.tests.push(test);
        self.add_class(map, Wide::Test(k))
    }

    /// php-pcre: the class of `OP_PROP` or `OP_NOTPROP` with the type and
    /// the value of the property at `at`. A type that the interpreter
    /// refuses with an internal error has none, and so has one that a
    /// repeat refuses.
    fn prop(&mut self, op: u8, code: &[u8], at: usize, repeated: bool) -> Option<Item> {
        let (ptype, value) = (*code.get(at)?, *code.get(at + 1)?);
        super::property::has_prop(0, ptype, value)?;
        if repeated {
            super::repeat_prop::prop_min_resume_point(ptype)?;
        }
        let test = WideTest::Prop {
            ptype,
            value,
            has: op == OP_PROP,
        };
        Some(Item::Class(self.add_test(test)?))
    }

    /// The bitmaps of the classes, a bit for each character.
    pub fn classes(&self) -> &[[u8; 32]] {
        &self.classes
    }

    /// The code units that can start a match.
    pub fn first(&self) -> FirstUnits {
        self.first
    }

    /// The code unit that every match has after its first one, in its two
    /// cases, `PCRE2_LASTSET`.
    pub fn required(&self) -> Option<(u8, u8)> {
        self.required
    }

    /// What the program takes from its pattern.
    pub(crate) fn fit(&self) -> Fit {
        self.fit
    }

    /// Whether a search skips runs at the start of the pattern that the
    /// native code does not skip.
    pub(crate) fn skips_runs(&self) -> bool {
        self.skips_runs
    }

    /// The maps of the items whose runs a search skips after a failed try
    /// at their start, and whether a start right after a run fails too.
    pub fn runs(&self) -> (&[[u8; 32]], bool) {
        (&self.runs, self.run_single)
    }
}

/// The length of an instruction of the program in the code, or `None` for
/// an opcode that the program does not have. php-pcre: in UTF mode a
/// character has the code units after its first one as well.
fn length(code: &[u8], p: usize, utf: bool) -> Option<usize> {
    let op = reader::op(code, p);
    // php-pcre: the code units of a character at `at` after its first one.
    let extra = |at: usize| match utf {
        true => code.get(at).map_or(0, |&c| crate::utf::extra_units(c)),
        false => 0,
    };
    // php-pcre: the repeat of a class that ends at `end`.
    let class_repeat = |end: usize| match reader::op(code, end) {
        OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => 5,
        OP_CRSTAR..=OP_CRPOSRANGE => 1,
        _ => 0,
    };
    // php-pcre: the property of a repeat of a type, which takes two code
    // units more.
    let prop = |at: usize| 2 * usize::from(matches!(reader::op(code, at), OP_PROP | OP_NOTPROP));
    Some(match op {
        OP_END | OP_SOD | OP_SOM | OP_NOT_WORD_BOUNDARY | OP_WORD_BOUNDARY | OP_EODN | OP_EOD
        | OP_DOLL | OP_CIRC | OP_DOLLM | OP_CIRCM | OP_BRAZERO | OP_BRAMINZERO | OP_SKIPZERO => 1,
        OP_NOT_UCP_WORD_BOUNDARY | OP_UCP_WORD_BOUNDARY => 1,
        OP_NOT_DIGIT..=OP_ANYBYTE => 1,
        OP_PROP | OP_NOTPROP => 3,
        OP_CHAR..=OP_NOTI => 2 + extra(p + 1),
        OP_STAR..=OP_NOTPOSUPTOI => {
            let counted = 2 * usize::from(ONE_COUNT[usize::from((op - OP_STAR) % 13)] != 0);
            2 + counted + extra(p + 1 + counted)
        }
        OP_TYPESTAR..=OP_TYPEPOSUPTO => {
            let counted = 2 * usize::from(ONE_COUNT[usize::from(op - OP_TYPESTAR)] != 0);
            2 + counted + prop(p + 1 + counted)
        }
        OP_CLASS | OP_NCLASS => 33 + class_repeat(p + 33),
        OP_XCLASS => {
            let length = reader::link(code, p + 1);
            if length <= 1 + crate::config::LINK_SIZE {
                return None;
            }
            length + class_repeat(p + length)
        }
        OP_ALT | OP_KET | OP_KETRMAX | OP_KETRMIN | OP_BRA | OP_SBRA => 3,
        // php-pcre: assertions, `OP_REVERSE` and `OP_FAIL`.
        OP_ASSERT..=OP_ASSERTBACK_NOT => 3,
        OP_REVERSE => 3,
        OP_FAIL => 1,
        // php-pcre: atomic, possessive and conditional groups.
        OP_ONCE | OP_BRAPOS | OP_SBRAPOS | OP_KETRPOS | OP_COND | OP_CREF => 3,
        OP_CBRAPOS | OP_SCBRAPOS => 5,
        OP_BRAPOSZERO => 1,
        // php-pcre: back references.
        OP_REF => 3,
        OP_REFI => 4,
        // php-pcre: the call of a group.
        OP_RECURSE => 3,
        OP_CBRA | OP_SCBRA => 5,
        _ => return None,
    })
}

/// The counts of a repeat of a character or a type, and the place of its
/// item, after the count when it has one.
fn counts(code: &[u8], p: usize, r: usize) -> (u32, u32, usize) {
    let (mut min, mut max) = (ONE_MIN[r], ONE_MAX[r]);
    match ONE_COUNT[r] {
        0 => return (min, max, p + 1),
        2 => {
            max = reader::imm2(code, p + 1);
            min = max;
        }
        _ => max = reader::imm2(code, p + 1),
    }
    (min, max, p + 3)
}

/// A repeat, or `None` for counts out of order, which only damaged code
/// has. A greedy repeat takes `max_mode`.
fn repeat(item: Item, typ: u8, min: u32, max: u32, max_mode: RepMode) -> Option<Inst> {
    let mode = match typ {
        REPTYPE_MIN => RepMode::Min,
        REPTYPE_MAX => max_mode,
        _ => RepMode::Possessive,
    };
    (min <= max).then_some(Inst::Rep {
        item,
        mode,
        min,
        max,
    })
}

/// php-pcre: whether a character of `OP_CHAR` to `OP_NOTI` or of their
/// repeats is a test of one code unit. In UTF mode one from 128 on is a
/// character of several, whose tests come before this one, and the cases
/// of Unicode change the other case of one from 128 on, which stays on
/// the engine of the frames without UTF.
fn one_unit(op: u8, c: u8, utf: bool, unicode_case: bool) -> bool {
    c < 0x80 || !utf && !(unicode_case && matches!(op, OP_CHARI | OP_NOTI))
}

fn char_item(op: u8, c: u8) -> Item {
    match op {
        OP_CHAR => Item::Char(c),
        OP_CHARI => Item::CharI(c),
        OP_NOT => Item::Not(c),
        _ => Item::NotI(c),
    }
}

fn type_item(op: u8) -> Option<Item> {
    Some(match op {
        OP_NOT_DIGIT => Item::Ctype(CTYPE_DIGIT, false),
        OP_DIGIT => Item::Ctype(CTYPE_DIGIT, true),
        OP_NOT_WHITESPACE => Item::Ctype(CTYPE_SPACE, false),
        OP_WHITESPACE => Item::Ctype(CTYPE_SPACE, true),
        OP_NOT_WORDCHAR => Item::Ctype(CTYPE_WORD, false),
        OP_WORDCHAR => Item::Ctype(CTYPE_WORD, true),
        OP_ANY => Item::Any,
        OP_ALLANY | OP_ANYBYTE => Item::AllAny,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::compile;

    fn program(pattern: &str, options: u32) -> Option<Program> {
        let code = compile(pattern.as_bytes(), options, None).unwrap();
        Program::build(&code.real_code())
    }

    #[test]
    fn a_pattern_decodes_into_linked_instructions() {
        let prog = program("a(b|c)+?x*", PCRE2_NO_AUTO_POSSESS).unwrap();
        use Inst::*;
        assert_eq!(
            prog.insts(),
            [
                OuterBra { next: NONE },
                One(Item::Char(b'a')),
                Group { next: 4 },
                One(Item::Char(b'b')),
                Alt { ket: 6, next: NONE },
                One(Item::Char(b'c')),
                Ket {
                    kind: OP_KETRMIN,
                    bra: 2,
                    cap: 1,
                    pops: true
                },
                Rep {
                    item: Item::Char(b'x'),
                    mode: RepMode::Max,
                    min: 0,
                    max: UNLIMITED
                },
                Ket {
                    kind: OP_KET,
                    bra: 0,
                    cap: 0,
                    pops: false
                },
                End,
            ]
        );
    }

    #[test]
    fn repeats_keep_their_counts_and_modes() {
        let rep =
            |pattern: &str, i: usize| program(pattern, PCRE2_NO_AUTO_POSSESS).unwrap().insts()[i];
        let rep_of = |item, mode, min, max| Inst::Rep {
            item,
            mode,
            min,
            max,
        };
        // A range compiles to an exact count and a repeat of the rest.
        assert_eq!(
            rep("a{2,5}?", 1),
            rep_of(Item::Char(b'a'), RepMode::Max, 2, 2)
        );
        assert_eq!(
            rep("a{2,5}?", 2),
            rep_of(Item::Char(b'a'), RepMode::Min, 0, 3)
        );
        assert_eq!(
            rep("\\d{3,}+", 2),
            rep_of(
                Item::Ctype(CTYPE_DIGIT, true),
                RepMode::Possessive,
                0,
                UNLIMITED
            )
        );
        assert_eq!(
            rep("[ab]{2,}", 1),
            rep_of(Item::Class(0), RepMode::MaxClass, 2, UNLIMITED)
        );
        assert_eq!(
            rep("(?i)[^x]*+", 1),
            rep_of(Item::NotI(b'x'), RepMode::Possessive, 0, UNLIMITED)
        );
    }

    #[test]
    fn other_opcodes_and_options_leave_no_program() {
        for pattern in [
            // php-pcre: a back reference has a program unless it repeats;
            // the original's test had "(a)\\1" here.
            "(a)\\1+",
            // php-pcre: an assertion has a program unless it is not
            // atomic, or a branch of a lookbehind has a length that varies;
            // the original's test had "(?=a)" here.
            "(*napla:a)",
            "(?<=a{1,3})b",
            // php-pcre: an atomic or a conditional group has one unless it
            // repeats without a limit, and so has a condition on a group
            // or an assertion without captures; the original's test had
            // "(?>a)" here.
            "(?>a)*",
            "(?>a|b)+?",
            "(a)?(?(1)b|c)*",
            "(?(?=(a))ab|b)",
            "(?(?!(a))b|a)",
            "(?(R)a|b)",
            "(?(DEFINE)(a))b",
            "a\\Kb",
            "a(*THEN)b",
            "a(*ACCEPT)",
            "(?C1)a",
            "\\R",
        ] {
            assert!(program(pattern, 0).is_none(), "{pattern}");
        }
        // php-pcre: UTF mode and the properties of Unicode have programs,
        // but `\C` of UTF mode and the cases of Unicode above 127 without
        // UTF have none; the original had none for UTF and UCP.
        for (pattern, options) in [
            ("a\\C", PCRE2_UTF),
            ("\\C*", PCRE2_UTF),
            ("(?>a)b", PCRE2_UTF),
            ("(?:a|b)*+c", PCRE2_UTF),
            ("(?(?=a)a|b)", PCRE2_UTF),
            (r"(a)\1", PCRE2_UTF),
            ("(?i)\\xe9", PCRE2_UCP),
            ("(?i)[^\\xe9]", PCRE2_UCP),
            ("(?i)(a)\\1", PCRE2_UCP),
            ("(a)|b\\1", PCRE2_MATCH_UNSET_BACKREF),
            ("(?J)(?<n>a)|(?<n>b)\\k<n>", 0),
        ] {
            assert!(program(pattern, options).is_none(), "{pattern}");
        }
        // php-pcre: the call of a group has one that leaves the match to the
        // engine of the frames there; the original's test had it above.
        let calls = program("(a(?1)?b)", 0).unwrap();
        assert!(calls.insts().contains(&Inst::Leave { group: 1 }));
        for pattern in ["é+", "[^é]", "(?i)é", "(?i)[^é]*"] {
            assert!(program(pattern, PCRE2_UTF).is_some(), "{pattern}");
        }
        assert!(program("a", PCRE2_UTF).is_some());
        assert!(program("a", PCRE2_UCP).is_some());
        // php-pcre: `^` and `$` of multiline have a program, except `^`
        // with PCRE2_ALT_CIRCUMFLEX; the original's test expected none.
        assert!(program("^a$", PCRE2_MULTILINE).is_some());
        assert!(program("a$", PCRE2_MULTILINE | PCRE2_ALT_CIRCUMFLEX).is_some());
        assert!(program("^a", PCRE2_MULTILINE | PCRE2_ALT_CIRCUMFLEX).is_none());
        assert!(program("a", PCRE2_AUTO_CALLOUT).is_none());
    }

    // php-pcre: the decoding of assertions.
    #[test]
    fn assertions_decode_with_their_branches_and_moves_back() {
        let prog = program("(?<=ab|c)x(?!y|z)", 0).unwrap();
        use Inst::*;
        assert_eq!(
            prog.insts(),
            [
                OuterBra { next: NONE },
                Assert {
                    next: 5,
                    ket: 8,
                    not: false
                },
                Reverse(2),
                One(Item::Char(b'a')),
                One(Item::Char(b'b')),
                Alt { ket: 8, next: NONE },
                Reverse(1),
                One(Item::Char(b'c')),
                AssertKet { not: false },
                One(Item::Char(b'x')),
                Assert {
                    next: 12,
                    ket: 14,
                    not: true
                },
                One(Item::Char(b'y')),
                Alt {
                    ket: 14,
                    next: NONE
                },
                One(Item::Char(b'z')),
                AssertKet { not: true },
                Ket {
                    kind: OP_KET,
                    bra: 0,
                    cap: 0,
                    pops: false
                },
                End,
            ]
        );
        // Captures outside and inside the assertions keep the program.
        assert!(program("(a)(?=b)(?<!c)(?=(d))(?!(e))", 0).is_some());
    }

    // php-pcre: the decoding of atomic, possessive and conditional groups.
    #[test]
    fn groups_without_a_way_back_decode_with_their_branches() {
        use Inst::*;
        let prog = program("(?>a|b)(?:c)*+(d|e)++", 0).unwrap();
        assert_eq!(
            prog.insts()[1..14],
            [
                Once { next: 3, ket: 5 },
                One(Item::Char(b'a')),
                Alt { ket: 5, next: NONE },
                One(Item::Char(b'b')),
                CutKet { cap: 0 },
                Possessive {
                    next: NONE,
                    ket: 8,
                    zero: true
                },
                One(Item::Char(b'c')),
                CutKet { cap: 0 },
                Possessive {
                    next: 11,
                    ket: 13,
                    zero: false
                },
                One(Item::Char(b'd')),
                Alt {
                    ket: 13,
                    next: NONE
                },
                One(Item::Char(b'e')),
                CutKet { cap: 1 },
            ]
        );
        let prog = program("(a)?(?(1)b|c)(?(?!d).)", 0).unwrap();
        assert_eq!(
            prog.insts()[5..16],
            [
                Cond { next: 8, ket: 10 },
                Cref(1),
                One(Item::Char(b'b')),
                Alt {
                    ket: 10,
                    next: NONE
                },
                One(Item::Char(b'c')),
                CondKet,
                Cond {
                    next: NONE,
                    ket: 16
                },
                Assert {
                    next: NONE,
                    ket: 14,
                    not: true
                },
                One(Item::Char(b'd')),
                AssertKet { not: true },
                One(Item::Any),
            ]
        );
        assert_eq!(prog.insts()[16], CondKet);
        let prog = program("(a)\\1(?i)\\1", 0).unwrap();
        let of = |caseless| Ref { group: 1, caseless };
        assert_eq!(prog.insts()[4..6], [of(false), of(true)]);
        // One that may be left out has the instruction of any other group.
        assert_eq!(
            program("(?>a)?", 0).unwrap().insts()[1],
            BraZero { after: 5 }
        );
        assert!(program("(a)(?(1)b)??", 0).is_some());
    }

    // php-pcre: the decoding of UTF mode and of properties.
    #[test]
    fn utf_mode_decodes_cases_negations_and_repeats_above_127() {
        use Inst::*;
        let has = |prog: &Program, c: usize| prog.classes()[0][c / 8] >> (c % 8) & 1 == 1;
        // A caseless character is the class of its two cases.
        let prog = program("(?i)é", PCRE2_UTF).unwrap();
        assert_eq!(prog.insts()[1], One(Item::Class(0)));
        assert!(has(&prog, 0xe9) && has(&prog, 0xc9) && !has(&prog, usize::from(b'e')));
        assert_eq!(prog.wide(0), Some(Wide::No));
        // A negated one is the class of the others, and a case above 255
        // calls back.
        let prog = program("[^é]", PCRE2_UTF).unwrap();
        assert!(!has(&prog, 0xe9) && has(&prog, 0xc9) && has(&prog, usize::from(b'a')));
        assert_eq!(prog.wide(0), Some(Wide::All));
        let prog = program("(?i)[^Ⱥ]+", PCRE2_UTF | PCRE2_NO_AUTO_POSSESS).unwrap();
        assert!(matches!(
            prog.insts()[1],
            Rep {
                item: Item::Class(0),
                mode: RepMode::Max,
                min: 1,
                ..
            }
        ));
        assert_eq!(prog.wide(0), Some(Wide::Test(0)));
        let test = WideTest::Chars {
            chars: [0x23a, 0x2c65],
            has: false,
        };
        assert_eq!(prog.tests(), std::slice::from_ref(&test));
        assert!(!test.matches(0x2c65) && !test.matches(0x23a) && test.matches(0x2c66));
        // A repeated character compares its code units and those of its
        // other case, which may have another number of them.
        let prog = program("é+", PCRE2_UTF | PCRE2_NO_AUTO_POSSESS).unwrap();
        assert_eq!(
            prog.insts()[1],
            Rep {
                item: Item::Chars(0),
                mode: RepMode::Max,
                min: 1,
                max: UNLIMITED
            }
        );
        assert_eq!(prog.chars(0), Some([0xe9, 0xe9]));
        let prog = program("(?i)ⱥ*?", PCRE2_UTF).unwrap();
        assert_eq!(
            prog.insts()[1],
            Rep {
                item: Item::Chars(0),
                mode: RepMode::Min,
                min: 0,
                max: UNLIMITED
            }
        );
        assert_eq!(prog.chars(0), Some([0x2c65, 0x23a]));
        assert_eq!(prog.chars(1), None);
    }

    #[test]
    fn utf_mode_decodes_characters_classes_and_properties() {
        use Inst::*;
        let utf = PCRE2_UTF | PCRE2_UCP;
        // A character of two code units is a test of each.
        let prog = program("é", utf).unwrap();
        assert!(prog.utf());
        assert_eq!(
            &prog.insts()[1..3],
            [One(Item::Char(0xc3)), One(Item::Char(0xa9))]
        );
        assert!(!program("é", 0).unwrap().utf());
        // A negated class takes every character above 255, a class none.
        let prog = program("[^ab][a-z]", PCRE2_UTF).unwrap();
        assert_eq!(prog.wide(0), Some(Wide::All));
        assert_eq!(prog.wide(1), Some(Wide::No));
        // A property and an extended class call back above 255, and their
        // maps have the characters below 256.
        let prog = program("\\p{L}+[\\x{100}-\\x{200}\\d]", utf).unwrap();
        assert!(matches!(
            prog.insts()[1],
            Rep {
                item: Item::Class(0),
                mode: RepMode::Max,
                ..
            }
        ));
        assert_eq!(prog.wide(0), Some(Wide::Test(0)));
        assert_eq!(prog.wide(1), Some(Wide::Test(1)));
        let has = |n: usize, c: usize| prog.classes()[n][c / 8] >> (c % 8) & 1 == 1;
        assert!(has(0, usize::from(b'a')) && has(0, 0xe9) && !has(0, usize::from(b'1')));
        assert!(has(1, usize::from(b'7')) && !has(1, usize::from(b'a')));
        let [letters, class] = prog.tests() else {
            panic!("{:?}", prog.tests());
        };
        assert!(letters.matches(0x3b1) && !letters.matches(0x2028));
        assert!(class.matches(0x150) && class.matches(0x663) && !class.matches(0x250));
        assert!(class.matches_at("x\u{663}".as_bytes(), 1));
        // A word boundary of Unicode tests its own class.
        let prog = program("\\b", utf).unwrap();
        assert_eq!(
            prog.insts()[1],
            Boundary {
                boundary: true,
                class: 0
            }
        );
        assert_eq!(prog.tests(), [WideTest::Word]);
        // Without UCP the word characters are those of the tables.
        let prog = program("\\B", PCRE2_UTF).unwrap();
        assert_eq!(prog.wide(0), Some(Wide::No));
        assert_eq!(
            prog.classes()[0][usize::from(b'_') / 8] >> (b'_' % 8) & 1,
            1
        );
    }

    #[test]
    fn a_program_stops_fitting_after_a_change_of_options() {
        let mut code = compile(b"ab", 0, None).unwrap();
        let fit = Program::build(&code.real_code()).unwrap().fit();
        assert!(fit.fits(&code.real_code()));
        code.allow_invalid_utf();
        assert!(!fit.fits(&code.real_code()));
    }
}
