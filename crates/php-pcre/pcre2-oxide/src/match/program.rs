//! The code of a pattern decoded for native code.
//!
//! A pattern of the common opcodes of 8-bit code without UTF is decoded once
//! into a vector of instructions whose links are indexes. A native engine
//! runs the instructions in the order of `match()` in pcre2_match.c. A
//! pattern with any other opcode has no program and always runs in the
//! engine of the frames.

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
    /// `OP_NCLASS`.
    Class(u16),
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
    // php-pcre: the assertions without captures inside, `OP_REVERSE` and
    // `OP_FAIL`, which the original leaves to the engine of the frames.
    /// `OP_ASSERT`, `OP_ASSERTBACK`, `OP_ASSERT_NOT` and
    /// `OP_ASSERTBACK_NOT`, which make a frame of a group for each branch.
    /// No capture is inside.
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
            && re.overall_options & (PCRE2_UTF | PCRE2_UCP | PCRE2_MATCH_INVALID_UTF) == 0
            && re.flags & (PCRE2_HASTHEN | PCRE2_HASACCEPT) == 0
    }
}

impl Program {
    /// Decodes the code of a pattern, or gives `None` when it has an
    /// opcode that only the engine of the frames runs.
    pub fn build<U: CodeUnit>(re: &RealCode<'_, U>) -> Option<Program> {
        let fit = Fit {
            code_len: re.code.len(),
            top_bracket: re.top_bracket,
        };
        if !fit.fits(re) {
            return None;
        }
        let code = U::as_bytes(re.code)?;
        if reader::op(code, 0) != OP_BRA {
            return None;
        }

        // The first pass finds where the instructions start.
        let mut index = vec![NONE; code.len()];
        let mut starts = Vec::new();
        let mut pos = 0;
        loop {
            *index.get_mut(pos)? = u32::try_from(starts.len()).ok().filter(|&i| i != NONE)?;
            starts.push(pos);
            if starts.len() > MAX_INSTS {
                return None;
            }
            if reader::op(code, pos) == OP_END {
                break;
            }
            pos = pos.checked_add(length(code, pos)?)?;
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
            if !matches!(reader::op(code, pos), OP_BRA | OP_CBRA | OP_SBRA | OP_SCBRA) {
                return None;
            }
            target(reader::group_end(code, pos)? + 1 + U::LINK_SIZE)
        };

        let runs = super::leads::native_runs(re);
        let units = StartUnits::of(*re, false, false);
        let optimized = re.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE != 0;
        let mut prog = Program {
            first: units.program(re.header),
            required: units
                .required
                .filter(|_| optimized)
                .map(|(cu, cu2)| (cu as u8, cu2 as u8)),
            insts: Vec::with_capacity(starts.len()),
            classes: Vec::new(),
            fit,
            skips_runs: runs.is_err(),
            runs: Vec::new(),
            run_single: false,
        };
        if let Ok((maps, single)) = runs {
            (prog.runs, prog.run_single) = (maps, single);
        }
        // php-pcre: the assertions around the instruction, inside which a
        // capture stays on the engine of the frames.
        let mut asserts = 0u32;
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
                OP_NOT_WORD_BOUNDARY => Inst::WordBoundary(false),
                OP_WORD_BOUNDARY => Inst::WordBoundary(true),
                OP_NOT_DIGIT..=OP_ANYBYTE => Inst::One(type_item(op)?),
                OP_CHAR..=OP_NOTI => Inst::One(char_item(op, reader::op(code, p + 1))),
                OP_STAR..=OP_NOTPOSUPTOI => {
                    let r = usize::from((op - OP_STAR) % 13);
                    let item_op = OP_CHAR + (op - OP_STAR) / 13;
                    let (min, max, at) = counts(code, p, r);
                    let item = char_item(item_op, reader::op(code, at));
                    repeat(item, ONE_TYP[r], min, max, RepMode::Max)?
                }
                OP_TYPESTAR..=OP_TYPEPOSUPTO => {
                    let r = usize::from(op - OP_TYPESTAR);
                    let (min, max, at) = counts(code, p, r);
                    repeat(
                        type_item(reader::op(code, at))?,
                        ONE_TYP[r],
                        min,
                        max,
                        RepMode::Max,
                    )?
                }
                OP_CLASS | OP_NCLASS => {
                    let map: [u8; 32] = code.get(p + 1..p + 33)?.try_into().ok()?;
                    let item = Item::Class(u16::try_from(prog.classes.len()).ok()?);
                    prog.classes.push(map);
                    let cr = reader::op(code, p + 33);
                    match cr {
                        OP_CRSTAR..=OP_CRPOSRANGE => {
                            let i = usize::from(cr - OP_CRSTAR);
                            let (mut min, mut max) = (REP_MIN[i], REP_MAX[i]);
                            if matches!(cr, OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE) {
                                min = reader::imm2(code, p + 34);
                                max = reader::imm2(code, p + 36);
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
                OP_KET | OP_KETRMAX | OP_KETRMIN => {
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
                        asserts = asserts.checked_sub(1)?;
                        prog.insts.push(Inst::AssertKet {
                            not: matches!(bra_op, OP_ASSERT_NOT | OP_ASSERTBACK_NOT),
                        });
                        continue;
                    }
                    if !matches!(bra_op, OP_BRA | OP_CBRA | OP_SBRA | OP_SCBRA)
                        || (bra == 0 && op != OP_KET)
                    {
                        return None;
                    }
                    let mut cap = 0;
                    if matches!(bra_op, OP_CBRA | OP_SCBRA) {
                        let number = reader::imm2(code, bra + 1 + U::LINK_SIZE);
                        // php-pcre: a capture inside an assertion stays on
                        // the engine of the frames.
                        if number == 0 || number > u32::from(re.top_bracket) || asserts > 0 {
                            return None;
                        }
                        cap = u16::try_from(number).ok()?;
                    }
                    Inst::Ket {
                        kind: op,
                        bra: target(bra)?,
                        cap,
                        pops: bra_op != OP_BRA,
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
                OP_ASSERT..=OP_ASSERTBACK_NOT => {
                    asserts += 1;
                    Inst::Assert {
                        next: next_alt(p)?,
                        ket: target(reader::group_end(code, p)?)?,
                        not: matches!(op, OP_ASSERT_NOT | OP_ASSERTBACK_NOT),
                    }
                }
                OP_REVERSE => Inst::Reverse(reader::imm2(code, p + 1)),
                OP_FAIL => Inst::Fail,
                _ => return None,
            };
            prog.insts.push(inst);
        }
        Some(prog)
    }

    /// The instructions, the first one at the start of the pattern.
    pub fn insts(&self) -> &[Inst] {
        &self.insts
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
/// an opcode that the program does not have.
fn length(code: &[u8], p: usize) -> Option<usize> {
    let op = reader::op(code, p);
    Some(match op {
        OP_END | OP_SOD | OP_SOM | OP_NOT_WORD_BOUNDARY | OP_WORD_BOUNDARY | OP_EODN | OP_EOD
        | OP_DOLL | OP_CIRC | OP_DOLLM | OP_CIRCM | OP_BRAZERO | OP_BRAMINZERO | OP_SKIPZERO => 1,
        OP_NOT_DIGIT..=OP_ANYBYTE => 1,
        OP_CHAR..=OP_NOTI => 2,
        OP_STAR..=OP_NOTPOSUPTOI => {
            2 + 2 * usize::from(ONE_COUNT[usize::from((op - OP_STAR) % 13)] != 0)
        }
        OP_TYPESTAR..=OP_TYPEPOSUPTO => {
            2 + 2 * usize::from(ONE_COUNT[usize::from(op - OP_TYPESTAR)] != 0)
        }
        OP_CLASS | OP_NCLASS => {
            33 + match reader::op(code, p + 33) {
                OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => 5,
                OP_CRSTAR..=OP_CRPOSRANGE => 1,
                _ => 0,
            }
        }
        OP_ALT | OP_KET | OP_KETRMAX | OP_KETRMIN | OP_BRA | OP_SBRA => 3,
        // php-pcre: assertions, `OP_REVERSE` and `OP_FAIL`.
        OP_ASSERT..=OP_ASSERTBACK_NOT => 3,
        OP_REVERSE => 3,
        OP_FAIL => 1,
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
            "(a)\\1",
            // php-pcre: an assertion has a program unless a capture is
            // inside it, it is not atomic, or a branch of a lookbehind has
            // a length that varies; the original's test had "(?=a)" here.
            "(?=a(b))",
            "(?!(?:(a)|b))",
            "(*napla:a)",
            "(?<=a{1,3})b",
            "(?>a)",
            "a(*THEN)b",
            "a(*ACCEPT)",
            "(?C1)a",
            "\\R",
        ] {
            assert!(program(pattern, 0).is_none(), "{pattern}");
        }
        assert!(program("a", PCRE2_UTF).is_none());
        assert!(program("a", PCRE2_UCP).is_none());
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
        let prog = program("(?<=ab|c)x(?!y|(z))", 0);
        assert!(prog.is_none(), "a capture inside a negative assertion");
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
        // A capture outside the assertions keeps the program.
        assert!(program("(a)(?=b)(?<!c)", 0).is_some());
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
