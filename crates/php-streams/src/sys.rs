// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Thin wrappers over the few POSIX calls std does not expose.
//!
//! All `unsafe` code of the crate lives in this module. Each block carries a
//! `SAFETY:` comment; the wrappers themselves are safe to call.

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Current Unix epoch time in seconds (`time(NULL)`).
#[inline]
pub fn unix_time() -> i64 {
    // SAFETY: `time(NULL)` has no memory-safety preconditions.
    #[allow(clippy::unnecessary_cast, clippy::cast_lossless)]
    let t = unsafe { libc::time(std::ptr::null_mut()) } as i64;
    t
}

/// The `MDTM` time conversion of the `ftp://` wrapper's `url_stat`
/// (`ext/standard/ftp_fopen_wrapper.c`): the broken-down UTC time
/// `[year, month (1-12), day, hour, minute, second]` corrected by the
/// current offset between `mktime(gmtime(now))` and `now`, then passed
/// through `mktime()` (local time, DST from the corrected `gmtime`).
/// `None` when `gmtime_r()` fails.
pub fn ftp_mdtm_mktime(fields: [i32; 6]) -> Option<i64> {
    // SAFETY: `time(NULL)` only returns the clock.
    let stamp = unsafe { libc::time(std::ptr::null_mut()) };
    // SAFETY: `libc::tm` is plain old data; all-zero is a valid value.
    let mut gmt: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers reference live, properly aligned locals.
    if unsafe { libc::gmtime_r(&raw const stamp, &raw mut gmt) }.is_null() {
        return None;
    }
    gmt.tm_isdst = -1;
    // SAFETY: `gmt` is a valid, initialised `tm` that mktime may normalise.
    let local = unsafe { libc::mktime(&raw mut gmt) };
    // SAFETY: `libc::tm` is plain old data; all-zero is a valid value.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = fields[0].wrapping_sub(1900);
    tm.tm_mon = fields[1].wrapping_sub(1);
    tm.tm_mday = fields[2];
    tm.tm_hour = fields[3];
    tm.tm_min = fields[4];
    // `tm.tm_sec += (long)(stamp - mktime(gmt))` stores into an int.
    #[allow(clippy::cast_possible_truncation)]
    let offset = stamp.wrapping_sub(local) as i32;
    tm.tm_sec = fields[5].wrapping_add(offset);
    tm.tm_isdst = gmt.tm_isdst;
    // SAFETY: `tm` is a valid, initialised `tm` that mktime may normalise.
    Some(unsafe { libc::mktime(&raw mut tm) })
}

/// Returns `strerror(errno)` (the text PHP prints after "Failed to open
/// stream: ").
pub fn strerror(errno: i32) -> String {
    let mut buf = [0 as libc::c_char; 256];
    // SAFETY: `buf` is a valid writable buffer of the given length; the XSI
    // strerror_r always NUL-terminates on success.
    let rc = unsafe { libc::strerror_r(errno, buf.as_mut_ptr(), buf.len()) };
    if rc != 0 {
        return format!("Unknown error {errno}");
    }
    // SAFETY: strerror_r succeeded, so `buf` holds a NUL-terminated string.
    let s = unsafe { CStr::from_ptr(buf.as_ptr()) };
    s.to_string_lossy().into_owned()
}

/// The errno of an `io::Error` (EIO when unknown).
pub fn errno_of(err: &io::Error) -> i32 {
    err.raw_os_error().unwrap_or(libc::EIO)
}

/// `strerror()` of an `io::Error`.
pub fn error_text(err: &io::Error) -> String {
    strerror(errno_of(err))
}

/// Sets the calling thread's `errno`.
pub fn set_errno(e: i32) {
    // SAFETY: __errno_location() returns the calling thread's errno slot,
    // valid for the thread's lifetime.
    unsafe {
        *libc::__errno_location() = e;
    }
}

/// The calling thread's `errno`.
pub fn last_errno() -> i32 {
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn cpath(path: &[u8]) -> io::Result<CString> {
    #[cfg(feature = "zts")]
    let resolved = php_support::vcwd::resolve_bytes(path);
    #[cfg(feature = "zts")]
    let path = resolved.as_slice();
    CString::new(path).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
}

/// Takes ownership of a raw file descriptor.
///
/// Used for the CLI standard streams (`php://stdin` on first open uses fd 0
/// itself, so closing the stream closes fd 0 exactly like PHP).
pub fn file_from_fd(fd: RawFd) -> File {
    // SAFETY: callers pass descriptors that are open and that the resulting
    // File is allowed to own (freshly dup()ed or the process' standard fds
    // which PHP likewise closes on fclose()).
    unsafe { File::from_raw_fd(fd) }
}

/// Bytes collected by [`Stream::copy_to`](crate::stream::Stream::copy_to):
/// a `Vec`, or the caller's own string buffer, which a file is then read
/// into with nothing zeroed first and no copy after.
pub trait ByteBuf {
    /// Room for `additional` more bytes; `false`, with nothing allocated,
    /// when `memory_limit` does not allow them.
    fn reserve(&mut self, additional: usize) -> bool;

    /// Number of bytes stored so far.
    fn len(&self) -> usize;

    /// Whether no bytes are stored.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Truncates to at most `len` bytes.
    fn truncate(&mut self, len: usize);

    /// The free room after the bytes.
    fn spare(&mut self) -> &mut [MaybeUninit<u8>];

    /// Counts the first `n` bytes of [`spare`](Self::spare) in.
    ///
    /// # Safety
    /// They are within it and initialised.
    unsafe fn advance(&mut self, n: usize);

    /// Appends `b`.
    fn push(&mut self, b: &[u8]);

    /// Removes the last `n` bytes and returns them.
    fn take_tail(&mut self, n: usize) -> Vec<u8>;
}

/// Whether `memory_limit` allows a block of `n` bytes; when not, the
/// violation is recorded for the VM to raise.
pub fn memory_allows(n: usize) -> bool {
    php_memlimit::try_reserve(n).is_ok()
}

/// Runs `f` with what it allocates and frees, net, left out of
/// `memory_get_usage()` when `persistent`: a persistent stream's filters
/// (`php_stream_filter_alloc(.., persistent)`), their data and buckets are
/// `pemalloc(.., 1)`ed in C, outside the Zend heap.
pub fn persistent_if<R>(persistent: bool, f: impl FnOnce() -> R) -> R {
    if persistent {
        php_memlimit::persistent(f)
    } else {
        f()
    }
}

impl ByteBuf for Vec<u8> {
    fn reserve(&mut self, additional: usize) -> bool {
        crate::util::reserve_more(self, additional)
    }

    fn len(&self) -> usize {
        Vec::len(self)
    }

    fn truncate(&mut self, len: usize) {
        Vec::truncate(self, len);
    }

    fn spare(&mut self) -> &mut [MaybeUninit<u8>] {
        self.spare_capacity_mut()
    }

    unsafe fn advance(&mut self, n: usize) {
        // SAFETY: the caller's: `n` more bytes within the capacity are
        // initialised.
        unsafe { self.set_len(self.len() + n) }
    }

    fn push(&mut self, b: &[u8]) {
        self.extend_from_slice(b);
    }

    fn take_tail(&mut self, n: usize) -> Vec<u8> {
        self.split_off(Vec::len(self).saturating_sub(n))
    }
}

/// Exposes a [`ByteBuf`] as a [`FilterSink`](crate::filter::FilterSink) so
/// native filters can write directly into a `Vec<u8>` or `ZStrBuilder`.
pub(crate) struct ByteBufSink<'a> {
    out: &'a mut dyn ByteBuf,
    /// Prefix of `out.spare()` already zero-initialised (invalidated on
    /// reallocation or rollback).
    zeroed: usize,
}

