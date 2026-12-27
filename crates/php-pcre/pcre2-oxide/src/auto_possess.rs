//! Changes repeats into possessive repeats where the item that follows
//! cannot match what the repeat matches. After pcre2_auto_possess.c.

use crate::code_unit::get_char_inc;
use crate::code_unit::CodeUnit;
use crate::internal::*;
use crate::levels::NoMemory;
use crate::levels::{on_demand, Levels, NoBlocks};
use crate::reader;
use crate::xclass::{is_hspace, is_vspace};

/// The count of values that an item keeps after its opcode and its flag,
/// `MAX_LIST` of the original less two. The generator of the Unicode
/// tables keeps the sets of other cases within it.
const MAX_DATA: usize = 6;

/// How many checks of a following item one pattern may take. Beyond it the
/// rest of the pattern stays as it is.
const REC_LIMIT: i32 = 1000;

const FIRST_AUTOTAB_OP: u8 = OP_NOT_DIGIT;
const LAST_AUTOTAB_LEFT_OP: u8 = OP_EXTUNI;
const LAST_AUTOTAB_RIGHT_OP: u8 = OP_DOLLM;

const APTROWS: usize = (LAST_AUTOTAB_LEFT_OP - FIRST_AUTOTAB_OP + 1) as usize;
const APTCOLS: usize = (LAST_AUTOTAB_RIGHT_OP - FIRST_AUTOTAB_OP + 1) as usize;

/// Tells whether a repeated character type on the left can become
/// possessive before the character type on the top, `autoposstab`. The
/// second value of the first row means that `\D+\d` can become `\D++\d`.
/// The rows and columns of the properties are zero, they are handled apart.
/// The last four columns are items that cannot be repeated.
#[rustfmt::skip]
static AUTOPOSSTAB: [[u8; APTCOLS]; APTROWS] = [
//   \D \d \S \s \W \w  . .+ \C \P \p \R \H \h \V \v \X \Z \z  $ $M
    [0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0], // \D
    [1, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 0, 1, 1, 1, 1], // \d
    [0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 0, 1, 1, 1, 1], // \S
    [0, 1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0], // \s
    [0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0], // \W
    [0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 0, 1, 1, 1, 1], // \w
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0], // .
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0], // .+
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0], // \C
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], // \P
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], // \p
    [0, 1, 0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0], // \R
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0], // \H
    [0, 1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 1, 1, 0, 0, 1, 0, 0, 1, 0, 0], // \h
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 1, 0, 0], // \V
    [0, 1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 1, 0, 0], // \v
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0], // \X
];

/// The count of property types that can stand outside a class,
/// `PT_TABSIZE`.
const PT_TABSIZE: usize = PT_ANY as usize;

/// How two adjacent properties are compared, `propposstab`. The repeated
/// one selects the row.
///
/// - 0: never possessive.
/// - 1: the groups of characters are distinct, possessive if both are `\p`.
/// - 2: compare the categories of the same kind.
/// - 3: possessive if one is `\p` and the other `\P`.
/// - 4, 5: a general category on the left or the right against a
///   particular one.
/// - 6, 7, 8: alphanumeric, space or word on the left against a general
///   category.
/// - 9, 10, 11: the same on the right.
/// - 12, 13, 14: alphanumeric, space or word on the left against a
///   particular category.
/// - 15, 16, 17: the same on the right.
#[rustfmt::skip]
static PROPPOSSTAB: [[u8; PT_TABSIZE]; PT_TABSIZE] = [
//  LAMP GC  PC  SC  SCX ALNUM SPACE PXSPACE WORD CLIST UCNC BIDICL BOOL
    [3,  0,  0,  0,  0,    3,    1,      1,   0,    0,   0,    0,    0], // PT_LAMP
    [0,  2,  4,  0,  0,    9,   10,     10,  11,    0,   0,    0,    0], // PT_GC
    [0,  5,  2,  0,  0,   15,   16,     16,  17,    0,   0,    0,    0], // PT_PC
    [0,  0,  0,  2,  2,    0,    0,      0,   0,    0,   0,    0,    0], // PT_SC
    [0,  0,  0,  2,  2,    0,    0,      0,   0,    0,   0,    0,    0], // PT_SCX
    [3,  6, 12,  0,  0,    3,    1,      1,   0,    0,   0,    0,    0], // PT_ALNUM
    [1,  7, 13,  0,  0,    1,    3,      3,   1,    0,   0,    0,    0], // PT_SPACE
    [1,  7, 13,  0,  0,    1,    3,      3,   1,    0,   0,    0,    0], // PT_PXSPACE
    [0,  8, 14,  0,  0,    0,    1,      1,   3,    0,   0,    0,    0], // PT_WORD
    [0,  0,  0,  0,  0,    0,    0,      0,   0,    0,   0,    0,    0], // PT_CLIST
    [0,  0,  0,  0,  0,    0,    0,      0,   0,    0,   3,    0,    0], // PT_UCNC
    [0,  0,  0,  0,  0,    0,    0,      0,   0,    0,   0,    0,    0], // PT_BIDICL
    [0,  0,  0,  0,  0,    0,    0,      0,   0,    0,   0,    0,    0], // PT_BOOL
];

