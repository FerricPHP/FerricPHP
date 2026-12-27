# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Convert ICU's data/rbnf/*.txt resource bundles into one line-based file.

Usage: python3 -I gen_rbnf.py <icu-74.2>/icu4c/source/data/rbnf src/icu4x/rbnf_data.txt
"""
import json, os, re, sys

def tokens(src):
    i, n = 0, len(src)
    while i < n:
        c = src[i]
        if c in ' \t\r\n﻿':
            i += 1
        elif src.startswith('//', i):
            i = src.index('\n', i) if '\n' in src[i:] else n
        elif src.startswith('/*', i):
            i = src.index('*/', i) + 2
        elif c in '{},':
            yield c
            i += 1
        elif c == '"':
            j = i + 1
            out = []
            while src[j] != '"':
                if src[j] == '\\':
                    k = src[j + 1]
                    if k == 'u':
                        out.append(chr(int(src[j + 2:j + 6], 16))); j += 6
                    elif k == 'U':
                        out.append(chr(int(src[j + 2:j + 10], 16))); j += 10
                    else:
                        raise SystemExit('escape %r' % k)
                else:
                    out.append(src[j]); j += 1
            yield ('s', ''.join(out))
            i = j + 1
        else:
            j = i
            while src[j] not in ' \t\r\n{},"':
                j += 1
            yield ('k', src[i:j])
            i = j

def parse(toks):
    """key{...} tables; values are lists of strings or dicts."""
    out = {}
    while True:
        t = next(toks)
        if t == '}':
            return out
        key = t[1]
        if next(toks) != '{':
            raise SystemExit('expected {')
        # a table or a list of strings
        items, table = [], None
        while True:
            t = next(toks)
            if t == '}':
                break
            if t == ',':
                continue
            if t[0] == 's':
                # either a string value or the key of a nested table
                nxt = next(toks)
                if nxt == '{':
                    table = table or {}
                    sub = parse_body(toks)
                    table[t[1]] = sub
                elif nxt == '}':
                    items.append(t[1]); break
                else:
                    items.append(t[1])
            else:
                if next(toks) != '{':
                    raise SystemExit('expected {')
                table = table or {}
                table[t[1]] = parse_body(toks)
        out[key] = table if table is not None else items

def parse_body(toks):
    items, table = [], None
    while True:
        t = next(toks)
        if t == '}':
            return table if table is not None else items
        if t == ',':
            continue
        if t[0] == 's':
            nxt = next(toks)
            if nxt == '{':
                table = table or {}
                table[t[1]] = parse_body(toks)
            elif nxt == '}':
                items.append(t[1])
                return table if table is not None else items
            else:
                items.append(t[1])
        else:
            if next(toks) != '{':
                raise SystemExit('expected {')
            table = table or {}
            table[t[1]] = parse_body(toks)

def main():
    src_dir, out_path = sys.argv[1], sys.argv[2]
    lines = []
    for name in sorted(os.listdir(src_dir)):
        if not name.endswith('.txt'):
            continue
        with open(os.path.join(src_dir, name), encoding='utf-8') as f:
            src = f.read()
        toks = tokens(src)
        loc = next(toks)[1]
        if next(toks) != '{':
            raise SystemExit('bad file ' + name)
        body = parse_body(toks)
        if isinstance(body, list):
            lines.append('^%s -' % loc)
            continue
        if '%%ALIAS' in body:
            lines.append('=%s %s' % (loc, body['%%ALIAS'][0]))
            continue
        if '%%Parent' in body:
            lines.append('^%s %s' % (loc, body['%%Parent'][0]))
        rules = body.get('RBNFRules')
        if not rules:
            if '%%Parent' not in body:
                lines.append('^%s -' % loc)
            continue
        for ty, strings in rules.items():
            lines.append('@%s %s' % (loc, ty))
            for s in strings:
                if '\n' in s:
                    raise SystemExit('newline in ' + name)
                lines.append('|' + s)
    header = [
        '# The rule-based number format rules of ICU 74.2 (CLDR 44.1), from',
        '# icu4c/source/data/rbnf/*.txt, one ICU string per "|" line.',
        '# "@locale Type" starts a rule list, "^child parent" names a parent,',
        '# "^locale -" an empty bundle, "=alias target" an alias.',
        '# Copyright (C) 2016 and later: Unicode, Inc. and others.',
        '# SPDX-License-Identifier: Unicode-3.0',
    ]
    with open(out_path, 'w', encoding='utf-8') as f:
        f.write('\n'.join(header + lines) + '\n')

main()