impl<'a> ByteBufSink<'a> {
    pub(crate) fn new(out: &'a mut dyn ByteBuf) -> Self {
        Self { out, zeroed: 0 }
    }
}

impl crate::filter::FilterSink for ByteBufSink<'_> {
    fn reserve_spare(&mut self, min: usize) -> Option<&mut [u8]> {
        if self.out.spare().len() < min {
            if !self.out.reserve(min) {
                return None;
            }
            self.zeroed = 0;
        }
        let spare = self.out.spare();
        if spare.len() < min {
            return None;
        }
        if self.zeroed < min {
            // SAFETY: `self.zeroed < min <= spare.len()`, so the range
            // `self.zeroed..min` lies inside the allocated spare capacity.
            unsafe {
                std::ptr::write_bytes(spare.as_mut_ptr().add(self.zeroed), 0, min - self.zeroed);
            }
            self.zeroed = min;
        }
        // SAFETY: the first `min` bytes of `spare` are initialised and
        // properly aligned for `u8`.
        Some(unsafe { std::slice::from_raw_parts_mut(spare.as_mut_ptr().cast::<u8>(), min) })
    }

    fn commit(&mut self, n: usize) {
        let take = n.min(self.zeroed);
        // SAFETY: `take <= self.zeroed`, and those `take` bytes at the start
        // of `self.out.spare()` were initialised in `reserve_spare`.
        unsafe { self.out.advance(take) };
        self.zeroed -= take;
    }

    fn len(&self) -> usize {
        self.out.len()
    }

    fn rollback(&mut self, saved: usize) {
        self.out.truncate(saved);
        self.zeroed = 0;
    }
}

/// Reads up to `n` bytes directly into `out`'s spare capacity via `f`,
/// avoiding an intermediate `Vec<u8>` allocation and copy.
pub(crate) fn read_with_bytebuf(
    out: &mut dyn ByteBuf,
    n: usize,
    f: impl FnOnce(&mut [u8]) -> Result<usize, crate::stream::OpFailed>,
) -> Result<usize, crate::stream::OpFailed> {
    if !out.reserve(n) {
        return Err(crate::stream::OpFailed);
    }
    let spare = out.spare();
    let take = n.min(spare.len());
    // SAFETY: `spare.as_mut_ptr()` points to `take` writable bytes;
    // zero-initialising them makes the slice valid as `&mut [u8]`.
    let buf = unsafe {
        std::ptr::write_bytes(spare.as_mut_ptr(), 0, take);
        std::slice::from_raw_parts_mut(spare.as_mut_ptr().cast::<u8>(), take)
    };
    let got = f(buf)?;
    let got = got.min(take);
    // SAFETY: `got <= take` bytes at the start of `spare` were initialised
    // above and populated by `f`.
    unsafe { out.advance(got) };
    Ok(got)
}

/// `read(2)` of up to `n` bytes of `file` into the free room of `out`.
pub fn read_into(file: &File, out: &mut dyn ByteBuf, n: usize) -> io::Result<usize> {
    let room = out.spare();
    let n = n.min(room.len()).min(isize::MAX.unsigned_abs());
    // SAFETY: the descriptor is open while `file` lives, and `room` has `n`
    // writable bytes.
    let r = unsafe { libc::read(file.as_raw_fd(), room.as_mut_ptr().cast(), n) };
    let Ok(r) = usize::try_from(r) else {
        return Err(io::Error::last_os_error());
    };
    // SAFETY: the kernel wrote `r <= n` bytes there.
    unsafe { out.advance(r) };
    Ok(r)
}

/// `dup(fd)`.
pub fn dup(fd: RawFd) -> io::Result<RawFd> {
    // SAFETY: dup has no memory-safety preconditions.
    let r = unsafe { libc::dup(fd) };
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(r)
    }
}

/// `getdtablesize()`.
pub fn dtablesize() -> i64 {
    #[cfg(not(target_os = "emscripten"))]
    {
        // SAFETY: getdtablesize has no preconditions.
        i64::from(unsafe { libc::getdtablesize() })
    }
    #[cfg(target_os = "emscripten")]
    {
        #[allow(clippy::useless_conversion)]
        let n = i64::from(php_support::process::sysconf(libc::_SC_OPEN_MAX));
        if n > 0 {
            n
        } else {
            1024
        }
    }
}

