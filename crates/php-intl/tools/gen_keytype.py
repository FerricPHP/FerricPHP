#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Write the locale extension key and type maps that ICU 74.2's
uloc_keytype.cpp builds (initFromResourceBundle) from the bundle sources
of ICU 74.2's data release, to src/uloc/keytype_data.rs:

    python3 -I tools/gen_keytype.py icu4c-74_2-data/data src/uloc

It reads misc/keyTypeData.txt (keyMap, typeMap, typeAlias, bcpTypeAlias)
and, for the timezone aliases into it, misc/timezoneTypes.txt.  The maps
are built as initFromResourceBundle builds its case-insensitive hash
tables, in resource order with later entries replacing earlier ones, and
written with their lookup keys in lower case, sorted.
"""

import importlib.util
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('gdn', os.path.join(HERE, 'gen_display_names.py'))
gdn = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gdn)

SPECIAL = {'CODEPOINTS': 1, 'REORDER_CODE': 2, 'RG_KEY_VALUE': 4}


def load(path):
    with open(path, encoding='utf-8-sig') as f:
        name, node = gdn.Parser(f.read()).bundle()
    return node


def resolve(node, bundles):
    """Follow `/ICUDATA/<bundle>/a/b` aliases."""
    kind, v = node
    if kind == 'alias':
        parts = v.strip('/').split('/')
        assert parts[0] == 'ICUDATA', v
        cur = bundles[parts[1]]
        for p in parts[2:]:
            cur = cur[1][p]
        return resolve(cur, bundles)
    if kind == 'table':
        return ('table', {k: resolve(x, bundles) for k, x in v.items()})
    return node


def items(node):
    """A table's items in resource order (keys sorted as bytes)."""
    if node is None:
        return []
    kind, v = node
    assert kind == 'table', kind
    return [(k, v[k]) for k in sorted(v, key=lambda s: s.encode())]


def rs(s):
    return '"' + s.replace('\\', '\\\\').replace('"', '\\"') + '"'


def main():
    data, out = sys.argv[1], sys.argv[2]
    misc = os.path.join(data, 'misc')
    bundles = {
        'keyTypeData': load(os.path.join(misc, 'keyTypeData.txt')),
        'timezoneTypes': load(os.path.join(misc, 'timezoneTypes.txt')),
    }
    root = resolve(bundles['keyTypeData'], bundles)[1]
    key_map = root['keyMap']
    type_map = root['typeMap'][1]
    type_alias = root.get('typeAlias', ('table', {}))[1]
    bcp_type_alias = root.get('bcpTypeAlias', ('table', {}))[1]

    keys = {}      # lookup (lower case) -> index into key_data
    key_data = []  # (legacy, bcp, special, {lookup: (legacy, bcp)})
    for legacy_key, (kind, bcp_value) in items(key_map):
        assert kind == 'str', legacy_key
        bcp_key = bcp_value or legacy_key
        is_tz = legacy_key == 'timezone'
        types = {}
        special = 0
        by_key_alias = items(type_alias.get(legacy_key))
        by_bcp_alias = items(bcp_type_alias.get(bcp_key))
        for legacy_type, (tkind, bcp_tvalue) in items(type_map[legacy_key]):
            assert tkind == 'str', legacy_type
            if legacy_type in SPECIAL:
                special |= SPECIAL[legacy_type]
                continue
            if is_tz:
                legacy_type = legacy_type.replace(':', '/')
            bcp_type = bcp_tvalue or legacy_type
            t = (legacy_type, bcp_type)
            types[legacy_type.lower()] = t
            if bcp_tvalue:
                types[bcp_type.lower()] = t
            for frm, (akind, to) in by_key_alias:
                assert akind == 'str'
                if to == legacy_type:
                    if is_tz:
                        frm = frm.replace(':', '/')
                    types[frm.lower()] = t
            for frm, (akind, to) in by_bcp_alias:
                assert akind == 'str'
                if to == bcp_type:
                    types[frm.lower()] = t
        idx = len(key_data)
        key_data.append((legacy_key, bcp_key, special, types))
        keys[legacy_key.lower()] = idx
        if bcp_value:
            keys[bcp_key.lower()] = idx

    lines = [
        '// Generated from the ICU 74.2 data release (misc/keyTypeData.txt,',
        '// misc/timezoneTypes.txt) by tools/gen_keytype.py; do not edit.',
        '//   © 2016 and later: Unicode, Inc. and others.',
        '// SPDX-License-Identifier: Unicode-3.0',
        '//! The key and type maps of `keyTypeData`, as `uloc_keytype.cpp` builds them.',
        '',
        '/// One `LocExtKeyData`: the legacy key, its special types (`SPECIALTYPE_*`',
        '/// bits) and its types, `(lookup, legacy)` with the lookup in lower case,',
        '/// sorted.  (The BCP 47 forms, which only `toBcpKey`/`toBcpType` read,',
        '/// are left out.)',
        'pub struct KeyData {',
        '    pub legacy: &\'static str,',
        '    pub special: u8,',
        '    pub types: &\'static [(&\'static str, &\'static str)],',
        '}',
        '',
        '/// `gLocExtKeyMap`: lookup key in lower case, sorted, to its `KEY_DATA` index.',
        'pub static KEYS: &[(&str, usize)] = &[',
    ]
    for k in sorted(keys, key=lambda s: s.encode()):
        lines.append(f'    ({rs(k)}, {keys[k]}),')
    lines += ['];', '', '/// The `LocExtKeyData` entries.', 'pub static KEY_DATA: &[KeyData] = &[']
    for legacy, bcp, special, types in key_data:
        lines.append('    KeyData {')
        lines.append(f'        legacy: {rs(legacy)},')
        lines.append(f'        special: {special},')
        lines.append('        types: &[')
        for k in sorted(types, key=lambda s: s.encode()):
            lg, _ = types[k]
            lines.append(f'            ({rs(k)}, {rs(lg)}),')
        lines.append('        ],')
        lines.append('    },')
    lines += ['];', '']
    with open(os.path.join(out, 'keytype_data.rs'), 'w', encoding='utf-8') as f:
        f.write('\n'.join(lines))
    print(f'{len(key_data)} keys, {sum(len(t) for *_, t in key_data)} type entries', file=sys.stderr)


if __name__ == '__main__':
    main()
