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
use std::ops::{Deref, DerefMut};

use php_pcre::{MatchConfig, Pcre, PregError, Regex};
use php_runtime::ZStr;
use php_vm::ext::VmResult;
use php_vm::Vm;

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::new());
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

/// The places of [`State::handles`]. A page of an application searches with
/// 100 to 200 patterns.
const HANDLES: usize = 256;

/// The request's [`Pcre`] and the patterns found in it by their handles.
pub(crate) struct State {
    pcre: Pcre,
    /// The literal patterns of the request ([`ZStr::is_permanent`]: their
    /// word stands for them) and what they compiled to, each at the place
    /// its word gives, the last one to come there. A search with one reads
    /// neither its bytes nor its hash nor the cache's table. What it holds
    /// counts as in use in the cache, which so keeps it: the entry here is
    /// never the last holder. Emptied between requests, as a restart of
    /// opcache gives the places of its strings to others there.
    handles: [Option<(ZStr, Regex)>; HANDLES],
}

impl Deref for State {
    type Target = Pcre;

    #[inline]
    fn deref(&self) -> &Pcre {
        &self.pcre
    }
}

impl DerefMut for State {
    #[inline]
    fn deref_mut(&mut self) -> &mut Pcre {
        &mut self.pcre
    }
}

impl State {
    fn new() -> State {
        State {
            pcre: Pcre::new(),
            handles: [const { None }; HANDLES],
        }
    }

    /// The place of `pattern` in [`Self::handles`].
    #[inline]
    #[allow(clippy::cast_possible_truncation)] // eight bits
    fn place(pattern: &ZStr) -> usize {
        const { assert!(HANDLES == 1 << 8) };
        let word = pattern.identity().0 as u64;
        (word.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 56) as usize
    }

    /// Empties [`Self::handles`].
    fn forget_handles(&mut self) {
        self.handles.fill_with(|| None);
    }

    /// Whether `pattern` is at its place in [`Self::handles`].
    #[inline]
    fn knows(&self, pattern: &ZStr) -> bool {
        matches!(&self.handles[Self::place(pattern)], Some((p, _)) if ZStr::ptr_eq(p, pattern))
    }

    /// The compiled form of `pattern` when it is in the cache under the C
    /// locale ([`Pcre::cached_ref`]).
    #[inline(always)]
    #[allow(clippy::inline_always)] // a compare on the way of every search
    pub(crate) fn regex_of(&mut self, pattern: &ZStr) -> Option<&Regex> {
        if !self.knows(pattern) {
            if !pattern.is_permanent() {
                return self
                    .pcre
                    .cached_ref(pattern.as_bytes(), pattern.hash_value());
            }
            self.learn(pattern)?;
        }
        self.handles[Self::place(pattern)]
            .as_ref()
            .map(|(_, re)| re)
    }

    /// Puts a permanent `pattern` that is in the cache at its place.
    #[cold]
    #[inline(never)]
    fn learn(&mut self, pattern: &ZStr) -> Option<()> {
        let re = self.pcre.cached(pattern.as_bytes(), pattern.hash_value())?;
        self.handles[Self::place(pattern)] = Some((pattern.clone(), re));
        Some(())
    }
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
/// start and end) and forgets the handles of patterns.
pub(crate) fn invalidate_config() {
    CONFIG_STALE.with(|c| c.set(true));
    LAST.with(|l| l.borrow_mut().take());
    STATE.with(|s| s.borrow_mut().forget_handles());
}

/// Runs `f` with the request's [`Pcre`] state.
pub(crate) fn with<R>(f: impl FnOnce(&mut Pcre) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut().pcre))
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
fn state_cell() -> Option<&'static RefCell<State>> {
    let cell = STATE.try_with(std::ptr::from_ref).ok()?;
    // SAFETY: `try_with` just found the thread-local alive. It is only
    // destroyed when the thread ends, after every call running on it has
    // returned, and a `&RefCell` cannot leave the thread; the callers use
    // the reference within their own call and keep nothing of it.
    Some(unsafe { &*cell })
}

/// Runs `f` with the request's [`Pcre`] borrowed for writing; `None` when
/// it is borrowed already (or the thread-local is gone). `f` must not call
/// back into [`with`] or the setters here.
#[inline(always)]
#[allow(clippy::inline_always)] // `f` is a whole `preg_*` call: it runs in its caller's frame
pub(crate) fn try_with_mut<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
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
    with(|p| {
        p.set_backtrack_limit(backtrack);
        p.set_recursion_limit(recursion);
        p.config()
    })
}

/// The `LC_CTYPE` locale when it is not the C locale (`BG(ctype_string)`),
/// as the last `setlocale()` left it.
pub(crate) fn ctype_locale() -> Option<Vec<u8>> {
    php_support::fmt::locale::ctype_name()
}

