// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Per-request `ext/pcre` state (`PCRE_G`): the compiled-pattern cache, the
//! `pcre.*` INI settings and `preg_last_error()`.
//!
//! The VM is single-threaded, so the state lives in a thread-local
//! [`Pcre`]. It is only ever borrowed for the duration of a single
//! `php-pcre` call — never across a call back into the VM — so user
//! callbacks may freely re-enter the `preg_*` functions.

use std::cell::{Cell, RefCell};

use php_pcre::{MatchConfig, Pcre, PregError, Regex};
use php_runtime::ZStr;
use php_vm::ext::VmResult;
use php_vm::Vm;

thread_local! {
    static STATE: RefCell<Pcre> = RefCell::new(Pcre::new());
    /// Whether the `pcre.*` INI values must be re-read (set by the
    /// on-modify handlers and at request boundaries).
    static CONFIG_STALE: Cell<bool> = const { Cell::new(true) };
    /// The last interned pattern [`compile`] found in the cache under the C locale,
    /// by its string handle, and what it found: the next use of the same
    /// handle (a literal pattern in a loop, the common case) compares one
    /// word instead of hashing and comparing the pattern's bytes. The memo
    /// holds the handle, so an equal handle has the same bytes. Emptied
    /// with the settings it was found under ([`invalidate_config`]).
    static LAST: RefCell<Option<(ZStr, Regex, MatchConfig)>> = const { RefCell::new(None) };
}

/// [`LAST`]'s regex and config for `pattern`, when it is the handle remembered.
#[inline]
fn last_hit(pattern: &ZStr) -> Option<(Regex, MatchConfig)> {
    LAST.with(|l| match &*l.borrow() {
        Some((p, re, cfg)) if ZStr::ptr_eq(p, pattern) => Some((re.clone(), *cfg)),
        _ => None,
    })
}

/// Whether `s` is known to be valid UTF-8: the string's
/// `IS_STR_VALID_UTF8` flag (`is_known_valid_utf8()`; the start-offset
/// check is php-pcre's).
pub(crate) fn known_valid_utf8(s: &ZStr) -> bool {
    s.is_valid_utf8()
}

/// Records that a `/u` match validated the whole subject
/// (`MatchOutcome::subject_valid_utf8`: no error, offset 0), as
/// `php_pcre_match_impl` adds `IS_STR_VALID_UTF8` to it; interned subjects
/// are left alone (`!ZSTR_IS_INTERNED`).
pub(crate) fn remember_valid_utf8(s: &ZStr) {
    if !s.is_interned() {
        s.mark_valid_utf8();
    }
}

/// The match configuration for `subject`, carrying the UTF-8 validity hint.
pub(crate) fn config_for(subject: &ZStr) -> MatchConfig {
    with(|p| p.config()).with_known_valid_utf8(known_valid_utf8(subject))
}

/// Marks the cached `pcre.*` settings stale (INI on-modify, request
/// start).
pub(crate) fn invalidate_config() {
    CONFIG_STALE.with(|c| c.set(true));
    LAST.with(|l| l.borrow_mut().take());
}

/// Runs `f` with the request's [`Pcre`] state.
pub(crate) fn with<R>(f: impl FnOnce(&mut Pcre) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Whether the `pcre.*` INI values must be re-read before the next call.
pub(crate) fn config_stale() -> bool {
    CONFIG_STALE.with(Cell::get)
}

/// The request's [`Pcre`] cell; `None` once the thread-local is gone.
///
/// Its address leaves `try_with` so that what the callers do with it (a
/// whole `preg_*` call) runs in their own frame: with the call inside the
/// closure, the closure became a function of its own, about 35
/// instructions per call for its frame.
#[inline(always)]
#[allow(clippy::inline_always)] // an address and a state check, in its callers
fn state_cell() -> Option<&'static RefCell<Pcre>> {
    let cell = STATE.try_with(std::ptr::from_ref).ok()?;
    // SAFETY: `try_with` just found the thread-local alive. It is only
    // destroyed when the thread ends, after every call running on it has
    // returned, and a `&RefCell` cannot leave the thread; the callers use
    // the reference within their own call and keep nothing of it.
    Some(unsafe { &*cell })
}

/// Runs `f` with a shared borrow of the request's [`Pcre`]; `None` when it
/// is borrowed for writing (or the thread-local is gone). `f` must not
/// call back into [`with`] or the setters here.
#[inline(always)]
#[allow(clippy::inline_always)] // `f` is a whole `preg_*` call: it runs in its caller's frame
pub(crate) fn try_with_ref<R>(f: impl FnOnce(&Pcre) -> R) -> Option<R> {
    let p = state_cell()?.try_borrow().ok()?;
    Some(f(&p))
}

