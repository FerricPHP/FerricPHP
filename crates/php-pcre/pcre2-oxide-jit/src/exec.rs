//! Executable memory for the code of a pattern.
//!
//! The pages are written while they are read-write, then turned into
//! read-and-execute, and never are writable and executable at once. The
//! original gets its memory through the allocator of sljit
//! (sljitExecAllocatorCore.c). cranelift-jit is left out, as its
//! windows-sys links with raw-dylib, which needs MinGW binutils on
//! x86_64-pc-windows-gnu.
//!
//! This module and the call of the code are the unsafe parts of the crate.

use std::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering};

/// php-pcre: the bytes of a page and of a line of the cache.
const PAGE: usize = 4096;
const LINE: usize = 64;

/// php-pcre: the place in its first page where the next code starts, the
/// line after the end of the code before it.
static NEXT: AtomicUsize = AtomicUsize::new(0);

/// A copy of machine code in executable pages, freed on drop.
pub(crate) struct ExecMemory {
    pages: NonNull<u8>,
    /// php-pcre: the bytes of the pages before the code. The cache of
    /// instructions has a few places for the lines at the same offset of
    /// all pages, so code that always starts a page keeps pushing out that
    /// of other patterns. The codes start one after the other instead.
    skip: usize,
    len: usize,
}

// SAFETY: the pages are never written after `new` and are freed only
// through `&mut self` in `drop`, so threads may share them and run the code
// at once.
unsafe impl Send for ExecMemory {}
// SAFETY: as for `Send`.
unsafe impl Sync for ExecMemory {}

impl ExecMemory {
    /// Executable pages with a copy of `code`. `None` when the system
    /// gives no pages or refuses to make them executable.
    pub(crate) fn new(code: &[u8]) -> Option<ExecMemory> {
        if code.is_empty() {
            return None;
        }
        let lines = code.len().next_multiple_of(LINE);
        let skip = NEXT.fetch_add(lines, Ordering::Relaxed) % PAGE;
        let len = code.len();
        // From here on the drop frees the pages.
        let mem = ExecMemory {
            pages: sys::alloc(skip + len)?,
            skip,
            len,
        };
        // SAFETY: the pages are `skip + len` bytes, fresh and read-write, and
        // do not overlap the slice.
        unsafe {
            let to = mem.pages.as_ptr().add(skip);
            std::ptr::copy_nonoverlapping(code.as_ptr(), to, len);
        }
        // SAFETY: the pages are `skip + len` bytes from `sys::alloc`, and no
        // reference to them is alive.
        if !unsafe { sys::make_executable(mem.pages, skip + len) } {
            return None;
        }
        Some(mem)
    }

    /// The address of the first byte of the code.
    pub(crate) fn addr(&self) -> *const u8 {
        // SAFETY: the code starts inside the pages.
        unsafe { self.pages.as_ptr().add(self.skip) }
    }
}

impl Drop for ExecMemory {
    fn drop(&mut self) {
        // SAFETY: the pages come from `sys::alloc` with this length, and
        // `&mut self` means no call of the code is running.
        unsafe { sys::free(self.pages, self.skip + self.len) };
    }
}

#[cfg(windows)]
pub(crate) mod sys {
    use std::ffi::{c_int, c_void};
    use std::ptr::NonNull;

    const MEM_COMMIT: u32 = 0x1000;
    const MEM_RESERVE: u32 = 0x2000;
    const MEM_RELEASE: u32 = 0x8000;
    #[cfg(any(test, feature = "fuzzing"))]
    const PAGE_NOACCESS: u32 = 0x01;
    const PAGE_READWRITE: u32 = 0x04;
    const PAGE_EXECUTE_READ: u32 = 0x20;

