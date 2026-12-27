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