/// Tells whether a particular category, on the top, is outside a general
/// category, on the left, `catposstab`.
#[rustfmt::skip]
static CATPOSSTAB: [[u8; 30]; 7] = [
//   Cc Cf Cn Co Cs Ll Lm Lo Lt Lu Mc Me Mn Nd Nl No Pc Pd Pe Pf Pi Po Ps Sc Sk Sm So Zl Zp Zs
    [0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1], // C
    [1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1], // L
    [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1], // M
    [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1], // N
    [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1], // P
    [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 1, 1, 1], // S
    [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0], // Z
];

/// The categories that the special properties ALNUM, SPACE and WORD stand
/// for, `posspropstab`. The first two of a row are general categories that
/// the property includes. The third and the fourth are a general and a
/// particular category that have some of its characters and others too.
static POSSPROPSTAB: [[u8; 4]; 3] = [
    [UCP_L, UCP_N, UCP_N, UCP_NL], // ALNUM, 3rd and 4th values redundant
    [UCP_Z, UCP_Z, UCP_C, UCP_CC], // SPACE and PXSPACE, 2nd value redundant
    [UCP_L, UCP_N, UCP_P, UCP_PO], // WORD
];

/// What the pass needs to know about a pattern, from `compile_block` of
/// the original.
pub(crate) struct AutoPossess<'a, U: CodeUnit> {
    pub utf: bool,
    pub ucp: bool,
    /// The pattern calls a group as a subroutine.
    pub had_recurse: bool,
    /// The pattern calls the whole pattern.
    pub had_whole_pattern_recurse: bool,
    /// The table that flips the case of a character.
    pub fcc: &'a [u8],
    /// The maps of the characters of each type.
    pub cbits: &'a [u8],
    /// The table of character types.
    pub ctypes: &'a [u8],
    /// The lists of characters of the classes, which end where the code
    /// starts.
    pub char_lists: &'a [U],
}

/// An item that can take part in the check, `list` of the original.
#[derive(Clone, Copy)]
struct Item {
    /// The opcode without its repeat, `list[0]`.
    op: u8,
    /// For the repeated item, whether its repeat is greedy. For an item
    /// that follows, whether it can match an empty string. `list[1]`.
    flag: bool,
    /// `list[2]` and the values after it. For a character they are the
    /// character and its other cases, ended by `NOTACHAR`. For a property
    /// they are its type and its value. For a class they are the distances
    /// from its end back to its data and back to its repeat.
    data: [u32; MAX_DATA],
}

impl Item {
    /// The characters of an item for a character. The first one always
    /// counts, as the original checks for the end after it with `do ...
    /// while`. In 32 bits it can be 0xffffffff, which is `NOTACHAR`.
    fn chars(&self) -> impl Iterator<Item = u32> + '_ {
        std::iter::once(self.data[0]).chain(
            self.data[1..]
                .iter()
                .copied()
                .take_while(|&c| c != NOTACHAR),
        )
    }
}

/// What the look at one following item gives.
enum Step {
    /// The repeat cannot become possessive.
    Fail,
    /// The repeat can become possessive on this path.
    Pass,
    /// The following item may match nothing, so the one after it counts
    /// too.
    Next,
    /// A group follows. Each of its branches is checked. The value is the
    /// index of the end of the first branch.
    Branches(usize),
    /// A group that may be skipped follows. The value is the index of the
    /// item after the group.
    Skipped(usize),
}

/// The original checks the branches of a group and the item after an
/// optional group by a call of itself. The port keeps what is left to do
/// after such a check in a list, so that a long pattern does not use up
/// the stack.
#[derive(Clone, Copy)]
enum Resume {
    /// The next branch of a group, after the branch that ends at the index.
    /// The check of the branches sets `entered` again.
    Branch { end: usize },
    /// The inside of an optional group, which starts at the index.
    Inside { code: usize, entered: bool },
}

/// Where a look at what follows a repeat is, the variables of the loop of
/// `compare_opcodes` of the original. A look that stops for an array of
/// its list goes on from them.
#[derive(Clone, Copy)]
struct Look {
    code: usize,
    entered: bool,
    /// The end of the branch before the one to check next, inside a group
    /// whose branches are being checked.
    branch: Option<usize>,
    /// The item after the optional group whose inside starts at `code`.
    skipped: Option<usize>,
}

/// The value of the free places of the list.
impl Default for Resume {
    fn default() -> Self {
        Resume::Branch { end: 0 }
    }
}

/// The count of checks in one array of the list of checks that wait. All
/// 32 arrays have room for more of them than the limit of 1000 lets wait.
const PENDING_ARRAY: usize = 32;

/// The checks that wait, the last one on top.
type Pending<'p> = Levels<'p, Resume, NoBlocks, PENDING_ARRAY>;

