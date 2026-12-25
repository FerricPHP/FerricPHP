// Derived from php-src ext/opcache/ZendAccelerator.c. Similarity metric to original: 0%
//   Copyright © The PHP Group and Contributors.
//   Authors: Andi Gutmans <andi@php.net>
//            Zeev Suraski <zeev@php.net>
//            Stanislav Malyshev <stas@zend.com>
//            Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The program's own code on 2 MB pages, for the modes that stay and serve
//! requests: `php -S`, `php-server`, `php-fpm` and `php-cgi` over `FastCGI`.
//!
//! Requests run through megabytes of code, so its 4 kB pages do not fit the
//! processor's instruction TLB. Measured 26 Dec 2026 on warm Laravel pages
//! (`php -S`, an experiment that moved all of the code), CPU time a round:
//! 31.05 -> 30.13 ms on the non-PIE BOLT build, 30.59 -> 30.75 ms (nothing)
//! on the profile-guided one.
//!
//! ref: `accel_move_code_to_huge_pages()` and `accel_remap_huge_pages()` of
//! `ext/opcache/ZendAccelerator.c`: the program's section is found through
//! `/proc/self/exe`, and its whole huge pages are replaced by anonymous
//! memory with the same bytes at the same addresses. Two things differ:
//!
//! - C maps the new memory over the code and copies the bytes back, from a
//!   function kept in a section of its own. Here the finished copy is moved
//!   over the code by one `mremap()`, so there is no moment without code and
//!   it does not matter where the code doing it lies.
//! - C does it when `opcache.huge_code_pages` is set, for the CLI too. Here
//!   that setting only reports its value (0 by default, as in C), and the
//!   servers do it on their own: the copy costs a one-shot run more than it
//!   brings. `BUZZS_HUGE_CODE` in the environment decides: `0` never; `1` the
//!   hot code (the default of optimised builds); `all` every executable
//!   segment, also what a BOLT rewrite left behind as cold.
//!
//! The addresses stay, so backtraces, unwinding and debuggers are not
//! affected. The mapping no longer names the file, though: `perf record -p`
//! on a running server finds no symbols for this code. Profile one started
//! with `BUZZS_HUGE_CODE=0`.

use std::ffi::{c_int, c_void, OsStr};
use std::fs::File;
use std::ops::Range;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileExt;

/// `ZEND_HUGE_PAGE_SIZE`.
const HUGE_PAGE: usize = 2 << 20;

/// How much of the program's code to move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Extent {
    Nothing,
    /// The `.text` section: all code as linked, only the code the training
    /// ran after a BOLT rewrite (`scripts/bolt-build.sh`).
    Hot,
    /// Every executable segment.
    All,
}

/// What `BUZZS_HUGE_CODE` (`setting`) asks for. Unset, an unoptimised build
/// leaves its code alone: it has several times as much of it, and each of the
/// many servers a test run starts would copy it.
fn extent(setting: Option<&OsStr>, optimised: bool) -> Extent {
    match setting.map(OsStr::as_bytes) {
        Some(b"0") => Extent::Nothing,
        Some(b"all") => Extent::All,
        None | Some(b"") if !optimised => Extent::Nothing,
        _ => Extent::Hot,
    }
}

/// Moves the program's code to huge pages, where the machine has them; does
/// nothing, and says nothing, where it does not. To be called by a server
/// before it starts threads or children: forked children share the pages.
pub(crate) fn enable() {
    let extent = extent(
        std::env::var_os("BUZZS_HUGE_CODE").as_deref(),
        !cfg!(debug_assertions),
    );
    if extent == Extent::Nothing || !available() {
        return;
    }
    let program = Program::loaded();
    let hot = if extent == Extent::Hot {
        program.text()
    } else {
        None
    };
    for pages in program.huge_pages(hot.as_ref()) {
        // SAFETY: whole huge pages inside a readable and executable segment
        // of the program, which nothing writes to.
        unsafe { move_to_huge_pages(&pages) };
    }
}

