// gdcache.c
//
// Caches of pointers to user structs in which the least-recently-used
// element is replaced in the event of a cache miss after the cache has
// reached a given size.
//
// John Ellson  (ellson@graphviz.org)  Oct 31, 1997
//
// Derived from php-src ext/gd/libgd/gdcache.c and gdcache.h (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! A small LRU cache.
//!
//! C keeps a singly-linked list from most- to least-recently-used, and
//! three user functions (test, fetch, release). Here the list is a `Vec`
//! (most recent first), test and fetch are passed to [`gd_cache_get`], and
//! release is the element's `Drop`. On a miss the cache grows up to its
//! size; once full, the least-recently-used element is dropped to make room.
//! The linear search limits it to a few tens of elements, as in C.

/// `gdCache_head_t`
#[derive(Debug)]
pub(crate) struct GdCache<T> {
    /// Most-recently-used first.
    elems: Vec<T>,
    size: i32,
    /// The error the last failed fetch reported.
    pub(crate) error: Option<&'static str>,
}

/// gdCacheCreate
pub(crate) fn gd_cache_create<T>(size: i32) -> GdCache<T> {
    GdCache {
        elems: Vec::new(),
        size,
        error: None,
    }
}

/// gdCacheDelete: releases every element, most recent first.
pub(crate) fn gd_cache_delete<T>(head: GdCache<T>) {
    drop(head);
}

/// gdCacheGet: the cached element `test` matches with `keydata`, moved to
/// the front; on a miss, `fetch` makes one (setting the cache's error and
/// returning None on failure, which is then not cached).
pub(crate) fn gd_cache_get<'c, T, K: ?Sized>(
    head: &'c mut GdCache<T>,
    keydata: &K,
    mut test: impl FnMut(&T, &K) -> bool,
    fetch: impl FnOnce(&mut Option<&'static str>, &K) -> Option<T>,
) -> Option<&'c mut T> {
    if let Some(i) = head.elems.iter().position(|e| test(e, keydata)) {
        if i != 0 {
            // if not already most-recently-used, relink to top of list
            let e = head.elems.remove(i);
            head.elems.insert(0, e);
        }
        return head.elems.first_mut();
    }

    let i = head.elems.len();
    // if there was an error in the fetch then don't cache
    let userdata = fetch(&mut head.error, keydata)?;

    if i64::try_from(i).unwrap_or(i64::MAX) >= i64::from(head.size) {
        // cache full - replace least-recently-used
        if head.elems.pop().is_none() {
            // Happens only with an invalid cache size (<= 0).
            drop(userdata);
            return None;
        }
    }
    // relink to top of list
    head.elems.insert(0, userdata);
    head.elems.first_mut()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    struct KeyValue {
        key: i32,
        value: i32,
        released: Rc<RefCell<Vec<i32>>>,
    }

    impl Drop for KeyValue {
        fn drop(&mut self) {
            self.released.borrow_mut().push(self.key);
        }
    }

    #[test]
    fn lru_replacement() {
        let released = Rc::new(RefCell::new(Vec::new()));
        let mut cache = gd_cache_create::<KeyValue>(3);
        let mut fetches = 0;
        let mut get = |cache: &mut GdCache<KeyValue>, key: i32| -> i32 {
            gd_cache_get(
                cache,
                &key,
                |e, k| e.key == *k,
                |_, k| {
                    fetches += 1;
                    Some(KeyValue {
                        key: *k,
                        value: 3,
                        released: Rc::clone(&released),
                    })
                },
            )
            .map_or(-1, |e| e.value)
        };
        for key in [20, 30, 40, 50, 30, 30] {
            assert_eq!(get(&mut cache, key), 3);
        }
        // 50 pushed out 20 (the least recently used); 30 hit twice.
        assert_eq!(*released.borrow(), [20]);
        gd_cache_delete(cache);
        assert_eq!(*released.borrow(), [20, 30, 50, 40]);
        assert_eq!(fetches, 4);
    }

    #[test]
    fn failed_fetch_sets_error_and_is_not_cached() {
        let mut cache = gd_cache_create::<i32>(2);
        let got = gd_cache_get(
            &mut cache,
            &1,
            |e, k| e == k,
            |err, _| {
                *err = Some("no");
                None
            },
        );
        assert!(got.is_none());
        assert_eq!(cache.error, Some("no"));
        let mut zero = gd_cache_create::<i32>(0);
        assert!(gd_cache_get(&mut zero, &1, |e, k| e == k, |_, k| Some(*k)).is_none());
    }
}
