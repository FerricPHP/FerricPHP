// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The address-space cap shared by the `php` and `php-cgi` binaries.

/// Caps the address space (`RLIMIT_AS`) so that runaway native code fails
/// instead of exhausting the machine's memory. C PHP has no such cap:
/// `memory_limit` bounds the script's own allocations here as there, this
/// only guards what allocates outside the request heap (libgmp, libxml2,
/// ...). The cap is [`address_space_cap`]: `FERRICPHP_MAX_AS_MB` (or legacy
/// `PHPRUST_MAX_AS_MB`) when set, else adapted to the machine.
pub(crate) fn limit_memory() {
    let override_mb = std::env::var("FERRICPHP_MAX_AS_MB")
        .or_else(|_| std::env::var("PHPRUST_MAX_AS_MB"))
        .ok()
        .and_then(|v| v.parse().ok());
    let meminfo = std::fs::read("/proc/meminfo").ok();
    let limit = address_space_cap(override_mb, meminfo.as_deref());
    let mut rl = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes the struct we pass, and setrlimit only reads
    // it; failure is harmless: the inherited limits stay in force.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_AS, &raw mut rl) != 0 {
            return;
        }
        rl = soft_cap(rl, limit);
        libc::setrlimit(libc::RLIMIT_AS, &raw const rl);
    }
}

/// The limits [`limit_memory`] sets: the soft limit lowered to `cap` (never
/// raised), the hard limit left as inherited. C PHP sets no cap, so a
/// script that raises its own limit with `posix_setrlimit()` (as
/// `Zend/tests/zend_mm_chunk_alloc_mmap_failure.phpt` does) must still be
/// able to, and `posix_getrlimit()` must report the inherited hard limit.
pub(crate) fn soft_cap(current: libc::rlimit, cap: u64) -> libc::rlimit {
    libc::rlimit {
        rlim_cur: current.rlim_cur.min(cap).min(current.rlim_max),
        rlim_max: current.rlim_max,
    }
}

/// The floor of the address-space cap, the fixed value it used to be.
const MIN_ADDRESS_SPACE_CAP: u64 = 4096 << 20;

/// The address-space cap in bytes: `override_mb` (`PHPRUST_MAX_AS_MB`)
/// verbatim when given; else the larger of 4 GiB and 75% of the machine's
/// memory plus swap (`MemTotal` + `SwapTotal` of `meminfo`, the text of
/// `/proc/meminfo`, in kB). Scripts that legitimately need a huge address
/// space then run on a machine that has the memory (ext/gmp's 2^30-bit
/// numbers take about 10 GiB, `ext/gmp/tests/gmp_setbit_long`), while a
/// runaway allocation still fails before the machine swaps itself out. An
/// unreadable or incomplete `meminfo` gives the floor.
pub(crate) fn address_space_cap(override_mb: Option<u64>, meminfo: Option<&[u8]>) -> u64 {
    if let Some(mb) = override_mb {
        return mb.saturating_mul(1 << 20);
    }
    let total_kb = meminfo.map_or(0, |m| {
        meminfo_kb(m, b"MemTotal:").saturating_add(meminfo_kb(m, b"SwapTotal:"))
    });
    let three_quarters = total_kb.saturating_mul(1024) / 4 * 3;
    three_quarters.max(MIN_ADDRESS_SPACE_CAP)
}

/// The value of the `/proc/meminfo` line starting with `key` (such as
/// `MemTotal:`), in kB; 0 when the line is absent or malformed.
pub(crate) fn meminfo_kb(meminfo: &[u8], key: &[u8]) -> u64 {
    meminfo
        .split(|&c| c == b'\n')
        .find_map(|line| {
            let rest = line.strip_prefix(key)?;
            let field = std::str::from_utf8(rest).ok()?.split_whitespace().next()?;
            field.parse().ok()
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::soft_cap;

    fn rl(cur: u64, max: u64) -> libc::rlimit {
        libc::rlimit {
            rlim_cur: cur,
            rlim_max: max,
        }
    }

    #[test]
    fn soft_cap_keeps_the_hard_limit() {
        let inf = libc::RLIM_INFINITY;
        let r = soft_cap(rl(inf, inf), 4096 << 20);
        assert_eq!((r.rlim_cur, r.rlim_max), (4096 << 20, inf));
        // A lower inherited soft limit stays; never above the hard limit.
        let r = soft_cap(rl(1 << 30, inf), 4096 << 20);
        assert_eq!((r.rlim_cur, r.rlim_max), (1 << 30, inf));
        let r = soft_cap(rl(inf, 2 << 30), 4096 << 20);
        assert_eq!((r.rlim_cur, r.rlim_max), (2 << 30, 2 << 30));
    }
}
