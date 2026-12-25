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
ranges expanded as loadMacroregions does.

From langInfo's `match` table, the locale matcher's data that
LocaleDistance loads: `distances`, `paradigmnum`, `partitions`,
`regionToPartitions` (written raw to locmatch_regions.bin) and the
distance `trie` (written raw to locmatch_trie.bin).  And the
`InstalledLocales` of the locales tree's res_index, which
`ures_openAvailableLocales(NULL)` lists: the stems of locales/*.txt
without the aliases of locales/LOCALE_DEPS.json and the locales that
BUILDRULES.py's generate_tree excludes, in key (byte) order.  All go to
locmatch_data.rs.
"""

import json
import os
import re
import sys

# BUILDRULES.py generate_tree's `excluded_locales` (ICU-20628).
EXCLUDED_LOCALES = {
    'ja_JP_TRADITIONAL', 'th_TH_TRADITIONAL', 'de_', 'de__PHONEBOOK', 'es_',
    'es__TRADITIONAL', 'root',
}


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
    write_match(data, out, lang_info)


def installed_locales(data):
    """res_index's InstalledLocales, as BUILDRULES.py generate_tree makes it."""
    locales = os.path.join(data, 'locales')
    with open(os.path.join(locales, 'LOCALE_DEPS.json'), encoding='utf-8') as f:
        deps = json.loads('\n'.join(l for l in f.read().split('\n')
                                    if not l.lstrip().startswith('//')))
    aliases = set(deps.get('aliases', {}))
    stems = [f[:-4] for f in os.listdir(locales) if f.endswith('.txt')]
    return sorted((s for s in stems if s not in EXCLUDED_LOCALES and s not in aliases),
                  key=lambda s: s.encode())


def write_match(data, out, lang_info):
    match = block(lang_info, r'^    match\{')
    distances = [int(x) for x in re.findall(r'-?\d+', block(match, r'^        distances:intvector\{'))]
    paradigms = [int(x) for x in re.findall(r'-?\d+', block(match, r'^        paradigmnum:intvector\{'))]
    partitions = strings(block(match, r'^        partitions\{'))
    regions = bytes.fromhex(''.join(block(match, r'^        regionToPartitions:bin\{').split()))
    trie = bytes.fromhex(''.join(block(match, r'^        trie:bin\{').split()))
    if len(distances) < 4 or len(regions) < 1001 + 26 * 26:
        raise SystemExit('short match data')
    installed = installed_locales(data)
    with open(os.path.join(out, 'locmatch_trie.bin'), 'wb') as f:
        f.write(trie)
    with open(os.path.join(out, 'locmatch_regions.bin'), 'wb') as f:
        f.write(regions)
    lines = [
        '// Generated from the ICU 74.2 data release (misc/langInfo.txt, locales/*.txt,',
        '// locales/LOCALE_DEPS.json) by tools/gen_likely_subtags.py; do not edit.',
        '//   © 2016 and later: Unicode, Inc. and others.',
        '// SPDX-License-Identifier: Unicode-3.0',
        '//! The `match` table of `langInfo`, as loclikelysubtags.cpp loads it for',
        '//! `LocaleDistance`, and the installed locales of the locales tree.',
        '#![allow(clippy::unreadable_literal)]',
        '',
        '/// `match/distances`: the default language, script and region',
        '/// distances and the minimum region distance.',
        'pub static DISTANCES: [i32; 4] = [' + ', '.join(str(d) for d in distances[:4]) + '];',
        '',
        '/// `match/paradigmnum`: the paradigm locales, LSR-encoded as `lsrnum` is.',
        'pub static PARADIGMNUM: &[i32] = &[' + ', '.join(str(p) for p in paradigms) + '];',
        '',
        '/// `match/partitions`: each a string of one-character partition names.',
        'pub static PARTITIONS: &[&str] = &[',
    ]
    lines += [f'    {rs_str(p)},' for p in partitions]
    lines += ['];', '', '/// `match/regionToPartitions`: an index into PARTITIONS per region index.',
              'pub static REGION_TO_PARTITIONS: &[u8] = include_bytes!("locmatch_regions.bin");',
              '', '/// `match/trie`: the distance trie.',
              'pub static TRIE: &[u8] = include_bytes!("locmatch_trie.bin");', '',
              '/// `res_index/InstalledLocales`, in key order.',
              'pub static INSTALLED_LOCALES: &[&str] = &[']
    lines += [f'    {rs_str(s)},' for s in installed]
    lines += ['];', '']
    with open(os.path.join(out, 'locmatch_data.rs'), 'w', encoding='utf-8') as f:
        f.write('\n'.join(lines))
    print(f'match: {len(paradigms)} paradigm subtags, {len(partitions)} partitions, '
          f'{len(regions)} region bytes, {len(trie)} trie bytes; '
          f'{len(installed)} installed locales', file=sys.stderr)


if __name__ == '__main__':
    main()
