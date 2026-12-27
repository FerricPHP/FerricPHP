//! The opcodes of a compiled pattern, with their names and lengths. After the
//! opcode definitions in pcre2_internal.h, whose comments are kept.
//!
//! Starting from 1, after `OP_END`, the values up to `OP_EOD` correspond in
//! order to the `ESC_` values of the escapes. Several tables are indexed by
//! opcode, and the code relies on the order inside the groups, so the order
//! is fixed.

use crate::config::LINK_SIZE;
use crate::internal::IMM2_SIZE;

/// The code units of the bitmap of a class in the code, 32 bytes as
/// `32 / sizeof(PCRE2_UCHAR)` code units in the original.
pub const CLASS_MAP_SIZE: usize = 32;

pub const OP_END: u8 = 0; // End of pattern

// Values corresponding to backslashed metacharacters

pub const OP_SOD: u8 = 1; // Start of data: \A
pub const OP_SOM: u8 = 2; // Start of match (subject + offset): \G
pub const OP_SET_SOM: u8 = 3; // Set start of match (\K)
pub const OP_NOT_WORD_BOUNDARY: u8 = 4; // \B -- see also OP_NOT_UCP_WORD_BOUNDARY
pub const OP_WORD_BOUNDARY: u8 = 5; // \b -- see also OP_UCP_WORD_BOUNDARY
pub const OP_NOT_DIGIT: u8 = 6; // \D
pub const OP_DIGIT: u8 = 7; // \d
pub const OP_NOT_WHITESPACE: u8 = 8; // \S
pub const OP_WHITESPACE: u8 = 9; // \s
pub const OP_NOT_WORDCHAR: u8 = 10; // \W
pub const OP_WORDCHAR: u8 = 11; // \w

pub const OP_ANY: u8 = 12; // Match any character except newline (\N)
pub const OP_ALLANY: u8 = 13; // Match any character
pub const OP_ANYBYTE: u8 = 14; // Match any byte (\C); different to OP_ANY for UTF-8
pub const OP_NOTPROP: u8 = 15; // \P (not Unicode property)
pub const OP_PROP: u8 = 16; // \p (Unicode property)
pub const OP_ANYNL: u8 = 17; // \R (any newline sequence)
pub const OP_NOT_HSPACE: u8 = 18; // \H (not horizontal whitespace)
pub const OP_HSPACE: u8 = 19; // \h (horizontal whitespace)
pub const OP_NOT_VSPACE: u8 = 20; // \V (not vertical whitespace)
pub const OP_VSPACE: u8 = 21; // \v (vertical whitespace)
pub const OP_EXTUNI: u8 = 22; // \X (extended Unicode sequence
pub const OP_EODN: u8 = 23; // End of data or \n at end of data (\Z)
pub const OP_EOD: u8 = 24; // End of data (\z)

// Line end assertions

pub const OP_DOLL: u8 = 25; // End of line - not multiline
pub const OP_DOLLM: u8 = 26; // End of line - multiline
pub const OP_CIRC: u8 = 27; // Start of line - not multiline
pub const OP_CIRCM: u8 = 28; // Start of line - multiline

// Single characters; caseful must precede the caseless ones, and these
// must remain in this order, and adjacent.

pub const OP_CHAR: u8 = 29; // Match one character, casefully
pub const OP_CHARI: u8 = 30; // Match one character, caselessly
pub const OP_NOT: u8 = 31; // Match one character, not the given one, casefully
pub const OP_NOTI: u8 = 32; // Match one character, not the given one, caselessly

// The following sets of 13 opcodes must always be kept in step because
// the offset from the first one is used to generate the others.

// Repeated characters; caseful must precede the caseless ones

// The maximizing and minimizing versions of these six opcodes must come in
// pairs, with the minimizing one second.
pub const OP_STAR: u8 = 33;
pub const OP_MINSTAR: u8 = 34;
pub const OP_PLUS: u8 = 35;
pub const OP_MINPLUS: u8 = 36;
pub const OP_QUERY: u8 = 37;
pub const OP_MINQUERY: u8 = 38;

