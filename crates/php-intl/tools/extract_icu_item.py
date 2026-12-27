#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Copy one item of ICU 74.2's common data package out of the ICU data
library, unchanged (the spoof checker's confusables.cfu, for one):

    python3 -I tools/extract_icu_item.py \
        /usr/lib/x86_64-linux-gnu/libicudata.so.74.2 confusables.cfu \
        src/spoof/data/confusables.cfu

The package layout is as in extract_icu_brkitr.py: a data header, then a
table of contents of (name offset, data offset) pairs, sorted by name.
An item runs to the next item's offset (ICU pads items to 16 bytes).
"""

import struct
import sys


def main():
    lib, item, out = sys.argv[1], sys.argv[2], sys.argv[3]
    d = open(lib, 'rb').read()
    i = d.find(b'CmnD')
    if i < 0:
        sys.exit('no common data package')
    start = i - 12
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
    for k, (name, off) in enumerate(entries):
        if name.split('/', 1)[-1] != item:
            continue
        if k + 1 == len(entries):
            sys.exit('item is last')
        blob = d[toc + off:toc + entries[k + 1][1]]
        with open(out, 'wb') as f:
            f.write(blob)
        print(name, len(blob))
        return
    sys.exit('no item ' + item)


if __name__ == '__main__':
    main()