/// `flock(fd, op)`.
pub fn flock(fd: RawFd, op: i32) -> io::Result<()> {
    // SAFETY: flock has no memory-safety preconditions.
    let r = unsafe { libc::flock(fd, op) };
    if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `flock` operation constants.
pub const LOCK_SH: i32 = libc::LOCK_SH;
/// Exclusive lock.
pub const LOCK_EX: i32 = libc::LOCK_EX;
/// Non-blocking.
pub const LOCK_NB: i32 = libc::LOCK_NB;
/// Unlock.
pub const LOCK_UN: i32 = libc::LOCK_UN;
/// `EWOULDBLOCK`.
pub const EWOULDBLOCK: i32 = libc::EWOULDBLOCK;

static UMASK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `umask(mask)`, returning the previous mask.
pub fn umask(mask: u32) -> u32 {
    let _g = UMASK_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    php_support::process::umask(mask as libc::mode_t)
}

/// Gives the calling thread a umask of its own, so that a `umask()` of one
/// thread's request does not change the files another one creates. Where the
/// system refuses it (a container's seccomp filter), the umask stays the
/// process's, as in C's ZTS builds. The working directory becomes the
/// thread's own too (`chdir()` does not use the system's there, see
/// `php_support::vcwd`).
pub fn own_umask() -> bool {
    #[cfg(target_os = "linux")]
    // SAFETY: CLONE_FS only detaches this thread's umask, working and root
    // directory from the other threads'.
    return unsafe { libc::unshare(libc::CLONE_FS) == 0 };
    #[cfg(not(target_os = "linux"))]
    false
}

/// Reads the current umask without changing it.
pub fn current_umask() -> u32 {
    let _g = UMASK_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Held under UMASK_LOCK so no concurrent thread observes the temporary
    // mask.
    let old = php_support::process::umask(0o022);
    php_support::process::umask(old);
    old
}

/// `isatty(fd)`.
pub fn isatty(fd: RawFd) -> bool {
    php_support::process::isatty(fd) == 1
}

/// Returns whether `O_NONBLOCK` is clear (i.e. the fd blocks).
pub fn is_blocking(fd: RawFd) -> io::Result<bool> {
    // SAFETY: F_GETFL takes no pointer argument.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL, 0) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(flags & libc::O_NONBLOCK == 0)
}

/// Sets or clears `O_NONBLOCK`; returns the previous blocking state.
pub fn set_blocking(fd: RawFd, blocking: bool) -> io::Result<bool> {
    // SAFETY: F_GETFL takes no pointer argument.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL, 0) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let old = flags & libc::O_NONBLOCK == 0;
    let new = if blocking {
        flags & !libc::O_NONBLOCK
    } else {
        flags | libc::O_NONBLOCK
    };
    // SAFETY: F_SETFL takes an integer argument.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, new) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(old)
}

/// Calls `f` with `path` as a C string on the stack, and tells whether it
/// returned 0: the common path is short, and as `cpath` gives it unless a
/// relative one is resolved against the thread's working directory
/// (`zts`). `None`, `f` not called, for any other.
#[inline]
fn with_short_path(
    path: &[u8],
    f: impl FnOnce(*const libc::c_char) -> i32,
) -> Option<io::Result<()>> {
    const ROOM: usize = 256;
    if path.len() >= ROOM || (cfg!(feature = "zts") && path.first() != Some(&b'/')) {
        return None;
    }
    if crate::util::has_nul(path) {
        return Some(Err(io::Error::from_raw_os_error(libc::EINVAL)));
    }
    let mut buf = [std::mem::MaybeUninit::<u8>::uninit(); ROOM];
    let p = buf.as_mut_ptr().cast::<u8>();
    // SAFETY: `path` and a NUL fit; `f` reads up to that.
    let r = unsafe {
        std::ptr::copy_nonoverlapping(path.as_ptr(), p, path.len());
        p.add(path.len()).write(0);
        f(p.cast())
    };
    Some(if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    })
}

/// `read` of the `stat()` of a path [`with_short_path`] takes (`None` for
/// any other), in the buffer `stat()` filled: `std::fs::metadata` fills one
/// from `statx()` and moves it.
#[inline]
pub(crate) fn stat<R>(path: &[u8], read: impl FnOnce(&libc::stat) -> R) -> Option<io::Result<R>> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: the path is NUL-terminated, the buffer is a `struct stat`.
    let r = with_short_path(path, |p| unsafe { libc::stat(p, st.as_mut_ptr()) })?;
    // SAFETY: `stat()` returned 0: it filled the buffer.
    Some(r.map(|()| read(unsafe { st.assume_init_ref() })))
}

