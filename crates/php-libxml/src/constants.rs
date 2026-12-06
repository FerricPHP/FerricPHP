// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The `LIBXML_*` constants registered by `ext/libxml` (values from the
//! linked libxml2 headers).

use crate::ffi;

/// `LIBXML_VERSION`: the version of the libxml2 headers the build found
/// (`pkg-config`), else the one loaded (`xmlParserVersion`), as a number
/// (`21502` for 2.15.2).
#[must_use]
pub fn libxml_version() -> i64 {
    match option_env!("PHP_LIBXML_DOTTED_VERSION") {
        Some(dotted) => version_number(dotted),
        None => crate::raw::loaded_version().trim().parse().unwrap_or(0),
    }
}

/// `LIBXML_DOTTED_VERSION` (`"2.15.2"`).
#[must_use]
pub fn libxml_dotted_version() -> String {
    let v = libxml_version();
    format!("{}.{}.{}", v / 10000, v / 100 % 100, v % 100)
}

/// `"2.15.2"` as `LIBXML_VERSION` writes it: `21502`.
fn version_number(dotted: &str) -> i64 {
    let mut parts = dotted
        .split('.')
        .map(|p| p.trim().parse::<i64>().unwrap_or(0));
    let mut next = || parts.next().unwrap_or(0);
    let (major, minor, patch) = (next(), next(), next());
    major * 10000 + minor * 100 + patch
}

/// `LIBXML_RECOVER`.
pub const LIBXML_RECOVER: i32 = ffi::XML_PARSE_RECOVER;
/// `LIBXML_NOENT`.
pub const LIBXML_NOENT: i32 = ffi::XML_PARSE_NOENT;
/// `LIBXML_DTDLOAD`.
pub const LIBXML_DTDLOAD: i32 = ffi::XML_PARSE_DTDLOAD;
/// `LIBXML_DTDATTR`.
pub const LIBXML_DTDATTR: i32 = ffi::XML_PARSE_DTDATTR;
/// `LIBXML_DTDVALID`.
pub const LIBXML_DTDVALID: i32 = ffi::XML_PARSE_DTDVALID;
/// `LIBXML_NOERROR`.
pub const LIBXML_NOERROR: i32 = ffi::XML_PARSE_NOERROR;
/// `LIBXML_NOWARNING`.
pub const LIBXML_NOWARNING: i32 = ffi::XML_PARSE_NOWARNING;
/// `LIBXML_NOBLANKS`.
pub const LIBXML_NOBLANKS: i32 = ffi::XML_PARSE_NOBLANKS;
/// `LIBXML_XINCLUDE`.
pub const LIBXML_XINCLUDE: i32 = ffi::XML_PARSE_XINCLUDE;
/// `LIBXML_NSCLEAN`.
pub const LIBXML_NSCLEAN: i32 = ffi::XML_PARSE_NSCLEAN;
/// `LIBXML_NOCDATA`.
pub const LIBXML_NOCDATA: i32 = ffi::XML_PARSE_NOCDATA;
/// `LIBXML_NONET`.
pub const LIBXML_NONET: i32 = ffi::XML_PARSE_NONET;
/// `LIBXML_PEDANTIC`.
pub const LIBXML_PEDANTIC: i32 = ffi::XML_PARSE_PEDANTIC;
/// `LIBXML_COMPACT`.
pub const LIBXML_COMPACT: i32 = ffi::XML_PARSE_COMPACT;
/// `LIBXML_NOXMLDECL` (`XML_SAVE_NO_DECL`).
pub const LIBXML_NOXMLDECL: i32 = ffi::XML_SAVE_NO_DECL;
/// `LIBXML_PARSEHUGE`.
pub const LIBXML_PARSEHUGE: i32 = ffi::XML_PARSE_HUGE;
/// `LIBXML_BIGLINES`.
pub const LIBXML_BIGLINES: i32 = ffi::XML_PARSE_BIG_LINES;
/// `LIBXML_NOEMPTYTAG` (`LIBXML_SAVE_NOEMPTYTAG`, `1 << 2`).
pub const LIBXML_NOEMPTYTAG: i32 = 1 << 2;
/// `LIBXML_SCHEMA_CREATE`.
pub const LIBXML_SCHEMA_CREATE: i32 = ffi::XML_SCHEMA_VAL_VC_I_CREATE;
/// `LIBXML_HTML_NOIMPLIED`.
pub const LIBXML_HTML_NOIMPLIED: i32 = ffi::HTML_PARSE_NOIMPLIED;
/// `LIBXML_HTML_NODEFDTD`.
pub const LIBXML_HTML_NODEFDTD: i32 = ffi::HTML_PARSE_NODEFDTD;
/// `LIBXML_ERR_NONE`.
pub const LIBXML_ERR_NONE: i32 = ffi::XML_ERR_NONE;
/// `LIBXML_ERR_WARNING`.
pub const LIBXML_ERR_WARNING: i32 = ffi::XML_ERR_WARNING;
/// `LIBXML_ERR_ERROR`.
pub const LIBXML_ERR_ERROR: i32 = ffi::XML_ERR_ERROR;
/// `LIBXML_ERR_FATAL`.
pub const LIBXML_ERR_FATAL: i32 = ffi::XML_ERR_FATAL;

