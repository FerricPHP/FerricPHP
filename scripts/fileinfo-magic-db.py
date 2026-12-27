#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Regenerates crates/php-fileinfo/data/magic.mgc from php-src's
ext/fileinfo/data_file.c: the compiled magic database PHP links in
(`php_magic_database[N][1024]`), decoded from its C string literals back to
the bytes, each row zero-padded to 1024 as the C array is.

Usage: python3 -I scripts/fileinfo-magic-db.py modules/php-src/ext/fileinfo/data_file.c \
           crates/php-fileinfo/data/magic.mgc
"""
import re
import sys

ROW = 1024


def decode(lit):
    out = bytearray()
    i = 0
    n = len(lit)
    simple = {'n': 10, '?': 63, '"': 34, '\\': 92, 't': 9, 'r': 13, 'a': 7,
              'b': 8, 'f': 12, 'v': 11, "'": 39}
    while i < n:
        c = lit[i]
        if c != '\\':
            out.append(ord(c))
            i += 1
            continue
        i += 1
        c = lit[i]
        if c in '01234567':
            j = i
            while j < n and j < i + 3 and lit[j] in '01234567':
                j += 1
            out.append(int(lit[i:j], 8) & 0xFF)
            i = j
        elif c in simple:
            out.append(simple[c])
            i += 1
        else:
            raise ValueError('unknown escape \\' + c)
    return out


def main():
    src, dst = sys.argv[1], sys.argv[2]
    with open(src, encoding='latin-1') as f:
        text = f.read()
    m = re.search(r'php_magic_database\[(\d+)\]\[(\d+)\]', text)
    rows, width = int(m.group(1)), int(m.group(2))
    assert width == ROW
    body = text[m.end():]
    data = bytearray()
    count = 0
    for line in body.split('\n'):
        line = line.strip()
        if not line.startswith('"'):
            continue
        assert line.endswith('",'), line[-20:]
        row = decode(line[1:-2])
        assert len(row) <= ROW
        row.extend(b'\0' * (ROW - len(row)))
        data.extend(row)
        count += 1
    assert count == rows, (count, rows)
    with open(dst, 'wb') as f:
        f.write(data)
    print(f'{dst}: {len(data)} bytes, {len(data) // 432} entries of 432')


if __name__ == '__main__':
    main()
