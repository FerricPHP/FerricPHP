#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Gives the CLDR 44.1 JSON (cldr-44.1.0-json-full.zip of unicode-org/cldr-json)
the members that ICU4X 2.4's exporter reads and later releases added, in place:

  usage: cldr_for_icu4x.py <the unpacked zip> <calendarData.json of cldr-core 48.0.0>

- calendarData.json: the codes of the eras, of which ICU4X has the Japanese
  ones from Meiji on;
- an era before the Hijra, which ICU writes with the only era CLDR 44 has;
- `intervalFormatRanges`, which nothing here reads.
"""

import glob
import json
import os
import sys


def rewrite(path, change):
    with open(path, encoding='utf-8') as f:
        data = json.load(f)
    before = json.dumps(data)
    change(data)
    if json.dumps(data) != before:
        with open(path, 'w', encoding='utf-8') as f:
            json.dump(data, f, ensure_ascii=False, indent=2)


def calendars(data):
    for locale in data['main'].values():
        for name, calendar in locale['dates']['calendars'].items():
            formats = calendar.get('dateTimeFormats', {}).get('intervalFormats')
            if formats is not None:
                formats.setdefault('intervalFormatRanges', {})
            if name.startswith('islamic'):
                for eras in calendar['eras'].values():
                    eras.setdefault('1', eras['0'])


def main():
    root, newer = sys.argv[1:]
    for path in glob.glob(os.path.join(root, 'cldr-*', 'main', '*', 'ca-*.json')):
        rewrite(path, calendars)
    with open(newer, encoding='utf-8') as f:
        data = json.load(f)
    japanese = data['supplemental']['calendarData']['japanese']
    japanese['eras'] = {k: v for k, v in japanese['eras'].items() if int(k) >= 232}
    path = os.path.join(root, 'cldr-core', 'supplemental', 'calendarData.json')
    with open(path, 'w', encoding='utf-8') as f:
        json.dump(data, f, indent=2)


main()
