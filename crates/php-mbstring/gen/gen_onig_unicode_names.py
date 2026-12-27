# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Extracts the Unicode property names and their ctypes from Oniguruma's
src/unicode_property_data.c (the gperf output behind
onigenc_unicode_property_name_to_ctype) of the version php-mbstring links,
as a sorted Rust static.

The library does not export the lookup, so the names come from the source:
`apt-get source --download-only libonig5` gives the matching tarball.
Each name is a member `unicode_prop_name_pool_strN[sizeof("name")]` of the
string pool, and each word-list entry `{pool_offset(N), ctype}`; gperf's
--ignore-case comparison makes them ASCII case-insensitive, so they are
written lower-cased, sorted for a binary search.

Run: python3 -I gen_onig_unicode_names.py <src>/unicode_property_data.c \
         > ../src/onig_unicode_names.rs
"""

import re
import sys


def main() -> int:
    src = open(sys.argv[1], encoding="ascii").read()
    pool = {int(n): name for n, name in
            re.findall(r'unicode_prop_name_pool_str(\d+)\[sizeof\("([^"]*)"\)\]', src)}
    entries = [(pool[int(n)], int(ctype)) for n, ctype in
               re.findall(r"\{pool_offset\((\d+)\),\s*(\d+)\}", src)]
    total = int(re.search(r"#define TOTAL_KEYWORDS (\d+)", src).group(1))
    if len(entries) != total or len(pool) != total:
        print(f"expected {total} names, found {len(entries)} ({len(pool)} in the pool)",
              file=sys.stderr)
        return 1
    names = sorted((name.lower(), ctype) for name, ctype in entries)
    if len({name for name, _ in names}) != total:
        print("names collide when lower-cased", file=sys.stderr)
        return 1
    print("// Generated from Oniguruma's src/unicode_property_data.c by")
    print("// crates/php-mbstring/gen/gen_onig_unicode_names.py; do not edit.")
    print("//   Copyright (c) 2016-2023  K.Kosako (unicode_property_data.c)")
    print("//   All rights reserved.")
    print("// SPDX-License-Identifier: BSD-2-Clause")
    print("//! The Unicode property names (lower case, sorted) and their ctypes,")
    print("//! for [`super`].")
    print()
    print(f"pub(super) static PROPERTY_NAMES: [(&[u8], u16); {total}] = [")
    for name, ctype in names:
        print(f'    (b"{name}", {ctype}),')
    print("];")
    return 0


if __name__ == "__main__":
    sys.exit(main())
