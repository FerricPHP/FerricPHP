/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps ICU's Script_Extensions (uscript_getScriptExtensions) as a run table
 * in a Rust source file, for the spoof checker's script sets.
 * Build: cc gen_uspoof.c $(pkg-config --cflags --libs icu-uc)
 * Run: ./a.out > ../src/spoof/scx.rs */
#include <stdio.h>
#include <string.h>
#include <unicode/uscript.h>
#include <unicode/uversion.h>
#include <unicode/uchar.h>

#define MAXCP 0x110000
#define MAXSETS 1024

static int sets[MAXSETS][32], lens[MAXSETS], nsets;

static int intern(const int *s, int n) {
    for (int i = 0; i < nsets; i++)
        if (lens[i] == n && !memcmp(sets[i], s, n * sizeof(int))) return i;
    if (nsets == MAXSETS) { fprintf(stderr, "too many sets\n"); return -1; }
    memcpy(sets[nsets], s, n * sizeof(int));
    lens[nsets] = n;
    return nsets++;
}

int main(void) {
    static int run_start[MAXCP], run_set[MAXCP];
    int nruns = 0, prev = -1;
    for (UChar32 c = 0; c < MAXCP; c++) {
        int s[32];
        UErrorCode st = U_ZERO_ERROR;
        int n = uscript_getScriptExtensions(c, s, 32, &st);
        if (U_FAILURE(st)) { fprintf(stderr, "U+%X: %s\n", c, u_errorName(st)); return 1; }
        int k = intern(s, n);
        if (k < 0) return 1;
        if (k != prev) { run_start[nruns] = c; run_set[nruns++] = k; prev = k; }
    }
    printf("// Generated from ICU %s's character properties (Unicode %s) by\n", U_ICU_VERSION, U_UNICODE_VERSION);
    printf("// crates/php-intl/gen/gen_uspoof.c; do not edit.\n");
    printf("//   Copyright \u00a9 2016-2023 Unicode, Inc.\n");
    printf("// SPDX-License-Identifier: Unicode-3.0\n");
    printf("//! `uscript_getScriptExtensions()`: the script lists, and the first code\n");
    printf("//! point of each run with its list.\n\n");
    printf("/// Each distinct `Script_Extensions` value, as ICU lists it.\n");
    printf("pub(super) static SETS: &[&[u8]] = &[\n");
    for (int i = 0; i < nsets; i++) {
        printf("    &[");
        for (int j = 0; j < lens[i]; j++) printf("%s%d", j ? ", " : "", sets[i][j]);
        printf("],\n");
    }
    printf("];\n\n/// (first code point, index into `SETS`) of each run.\n");
    printf("pub(super) static RUNS: &[(u32, u16)] = &[");
    for (int i = 0; i < nruns; i++)
        printf("%s(0x%X, %d),", i % 8 ? " " : "\n    ", run_start[i], run_set[i]);
    printf("\n];\n");
    return 0;
}
