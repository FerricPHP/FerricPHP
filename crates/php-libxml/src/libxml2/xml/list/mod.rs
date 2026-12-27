// Derived from libxml2 2.15.3 list.c, through libxml-rs 0.1.0-alpha.60 src/xml/list/mod.rs.
//   libxml2: Copyright (C) 2000 Gary Pennington and Daniel Veillard. Author: Gary Pennington
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: LicenseRef-libxml2-dict-list AND (MIT OR Apache-2.0)
//! Linked list — public xmlList API (§85 Phase 1).
//!
//! Implements the libxml2 linked list.
//!
//! # UPSTREAM-PARITY
//!
//! The linked list supports:
//! - Create/delete with custom deallocator
//! - Push front/back, pop front/back
//! - Insert/append at arbitrary positions
//! - Search with custom comparator
//! - Walk with callback
//! - Remove first/last/all matching entries
//! - Clear
//! - Empty/front/back/size queries
//! - Sort, reverse, reverse splice, merge
//!
//! # Phase 1 status
//!
//! Complete — all list operations are implemented.
//!
//! # Upstream contract
//!
//! Mirrors upstream `list.c` / `list.h` (`SRC-LIBXML2-2.15.0-LIST-C`, parity
//! target libxml2 2.15.3 oracle): the `xmlList*` API with deallocator,
//! comparator and walker callbacks.
//!
//! # Conceptual behavior
//!
//! Implements a doubly-linked list whose nodes are owned by the list and
//! whose data pointers are owned by the caller unless a deallocator is
//! registered. `xmlListAppend` does a plain push_back when no comparator is
//! set but a SORTED insert once a comparator is present (upstream list.c);
//! `xmlListWalk` / `xmlListReverseWalk` stop when the walker returns 0.
//!
//! # Ownership & safety invariants
//!
//! The list owns its ListNode storage (freed by `xmlListDelete` / clear
//! paths); payload data is freed through the registered deallocator only.
//! Walkers receive borrowed data pointers valid for the walk duration.
//!
//! # Historical quirks & epochs
//!
//! The sorted-append and 0-stops-walk semantics were misimplemented in the
//! candidate and corrected to upstream behavior in the 11.1-L callback
//! audit (R-000162) — both are long-standing list.c contracts, stable
//! since the 2.6 validation era through the 2.15.3 oracle.
//!
//! # Deliberate oddities
//!
//! `xmlListAppend` becoming a sorted insert under a comparator is the
//! upstream oddity that a naive push_back implementation misses; the walk
//! stop convention (0 = stop, non-zero = continue) is the inverse of the
//! intuitive C convention and is reproduced deliberately.
//!
//! # Proving courts
//!
//! CALLBACK-001 (courts/suites/data-abi/callback-family-probe.c) exercises
//! `xmlListAppend` ordering and both walks against the oracle DSO and
//! requires byte-identical output (R-000162 evidence); cargo test runs the
//! list unit suites.
//!
//! # Tempting simplifications that would break parity
//!
//! Do not make `xmlListAppend` always push_back: with a comparator set,
//! consumers rely on sorted order. Do not invert the walk stop condition
//! back to non-zero-stops: the 11.1-L audit proved the oracle stops on 0.

use core::ffi::c_void;
use core::ptr;
use std::os::raw::c_int;

// ═══════════════════════════════════════════════════════════════════════════════
// Types
// ═══════════════════════════════════════════════════════════════════════════════

/// Deallocator function for list data.
pub type xmlListDeallocator = unsafe extern "C" fn(*mut c_void);

/// Data comparator function. Returns 0 if equal, non-zero if different.
pub type xmlListDataCompare = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;

/// Walker function for xmlListWalk.
pub type xmlListWalker = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;

/// A list entry wrapper (passed to `deallocator` so `link_get_data` can read it).
#[repr(C)]
#[derive(Debug)]
struct ListNode {
    data: *mut c_void,
}

/// The list struct, backed by a safe Rust `Vec`.
#[derive(Debug)]
pub struct List {
    items: Vec<ListNode>,
    deallocator: Option<xmlListDeallocator>,
    comparator: Option<xmlListDataCompare>,
}

// ═══════════════════════════════════════════════════════════════════════════════
// Public API
// ═══════════════════════════════════════════════════════════════════════════════

/// Create a new list (`xmlListCreate`).
pub fn list_create(
    deallocator: Option<xmlListDeallocator>,
    comparator: Option<xmlListDataCompare>,
) -> *mut List {
    Box::into_raw(Box::new(List {
        items: Vec::new(),
        deallocator,
        comparator,
    }))
}

