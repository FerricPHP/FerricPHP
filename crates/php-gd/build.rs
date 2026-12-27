// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Binds the image-format libraries the Rust port of libgd calls (libpng,
//! libjpeg, libwebp and libwebpdemux, libXpm, `FreeType`) lazily:
//! `build/lazy_dl.rs` (shared from php-libxml) generates stubs for the
//! functions the sources name, which `dlopen` the library on first use, so
//! they cost nothing at start-up, as php-src's separately loaded gd.so
//! costs nothing until it is loaded. A library falls back to an ordinary
//! link where the stubs are unsupported or `PHPRUST_EAGER_LINK` is set.

#[path = "../php-libxml/build/lazy_dl.rs"]
mod lazy_dl;

/// (tag, library base name, pkg-config package).
const LIBS: [(&str, &str, &str); 6] = [
    ("png", "png16", "libpng16"),
    ("jpeg", "jpeg", "libjpeg"),
    ("webp", "webp", "libwebp"),
    ("webpdemux", "webpdemux", "libwebpdemux"),
    ("xpm", "Xpm", "xpm"),
    ("freetype", "freetype", "freetype2"),
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../php-libxml/build/lazy_dl.rs");
    for (tag, name, pkg) in LIBS {
        let lazy = lazy_dl::generate(&lazy_dl::LazyLib {
            tag,
            name,
            pkg: Some(pkg),
            suffix: None,
        });
        if lazy {
            continue;
        }
        match pkg_config::Config::new().cargo_metadata(false).probe(pkg) {
            Ok(lib) => {
                for dir in &lib.link_paths {
                    println!("cargo:rustc-link-search=native={}", dir.display());
                }
                for l in &lib.libs {
                    println!("cargo:rustc-link-lib={l}");
                }
            }
            Err(_) => println!("cargo:rustc-link-lib={name}"),
        }
    }
}