    #[link(name = "kernel32")]
    extern "system" {
        fn VirtualAlloc(addr: *mut c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
        fn VirtualProtect(addr: *mut c_void, size: usize, protect: u32, old: *mut u32) -> c_int;
        fn VirtualFree(addr: *mut c_void, size: usize, kind: u32) -> c_int;
        fn FlushInstructionCache(process: *mut c_void, addr: *const c_void, size: usize) -> c_int;
        fn GetCurrentProcess() -> *mut c_void;
    }

    /// Fresh read-write pages of at least `len` bytes.
    pub(crate) fn alloc(len: usize) -> Option<NonNull<u8>> {
        // SAFETY: a null address asks for new pages, which touches no
        // memory of the process.
        let ptr = unsafe {
            VirtualAlloc(
                std::ptr::null_mut(),
                len,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        };
        NonNull::new(ptr.cast())
    }

    /// Turns the pages into read-and-execute and flushes the cache of
    /// instructions.
    ///
    /// # Safety
    ///
    /// `ptr` and `len` are pages from `alloc` that no reference points to.
    pub(super) unsafe fn make_executable(ptr: NonNull<u8>, len: usize) -> bool {
        let mut old = 0;
        let addr = ptr.as_ptr().cast::<c_void>();
        // SAFETY: the caller gives pages of this process from `alloc`.
        unsafe {
            VirtualProtect(addr, len, PAGE_EXECUTE_READ, &mut old) != 0
                && FlushInstructionCache(GetCurrentProcess(), addr, len) != 0
        }
    }

    /// Takes every access to the pages away.
    ///
    /// # Safety
    ///
    /// `ptr` and `len` are whole pages of a region from `alloc` that no
    /// reference points to.
    #[cfg(any(test, feature = "fuzzing"))]
    pub(crate) unsafe fn forbid(ptr: NonNull<u8>, len: usize) -> bool {
        let mut old = 0;
        // SAFETY: the caller gives pages of this process from `alloc`.
        unsafe { VirtualProtect(ptr.as_ptr().cast(), len, PAGE_NOACCESS, &mut old) != 0 }
    }

    /// # Safety
    ///
    /// `ptr` comes from `alloc`, and nothing runs or reads the pages.
    pub(crate) unsafe fn free(ptr: NonNull<u8>, _len: usize) {
        // SAFETY: the caller gives the base of a region from `alloc`, which
        // MEM_RELEASE frees whole with size 0.
        unsafe { VirtualFree(ptr.as_ptr().cast(), 0, MEM_RELEASE) };
    }
}

#[cfg(unix)]
pub(crate) mod sys {
    use std::ptr::NonNull;

    /// Fresh read-write pages of at least `len` bytes.
    pub(crate) fn alloc(len: usize) -> Option<NonNull<u8>> {
        // SAFETY: an anonymous private mapping at an address of the
        // system's choice touches no memory of the process.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return None;
        }
        NonNull::new(ptr.cast())
    }

    /// Turns the pages into read-and-execute and makes the instructions
    /// visible to the fetch of every core.
    ///
    /// # Safety
    ///
    /// `ptr` and `len` are pages from `alloc` that no reference points to.
    pub(super) unsafe fn make_executable(ptr: NonNull<u8>, len: usize) -> bool {
        // SAFETY: the caller gives pages of this process from `alloc`.
        let done =
            unsafe { libc::mprotect(ptr.as_ptr().cast(), len, libc::PROT_READ | libc::PROT_EXEC) }
                == 0;
        if done {
            // SAFETY: the pages are mapped and readable.
            unsafe { flush_icache(ptr.as_ptr(), len) };
        }
        done
    }

    /// Takes every access to the pages away.
    ///
    /// # Safety
    ///
    /// `ptr` and `len` are whole pages of a region from `alloc` that no
    /// reference points to.
    #[cfg(any(test, feature = "fuzzing"))]
    pub(crate) unsafe fn forbid(ptr: NonNull<u8>, len: usize) -> bool {
        // SAFETY: the caller gives pages of this process from `alloc`.
        unsafe { libc::mprotect(ptr.as_ptr().cast(), len, libc::PROT_NONE) == 0 }
    }

    /// # Safety
    ///
    /// `ptr` and `len` come from `alloc`, and nothing runs or reads the
    /// pages.
    pub(crate) unsafe fn free(ptr: NonNull<u8>, len: usize) {
        // SAFETY: the caller gives a mapping from `alloc` with its length.
        unsafe { libc::munmap(ptr.as_ptr().cast(), len) };
    }

    /// x86-64 keeps the instruction cache coherent with stores.
    #[cfg(target_arch = "x86_64")]
    unsafe fn flush_icache(_start: *const u8, _len: usize) {}

    #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
    unsafe fn flush_icache(start: *const u8, len: usize) {
        extern "C" {
            fn sys_icache_invalidate(start: *mut std::ffi::c_void, len: usize);
        }
        // SAFETY: the range is mapped, and the call only drops cache lines.
        unsafe { sys_icache_invalidate(start.cast_mut().cast(), len) };
    }

    /// The sequence of `__clear_cache` in libgcc for AArch64: the data
    /// lines are written back to the point of unification, then the
    /// instruction lines are dropped. The sizes of the lines come from
    /// CTR_EL0. The pages are fresh, so no core has run older code there.
    #[cfg(all(target_arch = "aarch64", target_os = "linux"))]
    unsafe fn flush_icache(start: *const u8, len: usize) {
        use std::arch::asm;
        let ctr: u64;
        // SAFETY: CTR_EL0 is readable at EL0 on Linux.
        unsafe { asm!("mrs {}, ctr_el0", out(reg) ctr, options(nomem, nostack)) };
        let dline = 4usize << ((ctr >> 16) & 0xf);
        let iline = 4usize << (ctr & 0xf);
        let (start, end) = (start as usize, start as usize + len);
        let mut at = start & !(dline - 1);
        while at < end {
            // SAFETY: a cache operation on a mapped, readable address.
            unsafe { asm!("dc cvau, {}", in(reg) at, options(nostack)) };
            at += dline;
        }
        // SAFETY: barriers have no operands.
        unsafe { asm!("dsb ish", options(nostack)) };
        let mut at = start & !(iline - 1);
        while at < end {
            // SAFETY: a cache operation on a mapped, readable address.
            unsafe { asm!("ic ivau, {}", in(reg) at, options(nostack)) };
            at += iline;
        }
        // SAFETY: barriers have no operands.
        unsafe { asm!("dsb ish", "isb", options(nostack)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_code_gets_no_pages() {
        assert!(ExecMemory::new(&[]).is_none());
    }

    #[test]
    fn the_pages_keep_a_copy_of_the_code() {
        let code: Vec<u8> = (0..=255).cycle().take(10_000).collect();
        let mem = ExecMemory::new(&code).unwrap();
        // SAFETY: the pages are readable and at least as long as the code.
        let copy = unsafe { std::slice::from_raw_parts(mem.addr(), code.len()) };
        assert_eq!(copy, &code[..]);
    }

    // php-pcre: short codes start at many places in their pages. Other tests
    // make code at the same time, so not each place is another one.
    #[test]
    fn codes_start_at_different_lines() {
        let codes: Vec<_> = (0..PAGE / LINE)
            .map(|n| ExecMemory::new(&[n as u8; 10]).unwrap())
            .collect();
        let mut lines: Vec<_> = codes.iter().map(|mem| mem.addr() as usize % PAGE).collect();
        assert!(lines.iter().all(|at| at.is_multiple_of(LINE)));
        lines.sort_unstable();
        lines.dedup();
        assert!(lines.len() > codes.len() / 2, "{} places", lines.len());
        for (n, mem) in codes.iter().enumerate() {
            // SAFETY: the pages are readable and have the ten bytes there.
            let copy = unsafe { std::slice::from_raw_parts(mem.addr(), 10) };
            assert_eq!(copy, [n as u8; 10]);
        }
    }

    #[test]
    fn code_in_the_pages_runs_from_many_threads() {
        let isa = crate::codegen::isa().unwrap();
        let mem = crate::codegen::tests::add(isa, 40);
        // SAFETY: the pages have a function of this signature in the
        // default calling convention of the host, which `extern "C"` is.
        let add =
            unsafe { std::mem::transmute::<*const u8, extern "C" fn(i64) -> i64>(mem.addr()) };
        std::thread::scope(|s| {
            for n in 0..4 {
                s.spawn(move || assert_eq!(add(n), n + 40));
            }
        });
        drop(mem);
    }
}