pub const OP_UPTO: u8 = 39; // From 0 to n matches of one character, caseful
pub const OP_MINUPTO: u8 = 40;
pub const OP_EXACT: u8 = 41; // Exactly n matches

pub const OP_POSSTAR: u8 = 42; // Possessified star, caseful
pub const OP_POSPLUS: u8 = 43; // Possessified plus, caseful
pub const OP_POSQUERY: u8 = 44; // Possessified query, caseful
pub const OP_POSUPTO: u8 = 45; // Possessified upto, caseful

// Repeated characters; caseless must follow the caseful ones

pub const OP_STARI: u8 = 46;
pub const OP_MINSTARI: u8 = 47;
pub const OP_PLUSI: u8 = 48;
pub const OP_MINPLUSI: u8 = 49;
pub const OP_QUERYI: u8 = 50;
pub const OP_MINQUERYI: u8 = 51;

pub const OP_UPTOI: u8 = 52; // From 0 to n matches of one character, caseless
pub const OP_MINUPTOI: u8 = 53;
pub const OP_EXACTI: u8 = 54;

pub const OP_POSSTARI: u8 = 55; // Possessified star, caseless
pub const OP_POSPLUSI: u8 = 56; // Possessified plus, caseless
pub const OP_POSQUERYI: u8 = 57; // Possessified query, caseless
pub const OP_POSUPTOI: u8 = 58; // Possessified upto, caseless

// The negated ones must follow the non-negated ones, and match them
// Negated repeated character, caseful; must precede the caseless ones

// The maximizing and minimizing versions of these six opcodes must come in
// pairs, with the minimizing one second. They must be in exactly the same
// order as those above.
pub const OP_NOTSTAR: u8 = 59;
pub const OP_NOTMINSTAR: u8 = 60;
pub const OP_NOTPLUS: u8 = 61;
pub const OP_NOTMINPLUS: u8 = 62;
pub const OP_NOTQUERY: u8 = 63;
pub const OP_NOTMINQUERY: u8 = 64;

pub const OP_NOTUPTO: u8 = 65; // From 0 to n matches, caseful
pub const OP_NOTMINUPTO: u8 = 66;
pub const OP_NOTEXACT: u8 = 67; // Exactly n matches

pub const OP_NOTPOSSTAR: u8 = 68; // Possessified versions, caseful
pub const OP_NOTPOSPLUS: u8 = 69;
pub const OP_NOTPOSQUERY: u8 = 70;
pub const OP_NOTPOSUPTO: u8 = 71;

// Negated repeated character, caseless; must follow the caseful ones

pub const OP_NOTSTARI: u8 = 72;
pub const OP_NOTMINSTARI: u8 = 73;
pub const OP_NOTPLUSI: u8 = 74;
pub const OP_NOTMINPLUSI: u8 = 75;
pub const OP_NOTQUERYI: u8 = 76;
pub const OP_NOTMINQUERYI: u8 = 77;

pub const OP_NOTUPTOI: u8 = 78; // From 0 to n matches, caseless
pub const OP_NOTMINUPTOI: u8 = 79;
pub const OP_NOTEXACTI: u8 = 80; // Exactly n matches

pub const OP_NOTPOSSTARI: u8 = 81; // Possessified versions, caseless
pub const OP_NOTPOSPLUSI: u8 = 82;
pub const OP_NOTPOSQUERYI: u8 = 83;
pub const OP_NOTPOSUPTOI: u8 = 84;

// Character types

// The maximizing and minimizing versions of these six opcodes must come in
// pairs, with the minimizing one second. These codes must be in exactly the
// same order as those above.
pub const OP_TYPESTAR: u8 = 85;
pub const OP_TYPEMINSTAR: u8 = 86;
pub const OP_TYPEPLUS: u8 = 87;
pub const OP_TYPEMINPLUS: u8 = 88;
pub const OP_TYPEQUERY: u8 = 89;
pub const OP_TYPEMINQUERY: u8 = 90;

