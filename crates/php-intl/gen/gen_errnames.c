/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps the names u_errorName gives the error codes, as runs of
 * consecutive codes, in a Rust source file.
 * Build: cc gen_errnames.c $(pkg-config --cflags --libs icu-uc)
 * Run: ./a.out > ../src/error_names.rs */
#include <stdio.h>
#include <string.h>
#include <unicode/utypes.h>
#include <unicode/uversion.h>

#define BOGUS "[BOGUS UErrorCode]"
#define LOW (-1024)
#define HIGH 0x20000

int main(void) {
    printf("// Generated from ICU %s's error code names by\n", U_ICU_VERSION);
    printf("// crates/php-intl/gen/gen_errnames.c; do not edit.\n");
    printf("//   Copyright © 2016-2023 Unicode, Inc.\n");
    printf("// SPDX-License-Identifier: Unicode-3.0\n");
    printf("//! The names `u_errorName` gives, for [`super`].\n\n");
    printf("/// The name of every code `u_errorName` knows, as runs of consecutive\n"
           "/// codes: (first code, names); others are `[BOGUS UErrorCode]`.\n");
    printf("pub(super) static RUNS: &[(i32, &[&str])] = &[\n");
    int open = 0;
    if (strcmp(u_errorName((UErrorCode)(LOW - 1)), BOGUS) || strcmp(u_errorName((UErrorCode)HIGH), BOGUS)) {
        fprintf(stderr, "names outside the probed range\n");
        return 1;
    }
    for (int c = LOW; c < HIGH; c++) {
        const char *n = u_errorName((UErrorCode)c);
        int bogus = !strcmp(n, BOGUS);
        if (!bogus && !open) {
            printf("    (%d, &[\n", c);
            open = 1;
        } else if (bogus && open) {
            printf("    ]),\n");
            open = 0;
        }
        if (!bogus) printf("        \"%s\",\n", n);
    }
    if (open) printf("    ]),\n");
    printf("];\n");
    return 0;
}