/// Whether the code can be moved here.
fn available() -> bool {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
    let mode = read("/sys/kernel/mm/transparent_hugepage/enabled");
    // Elsewhere copied code needs its instruction cache flushed by hand. On
    // these two the kernel sees to it when the copy becomes executable (C
    // relies on that as well).
    cfg!(any(target_arch = "x86_64", target_arch = "aarch64"))
        && !under_valgrind()
        && !mode.is_empty()
        && !mode.contains("[never]")
        // Not with another base page size (64 kB pages: 512 MB).
        && read("/sys/kernel/mm/transparent_hugepage/hpage_pmd_size").trim()
            == HUGE_PAGE.to_string()
        // Under strict accounting (2) `mremap()` charges the moved pages a
        // second time, after it has unmapped the target: refused there, it
        // would leave the program without its code.
        && matches!(read("/proc/sys/vm/overcommit_memory").trim(), "0" | "1")
}

/// Valgrind forgets the symbols of code that is mapped over (its tools
/// preload a library of its own into the program).
fn under_valgrind() -> bool {
    const PRELOAD: &[u8] = b"vgpreload_";
    std::env::var_os("LD_PRELOAD")
        .is_some_and(|v| v.as_bytes().windows(PRELOAD.len()).any(|w| w == PRELOAD))
}

/// The running program as the dynamic loader knows it.
#[derive(Debug, Default)]
struct Program {
    /// What was added to its link-time addresses (0 when non-PIE).
    base: usize,
    /// Its readable and executable segments.
    code: Vec<Range<usize>>,
}

impl Program {
    fn loaded() -> Self {
        let mut program = Self::default();
        // SAFETY: `main_program` is given `program`, only during this call.
        unsafe {
            libc::dl_iterate_phdr(Some(main_program), (&raw mut program).cast());
        }
        program
    }

    /// Where its `.text` section is loaded.
    fn text(&self) -> Option<Range<usize>> {
        let link = text_section(&File::open("/proc/self/exe").ok()?)?;
        Some(self.base.wrapping_add(link.start)..self.base.wrapping_add(link.end))
    }

    /// The whole huge pages to move: those of the section `hot`, with what
    /// follows it up to the end of its last page when the segment goes on
    /// that far (after a BOLT rewrite the hot code starts on a huge page and
    /// the cold code follows it); else those of every segment.
    fn huge_pages(&self, hot: Option<&Range<usize>>) -> Vec<Range<usize>> {
        let up = |address: usize| address.next_multiple_of(HUGE_PAGE);
        let down = |address: usize| address - address % HUGE_PAGE;
        if let Some(hot) = hot {
            if let Some(segment) = self.code.iter().find(|s| s.contains(&hot.start)) {
                let pages = up(hot.start)..up(hot.end).min(down(segment.end));
                if !pages.is_empty() {
                    return vec![pages];
                }
            }
        }
        self.code
            .iter()
            .map(|s| up(s.start)..down(s.end))
            .filter(|pages| !pages.is_empty())
            .collect()
    }
}

/// `accel_dl_iterate_phdr_callback()`: fills in the [`Program`] at `data`.
unsafe extern "C" fn main_program(
    info: *mut libc::dl_phdr_info,
    _size: usize,
    data: *mut c_void,
) -> c_int {
    // SAFETY: the loader passes a valid record with `dlpi_phnum` program
    // headers, and `data` is the `Program` of `Program::loaded`.
    let (info, headers, program) = unsafe {
        let info = &*info;
        (
            info,
            std::slice::from_raw_parts(info.dlpi_phdr, usize::from(info.dlpi_phnum)),
            &mut *data.cast::<Program>(),
        )
    };
    program.base = usize::try_from(info.dlpi_addr).unwrap_or(0);
    for h in headers {
        let wanted = libc::PF_R | libc::PF_X;
        if h.p_type == libc::PT_LOAD && h.p_flags & wanted == wanted {
            let (Ok(start), Ok(size)) = (usize::try_from(h.p_vaddr), usize::try_from(h.p_memsz))
            else {
                continue;
            };
            let start = program.base.wrapping_add(start);
            program.code.push(start..start.wrapping_add(size));
        }
    }
    // Stops the iteration: the main program comes first.
    1
}