/// `access(path, mode)`. A short path is made NUL-terminated on the stack
/// (`file_exists()` and the `is_*()` checks call this for every file).
pub fn access(path: &[u8], mode: i32) -> io::Result<()> {
    // SAFETY: the path is NUL-terminated.
    if let Some(r) = with_short_path(path, |p| unsafe { libc::access(p, mode) }) {
        return r;
    }
    let c = cpath(path)?;
    // SAFETY: `c` is a valid NUL-terminated string.
    if unsafe { libc::access(c.as_ptr(), mode) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `access()` mode bits.
pub const R_OK: i32 = libc::R_OK;
/// Write permission.
pub const W_OK: i32 = libc::W_OK;
/// Execute permission.
pub const X_OK: i32 = libc::X_OK;
/// Existence.
pub const F_OK: i32 = libc::F_OK;

/// `utime(path, {atime, mtime})`; `None` sets both to now.
pub fn utime(path: &[u8], times: Option<(i64, i64)>) -> io::Result<()> {
    let c = cpath(path)?;
    let r = match times {
        Some((atime, mtime)) => {
            let buf = libc::utimbuf {
                actime: atime as libc::time_t,
                modtime: mtime as libc::time_t,
            };
            // SAFETY: valid C string and a valid utimbuf pointer.
            unsafe { libc::utime(c.as_ptr(), &raw const buf) }
        }
        // SAFETY: valid C string; a NULL times pointer means "now".
        None => unsafe { libc::utime(c.as_ptr(), std::ptr::null()) },
    };
    if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `statvfs` results used by `disk_free_space()` / `disk_total_space()`.
#[allow(clippy::cast_precision_loss)]
pub fn disk_space(path: &[u8]) -> io::Result<(f64, f64)> {
    let c = cpath(path)?;
    let mut buf = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: valid C string and a pointer to writable statvfs storage.
    let r = unsafe { libc::statvfs(c.as_ptr(), buf.as_mut_ptr()) };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statvfs succeeded and initialised the struct.
    let s = unsafe { buf.assume_init() };
    let frsize = s.f_frsize as f64;
    let free = frsize * s.f_bavail as f64;
    let total = frsize * s.f_blocks as f64;
    Ok((free, total))
}

/// Looks up a user id by name (`getpwnam_r`).
pub fn uid_by_name(name: &[u8]) -> Option<u32> {
    let c = CString::new(name).ok()?;
    let mut pwd = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut buf = vec![0 as libc::c_char; 16384];
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: all pointers reference live, correctly sized storage.
    let r = unsafe {
        libc::getpwnam_r(
            c.as_ptr(),
            pwd.as_mut_ptr(),
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut result,
        )
    };
    if r != 0 || result.is_null() {
        return None;
    }
    // SAFETY: getpwnam_r succeeded and filled `pwd`.
    Some(unsafe { pwd.assume_init() }.pw_uid)
}

/// Looks up a group id by name (`getgrnam_r`).
pub fn gid_by_name(name: &[u8]) -> Option<u32> {
    let c = CString::new(name).ok()?;
    let mut grp = std::mem::MaybeUninit::<libc::group>::uninit();
    let mut buf = vec![0 as libc::c_char; 16384];
    let mut result: *mut libc::group = std::ptr::null_mut();
    // SAFETY: all pointers reference live, correctly sized storage.
    let r = unsafe {
        libc::getgrnam_r(
            c.as_ptr(),
            grp.as_mut_ptr(),
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut result,
        )
    };
    if r != 0 || result.is_null() {
        return None;
    }
    // SAFETY: getgrnam_r succeeded and filled `grp`.
    Some(unsafe { grp.assume_init() }.gr_gid)
}

/// `chown`/`lchown` with `-1` meaning "unchanged".
pub fn chown(path: &[u8], uid: Option<u32>, gid: Option<u32>, follow: bool) -> io::Result<()> {
    let p = Path::new(std::ffi::OsStr::from_bytes(path));
    if follow {
        std::os::unix::fs::chown(p, uid, gid)
    } else {
        std::os::unix::fs::lchown(p, uid, gid)
    }
}

/// `mkstemp(template)`; returns the open file and the generated path.
pub fn mkstemp(template: &[u8]) -> io::Result<(File, Vec<u8>)> {
    let mut buf = template.to_vec();
    if buf.contains(&0) {
        return Err(io::Error::from_raw_os_error(libc::EINVAL));
    }
    buf.push(0);
    // SAFETY: `buf` is a writable NUL-terminated buffer ending in XXXXXX.
    let fd = unsafe { libc::mkstemp(buf.as_mut_ptr().cast::<libc::c_char>()) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    buf.pop();
    Ok((file_from_fd(fd), buf))
}

/// A directory handle iterating raw `readdir()` entries (including `.` and
/// `..`, in the kernel's order).
#[derive(Debug)]
pub struct DirHandle {
    dir: std::ptr::NonNull<libc::DIR>,
    /// `d_type` of the entry read last.
    entry_type: u8,
}

impl DirHandle {
    /// `opendir(path)`.
    pub fn open(path: &[u8]) -> io::Result<Self> {
        let c = cpath(path)?;
        // SAFETY: `c` is a valid C string.
        let dir = unsafe { libc::opendir(c.as_ptr()) };
        std::ptr::NonNull::new(dir)
            .map(|dir| DirHandle {
                dir,
                entry_type: libc::DT_UNKNOWN,
            })
            .ok_or_else(io::Error::last_os_error)
    }

    /// `readdir()`: the next entry name, or `None` at the end.
    pub fn read(&mut self) -> Option<Vec<u8>> {
        // SAFETY: `self.dir` is a live DIR* owned by this handle.
        let ent = unsafe { libc::readdir(self.dir.as_ptr()) };
        if ent.is_null() {
            return None;
        }
        // SAFETY: readdir returned a valid dirent whose d_name is
        // NUL-terminated; we copy it out before the next readdir call.
        let (name, ty) = unsafe { (CStr::from_ptr((*ent).d_name.as_ptr()), (*ent).d_type) };
        self.entry_type = ty;
        Some(name.to_bytes().to_vec())
    }

    /// What `d_type` says of the entry [`DirHandle::read`] returned last:
    /// `Some(true)` a directory, `Some(false)` a regular file, `None`
    /// anything else (a link, or a file system that does not tell).
    pub fn entry_is_dir(&self) -> Option<bool> {
        match self.entry_type {
            libc::DT_DIR => Some(true),
            libc::DT_REG => Some(false),
            _ => None,
        }
    }

    /// `rewinddir()`.
    pub fn rewind(&mut self) {
        // SAFETY: `self.dir` is a live DIR*.
        unsafe { libc::rewinddir(self.dir.as_ptr()) }
    }
}

impl Drop for DirHandle {
    fn drop(&mut self) {
        // SAFETY: `self.dir` is a live DIR* that is closed exactly once.
        unsafe {
            libc::closedir(self.dir.as_ptr());
        }
    }
}

/// `getcwd()` as bytes.
pub fn getcwd() -> Option<Vec<u8>> {
    php_support::vcwd::current_dir()
        .ok()
        .map(|p| p.as_os_str().as_bytes().to_vec())
}

/// Linux `major()` of a device number.
pub fn dev_major(dev: u64) -> u64 {
    ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff)
}

/// Linux `minor()` of a device number.
pub fn dev_minor(dev: u64) -> u64 {
    (dev & 0xff) | ((dev >> 12) & !0xff)
}

/// `getuid()`.
pub fn uid() -> u32 {
    php_support::process::getuid()
}

/// `getgid()`.
pub fn gid() -> u32 {
    php_support::process::getgid()
}

/// Whether `gid` is the process' group or one of its supplementary groups.
pub fn in_group(gid_to_check: i64) -> bool {
    if i64::from(gid()) == gid_to_check {
        return true;
    }
    // SAFETY: a zero-length query with a null buffer returns the count.
    let n = unsafe { libc::getgroups(0, std::ptr::null_mut()) };
    let Ok(len) = usize::try_from(n) else {
        return false;
    };
    if len == 0 {
        return false;
    }
    let mut groups = vec![0 as libc::gid_t; len];
    // SAFETY: `groups` has room for `n` entries.
    let got = unsafe { libc::getgroups(n, groups.as_mut_ptr()) };
    let got = usize::try_from(got).unwrap_or(0);
    groups[..got.min(len)]
        .iter()
        .any(|&g| i64::from(g) == gid_to_check)
}

/// `epoll_create1(EPOLL_CLOEXEC)`.
///
/// # Errors
/// The `errno` of the failed call.
pub fn epoll_create() -> Result<std::os::fd::OwnedFd, i32> {
    // SAFETY: plain system call without pointer arguments.
    let fd = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
    if fd < 0 {
        return Err(last_errno());
    }
    // SAFETY: `fd` is a fresh descriptor owned by nobody else.
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

/// `epoll_ctl(epfd, op, fd, {events, data.u64 = fd})`.
///
/// # Errors
/// The `errno` of the failed call.
pub fn epoll_ctl(epfd: RawFd, op: i32, fd: RawFd, events: u32) -> Result<(), i32> {
    let mut ev = libc::epoll_event {
        events,
        u64: u64::try_from(fd).unwrap_or(0),
    };
    // SAFETY: `ev` is a valid epoll_event for the duration of the call
    // (ignored for EPOLL_CTL_DEL).
    let rc = unsafe { libc::epoll_ctl(epfd, op, fd, &raw mut ev) };
    if rc < 0 {
        return Err(last_errno());
    }
    Ok(())
}

/// `epoll_wait()`: `(fd, native events)` pairs.
///
/// # Errors
/// The `errno` of the failed call.
pub fn epoll_wait(epfd: RawFd, max: usize, timeout_ms: i32) -> Result<Vec<(RawFd, u32)>, i32> {
    let mut evs = vec![libc::epoll_event { events: 0, u64: 0 }; max.max(1)];
    let n = i32::try_from(evs.len()).unwrap_or(i32::MAX);
    // SAFETY: `evs` holds `n` writable epoll_event entries.
    let rc = unsafe { libc::epoll_wait(epfd, evs.as_mut_ptr(), n, timeout_ms) };
    if rc < 0 {
        return Err(last_errno());
    }
    let rc = usize::try_from(rc).unwrap_or(0);
    Ok(evs[..rc]
        .iter()
        .map(|e| {
            let (fd, ev) = (e.u64, e.events);
            (RawFd::try_from(fd).unwrap_or(-1), ev)
        })
        .collect())
}

/// `poll()` over `(fd, events)`; returns the `revents` per entry.
///
/// # Errors
/// The `errno` of the failed call.
pub fn poll_fds(fds: &[(RawFd, i16)], timeout_ms: i32) -> Result<Vec<i16>, i32> {
    let mut p: Vec<libc::pollfd> = fds
        .iter()
        .map(|&(fd, events)| libc::pollfd {
            fd,
            events,
            revents: 0,
        })
        .collect();
    let n = libc::nfds_t::try_from(p.len()).unwrap_or(0);
    // SAFETY: `p` holds `n` valid pollfd entries.
    let rc = unsafe { libc::poll(p.as_mut_ptr(), n, timeout_ms) };
    if rc < 0 {
        return Err(last_errno());
    }
    Ok(p.iter().map(|e| e.revents).collect())
}

/// `php_pollfd_for_ms(fd, POLLIN, timeout_ms)`: the `revents` once `fd`
/// is readable, 0 when the wait timed out, -1 (with `errno`) on error.
pub fn poll_in(fd: RawFd, timeout_ms: i32) -> i32 {
    let mut p = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `p` is one valid pollfd entry.
    let n = unsafe { libc::poll(&raw mut p, 1, timeout_ms) };
    if n > 0 {
        i32::from(p.revents)
    } else {
        n
    }
}

/// `read(2)` from `fd` into `buf`: the bytes read, or -1 with `errno`.
pub fn fd_read(fd: RawFd, buf: &mut [u8]) -> isize {
    // SAFETY: `buf` is valid for `buf.len()` bytes of writes.
    unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) }
}

/// `write(2)` of `buf` to `fd`: the bytes written, or -1 with `errno`.
pub fn fd_write(fd: RawFd, buf: &[u8]) -> isize {
    // SAFETY: `buf` is valid for `buf.len()` bytes of reads.
    unsafe { libc::write(fd, buf.as_ptr().cast(), buf.len()) }
}

/// `copy_file_range(2)` of up to `len` bytes from `src` to `dest`, at
/// and advancing their own offsets: the bytes copied, or -1 with `errno`.
#[cfg(target_os = "linux")]
pub fn copy_file_range(src: RawFd, dest: RawFd, len: usize) -> isize {
    // SAFETY: null offsets: the call reads and writes no memory of ours.
    unsafe {
        libc::copy_file_range(
            src,
            std::ptr::null_mut(),
            dest,
            std::ptr::null_mut(),
            len,
            0,
        )
    }
}

/// `sendfile(2)` of up to `len` bytes from `src`, at and advancing its
/// own offset, to `dest`: the bytes sent, or -1 with `errno`.
#[cfg(target_os = "linux")]
pub fn sendfile(dest: RawFd, src: RawFd, len: usize) -> isize {
    // SAFETY: a null offset: the call reads and writes no memory of ours.
    unsafe { libc::sendfile(dest, src, std::ptr::null_mut(), len) }
}

/// `splice(2)` of up to `len` bytes from `src` to `dest`, one of them a
/// pipe: the bytes moved, or -1 with `errno`.
#[cfg(target_os = "linux")]
pub fn splice(src: RawFd, dest: RawFd, len: usize, flags: u32) -> isize {
    // SAFETY: null offsets: the call reads and writes no memory of ours.
    unsafe {
        libc::splice(
            src,
            std::ptr::null_mut(),
            dest,
            std::ptr::null_mut(),
            len,
            flags,
        )
    }
}

/// `pipe(2)`: the read and write ends, closed when dropped.
pub fn pipe() -> Option<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    use std::os::fd::OwnedFd;
    let mut fds: [RawFd; 2] = [-1; 2];
    // SAFETY: `fds` has room for the two descriptors.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } == -1 {
        return None;
    }
    // SAFETY: `pipe` opened both descriptors, which nothing else owns.
    Some(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// `fcntl(fd, F_SETPIPE_SZ, size)`; a failure leaves the pipe's size.
#[cfg(target_os = "linux")]
pub fn set_pipe_size(fd: RawFd, size: i32) {
    // SAFETY: `F_SETPIPE_SZ` takes an int and touches no memory of ours.
    unsafe {
        libc::fcntl(fd, libc::F_SETPIPE_SZ, size);
    }
}

/// `setsockopt(fd, IPPROTO_TCP, TCP_CORK, 0)`: sends the segment a
/// corked socket holds; harmlessly fails on a socket that is not TCP.
#[cfg(target_os = "linux")]
pub fn tcp_uncork(fd: RawFd) {
    let off: libc::c_int = 0;
    #[allow(clippy::cast_possible_truncation)] // sizeof(int)
    let len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: `off` is a live int of `len` bytes.
    unsafe {
        libc::setsockopt(
            fd,
            libc::IPPROTO_TCP,
            libc::TCP_CORK,
            (&raw const off).cast(),
            len,
        );
    }
}

/// The `recv` of a socket stream's read (`php_sockop_read()` and
/// `php_sock_stream_wait_for_data()` in `main/streams/xp_socket.c`).
///
/// A blocking socket skips waiting when `has_buffered_data` is true or
/// `timeout` is `Some(Duration::ZERO)`, reading with `MSG_DONTWAIT` so
/// `EAGAIN`/`EWOULDBLOCK` returns `Some(0)` without setting `*timed_out`.
/// Otherwise a blocking socket clears `*timed_out` and polls for `POLLIN`
/// (retrying on `EINTR`): a timeout sets `*timed_out = true` and returns
/// `None`; a ready socket then reads with `MSG_DONTWAIT` when a finite
/// timeout is set (`timeout.is_some()`). A non-blocking socket never waits
/// and leaves `*timed_out` untouched.
///
/// Returns `Some(n)` for `n` bytes read (`Some(0)` on peer EOF with
/// `*eof = true`, or on transient `EAGAIN`/`EWOULDBLOCK` with `*eof`
/// unchanged), and `None` on poll timeout or non-transient error (setting
/// `*eof = true` on a non-transient `recv` error).
pub fn sock_recv(
    fd: RawFd,
    buf: &mut [u8],
    blocked: bool,
    has_buffered_data: bool,
    timeout: Option<std::time::Duration>,
    timed_out: &mut bool,
    eof: &mut bool,
) -> Option<usize> {
    let mut flags = 0;
    if blocked {
        let dont_wait = has_buffered_data || timeout.is_some_and(|t| t.is_zero());
        if dont_wait || timeout.is_some() {
            flags = libc::MSG_DONTWAIT;
        }
        if !dont_wait {
            *timed_out = false;
            let ms = timeout.map_or(-1, |t| i32::try_from(t.as_millis()).unwrap_or(i32::MAX));
            loop {
                match poll_fds(&[(fd, libc::POLLIN)], ms) {
                    Ok(events) if events.first().is_some_and(|&e| e != 0) => break,
                    Ok(_) => {
                        *timed_out = true;
                        return None;
                    }
                    Err(libc::EINTR) => {}
                    Err(_) => break,
                }
            }
        }
    }
    // SAFETY: `buf` is a valid writable buffer of `buf.len()` bytes.
    let n = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), flags) };
    if n < 0 {
        let e = last_errno();
        // `PHP_IS_TRANSIENT_ERROR`.
        if e == libc::EAGAIN || e == libc::EWOULDBLOCK {
            return Some(0);
        }
        *eof = true;
        return None;
    }
    if n == 0 {
        *eof = true;
    }
    Some(usize::try_from(n).unwrap_or(0))
}