/// Runs `f` with the request's [`Pcre`] borrowed for writing; `None` when
/// it is borrowed already (or the thread-local is gone). `f` must not call
/// back into [`with`], [`try_with_ref`] or the setters here.
#[inline(always)]
#[allow(clippy::inline_always)] // `f` is a whole `preg_*` call: it runs in its caller's frame
pub(crate) fn try_with_mut<R>(f: impl FnOnce(&mut Pcre) -> R) -> Option<R> {
    let mut p = state_cell()?.try_borrow_mut().ok()?;
    Some(f(&mut p))
}

/// Stores the value `preg_last_error()` returns.
pub(crate) fn set_last_error(e: PregError) {
    with(|p| p.set_last_error(e));
}

/// The current `preg_last_error()` value.
pub(crate) fn last_error() -> PregError {
    with(|p| p.last_error())
}

/// `RSHUTDOWN`: resets the request's state; the compiled patterns stay
/// for the next request, as php-src's `PCRE_G(pcre_cache)` does.
pub(crate) fn reset() {
    with(Pcre::end_request);
    invalidate_config();
}

/// Re-reads the `pcre.*` INI settings when they changed and returns the
/// match configuration to use.
pub(crate) fn sync_config(vm: &Vm) -> MatchConfig {
    if !CONFIG_STALE.with(|c| c.replace(false)) {
        return with(|p| p.config());
    }
    let backtrack = vm.ini_long("pcre.backtrack_limit");
    let recursion = vm.ini_long("pcre.recursion_limit");
    let jit = vm.ini_bool("pcre.jit");
    with(|p| {
        p.set_backtrack_limit(backtrack);
        p.set_recursion_limit(recursion);
        p.set_jit(jit);
        p.config()
    })
}

/// The `LC_CTYPE` locale when it is not the C locale (`BG(ctype_string)`).
///
/// `setlocale()` is implemented over the C library, so the process locale
/// is the source of truth. PHP itself switches `LC_CTYPE` to `C.UTF-8` at
/// startup without recording it, and the character tables of `C.UTF-8`
/// equal those of `C` for single bytes; all three spellings of the C
/// locale therefore mean "no locale-specific tables".
pub(crate) fn ctype_locale() -> Option<Vec<u8>> {
    // SAFETY: `setlocale` with a NULL locale only queries the current
    // setting. The returned pointer is either NULL or a valid C string that
    // stays valid until the next `setlocale` call; we copy it immediately
    // and the VM is single-threaded.
    let ptr = unsafe { libc::setlocale(libc::LC_CTYPE, std::ptr::null()) };
    if ptr.is_null() {
        return None;
    }
    // SAFETY: non-NULL result of `setlocale` is a NUL-terminated string.
    let name = unsafe { std::ffi::CStr::from_ptr(ptr) }.to_bytes();
    if is_c_locale(name) {
        None
    } else {
        Some(name.to_vec())
    }
}

/// Whether `LC_CTYPE` is the C locale, i.e. [`ctype_locale`] is `None`.
/// Cached in `php_support::fmt::locale` and refreshed on every PHP
/// `setlocale()` call and request shutdown so `preg_*` avoids querying
/// `libc::setlocale(LC_CTYPE, NULL)` on every call.
#[inline]
pub(crate) fn ctype_is_c() -> bool {
    php_support::fmt::locale::ctype_is_c()
}

/// Whether `name` names the C locale.
fn is_c_locale(name: &[u8]) -> bool {
    matches!(
        name,
        b"C" | b"POSIX" | b"C.UTF-8" | b"C.utf8" | b"C.UTF8" | b"C.utf-8"
    )
}

/// Whether `pattern` is compiled and in the cache (a pattern that compiles
/// compiles under any ctype locale, which changes only the character
/// tables), with no stale `pcre.*` values, so that a `preg_match()` or
/// `preg_replace()` of it reports nothing: the VM's
/// [`php_vm::ext::PregLeafFn`], which lets the tape call those two without
/// a frame (their handler then compiles as always, under the locale). A
/// first use or a changed setting is left to the framed call, which
/// compiles and warns as before.
pub(crate) fn leaf_cached(pattern: &ZStr) -> bool {
    if CONFIG_STALE.with(Cell::get) {
        return false;
    }
    if last_hit(pattern).is_some() {
        return true;
    }
    // One probe by the hash the pattern string carries (`compile`'s hit),
    // which takes no copy of the compiled pattern.
    STATE
        .try_with(|s| {
            s.try_borrow()
                .is_ok_and(|p| p.is_cached(pattern.as_bytes(), pattern.hash_value()))
        })
        .unwrap_or(false)
}

