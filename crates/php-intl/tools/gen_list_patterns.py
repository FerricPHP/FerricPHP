#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Write what ICU 74.2's ListFormatter reads from the `locales` bundles,
from the bundle sources of ICU 74.2's data release, to
src/listfmt/data.txt:

    python3 -I tools/gen_list_patterns.py \\
        icu4c-74_2-data/data/locales src/listfmt/data.txt

One line per fact, tab-separated:

    B  bundle                        the bundle exists
    A  bundle  target                its %%ALIAS (the bundle it stands for)
    P  bundle  parent                its %%Parent
    L  bundle  style  key  s  text   listPattern/style/key is a string
    L  bundle  style  key  a  path   ... is an alias (key empty: the
                                     whole style is one)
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
                else:
                    # an array of tables after strings: skip the rest
                    self.i -= 1
                    self.value('raw')
                    break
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


def block(text, key):
    """The source of the top-level `key{...}` table of a bundle (the
    generated sources indent the bundle's own keys by four spaces)."""
    m = re.search(r'(?m)^    ' + re.escape(key) + r'(:[a-z]+)?\{', text)
    if m is None:
        return None
    depth, i = 0, m.end() - 1
    for tk in TOKEN.finditer(text, i):
        if tk.group('brace') == '{':
            depth += 1
        elif tk.group('brace') == '}':
            depth -= 1
            if depth == 0:
                return text[m.start():tk.end()]
    raise ValueError(key)


def main():
    src, out = sys.argv[1], sys.argv[2]
    lines = []
    for f in sorted(os.listdir(src)):
        if not f.endswith('.txt'):
            continue
        with open(os.path.join(src, f), encoding='utf-8-sig') as fh:
            text = fh.read()
        name = f[:-4]
        assert re.search(r'(?m)^' + re.escape(name) + r'(:table)?\{', text), f
        lines.append(f'B\t{name}\n')
        for k, tag in (('"%%ALIAS"', 'A'), ('%%Parent', 'P')):
            m = re.search(r'(?m)^    ' + re.escape(k) + r'\{"([^"]*)"\}', text)
            if m:
                lines.append(f'{tag}\t{name}\t{m.group(1)}\n')
        src_lp = block(text, 'listPattern')
        if src_lp is None:
            continue
        _, (kind, lp) = Parser(src_lp).bundle()
        assert kind == 'table', f
        for style, (sk, sv) in lp.items():
            if sk == 'alias':
                lines.append(f'L\t{name}\t{style}\t\ta\t{sv}\n')
                continue
            assert sk == 'table', (f, style)
            for key, (vk, vv) in sv.items():
                assert vk in ('str', 'alias'), (f, style, key)
                assert '\t' not in vv and '\n' not in vv
                lines.append(f'L\t{name}\t{style}\t{key}\t{vk[0]}\t{vv}\n')
    os.makedirs(os.path.dirname(out), exist_ok=True)
    with open(out, 'w', encoding='utf-8') as fh:
        fh.writelines(lines)
    print(out, len(lines), 'lines')


main()
