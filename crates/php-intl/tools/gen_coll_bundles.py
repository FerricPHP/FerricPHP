#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Generates src/icu4x/coll_bundles.rs from ICU 74.2's collation sources.

Usage: gen_coll_bundles.py <icu4c-74_2-data/data/coll> > src/icu4x/coll_bundles.rs

The input is the `data/coll` directory of icu4c-74_2-data.zip (the
`*.txt` resource bundles genrb compiles into ICU's `coll` tree, and
`LOCALE_DEPS.json` with the aliases and parents the build adds).  The
output lists every bundle with its collation types, each type's rule
string (what `RuleBasedCollator::getRules()` returns) and whether its
rules, imports followed, turn on `[normalization on]` (ICU's default for
`UCOL_NORMALIZATION_MODE`), plus the alias and parent maps, so that
`Collator::open` can reproduce `ucol_open()`'s valid and actual locales
and its fallback warnings.
"""
import json
import os
import re
import sys


def unescape(s, i):
    """ICU's u_unescapeAt() for the escape starting after the backslash at
    s[i]; returns (text, next index)."""
    c = s[i]
    simple = {'a': '\a', 'b': '\b', 'e': '\x1b', 'f': '\f', 'n': '\n',
              'r': '\r', 't': '\t', 'v': '\v'}
    if c == 'u' and re.match(r'[0-9A-Fa-f]{4}', s[i + 1:i + 5]):
        return chr(int(s[i + 1:i + 5], 16)), i + 5
    if c == 'U' and re.match(r'[0-9A-Fa-f]{8}', s[i + 1:i + 9]):
        return chr(int(s[i + 1:i + 9], 16)), i + 9
    if c == 'x':
        if s[i + 1:i + 2] == '{':
            j = s.index('}', i)
            return chr(int(s[i + 2:j], 16)), j + 1
        m = re.match(r'[0-9A-Fa-f]{1,2}', s[i + 1:])
        if m:
            return chr(int(m.group(0), 16)), i + 1 + len(m.group(0))
    if c in simple:
        return simple[c], i + 1
    m = re.match(r'[0-7]{1,3}', s[i:])
    if m:
        return chr(int(m.group(0), 8)), i + len(m.group(0))
    return c, i + 1


def tokens(text):
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if c in ' \t\r\n﻿':
            i += 1
        elif text.startswith('//', i):
            i = text.find('\n', i)
            i = n if i < 0 else i
        elif text.startswith('/*', i):
            i = text.index('*/', i) + 2
        elif c in '{}':
            yield c
            i += 1
        elif c == ',':
            i += 1
        elif c == '"':
            out = []
            i += 1
            while text[i] != '"':
                if text[i] == '\\':
                    t, i = unescape(text, i + 1)
                    out.append(t)
                else:
                    out.append(text[i])
                    i += 1
            i += 1
            yield ('str', ''.join(out))
        else:
            j = i
            while j < n and text[j] not in ' \t\r\n{}",':
                j += 1
            yield ('key', text[i:j])
            i = j


def parse(text):
    toks = list(tokens(text))
    pos = 0

    def value():
        nonlocal pos
        assert toks[pos] == '{', toks[pos]
        pos += 1
        strs, table = [], {}
        while toks[pos] != '}':
            t = toks[pos]
            if t == '{':
                table[str(len(table))] = value()
            elif t[0] == 'str':
                strs.append(t[1])
                pos += 1
            else:
                key = t[1].split(':')[0]
                pos += 1
                table[key] = value()
        pos += 1
        return ''.join(strs) if strs or not table else table

    key = toks[pos][1]
    pos += 1
    return key, value()


CO = {'phonebk': 'phonebook', 'trad': 'traditional', 'dict': 'dictionary',
      'gb2312': 'gb2312han'}


def main():
    src = sys.argv[1]
    bundles = {}
    for f in sorted(os.listdir(src)):
        if f.endswith('.txt'):
            with open(os.path.join(src, f), encoding='utf-8-sig') as fh:
                name, body = parse(fh.read())
            bundles[name] = body if isinstance(body, dict) else {}
    with open(os.path.join(src, 'LOCALE_DEPS.json'), encoding='utf-8') as fh:
        deps = json.loads(''.join(l for l in fh if not l.lstrip().startswith('//')))
    aliases, parents = deps['aliases'], deps['parents']

    def parent(b):
        if b in parents:
            return parents[b]
        if b == 'root':
            return None
        return b.rsplit('_', 1)[0] if '_' in b else 'root'

    def find(b, ty):
        while b is not None:
            b = aliases.get(b, b)
            colls = bundles.get(b, {}).get('collations', {})
            if isinstance(colls, dict) and isinstance(colls.get(ty), dict):
                return colls[ty]
            b = parent(b)
        return None

    def norm_on(rules, seen):
        if '[normalization on]' in rules:
            return True
        for imp in re.findall(r'\[import ([^\]]+)\]', rules):
            loc, _, ext = imp.partition('-u-co-')
            b = 'root' if loc in ('und', 'root') else loc.replace('-', '_')
            ty = CO.get(ext, ext) if ext else 'standard'
            if (b, ty) in seen:
                continue
            seen.add((b, ty))
            t = find(b, ty)
            if t and norm_on(t.get('Sequence', ''), seen):
                return True
        return False

    def lit(s):
        out = []
        for ch in s:
            o = ord(ch)
            if ch == '"':
                out.append('\\"')
            elif ch == '\\':
                out.append('\\\\')
            elif o < 0x20 or o == 0x7f:
                out.append('\\u{%x}' % o)
            else:
                out.append(ch)
        return '"' + ''.join(out) + '"'

    print('// Generated by tools/gen_coll_bundles.py from ICU 74.2 data/coll (CLDR 44.1).')
    print('//   Copyright © 2016 and later: Unicode, Inc. and others.')
    print('// SPDX-License-Identifier: Unicode-3.0')
    print('//! ICU 74.2\'s `coll` resource bundles: what `ucol_open()` walks to')
    print('//! find a locale\'s collation, and the rule strings `getRules()` returns.')
    print('#![allow(clippy::unreadable_literal)]
// The rule strings are ICU's, byte for byte, some of them not in NFC.
#![allow(clippy::unicode_not_nfc)]')
    print()
    print('use super::collator::{Bundle, CollType};')
    print()
    print('/// `LOCALE_DEPS.json` aliases (bundle → target), sorted.')
    print('pub(super) static ALIASES: &[(&str, &str)] = &[')
    for k in sorted(aliases):
        print(f'    ({lit(k)}, {lit(aliases[k])}),')
    print('];')
    print()
    print('/// Explicit `%%Parent`s (bundle → parent), sorted.')
    print('pub(super) static PARENTS: &[(&str, &str)] = &[')
    for k in sorted(parents):
        print(f'    ({lit(k)}, {lit(parents[k])}),')
    print('];')
    print()
    print('/// Every bundle, sorted by name.')
    print('pub(super) static BUNDLES: &[Bundle] = &[')
    for name in sorted(bundles):
        colls = bundles[name].get('collations')
        has = isinstance(colls, dict)
        default = colls.get('default') if has and isinstance(colls.get('default'), str) else None
        print('    Bundle {')
        print(f'        name: {lit(name)},')
        print(f'        has_collations: {"true" if has else "false"},')
        print(f'        default_type: {("Some(" + lit(default) + ")") if default else "None"},')
        print('        types: &[')
        if has:
            for ty in sorted(colls):
                t = colls[ty]
                if not isinstance(t, dict):
                    continue
                rules = t.get('Sequence', '')
                rules = rules if isinstance(rules, str) else ''
                nm = norm_on(rules, {(name, ty)})
                print(f'            CollType {{ name: {lit(ty)}, rules: {lit(rules)}, normalization: {"true" if nm else "false"} }},')
        print('        ],')
        print('    },')
    print('];')


main()
