/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps what IntlChar's property methods ask ICU for, per code point: every
 * binary property (u_hasBinaryProperty), every enumerated property
 * (u_getIntPropertyValue) with its minimum and maximum, the u_is*
 * predicates, u_charDigitValue, the simple mappings (u_tolower, u_toupper,
 * u_totitle, u_charMirror, u_getBidiPairedBracket, u_foldCase),
 * u_getNumericValue and u_charAge, as tables in a Rust source file.
 * Build: cc gen_uchar.c $(pkg-config --cflags --libs icu-uc)
 * Run: ./a.out > ../src/uprops/props.rs */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unicode/uchar.h>
#include <unicode/uversion.h>

#define MAXCP 0x110000

/* The code points where membership changes, the first one entering. */
static void flips(int (*has)(UChar32, int), int arg) {
    int prev = 0, col = 0;
    printf("    &[");
    for (UChar32 c = 0; c < MAXCP; c++) {
        int v = has(c, arg) != 0;
        if (v != prev) {
            printf("%s0x%X,", col++ % 12 ? " " : "\n        ", c);
            prev = v;
        }
    }
    printf("\n    ],\n");
}

static int binary(UChar32 c, int which) { return u_hasBinaryProperty(c, (UProperty)which); }

typedef UBool (*pred_fn)(UChar32);
static const struct { const char *name; pred_fn f; } PREDS[] = {
    {"isUAlphabetic", u_isUAlphabetic}, {"isULowercase", u_isULowercase},
    {"isUUppercase", u_isUUppercase}, {"isUWhiteSpace", u_isUWhiteSpace},
    {"islower", u_islower}, {"isupper", u_isupper}, {"istitle", u_istitle},
    {"isdigit", u_isdigit}, {"isalpha", u_isalpha}, {"isalnum", u_isalnum},
    {"isxdigit", u_isxdigit}, {"ispunct", u_ispunct}, {"isgraph", u_isgraph},
    {"isblank", u_isblank}, {"isdefined", u_isdefined}, {"isspace", u_isspace},
    {"isJavaSpaceChar", u_isJavaSpaceChar}, {"isWhitespace", u_isWhitespace},
    {"iscntrl", u_iscntrl}, {"isISOControl", u_isISOControl}, {"isprint", u_isprint},
    {"isbase", u_isbase}, {"isMirrored", u_isMirrored}, {"isIDStart", u_isIDStart},
    {"isIDPart", u_isIDPart}, {"isIDIgnorable", u_isIDIgnorable},
    {"isJavaIDStart", u_isJavaIDStart}, {"isJavaIDPart", u_isJavaIDPart},
};
#define NPREDS (int)(sizeof PREDS / sizeof PREDS[0])

static int pred(UChar32 c, int k) { return PREDS[k].f(c); }

/* Each run as (first code point, value); a run lasts until the next. */
static void runs(int (*f)(UChar32, int), int arg, const char *ty) {
    int prev = -999999, col = 0;
    (void)ty;
    printf("    &[");
    for (UChar32 c = 0; c < MAXCP; c++) {
        int v = f(c, arg);
        if (v != prev) {
            printf("%s(0x%X, %d),", col++ % 8 ? " " : "\n        ", c, v);
            prev = v;
        }
    }
    printf("\n    ],\n");
}

static int intprop(UChar32 c, int which) { return u_getIntPropertyValue(c, (UProperty)which); }
static int digit(UChar32 c, int unused) { (void)unused; return u_charDigitValue(c); }

typedef UChar32 (*map_fn)(UChar32);
static UChar32 fold_default(UChar32 c) { return u_foldCase(c, U_FOLD_CASE_DEFAULT); }
static UChar32 fold_turkic(UChar32 c) { return u_foldCase(c, U_FOLD_CASE_EXCLUDE_SPECIAL_I); }
static const struct { const char *name; map_fn f; } MAPS[] = {
    {"charMirror", u_charMirror}, {"tolower", u_tolower}, {"toupper", u_toupper},
    {"totitle", u_totitle}, {"getBidiPairedBracket", u_getBidiPairedBracket},
    {"foldCase", fold_default}, {"foldCaseTurkic", fold_turkic},
};
#define NMAPS (int)(sizeof MAPS / sizeof MAPS[0])

/* Every code point the mapping changes, with what it maps to. */
static void pairs(map_fn f) {
    int col = 0;
    printf("    &[");
    for (UChar32 c = 0; c < MAXCP; c++) {
        UChar32 m = f(c);
        if (m != c) printf("%s(0x%X, 0x%X),", col++ % 6 ? " " : "\n        ", c, m);
    }
    printf("\n    ],\n");
}

/* The shortest decimal that reads back as d, as a Rust f64 literal. */
static void shortest(double d, char *buf, size_t n) {
    for (int p = 1; p <= 17; p++) {
        snprintf(buf, n, "%.*g", p, d);
        if (strtod(buf, NULL) == d) break;
    }
    if (!strpbrk(buf, ".e")) strncat(buf, ".0", n - strlen(buf) - 1);
}