fn pass_if(condition: bool) -> Step {
    if condition {
        Step::Pass
    } else {
        Step::Fail
    }
}

/// The base opcode of a repeat of a single character or character type,
/// `get_repeat_base`. Another opcode is given back as it is.
fn get_repeat_base(c: u8) -> u8 {
    if c > OP_TYPEPOSUPTO {
        c
    } else if c >= OP_TYPESTAR {
        OP_TYPESTAR
    } else if c >= OP_NOTSTARI {
        OP_NOTSTARI
    } else if c >= OP_NOTSTAR {
        OP_NOTSTAR
    } else if c >= OP_STARI {
        OP_STARI
    } else {
        OP_STAR
    }
}

/// Tells whether a repeat before a property can become possessive when the
/// repeated item is the character, `check_char_prop`.
fn check_char_prop(c: u32, ptype: u32, pdata: u32, negated: bool) -> bool {
    let prop = get_ucd(c);
    let chartype = u32::from(prop.chartype);
    let gentype = UCP_GENTYPE
        .get(usize::from(prop.chartype))
        .copied()
        .unwrap_or(UCP_C);
    let Ok(ptype) = u8::try_from(ptype) else {
        return false;
    };

    match ptype {
        PT_LAMP => matches!(prop.chartype, UCP_LU | UCP_LL | UCP_LT) == negated,
        PT_GC => (pdata == u32::from(gentype)) == negated,
        PT_PC => (pdata == chartype) == negated,
        PT_SC => (pdata == u32::from(prop.script)) == negated,
        PT_SCX => {
            let ok = pdata == u32::from(prop.script)
                || UCD_SCRIPT_SETS
                    .get(prop.scriptx()..)
                    .is_some_and(|map| mapbit(map, pdata));
            ok == negated
        }
        PT_ALNUM => (gentype == UCP_L || gentype == UCP_N) == negated,

        // The space of Perl and the space of POSIX are the same set.
        PT_SPACE | PT_PXSPACE => {
            if is_hspace(c) || is_vspace(c) {
                negated
            } else {
                (gentype == UCP_Z) == negated
            }
        }
        PT_WORD => (gentype == UCP_L || gentype == UCP_N || c == u32::from(b'_')) == negated,
        PT_CLIST => {
            let set = UCD_CASELESS_SETS.get(usize::from(prop.caseset)..);
            for &other in set.unwrap_or(&[]) {
                if c < other {
                    return !negated;
                }
                if c == other {
                    return negated;
                }
            }
            false
        }

        // The original has not thought PT_BIDICL and PT_BOOL through.
        _ => false,
    }
}

/// The code of a pattern with what the pass knows about the pattern.
struct Scan<'a, U: CodeUnit> {
    code: &'a [U],
    cb: &'a AutoPossess<'a, U>,
}

