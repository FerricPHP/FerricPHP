#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Copy ICU 74.2's compiled break iterator rules (brkitr/*.brk) and
dictionaries (brkitr/*.dict) out of the ICU data library, unchanged, into
src/rbbi/data/.

    python3 -I tools/extract_icu_brkitr.py \
        /usr/lib/x86_64-linux-gnu/libicudata.so.74.2 src/rbbi/data \
        [icu4c-74_2-data/data/brkitr]

The library embeds ICU's common data package (icudt74l): a data header,
then a table of contents of (name offset, data offset) pairs, both
relative to the table's start, sorted by name.

With the third argument, the brkitr bundle sources of ICU 74.2's data
release, the string arrays the break iterators read from the bundles are
written too, one string per line: ja.txt's phrase-breaking `extensions`
(ja_extensions.txt), and each bundle's `exceptions/SentenceBreak`, the
abbreviations `@ss=standard` sentence instances do not break after
(sent_exceptions.txt, as `bundle<TAB>string`, in bundle order).
"""

import os
import re
import struct
import sys


def string_array(text, path):
    """The strings of the array at `path` (a list of keys) in a bundle
    source, with ICU's \\uXXXX escapes resolved; None when it is absent."""
    pos = 0
    for key in path:
        m = re.compile(r'(?m)^\s*' + re.escape(key) + r'(?::array)?\{').search(text, pos)
        if m is None:
            return None
        pos = m.end()
    out = []
    for m in re.finditer(r'\s*(?:"((?:[^"\\]|\\.)*)",?|(\}))', text[pos:]):
        if m.group(2):
            break
        out.append(re.sub(r'\\u([0-9A-Fa-f]{4})',
                          lambda u: chr(int(u.group(1), 16)), m.group(1)))
    return out


def extract_sources(src, out):
    def read(name):
        with open(os.path.join(src, name), encoding='utf-8-sig') as f:
            return f.read()
    ext = string_array(read('ja.txt'), ['ja', 'extensions'])
    with open(os.path.join(out, 'ja_extensions.txt'), 'w', encoding='utf-8') as f:
        f.writelines(s + '\n' for s in ext)
    print('ja_extensions.txt', len(ext))
    lines = []
    for name in sorted(os.listdir(src)):
        if not name.endswith('.txt'):
            continue
        bundle = name[:-4]
        exc = string_array(read(name), [bundle, 'exceptions', 'SentenceBreak'])
        if exc is not None:
            lines += [bundle + '\t' + s + '\n' for s in exc]
            print(bundle, 'SentenceBreak', len(exc))
    with open(os.path.join(out, 'sent_exceptions.txt'), 'w', encoding='utf-8') as f:
        f.writelines(lines)


def main():
    lib, out = sys.argv[1], sys.argv[2]
    d = open(lib, 'rb').read()
    i = d.find(b'CmnD')
    if i < 0:
        sys.exit('no common data package')
    start = i - 12  # headerSize, magic1, magic2, UDataInfo.size, reserved, flags
    header_size, m1, m2 = struct.unpack_from('<HBB', d, start)
    if (m1, m2) != (0xDA, 0x27):
        sys.exit('bad data header')
    toc = start + header_size
    (count,) = struct.unpack_from('<I', d, toc)
    entries = []
    for k in range(count):
        name_off, data_off = struct.unpack_from('<II', d, toc + 4 + 8 * k)
        end = d.index(b'\0', toc + name_off)
        entries.append((d[toc + name_off:end].decode('ascii'), data_off))
    os.makedirs(out, exist_ok=True)
    for k, (name, off) in enumerate(entries):
        if '/brkitr/' not in name or not name.endswith(('.brk', '.dict')):
            continue
        nxt = entries[k + 1][1] if k + 1 < len(entries) else None
        if nxt is None:
            sys.exit('brkitr item is last')
        blob = d[toc + off:toc + nxt]
        with open(os.path.join(out, name.rsplit('/', 1)[1]), 'wb') as f:
            f.write(blob)
        print(name, len(blob))
    if len(sys.argv) > 3:
        extract_sources(sys.argv[3], out)


main()
