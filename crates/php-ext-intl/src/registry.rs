// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Registration of the stub tables ([`crate::stubs`]) with the VM: every
//! class with its constants, properties and methods, the enums and the
//! procedural functions, each bound to the handler registered under its
//! key (`"Class::method"` or the function name).

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use php_intl::constants::{self, ConstValue};
use php_runtime::{Value, ZStr};
use php_vm::ext::{acc, class_flags, ClassBuilder, ClassHooks, ModuleBuilder, NativeFn};

use crate::core;

/// A multiplicative hasher for the handler keys (short static strings; the
/// table is built and read once per startup, so `SipHash`'s start-up and
/// per-key cost is the larger part of it).
#[derive(Default)]
pub(crate) struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
}

/// The handlers by stub key (`"Class::method"` or the function name).
pub(crate) type Handlers = HashMap<&'static str, NativeFn, BuildHasherDefault<KeyHasher>>;

/// The kind of a stub declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClassKind {
    /// `class`
    Class,
    /// `interface`
    Interface,
    /// `enum`
    Enum,
}

/// A declared property.
#[derive(Debug)]
pub(crate) struct PropStub {
    pub name: &'static str,
    pub ty: &'static str,
    pub visibility: &'static str,
    pub readonly: bool,
}

/// A declared method.
#[derive(Debug)]
pub(crate) struct MethodStub {
    pub sig: &'static str,
    pub key: &'static str,
    pub visibility: &'static str,
    pub is_static: bool,
    pub is_final: bool,
    pub is_abstract: bool,
    /// `#[\Deprecated]` (not applied: the class builder cannot mark
    /// methods deprecated yet).
    #[allow(dead_code)]
    pub deprecated: Option<(&'static str, &'static str)>,
}

/// A declared class, interface or enum.
#[derive(Debug)]
pub(crate) struct ClassStub {
    pub name: &'static str,
    pub kind: ClassKind,
    pub parent: Option<&'static str>,
    pub interfaces: &'static [&'static str],
    pub is_final: bool,
    pub is_abstract: bool,
    pub not_serializable: bool,
    pub cases: &'static [&'static str],
    pub props: &'static [PropStub],
    pub methods: &'static [MethodStub],
}

/// A procedural function.
#[derive(Debug)]
pub(crate) struct FuncStub {
    pub sig: &'static str,
    pub key: &'static str,
    pub deprecated: Option<(&'static str, &'static str)>,
}

/// Per-class options supplied by the class modules.
#[derive(Default)]
pub(crate) struct ClassOpts {
    /// Object handlers (the `create` hook defaults to [`core::create`]).
    pub hooks: ClassHooks,
    /// Extra class flags (`NO_CLONE`, ...).
    pub flags: u32,
}

/// Converts a generated constant.
pub(crate) fn const_value(v: ConstValue) -> Value {
    match v {
        ConstValue::Int(i) => Value::Int(i),
        ConstValue::Float(f) => Value::Float(f),
        ConstValue::Str(s) => Value::Str(ZStr::from(s)),
        ConstValue::Null => Value::Null,
    }
}

fn visibility(v: &str) -> u32 {
    match v {
        "private" => acc::PRIVATE,
        "protected" => acc::PROTECTED,
        _ => acc::PUBLIC,
    }
}

