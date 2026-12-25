/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps what IntlChar's property methods ask ICU for, per code point: every
 * binary property (u_hasBinaryProperty), every enumerated property
 * (u_getIntPropertyValue) with its minimum and maximum, the u_is*
 * predicates and u_charDigitValue, as tables in a Rust source file.
 * Build: cc gen_uchar.c $(pkg-config --cflags --libs icu-uc)
 * Run: ./a.out > ../src/uprops/props.rs */
#include <stdio.h>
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

int main(void) {
    UVersionInfo uv;
    u_getUnicodeVersion(uv);
    printf("// Generated from ICU %s's character properties (Unicode %d.%d) by\n", U_ICU_VERSION, uv[0], uv[1]);
    printf("// crates/php-intl/gen/gen_uchar.c; do not edit.\n");
    printf("//   Copyright © 2016-2023 Unicode, Inc.\n");
    printf("// SPDX-License-Identifier: Unicode-3.0\n");
    printf("//! The property tables IntlChar reads, for [`super`].\n\n");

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

    printf("/// The `u_is*` predicates IntlChar offers, by PHP method name.\n");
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
    printf("];\n");
    return 0;
}
