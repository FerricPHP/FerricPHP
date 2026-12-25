/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps ICU's per-code-point enumerated properties (general category,
 * bidi class, joining type, script) as run tables in a Rust source
 * file. Build: cc gen_uprops.c $(pkg-config --cflags --libs icu-uc)
 * Run: ./a.out > ../src/uprops/data.rs */
#include <stdio.h>
#include <unicode/uchar.h>
#include <unicode/uscript.h>
#include <unicode/uversion.h>

#define MAXCP 0x110000

static int gc(UChar32 c) { return u_charType(c); }
static int bidi(UChar32 c) { return u_charDirection(c); }
static int jt(UChar32 c) { return u_getIntPropertyValue(c, UCHAR_JOINING_TYPE); }
static int script(UChar32 c) {
    UErrorCode st = U_ZERO_ERROR;
    int s = uscript_getScript(c, &st);
    return U_FAILURE(st) ? -1 : s;
}

/* Each run as (first code point, value); a run lasts until the next. */
static void dump(const char *name, const char *doc, int (*f)(UChar32)) {
    int prev = -1, col = 0;
    printf("/// %s: the first code point of each run, and its value.\n", doc);
    printf("pub(super) static %s: &[(u32, u8)] = &[", name);
    for (UChar32 c = 0; c < MAXCP; c++) {
        int v = f(c);
        if (v < 0 || v > 255) { fprintf(stderr, "%s: value %d at %X\n", name, v, c); return; }
        if (v != prev) {
            printf("%s(0x%X, %d),", col++ % 8 ? " " : "\n    ", c, v);
            prev = v;
        }
    }
    printf("\n];\n\n");
}

int main(void) {
    UVersionInfo uv;
    u_getUnicodeVersion(uv);
    printf("// Generated from ICU %s's character properties (Unicode %d.%d) by\n", U_ICU_VERSION, uv[0], uv[1]);
    printf("// crates/php-intl/gen/gen_uprops.c; do not edit.\n");
    printf("//   Copyright © 2016-2023 Unicode, Inc.\n");
    printf("// SPDX-License-Identifier: Unicode-3.0\n");
    printf("//! Character property data for [`super`].\n\n");
    dump("GENERAL_CATEGORY", "`u_charType`", gc);
    dump("BIDI_CLASS", "`u_charDirection`", bidi);
    dump("JOINING_TYPE", "`u_getIntPropertyValue(c, UCHAR_JOINING_TYPE)`", jt);
    dump("SCRIPT", "`uscript_getScript`", script);
    return 0;
}
