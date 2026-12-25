/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps ICU's per-code-point enumerated properties (general category,
 * bidi class, joining type, script) and the character classes of ICU's
 * grapheme cluster rules (data/brkitr/rules/char.txt, its sets evaluated
 * by ICU's UnicodeSet) as run tables in a Rust source file. Build: cc gen_uprops.c $(pkg-config --cflags --libs icu-uc)
 * Run: ./a.out > ../src/uprops/data.rs */
#include <stdio.h>
#include <unicode/uchar.h>
#include <unicode/uscript.h>
#include <unicode/uset.h>
#include <stdlib.h>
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

/* char.txt's sets, in the order of the class values the Rust side uses:
 * the 13 Grapheme_Cluster_Break sets (0 = none of them), then flags. */
static const char *const GCB_SETS[13] = {
    "[\\p{Grapheme_Cluster_Break = CR}]",
    "[\\p{Grapheme_Cluster_Break = LF}]",
    "[[\\p{Grapheme_Cluster_Break = Control}]]",
    "[[\\p{Grapheme_Cluster_Break = Extend}]]",
    "[\\p{Grapheme_Cluster_Break = ZWJ}]",
    "[\\p{Grapheme_Cluster_Break = Regional_Indicator}]",
    "[\\p{Grapheme_Cluster_Break = Prepend}]",
    "[\\p{Grapheme_Cluster_Break = SpacingMark}]",
    "[\\p{Grapheme_Cluster_Break = L}]",
    "[\\p{Grapheme_Cluster_Break = V}]",
    "[\\p{Grapheme_Cluster_Break = T}]",
    "[\\p{Grapheme_Cluster_Break = LV}]",
    "[\\p{Grapheme_Cluster_Break = LVT}]",
};
static const char *const FLAG_SETS[4] = {
    "[:ExtPict:]",
    "[\\p{Gujr}\\p{sc=Telu}\\p{sc=Mlym}\\p{sc=Orya}\\p{sc=Beng}\\p{sc=Deva}&\\p{Indic_Syllabic_Category=Virama}]",
    "[\\p{Gujr}\\p{sc=Telu}\\p{sc=Mlym}\\p{sc=Orya}\\p{sc=Beng}\\p{sc=Deva}&\\p{Indic_Syllabic_Category=Consonant}]",
    "[[\\p{gcb=Extend}-\\p{ccc=0}] \\p{gcb=ZWJ}]",
};
static USet *gcb_sets[13], *flag_sets[4];

static USet *open_set(const char *pattern) {
    UChar u[256];
    UErrorCode st = U_ZERO_ERROR;
    u_uastrcpy(u, pattern);
    USet *set = uset_openPattern(u, -1, &st);
    if (U_FAILURE(st)) { fprintf(stderr, "bad set %s: %s\n", pattern, u_errorName(st)); exit(1); }
    return set;
}

static int grapheme_class(UChar32 c) {
    int v = 0;
    for (int i = 0; i < 13; i++) {
        if (uset_contains(gcb_sets[i], c)) {
            if (v) { fprintf(stderr, "GCB sets overlap at %X\n", c); exit(1); }
            v = i + 1;
        }
    }
    for (int i = 0; i < 4; i++) {
        if (uset_contains(flag_sets[i], c)) v |= 0x10 << i;
    }
    return v;
}

int main(void) {
    for (int i = 0; i < 13; i++) gcb_sets[i] = open_set(GCB_SETS[i]);
    for (int i = 0; i < 4; i++) flag_sets[i] = open_set(FLAG_SETS[i]);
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
    dump("GRAPHEME_CLASS", "The class of `c` in ICU's grapheme cluster rules (`char.txt`): its\n/// `Grapheme_Cluster_Break` set (1-13), with flags for `$Extended_Pict`,\n/// `$Virama`, `$LinkingConsonant` and `$ExtCccZwj`", grapheme_class);
    return 0;
}
