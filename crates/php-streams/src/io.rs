// Derived from php-src main/io/php_io.c, main/io/php_io_copy_linux.c, main/php_io.h,
// main/io/php_io_internal.h, main/io/php_io_linux.h, main/io/php_io_generic.h.
// Similarity metric to original: 24%
//   Copyright © The PHP Group and Contributors. Authors: Jakub Zelenka <bukka@php.net>
//   Copyright (c) The PHP Group. Authors: Jakub Zelenka <bukka@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Descriptor-level copies (`php_io_copy()`), which
//! `_php_stream_copy_to_stream_ex()` uses between streams whose
//! descriptors it may read and write directly: on Linux, `copy_file_range()`
//! from file to file, `sendfile()` from a file to a socket or pipe, and
//! `splice()` from a pipe, or from a socket through a pipe; a 64 KiB
//! `read()`/`write()` loop where the kernel refuses them, and on other
//! systems.

#[cfg(target_os = "linux")]
use std::cmp::Ordering;
use std::os::fd::RawFd;
use std::time::Duration;

use crate::sys;

/// `PHP_IO_COPY_ALL`: copy until the source ends.
pub const COPY_ALL: usize = usize::MAX;

/// `PHP_IO_COPY_BUFSIZE`: the buffer of the user-space copy loops, larger
/// than the stream layer's 8 KiB chunk to cut the number of system calls.
const COPY_BUFSIZE: usize = 64 * 1024;

/// `php_io_fd_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FdType {
    /// `PHP_IO_FD_FILE`.
    File,
    /// `PHP_IO_FD_SOCKET`.
    Socket,
    /// `PHP_IO_FD_PIPE`.
    Pipe,
}

/// `php_io_fd`: a stream's descriptor as its `PHP_STREAM_AS_FD_FOR_COPY`
/// cast gives it.
#[derive(Debug, Clone, Copy)]
pub struct IoFd {
    /// `fd` / `socket`.
    pub fd: RawFd,
    /// `fd_type`.
    pub fd_type: FdType,
    /// `timeout`: how long a blocking socket source waits for data (`None`:
    /// without a limit).
    pub timeout: Option<Duration>,
    /// `is_blocked`.
    pub is_blocked: bool,
}

impl IoFd {
    /// A plain file's or pipe's descriptor (`php_stdiop_cast()`: no
    /// timeout, not blocked).
    #[must_use]
    pub fn file(fd: RawFd, is_pipe: bool) -> Self {
        IoFd {
            fd,
            fd_type: if is_pipe { FdType::Pipe } else { FdType::File },
            timeout: None,
            is_blocked: false,
        }
    }

    /// A socket's descriptor (`php_sockop_cast()`), with the stream's
    /// timeout and blocking mode.
    #[must_use]
    pub fn socket(fd: RawFd, timeout: Option<Duration>, is_blocked: bool) -> Self {
        IoFd {
            fd,
            fd_type: FdType::Socket,
            timeout,
            is_blocked,
        }
    }
}

/// `php_io_copy()`: copies up to `maxlen` bytes ([`COPY_ALL`] for all)
/// from `src` to `dest`. Returns whether it succeeded and the bytes it
/// moved (`*copied`), which a failure may leave above 0.
#[must_use]
pub fn copy(src: &IoFd, dest: &IoFd, maxlen: usize) -> (bool, usize) {
    #[cfg(target_os = "linux")]
    {
        linux_copy(src, dest, maxlen)
    }
    #[cfg(not(target_os = "linux"))]
    {
        generic_copy(src, dest, maxlen)
    }
}

/// `read()` retried on `EINTR`.
fn read_retrying(fd: RawFd, buf: &mut [u8]) -> isize {
    loop {
        let n = sys::fd_read(fd, buf);
        if n >= 0 || sys::last_errno() != libc::EINTR {
            return n;
        }
    }
}

