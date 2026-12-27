#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Write the language and country tables of ICU 74.2's common/uloc.cpp
(LANGUAGES, LANGUAGES_3, COUNTRIES, COUNTRIES_3, their deprecated and
replacement lists, CANONICALIZE_MAP) as src/uloc/tables.rs:

    python3 -I tools/gen_uloc_tables.py icu4c/source/common/uloc.cpp \\
        src/uloc/tables.rs

A nullptr entry (the end of a table's first part) becomes None.
"""

import re
import sys

ARRAYS = ['LANGUAGES', 'DEPRECATED_LANGUAGES', 'REPLACEMENT_LANGUAGES', 'LANGUAGES_3',
          'COUNTRIES', 'DEPRECATED_COUNTRIES', 'REPLACEMENT_COUNTRIES', 'COUNTRIES_3']


def strip_comments(text):
    text = re.sub(r'/\*.*?\*/', '', text, flags=re.S)
    return re.sub(r'//[^\n]*', '', text)


def main():
    src, out = sys.argv[1], sys.argv[2]
    text = strip_comments(open(src, encoding='utf-8').read())
    lines = [
        '// Generated from ICU 74.2 icu4c/source/common/uloc.cpp by',
        '// crates/php-intl/tools/gen_uloc_tables.py; do not edit.',
        '//   © 2016 and later: Unicode, Inc. and others.',
        '//   Copyright (C) 1997-2016, International Business Machines Corporation and',
        '//   others. All Rights Reserved.',
        '// SPDX-License-Identifier: Unicode-3.0',
        '//! The language and country tables of `uloc.cpp`, a `None` where ICU has',
        '//! the nullptr that ends a table\'s first part.',
        '',
    ]
    for name in ARRAYS:
        m = re.search(r'static const char\s*\*\s*const\s+' + name + r'\s*\[\]\s*=\s*\{(.*?)\};', text, re.S)
        if m is None:
            sys.exit('no ' + name)
        items = re.findall(r'"([^"]*)"|(nullptr|NULL)', m.group(1))
        vals = ['None' if n else 'Some("%s")' % s for s, n in items]
        lines.append('/// `%s`' % name)
        lines.append('pub(super) static %s: &[Option<&str>] = &[' % name)
        for i in range(0, len(vals), 8):
            lines.append('    ' + ', '.join(vals[i:i + 8]) + ',')
        lines.append('];')
        lines.append('')
    m = re.search(r'CANONICALIZE_MAP\[\]\s*=\s*\{(.*?)\};', text, re.S)
    pairs = re.findall(r'\{\s*"([^"]*)"\s*,\s*"([^"]*)"\s*\}', m.group(1))
    lines.append('/// `CANONICALIZE_MAP`: (id, canonical id).')
    lines.append('pub(super) static CANONICALIZE_MAP: &[(&str, &str)] = &[')
    for a, b in pairs:
        lines.append('    ("%s", "%s"),' % (a, b))
    lines.append('];')
    with open(out, 'w', encoding='utf-8') as f:
        f.write('\n'.join(lines) + '\n')
    print(out, {n: 0 for n in ARRAYS} and len(pairs))


if __name__ == '__main__':
    main()
