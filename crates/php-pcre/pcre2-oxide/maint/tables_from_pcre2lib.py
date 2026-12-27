#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# SPDX-License-Identifier: BSD-3-Clause
"""Converts PCRE2 10.44's Unicode tables (php-src ext/pcre/pcre2lib:
pcre2_ucd.c, pcre2_ucp.h, pcre2_ucptables.c) into pcre2-oxide's
src/ucd/{data,ucp,ucptables}.rs.

usage: maint/tables_from_pcre2lib.py PCRE2LIB OXIDE_SRC [--write | --check-nocase]

  PCRE2LIB   modules/php-src/ext/pcre/pcre2lib
  OXIDE_SRC  crates/php-pcre/pcre2-oxide/src

--write rewrites src/ucd/{data,ucp,ucptables}.rs (it reads their present text
for the doc comments and the layout); --check-nocase tells whether the rule
that makes UCD_NOCASE_RANGES reproduces the list in the present data.rs.
"""
import re
import sys

LIB, SRC = sys.argv[1], sys.argv[2]
NOTACHAR = 0xffffffff


def strip_comments(text):
    return re.sub(r'/\*.*?\*/', ' ', text, flags=re.S)


def c_array(text, name):
    # The last definition: the first ones are the stubs of a build without
    # Unicode support.
    starts = [m.end() for m in re.finditer(r'PRIV\(' + name + r'\)\[\]\s*=\s*\{', text)]
    if not starts:
        raise SystemExit(f'no array {name}')
    m = re.compile(r'(.*?)\n\};', re.S).match(text, starts[-1])
    return strip_comments(m.group(1))


def numbers(body):
    out = []
    for tok in re.findall(r'NOTACHAR|0x[0-9a-fA-F]+u?|\d+u?', body):
        out.append(NOTACHAR if tok == 'NOTACHAR' else int(tok.rstrip('u'), 0))
    return out


# ---- pcre2_ucp.h: the enums, in order.
ucp_h = strip_comments(open(f'{LIB}/pcre2_ucp.h').read())
enums = [re.findall(r'\b(ucp_\w+)', body) for body in re.findall(r'enum\s*\{(.*?)\}', ucp_h, re.S)]
cvalue = {}
for e in enums:
    for i, n in enumerate(e):
        cvalue[n] = i
item_sizes = dict(re.findall(r'#define\s+(ucd_\w+_item_size)\s+(\d+)', open(f'{LIB}/pcre2_ucp.h').read()))


def rust_name(c):
    n = c[4:]
    if n.startswith('gb'):
        n = 'GB_' + n[2:]
    elif n.startswith('bidi'):
        n = 'BIDI_' + n[4:]
    return 'UCP_' + n.upper()


# ---- docs of the present ucp.rs, by name, and its section comments.
old_ucp = open(f'{SRC}/ucd/ucp.rs').read()
docs = {}
pending = []
for line in old_ucp.split('\n'):
    if line.startswith('///'):
        pending.append(line)
        continue
    m = re.match(r'pub const (\w+):', line)
    if m:
        docs[m.group(1)] = pending
    pending = []