/// Signature overrides: PHP checks these arities itself (with its own
/// messages), so the VM must accept any number of arguments.
fn sig_override(key: &str, sig: &'static str) -> &'static str {
    match key {
        "IntlGregorianCalendar::__construct" => {
            "__construct($timezoneOrYear = UNKNOWN, $localeOrMonth = UNKNOWN, $day = UNKNOWN, $hour = UNKNOWN, $minute = UNKNOWN, $second = UNKNOWN, ...$__extra)"
        }
        "intlgregcal_create_instance" => {
            "intlgregcal_create_instance($timezoneOrYear = UNKNOWN, $localeOrMonth = UNKNOWN, $day = UNKNOWN, $hour = UNKNOWN, $minute = UNKNOWN, $second = UNKNOWN, ...$__extra): ?IntlGregorianCalendar"
        }
        // The "more than 2 arguments" deprecation precedes the arity check.
        "intlcal_set" if sig.starts_with("set(") => {
            "set(int $year, int $month, int $dayOfMonth = UNKNOWN, int $hour = UNKNOWN, int $minute = UNKNOWN, int $second = UNKNOWN, ...$__extra): true"
        }
        // Reset the intl error before parsing their arguments
        // (`PHP_INTL_FUNCTION_WITH_ERROR_RESET`, `msgfmt_ctor`), so the
        // handlers parse them (`core::zpp_*`) and the VM must not.
        "Locale::acceptFromHttp" => match sig.split('(').next() {
            Some("acceptFromHttp") => {
                "acceptFromHttp(@unchecked string $header, @unchecked ?array $availableLocales = null): string|false"
            }
            Some("locale_accept_from_http") => {
                "locale_accept_from_http(@unchecked string $header, @unchecked ?array $availableLocales = null): string|false"
            }
            _ => sig,
        },
        "MessageFormatter::__construct" => {
            "__construct(@unchecked string $locale, @unchecked string $pattern)"
        }
        "MessageFormatter::create" => match sig.split('(').next() {
            Some("create") => {
                "create(@unchecked string $locale, @unchecked string $pattern): ?MessageFormatter"
            }
            Some("msgfmt_create") => {
                "msgfmt_create(@unchecked string $locale, @unchecked string $pattern): ?MessageFormatter"
            }
            _ => sig,
        },
        _ => sig,
    }
}

/// Whether php-src compiles the stub entry with handler key `key` for the ICU
/// this build links (the `#if U_ICU_VERSION_MAJOR_NUM …` lines of the stub
/// files); an entry it leaves out is not registered.
/// The stub keys of the functions and methods that reset the intl error
/// before parsing their arguments, so also when parsing fails: master's
/// `PHP_INTL_FUNCTION_WITH_ERROR_RESET` functions, and those that call
/// `intl_error_reset()` ahead of `zend_parse_parameters` themselves or in
/// a helper (`_breakiter_factory`, `collator_ctor`, `datefmt_ctor`,
/// `dtpg_ctor`, `dtpg_get_skeleton`, `get_icu_value_src_php`,
/// `get_icu_disp_value_src_php`, `get_icu_disp_keyword_value_src_php`,
/// `msgfmt_ctor`, `resourcebundle_ctor`, `php_intl_idn_handoff`,
/// `_php_intlgregcal_constructor_body`). A function and the method it is an
/// alias of share a key.
const RESET_BEFORE_ARGS: &[&str] = &[
    "Collator::__construct",
    "Collator::create",
    "IntlBreakIterator::createCharacterInstance",
    "IntlBreakIterator::createCodePointInstance",
    "IntlBreakIterator::createLineInstance",
    "IntlBreakIterator::createSentenceInstance",
    "IntlBreakIterator::createTitleInstance",
    "IntlBreakIterator::createWordInstance",
    "IntlCalendar::createInstance",
    "IntlCalendar::fromDateTime",
    "IntlCalendar::getAvailableLocales",
    "IntlCalendar::getKeywordValuesForLocale",
    "IntlCalendar::getNow",
    "IntlDateFormatter::__construct",
    "IntlDateFormatter::create",
    "IntlDateFormatter::formatObject",
    "IntlDatePatternGenerator::__construct",
    "IntlDatePatternGenerator::create",
    "IntlDatePatternGenerator::getBaseSkeleton",
    "IntlDatePatternGenerator::getSkeleton",
    "IntlGregorianCalendar::__construct",
    "IntlGregorianCalendar::createFromDate",
    "IntlGregorianCalendar::createFromDateTime",
    "IntlListFormatter::__construct",
    "IntlTimeZone::countEquivalentIDs",
    "IntlTimeZone::createDefault",
    "IntlTimeZone::createEnumeration",
    "IntlTimeZone::createTimeZone",
    "IntlTimeZone::createTimeZoneIDEnumeration",
    "IntlTimeZone::fromDateTimeZone",
    "IntlTimeZone::getCanonicalID",
    "IntlTimeZone::getEquivalentID",
    "IntlTimeZone::getGMT",
    "IntlTimeZone::getIanaID",
    "IntlTimeZone::getRegion",
    "IntlTimeZone::getTZDataVersion",
    "IntlTimeZone::getUnknown",
    "Locale::acceptFromHttp",
    "Locale::canonicalize",
    "Locale::composeLocale",
    "Locale::filterMatches",
    "Locale::getAllVariants",
    "Locale::getDefault",
    "Locale::getDisplayKeyword",
    "Locale::getDisplayKeywordValue",
    "Locale::getDisplayLanguage",
    "Locale::getDisplayName",
    "Locale::getDisplayRegion",
    "Locale::getDisplayScript",
    "Locale::getDisplayVariant",
    "Locale::getISO3Country",
    "Locale::getISO3Language",
    "Locale::getISOCountries",
    "Locale::getISOLanguages",
    "Locale::getKeywords",
    "Locale::getPrimaryLanguage",
    "Locale::getRegion",
    "Locale::getScript",
    "Locale::isRightToLeft",
    "Locale::lookup",
    "Locale::parseLocale",
    "Locale::setDefault",
    "MessageFormatter::__construct",
    "MessageFormatter::create",
    "MessageFormatter::formatMessage",
    "MessageFormatter::parseMessage",
    "Normalizer::getRawDecomposition",
    "Normalizer::isNormalized",
    "Normalizer::normalize",
    "ResourceBundle::__construct",
    "ResourceBundle::create",
    "ResourceBundle::getLocales",
    "Transliterator::listIDs",
    "UConverter::__construct",
    "grapheme_extract",
    "grapheme_str_split",
    "grapheme_stripos",
    "grapheme_stristr",
    "grapheme_strlen",
    "grapheme_strpos",
    "grapheme_strripos",
    "grapheme_strrpos",
    "grapheme_strstr",
    "grapheme_substr",
    "idn_to_ascii",
    "idn_to_utf8",
    "intlgregcal_create_instance",
];

/// The [`php_vm::ext::BeforeArgsFn`] of [`RESET_BEFORE_ARGS`]:
/// `intl_error_reset(NULL)`.
fn reset_before_args(_: &mut php_vm::Vm) {
    core::reset_global();
}

fn resets_before_args(key: &str) -> bool {
    RESET_BEFORE_ARGS.binary_search(&key).is_ok()
}

fn available(key: &str) -> bool {
    crate::stubs::MIN_ICU
        .iter()
        .find(|(k, _)| *k == key)
        .is_none_or(|(_, major)| php_intl::common::ICU_MAJOR >= *major)
}

/// A class's flags: `extra` plus what its stub declares.
fn stub_flags(c: &ClassStub, extra: u32) -> u32 {
    let mut fl = extra;
    if c.is_final {
        fl |= class_flags::FINAL;
    }
    if c.is_abstract {
        fl |= class_flags::ABSTRACT;
    }
    if c.kind == ClassKind::Interface {
        fl |= class_flags::INTERFACE;
    }
    if c.not_serializable {
        fl |= class_flags::NOT_SERIALIZABLE;
    }
    fl
}

/// Registers everything.
pub(crate) fn register(
    m: &mut ModuleBuilder<'_>,
    handlers: &Handlers,
    opts: &mut dyn FnMut(&str) -> ClassOpts,
) {
    let deprecated = |class: Option<&str>, name: &str| {
        crate::stubs::DEPRECATED_CONSTANTS
            .iter()
            .find(|d| d.0 == class && d.1 == name)
            .map(|d| (d.2, d.3))
    };
    for (name, v) in constants::GLOBAL {
        match deprecated(None, name) {
            Some((since, msg)) => m.constant_deprecated(name, const_value(*v), since, msg),
            None => m.constant(name, const_value(*v)),
        };
    }
    for c in crate::stubs::CLASSES {
        if c.kind == ClassKind::Enum {
            let mut b = ClassBuilder::new(c.name).unit_enum();
            for case in c.cases {
                b = b.case(case, None);
            }
            b.register(m.vm());
            continue;
        }
        let o = opts(c.name);
        let mut b = ClassBuilder::new(c.name);
        if let Some(p) = c.parent {
            b = b.extends(m.vm(), p);
        }
        if !c.interfaces.is_empty() {
            b = b.implements(m.vm(), c.interfaces);
        }
        b = b.flags(stub_flags(c, o.flags));
        if let Some(cs) = constants::class_constants(c.name) {
            for (n, v) in cs {
                b = match deprecated(Some(c.name), n) {
                    Some((since, msg)) => b.deprecated_constant(n, const_value(*v), since, msg),
                    None => b.constant(n, const_value(*v)),
                };
            }
        }
        for p in c.props {
            let mut f = visibility(p.visibility);
            if p.readonly {
                f |= acc::READONLY;
            }
            b = b.prop(p.name, f, Some(p.ty), None);
        }
        for mt in c.methods.iter().filter(|mt| available(mt.key)) {
            let mut f = visibility(mt.visibility);
            if mt.is_static {
                f |= acc::STATIC;
            }
            if mt.is_final {
                f |= acc::FINAL;
            }
            if mt.is_abstract || c.kind == ClassKind::Interface {
                b = b.abstract_method(mt.sig, f);
                continue;
            }
            let h = handlers
                .get(mt.key)
                .copied()
                .unwrap_or(core::not_implemented as NativeFn);
            b = b.method(sig_override(mt.key, mt.sig), f, h);
            if resets_before_args(mt.key) {
                b = b.before_args(reset_before_args);
            }
        }
        if c.kind == ClassKind::Class && c.name != "IntlException" {
            let mut hooks = o.hooks;
            if hooks.create.is_none() {
                hooks.create = Some(core::create);
            }
            b = b.hooks(hooks);
        }
        b.register(m.vm());
    }
    for f in crate::stubs::FUNCTIONS.iter().filter(|f| available(f.key)) {
        let h = handlers
            .get(f.key)
            .copied()
            .unwrap_or(core::not_implemented as NativeFn);
        m.function_static(sig_override(f.key, f.sig), h);
        if resets_before_args(f.key) {
            m.before_args(reset_before_args);
        }
        if let Some((since, msg)) = f.deprecated {
            m.deprecated(since, msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RESET_BEFORE_ARGS;

    #[test]
    fn reset_before_args_keys_are_sorted_stub_keys() {
        assert!(RESET_BEFORE_ARGS.windows(2).all(|w| w[0] < w[1]));
        for k in RESET_BEFORE_ARGS {
            let known = crate::stubs::FUNCTIONS.iter().any(|f| f.key == *k)
                || crate::stubs::CLASSES
                    .iter()
                    .any(|c| c.methods.iter().any(|m| m.key == *k));
            assert!(known, "{k} is not a stub key");
        }
    }
}
