/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps ICU's normalization data (combining classes, raw
 * decompositions, composition pairs) for NFC, NFKC, NFKC_Casefold and
 * UTS #46 (uts46.nrm, the IDNA mapping) as a Rust source file. Hangul syllables are left out: their mappings are
 * algorithmic. Build: cc gen_unorm.c $(pkg-config --cflags --libs icu-uc)
 * Run: ./a.out > ../src/norm/data.rs */
#include <stdio.h>
#include <stdlib.h>
#include <unicode/uchar.h>
#include <unicode/unorm2.h>
#include <unicode/utf16.h>
#include <unicode/uversion.h>

#define MAXCP 0x110000
#define SBASE 0xAC00
#define SCOUNT 11172

static int is_hangul_syllable(UChar32 c) { return c >= SBASE && c < SBASE + SCOUNT; }

/* The UTF-16 result as code points. */
static int to_cps(const UChar *u, int n, UChar32 *out) {
    int i = 0, k = 0;
    while (i < n) {
        UChar32 c;
        U16_NEXT(u, i, n, c);
        out[k++] = c;
    }
    return k;
}

static UChar32 *pool;
static int pool_len;

static int pool_add(const UChar32 *cps, int n) {
    int at = pool_len;
    for (int i = 0; i < n; i++) pool[pool_len++] = cps[i];
    return at;
}

/* With `fffd` set, code points mapped to U+FFFD alone are left out of
 * the table and printed as ranges in a table of that name. */
static void dump_map(const char *name, const UNormalizer2 *n2, int full, const char *fffd) {
    UChar buf[64];
    UChar32 cps[64];
    int col = 0;
    static UChar32 ranges[200000][2];
    int nr = 0;
    printf("/// `%s`: code point, offset into `POOL`, length.\n", name);
    printf("pub(super) static %s: &[(u32, u32, u8)] = &[", name);
    for (UChar32 c = 0; c < MAXCP; c++) {
        if (is_hangul_syllable(c)) continue;
        UErrorCode st = U_ZERO_ERROR;
        int len = full ? unorm2_getDecomposition(n2, c, buf, 64, &st)
                       : unorm2_getRawDecomposition(n2, c, buf, 64, &st);
        if (U_FAILURE(st)) { fprintf(stderr, "error at %X\n", c); exit(1); }
        if (len < 0) continue;
        int k = to_cps(buf, len, cps);
        if (k == 1 && cps[0] == c) continue;
        if (fffd && k == 1 && cps[0] == 0xFFFD) {
            if (nr > 0 && ranges[nr - 1][1] == c - 1) ranges[nr - 1][1] = c;
            else { ranges[nr][0] = ranges[nr][1] = c; nr++; }
            continue;
        }
        int at = pool_add(cps, k);
        if (k > 255) { fprintf(stderr, "pool overflow\n"); exit(1); }
        printf("%s(0x%X, %d, %d),", col++ % 6 ? " " : "\n    ", c, at, k);
    }
    printf("\n];\n\n");
    if (!fffd) return;
    printf("/// `%s`: the code points `%s` maps to U+FFFD alone, as inclusive ranges.\n", fffd, name);
    printf("pub(super) static %s: &[(u32, u32)] = &[", fffd);
    for (int i = 0; i < nr; i++) printf("%s(0x%X, 0x%X),", i % 6 ? " " : "\n    ", ranges[i][0], ranges[i][1]);
    printf("\n];\n\n");
}

