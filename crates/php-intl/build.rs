// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Lays the resource trees out as the program reads them (`writer.rs`):
//! `<name>.strings` and `<name>.nodes` for each.

use std::fs;
use std::path::Path;

#[path = "src/locdisp/layout.rs"]
mod layout;
#[path = "src/locdisp/writer.rs"]
mod writer;

fn main() {
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    for (src, name) in [
        ("src/locdisp/lang.txt", "lang"),
        ("src/locdisp/region.txt", "region"),
        ("src/locdisp/curr.txt", "curr"),
        ("src/locdisp/num.txt", "num"),
        ("src/locdisp/cal.txt", "cal"),
        ("src/locdisp/zone.txt", "zone"),
        ("src/icu4x/rbnf_data.txt", "rbnf"),
    ] {
        println!("cargo:rerun-if-changed={src}");
        let text = fs::read_to_string(src).unwrap_or_else(|e| panic!("read {src}: {e}"));
        let bundles = if name == "rbnf" {
            writer::parse_rules(&text)
        } else {
            writer::parse_tree(&text)
        };
        let (strings, nodes) = writer::write(bundles);
        for (ext, data) in [("strings", strings.as_bytes()), ("nodes", &nodes)] {
            let dst = Path::new(&out_dir).join(name).with_extension(ext);
            fs::write(&dst, data).unwrap_or_else(|e| panic!("write {}: {e}", dst.display()));
        }
    }
}
