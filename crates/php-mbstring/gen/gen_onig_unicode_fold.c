/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps the Unicode case-fold data of the Oniguruma that php-mbstring links
 * (unicode_fold_data.c and the gperf lookups unicode_unfold_key.c,
 * unicode_fold1_key.c, unicode_fold2_key.c, unicode_fold3_key.c) as statics
 * in a Rust source file: the arrays OnigUnicodeFolds1/2/3 as they are, and
 * each lookup as a table of every key it finds, got by asking the library:
 * onigenc_unicode_unfold_key and onigenc_unicode_fold1_key for every code
 * point (they compare the code itself with the table, so no other code can
 * match), fold2/fold3_key for every entry's fold (they compare the codes
 * with the entry their hash picks, so only entries' folds can match).
 * Build: gcc gen_onig_unicode_fold.c -lonig
 * Run: ./a.out > ../src/onig_unicode_fold_data.rs */
#include <stdio.h>
#include <oniguruma.h>

/* regenc.h's declarations; the library exports these. */
struct ByUnfoldKey {
  OnigCodePoint code;
  short int index;
  short int fold_len;
};
extern OnigCodePoint OnigUnicodeFolds1[];
extern OnigCodePoint OnigUnicodeFolds2[];
extern OnigCodePoint OnigUnicodeFolds3[];
extern const struct ByUnfoldKey* onigenc_unicode_unfold_key(OnigCodePoint code);
extern int onigenc_unicode_fold1_key(OnigCodePoint code[]);
extern int onigenc_unicode_fold2_key(OnigCodePoint code[]);
extern int onigenc_unicode_fold3_key(OnigCodePoint code[]);

/* unicode_fold_data.c's FOLDS<n>_NORMAL_END_INDEX and FOLDS<n>_END_INDEX
 * (the arrays' sizes, as `nm -S` shows them); checked below by walking
 * the entries. */
#define FOLDS1_NORMAL_END 4215
#define FOLDS1_END 4218
#define FOLDS2_NORMAL_END 261
#define FOLDS2_END 265
#define FOLDS3_NORMAL_END 72
#define FOLDS3_END 72

static void array(const char* name, const OnigCodePoint* a, int n) {
  int i;
  printf("pub(super) static %s: [u32; %d] = [", name, n);
  for (i = 0; i < n; i++)
    printf("%s0x%04x,", i % 8 == 0 ? "\n    " : " ", a[i]);
  printf("\n];\n\n");
}

/* Whether walking the entries of `a` (each `width` fold codes, a count,
 * then that many unfolds) reaches `normal_end` and stops at `end`. */
static int walks(const OnigCodePoint* a, int width, int normal_end, int end) {
  int i = 0, seen_normal = 0;
  while (i < end) {
    if (i == normal_end) seen_normal = 1;
    i += width + 1 + (int )a[i + width];
  }
  return i == end && (seen_normal || normal_end == end);
}

static void keys(const char* name, const OnigCodePoint* a, int width, int end,
                 int (*key)(OnigCodePoint[])) {
  int i = 0, j, k;
  printf("pub(super) static %s: &[([u32; %d], u16)] = &[\n", name, width);
  while (i < end) {
    OnigCodePoint codes[3];
    for (j = 0; j < width; j++) codes[j] = a[i + j];
    k = key(codes);
    if (k >= 0) {
      printf("    ([");
      for (j = 0; j < width; j++) printf("%s0x%04x", j ? ", " : "", codes[j]);
      printf("], %d),\n", k);
    }
    i += width + 1 + (int )a[i + width];
  }
  printf("];\n\n");
}

int main(void) {
  OnigCodePoint c;
  if (!walks(OnigUnicodeFolds1, 1, FOLDS1_NORMAL_END, FOLDS1_END) ||
      !walks(OnigUnicodeFolds2, 2, FOLDS2_NORMAL_END, FOLDS2_END) ||
      !walks(OnigUnicodeFolds3, 3, FOLDS3_NORMAL_END, FOLDS3_END)) {
    fprintf(stderr, "the fold arrays are not shaped as expected\n");
    return 1;
  }
  printf("// Generated from Oniguruma %s's case-fold data (unicode_fold_data.c,\n"
         "// unicode_unfold_key.c, unicode_fold1_key.c, unicode_fold2_key.c,\n"
         "// unicode_fold3_key.c) by crates/php-mbstring/gen/gen_onig_unicode_fold.c;\n"
         "// do not edit.\n"
         "//   Copyright (c) 2017-2023  K.Kosako\n"
         "//   All rights reserved.\n"
         "// SPDX-License-Identifier: BSD-2-Clause\n"
         "//! The Unicode case-fold data, for [`super`].\n\n",
         onig_version());
  printf("pub(super) const FOLDS1_NORMAL_END: usize = %d;\n", FOLDS1_NORMAL_END);
  printf("pub(super) const FOLDS1_END: usize = %d;\n", FOLDS1_END);
  printf("pub(super) const FOLDS2_NORMAL_END: usize = %d;\n", FOLDS2_NORMAL_END);
  printf("pub(super) const FOLDS2_END: usize = %d;\n", FOLDS2_END);
  printf("pub(super) const FOLDS3_NORMAL_END: usize = %d;\n\n", FOLDS3_NORMAL_END);
  array("FOLDS1", OnigUnicodeFolds1, FOLDS1_END);
  array("FOLDS2", OnigUnicodeFolds2, FOLDS2_END);
  array("FOLDS3", OnigUnicodeFolds3, FOLDS3_END);

  printf("/// `onigenc_unicode_unfold_key`: (code, index, fold length), by code.\n");
  printf("pub(super) static UNFOLD: &[(u32, u16, u8)] = &[\n");
  for (c = 0; c < 0x110000; c++) {
    const struct ByUnfoldKey* buk = onigenc_unicode_unfold_key(c);
    if (buk != 0) {
      if (buk->index < 0 || buk->fold_len < 1 || buk->fold_len > 3) {
        fprintf(stderr, "unexpected unfold key for %x\n", c);
        return 1;
      }
      printf("    (0x%04x, %d, %d),\n", c, buk->index, buk->fold_len);
    }
  }
  printf("];\n\n");

  printf("/// `onigenc_unicode_fold1_key`: (code, index), by code.\n");
  printf("pub(super) static FOLD1: &[(u32, u16)] = &[\n");
  for (c = 0; c < 0x110000; c++) {
    OnigCodePoint codes[1];
    int k;
    codes[0] = c;
    k = onigenc_unicode_fold1_key(codes);
    if (k >= 0) printf("    (0x%04x, %d),\n", c, k);
  }
  printf("];\n\n");

  printf("/// `onigenc_unicode_fold2_key`: (codes, index).\n");
  keys("FOLD2", OnigUnicodeFolds2, 2, FOLDS2_END, onigenc_unicode_fold2_key);
  printf("/// `onigenc_unicode_fold3_key`: (codes, index).\n");
  keys("FOLD3", OnigUnicodeFolds3, 3, FOLDS3_END, onigenc_unicode_fold3_key);
  return 0;
}