pub const OP_TYPEUPTO: u8 = 91; // From 0 to n matches
pub const OP_TYPEMINUPTO: u8 = 92;
pub const OP_TYPEEXACT: u8 = 93; // Exactly n matches

pub const OP_TYPEPOSSTAR: u8 = 94; // Possessified versions
pub const OP_TYPEPOSPLUS: u8 = 95;
pub const OP_TYPEPOSQUERY: u8 = 96;
pub const OP_TYPEPOSUPTO: u8 = 97;

// These are used for character classes and back references; only the
// first six are the same as the sets above.

// The maximizing and minimizing versions of all these opcodes must come in
// pairs, with the minimizing one second. These codes must be in exactly the
// same order as those above.
pub const OP_CRSTAR: u8 = 98;
pub const OP_CRMINSTAR: u8 = 99;
pub const OP_CRPLUS: u8 = 100;
pub const OP_CRMINPLUS: u8 = 101;
pub const OP_CRQUERY: u8 = 102;
pub const OP_CRMINQUERY: u8 = 103;

pub const OP_CRRANGE: u8 = 104; // These are different to the three sets above.
pub const OP_CRMINRANGE: u8 = 105;

pub const OP_CRPOSSTAR: u8 = 106; // Possessified versions
pub const OP_CRPOSPLUS: u8 = 107;
pub const OP_CRPOSQUERY: u8 = 108;
pub const OP_CRPOSRANGE: u8 = 109;

// End of quantifier opcodes

pub const OP_CLASS: u8 = 110; // Match a character class, chars < 256 only
                              // Same, but the bitmap was created from a negative
                              // class - the difference is relevant only when a
                              // character > 255 is encountered.
pub const OP_NCLASS: u8 = 111;
// Extended class for handling > 255 chars within the
// class. This does both positive and negative.
pub const OP_XCLASS: u8 = 112;
// Really-extended class, for handling logical
// expressions computed over characters.
pub const OP_ECLASS: u8 = 113;
pub const OP_REF: u8 = 114; // Match a back reference, casefully
pub const OP_REFI: u8 = 115; // Match a back reference, caselessly
pub const OP_DNREF: u8 = 116; // Match a duplicate name backref, casefully
pub const OP_DNREFI: u8 = 117; // Match a duplicate name backref, caselessly
pub const OP_RECURSE: u8 = 118; // Match a numbered subpattern (possibly recursive)
pub const OP_CALLOUT: u8 = 119; // Call out to external function if provided
pub const OP_CALLOUT_STR: u8 = 120; // Call out with string argument

pub const OP_ALT: u8 = 121; // Start of alternation
pub const OP_KET: u8 = 122; // End of group that doesn't have an unbounded repeat
                            // These two must remain together and in this order. They are for groups that
                            // repeat for ever.
pub const OP_KETRMAX: u8 = 123;
pub const OP_KETRMIN: u8 = 124;
pub const OP_KETRPOS: u8 = 125; // Possessive unlimited repeat.

// The assertions must come before BRA, CBRA, ONCE, and COND.

pub const OP_REVERSE: u8 = 126; // Move pointer back - used in lookbehind assertions
pub const OP_VREVERSE: u8 = 127; // Move pointer back - variable
pub const OP_ASSERT: u8 = 128; // Positive lookahead
pub const OP_ASSERT_NOT: u8 = 129; // Negative lookahead
pub const OP_ASSERTBACK: u8 = 130; // Positive lookbehind
pub const OP_ASSERTBACK_NOT: u8 = 131; // Negative lookbehind
pub const OP_ASSERT_NA: u8 = 132; // Positive non-atomic lookahead
pub const OP_ASSERTBACK_NA: u8 = 133; // Positive non-atomic lookbehind
pub const OP_ASSERT_SCS: u8 = 134; // Scan substring

