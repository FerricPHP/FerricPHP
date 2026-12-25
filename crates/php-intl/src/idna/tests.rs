// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The UTS #46 port against ICU's `uidna_nameTo{ASCII,Unicode}UTF8`.

use super::*;
use crate::sys::unorm::Idna;

/// ICU's result, from a destination large enough for all of it.
fn icu(idna: &Idna, name: &[u8], to_ascii: bool) -> Converted {
    let (len, bytes, info, status) = idna.convert(to_ascii, name, 1 << 16);
    assert_eq!(usize::try_from(len).ok(), Some(bytes.len()));
    Converted {
        bytes,
        errors: info.errors,
        is_transitional_different: info.isTransitionalDifferent != 0,
        status,
    }
}

const PIECES: &[&str] = &[
    "a",
    "Z",
    "x",
    "n",
    "l",
    "-",
    "--",
    ".",
    ".",
    "0",
    "9",
    "_",
    " ",
    "xn--",
    "xn--bcher-kva",
    "xn--mnchen-3ya",
    "xn--a",
    "xn--zca",
    "xn--ss-",
    "XN--",
    "xn--1",
    "xn--a.b",
    "xn---",
    "xn--abc-",
    "ß",
    "ς",
    "\u{200C}",
    "\u{200D}",
    "·",
    "\u{375}",
    "α",
    "Ω",
    "\u{5F3}",
    "\u{5F4}",
    "א",
    "\u{5D0}\u{5D1}",
    "・",
    "ア",
    "あ",
    "中",
    "٠",
    "۰",
    "ب",
    "ل",
    "ـ",
    "\u{64B}",
    "क",
    "\u{94D}",
    "\u{301}",
    "\u{20DD}",
    "。",
    "．",
    "｡",
    "Ａ",
    "Á",
    "ü",
    "\u{FFFD}",
    "😀",
    "\u{80}",
    "\u{AD}",
    "\u{2488}",
    "\u{2F8}",
    "١",
    "1a",
    "\u{E000}",
    "\u{FEFF}",
    "ﬁ",
    "ǅ",
    "\u{1D400}",
    "\u{E0041}",
    "\u{10FFFD}",
    "\u{0}",
    "\u{7F}",
    "!",
    "\u{2024}",
    "\u{FE52}",
];

/// Random domain names: pieces, invalid UTF-8, generated ACE labels, long
/// labels and long names.
fn names(count: usize) -> Vec<Vec<u8>> {
    let mut seed: u64 = 99;
    let mut next = |n: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from((seed >> 33) % n as u64).unwrap_or(0)
    };
    let mut out = Vec::with_capacity(count);
    for round in 0..count {
        let mut name: Vec<u8> = Vec::new();
        let pieces = match round % 50 {
            0 => 60 + next(120),
            1 => 20 + next(40),
            _ => 1 + next(8),
        };
        for _ in 0..pieces {
            match next(40) {
                0 => name.push([0xFF, 0xC3, 0xE2, 0x80][next(4)]),
                1 => {
                    // An ACE label of a random Unicode label.
                    let label: String = (0..=next(5)).map(|_| PIECES[next(PIECES.len())]).collect();
                    let units: Vec<u16> = label.encode_utf16().collect();
                    if let Ok(p) = punycode::encode(&units) {
                        name.extend_from_slice(b"xn--");
                        name.extend(p.iter().map(|&c| u8::try_from(c).unwrap_or(b'?')));
                    }
                }
                2 => name.extend(std::iter::repeat_n(b'a', 50 + next(30))),
                3 => name.extend("ü".repeat(20 + next(20)).bytes()),
                _ => name.extend_from_slice(PIECES[next(PIECES.len())].as_bytes()),
            }
        }
        out.push(name);
    }
    // Names around the 253/254-character limit, ASCII and Punycode, with
    // and without a trailing dot, on and off the ASCII fast path.
    let label = "abcdefghij".repeat(6) + "abc";
    let tail = "abcdefghijklmnopqrstuvwxyz0123456789-abcdefghijklmnopqrstuvwx";
    assert_eq!(3 * 64 + tail.len(), 253);
    for (n, tail) in [(3, tail), (4, "")] {
        let base = vec![label.as_str(); n].join(".");
        for extra in ["", "a", "ab", "abc", ".", "a.", "ab.", "ü", "üa.", "Ü-"] {
            out.push(format!("{base}.{tail}{extra}").into_bytes());
            out.push(format!("{base}.{tail}{extra}").to_uppercase().into_bytes());
        }
    }
    // A label too long to Punycode-encode.
    out.push("é".repeat(1001).into_bytes());
    out.push([b"a.".as_slice(), "é".repeat(1100).as_bytes()].concat());
    out
}