/// A constant value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConstValue {
    /// An `int` constant.
    Int(i64),
    /// A `string` constant.
    Str(String),
}

/// All `LIBXML_*` constants in registration order (`LIBXML_NO_XXE` only
/// exists with libxml2 >= 2.13 and is therefore absent).
pub fn all() -> Vec<(&'static str, ConstValue)> {
    let ints: [(&'static str, i32); 24] = [
        ("LIBXML_RECOVER", LIBXML_RECOVER),
        ("LIBXML_NOENT", LIBXML_NOENT),
        ("LIBXML_DTDLOAD", LIBXML_DTDLOAD),
        ("LIBXML_DTDATTR", LIBXML_DTDATTR),
        ("LIBXML_DTDVALID", LIBXML_DTDVALID),
        ("LIBXML_NOERROR", LIBXML_NOERROR),
        ("LIBXML_NOWARNING", LIBXML_NOWARNING),
        ("LIBXML_NOBLANKS", LIBXML_NOBLANKS),
        ("LIBXML_XINCLUDE", LIBXML_XINCLUDE),
        ("LIBXML_NSCLEAN", LIBXML_NSCLEAN),
        ("LIBXML_NOCDATA", LIBXML_NOCDATA),
        ("LIBXML_NONET", LIBXML_NONET),
        ("LIBXML_PEDANTIC", LIBXML_PEDANTIC),
        ("LIBXML_COMPACT", LIBXML_COMPACT),
        ("LIBXML_NOXMLDECL", LIBXML_NOXMLDECL),
        ("LIBXML_PARSEHUGE", LIBXML_PARSEHUGE),
        ("LIBXML_BIGLINES", LIBXML_BIGLINES),
        ("LIBXML_NOEMPTYTAG", LIBXML_NOEMPTYTAG),
        ("LIBXML_SCHEMA_CREATE", LIBXML_SCHEMA_CREATE),
        ("LIBXML_HTML_NOIMPLIED", LIBXML_HTML_NOIMPLIED),
        ("LIBXML_HTML_NODEFDTD", LIBXML_HTML_NODEFDTD),
        ("LIBXML_ERR_NONE", LIBXML_ERR_NONE),
        ("LIBXML_ERR_WARNING", LIBXML_ERR_WARNING),
        ("LIBXML_ERR_ERROR", LIBXML_ERR_ERROR),
    ];
    let mut out = vec![
        ("LIBXML_VERSION", ConstValue::Int(libxml_version())),
        (
            "LIBXML_DOTTED_VERSION",
            ConstValue::Str(libxml_dotted_version()),
        ),
        (
            "LIBXML_LOADED_VERSION",
            ConstValue::Str(crate::raw::loaded_version()),
        ),
    ];
    out.extend(
        ints.iter()
            .map(|&(n, v)| (n, ConstValue::Int(i64::from(v)))),
    );
    out.push((
        "LIBXML_ERR_FATAL",
        ConstValue::Int(i64::from(LIBXML_ERR_FATAL)),
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_match_php() {
        // Values as printed by PHP 8 built against libxml2 2.9.14.
        assert_eq!(LIBXML_NOENT, 2);
        assert_eq!(LIBXML_PARSEHUGE, 524_288);
        assert_eq!(LIBXML_BIGLINES, 4_194_304);
        assert_eq!(LIBXML_NOXMLDECL, 2);
        assert_eq!(LIBXML_HTML_NOIMPLIED, 8192);
        assert_eq!(LIBXML_HTML_NODEFDTD, 4);
        assert_eq!(LIBXML_NOEMPTYTAG, 4);
        let all = all();
        assert_eq!(all.len(), 28);
        assert_eq!(all[2].0, "LIBXML_LOADED_VERSION");
        // Built and run against the same libxml2.
        assert_eq!(
            all[2].1,
            ConstValue::Str(libxml_version().to_string()),
            "LIBXML_VERSION and LIBXML_LOADED_VERSION disagree"
        );
    }

    #[test]
    fn versions_are_written_as_php_writes_them() {
        // `LIBXML_VERSION` / `LIBXML_DOTTED_VERSION` of PHP 8.5 built
        // against libxml2 2.9.14 and 2.15.2.
        assert_eq!(version_number("2.9.14"), 20914);
        assert_eq!(version_number("2.15.2"), 21502);
        let v = libxml_version();
        assert_eq!(version_number(&libxml_dotted_version()), v);
    }
}
