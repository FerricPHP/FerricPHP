/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps what IntlChar's property methods ask ICU for, per code point: every
 * binary property (u_hasBinaryProperty), every enumerated property
 * (u_getIntPropertyValue) with its minimum and maximum, the u_is*
 * predicates, u_charDigitValue, the simple mappings (u_tolower, u_toupper,
 * u_totitle, u_charMirror, u_getBidiPairedBracket, u_foldCase),
 * u_getNumericValue, u_charAge, u_getFC_NFKC_Closure, and the property
 * and value names (u_getPropertyName, u_getPropertyValueName), as tables
 * in a Rust source file.
 * With the argument "names", it dumps the character names (u_charName)
 * instead.
 * Build: cc gen_uchar.c $(pkg-config --cflags --libs icu-uc)
 * Run: ./a.out > ../src/uprops/props.rs; ./a.out names > ../src/uprops/names.rs */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unicode/uchar.h>
#include <unicode/ustring.h>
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

/* The property numbers that exist. */
static const int RANGES[][2] = {
    {0, UCHAR_BINARY_LIMIT}, {UCHAR_INT_START, UCHAR_INT_LIMIT},
    {UCHAR_MASK_START, UCHAR_MASK_LIMIT}, {UCHAR_DOUBLE_START, UCHAR_DOUBLE_LIMIT},
    {UCHAR_STRING_START, UCHAR_STRING_LIMIT},
    {UCHAR_OTHER_PROPERTY_START, UCHAR_OTHER_PROPERTY_LIMIT},
};
#define NRANGES (int)(sizeof RANGES / sizeof RANGES[0])
#define MAXCHOICE 16

/* A name list as a Rust slice, "" where a choice has no name; returns
 * whether there is any name. */
static int names(const char *(*get)(int, int, int), int a, int b, int print) {
    int last = -1;
    for (int k = 0; k < MAXCHOICE; k++)
        if (get(a, b, k)) last = k;
    if (print && last >= 0) {
        printf("&[");
        for (int k = 0; k <= last; k++) {
            const char *n = get(a, b, k);
            printf("%s\"%s\"", k ? ", " : "", n ? n : "");
        }
        printf("]");
    }
    return last >= 0;
}

static const char *prop_name(int p, int unused, int k) {
    (void)unused;
    return u_getPropertyName((UProperty)p, (UPropertyNameChoice)k);
}
static const char *value_name(int p, int v, int k) {
    return u_getPropertyValueName((UProperty)p, v, (UPropertyNameChoice)k);
}

/* The values worth asking for names: the general category masks for
 * UCHAR_GENERAL_CATEGORY_MASK, else -5 to 1005, past every maximum. */
static int candidates(int p, int *out) {
    int n = 0;
    if (p == UCHAR_GENERAL_CATEGORY_MASK) {
        static const int GROUPS[] = {U_GC_L_MASK, U_GC_LC_MASK, U_GC_M_MASK, U_GC_N_MASK,
                                     U_GC_Z_MASK, U_GC_C_MASK, U_GC_P_MASK, U_GC_S_MASK};
        out[n++] = 0;
        for (int i = 0; i < 31; i++) out[n++] = 1 << i;
        for (int i = 0; i < 8; i++) out[n++] = GROUPS[i];
        /* sorted, as the Rust side binary-searches nothing but reads in order */
        for (int i = 1; i < n; i++)
            for (int j = i; j > 0 && out[j - 1] > out[j]; j--) {
                int t = out[j]; out[j] = out[j - 1]; out[j - 1] = t;
            }
    } else {
        for (int v = -5; v <= 1005; v++) out[n++] = v;
    }
    return n;
}

/* The name of c for a choice, "" for none. */
static const char *name_of(UChar32 c, int choice) {
    static char b[256];
    UErrorCode st = U_ZERO_ERROR;
    if (u_charName(c, (UCharNameChoice)choice, b, sizeof b, &st) <= 0 || U_FAILURE(st)) b[0] = 0;
    return b;
}