/// `write()` retried on `EINTR`.
fn write_retrying(fd: RawFd, buf: &[u8]) -> isize {
    loop {
        let n = sys::fd_write(fd, buf);
        if n >= 0 || sys::last_errno() != libc::EINTR {
            return n;
        }
    }
}

/// A byte count the kernel returned (never negative where it is used).
fn count(n: isize) -> usize {
    usize::try_from(n).unwrap_or(0)
}

/// Writes all of `buf` to `fd`, adding what it wrote to `total`; false
/// when a write fails or writes nothing.
fn write_all(fd: RawFd, mut buf: &[u8], total: &mut usize) -> bool {
    while !buf.is_empty() {
        let n = write_retrying(fd, buf);
        if n <= 0 {
            return false;
        }
        *total += count(n);
        buf = &buf[count(n)..];
    }
    true
}

/// The `read()`/`write()` loop of `php_io_generic_copy_fallback()` and,
/// with `wait` (the source, whose data a blocking socket waits for
/// first), `php_io_generic_copy()`.
// On the stack, as C's `char buf[PHP_IO_COPY_BUFSIZE]`: a heap buffer
// would count in `memory_get_usage()` while the copy runs.
#[allow(clippy::large_stack_arrays)]
fn rw_copy(src: RawFd, dest: RawFd, maxlen: usize, wait: Option<&IoFd>) -> (bool, usize) {
    let mut buf = [0u8; COPY_BUFSIZE];
    let mut total = 0usize;
    let mut remaining = maxlen;
    while remaining > 0 {
        if let Some(fd) = wait {
            match wait_for_data(fd) {
                // The stream's timeout ran out.
                0 => break,
                r if r < 0 => return (false, total),
                _ => {}
            }
        }
        let to_read = remaining.min(buf.len());
        let n = read_retrying(src, &mut buf[..to_read]);
        if n < 0 {
            return (false, total);
        }
        if n == 0 {
            break;
        }
        if !write_all(dest, &buf[..count(n)], &mut total) {
            return (false, total);
        }
        if maxlen != COPY_ALL {
            remaining -= count(n);
        }
    }
    (true, total)
}

/// `php_io_generic_copy_fallback()`: the `read()`/`write()` loop.
fn generic_copy_fallback(src: RawFd, dest: RawFd, maxlen: usize) -> (bool, usize) {
    rw_copy(src, dest, maxlen, None)
}

/// `php_io_generic_copy()`: the `read()`/`write()` loop, which waits for a
/// blocking socket source's data as long as the stream's timeout.
#[cfg(not(target_os = "linux"))]
fn generic_copy(src: &IoFd, dest: &IoFd, maxlen: usize) -> (bool, usize) {
    rw_copy(src.fd, dest.fd, maxlen, Some(src))
}

/// `php_io_generic_wait_for_data()` / `php_io_linux_wait_for_data()`: for a
/// blocking socket, waits until data is there or the timeout ends; >0
/// ready, 0 timed out, <0 failed. Other descriptors are always ready.
fn wait_for_data(fd: &IoFd) -> i32 {
    if fd.fd_type != FdType::Socket || !fd.is_blocked {
        return 1;
    }
    // `php_tvtoto()`; a stream without a timeout waits as long as it takes.
    let timeout_ms = fd
        .timeout
        .map_or(-1, |t| i32::try_from(t.as_millis()).unwrap_or(i32::MAX));
    loop {
        let ret = sys::poll_in(fd.fd, timeout_ms);
        if ret != -1 || sys::last_errno() != libc::EINTR {
            return ret;
        }
    }
}

/// The most one call asks the kernel for (`SSIZE_MAX`).
#[cfg(target_os = "linux")]
const SSIZE_MAX: usize = isize::MAX.unsigned_abs();