impl<U: CodeUnit> Scan<'_, U> {
    /// The code unit at an index. Past the end it is the opcode that ends
    /// the code.
    fn op(&self, index: usize) -> u8 {
        reader::op(self.code, index)
    }

    fn link(&self, index: usize) -> usize {
        reader::link(self.code, index)
    }

    fn imm2(&self, index: usize) -> usize {
        reader::imm2(self.code, index) as usize
    }

    /// Steps over the branches of a group, from the end of one branch to
    /// the end of the group. A link of zero is damaged code.
    fn skip_branches(&self, code: usize) -> Option<usize> {
        reader::group_end(self.code, code)
    }

    /// Reads the item at an index, if it is one that can take part in the
    /// check, and gives the index after it. `get_chr_property_list` of the
    /// original.
    fn chr_property_list(&self, mut code: usize) -> Option<(Item, usize)> {
        let mut c = self.op(code);
        let mut item = Item {
            op: c,
            flag: false,
            data: [NOTACHAR; MAX_DATA],
        };
        code += 1;

        if (OP_STAR..=OP_TYPEPOSUPTO).contains(&c) {
            let base = get_repeat_base(c);
            c -= base - OP_STAR;

            if matches!(c, OP_UPTO | OP_MINUPTO | OP_EXACT | OP_POSUPTO) {
                code += U::IMM2_SIZE;
            }
            item.flag = !matches!(c, OP_PLUS | OP_MINPLUS | OP_EXACT | OP_POSPLUS);

            item.op = match base {
                OP_STAR => OP_CHAR,
                OP_STARI => OP_CHARI,
                OP_NOTSTAR => OP_NOT,
                OP_NOTSTARI => OP_NOTI,
                _ => {
                    code += 1;
                    self.op(code - 1)
                }
            };
            c = item.op;
        }

        match c {
            OP_NOT_DIGIT | OP_DIGIT | OP_NOT_WHITESPACE | OP_WHITESPACE | OP_NOT_WORDCHAR
            | OP_WORDCHAR | OP_ANY | OP_ALLANY | OP_ANYNL | OP_NOT_HSPACE | OP_HSPACE
            | OP_NOT_VSPACE | OP_VSPACE | OP_EXTUNI | OP_EODN | OP_EOD | OP_DOLL | OP_DOLLM => {
                Some((item, code))
            }

            OP_CHAR | OP_NOT => {
                if code >= self.code.len() {
                    return None;
                }
                item.data[0] = get_char_inc(self.code, &mut code, self.cb.utf);
                Some((item, code))
            }

            OP_CHARI | OP_NOTI => {
                if code >= self.code.len() {
                    return None;
                }
                item.op = if c == OP_CHARI { OP_CHAR } else { OP_NOT };
                let chr = get_char_inc(self.code, &mut code, self.cb.utf);
                item.data[0] = chr;

                let other = if chr < 128 || (chr < 256 && !self.cb.utf && !self.cb.ucp) {
                    self.cb.fcc.get(chr as usize).map_or(chr, |&c| u32::from(c))
                } else {
                    ucd_othercase(chr)
                };

                // The other case might be the same value.
                if chr != other {
                    item.data[1] = other;
                }
                Some((item, code))
            }

            OP_PROP | OP_NOTPROP => {
                let ptype = self.op(code);
                let pdata = self.op(code + 1);
                code += 2;
                if ptype != PT_CLIST {
                    item.data[0] = u32::from(ptype);
                    item.data[1] = u32::from(pdata);
                    return Some((item, code));
                }

                // A set of other cases becomes a list of characters, when
                // the list has the room for it.
                let set = UCD_CASELESS_SETS.get(usize::from(pdata)..).unwrap_or(&[]);
                let length = set.iter().position(|&c| c == NOTACHAR)?;
                if length >= MAX_DATA {
                    item.data[0] = u32::from(self.op(code));
                    item.data[1] = u32::from(self.op(code + 1));
                    return Some((item, code));
                }
                item.data[..length].copy_from_slice(&set[..length]);
                item.op = if c == OP_PROP { OP_CHAR } else { OP_NOT };
                Some((item, code))
            }

            OP_NCLASS | OP_CLASS | OP_XCLASS | OP_ECLASS => {
                let mut end = if c == OP_XCLASS || c == OP_ECLASS {
                    (code + self.link(code))
                        .checked_sub(1)
                        .filter(|&end| end > code)?
                } else {
                    code + U::CLASS_MAP_SIZE
                };
                let class_end = end;

                match self.op(end) {
                    OP_CRSTAR | OP_CRMINSTAR | OP_CRQUERY | OP_CRMINQUERY | OP_CRPOSSTAR
                    | OP_CRPOSQUERY => {
                        item.flag = true;
                        end += 1;
                    }
                    OP_CRPLUS | OP_CRMINPLUS | OP_CRPOSPLUS => end += 1,
                    OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => {
                        item.flag = self.imm2(end + 1) == 0;
                        end += 1 + 2 * U::IMM2_SIZE;
                    }
                    _ => {}
                }
                item.data[0] = u32::try_from(end - code).ok()?;
                item.data[1] = u32::try_from(end - class_end).ok()?;
                Some((item, end))
            }

            _ => None, // Opcode not accepted
        }
    }

    /// The index of the data of a class, from the index after the class
    /// and its repeat. For a class with a map alone it is the map.
    fn class_data(&self, item: &Item, end: usize) -> Option<usize> {
        end.checked_sub(item.data[0] as usize)
    }

    /// The 32 bytes of a map at an index of the code, in the order of
    /// memory.
    fn map(&self, index: usize) -> Option<[u8; 32]> {
        let units = self
            .code
            .get(index..index.checked_add(U::CLASS_MAP_SIZE)?)?;
        let mut bytes = [0; 32];
        for (k, byte) in bytes.iter_mut().enumerate() {
            *byte = U::byte_of(units, k)?;
        }
        Some(bytes)
    }

    /// Tells whether an item that is no character can match a character.
    /// The second part of `compare_opcodes` of the original, for a small
    /// list of characters on one side. `end` is the index after the item.
    fn can_match(&self, chr: u32, other: &Item, end: usize) -> bool {
        let ctype = |bit: u8| {
            self.cb
                .ctypes
                .get(chr as usize)
                .is_some_and(|types| types & bit != 0)
        };

        match other.op {
            OP_CHAR => other.chars().any(|c| c == chr),
            OP_NOT => !other.chars().any(|c| c == chr),

            // These opcodes are generated only without PCRE2_UCP. With it
            // `\d` and the like become properties.
            OP_DIGIT => chr < 256 && ctype(CTYPE_DIGIT),
            OP_NOT_DIGIT => chr > 255 || !ctype(CTYPE_DIGIT),
            OP_WHITESPACE => chr < 256 && ctype(CTYPE_SPACE),
            OP_NOT_WHITESPACE => chr > 255 || !ctype(CTYPE_SPACE),
            // The original leaves the character 255 out here.
            OP_WORDCHAR => chr < 255 && ctype(CTYPE_WORD),
            OP_NOT_WORDCHAR => chr > 255 || !ctype(CTYPE_WORD),

            OP_HSPACE => is_hspace(chr),
            OP_NOT_HSPACE => !is_hspace(chr),
            OP_ANYNL | OP_VSPACE => is_vspace(chr),
            OP_NOT_VSPACE => !is_vspace(chr),
            OP_DOLL | OP_EODN => matches!(chr, 0x0a..=0x0d | 0x85 | 0x2028 | 0x2029),

            // A repeat can always be possessive before \z.
            OP_EOD => false,

            OP_PROP | OP_NOTPROP => {
                !check_char_prop(chr, other.data[0], other.data[1], other.op == OP_NOTPROP)
            }

            OP_NCLASS | OP_CLASS => {
                if chr > 255 {
                    return other.op == OP_NCLASS;
                }
                let Some(map) = self.class_data(other, end).and_then(|at| self.map(at)) else {
                    return true;
                };
                map[(chr >> 3) as usize] & (1 << (chr & 7)) != 0
            }

            OP_XCLASS => {
                let data = self
                    .class_data(other, end)
                    .and_then(|at| self.code.get(at + U::LINK_SIZE..));
                data.is_none_or(|data| xclass(chr, data, self.cb.char_lists, self.cb.utf))
            }

            OP_ECLASS => {
                let data = self.class_data(other, end).and_then(|at| {
                    let class_end = end.checked_sub(other.data[1] as usize)?;
                    self.code.get(at + U::LINK_SIZE..class_end)
                });
                data.is_none_or(|data| eclass(chr, data, self.cb.char_lists, self.cb.utf))
            }

            _ => true,
        }
    }

    /// Compares two properties, the repeated one on the left.
    fn properties_are_apart(base: &Item, item: &Item) -> bool {
        let (left, right) = (base.data[1], item.data[1]);
        let same = base.op == item.op;
        let lisprop = base.op == OP_PROP;
        let risprop = item.op == OP_PROP;
        let outside = |general: u32, particular: u32| {
            CATPOSSTAB
                .get(general as usize)
                .and_then(|row| row.get(particular as usize))
                .is_some_and(|&value| value != 0)
        };
        let row = |n: u8| POSSPROPSTAB[usize::from(n)].map(u32::from);

        let n = PROPPOSSTAB
            .get(base.data[0] as usize)
            .and_then(|row| row.get(item.data[0] as usize))
            .copied()
            .unwrap_or(0);
        match n {
            1 => lisprop && risprop,
            // Two different values are apart only as \p. What is outside of
            // the one and what is outside of the other overlap.
            2 => {
                if same {
                    lisprop && left != right
                } else {
                    left == right
                }
            }
            3 => !same,

            // A general category against a particular category.
            4 => risprop && outside(left, right) == same,
            5 => lisprop && outside(right, left) == same,

            // A special property against a general category. The first
            // two categories of the row are inside the special property.
            // The third has some characters of it and many others, so it
            // cannot be used with a negated property.
            6..=8 => {
                let p = row(n - 6);
                risprop
                    && lisprop == (right != p[0] && right != p[1] && (right != p[2] || !lisprop))
            }
            9..=11 => {
                let p = row(n - 9);
                lisprop && risprop == (left != p[0] && left != p[1] && (left != p[2] || !risprop))
            }

            // A special property against a particular category.
            12..=14 => {
                let p = row(n - 12);
                risprop
                    && lisprop
                        == (outside(p[0], right)
                            && outside(p[1], right)
                            && (right != p[3] || !lisprop))
            }
            15..=17 => {
                let p = row(n - 15);
                lisprop
                    && risprop
                        == (outside(p[0], left)
                            && outside(p[1], left)
                            && (left != p[3] || !risprop))
            }
            _ => false,
        }
    }

    /// Looks at one item after the repeated item. `code` is moved over
    /// the item. The body of the loop of `compare_opcodes` of the original.
    fn inspect(&self, code: &mut usize, entered: bool, base: &Item, base_end: usize) -> Step {
        let nclass_is_map = U::WIDTH == 8 && !self.cb.utf;
        let mut c = self.op(*code);

        // Skip over callouts.
        if c == OP_CALLOUT {
            *code += U::OP_LENGTHS[usize::from(c)];
            return Step::Next;
        }
        if c == OP_CALLOUT_STR {
            let length = self.link(*code + 1 + 2 * U::LINK_SIZE);
            if length == 0 {
                return Step::Fail;
            }
            *code += length;
            return Step::Next;
        }

        // At the end of a branch, skip to the end of the group.
        if c == OP_ALT {
            let Some(end) = self.skip_branches(*code) else {
                return Step::Fail;
            };
            *code = end;
            c = self.op(end);
        }

        match c {
            // A greedy repeat at the end of the pattern can be possessive
            // unless the whole pattern is called, because after the call
            // the repeat may have to give characters back. A lazy one never
            // can, pcre2_auto_possess.c, compare_opcodes(), OP_END.
            OP_END => return pass_if(base.flag && !self.cb.had_whole_pattern_recurse),

            // At the end of some kinds of group the check goes on after
            // the group. A group that repeats ends with another opcode,
            // which is refused below.
            OP_KET | OP_KETRPOS => {
                if !base.flag {
                    return Step::Fail;
                }
                let Some(mut bracode) = code.checked_sub(self.link(*code + 1)) else {
                    return Step::Fail;
                };
                match self.op(bracode) {
                    // A capture group may be called as a subroutine, and
                    // then other things follow its last repeat.
                    OP_CBRA | OP_SCBRA | OP_CBRAPOS | OP_SCBRAPOS => {
                        if self.cb.had_recurse {
                            return Step::Fail;
                        }
                    }

                    // A script run may have to backtrack unless the
                    // repeated item is one explicit character.
                    OP_SCRIPT_RUN => {
                        if base.op != OP_CHAR && base.op != OP_CHARI {
                            return Step::Fail;
                        }
                    }

                    // The last repeat of an atomic group or of a lookahead
                    // can be possessive, unless the check came into the
                    // group from a repeat before it.
                    OP_ASSERT | OP_ASSERT_NOT | OP_ONCE => return pass_if(!entered),

                    // The same for a lookbehind of fixed length. In one of
                    // variable length some branch starts with OP_VREVERSE.
                    OP_ASSERTBACK | OP_ASSERTBACK_NOT => loop {
                        if self.op(bracode + 1 + U::LINK_SIZE) == OP_VREVERSE {
                            return Step::Fail;
                        }
                        let link = self.link(bracode + 1);
                        if link == 0 {
                            return Step::Fail;
                        }
                        bracode += link;
                        if self.op(bracode) != OP_ALT {
                            return pass_if(!entered);
                        }
                    },

                    OP_ASSERT_NA | OP_ASSERTBACK_NA => return Step::Fail,
                    _ => {}
                }
                *code += U::OP_LENGTHS[usize::from(c)];
                return Step::Next;
            }

            // The next item is a group.
            OP_ONCE | OP_BRA | OP_CBRA => {
                let end = *code + self.link(*code + 1);
                *code += U::OP_LENGTHS[usize::from(c)];
                return Step::Branches(end);
            }

            OP_BRAZERO | OP_BRAMINZERO => {
                let group = *code + 1;
                if !matches!(self.op(group), OP_BRA | OP_CBRA | OP_ONCE) {
                    return Step::Fail;
                }
                let Some(end) = self.skip_branches(group) else {
                    return Step::Fail;
                };
                *code += U::OP_LENGTHS[usize::from(c)];
                return Step::Skipped(end + 1 + U::LINK_SIZE);
            }

            _ => {}
        }

        // The item at `code` is the one to compare with the repeated item.
        let Some((item, end)) = self.chr_property_list(*code) else {
            return Step::Fail;
        };
        *code = end;

        // One side is a small list of characters. Each character is
        // checked against the other side.
        let sides = if base.op == OP_CHAR {
            Some((base, &item, end))
        } else if item.op == OP_CHAR {
            Some((&item, base, base_end))
        } else {
            None
        };
        if let Some((chars, other, other_end)) = sides {
            if chars
                .chars()
                .any(|chr| self.can_match(chr, other, other_end))
            {
                return Step::Fail;
            }
        }
        // One side is a map of the characters below 256. In the 8-bit
        // library without UTF, OP_CLASS and OP_NCLASS are the same. In any
        // other mode OP_NCLASS has every character from 256 on.
        else if base.op == OP_CLASS
            || item.op == OP_CLASS
            || (nclass_is_map && (base.op == OP_NCLASS || item.op == OP_NCLASS))
        {
            let base_has_map = base.op == OP_CLASS || (nclass_is_map && base.op == OP_NCLASS);
            let (set1, other, other_end) = if base_has_map {
                (self.class_data(base, base_end), &item, end)
            } else {
                (self.class_data(&item, end), base, base_end)
            };

            let mut invert_bits = false;
            let set2 = match other.op {
                OP_CLASS | OP_NCLASS => self
                    .class_data(other, other_end)
                    .and_then(|at| self.map(at)),
                OP_XCLASS => {
                    let Some(flags_at) = self.class_data(other, other_end) else {
                        return Step::Fail;
                    };
                    let flags_at = flags_at + U::LINK_SIZE;
                    let flags = self.op(flags_at);
                    if flags & XCL_HASPROP != 0 {
                        return Step::Fail;
                    }
                    if flags & XCL_MAP == 0 {
                        // No bits are set for characters below 256.
                        if !item.flag {
                            return pass_if(flags & XCL_NOT == 0);
                        }
                        return Step::Next; // Might be an empty repeat.
                    }
                    self.map(flags_at + 1)
                }
                OP_NOT_DIGIT | OP_DIGIT => {
                    invert_bits = other.op == OP_NOT_DIGIT;
                    self.cb
                        .cbits
                        .get(CBIT_DIGIT..CBIT_DIGIT + 32)
                        .and_then(|bits| bits.try_into().ok())
                }
                OP_NOT_WHITESPACE | OP_WHITESPACE => {
                    invert_bits = other.op == OP_NOT_WHITESPACE;
                    self.cb
                        .cbits
                        .get(CBIT_SPACE..CBIT_SPACE + 32)
                        .and_then(|bits| bits.try_into().ok())
                }
                OP_NOT_WORDCHAR | OP_WORDCHAR => {
                    invert_bits = other.op == OP_NOT_WORDCHAR;
                    self.cb
                        .cbits
                        .get(CBIT_WORD..CBIT_WORD + 32)
                        .and_then(|bits| bits.try_into().ok())
                }
                _ => return Step::Fail,
            };
            let (Some(set1), Some(set2)) = (set1.and_then(|at| self.map(at)), set2) else {
                return Step::Fail;
            };

            let mask = if invert_bits { 0xff } else { 0 };
            if set1.iter().zip(set2).any(|(a, b)| a & (b ^ mask) != 0) {
                return Step::Fail;
            }
        }
        // Properties are compared by their kinds. The other character
        // types have a table.
        else {
            let (leftop, rightop) = (base.op, item.op);
            let accepted = if leftop == OP_PROP || leftop == OP_NOTPROP {
                rightop == OP_EOD
                    || ((rightop == OP_PROP || rightop == OP_NOTPROP)
                        && Self::properties_are_apart(base, &item))
            } else {
                (FIRST_AUTOTAB_OP..=LAST_AUTOTAB_LEFT_OP).contains(&leftop)
                    && (FIRST_AUTOTAB_OP..=LAST_AUTOTAB_RIGHT_OP).contains(&rightop)
                    && AUTOPOSSTAB[usize::from(leftop - FIRST_AUTOTAB_OP)]
                        [usize::from(rightop - FIRST_AUTOTAB_OP)]
                        != 0
            };
            if !accepted {
                return Step::Fail;
            }
        }

        // An item that may match nothing lets the next one follow the
        // repeat as well.
        if item.flag {
            Step::Next
        } else {
            Step::Pass
        }
    }

    /// Tells whether the repeated item can become possessive, by a look at
    /// everything that can follow it, from where `look` is. The loop of
    /// `compare_opcodes` of the original. The checks that wait go on
    /// `pending`. A check that the list has no room for ends the look
    /// without memory, and it goes on from `look` when the list has room.
    fn compare_opcodes(
        &self,
        look: &mut Look,
        base: &Item,
        base_end: usize,
        rec_limit: &mut i32,
        pending: &mut Pending<'_>,
    ) -> Result<bool, NoMemory> {
        loop {
            if let Some(end) = look.branch {
                if self.op(end) == OP_ALT {
                    // All but the last branch are checked apart from the
                    // rest, like a call in the original.
                    pending.try_push(Resume::Branch { end })?;
                    *rec_limit -= 1;
                    if *rec_limit <= 0 {
                        return Ok(false);
                    }
                    look.entered = false;
                } else {
                    look.entered = true;
                }
                look.branch = None;
            }
            if let Some(after) = look.skipped {
                // What follows the group is checked first, then the inside
                // of the group.
                pending.try_push(Resume::Inside {
                    code: look.code,
                    entered: look.entered,
                })?;
                *rec_limit -= 1;
                if *rec_limit <= 0 {
                    return Ok(false);
                }
                look.code = after;
                look.entered = false;
                look.skipped = None;
            }

            match self.inspect(&mut look.code, look.entered, base, base_end) {
                Step::Fail => return Ok(false),
                Step::Next => {}
                Step::Branches(end) => look.branch = Some(end),
                Step::Skipped(after) => look.skipped = Some(after),
                Step::Pass => match pending.pop() {
                    None => return Ok(true),
                    Some(Resume::Branch { end }) => {
                        let link = self.link(end + 1);
                        if link == 0 {
                            return Ok(false);
                        }
                        look.code = end + 1 + U::LINK_SIZE;
                        look.branch = Some(end + link);
                    }
                    Some(Resume::Inside { code, entered }) => {
                        look.code = code;
                        look.entered = entered;
                    }
                },
            }
        }
    }
}