// ONCE, SCRIPT_RUN, BRA, BRAPOS, CBRA, CBRAPOS, and COND must come
// immediately after the assertions, with ONCE first, as there's a test for >=
// ONCE for a subpattern that isn't an assertion. The POS versions must
// immediately follow the non-POS versions in each case.

pub const OP_ONCE: u8 = 135; // Atomic group, contains captures
pub const OP_SCRIPT_RUN: u8 = 136; // Non-capture, but check characters' scripts
pub const OP_BRA: u8 = 137; // Start of non-capturing bracket
pub const OP_BRAPOS: u8 = 138; // Ditto, with unlimited, possessive repeat
pub const OP_CBRA: u8 = 139; // Start of capturing bracket
pub const OP_CBRAPOS: u8 = 140; // Ditto, with unlimited, possessive repeat
pub const OP_COND: u8 = 141; // Conditional group

// These five must follow the previous five, in the same order. There's a
// check for >= SBRA to distinguish the two sets.

pub const OP_SBRA: u8 = 142; // Start of non-capturing bracket, check empty
pub const OP_SBRAPOS: u8 = 143; // Ditto, with unlimited, possessive repeat
pub const OP_SCBRA: u8 = 144; // Start of capturing bracket, check empty
pub const OP_SCBRAPOS: u8 = 145; // Ditto, with unlimited, possessive repeat
pub const OP_SCOND: u8 = 146; // Conditional group, check empty

// The next two pairs must (respectively) be kept together.

pub const OP_CREF: u8 = 147; // Used to hold a capture number as condition
pub const OP_DNCREF: u8 = 148; // Used to point to duplicate names as a condition
pub const OP_RREF: u8 = 149; // Used to hold a recursion number as condition
pub const OP_DNRREF: u8 = 150; // Used to point to duplicate names as a condition
pub const OP_FALSE: u8 = 151; // Always false (used by DEFINE and VERSION)
pub const OP_TRUE: u8 = 152; // Always true (used by VERSION)

// These two must remain together and in this order.
pub const OP_BRAZERO: u8 = 153;
pub const OP_BRAMINZERO: u8 = 154;
pub const OP_BRAPOSZERO: u8 = 155;

// These are backtracking control verbs

pub const OP_MARK: u8 = 156; // always has an argument
pub const OP_PRUNE: u8 = 157;
pub const OP_PRUNE_ARG: u8 = 158; // same, but with argument
pub const OP_SKIP: u8 = 159;
pub const OP_SKIP_ARG: u8 = 160; // same, but with argument
pub const OP_THEN: u8 = 161;
pub const OP_THEN_ARG: u8 = 162; // same, but with argument
pub const OP_COMMIT: u8 = 163;
pub const OP_COMMIT_ARG: u8 = 164; // same, but with argument

// These are forced failure and success verbs. FAIL and ACCEPT do accept an
// argument, but these cases can be compiled as, for example, (*MARK:X)(*FAIL)
// without the need for a special opcode.

pub const OP_FAIL: u8 = 165;
pub const OP_ACCEPT: u8 = 166;
pub const OP_ASSERT_ACCEPT: u8 = 167; // Used inside assertions
pub const OP_CLOSE: u8 = 168; // Used before OP_ACCEPT to close open captures

// This is used to skip a subpattern with a {0} quantifier

pub const OP_SKIPZERO: u8 = 169;

// This is used to identify a DEFINE group during compilation so that it can
// be checked for having only one branch. It is changed to OP_FALSE before
// compilation finishes.

pub const OP_DEFINE: u8 = 170;

// These opcodes replace their normal counterparts in UCP mode when
// PCRE2_EXTRA_ASCII_BSW is not set.

