// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

use std::fs;
use std::io::Write;
use std::path::Path;

use flate2::write::DeflateEncoder;
use flate2::Compression;

fn main() {
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    for (src, dst) in [
        ("src/locdisp/lang.txt", "lang.deflate"),
        ("src/locdisp/region.txt", "region.deflate"),
        ("src/locdisp/curr.txt", "curr.deflate"),
        ("src/locdisp/num.txt", "num.deflate"),
        ("src/icu4x/rbnf_data.txt", "rbnf_data.deflate"),
    ] {
        println!("cargo:rerun-if-changed={src}");
        let raw = fs::read(src).unwrap_or_else(|e| panic!("read {src}: {e}"));
        let mut enc = DeflateEncoder::new(Vec::with_capacity(raw.len() / 4), Compression::best());
        enc.write_all(&raw).expect("deflate write");
        let compressed = enc.finish().expect("deflate finish");
        fs::write(Path::new(&out_dir).join(dst), compressed)
            .unwrap_or_else(|e| panic!("write {dst}: {e}"));
    }
}