/// The `send` of a socket stream's write (`php_sockop_write()` in
/// `main/streams/xp_socket.c`). A blocking socket with a timeout sends
/// without waiting (`MSG_DONTWAIT`) and, when there is no room, waits for
/// it itself for at most `timeout`, then sends again; without a timeout
/// (`None`) the `send` waits. A socket that is not blocking never waits.
///
/// `Ok(n)`: `n` bytes were sent; 0 when a non-blocking socket has no room.
/// `*timed_out` (the stream's `timed_out`) is cleared when the wait
/// begins and set when it ends without room.
///
/// # Errors
/// The `errno` of the failed `send`; `EAGAIN` when the wait timed out.
pub fn sock_send(
    fd: RawFd,
    buf: &[u8],
    blocked: bool,
    timeout: Option<std::time::Duration>,
    timed_out: &mut bool,
) -> Result<usize, i32> {
    let mut flags = libc::MSG_NOSIGNAL;
    if blocked && timeout.is_some() {
        flags |= libc::MSG_DONTWAIT;
    }
    let ms = timeout.map_or(-1, |t| i32::try_from(t.as_millis()).unwrap_or(i32::MAX));
    loop {
        // SAFETY: `buf` is a valid readable buffer of `buf.len()` bytes.
        let n = unsafe { libc::send(fd, buf.as_ptr().cast(), buf.len(), flags) };
        if n >= 0 {
            return Ok(usize::try_from(n).unwrap_or(0));
        }
        let errno = last_errno();
        // `PHP_IS_TRANSIENT_ERROR`.
        if errno != libc::EAGAIN && errno != libc::EWOULDBLOCK {
            return Err(errno);
        }
        if !blocked {
            // No error for a non-blocking stream: no byte was written.
            return Ok(0);
        }
        *timed_out = false;
        // `php_pollfd_for(POLLOUT)`: any event (an error or a hang-up too,
        // which the next `send` reports) ends the wait.
        loop {
            match poll_fds(&[(fd, libc::POLLOUT)], ms) {
                Ok(events) if events.first().is_some_and(|&e| e != 0) => break,
                Ok(_) => {
                    *timed_out = true;
                    return Err(errno);
                }
                Err(libc::EINTR) => {}
                Err(e) => return Err(e),
            }
        }
    }
}

