// buzzs-rust-php-project - Copyright (c) 2026 Aleks <al-git001@none.at>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The heap is never marked `MADV_HUGEPAGE` (mimalloc marks its arenas by
//! default), and `PR_SET_THP_DISABLE` is left alone.
#![cfg(target_os = "linux")]
/// The `VmFlags` of the mapping in `/proc/self/smaps` that contains `addr`.
fn vm_flags(addr: usize) -> String {
    let smaps = std::fs::read_to_string("/proc/self/smaps").unwrap();
    let mut inside = false;
    for line in smaps.lines() {
        if let Some((range, _)) = line.split_once(' ') {
            if let Some((a, b)) = range.split_once('-') {
                if let (Ok(a), Ok(b)) = (usize::from_str_radix(a, 16), usize::from_str_radix(b, 16))
                {
                    inside = a <= addr && addr < b;
                    continue;
                }
            }
        }
        if inside {
            if let Some(flags) = line.strip_prefix("VmFlags:") {
                return flags.trim().to_string();
            }
        }
    }
    panic!("no mapping holds {addr:#x}");
}

#[test]
fn the_heap_mapping_has_no_huge_page_advice() {
    let _memlimit_guard = crate::lock();
    let block = Box::new([0u8; 64]);
    let flags = vm_flags(block.as_ptr() as usize);
    // `nh` would mean that the mapping had the advice and lost it again.
    assert!(!flags.split(' ').any(|f| f == "hg" || f == "nh"), "{flags}");
    // SAFETY: PR_GET_THP_DISABLE only reads a flag of this process.
    let disabled = unsafe { libc::prctl(libc::PR_GET_THP_DISABLE, 0, 0, 0, 0) };
    assert_eq!(disabled, 0, "programs started with exec would inherit it");
}
