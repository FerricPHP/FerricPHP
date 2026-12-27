/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps the byte-length tables (EncLen_*) of the multibyte encodings (euc_jp.c,
 * sjis.c, big5.c, euc_kr.c, euc_tw.c, utf8.c and utf16_be.c, whose table
 * utf16_le.c shares) of the Oniguruma that php-mbstring links, and the
 * trail-byte tables of Shift_JIS
 * and Big5 (*_CAN_BE_TRAIL_TABLE), as statics in a Rust source file.  It
 * reads them through each encoding's own callbacks: mbc_enc_len, and
 * is_allowed_reverse_match, which is false exactly for a possible trail byte.
 * EUC-CN shares EUC-KR's table; the run stops if it does not.
 * Build: gcc gen_onig_enc_mb.c -lonig
 * Run: ./a.out > ../src/onig_enc_mb_tables.rs */
#include <stdio.h>
#include <stdlib.h>
#include <oniguruma.h>

static void len_table(const char *rust, OnigEncoding enc) {
    printf("/// `EncLen_%s` (`%s`).\npub(in crate::onig::enc) static ENC_LEN_%s: [u8; 256] = [", rust, enc->name,
           rust);
    for (int c = 0; c < 256; c++) {
        OnigUChar b = (OnigUChar)c;
        printf("%s%d,", c % 16 ? " " : "\n    ", enc->mbc_enc_len(&b));
    }
    printf("\n];\n\n");
}

static void trail_table(const char *rust, OnigEncoding enc) {
    printf("/// `%s_CAN_BE_TRAIL_TABLE`.\npub(in crate::onig::enc) static %s_TRAIL: [bool; 256] = [", rust, rust);
    for (int c = 0; c < 256; c++) {
        OnigUChar b = (OnigUChar)c;
        printf("%s%s,", c % 8 ? " " : "\n    ",
               enc->is_allowed_reverse_match(&b, &b + 1) ? "false" : "true");
    }
    printf("\n];\n\n");
}

int main(void) {
    for (int c = 0; c < 256; c++) {
        OnigUChar b = (OnigUChar)c;
        if (ONIG_ENCODING_EUC_KR->mbc_enc_len(&b) != ONIG_ENCODING_EUC_CN->mbc_enc_len(&b)) {
            fprintf(stderr, "EUC-CN's table is not EUC-KR's\n");
            return 1;
        }
    }
    printf("// Generated from Oniguruma %s's multibyte encodings (euc_jp.c, sjis.c,\n"
           "// big5.c, euc_kr.c, euc_tw.c, utf8.c, utf16_be.c) by\n"
           "// crates/php-mbstring/gen/gen_onig_enc_mb.c; do not edit.\n"
           "//   Copyright (c) 2002-2020  K.Kosako\n"
           "//   All rights reserved.\n"
           "// SPDX-License-Identifier: BSD-2-Clause\n"
           "//! The byte-length and trail-byte tables, for [`super`] and `super::super::uni`.\n\n",
           onig_version());
    len_table("EUCJP", ONIG_ENCODING_EUC_JP);
    len_table("SJIS", ONIG_ENCODING_SJIS);
    len_table("BIG5", ONIG_ENCODING_BIG5);
    len_table("EUCKR", ONIG_ENCODING_EUC_KR);
    len_table("EUCTW", ONIG_ENCODING_EUC_TW);
    len_table("UTF8", ONIG_ENCODING_UTF8);
    len_table("UTF16", ONIG_ENCODING_UTF16_BE);
    trail_table("SJIS", ONIG_ENCODING_SJIS);
    trail_table("BIG5", ONIG_ENCODING_BIG5);
    return 0;
}
