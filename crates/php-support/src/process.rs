// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The C library's calls about processes and descriptors that take plain
//! numbers only: whatever the numbers are, the answer is a result or an
//! `errno`, never undefined behaviour. The `libc` crate declares every
//! function `unsafe`; declared here as `safe fn` they need no `unsafe` block
//! at each caller, and are the same calls.

use libc::{c_int, c_long, c_uint, gid_t, mode_t, pid_t, uid_t};

// SAFETY: the signatures are those of the `libc` crate, and none of these
// functions has a precondition that concerns memory.
unsafe extern "C" {
    /// `getpid(2)`
    pub safe fn getpid() -> pid_t;
    /// `getppid(2)`
    pub safe fn getppid() -> pid_t;
    /// `getuid(2)`
    pub safe fn getuid() -> uid_t;
    /// `geteuid(2)`
    pub safe fn geteuid() -> uid_t;
    /// `getgid(2)`
    pub safe fn getgid() -> gid_t;
    /// `getegid(2)`
    pub safe fn getegid() -> gid_t;
    /// `setuid(2)`
    pub safe fn setuid(uid: uid_t) -> c_int;
    /// `seteuid(2)`
    pub safe fn seteuid(uid: uid_t) -> c_int;
    /// `setgid(2)`
    pub safe fn setgid(gid: gid_t) -> c_int;
    /// `setegid(2)`
    pub safe fn setegid(gid: gid_t) -> c_int;
    /// `getpgrp(2)`
    pub safe fn getpgrp() -> pid_t;
    /// `getpgid(2)`
    pub safe fn getpgid(pid: pid_t) -> pid_t;
    /// `setpgid(2)`
    pub safe fn setpgid(pid: pid_t, group: pid_t) -> c_int;
    /// `getsid(2)`
    pub safe fn getsid(pid: pid_t) -> pid_t;
    /// `setsid(2)`
    pub safe fn setsid() -> pid_t;
    /// `kill(2)`
    pub safe fn kill(pid: pid_t, signal: c_int) -> c_int;
    /// `umask(2)`
    pub safe fn umask(mask: mode_t) -> mode_t;
    /// `isatty(3)`
    pub safe fn isatty(fd: c_int) -> c_int;
    /// `usleep(3)`
    pub safe fn usleep(microseconds: c_uint) -> c_int;
    /// `sysconf(3)`
    pub safe fn sysconf(name: c_int) -> c_long;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_are_the_c_librarys() {
        assert_eq!(u32::try_from(getpid()), Ok(std::process::id()));
        assert_eq!(
            u32::try_from(getppid()),
            Ok(std::os::unix::process::parent_id())
        );
        assert_eq!(getpgid(0), getpgrp());
        assert_eq!(kill(getpid(), 0), 0);
        assert!(sysconf(libc::_SC_PAGESIZE) > 0);
        // No such option, descriptor: an error, not a crash.
        assert_eq!(sysconf(-1), -1);
        assert_eq!(isatty(-1), 0);
    }
}