/// Replaces the repeats of single characters, character types and classes
/// with their possessive forms where that changes nothing in what the
/// pattern matches. `_pcre2_auto_possessify()` of the original.
///
/// The checks that wait are on a list on the stack, which gets an array
/// for more of them when a check needs one, so the stack grows with the
/// depth of the checks as it does in the original.
///
/// The result is 0, or -1 for code with an opcode that does not exist.
pub(crate) fn auto_possessify<U: CodeUnit>(code: &mut [U], cb: &AutoPossess<U>) -> i32 {
    let mut progress = Progress {
        pos: 0,
        rec_limit: REC_LIMIT,
        look: None,
    };
    let done = on_demand(&NoBlocks, &Err(NoMemory), &mut |pending: &mut Pending<
        '_,
    >| {
        possessify(code, cb, &mut progress, pending)
    });
    done.unwrap_or(-1)
}

/// Where `auto_possessify()` is in the code.
struct Progress {
    /// The item to look at next.
    pos: usize,
    /// What is left of the depth that the checks may go to, which the
    /// original counts for the whole code.
    rec_limit: i32,
    /// The look at what follows the repeat at `pos`, when it stopped for
    /// an array of its list.
    look: Option<Look>,
}

/// The loop of `auto_possessify()` from the item of `progress`. A check
/// that `pending` has no room for ends it with the error and leaves
/// `progress` at its repeat and its look, unless the list has all its
/// arrays. Then the repeat stays as it is, as when the check goes too deep.
/// The function is not inlined, which keeps its variables out of the calls
/// that set up the arrays of the list.
#[inline(never)]
fn possessify<U: CodeUnit>(
    code: &mut [U],
    cb: &AutoPossess<U>,
    progress: &mut Progress,
    pending: &mut Pending<'_>,
) -> Result<i32, NoMemory> {
    let mut pos = progress.pos;
    // A look at what follows a repeat from `end` on, which tells whether
    // it can become possessive. The start of `compare_opcodes` of the
    // original, unless the look stopped for an array and goes on.
    let mut compare = |scan: &Scan<U>, pos: usize, end: usize, item: &Item| {
        let mut look = match progress.look.take() {
            Some(look) => look,
            None => {
                pending.clear();
                progress.rec_limit -= 1;
                if progress.rec_limit <= 0 {
                    return Ok(false); // The check has gone too deep.
                }
                Look {
                    code: end,
                    entered: false,
                    branch: None,
                    skipped: None,
                }
            }
        };
        match scan.compare_opcodes(&mut look, item, end, &mut progress.rec_limit, pending) {
            Ok(possessive) => Ok(possessive),
            Err(NoMemory) if !pending.needs_array() => Ok(false),
            Err(NoMemory) => {
                (progress.pos, progress.look) = (pos, Some(look));
                Err(NoMemory)
            }
        }
    };

    loop {
        let Some(&first) = code.get(pos) else {
            return Ok(-1);
        };
        if first.to_u32() as usize >= OP_TABLE_LENGTH {
            return Ok(-1);
        }
        let mut c = first.to_u32() as u8;
        let scan = Scan { code, cb };

        if (OP_STAR..=OP_TYPEPOSUPTO).contains(&c) {
            c -= get_repeat_base(c) - OP_STAR;
            let found = if c <= OP_MINUPTO {
                scan.chr_property_list(pos)
            } else {
                None
            };
            let possessive = match found {
                Some((mut item, end)) => {
                    item.flag = matches!(c, OP_STAR | OP_PLUS | OP_QUERY | OP_UPTO);
                    compare(&scan, pos, end, &item)?
                }
                None => false,
            };
            if possessive {
                let delta = match c {
                    OP_STAR => OP_POSSTAR - OP_STAR,
                    OP_MINSTAR => OP_POSSTAR - OP_MINSTAR,
                    OP_PLUS => OP_POSPLUS - OP_PLUS,
                    OP_MINPLUS => OP_POSPLUS - OP_MINPLUS,
                    OP_QUERY => OP_POSQUERY - OP_QUERY,
                    OP_MINQUERY => OP_POSQUERY - OP_MINQUERY,
                    OP_UPTO => OP_POSUPTO - OP_UPTO,
                    OP_MINUPTO => OP_POSUPTO - OP_MINUPTO,
                    _ => 0,
                };
                code[pos] = U::from_u32(code[pos].to_u32() + u32::from(delta));
            }
            c = code[pos].to_u32() as u8;
        } else if matches!(c, OP_CLASS | OP_NCLASS | OP_XCLASS | OP_ECLASS) {
            let repeat_at = if c == OP_XCLASS || c == OP_ECLASS {
                pos + scan.link(pos + 1)
            } else {
                pos + 1 + U::CLASS_MAP_SIZE
            };
            let repeat = scan.op(repeat_at);
            if (OP_CRSTAR..=OP_CRMINRANGE).contains(&repeat) {
                let possessive = match scan.chr_property_list(pos) {
                    Some((mut item, end)) => {
                        item.flag = repeat & 1 == 0;
                        compare(&scan, pos, end, &item)?
                    }
                    None => false,
                };
                if possessive {
                    let possessive_repeat = match repeat {
                        OP_CRSTAR | OP_CRMINSTAR => OP_CRPOSSTAR,
                        OP_CRPLUS | OP_CRMINPLUS => OP_CRPOSPLUS,
                        OP_CRQUERY | OP_CRMINQUERY => OP_CRPOSQUERY,
                        _ => OP_CRPOSRANGE,
                    };
                    code[repeat_at] = U::from_u32(u32::from(possessive_repeat));
                }
            }
        }

        if c == OP_END {
            return Ok(0);
        }
        let next = reader::next_item(code, pos, cb.utf);

        // Damaged code might not move on.
        if next <= pos {
            return Ok(-1);
        }
        pos = next;
    }
}
