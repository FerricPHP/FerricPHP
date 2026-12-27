// Generated from Oniguruma 6.9.9's syntax tables (regsyntax.c, regparse.c) by
// crates/php-mbstring/gen/gen_onig_syntax.c; do not edit.
//   Copyright (c) 2002-2021  K.Kosako (regsyntax.c), 2002-2023 (regparse.c)
//   All rights reserved.
// SPDX-License-Identifier: BSD-2-Clause
//! The syntaxes `onig_new()` is given, for [`super`].

use super::SyntaxType;

/// `OnigSyntaxJava` (`mb_regex_set_options()` option `j`).
pub(crate) static JAVA: SyntaxType = SyntaxType {
    op: 0x3ff7d556,
    op2: 0x00016077,
    behavior: 0x80a00c4b,
    options: 0x00000008,
    meta_char_table: [0x5c, 0x0, 0x0, 0x0, 0x0, 0x0],
};

/// `OnigSyntaxGnuRegex` (`mb_regex_set_options()` option `u`).
pub(crate) static GNU_REGEX: SyntaxType = SyntaxType {
    op: 0x01ffd556,
    op2: 0x00000000,
    behavior: 0x80a0000b,
    options: 0x00000000,
    meta_char_table: [0x5c, 0x0, 0x0, 0x0, 0x0, 0x0],
};

/// `OnigSyntaxGrep` (`mb_regex_set_options()` option `g`).
pub(crate) static GREP: SyntaxType = SyntaxType {
    op: 0x019f2aa6,
    op2: 0x00000000,
    behavior: 0x00504000,
    options: 0x00000000,
    meta_char_table: [0x5c, 0x0, 0x0, 0x0, 0x0, 0x0],
};

/// `OnigSyntaxEmacs` (`mb_regex_set_options()` option `c`).
pub(crate) static EMACS: SyntaxType = SyntaxType {
    op: 0x04832a56,
    op2: 0x00008000,
    behavior: 0x00400000,
    options: 0x00000000,
    meta_char_table: [0x5c, 0x0, 0x0, 0x0, 0x0, 0x0],
};

/// `OnigSyntaxRuby` (`mb_regex_set_options()` option `r`).
pub(crate) static RUBY: SyntaxType = SyntaxType {
    op: 0xfff7d556,
    op2: 0x06eb7bda,
    behavior: 0x83a003db,
    options: 0x00000000,
    meta_char_table: [0x5c, 0x0, 0x0, 0x0, 0x0, 0x0],
};

/// `OnigSyntaxPerl` (`mb_regex_set_options()` option `z`).
pub(crate) static PERL: SyntaxType = SyntaxType {
    op: 0xfff7d556,
    op2: 0x37e30037,
    behavior: 0x80a0040b,
    options: 0x00000008,
    meta_char_table: [0x5c, 0x0, 0x0, 0x0, 0x0, 0x0],
};

/// `OnigSyntaxPosixBasic` (`mb_regex_set_options()` option `b`).
pub(crate) static POSIX_BASIC: SyntaxType = SyntaxType {
    op: 0x05832206,
    op2: 0x00000000,
    behavior: 0x00004000,
    options: 0x0000000c,
    meta_char_table: [0x5c, 0x0, 0x0, 0x0, 0x0, 0x0],
};

/// `OnigSyntaxPosixExtended` (`mb_regex_set_options()` option `d`).
pub(crate) static POSIX_EXTENDED: SyntaxType = SyntaxType {
    op: 0x05831556,
    op2: 0x00000000,
    behavior: 0x80800007,
    options: 0x0000000c,
    meta_char_table: [0x5c, 0x0, 0x0, 0x0, 0x0, 0x0],
};

