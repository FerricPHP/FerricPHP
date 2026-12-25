#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Copy ICU 74.2's compiled break iterator rules (brkitr/*.brk) and
dictionaries (brkitr/*.dict) out of the ICU data library, unchanged, into
src/rbbi/data/.

    python3 -I tools/extract_icu_brkitr.py \
        /usr/lib/x86_64-linux-gnu/libicudata.so.74.2 src/rbbi/data

The library embeds ICU's common data package (icudt74l): a data header,
then a table of contents of (name offset, data offset) pairs, both
relative to the table's start, sorted by name.
"""

import os
import struct
import sys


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


main()