/// The link-time addresses of the `.text` section of the 64-bit
/// little-endian ELF file `exe`; `None` for another file or one stripped of
/// its section headers. (C looks for the section that contains its own
/// function; after a BOLT rewrite that could be the one with the cold code.)
fn text_section(exe: &File) -> Option<Range<usize>> {
    /// `sizeof(Elf64_Ehdr)`, and `sizeof(Elf64_Shdr)`.
    const HEADER: usize = 64;
    let mut ehdr = [0; HEADER];
    exe.read_exact_at(&mut ehdr, 0).ok()?;
    // ELFCLASS64, ELFDATA2LSB; `e_shentsize`.
    if !ehdr.starts_with(b"\x7fELF\x02\x01") || field(&ehdr, 0x3a) != Some(64u16.to_le_bytes()) {
        return None;
    }
    let e_shoff = u64::from_le_bytes(field(&ehdr, 0x28)?);
    let e_shnum = u16::from_le_bytes(field(&ehdr, 0x3c)?);
    let e_shstrndx = u16::from_le_bytes(field(&ehdr, 0x3e)?);
    let mut table = vec![0; usize::from(e_shnum) * HEADER];
    exe.read_exact_at(&mut table, e_shoff).ok()?;
    let mut sections = table.chunks_exact(HEADER);
    let names = u64::from_le_bytes(field(sections.clone().nth(usize::from(e_shstrndx))?, 0x18)?);
    sections.find_map(|shdr| {
        let sh_name = u32::from_le_bytes(field(shdr, 0)?);
        let mut name = [0; 6];
        exe.read_exact_at(&mut name, names.saturating_add(u64::from(sh_name)))
            .ok()?;
        if &name != b".text\0" {
            return None;
        }
        let start = usize::try_from(u64::from_le_bytes(field(shdr, 0x10)?)).ok()?;
        let size = usize::try_from(u64::from_le_bytes(field(shdr, 0x20)?)).ok()?;
        Some(start..start.checked_add(size)?)
    })
}

/// The `N` bytes of a header's field at `offset`.
fn field<const N: usize>(header: &[u8], offset: usize) -> Option<[u8; N]> {
    header.get(offset..)?.first_chunk().copied()
}

/// `accel_remap_huge_pages()`: replaces the code at `pages` by a copy of it
/// on huge pages (small ones, should the kernel have no huge page free).
/// False when the kernel refuses; the code is then as it was.
///
/// # Safety
/// `pages` must be whole huge pages of mapped code of this program that is
/// readable and that nothing writes to.
unsafe fn move_to_huge_pages(pages: &Range<usize>) -> bool {
    let len = pages.len();
    let Some(copy) = huge_mapping(len) else {
        return false;
    };
    // SAFETY: `copy` is a mapping of `len` bytes nothing else knows of, and
    // `pages` can be read (the caller's promise). `mremap()` swaps the
    // mapping at `pages` in one step, as far as any thread can see: one that
    // runs this code (this one, too, when it returns from the call) finds
    // the same instructions at the same addresses before and after. Making
    // the copy executable can be forbidden (SELinux, systemd's
    // MemoryDenyWriteExecute): nothing has changed then.
    unsafe {
        std::ptr::copy_nonoverlapping(pages.start as *const u8, copy.cast(), len);
        if libc::mprotect(copy, len, libc::PROT_READ | libc::PROT_EXEC) == 0
            && libc::mremap(
                copy,
                len,
                len,
                libc::MREMAP_MAYMOVE | libc::MREMAP_FIXED,
                pages.start as *mut c_void,
            ) != libc::MAP_FAILED
        {
            return true;
        }
        libc::munmap(copy, len);
    }
    false
}