/* Whether c's modern name is a prefix and its own hex code point; *plen
 * gets the prefix length. */
static int hex_named(UChar32 c, size_t *plen) {
    const char *n = name_of(c, U_UNICODE_CHAR_NAME);
    char hex[16];
    snprintf(hex, sizeof hex, "-%04X", c);
    size_t nl = strlen(n), hl = strlen(hex);
    if (nl <= hl || strcmp(n + nl - hl, hex)) return 0;
    *plen = nl - hl + 1;
    return 1;
}

static int dump_names(void) {
    UVersionInfo uv;
    u_getUnicodeVersion(uv);
    printf("// Generated from ICU %s's character names (Unicode %d.%d) by\n", U_ICU_VERSION, uv[0], uv[1]);
    printf("// crates/php-intl/gen/gen_uchar.c names; do not edit.\n");
    printf("//   Copyright © 2016-2023 Unicode, Inc.\n");
    printf("// SPDX-License-Identifier: Unicode-3.0\n");
    printf("//! The character names `IntlChar` reads, for [`super`].\n\n");

    printf("/// The code points named by a prefix and their own hex code point:\n"
           "/// (first, last, prefix).\n");
    printf("pub(super) static HEX_RANGES: &[(u32, u32, &str)] = &[\n");
    {
        char pfx[128] = "";
        UChar32 first = -1, last = -1;
        for (UChar32 c = 0; c <= MAXCP; c++) {
            size_t pl;
            int h = c < MAXCP && hex_named(c, &pl);
            const char *n = h ? name_of(c, 0) : "";
            if (first >= 0 && (!h || c != last + 1 || strncmp(n, pfx, strlen(pfx)) || strlen(pfx) != pl)) {
                printf("    (0x%X, 0x%X, \"%s\"),\n", first, last, pfx);
                first = -1;
            }
            if (h) {
                if (first < 0) {
                    first = c;
                    memcpy(pfx, n, pl);
                    pfx[pl] = 0;
                }
                last = c;
            }
        }
    }
    printf("];\n\n");

    /* The explicit names: neither hex-numbered nor Hangul syllables. */
    printf("/// Each run of code points with explicit names: (first, last, index of\n"
           "/// the first's name in `NAMES`).\n");
    printf("pub(super) static NAME_RUNS: &[(u32, u32, u32)] = &[");
    long count = 0;
    {
        UChar32 first = -1, last = -1;
        long at = 0;
        int col = 0;
        for (UChar32 c = 0; c <= MAXCP; c++) {
            size_t pl;
            int named = c < MAXCP && !(c >= 0xAC00 && c <= 0xD7A3) && !hex_named(c, &pl) && *name_of(c, 0);
            if (first >= 0 && (!named || c != last + 1)) {
                printf("%s(0x%X, 0x%X, %ld),", col++ % 5 ? " " : "\n    ", first, last, at);
                first = -1;
            }
            if (named) {
                if (first < 0) { first = c; at = count; }
                last = c;
                count++;
            }
        }
    }
    printf("\n];\n\n");

    printf("/// The explicit names in code point order, each ending in a newline.\n");
    printf("pub(super) static NAMES: &str = \"\\\n");
    long marks[65536], nmarks = 0, off = 0, k = 0;
    for (UChar32 c = 0; c < MAXCP; c++) {
        size_t pl;
        if ((c >= 0xAC00 && c <= 0xD7A3) || hex_named(c, &pl)) continue;
        const char *n = name_of(c, 0);
        if (!*n) continue;
        if (k++ % 64 == 0) marks[nmarks++] = off;
        printf("%s\\n\\\n", n);
        off += (long)strlen(n) + 1;
    }
    printf("\";\n\n");
    printf("/// The byte offset in `NAMES` of every 64th name.\n");
    printf("pub(super) static NAME_MARKS: &[u32] = &[");
    for (long i = 0; i < nmarks; i++) printf("%s%ld,", i % 10 ? " " : "\n    ", marks[i]);
    printf("\n];\n\n");
    printf("/// The number of explicit names.\n#[cfg(test)]\npub(super) const NAME_COUNT: usize = %ld;\n\n", count);

    printf("/// `U_CHAR_NAME_ALIAS`: the code points with a correction alias.\n");
    printf("pub(super) static ALIASES: &[(u32, &str)] = &[\n");
    for (UChar32 c = 0; c < MAXCP; c++) {
        const char *n = name_of(c, U_CHAR_NAME_ALIAS);
        if (*n) printf("    (0x%X, \"%s\"),\n", c, n);
    }
    printf("];\n");
    /* No Unicode 1.0 names are left in ICU's data. */
    for (UChar32 c = 0; c < MAXCP; c++)
        if (*name_of(c, U_UNICODE_10_CHAR_NAME)) {
            fprintf(stderr, "U+%04X has a Unicode 1.0 name\n", c);
            return 1;
        }
    return 0;
}