int main(void) {
    UVersionInfo uv;
    u_getUnicodeVersion(uv);
    printf("// Generated from ICU %s's character properties (Unicode %d.%d) by\n", U_ICU_VERSION, uv[0], uv[1]);
    printf("// crates/php-intl/gen/gen_uchar.c; do not edit.\n");
    printf("//   Copyright © 2016-2023 Unicode, Inc.\n");
    printf("// SPDX-License-Identifier: Unicode-3.0\n");
    printf("//! The property tables `IntlChar` reads, for [`super`].\n\n");

    printf("/// `UCHAR_BINARY_LIMIT`.\npub(super) const BINARY_LIMIT: i32 = %d;\n\n", UCHAR_BINARY_LIMIT);
    printf("/// `UCHAR_INT_START` and `UCHAR_INT_LIMIT`.\npub(super) const INT_START: i32 = 0x%X;\n"
           "pub(super) const INT_LIMIT: i32 = 0x%X;\n\n", UCHAR_INT_START, UCHAR_INT_LIMIT);

    printf("/// `u_hasBinaryProperty(c, which)` by `which`: the code points where\n"
           "/// the answer changes, the first one turning it on.\n");
    printf("pub(super) static BINARY: [&[u32]; %d] = [\n", UCHAR_BINARY_LIMIT);
    for (int p = 0; p < UCHAR_BINARY_LIMIT; p++) flips(binary, p);
    printf("];\n\n");

    printf("/// `u_getIntPropertyValue(c, which)` by `which - INT_START`: the first\n"
           "/// code point of each run, and its value.\n");
    printf("pub(super) static INT: [&[(u32, u16)]; %d] = [\n", UCHAR_INT_LIMIT - UCHAR_INT_START);
    for (int p = UCHAR_INT_START; p < UCHAR_INT_LIMIT; p++) runs(intprop, p, "u16");
    printf("];\n\n");

    printf("/// `u_getIntPropertyMinValue` and `u_getIntPropertyMaxValue` by\n"
           "/// `which - INT_START`.\n");
    printf("pub(super) static INT_MIN_MAX: [(i32, i32); %d] = [", UCHAR_INT_LIMIT - UCHAR_INT_START);
    for (int p = UCHAR_INT_START; p < UCHAR_INT_LIMIT; p++)
        printf("%s(%d, %d),", (p - UCHAR_INT_START) % 8 ? " " : "\n    ",
               u_getIntPropertyMinValue((UProperty)p), u_getIntPropertyMaxValue((UProperty)p));
    printf("\n];\n\n");

    printf("/// The `u_is*` predicates `IntlChar` offers, by PHP method name.\n");
    printf("pub(super) static PREDICATE_NAMES: [&str; %d] = [", NPREDS);
    for (int k = 0; k < NPREDS; k++) printf("%s\"%s\",", k % 6 ? " " : "\n    ", PREDS[k].name);
    printf("\n];\n\n");
    printf("/// Each predicate's code points where the answer changes, in\n"
           "/// `PREDICATE_NAMES` order.\n");
    printf("pub(super) static PREDICATES: [&[u32]; %d] = [\n", NPREDS);
    for (int k = 0; k < NPREDS; k++) flips(pred, k);
    printf("];\n\n");

    printf("/// `u_charDigitValue(c)`: the first code point of each run, and its value.\n");
    printf("pub(super) static DIGIT: [&[(u32, i8)]; 1] = [\n");
    runs(digit, 0, "i8");
    printf("];\n\n");

    printf("/// The simple mappings `IntlChar` offers, by PHP method name\n"
           "/// (`foldCaseTurkic` is `u_foldCase` with `U_FOLD_CASE_EXCLUDE_SPECIAL_I`).\n");
    printf("pub(super) static MAPPING_NAMES: [&str; %d] = [", NMAPS);
    for (int k = 0; k < NMAPS; k++) printf("%s\"%s\",", k % 4 ? " " : "\n    ", MAPS[k].name);
    printf("\n];\n\n");
    printf("/// Each mapping's code points that map to another, in\n"
           "/// `MAPPING_NAMES` order, sorted.\n");
    printf("pub(super) static MAPPINGS: [&[(u32, u32)]; %d] = [\n", NMAPS);
    for (int k = 0; k < NMAPS; k++) pairs(MAPS[k].f);
    printf("];\n\n");

    {
        char buf[64];
        double prev = 0;
        int col = 0;
        printf("/// `u_getNumericValue(c)`: the first code point of each run, and its\n"
               "/// value (`U_NO_NUMERIC_VALUE`, -123456789, for none).\n");
        printf("pub(super) static NUMERIC: &[(u32, f64)] = &[");
        for (UChar32 c = 0; c < MAXCP; c++) {
            double v = u_getNumericValue(c);
            if (c == 0 || v != prev) {
                shortest(v, buf, sizeof buf);
                printf("%s(0x%X, %s),", col++ % 6 ? " " : "\n    ", c, buf);
                prev = v;
            }
        }
        printf("\n];\n\n");
    }

    {
        unsigned prev = 0;
        int col = 0;
        printf("/// `u_charAge(c)`: the first code point of each run, and its version\n"
               "/// as one big-endian `u32`.\n");
        printf("pub(super) static AGE: &[(u32, u32)] = &[");
        for (UChar32 c = 0; c < MAXCP; c++) {
            UVersionInfo v;
            u_charAge(c, v);
            unsigned a = (unsigned)v[0] << 24 | (unsigned)v[1] << 16 | (unsigned)v[2] << 8 | v[3];
            if (c == 0 || a != prev) {
                printf("%s(0x%X, 0x%X),", col++ % 6 ? " " : "\n    ", c, a);
                prev = a;
            }
        }
        printf("\n];\n\n");
    }

    printf("/// `u_getUnicodeVersion()`.\n");
    printf("pub(super) const UNICODE_VERSION: [u8; 4] = [%d, %d, %d, %d];\n", uv[0], uv[1], uv[2], uv[3]);
    return 0;
}