/// Every combination of the six options, with ICU's instance for it.
fn option_sets() -> Vec<(u32, Idna)> {
    const OPTIONS: [u32; 6] = [
        options::USE_STD3_RULES,
        options::CHECK_BIDI,
        options::CHECK_CONTEXTJ,
        options::NONTRANSITIONAL_TO_ASCII,
        options::NONTRANSITIONAL_TO_UNICODE,
        options::CHECK_CONTEXTO,
    ];
    (0..64_u32)
        .map(|bits| {
            let o = OPTIONS
                .iter()
                .enumerate()
                .filter(|&(i, _)| bits & (1 << i) != 0)
                .fold(0, |acc, (_, &o)| acc | o);
            (o, Idna::open(o).expect("uidna_openUTS46"))
        })
        .collect()
}

/// ASCII labels crossed with right-to-left ones, in several orders,
/// under every option set: the `BiDi` rule, its ASCII-prefix shortcut and
/// the rule's interplay with the other errors.
#[test]
fn bidi_names_match_icu() {
    const ASCII: &[&str] = &[
        "a1", "a", "1a", "a-1", "ab9", "a b", "a\tb", "a_b", "Ab1", "a!", "a\u{1C}b", "Z", "a-",
    ];
    const RTL: &[&str] = &[
        "\u{5D0}",
        "\u{5D0}\u{5D1}1",
        "\u{628}\u{660}",
        "\u{5D0}1",
        "1\u{5D0}",
        "\u{5D0}\u{5B0}",
        "\u{5D0}a",
        "\u{5D0}-",
        "\u{628}\u{661}1",
        "\u{627}\u{644}",
        "\u{5D0}\u{301}",
        "\u{5D0}\u{20}\u{5D1}",
        "\u{660}\u{628}",
        "xn--4db",
    ];
    let sets = option_sets();
    let mut bidi_errors = 0;
    for a in ASCII {
        for r in RTL {
            for name in [
                format!("{a}.{r}"),
                format!("{a}.{a}.{r}"),
                format!("{r}.{a}"),
                format!("{a}.{r}.{a}"),
                format!("{a}.{r}."),
            ] {
                for (o, idna) in &sets {
                    for to_ascii in [true, false] {
                        let want = icu(idna, name.as_bytes(), to_ascii);
                        let got = Uts46 { options: *o }.process_utf8(name.as_bytes(), to_ascii);
                        assert_eq!(
                            got, want,
                            "options {o:#x}, to_ascii {to_ascii}, name {name:?}"
                        );
                        bidi_errors += usize::from(want.errors & errors::BIDI != 0);
                    }
                }
            }
        }
    }
    assert!(bidi_errors > 1000, "{bidi_errors} BiDi errors");
}

#[test]
fn generated_names_match_icu() {
    let sets = option_sets();
    let mut seen_errors = 0;
    let mut trans_diff = 0;
    let mut failed_status = 0;
    let mut compared = 0;
    for (k, name) in names(30_000).iter().enumerate() {
        for pick in [0, (k * 7 + 1) % 64, (k * 13 + 5) % 64, 63] {
            let (o, idna) = &sets[pick];
            for to_ascii in [true, false] {
                let want = icu(idna, name, to_ascii);
                let got = Uts46 { options: *o }.process_utf8(name, to_ascii);
                assert_eq!(
                    got,
                    want,
                    "options {o:#x}, to_ascii {to_ascii}, name {:?}",
                    String::from_utf8_lossy(name)
                );
                seen_errors |= want.errors;
                trans_diff += usize::from(want.is_transitional_different);
                failed_status += usize::from(want.status.is_failure());
                compared += 1;
            }
        }
    }
    assert_eq!(compared, 30_042 * 8);
    // A dot always ends a label and Punycode never decodes to one, so the
    // name functions cannot report LABEL_HAS_DOT.
    let all = 0x7FFF & !errors::LABEL_HAS_DOT;
    assert_eq!(
        seen_errors,
        all,
        "error bits never produced: {:#x}",
        !seen_errors & all
    );
    assert!(trans_diff > 1000, "{trans_diff} transitional differences");
    assert!(failed_status > 0);
}

#[test]
fn known_names() {
    let a = name_to_ascii(0, "Bücher.DE".as_bytes());
    assert_eq!(a.bytes, b"xn--bcher-kva.de");
    assert_eq!(a.errors, 0);
    let u = name_to_unicode(0, b"xn--bcher-kva.de");
    assert_eq!(u.bytes, "bücher.de".as_bytes());
    let t = name_to_ascii(0, "faß.de".as_bytes());
    assert_eq!(t.bytes, b"fass.de");
    assert!(t.is_transitional_different);
    let n = name_to_ascii(options::NONTRANSITIONAL_TO_ASCII, "faß.de".as_bytes());
    assert_eq!(n.bytes, b"xn--fa-hia.de");
    assert_eq!(name_to_ascii(0, b"a..b").errors, errors::EMPTY_LABEL);
    assert_eq!(name_to_ascii(0, b"").errors, errors::EMPTY_LABEL);
}