def ucp_rs():
    gen, part, bprop, bidi, gb, script = enums
    out = ['//! The values of the Unicode properties, after pcre2_ucp.h.', '//',
           '// php-pcre: converted from php-src ext/pcre/pcre2lib/pcre2_ucp.h, which is',
           '// PCRE2 10.44 with Unicode 15.0.0 (the tables of the published crate are',
           "// Unicode 17.0.0's). See PATCHES.md.", '']

    def consts(names, ty='u8', skip_count=True):
        for n in names:
            if skip_count and n.endswith('_Count'):
                continue
            rn = rust_name(n)
            out.extend(docs.get(rn, []))
            out.append(f'pub const {rn}: {ty} = {cvalue[n]};')

    out.append('// The general character categories.')
    out.append('')
    consts(gen)
    out.append('')
    out.append('// The particular character categories. The table of auto-possessification')
    out.append('// depends on the values of these two groups.')
    out.append('')
    consts(part)
    out.append('')
    out.append('// The Boolean properties.')
    out.append('')
    consts(bprop)
    out.append('')
    out.append('/// The number of Boolean properties.')
    out.append(f"pub const UCP_BPROP_COUNT: usize = {cvalue['ucp_Bprop_Count']};")
    out.append('')
    out.append('/// The number of words in an entry of `UCD_BOOLPROP_SETS`.')
    out.append(f"pub const UCD_BOOLPROP_SETS_ITEM_SIZE: usize = {item_sizes['ucd_boolprop_sets_item_size']};")
    out.append('')
    out.append('// The bidi classes.')
    out.append('')
    consts(bidi)
    out.append('')
    out.append('// The grapheme break properties. Extended_Pictographic comes from the')
    out.append('// file emoji-data.txt.')
    out.append('')
    consts(gb)
    out.append('')
    unknown = script.index('ucp_Unknown')
    out.append('// The scripts. The ones that have characters in other scripts come first.')
    out.append('')
    consts(script[:unknown])
    out.append('')
    out.append('// The scripts without characters in other scripts.')
    out.append('')
    consts(script[unknown:])
    out.append('')
    out.append('/// The number of scripts.')
    out.append(f"pub const UCP_SCRIPT_COUNT: usize = {cvalue['ucp_Script_Count']};")
    out.append('')
    out.append('/// The number of words in an entry of `UCD_SCRIPT_SETS`.')
    out.append(f"pub const UCD_SCRIPT_SETS_ITEM_SIZE: usize = {item_sizes['ucd_script_sets_item_size']};")
    return '\n'.join(out) + '\n'


# ---- pcre2_ucptables.c: the names and the table.
ucpt = open(f'{LIB}/pcre2_ucptables.c').read()
macros = {}
for name, body in re.findall(r'#define (STRING_\w+0) (.*?) "\\0"', ucpt):
    s = ''
    for tok in body.split():
        if tok == 'STR_AMPERSAND':
            s += '&'
        else:
            m = re.fullmatch(r'STR_([a-z0-9])', tok)
            if not m:
                raise SystemExit(f'token {tok}')
            s += m.group(1)
    macros[name] = s
names_body = re.search(r'PRIV\(utt_names\)\[\]\s*=(.*?);', ucpt, re.S).group(1)
names = [macros[n] for n in re.findall(r'(STRING_\w+0)', strip_comments(names_body))]
offsets = []
off = 0
for n in names:
    offsets.append(off)
    off += len(n) + 1
utt_body = strip_comments(c_array(ucpt, 'utt'))
utt = re.findall(r'\{\s*(\d+),\s*(PT_\w+),\s*(\w+)\s*\}', utt_body)
for o, _, _ in utt:
    if int(o) not in offsets:
        raise SystemExit(f'utt offset {o} names no string')
if len(utt) != len(names):
    raise SystemExit(f'{len(utt)} entries, {len(names)} names')

old_t = open(f'{SRC}/ucd/ucptables.rs').read()


