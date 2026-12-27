/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps the Unicode ctype data of the Oniguruma that php-mbstring links
 * (unicode.c, unicode_property_data.c): the ctype bits of U+0000 to U+00FF
 * (EncUNICODE_ISO_8859_1_CtypeTable) through onigenc_unicode_is_code_ctype,
 * and the code-point ranges of every ctype (CodeRanges, with the arrays
 * several ctypes share written once) through
 * onigenc_unicode_ctype_code_range, as statics in a Rust source file.
 * Build: gcc gen_onig_unicode.c -lonig
 * Run: ./a.out > ../src/onig_unicode_data.rs */
#include <stdio.h>
#include <stdlib.h>
#include <oniguruma.h>

/* From regenc.h, which is not installed. */
extern int onigenc_unicode_is_code_ctype(OnigCodePoint code, unsigned int ctype);
extern int onigenc_unicode_ctype_code_range(OnigCtype ctype, const OnigCodePoint *ranges[]);

#define MAX_CTYPES 4096

int main(void) {
    static const OnigCodePoint *seen[MAX_CTYPES];
    static int index_of[MAX_CTYPES];
    int nseen = 0, n;

    printf("// Generated from Oniguruma %s's Unicode data (unicode.c,\n"
           "// unicode_property_data.c) by crates/php-mbstring/gen/gen_onig_unicode.c;\n"
           "// do not edit.\n"
           "//   Copyright (c) 2002-2020  K.Kosako (unicode.c)\n"
           "//   Copyright (c) 2016-2023  K.Kosako (unicode_property_data.c)\n"
           "//   All rights reserved.\n"
           "// SPDX-License-Identifier: BSD-2-Clause\n"
           "//! The Unicode ctype data, for [`super`].\n\n",
           onig_version());

    printf("/// `EncUNICODE_ISO_8859_1_CtypeTable`: bit `t` is ctype `t` of the code.\n"
           "pub(super) static LATIN1_CTYPE: [u16; 256] = [");
    for (int c = 0; c < 256; c++) {
        unsigned bits = 0;
        for (unsigned t = 0; t <= ONIGENC_MAX_STD_CTYPE; t++)
            if (onigenc_unicode_is_code_ctype((OnigCodePoint)c, t)) bits |= 1u << t;
        printf("%s0x%04x,", c % 8 ? " " : "\n    ", bits);
    }
    printf("\n];\n\n");

    for (n = 0; n < MAX_CTYPES; n++) {
        const OnigCodePoint *r = NULL;
        int ret = onigenc_unicode_ctype_code_range((OnigCtype)n, &r);
        if (ret == ONIGERR_TYPE_BUG) break;
        if (ret != 0 || r == NULL) {
            fprintf(stderr, "ctype %d: %d\n", n, ret);
            return 1;
        }
        int k;
        for (k = 0; k < nseen && seen[k] != r; k++) {}
        if (k == nseen) {
            seen[nseen++] = r;
            printf("static CR_%d: [u32; %u] = [", k, 1 + 2 * r[0]);
            for (unsigned i = 0; i < 1 + 2 * r[0]; i++)
                printf("%s0x%x,", i % 8 ? " " : "\n    ", r[i]);
            printf("\n];\n");
        }
        index_of[n] = k;
    }
    if (n == MAX_CTYPES) {
        fprintf(stderr, "no end of ctypes\n");
        return 1;
    }
    printf("\n/// `CodeRanges`: per ctype, a count, then the ranges' first and last codes.\n"
           "pub(super) static CODE_RANGES: [&[u32]; %d] = [", n);
    for (int i = 0; i < n; i++)
        printf("%s&CR_%d,", i % 8 ? " " : "\n    ", index_of[i]);
    printf("\n];\n");
    return 0;
}