static void dump_compositions(const char *name, const UNormalizer2 *n2,
                              const UNormalizer2 **sources, int nsources) {
    UChar buf[64];
    UChar32 cps[64];
    /* Candidate pairs: every two-code-point raw decomposition of any data
     * set; a composite is always the raw mapping of its pair. */
    printf("/// `%s`: first, second, composite; sorted.\n", name);
    printf("pub(super) static %s: &[(u32, u32, u32)] = &[", name);
    /* Collect, then sort and dedupe. */
    typedef struct { UChar32 a, b, c; } Comp;
    Comp *list = malloc(sizeof(Comp) * 400000);
    int nl = 0, col = 0;
    for (int s = 0; s < nsources; s++) {
        for (UChar32 c = 0; c < MAXCP; c++) {
            if (is_hangul_syllable(c)) continue;
            UErrorCode st = U_ZERO_ERROR;
            int len = unorm2_getRawDecomposition(sources[s], c, buf, 64, &st);
            if (U_FAILURE(st) || len < 0) continue;
            int k = to_cps(buf, len, cps);
            if (k != 2) continue;
            UChar32 r = unorm2_composePair(n2, cps[0], cps[1]);
            if (r < 0) continue;
            list[nl].a = cps[0]; list[nl].b = cps[1]; list[nl].c = r; nl++;
        }
    }
    /* sort by (a, b) */
    for (int i = 1; i < nl; i++) {
        Comp x = list[i];
        int j = i - 1;
        while (j >= 0 && (list[j].a > x.a || (list[j].a == x.a && list[j].b > x.b))) {
            list[j + 1] = list[j];
            j--;
        }
        list[j + 1] = x;
    }
    for (int i = 0; i < nl; i++) {
        if (i > 0 && list[i].a == list[i - 1].a && list[i].b == list[i - 1].b) {
            if (list[i].c != list[i - 1].c) { fprintf(stderr, "conflict\n"); exit(1); }
            continue;
        }
        printf("%s(0x%X, 0x%X, 0x%X),", col++ % 5 ? " " : "\n    ", list[i].a, list[i].b, list[i].c);
    }
    printf("\n];\n\n");
    free(list);
}

int main(void) {
    UErrorCode st = U_ZERO_ERROR;
    const UNormalizer2 *nfc = unorm2_getNFCInstance(&st);
    const UNormalizer2 *nfkc = unorm2_getNFKCInstance(&st);
    const UNormalizer2 *cf = unorm2_getNFKCCasefoldInstance(&st);
    const UNormalizer2 *uts46 = unorm2_getInstance(NULL, "uts46", UNORM2_COMPOSE, &st);
    if (U_FAILURE(st)) return 1;
    /* The Rust side takes UTS #46's combining classes from CCC. */
    for (UChar32 c = 0; c < MAXCP; c++) {
        if (unorm2_getCombiningClass(uts46, c) != u_getCombiningClass(c)) {
            fprintf(stderr, "uts46 combining class differs at %X\n", c);
            return 1;
        }
    }
    pool = malloc(sizeof(UChar32) * 1000000);
    UVersionInfo uv;
    u_getUnicodeVersion(uv);
    printf("// Generated from ICU %s's normalization data (Unicode %d.%d) by\n", U_ICU_VERSION, uv[0], uv[1]);
    printf("// crates/php-intl/gen/gen_unorm.c; do not edit.\n");
    printf("//   Copyright © 2016-2023 Unicode, Inc.\n");
    printf("// SPDX-License-Identifier: Unicode-3.0\n");
    printf("//! Unicode normalization data for [`super`].\n\n");
    printf("/// `u_getCombiningClass`: start, end (inclusive), class; sorted.\n");
    printf("pub(super) static CCC: &[(u32, u32, u8)] = &[\n");
    int start = -1, cur = 0;
    for (UChar32 c = 0; c <= MAXCP; c++) {
        int cc = c < MAXCP ? u_getCombiningClass(c) : 0;
        if (start >= 0 && cc != cur) { printf("    (0x%X, 0x%X, %d),\n", start, c - 1, cur); start = -1; }
        if (cc != 0 && start < 0) { start = c; cur = cc; }
    }
    printf("];\n\n");
    dump_map("NFC_RAW", nfc, 0, NULL);
    dump_map("NFKC_RAW", nfkc, 0, NULL);
    dump_map("CF_RAW", cf, 0, NULL);
    dump_map("UTS46_RAW", uts46, 0, "UTS46_FFFD");
    const UNormalizer2 *all[4] = {nfc, nfkc, cf, uts46};
    dump_compositions("NFC_COMP", nfc, all, 4);
    dump_compositions("NFKC_COMP", nfkc, all, 4);
    dump_compositions("CF_COMP", cf, all, 4);
    dump_compositions("UTS46_COMP", uts46, all, 4);
    printf("/// The decompositions, as code points.\n");
    printf("pub(super) static POOL: &[u32] = &[");
    for (int i = 0; i < pool_len; i++) printf("%s0x%X,", i % 12 ? " " : "\n    ", pool[i]);
    printf("\n];\n");
    return 0;
}