/// `php_io_linux_copy_file_to_file()`: `copy_file_range()`, or the
/// fallback loop when the kernel cannot copy between the two files
/// (`EINVAL`, `EXDEV`, `ENOSYS`, `EIO`) before any byte moved.
#[cfg(target_os = "linux")]
fn copy_file_to_file(src: RawFd, dest: RawFd, maxlen: usize) -> (bool, usize) {
    let mut total = 0usize;
    let mut remaining = maxlen;
    while remaining > 0 {
        let n = sys::copy_file_range(src, dest, remaining.min(SSIZE_MAX));
        match n.cmp(&0) {
            Ordering::Greater => {
                total += count(n);
                if maxlen != COPY_ALL {
                    remaining -= count(n);
                }
            }
            Ordering::Equal => break,
            Ordering::Less => {
                match sys::last_errno() {
                    libc::EINVAL | libc::EXDEV | libc::ENOSYS | libc::EIO => {
                        if total == 0 {
                            return generic_copy_fallback(src, dest, maxlen);
                        }
                    }
                    _ => return (false, total),
                }
                break;
            }
        }
    }
    if total > 0 {
        return (true, total);
    }
    generic_copy_fallback(src, dest, maxlen)
}

/// `php_io_linux_sendfile()`: `sendfile()` from a file to a socket or a
/// pipe, or the fallback loop when the kernel refuses it (`EINVAL`,
/// `ENOSYS`) before any byte moved.
#[cfg(target_os = "linux")]
fn sendfile(src: RawFd, dest: RawFd, maxlen: usize) -> (bool, usize) {
    let mut total = 0usize;
    let mut remaining = maxlen;
    while remaining > 0 {
        let n = sys::sendfile(dest, src, remaining.min(SSIZE_MAX));
        match n.cmp(&0) {
            Ordering::Greater => {
                total += count(n);
                if maxlen != COPY_ALL {
                    remaining -= count(n);
                }
            }
            Ordering::Equal => break,
            Ordering::Less => {
                match sys::last_errno() {
                    libc::EINTR => continue,
                    libc::EINVAL | libc::ENOSYS => {
                        if total == 0 {
                            return generic_copy_fallback(src, dest, maxlen);
                        }
                    }
                    libc::EAGAIN => {}
                    _ => return (false, total),
                }
                break;
            }
        }
    }
    if total > 0 {
        return (true, total);
    }
    generic_copy_fallback(src, dest, maxlen)
}

/// `PHP_IO_PIPE_SIZE`: the pipe between a socket and the destination is
/// enlarged so that each splice moves more (capped by
/// `/proc/sys/fs/pipe-max-size`, 1 MiB by default).
#[cfg(target_os = "linux")]
const PIPE_SIZE: i32 = 1 << 20;

/// `PHP_IO_SPLICE_MAX`: the kernel's `MAX_RW_COUNT`; a larger length fails
/// with `EINVAL` once a file destination is at a non-zero offset.
#[cfg(target_os = "linux")]
const SPLICE_MAX: usize = 0x7fff_f000;

/// `php_io_linux_out_flags()`: `SPLICE_F_MORE` corks a socket destination
/// as `MSG_MORE` does, so that the kernel sends full segments.
#[cfg(target_os = "linux")]
fn out_flags(dest: &IoFd) -> u32 {
    if dest.fd_type == FdType::Socket {
        libc::SPLICE_F_MORE
    } else {
        0
    }
}

/// `php_io_linux_socket_uncork()`: sends the last partial segment
/// `SPLICE_F_MORE` held back, which the kernel would otherwise keep until
/// its cork timer (up to 200 ms) ends or the socket is next used.
#[cfg(target_os = "linux")]
fn socket_uncork(dest: &IoFd, total: usize) {
    if dest.fd_type == FdType::Socket && total > 0 {
        sys::tcp_uncork(dest.fd);
    }
}

