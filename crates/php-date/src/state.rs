// Derived from php-src ext/date/php_date.c. Similarity metric to original: 0%
//   Copyright © The PHP Group and Contributors. Authors: Derick Rethans <derick@derickrethans.nl>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The request state of the default timezone (`DATEG(timezone)` and
//! `guess_timezone()`), shared by the `php-ext-date` binding and the VM's
//! direct calls, and the clock the procedural functions read.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::tz::{self, TzInfo};

/// A resolved default timezone and what it was resolved from.
struct Cached {
    from_override: bool,
    key: Vec<u8>,
    tz: Arc<TzInfo>,
    /// The INI registry generation the resolution was made under (see
    /// [`default_tz_at`]), when known.
    generation: Option<u64>,
}

#[derive(Default)]
struct State {
    /// `DATEG(timezone)`: the zone set with `date_default_timezone_set()`.
    override_name: Option<String>,
    cache: Option<Cached>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Clears the request state (`RSHUTDOWN`).
pub fn reset() {
    STATE.with(|s| *s.borrow_mut() = State::default());
}

/// Sets `DATEG(timezone)`.
pub fn set_override(name: &str) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.override_name = Some(name.to_string());
        s.cache = None;
    });
}

/// Puts back what [`override_name`] returned earlier (worker mode).
pub fn restore_override(name: Option<String>) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.override_name != name {
            s.override_name = name;
            s.cache = None;
        }
    });
}

/// `DATEG(timezone)`, when one was set.
#[must_use]
pub fn override_name() -> Option<String> {
    STATE.with(|s| s.borrow().override_name.clone())
}

/// `get_timezone_info()`: the zone `guess_timezone()` picks, given the
/// current `date.timezone` setting (`ini`): the override, else a valid
/// `date.timezone`, else UTC. `None` only when the database lacks UTC.
#[must_use]
pub fn default_tz(ini: Option<&[u8]>) -> Option<Arc<TzInfo>> {
    STATE.with(|s| {
        let mut guard = s.borrow_mut();
        let st = &mut *guard;
        let (from_override, key) = match &st.override_name {
            Some(n) if !n.is_empty() => (true, n.as_bytes()),
            _ => (false, ini.unwrap_or_default()),
        };
        if let Some(c) = &st.cache {
            if c.from_override == from_override && c.key == key {
                return Some(Arc::clone(&c.tz));
            }
        }
        let name = if from_override {
            key
        } else {
            match std::str::from_utf8(key) {
                Ok(s) if !s.is_empty() && tz::is_valid_id(s) => key,
                _ => b"UTC",
            }
        };
        let tz = std::str::from_utf8(name)
            .ok()
            .and_then(tz::get)
            .or_else(|| tz::get("UTC"))?;
        st.cache = Some(Cached {
            from_override,
            key: key.to_vec(),
            tz: Arc::clone(&tz),
            generation: None,
        });
        Some(tz)
    })
}

/// [`default_tz`] for an INI registry at `generation` (which changes with
/// every value), reading `date.timezone` through `ini` only when the zone
/// was not resolved under that generation yet. `date_default_timezone_set()`
/// clears the cache, so the override is covered too.
#[must_use]
pub fn default_tz_at<'a>(
    generation: u64,
    ini: impl FnOnce() -> Option<&'a [u8]>,
) -> Option<Arc<TzInfo>> {
    let hit = STATE.with(|s| {
        s.borrow()
            .cache
            .as_ref()
            .filter(|c| c.generation == Some(generation))
            .map(|c| Arc::clone(&c.tz))
    });
    if hit.is_some() {
        return hit;
    }
    let tz = default_tz(ini())?;
    STATE.with(|s| {
        if let Some(c) = &mut s.borrow_mut().cache {
            c.generation = Some(generation);
        }
    });
    Some(tz)
}

/// `f` of [`default_tz_at`]'s zone, borrowed from the cache: `f` must not
/// come back to this module's state.
pub fn with_default_tz_at<'a, R>(
    generation: u64,
    ini: impl FnOnce() -> Option<&'a [u8]>,
    f: impl FnOnce(&Arc<TzInfo>) -> R,
) -> Option<R> {
    let mut f = Some(f);
    let hit = STATE.with(|s| {
        let guard = s.borrow();
        let c = guard
            .cache
            .as_ref()
            .filter(|c| c.generation == Some(generation))?;
        let cb = f.take()?;
        Some(cb(&c.tz))
    });
    if hit.is_some() {
        return hit;
    }
    let tz = default_tz(ini())?;
    STATE.with(|s| {
        if let Some(c) = &mut s.borrow_mut().cache {
            c.generation = Some(generation);
        }
    });
    Some(f?(&tz))
}

