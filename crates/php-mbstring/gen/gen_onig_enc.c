/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps the tables of the single-byte encodings (koi8_r.c, iso8859_*.c,
 * ascii.c) of
 * the Oniguruma that php-mbstring links, as statics in a Rust source file.
 * It reads them through each encoding's own callbacks: the ctype bits from
 * is_code_ctype, the lower-case table from mbc_case_fold and the case-fold
 * pairs from apply_all_case_fold (after the 26 ASCII pairs it always gives
 * first), so a table that does not have that shape stops the run.
 * Build: gcc gen_onig_enc.c -lonig
 * Run: ./a.out > ../src/onig_enc_tables.rs */
#include <stdio.h>
#include <stdlib.h>
#include <oniguruma.h>

#define MULTI_CHAR (1 << 30)

static struct { OnigCodePoint from, to[3]; int len; } calls[1024];
static int ncalls;

static int record(OnigCodePoint from, OnigCodePoint *to, int len, void *arg) {
    (void)arg;
    if (ncalls == 1024 || len < 1 || len > 3) abort();
    calls[ncalls].from = from;
    for (int i = 0; i < len; i++) calls[ncalls].to[i] = to[i];
    calls[ncalls].len = len;
    ncalls++;
    return 0;
}

static void fail(const char *name, const char *why) {
    fprintf(stderr, "%s: %s\n", name, why);
    exit(1);
}

static void dump(const char *rust, OnigEncoding enc) {
    const char *name = enc->name;
    printf("    // %s: `OnigEncoding%s`.\n    Table {\n", rust, rust);
    printf("        name: c\"%s\",\n        flag: 0x%x,\n", name, enc->flag);
    printf("        ctype: [");
    for (int c = 0; c < 256; c++) {
        unsigned bits = 0;
        for (unsigned t = 0; t < 16; t++)
            if (enc->is_code_ctype((OnigCodePoint)c, t)) bits |= 1u << t;
        if (enc->is_code_ctype((OnigCodePoint)c, 16)) fail(name, "ctype 16");
        printf("%s0x%04x,", c % 8 ? " " : "\n            ", bits);
    }
    printf("\n        ],\n        lower: [");
    for (int c = 0; c < 256; c++) {
        OnigUChar in = (OnigUChar)c, out[18];
        const OnigUChar *p = &in;
        if (enc->mbc_case_fold(0, &p, &in + 1, out) != 1 || p != &in + 1)
            fail(name, "mbc_case_fold");
        printf("%s0x%02x,", c % 16 ? " " : "\n            ", out[0]);
    }
    printf("\n        ],\n        map: &[");
    ncalls = 0;
    if (enc->apply_all_case_fold(0, record, NULL) != 0) fail(name, "apply_all_case_fold");
    int i;
    for (i = 0; i < 52; i += 2) {
        OnigCodePoint up = 'A' + i / 2;
        if (calls[i].from != up || calls[i].len != 1 || calls[i].to[0] != up + 0x20
            || calls[i + 1].from != up + 0x20 || calls[i + 1].to[0] != up)
            fail(name, "ASCII pairs");
    }
    int n = 0;
    for (; i + 1 < ncalls && calls[i].len == 1; i += 2, n++) {
        if (calls[i + 1].len != 1 || calls[i].from > 0xff || calls[i].to[0] > 0xff
            || calls[i + 1].from != calls[i].to[0] || calls[i + 1].to[0] != calls[i].from)
            fail(name, "pairs");
        printf("%s(0x%02x, 0x%02x),", n % 8 ? " " : "\n            ", calls[i].from,
               calls[i].to[0]);
    }
    int ess = 0;
    if (i < ncalls) {
        if (i + 1 != ncalls || calls[i].from != 0xdf || calls[i].len != 2
            || calls[i].to[0] != 's' || calls[i].to[1] != 's')
            fail(name, "sharp s");
        ess = 1;
    }
    /* The sharp s folds to "ss" in mbc_case_fold exactly when the map has it. */
    OnigUChar in = 0xdf, out[18];
    const OnigUChar *p = &in;
    if ((enc->mbc_case_fold(MULTI_CHAR, &p, &in + 1, out) == 2) != ess)
        fail(name, "sharp s fold");
    printf("%s],\n        ess: %s,\n    },\n", n ? "\n        " : "", ess ? "true" : "false");
}

int main(void) {
    printf("// Generated from Oniguruma %s's single-byte encodings (koi8_r.c,\n"
           "// iso8859_*.c, ascii.c) by crates/php-mbstring/gen/gen_onig_enc.c; do not\n"
           "// edit.\n"
           "//   Copyright (c) 2002-2020  K.Kosako (iso8859_6.c, iso8859_8.c,\n"
           "//   iso8859_11.c and ascii.c: 2002-2019)\n"
           "//   All rights reserved.\n"
           "// SPDX-License-Identifier: BSD-2-Clause\n"
           "//! The single-byte encodings' tables, for [`super`], in\n"
           "//! `ENC_NAME_MAP` order from KOI8-R (mbctype 11) to ASCII (27).\n\n"
           "use super::Table;\n\n"
           "pub(super) static TABLES: [Table; 17] = [\n",
           onig_version());
    dump("KOI8_R", ONIG_ENCODING_KOI8_R);
    dump("ISO_8859_1", ONIG_ENCODING_ISO_8859_1);
    dump("ISO_8859_2", ONIG_ENCODING_ISO_8859_2);
    dump("ISO_8859_3", ONIG_ENCODING_ISO_8859_3);
    dump("ISO_8859_4", ONIG_ENCODING_ISO_8859_4);
    dump("ISO_8859_5", ONIG_ENCODING_ISO_8859_5);
    dump("ISO_8859_6", ONIG_ENCODING_ISO_8859_6);
    dump("ISO_8859_7", ONIG_ENCODING_ISO_8859_7);
    dump("ISO_8859_8", ONIG_ENCODING_ISO_8859_8);
    dump("ISO_8859_9", ONIG_ENCODING_ISO_8859_9);
    dump("ISO_8859_10", ONIG_ENCODING_ISO_8859_10);
    dump("ISO_8859_11", ONIG_ENCODING_ISO_8859_11);
    dump("ISO_8859_13", ONIG_ENCODING_ISO_8859_13);
    dump("ISO_8859_14", ONIG_ENCODING_ISO_8859_14);
    dump("ISO_8859_15", ONIG_ENCODING_ISO_8859_15);
    dump("ISO_8859_16", ONIG_ENCODING_ISO_8859_16);
    dump("ASCII", ONIG_ENCODING_ASCII);
    printf("];\n");
    return 0;
}