/// `php_io_linux_splice_from_pipe()`: `splice()` from a pipe straight to
/// the destination, or the fallback loop when the first one fails.
#[cfg(target_os = "linux")]
fn splice_from_pipe(src: &IoFd, dest: &IoFd, maxlen: usize) -> (bool, usize) {
    let flags = out_flags(dest);
    let mut total = 0usize;
    let mut remaining = maxlen;
    let mut ok = true;
    while remaining > 0 {
        match wait_for_data(src) {
            0 => break,
            r if r < 0 => {
                ok = false;
                break;
            }
            _ => {}
        }
        let n = sys::splice(src.fd, dest.fd, remaining.min(SPLICE_MAX), flags);
        match n.cmp(&0) {
            Ordering::Greater => {
                total += count(n);
                if maxlen != COPY_ALL {
                    remaining -= count(n);
                }
            }
            Ordering::Equal => break,
            Ordering::Less => {
                if total == 0 {
                    return generic_copy_fallback(src.fd, dest.fd, maxlen);
                }
                ok = false;
                break;
            }
        }
    }
    socket_uncork(dest, total);
    (ok, total)
}

/// `php_io_linux_splice_via_pipe()`: `splice()` from a socket into a pipe
/// and from the pipe to the destination; what the destination refuses to
/// take from the pipe is written with `read()`/`write()` before the copy
/// fails.
#[cfg(target_os = "linux")]
fn splice_via_pipe(src: &IoFd, dest: &IoFd, maxlen: usize) -> (bool, usize) {
    use std::os::fd::AsRawFd;
    let flags = out_flags(dest);
    let Some((rd, wr)) = sys::pipe() else {
        return generic_copy_fallback(src.fd, dest.fd, maxlen);
    };
    let (rd_fd, wr_fd) = (rd.as_raw_fd(), wr.as_raw_fd());
    sys::set_pipe_size(wr_fd, PIPE_SIZE);
    let mut total = 0usize;
    let mut remaining = maxlen;
    let mut ok = true;
    'copy: while remaining > 0 {
        match wait_for_data(src) {
            // The stream's timeout ran out.
            0 => break,
            r if r < 0 => {
                ok = false;
                break;
            }
            _ => {}
        }
        let in_pipe = sys::splice(src.fd, wr_fd, remaining.min(SSIZE_MAX), 0);
        if in_pipe < 0 {
            if total == 0 {
                drop((rd, wr));
                return generic_copy_fallback(src.fd, dest.fd, maxlen);
            }
            ok = false;
            break;
        }
        if in_pipe == 0 {
            break;
        }
        let mut pipe_remaining = count(in_pipe);
        while pipe_remaining > 0 {
            let out = sys::splice(rd_fd, dest.fd, pipe_remaining, flags);
            if out <= 0 {
                // The destination refused the splice: what already sits in
                // the pipe goes with a plain read/write loop, then the copy
                // fails.
                let mut drain = [0u8; 1024];
                while pipe_remaining > 0 {
                    let to_drain = pipe_remaining.min(drain.len());
                    let drained = read_retrying(rd_fd, &mut drain[..to_drain]);
                    if drained <= 0 {
                        break;
                    }
                    let mut written = 0usize;
                    if !write_all(dest.fd, &drain[..count(drained)], &mut written) {
                        total += written;
                        ok = false;
                        break 'copy;
                    }
                    pipe_remaining -= written;
                    total += written;
                }
                ok = false;
                break 'copy;
            }
            pipe_remaining -= count(out);
            total += count(out);
        }
        if maxlen != COPY_ALL {
            remaining -= count(in_pipe);
        }
    }
    drop((rd, wr));
    socket_uncork(dest, total);
    (ok, total)
}