int main(int argc, char **argv) {
    if (argc > 1 && !strcmp(argv[1], "names")) return dump_names();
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

    printf("/// `u_getPropertyName(which, choice)`: each property's names by\n"
           "/// choice, `\"\"` where it has none.\n");
    printf("pub(super) static PROPERTY_NAMES: &[(i32, &[&str])] = &[\n");
    for (int r = 0; r < NRANGES; r++)
        for (int p = RANGES[r][0]; p < RANGES[r][1]; p++)
            if (names(prop_name, p, 0, 0)) {
                printf("    (0x%X, ", p);
                names(prop_name, p, 0, 1);
                printf("),\n");
            }
    printf("];\n\n");

    printf("/// `u_getPropertyValueName(which, value, choice)`: each property's\n"
           "/// named values and their names by choice, `\"\"` where there is none.\n");
    printf("pub(super) static VALUE_NAMES: &[(i32, &[(i32, &[&str])])] = &[\n");
    {
        static int vals[2048];
        for (int r = 0; r < NRANGES; r++)
            for (int p = RANGES[r][0]; p < RANGES[r][1]; p++) {
                int n = candidates(p, vals), any = 0;
                for (int i = 0; i < n; i++) any |= names(value_name, p, vals[i], 0);
                if (!any) continue;
                printf("    (0x%X, &[", p);
                for (int i = 0, col = 0; i < n; i++)
                    if (names(value_name, p, vals[i], 0)) {
                        printf("%s(%d, ", col++ % 3 ? " " : "\n        ", vals[i]);
                        names(value_name, p, vals[i], 1);
                        printf("),");
                    }
                printf("\n    ]),\n");
            }
    }
    printf("];\n\n");

    printf("/// `u_getFC_NFKC_Closure(c)`: the code points whose closure is not\n"
           "/// empty, and the closure.\n");
    printf("pub(super) static FC_NFKC_CLOSURE: &[(u32, &str)] = &[");
    {
        int col = 0;
        for (UChar32 c = 0; c < MAXCP; c++) {
            UChar u[64];
            UErrorCode st = U_ZERO_ERROR;
            int32_t n = u_getFC_NFKC_Closure(c, u, 64, &st);
            if (U_FAILURE(st) || n <= 0) continue;
            printf("%s(0x%X, \"", col++ % 4 ? " " : "\n    ", c);
            for (int32_t i = 0; i < n;) {
                UChar32 x;
                U16_NEXT(u, i, n, x);
                printf("\\u{%X}", x);
            }
            printf("\"),");
        }
    }
    printf("\n];\n\n");

    printf("/// `u_getUnicodeVersion()`.\n");
    printf("pub(super) const UNICODE_VERSION: [u8; 4] = [%d, %d, %d, %d];\n", uv[0], uv[1], uv[2], uv[3]);
    return 0;
}
