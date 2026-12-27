<div align="center">

# pcre2-oxide

**The PCRE2 regular expression library, ported to pure Rust**

[![crates.io](https://img.shields.io/crates/v/pcre2-oxide.svg?logo=rust)](https://crates.io/crates/pcre2-oxide)
[![docs.rs](https://img.shields.io/docsrs/pcre2-oxide?logo=docsdotrs)](https://docs.rs/pcre2-oxide)
[![CI](https://github.com/BrineStorm/pcre2-oxide/actions/workflows/ci.yml/badge.svg)](https://github.com/BrineStorm/pcre2-oxide/actions/workflows/ci.yml)
[![PCRE2 10.50](https://img.shields.io/badge/PCRE2-10.50-informational)](https://github.com/PCRE2Project/pcre2/releases/tag/pcre2-10.50)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange?logo=rust)](https://blog.rust-lang.org/)
[![Licence](https://img.shields.io/badge/licence-BSD--3--Clause%20WITH%20PCRE2--exception-blue)](LICENCE.md)

Every test file of PCRE2 10.50 passes in 8, 16 and 32 bits · Same bytecode and serialized data as the C library · 0.74× the time of the C library without its JIT

[Documentation](https://docs.rs/pcre2-oxide) ·
[Releases](https://github.com/BrineStorm/pcre2-oxide/releases) ·
[Architecture](ARCHITECTURE.md) ·
[Performance](PERFORMANCE.md) ·
[Improvements](IMPROVEMENTS.md) ·
[AI disclosure](AI-disclosure.md)

</div>

The port follows PCRE2 10.50. It compiles a pattern into the same code as the original,
gives the same matches and reports the same error numbers and offsets. It builds with Cargo
alone, without a C compiler, so cross-compilation and static builds need nothing more.

```sh
cargo add pcre2-oxide
```

## Example

```rust
//! Finds dates in a text, reads their groups by name and rewrites them.

use pcre2_oxide::Regex;

fn main() -> Result<(), pcre2_oxide::Error> {
    let date = Regex::new(r"(?<year>\d{4})-(?<month>\d\d)-(?<day>\d\d)")?;
    let text = b"Released on 2026-11-24, patched on 2026-12-01.";

    for found in date.captures_iter(text) {
        let found = found?;
        let year = found.name("year").unwrap().as_bytes();
        println!("year {}", String::from_utf8_lossy(year));
    }

    let rewritten = date.replace_all(text, b"${day}.${month}.${year}")?;
    println!("{}", String::from_utf8_lossy(&rewritten));
    Ok(())
}
```

## Scope

- `Regex` and `RegexBuilder` for subjects of bytes, with iterators and replacement.
- A search of files larger than memory and of text that comes in parts.
- Timeouts, a limit on the steps of a search and searches that another thread can stop, for
  patterns from users. The compilation of a pattern has no time limit.
- Most of the API of `pcre2.h` in safe Rust in the module `raw`, for code units of 8, 16
  and 32 bits. Compilation, `pcre2_match`, `pcre2_dfa_match`, UTF and Unicode properties,
  substitution, callouts, serialization and pattern conversion are all there.
- `pcre2-oxide-compat` with the interface of the `pcre2` crate 0.2.11, so that code written
  for it builds unchanged. A `[patch.crates-io]` entry with `crates/pcre2-patch` builds
  ripgrep with PCRE2 and without C.
- The C interface in `pcre2-oxide-sys`, which `pcre2-oxide-sys-cdylib` builds as a library
  that replaces `libpcre2-8`, `libpcre2-16`, `libpcre2-32` and `libpcre2-posix`.
- `pcre2grep` and the test program `pcre2test`.

`pcre2-oxide-jit` turns common 8-bit patterns into native code on x86-64 and ARM64. It uses
Cranelift, is built from this repository and is not on crates.io yet. Without it the port has
no JIT. The other crates have no dependencies outside the standard library, and only this
crate and the C interface have `unsafe` code.

## How the port is checked

- The test files of the original 10.50 pass byte for byte through `pcre2test` in all three
  widths, as `RunTest` and `RunGrepTest` run them without JIT. `tests/PASSING.txt` records
  every passing test.
- The compiled code of over 4000 patterns from the tests is the same as the code of the
  library of the original, and their serialized data has the same bytes.
- A fuzzer compares random patterns and subjects with the libraries of the original in all
  three widths, through both matchers, substitution, conversion and the POSIX functions.
- ClusterFuzzLite runs libFuzzer each night and looks for panics, overflows and timeouts.
- The C interface passes its tests under Miri with both borrow models and gives the results
  of the original through `ctypes`.
- The C programs `pcre2test` and `pcre2grep` of the original pass its test suite on Linux with
  the port as their library.
- GNU grep, Git, PHP, GLib, nginx, Qt, zsh, fish, lighttpd, ugrep, Varnish, HAProxy, Suricata
  and ripgrep run over 15,000 of their own tests with the port in place of the original. Every
  test gives the same result with both.

## Differences from the original

The port differs from PCRE2 in nine places, and [STATUS.md](STATUS.md) lists each of them with
its test. Six are places where the original reads past its data or through a NULL pointer,
trusts a damaged serialized pattern, grows its stack without a bound or leaves padding as the
memory had it. Two concern `\C` in UTF, which the documentation of PCRE2 leaves undefined.
One is a fault of PCRE2 in a hard partial match of invalid UTF with a scanned substring.
Elsewhere the port gives the results, errors and offsets of the original. STATUS.md also
lists a few gaps of the platforms, such as the heap limit on 32-bit targets, which counts as
in the 64-bit original.

The C interface answers a request for JIT as a build of the original
without JIT does. [IMPROVEMENTS.md](IMPROVEMENTS.md) has what the port adds to the
original.

## Platforms

CI tests each change on 64-bit Linux and Windows, on 32-bit x86 Linux
(`i686-unknown-linux-musl`) and on WebAssembly (`wasm32-wasip1` under Node). A weekly run adds
macOS and Linux on ARM64, 64-bit Linux with musl, Windows with MSVC and big-endian Linux on
s390x under QEMU. The test files of PCRE2 10.50 pass on each of them for code units of 8, 16
and 32 bits. The test of a French locale runs where the system has that locale. The crate also
builds for `wasm32-unknown-unknown`, which shares that code and has no test run of its own.

Limits and memory sizes follow the 64-bit build of PCRE2 on every target, so a heap limit
stops a search at the same point everywhere. Patterns that the Rust interface serializes use the
64-bit little-endian format on every target. The C interface and `pcre2grep` build for every
target above except WebAssembly.

## Speed

Through the C interface the port takes 0.74 of the time of the original with its JIT off,
as a geometric mean over the cases of [PERFORMANCE.md](PERFORMANCE.md). The engine relies on
inlining across crates, so a program that needs the speed sets `lto = true` and
`codegen-units = 1` in its release profile.

## Authors

The port is written by [BrineStorm](https://github.com/BrineStorm). PCRE2 itself is the work
of Philip Hazel, its maintainers and its contributors, whom [AUTHORS.md](AUTHORS.md) lists.

## Licence

BSD-3-Clause WITH PCRE2-exception, the same as the original. See [LICENCE.md](LICENCE.md)
and [AUTHORS.md](AUTHORS.md). A program that ships as a binary includes the notice of
`LICENCE.md` in its documentation. The exemption at the end of `LICENCE.md` frees software
that only contains such a binary package. The tables of Unicode are under the licence of
Unicode in `crates/pcre2/LICENCE-UNICODE.md`. `pcre2grep` also has the licences of zlib and
bzip2 for its decoders.

Building the port and running its tests is in [CONTRIBUTING.md](CONTRIBUTING.md), and how its
modules map onto the files of the original is in [ARCHITECTURE.md](ARCHITECTURE.md).