/// `pcre_get_compiled_regex_cache()`: compiles `pattern` (or fetches it
/// from the cache), emitting PHP's warnings. `Ok(None)` means the pattern
/// is invalid; the warning was emitted and `preg_last_error()` set.
///
/// A hit (the common case) is one lookup by the pattern's hash
/// (`zend_hash_find(&PCRE_G(pcre_cache), regex)`), with nothing allocated.
/// The cache keys by the string hash ([`php_pcre::pattern_hash`]), so the
/// pattern's cached `ZStr::hash_value` is used: an interned literal pattern
/// is never hashed here, a built one once.
pub(crate) fn compile(vm: &mut Vm, pattern: &ZStr) -> VmResult<Option<Regex>> {
    if CONFIG_STALE.with(Cell::get) {
        sync_config(vm);
    }
    if ctype_is_c() {
        if let Some((re, _)) = last_hit(pattern) {
            return Ok(Some(re));
        }
        let bytes = pattern.as_bytes();
        let hash = pattern.hash_value();
        if let Some((re, cfg)) = with(|p| p.cached(bytes, hash).map(|re| (re, p.config()))) {
            // (An interned pattern only, a literal its code holds anyway:
            // a built one kept alive here would show in
            // `memory_get_usage()`.)
            if pattern.is_interned() {
                LAST.with(|l| *l.borrow_mut() = Some((pattern.clone(), re.clone(), cfg)));
            }
            return Ok(Some(re));
        }
        return compile_slow(vm, bytes, None);
    }
    compile_slow(vm, pattern.as_bytes(), ctype_locale())
}

/// [`compile`] paired with the match config for `subject`, avoiding a second
/// TLS borrow of `STATE` on every `preg_match` / `preg_match_all` call.
pub(crate) fn compile_and_config(
    vm: &mut Vm,
    pattern: &ZStr,
    subject: &ZStr,
) -> VmResult<Option<(Regex, MatchConfig)>> {
    if CONFIG_STALE.with(Cell::get) {
        sync_config(vm);
    }
    if ctype_is_c() {
        if let Some((re, cfg)) = last_hit(pattern) {
            return Ok(Some((
                re,
                cfg.with_known_valid_utf8(known_valid_utf8(subject)),
            )));
        }
        let bytes = pattern.as_bytes();
        let hash = pattern.hash_value();
        if let Some((re, cfg)) = with(|p| p.cached(bytes, hash).map(|re| (re, p.config()))) {
            if pattern.is_interned() {
                LAST.with(|l| *l.borrow_mut() = Some((pattern.clone(), re.clone(), cfg)));
            }
            return Ok(Some((
                re,
                cfg.with_known_valid_utf8(known_valid_utf8(subject)),
            )));
        }
        return Ok(compile_slow(vm, bytes, None)?.map(|re| (re, config_for(subject))));
    }
    Ok(compile_slow(vm, pattern.as_bytes(), ctype_locale())?.map(|re| (re, config_for(subject))))
}

