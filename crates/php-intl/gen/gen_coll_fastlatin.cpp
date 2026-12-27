/* buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
 * Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE. */
/* Dumps, for ICU4C's root collator and each tailoring of its coll tree,
 * the fast-Latin table its data carries (CollationData::fastLatinTable,
 * which CollationFastLatinBuilder builds with the data) and what
 * CollationFastLatin::getOptions() works out from the tailoring's fixed
 * settings: whether its reordering leaves the fast path usable, whether
 * it moves the digits, and its maxVariable. PHP cannot change the
 * reordering or maxVariable, so these are fixed per tailoring.
 *
 * Build against ICU 74.2's internal headers and run:
 *   g++ -O1 -I<icu>/source/i18n -I<icu>/source/common gen_coll_fastlatin.cpp \
 *       $(pkg-config --cflags --libs icu-i18n icu-uc) -o gcf
 *   ./gcf > ../src/icu4x/coll_fastlatin_data.rs
 */
#define private public
#define protected public
#include <unicode/tblcoll.h>
#undef private
#undef protected
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <string>
#include <vector>
#include <algorithm>
#include <unicode/putil.h>
#include <unicode/ucol.h>
#include <unicode/udata.h>
#include <unicode/ures.h>
#include <unicode/uversion.h>
#include "collation.h"
#include "collationdata.h"
#include "collationsettings.h"
#include "collationfastlatin.h"

using namespace icu;

#define COLL_TREE U_ICUDATA_NAME U_TREE_SEPARATOR_STRING "coll"

static void die(const char *what, UErrorCode st) {
    fprintf(stderr, "%s: %s\n", what, u_errorName(st));
    exit(1);
}

struct Entry {
    std::string key;
    int table;  /* index into tables, or -1 when the data has none or the fast path is off */
    int max_variable;
    bool digits_reordered;
};

int main() {
    UErrorCode st = U_ZERO_ERROR;
    std::vector<std::vector<uint16_t>> tables;
    std::vector<Entry> entries;
    UEnumeration *bundles = ures_openAvailableLocales(COLL_TREE, &st);
    if (U_FAILURE(st)) die("ures_openAvailableLocales", st);
    const char *name;
    bool root_done = false;
    while ((name = root_done ? uenum_next(bundles, NULL, &st) : "root") != NULL) {
        root_done = true;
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
            UCollator *uc = ucol_open(loc, &s3);
            if (U_FAILURE(s3)) die(loc, s3);
            /* The default settings, with shifted and numeric ordering off, as
             * getOptions() sees them for the reordering and digit checks. */
            ucol_setAttribute(uc, UCOL_ALTERNATE_HANDLING, UCOL_NON_IGNORABLE, &s3);
            ucol_setAttribute(uc, UCOL_NUMERIC_COLLATION, UCOL_OFF, &s3);
            if (U_FAILURE(s3)) die("ucol_setAttribute", s3);
            const RuleBasedCollator *r = (const RuleBasedCollator *)Collator::fromUCollator(uc);
            const CollationData *d = r->data;
            const CollationSettings *set = r->settings;
            Entry e;
            e.key = std::string(name) + "/" + type;
            e.max_variable = set->getMaxVariable();
            e.digits_reordered = false;
            e.table = -1;
            if (d->fastLatinTable != NULL && set->fastLatinOptions >= 0) {
                const uint16_t *tab = d->fastLatinTable;
                std::vector<uint16_t> v(tab, tab + d->fastLatinTableLength);
                auto it = std::find(tables.begin(), tables.end(), v);
                e.table = (int)(it - tables.begin());
                if (it == tables.end()) tables.push_back(v);
                /* getOptions() zeroes the digits' primaries when the reordering moves them. */
                const uint16_t *body = tab + (tab[0] & 0xff);
                e.digits_reordered = set->fastLatinPrimaries[0x30] == 0 && body[0x30] > CollationFastLatin::MIN_LONG - 1;
            }
            entries.push_back(e);
            ucol_close(uc);
        }
        ures_close(t);
        ures_close(colls);
        ures_close(b);
    }
    uenum_close(bundles);
    std::sort(entries.begin(), entries.end(), [](const Entry &a, const Entry &b) { return a.key < b.key; });

    printf("// Generated from ICU %s's collation data (CLDR 44.1) by\n", U_ICU_VERSION);
    printf("// crates/php-intl/gen/gen_coll_fastlatin.cpp; do not edit.\n");
    printf("//   Copyright © 2016 and later: Unicode, Inc. and others.\n");
    printf("// SPDX-License-Identifier: Unicode-3.0\n");
    printf("//! ICU4C's fast-Latin tables, for [`super::fastlatin`].\n\n");
    printf("/// The distinct `CollationData::fastLatinTable`s (version %d).\n", CollationFastLatin::VERSION);
    printf("pub(super) static TABLES: &[&[u16]] = &[\n");
    for (auto &v : tables) {
        printf("    &[");
        for (size_t i = 0; i < v.size(); i++) printf("%s0x%04X", i ? ", " : "", v[i]);
        printf("],\n");
    }
    printf("];\n\n");
    printf("/// Per tailoring (`bundle/type`, sorted): its table in [`TABLES`] (none\n");
    printf("/// where its data has none or its reordering turns the fast path off),\n");
    printf("/// its maxVariable, and whether its reordering moves the digits.\n");
    printf("pub(super) static FAST_LATIN: &[(&str, Option<u8>, u8, bool)] = &[\n");
    for (auto &e : entries) {
        if (e.table < 0)
            printf("    (\"%s\", None, %d, %s),\n", e.key.c_str(), e.max_variable, e.digits_reordered ? "true" : "false");
        else
            printf("    (\"%s\", Some(%d), %d, %s),\n", e.key.c_str(), e.table, e.max_variable, e.digits_reordered ? "true" : "false");
    }
    printf("];\n");
    return 0;
}
