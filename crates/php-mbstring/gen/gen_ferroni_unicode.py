#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Writes ferroni's Unicode tables (ferroni/src/unicode/*_data.rs) from
Oniguruma 6.9.9's, so that the vendored ferroni (a port of 6.9.10, whose
tables are regenerated at Unicode 18.0) matches the Unicode 15.1 data of the
libonig C PHP links (ferroni/PATCHES.md 3).

The property ranges and names and the case-fold data come from php-mbstring's
own tables, which were dumped from libonig 6.9.9 and are checked against it by
the `onig-oracle` tests (src/onig_unicode_data.rs, onig_unicode_names.rs,
onig_unicode_fold_data.rs); the grapheme-cluster and word-break ranges come
from 6.9.9's src/unicode_egcb_data.c and src/unicode_wb_data.c.

Usage: gen_ferroni_unicode.py <oniguruma-6.9.9/src>
(run from crates/php-mbstring).
"""

import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
SRC = HERE / "src"
OUT = HERE / "ferroni" / "src" / "unicode"

NOTICE = """//   Copyright (c) 2016-2023  K.Kosako (unicode_property_data.c, unicode_fold_data.c,
//   unicode_egcb_data.c, unicode_wb_data.c)
//   All rights reserved.
// SPDX-License-Identifier: BSD-2-Clause
"""


def rust_items(text, name):
    """The body between `name: ... = [` (or `&[`) and its closing `];`."""
    m = re.search(r"\b" + re.escape(name) + r"\b[^=]*=\s*&?\[", text)
    if not m:
        raise SystemExit(f"{name} not found")
    depth = 1
    i = m.end()
    start = i
    while depth:
        c = text[i]
        if c == "[":
            depth += 1
        elif c == "]":
            depth -= 1
        i += 1
    return text[start : i - 1]


def ints(body):
    return [int(x, 0) for x in re.findall(r"0x[0-9a-fA-F]+|\b\d+\b", body)]


def wrap(values, per_line=9, width=6):
    lines = []
    for i in range(0, len(values), per_line):
        chunk = values[i : i + per_line]
        lines.append("    " + ", ".join(f"0x{v:0{width}x}" for v in chunk) + ",")
    return "\n".join(lines)


def property_data():
    text = (SRC / "onig_unicode_data.rs").read_text()
    ranges = {}
    for m in re.finditer(r"static (CR_\d+): \[u32; \d+\] = \[(.*?)\];", text, re.S):
        vals = ints(m.group(2))
        n = vals[0]
        assert len(vals) == 1 + 2 * n, m.group(1)
        ranges[m.group(1)] = vals[1:]
    order = re.findall(r"&(CR_\d+)", rust_items(text, "CODE_RANGES"))
    names_text = (SRC / "onig_unicode_names.rs").read_text()
    names = re.findall(r'\(b"([^"]*)", (\d+)\)', rust_items(names_text, "PROPERTY_NAMES"))
    names = sorted((n, int(c)) for n, c in names)
    ext_pict = dict(names)["extendedpictographic"]
    out = [
        "//! Unicode property data of Oniguruma 6.9.9 (Unicode 15.1.0), written by",
        "//! crates/php-mbstring/gen/gen_ferroni_unicode.py; do not edit.",
        "//! (PATCH (php-mbstring, PATCHES.md 3): ferroni's own tables are Unicode 18.0.0.)",
        NOTICE,
        "#![allow(dead_code, non_upper_case_globals)]",
        "",
        f"pub const CODE_RANGES_NUM: usize = {len(order)};",
        f"pub const PROP_INDEX_EXTENDEDPICTOGRAPHIC: u32 = {ext_pict};",
        "",
        "// Each array holds (start, end) code point pairs.",
        "",
    ]
    for name in sorted(ranges, key=lambda s: int(s[3:])):
        vals = ranges[name]
        out.append(f"static {name}: [u32; {len(vals)}] = [")
        if vals:
            out.append(wrap(vals))
        out.append("];")
        out.append("")
    out.append(f"pub static CODE_RANGES: [&[u32]; {len(order)}] = [")
    for i, name in enumerate(order):
        out.append(f"    &{name}, // {i}")
    out.append("];")
    out.append("")
    out.append(f"pub static PROPERTY_NAMES: [(&str, u16); {len(names)}] = [")
    for n, c in names:
        out.append(f'    ("{n}", {c}),')
    out.append("];")
    (OUT / "property_data.rs").write_text("\n".join(out) + "\n")


def fold_data():
    text = (SRC / "onig_unicode_fold_data.rs").read_text()

    def const(name):
        return int(re.search(r"const " + name + r": usize = (\d+);", text).group(1))

    folds1 = ints(rust_items(text, "FOLDS1"))
    folds2 = ints(rust_items(text, "FOLDS2"))
    folds3 = ints(rust_items(text, "FOLDS3"))
    unfold = [
        tuple(int(x, 0) for x in t)
        for t in re.findall(r"\((0x[0-9a-f]+|\d+), (\d+), (\d+)\)", rust_items(text, "UNFOLD"))
    ]
    fold1 = [
        (int(a, 0), int(b))
        for a, b in re.findall(r"\((0x[0-9a-f]+|\d+), (\d+)\)", rust_items(text, "FOLD1"))
    ]

    def multi(name):
        return [
            (tuple(int(x, 0) for x in codes.split(",")), int(idx))
            for codes, idx in re.findall(r"\(\[([^\]]*)\], (\d+)\)", rust_items(text, name))
        ]

    fold2 = multi("FOLD2")
    fold3 = multi("FOLD3")
    folds3_end = len(folds3)
    out = [
        "//! Unicode case fold data of Oniguruma 6.9.9 (Unicode 15.1.0), written by",
        "//! crates/php-mbstring/gen/gen_ferroni_unicode.py; do not edit.",
        "//! (PATCH (php-mbstring, PATCHES.md 3): ferroni's own tables are Unicode 18.0.0.)",
        NOTICE,
        "#![allow(dead_code)]",
        "",
        f"pub const FOLDS1_NORMAL_END_INDEX: usize = {const('FOLDS1_NORMAL_END')};",
        f"pub const FOLDS1_END_INDEX: usize = {const('FOLDS1_END')};",
        f"pub const FOLDS2_NORMAL_END_INDEX: usize = {const('FOLDS2_NORMAL_END')};",
        f"pub const FOLDS2_END_INDEX: usize = {const('FOLDS2_END')};",
        f"pub const FOLDS3_NORMAL_END_INDEX: usize = {const('FOLDS3_NORMAL_END')};",
        f"pub const FOLDS3_END_INDEX: usize = {folds3_end};",
        "",
    ]
    for name, vals in (
        ("UNICODE_FOLDS1", folds1),
        ("UNICODE_FOLDS2", folds2),
        ("UNICODE_FOLDS3", folds3),
    ):
        out.append(f"pub static {name}: [u32; {len(vals)}] = [")
        out.append(wrap(vals))
        out.append("];")
        out.append("")
    out.append(f"pub static FOLD1_KEY: [(u32, u16); {len(fold1)}] = [")
    for c, i in sorted(fold1):
        out.append(f"    (0x{c:06x}, {i}),")
    out.append("];")
    out.append("")
    for name, rows, k in (("FOLD2_KEY", fold2, 2), ("FOLD3_KEY", fold3, 3)):
        out.append(f"pub static {name}: [([u32; {k}], u16); {len(rows)}] = [")
        for codes, i in sorted(rows):
            out.append("    ([" + ", ".join(f"0x{c:06x}" for c in codes) + f"], {i}),")
        out.append("];")
        out.append("")
    out.append(f"pub static UNFOLD_KEY: [(u32, i16, u8); {len(unfold)}] = [")
    for c, i, n in sorted(unfold):
        out.append(f"    (0x{c:06x}, {i}, {n}),")
    out.append("];")
    (OUT / "fold_data.rs").write_text("\n".join(out) + "\n")


def break_data(onig_src, cfile, prefix, enum, struct, table, header):
    text = (onig_src / cfile).read_text()
    rows = re.findall(
        r"\{\s*(0x[0-9a-fA-F]+),\s*(0x[0-9a-fA-F]+),\s*" + prefix + r"_(\w+)\s*\}", text
    )
    old = (OUT / f"{table.lower().split('_')[0]}_data.rs").read_text()
    enum_def = old[old.index("#[derive") : old.index(f"pub static {table}")]
    out = [
        f"// {header} data of Oniguruma 6.9.9 (Unicode 15.1.0, {cfile}), written by",
        "// crates/php-mbstring/gen/gen_ferroni_unicode.py; do not edit.",
        "// (PATCH (php-mbstring, PATCHES.md 3): ferroni's own tables are Unicode 18.0.0.)",
        NOTICE,
        enum_def.rstrip(),
        "",
        f"pub static {table}: [{struct}; {len(rows)}] = [",
    ]
    for a, b, t in rows:
        out.append(f"    {struct} {{")
        out.append(f"        start: {a.lower()},")
        out.append(f"        end: {b.lower()},")
        out.append(f"        prop: {enum}::{t.replace('_', '')},")
        out.append("    },")
    out.append("];")
    return "\n".join(out) + "\n"


def main():
    onig_src = Path(sys.argv[1])
    property_data()
    fold_data()
    egcb = break_data(
        onig_src,
        "unicode_egcb_data.c",
        "EGCB",
        "EgcbType",
        "EgcbRange",
        "EGCB_RANGES",
        "Extended Grapheme Cluster Break",
    )
    wb = break_data(
        onig_src, "unicode_wb_data.c", "WB", "WbType", "WbRange", "WB_RANGES", "Word Break"
    )
    (OUT / "egcb_data.rs").write_text(egcb)
    (OUT / "wb_data.rs").write_text(wb)


if __name__ == "__main__":
    main()
