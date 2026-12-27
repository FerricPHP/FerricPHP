/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps the texts pcre2_get_error_message gives the match (negative) and
 * compile (100 and up) error codes of a PCRE2, as tables in a Rust source
 * file. php-pcre's are php-src master's bundled 10.44's: build that as a
 * shared library from modules/php-src/ext/pcre/pcre2lib (its config.h with
 * empty php_compat.h and php_config.h), then
 * Build: gcc -I <pcre2lib> gen_errors.c -L <dir> -l:libpcre2-8.so.0
 * Run: LD_LIBRARY_PATH=<dir> ./a.out > ../src/error_texts.rs */
#define PCRE2_CODE_UNIT_WIDTH 8
#include <stdio.h>
#include <pcre2.h>

/* The text of code c, or NULL when PCRE2 has none. */
static const char *text(int c) {
    static unsigned char b[512];
    return pcre2_get_error_message(c, b, sizeof b) >= 0 ? (const char *)b : NULL;
}

/* Prints the texts from code `first` stepping by `step` while there are
 * some, as a Rust slice; returns how many. */
static int table(const char *name, const char *doc, int first, int step) {
    int n = 0;
    printf("%s\npub(super) static %s: &[&str] = &[\n", doc, name);
    for (int c = first; text(c); c += step, n++) {
        printf("    \"");
        for (const char *p = text(c); *p; p++) {
            if (*p == '"' || *p == '\\') putchar('\\');
            putchar(*p);
        }
        printf("\",\n");
    }
    printf("];\n");
    return n;
}

int main(void) {
    unsigned char v[64];
    pcre2_config(PCRE2_CONFIG_VERSION, v);
    printf("// Generated from PCRE2 %s's error texts (pcre2_error.c) by\n", v);
    printf("// crates/php-pcre/gen/gen_errors.c; do not edit.\n");
    printf("//   Written by Philip Hazel. Copyright (c) 1997-2012 University of Cambridge;\n");
    printf("//   new API code Copyright (c) 2016-2024 University of Cambridge.\n");
    printf("// SPDX-License-Identifier: BSD-3-Clause\n");
    printf("//! The texts `pcre2_get_error_message` gives, for [`super`].\n\n");
    int m = table("MATCH", "/// Match and UTF errors: code -1 first, then -2, ...", -1, -1);
    printf("\n");
    int k = table("COMPILE", "/// Compile errors: code 100 (`COMPILE_ERROR_BASE`) first.", 100, 1);
    /* Nothing past either table, and nothing between 0 and 99. */
    for (int c = -m - 1; c > -1000; c--)
        if (text(c)) { fprintf(stderr, "text past the match table: %d\n", c); return 1; }
    for (int c = 0; c < 100; c++)
        if (text(c)) { fprintf(stderr, "text for %d\n", c); return 1; }
    for (int c = 100 + k; c < 2000; c++)
        if (text(c)) { fprintf(stderr, "text past the compile table: %d\n", c); return 1; }
    return 0;
}