/// `php_io_linux_copy()`: the kernel copy for the two descriptors' kinds.
#[cfg(target_os = "linux")]
fn linux_copy(src: &IoFd, dest: &IoFd, maxlen: usize) -> (bool, usize) {
    match (src.fd_type, dest.fd_type) {
        (FdType::File, FdType::File) => copy_file_to_file(src.fd, dest.fd, maxlen),
        (FdType::File, FdType::Socket | FdType::Pipe) => sendfile(src.fd, dest.fd, maxlen),
        (FdType::Pipe, _) => splice_from_pipe(src, dest, maxlen),
        (FdType::Socket, _) => splice_via_pipe(src, dest, maxlen),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::fd::AsRawFd;

    fn temp_with(data: &[u8]) -> std::fs::File {
        let mut f = tempfile_in_target();
        f.write_all(data).unwrap();
        f.seek(SeekFrom::Start(0)).unwrap();
        f
    }

    fn tempfile_in_target() -> std::fs::File {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("php-io-{}-{n}", std::process::id()));
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        std::fs::remove_file(&path).unwrap();
        f
    }

    fn contents(f: &mut std::fs::File) -> Vec<u8> {
        f.seek(SeekFrom::Start(0)).unwrap();
        let mut v = Vec::new();
        f.read_to_end(&mut v).unwrap();
        v
    }

    /// File to file: `copy_file_range()` moves both offsets, as the
    /// stream positions expect; a limit stops it there.
    #[test]
    fn file_to_file_moves_both_offsets() {
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let mut src = temp_with(&data);
        let mut dest = tempfile_in_target();
        let (s, d) = (
            IoFd::file(src.as_raw_fd(), false),
            IoFd::file(dest.as_raw_fd(), false),
        );
        assert_eq!(copy(&s, &d, 70_000), (true, 70_000));
        assert_eq!(src.stream_position().unwrap(), 70_000);
        assert_eq!(dest.stream_position().unwrap(), 70_000);
        assert_eq!(copy(&s, &d, COPY_ALL), (true, 130_000));
        assert_eq!(copy(&s, &d, COPY_ALL), (true, 0));
        assert_eq!(contents(&mut dest), data);
    }

    /// File to pipe (`sendfile()`) and pipe to file (`splice()`).
    #[test]
    fn through_a_pipe() {
        let data: Vec<u8> = (0..50_000u32).map(|i| (i % 13) as u8).collect();
        let src = temp_with(&data);
        let (rd, wr) = sys::pipe().unwrap();
        let mut dest = tempfile_in_target();
        let into = copy(
            &IoFd::file(src.as_raw_fd(), false),
            &IoFd::file(wr.as_raw_fd(), true),
            COPY_ALL,
        );
        assert_eq!(into, (true, 50_000));
        drop(wr);
        let out = copy(
            &IoFd::file(rd.as_raw_fd(), true),
            &IoFd::file(dest.as_raw_fd(), false),
            COPY_ALL,
        );
        assert_eq!(out, (true, 50_000));
        assert_eq!(contents(&mut dest), data);
    }

    /// A socket source: `splice()` through a pipe until the peer closes;
    /// a blocking one with nothing to read waits only as long as its
    /// timeout, and the copy succeeds with what it moved.
    #[test]
    fn from_a_socket() {
        let (mut a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        a.write_all(b"hello socket").unwrap();
        let mut dest = tempfile_in_target();
        let src = IoFd::socket(b.as_raw_fd(), Some(Duration::from_millis(50)), true);
        let d = IoFd::file(dest.as_raw_fd(), false);
        assert_eq!(copy(&src, &d, COPY_ALL), (true, 12));
        drop(a);
        assert_eq!(copy(&src, &d, COPY_ALL), (true, 0));
        assert_eq!(contents(&mut dest), b"hello socket");
    }

    /// A destination not open for writing: `copy_file_range()` fails
    /// (`EBADF`, no fallback for it) and the copy fails having moved
    /// nothing.
    #[test]
    fn a_failed_write_fails_the_copy() {
        let src = temp_with(b"abc");
        let ro = std::fs::File::open("/dev/null").unwrap();
        let r = copy(
            &IoFd::file(src.as_raw_fd(), false),
            &IoFd::file(ro.as_raw_fd(), false),
            COPY_ALL,
        );
        assert_eq!(r, (false, 0));
    }
}