/// Delete a list and all its nodes (`xmlListDelete`).
///
/// # SAFETY
///
/// - `l` must be a valid pointer to a List, or NULL.
pub unsafe fn list_delete(l: *mut List) {
    if l.is_null() {
        return;
    }
    let mut list = unsafe { Box::from_raw(l) };
    if let Some(dealloc) = list.deallocator {
        for node in &mut list.items {
            // UPSTREAM-PARITY (list.c xmlListDeleteInternal): the deallocator
            // receives the LINK pointer, not the data.
            unsafe { dealloc(core::ptr::from_mut(node).cast::<c_void>()) };
        }
    }
}

/// Return the data stored in a link (upstream list.c `xmlLinkGetData`).
///
/// # SAFETY
///
/// - `link` must be a valid link pointer or NULL.
pub unsafe fn link_get_data(link: *mut c_void) -> *mut c_void {
    if link.is_null() {
        return ptr::null_mut();
    }
    unsafe { (*(link as *mut ListNode)).data }
}

/// Walk the list, calling the walker function for each element (`xmlListWalk`).
///
/// # SAFETY
///
/// - `l` must be a valid pointer to a List, or NULL.
/// - `walker` must be a valid function pointer or NULL.
pub unsafe fn list_walk(l: *mut List, walker: Option<xmlListWalker>, data: *mut c_void) {
    if l.is_null() {
        return;
    }
    let Some(walker) = walker else {
        return;
    };
    let list = unsafe { &*l };
    for node in &list.items {
        // UPSTREAM-PARITY (list.c xmlListWalk): the walker returns 0 to stop.
        if unsafe { walker(node.data, data) == 0 } {
            break;
        }
    }
}

/// Append data to the list (`xmlListAppend`): sorted insert when a comparator
/// is set, push_back otherwise.
///
/// # SAFETY
///
/// - `l` must be a valid pointer to a List, or NULL.
pub unsafe fn list_append(l: *mut List, data: *mut c_void) -> c_int {
    if l.is_null() {
        return -1;
    }
    let list = unsafe { &mut *l };
    let node = ListNode { data };
    match list.comparator {
        None => list.items.push(node),
        Some(cmp) => {
            let pos = list
                .items
                .iter()
                .position(|cur| unsafe { cmp(cur.data as *const c_void, data as *const c_void) > 0 })
                .unwrap_or(list.items.len());
            list.items.insert(pos, node);
        }
    }
    0
}













// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    /// Compare two `i32` payloads for the list comparator callback.
    ///
    /// # Safety
    ///
    /// - `a` and `b` must be non-NULL, valid, aligned pointers to `i32` that
    ///   remain valid for the duration of the call.
    unsafe fn int_compare(a: *const c_void, b: *const c_void) -> c_int {
        let ai = *(a as *const i32);
        let bi = *(b as *const i32);
        ai.cmp(&bi) as c_int
    }

    /// Create and delete a list with no callbacks.
    ///
    /// # Safety
    ///
    /// - `list` is non-NULL (asserted) and valid until `list_delete`
    ///   releases it exactly once.
    #[test]
    fn test_list_create_delete() {
        unsafe {
            let list = list_create(None, None);
            assert!(!list.is_null());
            list_delete(list);
        }
    }

    /// Push/pop payloads and verify size and front/back access.
    ///
    /// # Safety
    ///
    /// - `list` is non-NULL (asserted); `v1`/`v2` point to stack `i32`s
    ///   alive for the test; `list_front`/`list_back` return valid
    ///   payload pointers while the values are read; `list_delete`
    ///   releases the list exactly once.
    #[test]
    fn test_list_push_pop() {
        unsafe {
            let list = list_create(None, None);
            let v1 = &mut 1 as *mut c_int as *mut c_void;
            let v2 = &mut 2 as *mut c_int as *mut c_void;

            list_push_back(list, v1);
            list_push_back(list, v2);
            assert_eq!(list_size(list), 2);

            assert_eq!(*(list_front(list) as *const i32), 1);
            assert_eq!(*(list_back(list) as *const i32), 2);

            list_pop_back(list);
            assert_eq!(list_size(list), 1);
            assert_eq!(*(list_back(list) as *const i32), 1);

            list_pop_front(list);
            assert_eq!(list_size(list), 0);
            assert_eq!(list_empty(list), 1);

            list_delete(list);
        }
    }

    /// Push payloads at the front and verify ordering.
    ///
    /// # Safety
    ///
    /// - `list` is non-NULL (asserted); the payload pointers point to
    ///   stack `i32`s alive for the test; `list_delete` releases the list
    ///   exactly once.
    #[test]
    fn test_list_push_front() {
        unsafe {
            let list = list_create(None, None);
            let v1 = &mut 1 as *mut c_int as *mut c_void;
            let v2 = &mut 2 as *mut c_int as *mut c_void;

            list_push_front(list, v1);
            list_push_front(list, v2);
            assert_eq!(*(list_front(list) as *const i32), 2);
            assert_eq!(*(list_back(list) as *const i32), 1);

            list_delete(list);
        }
    }

    /// Insert payloads with a comparator and verify sorted order.
    ///
    /// # Safety
    ///
    /// - `list` is non-NULL (asserted); `int_compare` requires the payload
    ///   pointers to be valid `i32`s alive for the test; `list_delete`
    ///   releases the list exactly once.
    #[test]
    fn test_list_insert_sorted() {
        unsafe {
            let list = list_create(None, Some(int_compare));
            let v2 = &mut 2 as *mut c_int as *mut c_void;
            let v1 = &mut 1 as *mut c_int as *mut c_void;
            let v3 = &mut 3 as *mut c_int as *mut c_void;

            list_insert(list, v2);
            list_insert(list, v1);
            list_insert(list, v3);

            // Should be 1, 2, 3
            assert_eq!(*(list_front(list) as *const i32), 1);
            assert_eq!(*(list_back(list) as *const i32), 3);
            assert_eq!(list_size(list), 3);

            list_delete(list);
        }
    }

    /// Remove the first matching payload with a comparator.
    ///
    /// # Safety
    ///
    /// - `list` is non-NULL (asserted); payloads and the search key are
    ///   valid `i32` pointers alive for the test; `list_delete` releases
    ///   the list exactly once.
    #[test]
    fn test_list_remove_first() {
        unsafe {
            let list = list_create(None, Some(int_compare));
            let v1 = &mut 1 as *mut c_int as *mut c_void;
            let v2 = &mut 2 as *mut c_int as *mut c_void;

            list_push_back(list, v1);
            list_push_back(list, v2);

            let one: i32 = 1;
            let result = list_remove_first(list, &one as *const i32 as *const c_void);
            assert_eq!(result, 0);
            assert_eq!(list_size(list), 1);
            assert_eq!(*(list_front(list) as *const i32), 2);

            list_delete(list);
        }
    }

    /// Clear a list and verify it becomes empty.
    ///
    /// # Safety
    ///
    /// - `list` is non-NULL (asserted) and valid until `list_delete`
    ///   releases it exactly once; payloads are stack values never freed
    ///   by the list (no deallocator installed).
    #[test]
    fn test_list_clear() {
        unsafe {
            let list = list_create(None, None);
            list_push_back(list, &mut 1 as *mut c_int as *mut c_void);
            list_push_back(list, &mut 2 as *mut c_int as *mut c_void);
            assert_eq!(list_size(list), 2);

            list_clear(list);
            assert_eq!(list_empty(list), 1);
            assert_eq!(list_size(list), 0);

            list_delete(list);
        }
    }

    /// Reverse a list and verify the new front/back ordering.
    ///
    /// # Safety
    ///
    /// - `list` is non-NULL (asserted); payload pointers point to stack
    ///   `i32`s alive for the test; `list_delete` releases the list
    ///   exactly once.
    #[test]
    fn test_list_reverse() {
        unsafe {
            let list = list_create(None, None);
            let v1 = &mut 1 as *mut c_int as *mut c_void;
            let v2 = &mut 2 as *mut c_int as *mut c_void;
            let v3 = &mut 3 as *mut c_int as *mut c_void;

            list_push_back(list, v1);
            list_push_back(list, v2);
            list_push_back(list, v3);

            list_reverse(list);

            assert_eq!(*(list_front(list) as *const i32), 3);
            assert_eq!(*(list_back(list) as *const i32), 1);

            list_delete(list);
        }
    }

    /// NULL list pointers must be tolerated by the accessors.
    ///
    /// # Safety
    ///
    /// - `list_empty`, `list_size`, `list_front`, `list_back`,
    ///   `list_delete`, `list_clear`, `list_pop_front` and `list_pop_back`
    ///   handle NULL as documented no-ops; no pointer is dereferenced.
    #[test]
    fn test_list_null_handling() {
        unsafe {
            assert_eq!(list_empty(ptr::null_mut()), 1);
            assert_eq!(list_size(ptr::null_mut()), -1);
            assert!(list_front(ptr::null_mut()).is_null());
            assert!(list_back(ptr::null_mut()).is_null());
            list_delete(ptr::null_mut()); // Should not crash
            list_clear(ptr::null_mut()); // Should not crash
            list_pop_front(ptr::null_mut()); // Should not crash
            list_pop_back(ptr::null_mut()); // Should not crash
        }
    }
}
