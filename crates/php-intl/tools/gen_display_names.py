#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Write the `lang`, `region` and `curr` resource bundles that ICU 74.2's
locale display names read (locdispnames.cpp), the bare-language
entries of metadata's `alias/language` table (Locale::createCanonical),
and the `NumberElements` of the locale bundles with the numbering
systems (dcfmtsym.cpp, numsys.cpp, number_utils.cpp: what a
NumberFormatter reads), from the bundle sources of ICU 74.2's data
release, to src/locdisp/:

    python3 -I tools/gen_display_names.py icu4c-74_2-data/data src/locdisp

Each tree file holds its bundles in name order, a pre-order dump of each:

    @B name          a bundle starts (it exists, whatever it holds)
    @A target        its %%ALIAS
    @P parent        its %%Parent
    {key             a table starts (its items follow, in key order)
    [key             an array starts
    }  ]             the table or array ends
    key<TAB>text     a string (in an array the key is empty)
    >key<TAB>path    an alias (num.txt only; its path starts /LOCALE/)

Integer, binary and int-vector resources are left out.  Of `curr` only
`Currencies`, `Currencies%narrow`, `CurrencyPlurals` and
`CurrencyUnitPatterns` are kept (display names and
DecimalFormatSymbols::setCurrency read nothing else), and of the locale
bundles only `NumberElements`.  num.txt ends with a `numberingSystems`
bundle: misc/numberingSystems.txt, its integers as strings, and a
`supplementalData` one: the `CurrencyMap` of curr/supplementalData.txt
resolved to each region's currency as ucurr_forLocale() picks it (the
first legal tender, else the first), and its `CurrencyMeta` (digits,
rounding, cash digits, cash rounding, space-separated).  alias.txt has
one `language<TAB>replacement` line per entry.
"""

import os
import re
import sys

TOKEN = re.compile(r'''
    (?P<ws>\s+|//[^\n]*|/\*.*?\*/)
  | "(?P<str>(?:[^"\\]|\\.)*)"
  | (?P<brace>[{}])
  | (?P<comma>,)
  | (?P<word>[^\s{}",]+)
''', re.X | re.S)


def unescape(s):
    return re.sub(r'\\(u[0-9A-Fa-f]{4}|U[0-9A-Fa-f]{8}|.)',
                  lambda m: chr(int(m.group(1)[1:], 16)) if m.group(1)[0] in 'uU' and len(m.group(1)) > 1
                  else {'n': '\n', 't': '\t'}.get(m.group(1), m.group(1)), s)


def tokens(text):
    for m in TOKEN.finditer(text):
        if m.group('ws') is not None:
            continue
        if m.group('str') is not None:
            yield ('s', unescape(m.group('str')))
        elif m.group('brace'):
            yield (m.group('brace'), None)
        elif m.group('comma'):
            yield (',', None)
        else:
            yield ('w', m.group('word'))


class Parser:
    def __init__(self, text):
        self.t = list(tokens(text))
        self.i = 0

    def peek(self, k=0):
        return self.t[self.i + k] if self.i + k < len(self.t) else (None, None)

    def take(self):
        tok = self.t[self.i]
        self.i += 1
        return tok

    def key(self):
        kind, v = self.take()
        if kind not in ('s', 'w'):
            raise ValueError(f'key expected at token {self.i}: {kind}')
        name, _, ty = v.partition(':') if kind == 'w' else (v, '', '')
        if kind == 's' and self.peek()[0] == 'w' and self.peek()[1].startswith(':'):
            ty = self.take()[1][1:]
        return name, ty

    def value(self, ty):
        """After the opening brace: ('table', dict), ('alias', str),
        ('str', str), ('array', list) or ('raw', None)."""
        if ty.startswith(('int', 'bin', 'import', 'process')):
            depth = 1
            while depth:
                k = self.take()[0]
                depth += {'{': 1, '}': -1}.get(k, 0)
            return ('raw', None)
        k, v = self.peek()
        k1 = self.peek(1)[0]
        if k == '}':
            self.take()
            return ('table', {})
        if k in ('s', 'w') and k1 not in ('{',) and not (k == 's' and self.peek(1)[0] == 'w'
                                                          and self.peek(1)[1].startswith(':')):
            items, cur = [], []
            while True:
                k, v = self.take()
                if k in ('s', 'w'):
                    cur.append(v)
                elif k == ',':
                    items.append(''.join(cur))
                    cur = []
                elif k == '}':
                    if cur:
                        items.append(''.join(cur))
                    break
                elif k == '{':
                    # an array after strings (a currency's format data)
                    items.append(self.value(''))
                else:
                    raise ValueError(f'unexpected {k} in an array at token {self.i}')
            if ty == 'alias':
                return ('alias', items[0] if items else '')
            return ('str', items[0]) if len(items) == 1 and ty != 'array' else ('array', items)
        if k == '{':
            items = []
            while self.peek()[0] != '}':
                if self.peek()[0] == ',':
                    self.take()
                    continue
                self.take()
                items.append(self.value(''))
            self.take()
            return ('array', items)
        table = {}
        while self.peek()[0] != '}':
            if self.peek()[0] == ',':
                self.take()
                continue
            name, kty = self.key()
            if self.take()[0] != '{':
                raise ValueError('{ expected')
            table[name] = self.value(kty)
        self.take()
        return ('table', table)

    def bundle(self):
        name, ty = self.key()
        if self.take()[0] != '{':
            raise ValueError('{ expected')
        return name, self.value(ty)



def emit(out, key, node, aliases=False):
    kind, v = node
    assert not key.startswith(('{', '[', '}', ']', '@', '>')), key
    assert '\t' not in key and '\n' not in key, key
    if kind == 'table':
        out.append('{' + key)
        for k in sorted(v, key=lambda s: s.encode('utf-16-be') if False else s.encode()):
            emit(out, k, v[k], aliases)
        out.append('}')
    elif kind == 'array':
        out.append('[' + key)
        for item in v:
            if isinstance(item, tuple):
                emit(out, '', item, aliases)
            else:
                emit(out, '', ('str', item), aliases)
        out.append(']')
    elif kind == 'str':
        assert '\t' not in v and '\n' not in v, (key, v)
        out.append(key + '\t' + v)
    elif kind == 'alias':
        if not aliases or not v.startswith('/LOCALE/'):
            raise ValueError(f'alias at {key}: {v}')
        out.append('>' + key + '\t' + v)
    # raw (int, binary, intvector): dropped


def tree(src, out_path, keep=None, aliases=False, extra=()):
    out = []
    for f in sorted(os.listdir(src)):
        if not f.endswith('.txt') or f in ('pool.res',):
            continue
        with open(os.path.join(src, f), encoding='utf-8-sig') as fh:
            text = fh.read()
        name = f[:-4]
        bname, (kind, top) = Parser(text).bundle()
        assert bname == name and kind == 'table', f
        out.append('@B ' + name)
        for k, tag in (('%%ALIAS', '@A '), ('%%Parent', '@P ')):
            if k in top:
                kk, vv = top.pop(k)
                assert kk == 'str', (f, k)
                out.append(tag + vv)
        for k in sorted(top, key=lambda s: s.encode()):
            if k == 'Version' or (keep is not None and k not in keep):
                continue
            emit(out, k, top[k], aliases)
    out.extend(extra)
    with open(out_path, 'w', encoding='utf-8') as fh:
        fh.write('\n'.join(out) + '\n')
    print(out_path, len(out), 'lines')


def aliases(path, out_path):
    with open(path, encoding='utf-8-sig') as fh:
        text = fh.read()
    _, (kind, top) = Parser(text).bundle()
    lang = top['alias'][1]['language'][1]
    out = []
    for k in sorted(lang):
        if '_' in k:
            continue
        rep = lang[k][1]['replacement'][1]
        out.append(f'{k}\t{rep}')
    with open(out_path, 'w', encoding='utf-8') as fh:
        fh.write('\n'.join(out) + '\n')
    print(out_path, len(out), 'lines')


def numbering_systems(path):
    """misc/numberingSystems.txt as a `numberingSystems` bundle."""
    with open(path, encoding='utf-8-sig') as fh:
        text = fh.read()
    entry = re.compile(r'(\w+)\{\s*algorithmic:int\{(\d+)\}\s*desc\{"((?:[^"\\]|\\.)*)"\}'
                       r'\s*radix:int\{(\d+)\}\s*\}')
    found = sorted(entry.findall(text))
    assert len(found) == text.count('algorithmic:int'), len(found)
    out = ['@B numberingSystems', '{numberingSystems']
    for name, alg, desc, radix in found:
        out += ['{' + name, 'algorithmic\t' + alg, 'desc\t' + unescape(desc),
                'radix\t' + radix, '}']
    out.append('}')
    return out


def currency_data(path):
    """curr/supplementalData.txt's CurrencyMap and CurrencyMeta as a
    `supplementalData` bundle."""
    with open(path, encoding='utf-8-sig') as fh:
        text = fh.read()
    _, (kind, top) = Parser(text).bundle()
    regions = {}
    for region, (rk, entries) in top['CurrencyMap'][1].items():
        assert rk == 'array', region
        ids = []
        for kind, e in entries:
            assert kind == 'table', region
            tender = e.get('tender', ('str', 'true'))[1] != 'false'
            ids.append((e['id'][1], tender))
        tender = [i for i, t in ids if t]
        regions[region] = tender[0] if tender else ids[0][0]
    meta_start = text.index('    CurrencyMeta{')
    nxt = re.compile(r'^    \S', re.M).search(text, meta_start + 1)
    section = text[meta_start:nxt.start() if nxt else len(text)]
    meta = re.findall(r'(\w+):intvector\{\s*(-?\d+),\s*(-?\d+),\s*(-?\d+),\s*(-?\d+),?\s*\}',
                      section)
    assert len(meta) == section.count(':intvector{'), len(meta)
    out = ['@B supplementalData', '{CurrencyMap']
    out += [f'{r}\t{regions[r]}' for r in sorted(regions, key=lambda k: k.encode())]
    out += ['}', '{CurrencyMeta']
    out += [f'{c}\t{a} {b} {d} {e}' for c, a, b, d, e in sorted(meta, key=lambda m: m[0].encode())]
    out.append('}')
    return out


def main():
    data, out = sys.argv[1], sys.argv[2]
    os.makedirs(out, exist_ok=True)
    for t, keep in (('lang', None), ('region', None),
                    ('curr', {'Currencies', 'Currencies%narrow', 'CurrencyPlurals',
                              'CurrencyUnitPatterns'})):
        tree(os.path.join(data, t), os.path.join(out, t + '.txt'), keep)
    tree(os.path.join(data, 'locales'), os.path.join(out, 'num.txt'), {'NumberElements'},
         aliases=True,
         extra=numbering_systems(os.path.join(data, 'misc', 'numberingSystems.txt'))
         + currency_data(os.path.join(data, 'curr', 'supplementalData.txt')))
    aliases(os.path.join(data, 'misc', 'metadata.txt'), os.path.join(out, 'alias.txt'))


if __name__ == '__main__':
    main()
