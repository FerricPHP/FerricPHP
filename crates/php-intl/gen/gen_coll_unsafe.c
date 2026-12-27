/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps, for ICU4C's root collator and each tailoring of its coll tree,
 * the code units RuleBasedCollator::doCompare() treats as unsafe for
 * starting a comparison after an identical prefix
 * (CollationData::isUnsafeBackward(c, numeric)), and the prefix conditions
 * of its mappings, which look back past that start, as a Rust source file.
 *
 * The root set is built as collationdatareader.cpp builds it: the set
 * precomputed in collunsafe.h, the ranges ucadata.icu adds, and each lead
 * surrogate of a block holding an unsafe code point. A tailoring adds the
 * ranges its binary carries (ucol_cloneBinary() writes those that are not
 * root's). Digits from U+0660 are unsafe where the data's trie tags them
 * DIGIT_TAG (CollationData::isDigit()): every one in the root data, only
 * the tailored ones in a tailoring's. They are found by comparing "1"+d
 * with "1n": backing up compares the numbers 1d and 1 (greater), not
 * backing up compares d with n (less).
 *
 * Build: CCACHE_DISABLE=1 gcc -I<icu4c 74.2>/source/i18n gen_coll_unsafe.c \
 *            $(pkg-config --cflags --libs icu-i18n)
 * Run: ./a.out > ../src/icu4x/coll_unsafe_data.rs */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unicode/uchar.h>
#include <unicode/ucol.h>
#include <unicode/udata.h>
#include <unicode/ures.h>
#include <unicode/uset.h>
#include <unicode/utf16.h>
#include <unicode/uversion.h>

/* collunsafe.h declares its arrays with these types. */
#include <stdint.h>
#include "collunsafe.h"

#define IX_INDEXES_LENGTH 0
#define IX_UNSAFE_BWD_OFFSET 14
#define COLL_TREE U_ICUDATA_NAME U_TREE_SEPARATOR_STRING "coll"

static void die(const char *what, UErrorCode st) {
    fprintf(stderr, "%s: %s\n", what, u_errorName(st));
    exit(1);
}

/* Adds the serialized set in `data` (units of 16 bits) to `to`. */
static void add_serialized(USet *to, const uint16_t *data, int32_t units) {
    USerializedSet ss;
    if (!uset_getSerializedSet(&ss, data, units)) {
        die("uset_getSerializedSet", U_INVALID_FORMAT_ERROR);
    }
    int32_t n = uset_getSerializedRangeCount(&ss);
    for (int32_t i = 0; i < n; i++) {
        UChar32 s, e;
        uset_getSerializedRange(&ss, i, &s, &e);
        uset_addRange(to, s, e);
    }
}

/* Adds the unsafe-backward ranges of a collation binary whose indexes start
 * at `ix`. */
static void add_binary_ranges(USet *to, const uint8_t *ix) {
    const int32_t *indexes = (const int32_t *)ix;
    int32_t len = indexes[IX_INDEXES_LENGTH];
    if (len <= IX_UNSAFE_BWD_OFFSET + 1) {
        return;
    }
    int32_t start = indexes[IX_UNSAFE_BWD_OFFSET];
    int32_t limit = indexes[IX_UNSAFE_BWD_OFFSET + 1];
    if (limit - start >= 2) {
        add_serialized(to, (const uint16_t *)(ix + start), (limit - start) / 2);
    }
}

/* collationdatareader.cpp: each lead surrogate whose 1024 code points are
 * not all safe is unsafe. */
static void add_leads(USet *s) {
    UChar32 c = 0x10000;
    for (UChar32 lead = 0xd800; lead < 0xdc00; ++lead, c += 0x400) {
        int any = 0;
        for (UChar32 x = c; x <= c + 0x3ff && !any; x++) {
            any = uset_contains(s, x);
        }
        if (any) {
            uset_add(s, lead);
        }
    }
}

/* The digits from U+0660 on which `coll` (numeric on) backs up. */
static void add_digits(USet *to, UCollator *coll) {
    UErrorCode st = U_ZERO_ERROR;
    ucol_setAttribute(coll, UCOL_NUMERIC_COLLATION, UCOL_ON, &st);
    if (U_FAILURE(st)) die("ucol_setAttribute", st);
    UChar zero[1] = {0x30}, n[1] = {0x6e};
    if (ucol_strcoll(coll, zero, 1, n, 1) != UCOL_LESS) {
        die("digits do not sort before n", U_INTERNAL_PROGRAM_ERROR);
    }
    for (UChar32 c = 0x660; c <= 0xffff; c++) {
        if (u_charType(c) != U_DECIMAL_DIGIT_NUMBER) continue;
        UChar l[2] = {0x31, (UChar)c}, r[2] = {0x31, 0x6e};
        if (ucol_strcoll(coll, l, 2, r, 2) == UCOL_GREATER) {
            uset_add(to, c);
        }
    }
}

/* Prints the BMP part of `s` as Rust (u16, u16) ranges. */
static void print_ranges(const USet *s) {
    printf("&[");
    int32_t n = uset_getItemCount(s);
    int first = 1;
    for (int32_t i = 0; i < n; i++) {
        UChar32 a, b;
        UErrorCode st = U_ZERO_ERROR;
        if (uset_getItem(s, i, &a, &b, NULL, 0, &st) != 0) continue;
        if (a > 0xffff) break;
        if (b > 0xffff) b = 0xffff;
        printf("%s(0x%04X, 0x%04X)", first ? "" : ", ", a, b);
        first = 0;
    }
    printf("]");
}

/* Prints `s` as Rust (u32, u32) ranges. */
static void print_ranges32(const USet *s) {
    printf("&[");
    int32_t n = uset_getItemCount(s);
    int first = 1;
    for (int32_t i = 0; i < n; i++) {
        UChar32 a, b;
        UErrorCode st = U_ZERO_ERROR;
        if (uset_getItem(s, i, &a, &b, NULL, 0, &st) != 0) continue;
        printf("%s(0x%04X, 0x%04X)", first ? "" : ", ", a, b);
        first = 0;
    }
    printf("]");
}

/* The prefix-condition strings of `coll`'s data and the root's (each a
 * prefix and the code point it conditions): those
 * ucol_getContractionsAndExpansions() adds with prefixes and not without. */
static USet *prefix_strings(const UCollator *coll) {
    UErrorCode st = U_ZERO_ERROR;
    USet *with = uset_openEmpty(), *without = uset_openEmpty();
    ucol_getContractionsAndExpansions(coll, with, NULL, 1, &st);
    ucol_getContractionsAndExpansions(coll, without, NULL, 0, &st);
    if (U_FAILURE(st)) die("ucol_getContractionsAndExpansions", st);
    uset_removeAll(with, without);
    uset_close(without);
    return with;
}

/* The last code point of each string of `strs`. */
static USet *last_chars(const USet *strs) {
    USet *out = uset_openEmpty();
    int32_t n = uset_getItemCount(strs);
    for (int32_t i = 0; i < n; i++) {
        UChar32 a, b;
        UChar str[64];
        UErrorCode s2 = U_ZERO_ERROR;
        int32_t len = uset_getItem(strs, i, &a, &b, str, 64, &s2);
        if (len <= 0 || U_FAILURE(s2)) continue;
        UChar32 c;
        int32_t at = len;
        U16_PREV(str, 0, at, c);
        uset_add(out, c);
    }
    return out;
}

/* Prints the strings of `strs` as Rust &[u16] slices. */
static void print_strings(const USet *strs) {
    printf("&[");
    int32_t n = uset_getItemCount(strs);
    int first = 1;
    for (int32_t i = 0; i < n; i++) {
        UChar32 a, b;
        UChar str[64];
        UErrorCode s2 = U_ZERO_ERROR;
        int32_t len = uset_getItem(strs, i, &a, &b, str, 64, &s2);
        if (len <= 0 || U_FAILURE(s2)) continue;
        printf("%s&[", first ? "" : ", ");
        for (int32_t k = 0; k < len; k++) printf("%s0x%04X", k ? ", " : "", str[k]);
        printf("]");
        first = 0;
    }
    printf("]");
}

struct entry {
    char key[96];
    USet *extra;
    USet *digits;
    USet *prefixes;
};

static int by_key(const void *a, const void *b) {
    return strcmp(((const struct entry *)a)->key, ((const struct entry *)b)->key);
}

int main(void) {
    UErrorCode st = U_ZERO_ERROR;

    /* The root set. */
    USet *root = uset_openEmpty();
    add_serialized(root, unsafe_serializedData, unsafe_serializedCount);
    UDataMemory *uca = udata_open(COLL_TREE, "icu", "ucadata", &st);
    if (U_FAILURE(st)) die("udata_open(ucadata)", st);
    add_binary_ranges(root, (const uint8_t *)udata_getMemory(uca));
    add_leads(root);

    UCollator *rc = ucol_open("", &st);
    if (U_FAILURE(st)) die("ucol_open(root)", st);
    USet *root_digits = uset_openEmpty();
    add_digits(root_digits, rc);
    USet *root_prefixes = prefix_strings(rc);
    ucol_close(rc);

    /* The tailorings. */
    static struct entry entries[1024];
    int count = 0;
    UEnumeration *bundles = ures_openAvailableLocales(COLL_TREE, &st);
    if (U_FAILURE(st)) die("ures_openAvailableLocales", st);
    const char *name;
    /* The available locales leave out root, whose search, emoji and eor
     * types are tailorings too. */
    int root_done = 0;
    while ((name = root_done ? uenum_next(bundles, NULL, &st) : "root") != NULL) {
        root_done = 1;
        UErrorCode s2 = U_ZERO_ERROR;
        UResourceBundle *b = ures_openDirect(COLL_TREE, name, &s2);
        UResourceBundle *colls = ures_getByKey(b, "collations", NULL, &s2);
        if (U_FAILURE(s2)) {
            ures_close(b);
            continue;
        }
        UResourceBundle *t = NULL;
        while (ures_hasNext(colls)) {
            t = ures_getNextResource(colls, t, &s2);
            if (U_FAILURE(s2)) die("ures_getNextResource", s2);
            const char *type = ures_getKey(t);
            if (ures_getType(t) != URES_TABLE || strncmp(type, "private-", 8) == 0) continue;
            char loc[128];
            snprintf(loc, sizeof loc, "%s@collation=%s", name, type);
            UErrorCode s3 = U_ZERO_ERROR;
            UCollator *c = ucol_open(loc, &s3);
            if (U_FAILURE(s3)) die(loc, s3);
            int32_t len = ucol_cloneBinary(c, NULL, 0, &s3);
            s3 = U_ZERO_ERROR;
            uint8_t *bin = malloc(len);
            ucol_cloneBinary(c, bin, len, &s3);
            if (U_FAILURE(s3)) die("ucol_cloneBinary", s3);
            struct entry *e = &entries[count++];
            snprintf(e->key, sizeof e->key, "%s/%s", name, type);
            /* The tailoring's set, less root's. */
            USet *full = uset_clone(root);
            add_binary_ranges(full, bin + *(const uint16_t *)bin);
            add_leads(full);
            uset_removeAll(full, root);
            e->extra = full;
            e->digits = uset_openEmpty();
            add_digits(e->digits, c);
            e->prefixes = prefix_strings(c);
            free(bin);
            ucol_close(c);
        }
        ures_close(t);
        ures_close(colls);
        ures_close(b);
    }
    uenum_close(bundles);
    qsort(entries, count, sizeof entries[0], by_key);

    printf("// Generated from ICU %s's collation data (CLDR 44.1) by\n", U_ICU_VERSION);
    printf("// crates/php-intl/gen/gen_coll_unsafe.c; do not edit.\n");
    printf("//   Copyright © 2016 and later: Unicode, Inc. and others.\n");
    printf("// SPDX-License-Identifier: Unicode-3.0\n");
    printf("//! ICU4C's unsafe-backward sets and prefix conditions, for [`super`].\n\n");
    printf("/// Root's unsafe-backward set (`collunsafe.h`, `ucadata.icu` and the\n");
    printf("/// lead surrogates), as inclusive ranges of code units.\n");
    printf("pub(super) static ROOT: &[(u16, u16)] = ");
    print_ranges(root);
    printf(";\n\n/// The digits from U+0660 the root data tags as digits.\n");
    printf("pub(super) static ROOT_DIGITS: &[(u16, u16)] = ");
    print_ranges(root_digits);
    USet *root_prefixed = last_chars(root_prefixes);
    printf(";\n\n/// The code points with a prefix condition in the root data.\n");
    printf("pub(super) static ROOT_PREFIXED: &[(u32, u32)] = ");
    print_ranges32(root_prefixed);
    printf(";\n\n/// The root data's prefix conditions: each prefix and the code point.\n");
    printf("pub(super) static ROOT_PREFIXES: &[&[u16]] = ");
    print_strings(root_prefixes);
    printf(";\n\n/// Per tailoring (`bundle/type`, sorted): the code units its set adds\n");
    printf("/// to root's, the digits from U+0660 its data tags as digits, the code\n");
    printf("/// points with a prefix condition in its data or root's, and those\n");
    printf("/// conditions (each prefix and the code point).\n");
    printf("#[allow(clippy::type_complexity)]\n");
    printf("pub(super) static TAILORINGS: &[(&str, &[(u16, u16)], &[(u16, u16)], &[(u32, u32)], "
           "&[&[u16]])] = &[\n");
    for (int i = 0; i < count; i++) {
        printf("    (\"%s\", ", entries[i].key);
        print_ranges(entries[i].extra);
        printf(", ");
        print_ranges(entries[i].digits);
        printf(", ");
        USet *prefixed = last_chars(entries[i].prefixes);
        print_ranges32(prefixed);
        uset_close(prefixed);
        printf(", ");
        print_strings(entries[i].prefixes);
        printf("),\n");
    }
    printf("];\n");
    return 0;
}
