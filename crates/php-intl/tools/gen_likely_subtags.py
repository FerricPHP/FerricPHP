#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Write the likely-subtags data that ICU 74.2's loclikelysubtags.cpp
loads, from the bundle sources of ICU 74.2's data release, to src/uloc/:

    python3 -I tools/gen_likely_subtags.py icu4c-74_2-data/data src/uloc

From misc/langInfo.txt's `likely` table: `languageAliases`,
`regionAliases`, `m49`, `lsrnum` and the `trie` (written raw to
likely_trie.bin).  From misc/supplementalData.txt:
`idValidity/region/macroregion` (loadMacroregions), with its `a~b`
ranges expanded as loadMacroregions does.  The `match` table (the locale
matcher's distances) is left out.
"""

import os
import re
import sys


def block(text, start_re):
    """The body of the first `name{ ... }` after a match of start_re."""
    m = re.search(start_re, text, re.M)
    if not m:
        raise SystemExit(f'not found: {start_re}')
    i = text.index('{', m.start()) + 1
    depth = 1
    j = i
    while depth:
        c = text[j]
        if c == '{':
            depth += 1
        elif c == '}':
            depth -= 1
        elif c == '"':
            j = text.index('"', j + 1)
        j += 1
    return text[i:j - 1]


def strings(body):
    return re.findall(r'"([^"]*)"', body)


def pairs(body):
    s = strings(body)
    if len(s) % 2:
        raise SystemExit('odd alias list')
    return list(zip(s[0::2], s[1::2]))


def expand(regions):
    out = []
    for r in regions:
        if '~' in r:
            k = r.index('~')
            end = r[k + 1]
            buf = list(r[:k])
            while buf[k - 1] <= end:
                out.append(''.join(buf))
                buf[k - 1] = chr(ord(buf[k - 1]) + 1)
        else:
            out.append(r)
    return out


def rs_str(s):
    return '"' + s.replace('\\', '\\\\').replace('"', '\\"') + '"'


def main():
    data, out = sys.argv[1], sys.argv[2]
    with open(os.path.join(data, 'misc', 'langInfo.txt'), encoding='utf-8-sig') as f:
        lang_info = f.read()
    likely = block(lang_info, r'^    likely\{')
    lang_aliases = pairs(block(likely, r'^        languageAliases\{'))
    region_aliases = pairs(block(likely, r'^        regionAliases\{'))
    m49 = strings(block(likely, r'^        m49\{'))
    lsrnum = [int(x) for x in re.findall(r'-?\d+', block(likely, r'^        lsrnum:intvector\{'))]
    trie = bytes.fromhex(''.join(block(likely, r'^        trie:bin\{').split()))

    with open(os.path.join(data, 'misc', 'supplementalData.txt'), encoding='utf-8-sig') as f:
        supp = f.read()
    validity = block(supp, r'^    idValidity\{')
    region = block(validity, r'^        region\{')
    macro = expand(strings(block(region, r'^            macroregion\{')))

    for name, table in (('languageAliases', lang_aliases), ('regionAliases', region_aliases)):
        keys = [k.encode() for k, _ in table]
        if keys != sorted(keys) or len(set(keys)) != len(keys):
            raise SystemExit(f'{name} is not sorted and unique')
    macro_sorted = sorted(set(m.encode() for m in macro))

    with open(os.path.join(out, 'likely_trie.bin'), 'wb') as f:
        f.write(trie)
    lines = [
        '// Generated from the ICU 74.2 data release (misc/langInfo.txt, misc/supplementalData.txt)',
        '// by tools/gen_likely_subtags.py; do not edit.',
        '//   © 2016 and later: Unicode, Inc. and others.',
        '// SPDX-License-Identifier: Unicode-3.0',
        '//! The `likely` table of `langInfo` and the macroregions of',
        '//! `supplementalData`, as loclikelysubtags.cpp loads them.',
        '#![allow(clippy::unreadable_literal)]',
        '',
        '/// `likely/languageAliases`, sorted by alias.',
        'pub static LANGUAGE_ALIASES: &[(&str, &str)] = &[',
    ]
    lines += [f'    ({rs_str(a)}, {rs_str(b)}),' for a, b in lang_aliases]
    lines += ['];', '', '/// `likely/regionAliases`, sorted by alias.',
              'pub static REGION_ALIASES: &[(&str, &str)] = &[']
    lines += [f'    ({rs_str(a)}, {rs_str(b)}),' for a, b in region_aliases]
    lines += ['];', '', '/// `likely/m49`.', 'pub static M49: &[&str] = &[']
    lines += [f'    {rs_str(s)},' for s in m49]
    lines += ['];', '', '/// `likely/lsrnum`: one encoded language-script-region per entry.',
              '#[rustfmt::skip]', 'pub static LSRNUM: &[i32] = &[']
    for i in range(0, len(lsrnum), 8):
        lines.append('    ' + ' '.join(f'{v},' for v in lsrnum[i:i + 8]))
    lines += ['];', '', '/// `likely/trie`.',
              'pub static TRIE: &[u8] = include_bytes!("likely_trie.bin");', '',
              '/// `idValidity/region/macroregion`, ranges expanded, sorted.',
              'pub static MACROREGIONS: &[&str] = &[']
    lines += [f'    {rs_str(s.decode())},' for s in macro_sorted]
    lines += ['];', '']
    with open(os.path.join(out, 'likely_data.rs'), 'w', encoding='utf-8') as f:
        f.write('\n'.join(lines))
    print(f'{len(lang_aliases)} language aliases, {len(region_aliases)} region aliases, '
          f'{len(m49)} m49, {len(lsrnum)} lsrs, {len(trie)} trie bytes, '
          f'{len(macro_sorted)} macroregions', file=sys.stderr)


if __name__ == '__main__':
    main()