/// The current time as seconds and microseconds (`gettimeofday`).
#[must_use]
pub fn now() -> (i64, i64) {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => (
            i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
            i64::from(d.subsec_micros()),
        ),
        Err(e) => {
            // Before 1970: express as a negative timestamp.
            let d = e.duration();
            let secs = i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
            let us = i64::from(d.subsec_micros());
            if us == 0 {
                (-secs, 0)
            } else {
                (-secs - 1, 1_000_000 - us)
            }
        }
    }
}

/// `php_time()`.
#[must_use]
pub fn php_time() -> i64 {
    now().0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_at_reads_the_ini_once_per_generation() {
        reset();
        let name = |t: Option<Arc<TzInfo>>| t.map(|t| t.name.clone());
        let mut reads = 0;
        let mut at = |g: u64, v: &'static [u8]| {
            default_tz_at(g, || {
                reads += 1;
                Some(v)
            })
        };
        assert_eq!(
            name(at(7, b"Europe/Zurich")).as_deref(),
            Some("Europe/Zurich")
        );
        // Same generation: the cached zone, the INI not read.
        assert_eq!(name(at(7, b"Asia/Tokyo")).as_deref(), Some("Europe/Zurich"));
        // A new generation reads it again.
        assert_eq!(name(at(8, b"Asia/Tokyo")).as_deref(), Some("Asia/Tokyo"));
        // The override clears the cache and wins.
        set_override("America/New_York");
        assert_eq!(
            name(at(8, b"Asia/Tokyo")).as_deref(),
            Some("America/New_York")
        );
        assert_eq!(
            name(at(8, b"Asia/Tokyo")).as_deref(),
            Some("America/New_York")
        );
        drop(at);
        assert_eq!(reads, 3);
        reset();
    }

    #[test]
    fn default_follows_override_then_ini() {
        reset();
        assert_eq!(
            default_tz(None).map(|t| t.name.clone()).as_deref(),
            Some("UTC")
        );
        assert_eq!(
            default_tz(Some(b"Europe/Amsterdam"))
                .map(|t| t.name.clone())
                .as_deref(),
            Some("Europe/Amsterdam")
        );
        assert_eq!(
            default_tz(Some(b"Mars/Olympus"))
                .map(|t| t.name.clone())
                .as_deref(),
            Some("UTC")
        );
        set_override("Asia/Tokyo");
        assert_eq!(
            default_tz(Some(b"Europe/Amsterdam"))
                .map(|t| t.name.clone())
                .as_deref(),
            Some("Asia/Tokyo")
        );
        reset();
        assert!(override_name().is_none());
        // A worker's request ends: back to the zone set before it.
        let zone = || default_tz(Some(b"Europe/Amsterdam")).map(|t| t.name.clone());
        set_override("Asia/Tokyo");
        assert_eq!(zone().as_deref(), Some("Asia/Tokyo"));
        restore_override(None);
        assert_eq!(zone().as_deref(), Some("Europe/Amsterdam"));
        restore_override(Some("America/New_York".to_string()));
        assert_eq!(zone().as_deref(), Some("America/New_York"));
        reset();
    }

    #[test]
    fn with_default_tz_at_borrows_cached_zone() {
        reset();
        let mut reads = 0usize;
        let n1 = with_default_tz_at(
            42,
            || {
                reads += 1;
                Some(&b"Europe/Amsterdam"[..])
            },
            |tz| tz.name.clone(),
        );
        assert_eq!(n1.as_deref(), Some("Europe/Amsterdam"));
        let n2 = with_default_tz_at(
            42,
            || {
                reads += 1;
                Some(&b"Asia/Tokyo"[..])
            },
            |tz| tz.name.clone(),
        );
        assert_eq!(n2.as_deref(), Some("Europe/Amsterdam"));
        assert_eq!(reads, 1);
        let n3 = with_default_tz_at(
            43,
            || {
                reads += 1;
                Some(&b"Asia/Tokyo"[..])
            },
            |tz| tz.name.clone(),
        );
        assert_eq!(n3.as_deref(), Some("Asia/Tokyo"));
        assert_eq!(reads, 2);
        reset();
    }
}