/// `setsockopt(fd, level, name, &int)`; failures are ignored like PHP's
/// unchecked calls.
pub fn setsockopt_int(fd: RawFd, level: i32, name: i32, value: i32) {
    let len = libc::socklen_t::try_from(std::mem::size_of::<i32>()).unwrap_or(4);
    // SAFETY: `value` lives for the call and `len` is its size.
    unsafe {
        libc::setsockopt(fd, level, name, (&raw const value).cast(), len);
    }
}

/// `setsockopt(fd, SOL_SOCKET, SO_LINGER, {onoff, secs})`.
pub fn setsockopt_linger(fd: RawFd, onoff: bool, secs: i32) {
    let l = libc::linger {
        l_onoff: i32::from(onoff),
        l_linger: secs,
    };
    let len = libc::socklen_t::try_from(std::mem::size_of::<libc::linger>()).unwrap_or(8);
    // SAFETY: `l` lives for the call and `len` is its size.
    unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_LINGER,
            (&raw const l).cast(),
            len,
        );
    }
}

/// Creates an IP socket of `ty` (`SOCK_STREAM`/`SOCK_DGRAM`), runs `pre`
/// on it (options that must precede `bind()`), binds it to `addr` and, for
/// stream sockets, listens with `backlog`.
///
/// # Errors
/// The `errno` of the failed call.
pub fn bind_ip_socket(
    addr: &std::net::SocketAddr,
    ty: i32,
    backlog: i32,
    pre: &dyn Fn(RawFd),
) -> Result<std::os::fd::OwnedFd, i32> {
    let domain = if addr.is_ipv6() {
        libc::AF_INET6
    } else {
        libc::AF_INET
    };
    // SAFETY: plain socket(2) call.
    let fd = unsafe { libc::socket(domain, ty | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(last_errno());
    }
    // SAFETY: `fd` is a fresh descriptor owned by nobody else.
    let owned = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) };
    pre(fd);
    let rc = match addr {
        std::net::SocketAddr::V4(a) => {
            let sin = libc::sockaddr_in {
                sin_family: libc::sa_family_t::try_from(libc::AF_INET).unwrap_or(2),
                sin_port: a.port().to_be(),
                sin_addr: libc::in_addr {
                    s_addr: u32::from_ne_bytes(a.ip().octets()),
                },
                sin_zero: [0; 8],
            };
            let len =
                libc::socklen_t::try_from(std::mem::size_of::<libc::sockaddr_in>()).unwrap_or(16);
            // SAFETY: `sin` is a valid sockaddr_in of `len` bytes.
            unsafe { libc::bind(fd, (&raw const sin).cast(), len) }
        }
        std::net::SocketAddr::V6(a) => {
            let sin6 = libc::sockaddr_in6 {
                sin6_family: libc::sa_family_t::try_from(libc::AF_INET6).unwrap_or(10),
                sin6_port: a.port().to_be(),
                sin6_flowinfo: a.flowinfo(),
                sin6_addr: libc::in6_addr {
                    s6_addr: a.ip().octets(),
                },
                sin6_scope_id: a.scope_id(),
            };
            let len =
                libc::socklen_t::try_from(std::mem::size_of::<libc::sockaddr_in6>()).unwrap_or(28);
            // SAFETY: `sin6` is a valid sockaddr_in6 of `len` bytes.
            unsafe { libc::bind(fd, (&raw const sin6).cast(), len) }
        }
    };
    if rc < 0 {
        return Err(last_errno());
    }
    if ty == libc::SOCK_STREAM {
        // SAFETY: plain listen(2) on our descriptor.
        if unsafe { libc::listen(fd, backlog) } < 0 {
            return Err(last_errno());
        }
    }
    Ok(owned)
}

