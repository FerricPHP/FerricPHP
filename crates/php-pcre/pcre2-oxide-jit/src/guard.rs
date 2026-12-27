//! A subject between pages without access, so that a read outside it stops
//! the program.

use std::ptr::NonNull;

use crate::exec::sys;

/// A multiple of the page size of every target with native code.
const PAGE: usize = 0x10000;

/// Read-write pages with a page without access on each side.
pub(crate) struct Guard {
    /// The whole region, with the pages without access.
    ptr: NonNull<u8>,
    room: usize,
}

impl Guard {
    /// Pages with room for `len` bytes.
    pub(crate) fn new(len: usize) -> Option<Guard> {
        let room = len.max(1).checked_next_multiple_of(PAGE)?;
        let ptr = sys::alloc(room.checked_add(2 * PAGE)?)?;
        // From here on the drop frees the pages.
        let guard = Guard { ptr, room };
        // SAFETY: both ranges are whole pages inside the region, and no
        // reference to them is alive.
        let done = unsafe { sys::forbid(ptr, PAGE) && sys::forbid(ptr.add(PAGE + room), PAGE) };
        done.then_some(guard)
    }

    /// The most bytes that fit.
    pub(crate) fn room(&self) -> usize {
        self.room
    }

    /// A copy of `bytes` right after the first page without access, or
    /// right before the last one with `at_end`. `None` when the bytes do
    /// not fit.
    pub(crate) fn fill(&mut self, bytes: &[u8], at_end: bool) -> Option<&[u8]> {
        let gap = self.room.checked_sub(bytes.len())?;
        let at = PAGE + if at_end { gap } else { 0 };
        // SAFETY: `at` and the bytes after it are inside the read-write
        // pages, which are initialized to zeros by the system. `&mut self`
        // means that no earlier slice is alive, and the new one borrows
        // the guard.
        unsafe {
            let to = self.ptr.add(at);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to.as_ptr(), bytes.len());
            Some(std::slice::from_raw_parts(to.as_ptr(), bytes.len()))
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // SAFETY: the region comes from `sys::alloc` with this length, and
        // `&mut self` means that no slice of it is alive.
        unsafe { sys::free(self.ptr, self.room + 2 * PAGE) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copy_touches_the_page_that_was_asked_for() {
        let mut guard = Guard::new(PAGE + 1).unwrap();
        assert_eq!(guard.room(), 2 * PAGE);
        let base = guard.ptr.as_ptr() as usize;
        let start = guard.fill(b"abc", false).unwrap();
        assert_eq!((start, start.as_ptr() as usize), (&b"abc"[..], base + PAGE));
        let end = guard.fill(b"abc", true).unwrap();
        assert_eq!(end, b"abc");
        assert_eq!(end.as_ptr_range().end as usize, base + 3 * PAGE);
        assert_eq!(guard.fill(b"", true), Some(&b""[..]));
        assert!(guard.fill(&vec![0; 2 * PAGE + 1], true).is_none());
    }
}