/// [`compile`] past a cache hit: compiles (under the locale's key when
/// one is set), emitting the warnings.
#[inline(never)]
fn compile_slow(vm: &mut Vm, pattern: &[u8], locale: Option<Vec<u8>>) -> VmResult<Option<Regex>> {
    // The cache outlives the request (`pemalloc` in php-src): what a
    // compilation keeps is not part of `memory_get_usage()`.
    let (result, warnings) = with(|p| {
        let r = php_memlimit::persistent(|| p.compile_with_locale(pattern, locale.as_deref()));
        (r, p.take_warnings())
    });
    for w in warnings {
        vm.php_warning(&php_runtime::message::text(&w))?;
    }
    match result {
        Ok(re) => Ok(Some(re)),
        Err(e) => {
            vm.php_warning(&php_runtime::message::text(&e.message()))?;
            // A user error handler may have run preg_* in between.
            set_last_error(e.last_error());
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use php_runtime::{KeyOwned, KeyRef, Kind, KindMut, Owned};

    #[test]
    fn c_locale_spellings() {
        assert!(is_c_locale(b"C"));
        assert!(is_c_locale(b"C.UTF-8"));
        assert!(is_c_locale(b"POSIX"));
        assert!(!is_c_locale(b"de_DE.ISO-8859-1"));
    }

    /// The hint is the subject's own `IS_STR_VALID_UTF8` flag: any size,
    /// any number of subjects, shared by every handle, kept across
    /// requests' pcre state, never on interned strings.
    #[test]
    fn valid_utf8_hint_is_the_string_flag() {
        reset();
        let big = ZStr::from(vec![b'a'; 64 * 1024]);
        // (Past 7 bytes: a shorter string is kept in its handle and answers
        // from its bytes.)
        let small = ZStr::from("abcdefghij");
        let same_bytes = ZStr::from("abcdefghij");
        assert!(!known_valid_utf8(&big));
        remember_valid_utf8(&big);
        remember_valid_utf8(&small);
        assert!(known_valid_utf8(&big) && known_valid_utf8(&small));
        assert!(known_valid_utf8(&big.clone()));
        assert!(
            !known_valid_utf8(&same_bytes),
            "a flag, not a content cache"
        );
        assert_eq!(big.refcount(), 1, "no handle is kept");
        // An interned string keeps the flag it was built with.
        let interned = ZStr::intern(b"interned subject");
        let built = known_valid_utf8(&interned);
        remember_valid_utf8(&interned);
        assert_eq!(known_valid_utf8(&interned), built);
        reset();
        assert!(known_valid_utf8(&small));
        // A flagged string loses the flag when it changes in place.
        let mut grown = small;
        grown.append(b"\xff");
        assert!(!known_valid_utf8(&grown));
    }

    #[test]
    fn last_error_round_trip() {
        reset();
        assert_eq!(last_error(), PregError::NoError);
        set_last_error(PregError::BadUtf8);
        assert_eq!(last_error(), PregError::BadUtf8);
        reset();
        assert_eq!(last_error(), PregError::NoError);
    }

    /// The in-place `preg_match()`/`preg_match_all()` declines what it
    /// must leave to the framed call, and otherwise stores what the
    /// framed call would.
    #[test]
    fn match_in_place_declines_or_stores() {
        use php_runtime::{Value, ZArray};
        reset();
        CONFIG_STALE.with(|c| c.set(false));
        let pattern = ZStr::from("/a(b+)c/");
        let subject = ZStr::from("xxabbbcyy");
        let mut slot = Value::UNDEF;
        // Not compiled yet: the framed call compiles it.
        assert!(
            crate::functions::match_in_place(&pattern, &subject, false, 0, 0, &mut slot).is_none()
        );
        assert!(slot.is_undef());
        with(|p| p.compile(b"/a(b+)c/")).unwrap();
        slot = Value::Array(ZArray::from_list_sized(1, [Value::Int(1)]));
        let r = crate::functions::match_in_place(&pattern, &subject, false, 0, 0, &mut slot);
        assert_eq!(r.as_ref().and_then(Value::as_int), Some(1));
        let Kind::Array(m) = slot.kind() else {
            panic!("no array");
        };
        assert_eq!(m.len(), 2);
        assert!(
            matches!(m.get_int(1).map(Value::kind), Some(Kind::Str(s)) if s.as_bytes() == b"bbb")
        );
        let r =
            crate::functions::match_in_place(&pattern, &ZStr::from("zzz"), false, 0, 0, &mut slot);
        assert!(r.as_ref().and_then(Value::as_int) == Some(0), "{r:?}");
        assert!(matches!(slot.kind(), Kind::Array(m) if m.is_empty()));
        let r = crate::functions::match_in_place(&pattern, &subject, true, 0, 0, &mut slot);
        assert_eq!(r.as_ref().and_then(Value::as_int), Some(1));
        let Kind::Array(m) = slot.kind() else {
            panic!("no array");
        };
        assert!(matches!(m.get_int(1).map(Value::kind), Some(Kind::Array(g)) if g.len() == 1));
        reset();
    }

    /// Named groups: the name key comes just before its numeric key; the
    /// replace and split hooks answer a compiled pattern and nothing else.
    #[test]
    fn in_place_named_replace_split() {
        use php_runtime::Value;
        reset();
        CONFIG_STALE.with(|c| c.set(false));
        let pattern = ZStr::from("/(?<x>a)(b)/");
        let subject = ZStr::from("zab");
        with(|p| p.compile(b"/(?<x>a)(b)/")).unwrap();
        let mut slot = Value::UNDEF;
        let r = crate::functions::match_in_place(&pattern, &subject, false, 0, 0, &mut slot);
        assert_eq!(r.as_ref().and_then(Value::as_int), Some(1));
        let Kind::Array(m) = slot.kind() else {
            panic!("no array");
        };
        assert_eq!(m.len(), 4);
        assert!(
            matches!(m.get_str("x").map(Value::kind), Some(Kind::Str(s)) if s.as_bytes() == b"a")
        );

        let comma = ZStr::from("/,+/");
        let (a, b) = (ZStr::from("a,,b"), ZStr::from("-"));
        assert!(crate::functions::replace_in_place(&comma, &b, &a, -1).is_none());
        assert!(crate::functions::split_in_place(&comma, &a, -1, 0).is_none());
        with(|p| p.compile(b"/,+/")).unwrap();
        let r = crate::functions::replace_in_place(&comma, &b, &a, -1);
        assert!(matches!(r.map(Value::into_owned), Some(Owned::Str(s)) if s.as_bytes() == b"a-b"));
        let r = crate::functions::split_in_place(&comma, &a, -1, 0);
        assert!(matches!(r.map(Value::into_owned), Some(Owned::Array(l)) if l.len() == 2));
        reset();
    }
}