/// Calls `f` with `addr` as a `sockaddr` pointer and its length.
fn with_sockaddr<R>(
    addr: &std::net::SocketAddr,
    f: impl FnOnce(*const libc::sockaddr, libc::socklen_t) -> R,
) -> R {
    match addr {
        std::net::SocketAddr::V4(a) => {
            let sin = libc::sockaddr_in {
                sin_family: libc::sa_family_t::try_from(libc::AF_INET).unwrap_or(2),
                sin_port: a.port().to_be(),
                sin_addr: libc::in_addr {
                    s_addr: u32::from_ne_bytes(a.ip().octets()),
                },
                sin_zero: [0; 8],
            };
            let len =
                libc::socklen_t::try_from(std::mem::size_of::<libc::sockaddr_in>()).unwrap_or(16);
            f((&raw const sin).cast(), len)
        }
        std::net::SocketAddr::V6(a) => {
            let sin6 = libc::sockaddr_in6 {
                sin6_family: libc::sa_family_t::try_from(libc::AF_INET6).unwrap_or(10),
                sin6_port: a.port().to_be(),
                sin6_flowinfo: a.flowinfo(),
                sin6_addr: libc::in6_addr {
                    s6_addr: a.ip().octets(),
                },
                sin6_scope_id: a.scope_id(),
            };
            let len =
                libc::socklen_t::try_from(std::mem::size_of::<libc::sockaddr_in6>()).unwrap_or(28);
            f((&raw const sin6).cast(), len)
        }
    }
}

/// `socket(family of addr, ty, 0)`, close-on-exec.
///
/// # Errors
/// The `errno` of `socket()`.
pub fn ip_socket(addr: &std::net::SocketAddr, ty: i32) -> Result<std::os::fd::OwnedFd, i32> {
    let domain = if addr.is_ipv6() {
        libc::AF_INET6
    } else {
        libc::AF_INET
    };
    // SAFETY: plain socket(2) call.
    let fd = unsafe { libc::socket(domain, ty | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(last_errno());
    }
    // SAFETY: `fd` is a fresh descriptor owned by nobody else.
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

/// `bind(fd, addr)`.
///
/// # Errors
/// The `errno` of `bind()`.
pub fn bind_addr(fd: RawFd, addr: &std::net::SocketAddr) -> Result<(), i32> {
    // SAFETY: the pointer and length describe a sockaddr that lives for
    // the duration of the call.
    let rc = with_sockaddr(addr, |p, len| unsafe { libc::bind(fd, p, len) });
    if rc < 0 {
        Err(last_errno())
    } else {
        Ok(())
    }
}

/// `connect(fd, addr)`: `Ok(false)` when connected, `Ok(true)` when a
/// non-blocking descriptor's connection is pending (`EINPROGRESS`).
///
/// # Errors
/// Any other `errno` of `connect()`.
pub fn connect_addr(fd: RawFd, addr: &std::net::SocketAddr) -> Result<bool, i32> {
    // SAFETY: the pointer and length describe a sockaddr that lives for
    // the duration of the call.
    let rc = with_sockaddr(addr, |p, len| unsafe { libc::connect(fd, p, len) });
    if rc == 0 {
        return Ok(false);
    }
    match last_errno() {
        libc::EINPROGRESS => Ok(true),
        e => Err(e),
    }
}

/// `getsockopt(fd, SOL_SOCKET, SO_ERROR)`: the pending error of a
/// connection attempt, 0 when it succeeded.
///
/// # Errors
/// The `errno` of `getsockopt()` itself.
pub fn socket_error(fd: RawFd) -> Result<i32, i32> {
    let mut err: libc::c_int = 0;
    let mut len = libc::socklen_t::try_from(std::mem::size_of::<libc::c_int>()).unwrap_or(4);
    // SAFETY: `err`/`len` are a valid int out-parameter and its size.
    let rc = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_ERROR,
            (&raw mut err).cast(),
            &raw mut len,
        )
    };
    if rc != 0 {
        return Err(last_errno());
    }
    Ok(err)
}

