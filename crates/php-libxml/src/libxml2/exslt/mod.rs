// Derived from libexslt (libxslt 1.1.45) exslt.c, date.c, math.c, sets.c and strings.c; libxslt 1.1.45 extensions.c, through libxml-rs 0.1.0-alpha.60 src/exslt/mod.rs.
//   libexslt: Copyright (C) 2001-2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard.  All Rights Reserved. Authors: Charlie Bozeman <cbozeman@HiWAAY.net>, Thomas Broyer <tbroyer@ltgt.net>
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! libexslt: the extension functions and elements of EXSLT, and Saxon's.
//!
//! `exsltRegisterAll` puts every function into a table of the process,
//! under the prefix its module goes by here; a transformation copies the
//! table into its XPath context, each function under its namespace. The two
//! elements, `exsl:document` and `func:result`, go to the table of
//! extension elements.
//!
//! | Prefix | Module | Namespace |
//! |--------|--------|-----------|
//! | `exsl` | [`common`] | `http://exslt.org/common` |
//! | `crypto` | [`crypto`] | `http://exslt.org/crypto` |
//! | `date` | [`dates`] | `http://exslt.org/dates-and-times` |
//! | `dyn` | [`dynamic`] | `http://exslt.org/dynamic` |
//! | `func` | [`functions`] | `http://exslt.org/functions` |
//! | `math` | [`math`] | `http://exslt.org/math` |
//! | `saxon` | [`saxon`] | `http://icl.com/saxon` |
//! | `set` | [`sets`] | `http://exslt.org/sets` |
//! | `str` | [`strings`] | `http://exslt.org/strings` |

use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::collections::HashMap;

use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::types::XPathValue;

pub mod common;
pub mod crypto;
pub mod dates;
pub mod dynamic;
pub mod functions;
pub mod math;
pub mod saxon;
pub mod sets;
mod stack;
pub mod strings;
#[cfg(test)]
mod tests;

/// EXSLT namespace URIs.
pub const EXSLT_NS_COMMON: &str = "http://exslt.org/common";
/// Math module namespace (`math:max`, `math:min`, `math:sin`, ...).
pub const EXSLT_NS_MATH: &str = "http://exslt.org/math";
/// Sets module namespace (`set:difference`, `set:distinct`, ...).
pub const EXSLT_NS_SETS: &str = "http://exslt.org/sets";
/// Strings module namespace (`str:concat`, `str:padding`, ...).
pub const EXSLT_NS_STRINGS: &str = "http://exslt.org/strings";
/// Crypto module namespace (`crypto:md5`, `crypto:rc4_encrypt`, ...).
pub const EXSLT_NS_CRYPTO: &str = "http://exslt.org/crypto";
/// Dynamic module namespace (`dyn:evaluate`, `dyn:map`).
pub const EXSLT_NS_DYNAMIC: &str = "http://exslt.org/dynamic";
/// Functions module namespace (`func:function`, `func:result`, ...).
pub const EXSLT_NS_FUNCTIONS: &str = "http://exslt.org/functions";
/// Dates-and-times module namespace (`date:date`, `date:add`, ...).
pub const EXSLT_NS_DATES: &str = "http://exslt.org/dates-and-times";
/// Saxon extensions namespace (libexslt saxon.c `SAXON_NAMESPACE`).
pub const EXSLT_NS_SAXON: &str = "http://icl.com/saxon";

/// The namespace of the module a registry key's prefix stands for. The
/// registry keys functions by these conventional prefixes, while libexslt
/// registers each function under its module's namespace
/// (xsltRegisterExtModuleFunction), so a stylesheet reaches it through any
/// prefix bound to that namespace and through no other.
pub fn module_uri(prefix: &str) -> Option<&'static str> {
    Some(match prefix {
        "exsl" => EXSLT_NS_COMMON,
        "crypto" => EXSLT_NS_CRYPTO,
        "math" => EXSLT_NS_MATH,
        "set" => EXSLT_NS_SETS,
        "str" => EXSLT_NS_STRINGS,
        "dyn" => EXSLT_NS_DYNAMIC,
        "func" => EXSLT_NS_FUNCTIONS,
        "date" => EXSLT_NS_DATES,
        "saxon" => EXSLT_NS_SAXON,
        _ => return None,
    })
}

/// The XPath function signature used throughout the EXSLT modules.
pub type ExsltFunction = fn(&mut XPathContext, &[XPathValue]) -> Result<XPathValue, String>;

/// A capture-capable EXSLT function (used by `func:function` bodies).
///
/// Stored as a leaked `&'static` reference so entries are `Copy` and the
/// registry can hand out clones. The process-wide registry lives for the
/// lifetime of the program, so leaking is intentional and bounded.
pub type ExsltClosure =
    &'static (dyn Fn(&mut XPathContext, &[XPathValue]) -> Result<XPathValue, String> + Send + Sync);

/// Process-wide EXSLT function registry, keyed by full QName
/// (e.g. `"math:max"`). Populated by `exsltRegisterAll()`.
static REGISTRY: Lazy<Mutex<HashMap<String, ExsltClosure>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// Register a single EXSLT function under its full QName.
pub fn register<F>(name: &str, f: F)
where
    F: Fn(&mut XPathContext, &[XPathValue]) -> Result<XPathValue, String> + Send + Sync + 'static,
{
    // SAFETY: the boxed closure is leaked; it lives for the process lifetime
    // (the registry is never cleared) so the resulting 'static reference is
    // sound.
    let leaked: &'static (dyn Fn(&mut XPathContext, &[XPathValue]) -> Result<XPathValue, String>
                  + Send
                  + Sync) = Box::leak(Box::new(f));
    REGISTRY.lock().insert(name.to_string(), leaked);
}

/// Iterate over all registered EXSLT functions.
pub fn iter_functions() -> Vec<(String, ExsltClosure)> {
    REGISTRY
        .lock()
        .iter()
        .map(|(k, v)| (k.clone(), *v))
        .collect()
}

/// Register every EXSLT module (mirrors upstream `exsltRegisterAll`).
pub fn register_all() {
    common::register_all();
    crypto::register_all();
    math::register_all();
    sets::register_all();
    strings::register_all();
    dynamic::register_all();
    dates::register_all();
    functions::register_all();
    saxon::register_all();
}

/// The C ABI entry point: register all EXSLT modules.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void exsltRegisterAll(void);
/// ```
///
/// Registers every EXSLT function so it becomes available to subsequently
/// created transform contexts. Calling it twice is a no-op (re-registration
/// overwrites identical entries).
pub fn exsltRegisterAll() {
    register_all();
}

// ═══════════════════════════════════════════════════════════════════════════════
// Per-module registration entry points (11.1-X R-000165 closure)
// ═══════════════════════════════════════════════════════════════════════════════
//
// Upstream libexslt exposes one register function per module (exslt.c). The
// candidate's registry is keyed by "prefix:name"; each module's register_all
// populates it. saxon/crypto have no candidate module — their register
// functions are exported no-ops (upstream contracts: void / int 0).