/// New writable memory of `len` bytes (whole huge pages), aligned to a huge
/// page and marked for them.
fn huge_mapping(len: usize) -> Option<*mut c_void> {
    // The kernel promises alignment to a small page only: one huge page more
    // is mapped, and what lies outside the aligned part given back.
    // SAFETY: a new anonymous mapping, at an address the kernel chooses.
    let start = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len + HUGE_PAGE,
            libc::PROT_READ | libc::PROT_WRITE,
            // Not accounted for (`available()` on what the move would charge).
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
            -1,
            0,
        )
    };
    if start == libc::MAP_FAILED {
        return None;
    }
    let before = start.addr().next_multiple_of(HUGE_PAGE) - start.addr();
    // SAFETY: `before` is less than a huge page, so all of these ranges are
    // whole pages inside the new mapping, which nothing uses yet.
    unsafe {
        let aligned = start.byte_add(before);
        if before > 0 {
            libc::munmap(start, before);
        }
        libc::munmap(aligned.byte_add(len), HUGE_PAGE - before);
        if libc::madvise(aligned, len, libc::MADV_HUGEPAGE) != 0 {
            libc::munmap(aligned, len);
            return None;
        }
        Some(aligned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_decides_and_debug_builds_need_asking() {
        let of = |setting: Option<&str>, optimised| extent(setting.map(OsStr::new), optimised);
        assert_eq!(of(None, true), Extent::Hot);
        assert_eq!(of(None, false), Extent::Nothing);
        assert_eq!(of(Some(""), false), Extent::Nothing);
        for optimised in [false, true] {
            assert_eq!(of(Some("0"), optimised), Extent::Nothing);
            assert_eq!(of(Some("1"), optimised), Extent::Hot);
            assert_eq!(of(Some("all"), optimised), Extent::All);
        }
    }

    fn ranges(bounds: &[(usize, usize)]) -> Vec<Range<usize>> {
        bounds.iter().map(|&(start, end)| start..end).collect()
    }

    /// The pages moved of a program with these segments.
    fn moved(code: &[(usize, usize)], hot: Option<(usize, usize)>) -> Vec<Range<usize>> {
        let program = Program {
            base: 0,
            code: ranges(code),
        };
        program.huge_pages(hot.map(|(start, end)| start..end).as_ref())
    }

    #[test]
    fn whole_huge_pages_of_a_plain_build() {
        // The addresses of a non-PIE release build, one executable segment.
        let code = [(0xa0_a000, 0x280_a290)];
        let pages = ranges(&[(0xc0_0000, 0x280_0000)]);
        assert_eq!(moved(&code, Some((0xa0_a000, 0x280_4fc2))), pages);
        assert_eq!(moved(&code, None), pages);
    }

    #[test]
    fn only_the_hot_code_of_a_bolt_build() {
        // The same build after BOLT: the old code, then a segment with the
        // hot code from its second huge page on and the cold code behind it.
        let code = [(0xa0_a000, 0x280_a290), (0x3c0_0000, 0x48e_c884)];
        assert_eq!(
            moved(&code, Some((0x3e0_0000, 0x412_e05a))),
            ranges(&[(0x3e0_0000, 0x420_0000)])
        );
        assert_eq!(
            moved(&code, None),
            ranges(&[(0xc0_0000, 0x280_0000), (0x3c0_0000, 0x480_0000)])
        );
    }

    #[test]
    fn code_smaller_than_a_huge_page_stays() {
        let code = [(0x1000, 0x20_0000)];
        assert!(moved(&code, Some((0x1000, 0x5000))).is_empty());
        assert!(moved(&code, None).is_empty());
    }

    /// An address in this program's code.
    fn own_code() -> usize {
        text_section as *const () as usize
    }

    #[test]
    fn finds_the_text_section_of_this_program() {
        let program = Program::loaded();
        let text = program.text().unwrap();
        assert!(text.contains(&own_code()));
        assert!(program.code.iter().any(|s| s.contains(&own_code())));
        assert_eq!(text_section(&File::open("/proc/self/maps").unwrap()), None);
    }

    #[test]
    fn code_runs_on_after_the_move() {
        let text = Program::loaded().text().unwrap();
        let start = own_code() - own_code() % HUGE_PAGE;
        let page = start..start + HUGE_PAGE;
        if !available() || page.start < text.start || page.end > text.end {
            return;
        }
        // SAFETY: a whole huge page of this program's `.text` section.
        assert!(unsafe { move_to_huge_pages(&page) });
        // The page is anonymous memory now, no longer the file's.
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        let line = format!("{:08x}-{:08x} r-xp 00000000 00:00 0", page.start, page.end);
        assert!(maps.lines().any(|l| l.starts_with(&line)), "{maps}");
        assert_eq!(Program::loaded().text(), Some(text));
    }
}