/// `sendto(fd, buf, flags, addr)`.
///
/// # Errors
/// The `errno` of the failed call.
pub fn sendto(
    fd: RawFd,
    buf: &[u8],
    flags: i32,
    addr: &std::net::SocketAddr,
) -> Result<usize, i32> {
    let rc = match addr {
        std::net::SocketAddr::V4(a) => {
            let sin = libc::sockaddr_in {
                sin_family: libc::sa_family_t::try_from(libc::AF_INET).unwrap_or(2),
                sin_port: a.port().to_be(),
                sin_addr: libc::in_addr {
                    s_addr: u32::from_ne_bytes(a.ip().octets()),
                },
                sin_zero: [0; 8],
            };
            let len =
                libc::socklen_t::try_from(std::mem::size_of::<libc::sockaddr_in>()).unwrap_or(16);
            // SAFETY: `buf` and `sin` are valid for the given lengths.
            unsafe {
                libc::sendto(
                    fd,
                    buf.as_ptr().cast(),
                    buf.len(),
                    flags,
                    (&raw const sin).cast(),
                    len,
                )
            }
        }
        std::net::SocketAddr::V6(a) => {
            let sin6 = libc::sockaddr_in6 {
                sin6_family: libc::sa_family_t::try_from(libc::AF_INET6).unwrap_or(10),
                sin6_port: a.port().to_be(),
                sin6_flowinfo: a.flowinfo(),
                sin6_addr: libc::in6_addr {
                    s6_addr: a.ip().octets(),
                },
                sin6_scope_id: a.scope_id(),
            };
            let len =
                libc::socklen_t::try_from(std::mem::size_of::<libc::sockaddr_in6>()).unwrap_or(28);
            // SAFETY: `buf` and `sin6` are valid for the given lengths.
            unsafe {
                libc::sendto(
                    fd,
                    buf.as_ptr().cast(),
                    buf.len(),
                    flags,
                    (&raw const sin6).cast(),
                    len,
                )
            }
        }
    };
    usize::try_from(rc).map_err(|_| last_errno())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strerror_texts() {
        assert_eq!(strerror(libc::ENOENT), "No such file or directory");
        assert_eq!(strerror(libc::EEXIST), "File exists");
        assert_eq!(strerror(libc::EACCES), "Permission denied");
    }

    #[test]
    fn a_threads_own_umask_is_not_the_others() {
        let own = std::thread::spawn(|| {
            let own = own_umask();
            if own {
                umask(0o123);
                assert_eq!(current_umask(), 0o123);
            }
            own
        })
        .join()
        .unwrap();
        if own {
            assert_ne!(current_umask(), 0o123);
        }
    }

    #[test]
    fn umask_roundtrip() {
        let m = current_umask();
        assert_eq!(current_umask(), m);
    }

    #[test]
    fn readdir_includes_dots() {
        let mut d = DirHandle::open(b"/").unwrap();
        let mut names = Vec::new();
        while let Some(n) = d.read() {
            names.push(n);
        }
        assert!(names.iter().any(|n| n == b"."));
        assert!(names.iter().any(|n| n == b".."));
        d.rewind();
        assert!(d.read().is_some());
    }

    /// Expected values from php8.5: a write to a socket nobody reads
    /// returns what fitted, the next one fails with EAGAIN once the
    /// timeout passed, and `timed_out` is set.
    #[test]
    fn sock_send_waits_for_room_no_longer_than_the_timeout() {
        use std::os::fd::AsRawFd;
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        let fd = a.as_raw_fd();
        let data = vec![b'a'; 1 << 20];
        let wait = Some(std::time::Duration::from_millis(50));
        let mut timed_out = false;
        let mut sent = 0;
        let errno = loop {
            match sock_send(fd, &data, true, wait, &mut timed_out) {
                Ok(n) => {
                    assert!(n > 0);
                    sent += n;
                }
                Err(e) => break e,
            }
        };
        assert!(sent > 0 && sent < data.len());
        assert_eq!(errno, libc::EAGAIN);
        assert!(timed_out);
        // A non-blocking socket without room: no byte, no error, and the
        // flag is left as it was.
        set_blocking(fd, false).unwrap();
        let mut flag = false;
        assert_eq!(sock_send(fd, &data, false, wait, &mut flag), Ok(0));
        assert!(!flag);
    }

    /// Expected values from php8.5: a zero read timeout returns 0 without
    /// setting `timed_out` or `eof`; a positive sub-millisecond timeout
    /// polls with 0 ms and sets `timed_out`; a non-blocking read leaves
    /// `timed_out` as it was; peer close sets `eof`.
    #[test]
    fn sock_recv_zero_and_positive_timeouts() {
        use std::io::Write;
        use std::os::fd::AsRawFd;
        use std::time::Duration;

        let (a, mut b) = std::os::unix::net::UnixStream::pair().unwrap();
        let fd = a.as_raw_fd();
        let mut buf = [0u8; 16];
        let mut timed_out = false;
        let mut eof = false;

        // Zero timeout: no wait, returns 0, timed_out stays false, eof false.
        assert_eq!(
            sock_recv(
                fd,
                &mut buf,
                true,
                false,
                Some(Duration::ZERO),
                &mut timed_out,
                &mut eof
            ),
            Some(0)
        );
        assert!(!timed_out);
        assert!(!eof);

        // Non-zero sub-millisecond timeout: polls 0ms, returns None, timed_out true.
        assert_eq!(
            sock_recv(
                fd,
                &mut buf,
                true,
                false,
                Some(Duration::from_micros(500)),
                &mut timed_out,
                &mut eof
            ),
            None
        );
        assert!(timed_out);
        assert!(!eof);

        // Non-blocking read after timeout: returns 0 and leaves timed_out true.
        set_blocking(fd, false).unwrap();
        assert_eq!(
            sock_recv(
                fd,
                &mut buf,
                false,
                false,
                Some(Duration::from_millis(50)),
                &mut timed_out,
                &mut eof
            ),
            Some(0)
        );
        assert!(timed_out);
        assert!(!eof);

        // Blocking again with data available and buffered supplemental read.
        set_blocking(fd, true).unwrap();
        b.write_all(b"hi").unwrap();
        assert_eq!(
            sock_recv(
                fd,
                &mut buf,
                true,
                false,
                Some(Duration::from_secs(5)),
                &mut timed_out,
                &mut eof
            ),
            Some(2)
        );
        assert_eq!(&buf[..2], b"hi");
        assert!(!timed_out);
        assert!(!eof);
        // Supplemental read (`has_buffered_data = true`) does not wait.
        assert_eq!(
            sock_recv(
                fd,
                &mut buf,
                true,
                true,
                Some(Duration::from_secs(5)),
                &mut timed_out,
                &mut eof
            ),
            Some(0)
        );
        assert!(!timed_out);
        assert!(!eof);

        // Peer closes: returns Some(0) with eof = true, timed_out = false.
        drop(b);
        assert_eq!(
            sock_recv(
                fd,
                &mut buf,
                true,
                false,
                Some(Duration::ZERO),
                &mut timed_out,
                &mut eof
            ),
            Some(0)
        );
        assert!(!timed_out);
        assert!(eof);
    }

    #[test]
    fn device_numbers() {
        // /dev/null is 1:3 on Linux.
        assert_eq!(dev_major(0x103), 1);
        assert_eq!(dev_minor(0x103), 3);
    }
}