def ucptables_rs():
    head, _, rest = old_t.partition('pub static UTT_NAMES')
    head = head if 'php-pcre: converted' in head else head.replace(
        "//! pcre2_ucptables_inc.h.\n//\n// This file is generated by maint/unicode_tables.py from the Unicode data\n"
        "// files of the original. Do not edit it by hand. Change the script and run\n// it again.\n",
        "//! pcre2_ucptables_inc.h.\n//\n// php-pcre: converted from php-src ext/pcre/pcre2lib/pcre2_ucptables.c, which\n"
        "// is PCRE2 10.44 with Unicode 15.0.0 (the tables of the published crate are\n"
        "// Unicode 17.0.0's). See PATCHES.md.\n")
    if 'php-pcre: converted' not in head:
        raise SystemExit('ucptables.rs header not found')
    used_pt = sorted({pt for _, pt, _ in utt})
    head = re.sub(r'(use crate::internal::PT_\w+;\n)+',
                  ''.join(f'use crate::internal::{pt};\n' for pt in used_pt), head)
    out = [head + 'pub static UTT_NAMES: &[u8] = concat!(']
    for n in names:
        out.append(f'    "{n}\\0",')
    out.append(').as_bytes();')
    fn = re.search(r'\n(const fn u\(.*?\n\})\n', rest, re.S).group(1)
    out.append('')
    out.append(fn)
    out.append('')
    out.append('/// Translates the names of properties into types and values. The entries')
    out.append('/// are in the order of their names, for a binary chop.')
    out.append('#[rustfmt::skip]')
    out.append(f'pub static UTT: [UcpTypeTable; {len(utt)}] = [')
    for o, pt, v in utt:
        val = '0' if v == '0' else rust_name(v)
        out.append(f'    u({int(o):4}, {pt}, {val}),')
    out.append('];')
    return '\n'.join(out) + '\n'


# ---- pcre2_ucd.c
ucd = open(f'{LIB}/pcre2_ucd.c').read()
version = re.search(r'PRIV\(unicode_version\) = "([\d.]+)"', ucd).group(1)
caseless = numbers(c_array(ucd, 'ucd_caseless_sets'))
digits = numbers(c_array(ucd, 'ucd_digit_sets'))
scripts = numbers(c_array(ucd, 'ucd_script_sets'))
bools = numbers(c_array(ucd, 'ucd_boolprop_sets'))
records = [tuple(int(x) for x in re.findall(r'-?\d+', g))
           for g in re.findall(r'\{([^{}]*)\}', c_array(ucd, 'ucd_records'))]
stage1 = numbers(c_array(ucd, 'ucd_stage1'))
stage2 = numbers(c_array(ucd, 'ucd_stage2'))
assert all(len(r) == 7 for r in records)
assert len(stage1) == 0x110000 // 128, len(stage1)
assert len(stage2) % 128 == 0