pub const OP_NOT_UCP_WORD_BOUNDARY: u8 = 171;
pub const OP_UCP_WORD_BOUNDARY: u8 = 172;

/// The number of opcodes.
pub const OP_TABLE_LENGTH: usize = 173;

/// Textual names of the opcodes for the display of a compiled pattern. Some
/// are partial names that the display code completes.
pub static OP_NAMES: [&str; OP_TABLE_LENGTH] = [
    "End",
    "\\A",
    "\\G",
    "\\K",
    "\\B",
    "\\b",
    "\\D",
    "\\d",
    "\\S",
    "\\s",
    "\\W",
    "\\w",
    "Any",
    "AllAny",
    "Anybyte",
    "notprop",
    "prop",
    "\\R",
    "\\H",
    "\\h",
    "\\V",
    "\\v",
    "extuni",
    "\\Z",
    "\\z",
    "$",
    "$",
    "^",
    "^",
    "char",
    "chari",
    "not",
    "noti",
    "*",
    "*?",
    "+",
    "+?",
    "?",
    "??",
    "{",
    "{",
    "{",
    "*+",
    "++",
    "?+",
    "{",
    "*",
    "*?",
    "+",
    "+?",
    "?",
    "??",
    "{",
    "{",
    "{",
    "*+",
    "++",
    "?+",
    "{",
    "*",
    "*?",
    "+",
    "+?",
    "?",
    "??",
    "{",
    "{",
    "{",
    "*+",
    "++",
    "?+",
    "{",
    "*",
    "*?",
    "+",
    "+?",
    "?",
    "??",
    "{",
    "{",
    "{",
    "*+",
    "++",
    "?+",
    "{",
    "*",
    "*?",
    "+",
    "+?",
    "?",
    "??",
    "{",
    "{",
    "{",
    "*+",
    "++",
    "?+",
    "{",
    "*",
    "*?",
    "+",
    "+?",
    "?",
    "??",
    "{",
    "{",
    "*+",
    "++",
    "?+",
    "{",
    "class",
    "nclass",
    "xclass",
    "eclass",
    "Ref",
    "Refi",
    "DnRef",
    "DnRefi",
    "Recurse",
    "Callout",
    "CalloutStr",
    "Alt",
    "Ket",
    "KetRmax",
    "KetRmin",
    "KetRpos",
    "Reverse",
    "VReverse",
    "Assert",
    "Assert not",
    "Assert back",
    "Assert back not",
    "Non-atomic assert",
    "Non-atomic assert back",
    "Scan substring",
    "Once",
    "Script run",
    "Bra",
    "BraPos",
    "CBra",
    "CBraPos",
    "Cond",
    "SBra",
    "SBraPos",
    "SCBra",
    "SCBraPos",
    "SCond",
    "Capture ref",
    "Capture dnref",
    "Cond rec",
    "Cond dnrec",
    "Cond false",
    "Cond true",
    "Brazero",
    "Braminzero",
    "Braposzero",
    "*MARK",
    "*PRUNE",
    "*PRUNE",
    "*SKIP",
    "*SKIP",
    "*THEN",
    "*THEN",
    "*COMMIT",
    "*COMMIT",
    "*FAIL",
    "*ACCEPT",
    "*ASSERT_ACCEPT",
    "Close",
    "Skip zero",
    "Define",
    "\\B (ucp)",
    "\\b (ucp)",
];

