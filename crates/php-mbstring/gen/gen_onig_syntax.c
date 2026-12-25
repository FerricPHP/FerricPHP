/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps the syntax tables (OnigSyntaxType: regsyntax.c and regparse.c) of
 * the Oniguruma that php-mbstring links, for the syntaxes mb_regex_set_options()
 * can select, as statics in a Rust source file.
 * Build: gcc gen_onig_syntax.c -lonig
 * Run: ./a.out > ../src/onig_syntax.rs */
#include <stdio.h>
#include <oniguruma.h>

static void dump(const char *name, const char *rust, const char *php,
                 const OnigSyntaxType *s) {
    const OnigMetaCharTableType *m = &s->meta_char_table;
    printf("/// `OnigSyntax%s` (`mb_regex_set_options()` option `%s`).\n", name, php);
    printf("pub(crate) static %s: SyntaxType = SyntaxType {\n", rust);
    printf("    op: 0x%08x,\n    op2: 0x%08x,\n    behavior: 0x%08x,\n    options: 0x%08x,\n",
           s->op, s->op2, s->behavior, s->options);
    printf("    meta_char_table: [0x%x, 0x%x, 0x%x, 0x%x, 0x%x, 0x%x],\n};\n\n",
           m->esc, m->anychar, m->anytime, m->zero_or_one_time, m->one_or_more_time,
           m->anychar_anytime);
}

int main(void) {
    printf("// Generated from Oniguruma %s's syntax tables (regsyntax.c, regparse.c) by\n"
           "// crates/php-mbstring/gen/gen_onig_syntax.c; do not edit.\n"
           "//   Copyright (c) 2002-2021  K.Kosako (regsyntax.c), 2002-2023 (regparse.c)\n"
           "//   All rights reserved.\n"
           "// SPDX-License-Identifier: BSD-2-Clause\n"
           "//! The syntaxes `onig_new()` is given, for [`super`].\n\n"
           "use super::SyntaxType;\n\n",
           onig_version());
    dump("Java", "JAVA", "j", &OnigSyntaxJava);
    dump("GnuRegex", "GNU_REGEX", "u", &OnigSyntaxGnuRegex);
    dump("Grep", "GREP", "g", &OnigSyntaxGrep);
    dump("Emacs", "EMACS", "c", &OnigSyntaxEmacs);
    dump("Ruby", "RUBY", "r", &OnigSyntaxRuby);
    dump("Perl", "PERL", "z", &OnigSyntaxPerl);
    dump("PosixBasic", "POSIX_BASIC", "b", &OnigSyntaxPosixBasic);
    dump("PosixExtended", "POSIX_EXTENDED", "d", &OnigSyntaxPosixExtended);
    return 0;
}