/// Whether `LC_CTYPE` is the C locale, i.e. [`ctype_locale`] is `None`.
/// Cached in `php_support::fmt::locale` and refreshed on every PHP
/// `setlocale()` call and request shutdown so `preg_*` avoids querying
/// the C library on every call.
#[inline]
pub(crate) fn ctype_is_c() -> bool {
    php_support::fmt::locale::ctype_is_c()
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
    // The handle of a literal seen before, or one probe by the hash the
    // pattern string carries (`compile`'s hit), which take no copy of the
    // compiled pattern.
    STATE
        .try_with(|s| {
            s.try_borrow().is_ok_and(|p| {
                p.knows(pattern) || p.is_cached(pattern.as_bytes(), pattern.hash_value())
            })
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
    compile_slow(vm, pattern.as_bytes(), ctype_locale().as_deref())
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
    Ok(
        compile_slow(vm, pattern.as_bytes(), ctype_locale().as_deref())?
            .map(|re| (re, config_for(subject))),
    )
}

/// [`compile`] past a cache hit: compiles (under the locale's key when
/// one is set), emitting the warnings.
#[inline(never)]
fn compile_slow(vm: &mut Vm, pattern: &[u8], locale: Option<&[u8]>) -> VmResult<Option<Regex>> {
    // The cache outlives the request (`pemalloc` in php-src): what a
    // compilation keeps is not part of `memory_get_usage()`.
    let (result, warnings) = with(|p| {
        let r = php_memlimit::persistent(|| p.compile_with_locale(pattern, locale));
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

    /// A permanent pattern is found by its handle until the request ends,
    /// also after another one took its place, and stays in the cache; a
    /// counted one is never kept.
    #[test]
    fn patterns_are_found_by_their_handles() {
        reset();
        CONFIG_STALE.with(|c| c.set(false));
        let (first, counted) = (
            ZStr::intern_permanent(b"/handle (a+)/"),
            ZStr::from("/handle (b+)/"),
        );
        for pattern in [&first, &counted] {
            assert!(!leaf_cached(pattern));
            assert!(try_with_mut(|p| p.regex_of(pattern).is_none()).unwrap());
            with(|p| p.compile(pattern.as_bytes())).unwrap();
            assert!(leaf_cached(pattern));
        }
        let of = |pattern: &ZStr| try_with_mut(|p| p.regex_of(pattern).cloned()).unwrap();
        let cached = |pattern: &ZStr| with(|p| p.cached(pattern.as_bytes(), pattern.hash_value()));
        for _ in 0..2 {
            for pattern in [&first, &counted] {
                let (found, there) = (of(pattern).unwrap(), cached(pattern).unwrap());
                assert!(Regex::ptr_eq(&found, &there));
            }
        }
        assert!(try_with_mut(|p| p.knows(&first) && !p.knows(&counted)).unwrap());
        assert_eq!(counted.refcount(), 1, "no handle is kept");
        // Enough other patterns to take every place, and to clean the cache.
        let others: Vec<ZStr> = (0..5000)
            .map(|i| ZStr::intern_permanent(format!("/handle {i}/").as_bytes()))
            .collect();
        for pattern in &others {
            with(|p| p.compile(pattern.as_bytes())).unwrap();
            assert!(Regex::ptr_eq(
                &of(pattern).unwrap(),
                &cached(pattern).unwrap()
            ));
        }
        assert!(try_with_mut(|p| !p.knows(&first)).unwrap());
        for pattern in &others {
            // One that the cache dropped is not found, any other is its own.
            match (of(pattern), cached(pattern)) {
                (Some(found), Some(there)) => assert!(Regex::ptr_eq(&found, &there)),
                (found, there) => assert!(found.is_none() && there.is_none()),
            }
        }
        reset();
        assert!(try_with_mut(|p| p.handles.iter().all(Option::is_none)).unwrap());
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
        let found = crate::functions::match_in_place(&pattern, &subject, false, 0, 0, &mut slot);
        assert_eq!(found.as_ref().and_then(Value::as_int), Some(1));
        let Kind::Array(m) = slot.kind() else {
            panic!("no array");
        };
        assert_eq!(m.len(), 4);
        assert!(
            matches!(m.get_str("x").map(Value::kind), Some(Kind::Str(s)) if s.as_bytes() == b"a")
        );

        let comma = ZStr::from("/,+/");
        let (list, dash) = (ZStr::from("a,,b"), ZStr::from("-"));
        assert!(crate::functions::replace_in_place(&comma, &dash, &list, -1).is_none());
        assert!(crate::functions::split_in_place(&comma, &list, -1, 0).is_none());
        with(|p| p.compile(b"/,+/")).unwrap();
        let replaced = crate::functions::replace_in_place(&comma, &dash, &list, -1);
        assert!(
            matches!(replaced.map(Value::into_owned), Some(Owned::Str(s)) if s.as_bytes() == b"a-b")
        );
        let pieces = crate::functions::split_in_place(&comma, &list, -1, 0);
        assert!(matches!(pieces.map(Value::into_owned), Some(Owned::Array(l)) if l.len() == 2));
        reset();
    }
}