/// The lengths of the opcodes in code units, for a width with links,
/// 16-bit values and class maps of the given numbers of code units,
/// `OP_LENGTHS` of pcre2_internal.h. A zero marks a variable length. Some
/// are minima. The length of a single-character repeat varies in UTF mode,
/// for example, and the code that uses the table knows about that.
pub const fn op_lengths(link: usize, imm2: usize, class_map: usize) -> [usize; OP_TABLE_LENGTH] {
    [
        1,                // OP_END
        1,                // OP_SOD
        1,                // OP_SOM
        1,                // OP_SET_SOM
        1,                // OP_NOT_WORD_BOUNDARY
        1,                // OP_WORD_BOUNDARY
        1,                // OP_NOT_DIGIT
        1,                // OP_DIGIT
        1,                // OP_NOT_WHITESPACE
        1,                // OP_WHITESPACE
        1,                // OP_NOT_WORDCHAR
        1,                // OP_WORDCHAR
        1,                // OP_ANY
        1,                // OP_ALLANY
        1,                // OP_ANYBYTE
        3,                // OP_NOTPROP
        3,                // OP_PROP
        1,                // OP_ANYNL
        1,                // OP_NOT_HSPACE
        1,                // OP_HSPACE
        1,                // OP_NOT_VSPACE
        1,                // OP_VSPACE
        1,                // OP_EXTUNI
        1,                // OP_EODN
        1,                // OP_EOD
        1,                // OP_DOLL
        1,                // OP_DOLLM
        1,                // OP_CIRC
        1,                // OP_CIRCM
        2,                // OP_CHAR
        2,                // OP_CHARI
        2,                // OP_NOT
        2,                // OP_NOTI
        2,                // OP_STAR
        2,                // OP_MINSTAR
        2,                // OP_PLUS
        2,                // OP_MINPLUS
        2,                // OP_QUERY
        2,                // OP_MINQUERY
        2 + imm2,         // OP_UPTO
        2 + imm2,         // OP_MINUPTO
        2 + imm2,         // OP_EXACT
        2,                // OP_POSSTAR
        2,                // OP_POSPLUS
        2,                // OP_POSQUERY
        2 + imm2,         // OP_POSUPTO
        2,                // OP_STARI
        2,                // OP_MINSTARI
        2,                // OP_PLUSI
        2,                // OP_MINPLUSI
        2,                // OP_QUERYI
        2,                // OP_MINQUERYI
        2 + imm2,         // OP_UPTOI
        2 + imm2,         // OP_MINUPTOI
        2 + imm2,         // OP_EXACTI
        2,                // OP_POSSTARI
        2,                // OP_POSPLUSI
        2,                // OP_POSQUERYI
        2 + imm2,         // OP_POSUPTOI
        2,                // OP_NOTSTAR
        2,                // OP_NOTMINSTAR
        2,                // OP_NOTPLUS
        2,                // OP_NOTMINPLUS
        2,                // OP_NOTQUERY
        2,                // OP_NOTMINQUERY
        2 + imm2,         // OP_NOTUPTO
        2 + imm2,         // OP_NOTMINUPTO
        2 + imm2,         // OP_NOTEXACT
        2,                // OP_NOTPOSSTAR
        2,                // OP_NOTPOSPLUS
        2,                // OP_NOTPOSQUERY
        2 + imm2,         // OP_NOTPOSUPTO
        2,                // OP_NOTSTARI
        2,                // OP_NOTMINSTARI
        2,                // OP_NOTPLUSI
        2,                // OP_NOTMINPLUSI
        2,                // OP_NOTQUERYI
        2,                // OP_NOTMINQUERYI
        2 + imm2,         // OP_NOTUPTOI
        2 + imm2,         // OP_NOTMINUPTOI
        2 + imm2,         // OP_NOTEXACTI
        2,                // OP_NOTPOSSTARI
        2,                // OP_NOTPOSPLUSI
        2,                // OP_NOTPOSQUERYI
        2 + imm2,         // OP_NOTPOSUPTOI
        2,                // OP_TYPESTAR
        2,                // OP_TYPEMINSTAR
        2,                // OP_TYPEPLUS
        2,                // OP_TYPEMINPLUS
        2,                // OP_TYPEQUERY
        2,                // OP_TYPEMINQUERY
        2 + imm2,         // OP_TYPEUPTO
        2 + imm2,         // OP_TYPEMINUPTO
        2 + imm2,         // OP_TYPEEXACT
        2,                // OP_TYPEPOSSTAR
        2,                // OP_TYPEPOSPLUS
        2,                // OP_TYPEPOSQUERY
        2 + imm2,         // OP_TYPEPOSUPTO
        1,                // OP_CRSTAR
        1,                // OP_CRMINSTAR
        1,                // OP_CRPLUS
        1,                // OP_CRMINPLUS
        1,                // OP_CRQUERY
        1,                // OP_CRMINQUERY
        1 + 2 * imm2,     // OP_CRRANGE
        1 + 2 * imm2,     // OP_CRMINRANGE
        1,                // OP_CRPOSSTAR
        1,                // OP_CRPOSPLUS
        1,                // OP_CRPOSQUERY
        1 + 2 * imm2,     // OP_CRPOSRANGE
        1 + class_map,    // OP_CLASS
        1 + class_map,    // OP_NCLASS
        0,                // OP_XCLASS
        0,                // OP_ECLASS
        1 + imm2,         // OP_REF
        1 + imm2 + 1,     // OP_REFI
        1 + 2 * imm2,     // OP_DNREF
        1 + 2 * imm2 + 1, // OP_DNREFI
        1 + link,         // OP_RECURSE
        1 + 2 * link + 1, // OP_CALLOUT
        0,                // OP_CALLOUT_STR
        1 + link,         // OP_ALT
        1 + link,         // OP_KET
        1 + link,         // OP_KETRMAX
        1 + link,         // OP_KETRMIN
        1 + link,         // OP_KETRPOS
        1 + imm2,         // OP_REVERSE
        1 + 2 * imm2,     // OP_VREVERSE
        1 + link,         // OP_ASSERT
        1 + link,         // OP_ASSERT_NOT
        1 + link,         // OP_ASSERTBACK
        1 + link,         // OP_ASSERTBACK_NOT
        1 + link,         // OP_ASSERT_NA
        1 + link,         // OP_ASSERTBACK_NA
        1 + link,         // OP_ASSERT_SCS
        1 + link,         // OP_ONCE
        1 + link,         // OP_SCRIPT_RUN
        1 + link,         // OP_BRA
        1 + link,         // OP_BRAPOS
        1 + link + imm2,  // OP_CBRA
        1 + link + imm2,  // OP_CBRAPOS
        1 + link,         // OP_COND
        1 + link,         // OP_SBRA
        1 + link,         // OP_SBRAPOS
        1 + link + imm2,  // OP_SCBRA
        1 + link + imm2,  // OP_SCBRAPOS
        1 + link,         // OP_SCOND
        1 + imm2,         // OP_CREF
        1 + 2 * imm2,     // OP_DNCREF
        1 + imm2,         // OP_RREF
        1 + 2 * imm2,     // OP_DNRREF
        1,                // OP_FALSE
        1,                // OP_TRUE
        1,                // OP_BRAZERO
        1,                // OP_BRAMINZERO
        1,                // OP_BRAPOSZERO
        3,                // OP_MARK
        1,                // OP_PRUNE
        3,                // OP_PRUNE_ARG
        1,                // OP_SKIP
        3,                // OP_SKIP_ARG
        1,                // OP_THEN
        3,                // OP_THEN_ARG
        1,                // OP_COMMIT
        3,                // OP_COMMIT_ARG
        1,                // OP_FAIL
        1,                // OP_ACCEPT
        1,                // OP_ASSERT_ACCEPT
        1 + imm2,         // OP_CLOSE
        1,                // OP_SKIPZERO
        1,                // OP_DEFINE
        1,                // OP_NOT_UCP_WORD_BOUNDARY
        1,                // OP_UCP_WORD_BOUNDARY
    ]
}

/// The lengths of the opcodes for 8-bit code units.
pub static OP_LENGTHS: [usize; OP_TABLE_LENGTH] = op_lengths(LINK_SIZE, IMM2_SIZE, CLASS_MAP_SIZE);
