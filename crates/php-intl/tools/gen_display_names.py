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
    >key<TAB>path    an alias (num.txt, cal.txt; its path starts /LOCALE/)

Integer, binary and int-vector resources are left out.  Of `curr` only
`Currencies`, `Currencies%narrow`, `CurrencyPlurals` and
`CurrencyUnitPatterns` are kept (display names and
DecimalFormatSymbols::setCurrency read nothing else), and of the locale
bundles only `NumberElements`.  num.txt ends with a `numberingSystems`
bundle: misc/numberingSystems.txt, its integers as strings, and a
`supplementalData` one: the `CurrencyMap` of curr/supplementalData.txt
resolved to each region's currency as ucurr_forLocale() picks it (the
first legal tender, else the first), and its `CurrencyMeta` (digits,
rounding, cash digits, cash rounding, space-separated).  cal.txt has the
`calendar` tables' DateTimePatterns, availableFormats, quarters and periods of a day, the names of
yesterday, today and tomorrow, and a `supplementalData` bundle (see
`calendar_data()`).  zone.txt has the `zoneStrings` of the zone
bundles.  zones.txt has the time zones (`zones()`).  alias.txt has
one `language<TAB>replacement` line per entry.
"""

import datetime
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
            items, cur, comma = [], [], False
            while True:
                k, v = self.take()
                if k in ('s', 'w'):
                    cur.append(v)
                elif k == ',':
                    items.append(''.join(cur))
                    cur, comma = [], True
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
            single = len(items) == 1 and ty != 'array' and not comma
            return ('str', items[0]) if single else ('array', items)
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


def calendars(top):
    """Of the `calendar` table only what makes an IntlDateFormatter's pattern
    of its styles or of a skeleton, and the names of eras, of which ICU4X has
    only the modern ones, and of quarters and the periods of a day, which it has
    none of; of
    `fields` the names of the days around today."""
    kind, types = top.get('calendar', ('table', {}))
    keep = ('DateTimePatterns', 'DateTimePatterns%atTime', 'dayPeriod',
            'availableFormats', 'eras', 'monthNames', 'quarters')
    kept = {}
    for name, (kind, table) in types.items():
        if kind == 'alias':
            kept[name] = (kind, table)
        elif kind == 'table':
            # Of the names of the months only which bundle has them.
            months = table.get('monthNames', ('alias', None))[0]
            table = {k: v if k != 'monthNames' or months == 'alias' else ('table', {})
                     for k, v in table.items() if k in keep}
            if table.get('availableFormats', ('alias',))[0] == 'table':
                # Without those that depend on a number (of a week).
                formats = table['availableFormats'][1].items()
                formats = {k: v for k, v in formats if v[0] == 'str' and '%' not in k}
                table['availableFormats'] = ('table', formats)
            if table:
                kept[name] = (kind, table)
    kind, fields = top.get('fields', ('table', {}))
    kind, day = fields.get('day', ('table', {}))
    fields = {'day': ('table', {'relative': day['relative']})} if 'relative' in day else {}
    return {**top, 'calendar': ('table', kept), 'fields': ('table', fields)}


def tree(src, out_path, keep=None, aliases=False, extra=(), change=lambda top: top):
    out = []
    for f in sorted(os.listdir(src)):
        if not f.endswith('.txt') or f in ('pool.res',):
            continue
        with open(os.path.join(src, f), encoding='utf-8-sig') as fh:
            text = fh.read()
        name = f[:-4]
        bname, (kind, top) = Parser(text).bundle()
        assert bname == name and kind == 'table', f
        top = change(top)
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


def calendar_data(misc):
    """What the calendars of ICU read of its supplemental data, as a
    `supplementalData` bundle: `dayPeriodRules`, for each language the period
    of each hour, and before them those of midnight and noon if it has them;
    `eras`, the first day of each era of the Japanese calendar; `weekData`."""
    def read(name):
        with open(os.path.join(misc, name), encoding='utf-8-sig') as fh:
            return fh.read()
    _, (kind, top) = Parser(read('dayPeriods.txt')).bundle()
    out = ['@B supplementalData', '{dayPeriodRules']
    sets = top['rules'][1]
    for locale, (kind, name) in sorted(top['locales'][1].items(), key=lambda e: e[0].encode()):
        hours, at = [None] * 24, ''
        for period, (kind, rule) in sets[name][1].items():
            if 'at' in rule:
                at += period + ' '
                continue
            start, end = (int(rule[k][1][:2]) for k in ('from', 'before'))
            for h in range(start, end if start < end else end + 24):
                hours[h % 24] = period
        assert None not in hours, locale
        out.append(locale + '\t' + at + ' '.join(hours))
    text = read('supplementalData.txt')
    japanese = re.search(r'^        japanese\{.*?^        \}', text, re.M | re.S).group()
    eras = sorted((int(n), start) for n, start in
                  re.findall(r'(\d+)\{\s*start:intvector\{([^}]*)\}', japanese))
    assert [n for n, _ in eras] == list(range(len(eras))), 'an era is missing'
    out += ['}', '[eras'] + ['\t' + ' '.join(re.findall(r'-?\d+', start)) for _, start in eras]
    out += [']', '{weekData']
    week = re.search(r'^    weekData\{.*?^    \}', text, re.M | re.S).group()
    for region, data in sorted(re.findall(r'(\w+):intvector\{([^}]*)\}', week)):
        out.append(region + '\t' + ' '.join(re.findall(r'\d+', data)))
    out.append('}')
    return out


def zones(misc, out_path):
    """The time zones of zoneinfo64.txt, a line each in their order there:
    the ID; the region; the ID of the zone it is a link to, if it is one; its
    canonical ID in CLDR and the one in the tz database, if they are others;
    the Windows zone; `1` if its region is known by this zone; its BCP 47 ID; the
    metazones it has been in, each with the seconds of the epoch it is in it from
    and to; and of a zone that is no link each pair of a standard offset and what
    daylight time adds to it.  Then a line for each Windows zone, `>`, its name,
    and the first zone in each region, and for each metazone, `*`, its name, and
    the zone it is known by in each region."""
    def table(name, *path):
        with open(os.path.join(misc, name), encoding='utf-8-sig') as fh:
            _, node = Parser(fh.read()).bundle()
        for key in path:
            node = node[1][key]
        return {k.replace(':', '/'): v[1] for k, v in node[1].items()}

    with open(os.path.join(misc, 'zoneinfo64.txt'), encoding='utf-8') as fh:
        text = fh.read()
    head, rest = text.split('\n Names {', 1)
    names, rest = rest.split('\n }', 1)
    names = re.findall(r'"([^"]+)"', names)
    regions = re.findall(r'"([^"]+)"', rest.split('Regions:array {', 1)[1])
    version = re.search(r'TZVersion \{ "([^"]+)" \}', head).group(1)
    items = re.findall(r'/\* (\S+) \*/ :(int|table) \{(.*?)\} //Z#(\d+)', head, re.S)
    assert len(items) == len(names) == len(regions), (len(items), len(names), len(regions))
    assert [i[0] for i in items] == names
    target = {n: names[int(body)] if kind == 'int' else n for n, kind, body, _ in items}
    is_canonical = table('timezoneTypes.txt', 'typeMap', 'timezone')
    alias = table('timezoneTypes.txt', 'typeAlias', 'timezone')
    iana = table('timezoneTypes.txt', 'ianaMap', 'timezone')
    windows = table('windowsZones.txt', 'mapTimezones')
    of_zone = {}
    for win in sorted(windows, key=lambda k: k.encode()):
        for region in sorted(windows[win]):
            for zone in windows[win][region][1].split(' '):
                of_zone.setdefault(zone, win)

    def canonical(name):
        if name in is_canonical:
            return name
        return alias.get(name) or alias.get(target[name]) or target[name]

    # ZoneMeta::getCanonicalCountry()
    in_region = {}
    for name, region in zip(names, regions):
        if canonical(name) == name and region != '001':
            in_region.setdefault(region, []).append(name)
    primary = {z[0] for z in in_region.values() if len(z) == 1}
    primary |= set(table('metaZones.txt', 'primaryZones').values())
    def seconds(date):
        date = datetime.datetime.strptime(date + ' +0000', '%Y-%m-%d %H:%M %z')
        return int(date.timestamp())

    metazones = {}
    for zone, periods in table('metaZones.txt', 'metazoneInfo').items():
        of = []
        for period in periods:
            if isinstance(period, tuple):
                period = period[1]
            period = period if isinstance(period, list) else [period]
            name, start, end = (period + ['1970-01-01 00:00', '9999-12-31 23:59'])[:3]
            of.append(f'{name} {seconds(start)} {seconds(end)}')
        metazones[zone] = ';'.join(of)
    golden = table('metaZones.txt', 'mapTimezones')

    out = ['=' + version]
    for (name, kind, body, _), region in zip(items, regions):
        canon = canonical(name)
        offsets = ''
        if kind == 'table':
            pairs = re.findall(r'-?\d+', re.search(r'typeOffsets:intvector \{([^}]*)\}', body).group(1))
            offsets = ' '.join(f'{a},{b}' for a, b in zip(pairs[::2], pairs[1::2]))
            links = re.search(r'links:intvector \{([^}]*)\}', body)
            links = [names[int(i)] for i in re.findall(r'\d+', links.group(1))] if links else [name]
            assert links == [n for n in names if target[n] == name], name
        out.append('\t'.join((name, region, target[name] if target[name] != name else '',
                              canon if canon != name else '',
                              iana.get(canon, ''), of_zone.get(canon, ''),
                              '1' if canon in primary else '',
                              is_canonical.get(canon, ''), metazones.get(canon, ''), offsets)))
    for win in sorted(windows, key=lambda k: k.encode()):
        firsts = (f"{r} {ids[1].split(' ')[0]}" for r, ids in sorted(windows[win].items()))
        out.append('>' + win + '\t' + '\t'.join(firsts))
    for name in sorted(golden, key=lambda k: k.encode()):
        zones = (f'{r} {z[1]}' for r, z in sorted(golden[name].items()))
        out.append('*' + name + '\t' + '\t'.join(zones))
    with open(out_path, 'w', encoding='utf-8') as fh:
        fh.write('\n'.join(out) + '\n')
    print(out_path, len(out), 'lines')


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
    tree(os.path.join(data, 'locales'), os.path.join(out, 'cal.txt'), {'calendar', 'fields'},
         aliases=True, change=calendars, extra=calendar_data(os.path.join(data, 'misc')))
    tree(os.path.join(data, 'zone'), os.path.join(out, 'zone.txt'), {'zoneStrings'})
    zones(os.path.join(data, 'misc'), os.path.join(out, 'zones.txt'))
    aliases(os.path.join(data, 'misc', 'metadata.txt'), os.path.join(out, 'alias.txt'))


if __name__ == '__main__':
    main()