def nocase_ranges(records, stage1, stage2, minimum):
    """Runs of characters with no other case, bounded by characters outside
    them (code point 0 counts as a bound)."""
    def cased(c):
        r = records[stage2[stage1[c // 128] * 128 + c % 128]]
        return r[3] != 0 or r[4] != 0
    out = []
    last = 0
    for c in range(1, 0x110000):
        if cased(c):
            if c - last - 1 >= minimum:
                out.append((last, c))
            last = c
    if 0x110000 - last - 1 >= minimum:
        out.append((last, 0x110000))
    return out


def parse_rust_data(path):
    t = open(path).read()
    recs = [tuple(int(x) for x in m.split(','))
            for m in re.findall(r'^    r\(([-\d, ]+)\),', t, re.M)]

    def arr(name):
        body = re.search(r'pub static ' + name + r': \[\w+; \d+\] = \[(.*?)\n\];', t, re.S).group(1)
        body = re.sub(r'//[^\n]*', '', body)
        return [NOTACHAR if x == 'NOTACHAR' else int(x, 0) for x in re.findall(r'NOTACHAR|0x[0-9a-f]+|\d+', body)]
    return recs, arr('UCD_STAGE1'), arr('UCD_STAGE2'), arr('UCD_NOCASE_RANGES'), arr('UCD_CASELESS_SETS')


if '--check-nocase' in sys.argv:
    recs, s1, s2, nocase, _ = parse_rust_data(f'{SRC}/ucd/data.rs')
    want = [(nocase[i], nocase[i + 1]) for i in range(0, len(nocase) - 2, 2)]
    for minimum in range(1, 20):
        if nocase_ranges(recs, s1, s2, minimum) == want:
            print('threshold', minimum, 'reproduces', len(want), 'ranges')
            break
    else:
        got = nocase_ranges(recs, s1, s2, 8)
        print('no threshold reproduces; first difference:',
              next((a, b) for a, b in zip(got, want) if a != b) if got != want else None, len(got), len(want))
    sys.exit(0)

MIN_NOCASE = int(next((a.split('=')[1] for a in sys.argv if a.startswith('--min=')), '8'))


def wrap(values, per_line, fmt):
    lines = []
    for i in range(0, len(values), per_line):
        lines.append('    ' + ' '.join(fmt(v) + ',' for v in values[i:i + per_line]))
    return lines


def data_rs():
    old = open(f'{SRC}/ucd/data.rs').read()
    out = ['//! The tables of Unicode properties, after pcre2_ucd.c.', '//',
           '// php-pcre: converted from php-src ext/pcre/pcre2lib/pcre2_ucd.c, which is',
           f'// PCRE2 10.44 with Unicode {version} (the tables of the published crate are',
           "// Unicode 17.0.0's). UCD_NOCASE_RANGES, which 10.44 does not have, is",
           '// computed from these tables, and the two Turkish case sets that no record',
           '// refers to are added at the end of UCD_CASELESS_SETS. See PATCHES.md.',
           '//',
           '//   Written by Philip Hazel',
           '//   Original API code Copyright (c) 1997-2012 University of Cambridge',
           '//   New API code Copyright (c) 2016-2022 University of Cambridge',
           '',
           'use super::UcdRecord;',
           'use crate::internal::{NOTACHAR, UCD_BLOCK_SIZE};',
           '',
           '/// The version of Unicode that the tables follow.',
           f'pub const UNICODE_VERSION: &str = "{version}";',
           '']
    # Caseless sets, one set a line, then the Turkish sets.
    sets = []
    cur = []
    for v in caseless[1:]:
        cur.append(v)
        if v == NOTACHAR:
            sets.append(cur)
            cur = []
    assert caseless[0] == NOTACHAR and not cur
    turkish_at = len(caseless)
    sets.append([0x0069, 0x0130, NOTACHAR])
    sets.append([0x0049, 0x0131, NOTACHAR])
    total = 1 + sum(len(s) for s in sets)
    out += ['/// The lists of characters that are caseless sets of more than one',
            '/// character. `NOTACHAR` ends every list.',
            '#[rustfmt::skip]',
            f'pub static UCD_CASELESS_SETS: [u32; {total}] = [',
            '    NOTACHAR,']
    for s in sets:
        out.append('    ' + ' '.join(('NOTACHAR' if v == NOTACHAR else f'0x{v:04x}') + ',' for v in s))
    out += ['];', '',
            '/// The index in `UCD_CASELESS_SETS` of the Turkish case equivalences that no',
            '/// record refers to. The set of the dotted I is at this index and the set of',
            '/// the dotless I is three places after it.',
            f'pub const UCD_TURKISH_DOTTED_I_CASESET: u32 = {turkish_at};', '']
    ranges = nocase_ranges(records, stage1, stage2, MIN_NOCASE)
    out += ['/// The ranges of characters without another case. The start and the end',
            '/// of a range are outside of it.',
            '#[rustfmt::skip]',
            f'pub static UCD_NOCASE_RANGES: [u32; {2 * len(ranges) + 2}] = [']
    for a, b in ranges:
        out.append(f'    0x{a:04x}, 0x{b:04x}, // {b - a - 1}')
    out += ['    0xffffffff, 0xffffffff, // terminator', '];', '',
            '/// The number of values in `UCD_NOCASE_RANGES` before the terminator.',
            f'pub const UCD_NOCASE_RANGES_SIZE: u32 = {2 * len(ranges)};', '']
    out += ["/// The code points of the '9' characters of every set of decimal digits.",
            '/// It serves to check that all the digits of a script run come from one',
            '/// set.', '#[rustfmt::skip]',
            f'pub static UCD_DIGIT_SETS: [u32; {len(digits)}] = [',
            f'    {digits[0]}, // Number of subsequent values']
    out += wrap(digits[1:], 8, lambda v: f'0x{v:05x}')
    out += ['];', '']
    ss = int(item_sizes['ucd_script_sets_item_size'])
    out += ['/// The bitsets of scripts for the Script Extensions property, each of',
            '/// `UCD_SCRIPT_SETS_ITEM_SIZE` words.', '#[rustfmt::skip]',
            f'pub static UCD_SCRIPT_SETS: [u32; {len(scripts)}] = [']
    out += wrap(scripts, ss, lambda v: f'0x{v:08x}')
    out += ['];', '']
    bs = int(item_sizes['ucd_boolprop_sets_item_size'])
    out += ['/// The bitsets of Boolean properties, each of',
            '/// `UCD_BOOLPROP_SETS_ITEM_SIZE` words.', '#[rustfmt::skip]',
            f'pub static UCD_BOOLPROP_SETS: [u32; {len(bools)}] = [']
    out += wrap(bools, bs, lambda v: f'0x{v:08x}')
    out += ['];', '']
    fn = re.search(r'\n(const fn r\(.*?\n\})\n', old, re.S).group(1)
    out += [fn, '']
    out += ['/// The unique records of the characters. The fields are the script, the',
            '/// character type, the grapheme break property, the offset of the caseless',
            '/// set, the offset to the other case, the bidi class with the script',
            '/// extension, and the offset of the Boolean properties.', '#[rustfmt::skip]',
            f'pub static UCD_RECORDS: [UcdRecord; {len(records)}] = [']
    for i, r in enumerate(records):
        out.append('    r(' + ', '.join(f'{v:6}' for v in r) + f'), // {i:3}')
    out += ['];', '']
    out += ['/// The first stage of the index. The code point of a character divided',
            '/// by the block size selects the number of its block in the second stage.',
            '#[rustfmt::skip]', f'pub static UCD_STAGE1: [u16; {len(stage1)}] = [']
    for i in range(0, len(stage1), 16):
        out.append('    ' + ' '.join(f'{v:3},' for v in stage1[i:i + 16]) + f' // U+{i * 128:04X}')
    out += ['];', '']
    out += ['/// The second stage of the index. A block has the numbers of the records',
            '/// of its characters.', '#[rustfmt::skip]',
            f'pub static UCD_STAGE2: [u16; {len(stage2)}] = [']
    for i in range(0, len(stage2), 16):
        line = '    ' + ' '.join(f'{v:3},' for v in stage2[i:i + 16])
        if i % 128 == 0:
            line += f' // block {i // 128}'
        out.append(line)
    out += ['];', '', 'const _: () = assert!(UCD_BLOCK_SIZE == 128);']
    return '\n'.join(out) + '\n'


# Sanity: the records refer to existing sets and every record's values fit.
for r in records:
    assert r[0] < cvalue['ucp_Script_Count'] and r[1] < 30 and r[2] < 15
    assert r[3] < len(caseless) and (r[3] == 0 or caseless[r[3] - 1] == NOTACHAR)
    assert (r[5] & 0x3ff) < len(scripts)
    assert (r[6] & 0xfff) < len(bools)
assert max(stage2) < len(records)
assert max(stage1) * 128 < len(stage2)

if '--write' in sys.argv:
    texts = {'ucp.rs': ucp_rs(), 'ucptables.rs': ucptables_rs(), 'data.rs': data_rs()}
    for name, text in texts.items():
        open(f'{SRC}/ucd/{name}', 'w').write(text)
    print('written: Unicode', version, len(records), 'records', len(utt), 'names')
else:
    print('Unicode', version, len(records), 'records', len(utt), 'names', len(caseless), 'caseless')
