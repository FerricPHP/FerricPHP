// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Thin safe wrappers over the libc calls this crate needs.
//!
//! This is the only module of the crate that contains `unsafe` code. Every
//! block documents why it is sound; the wrappers expose plain Rust types
//! (`OwnedFd`, `Vec<u8>`, `Result<_, i32>` with an errno) to the rest of
//! the crate.

use std::ffi::{CStr, CString};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::ptr;

/// `memchr()`: offset of the first `needle` byte in `hay`.
#[inline]
#[must_use]
pub(crate) fn memchr(hay: &[u8], needle: u8) -> Option<usize> {
    if hay.is_empty() {
        return None;
    }
    // SAFETY: `hay` is a valid slice of `hay.len()` readable bytes; `memchr`
    // reads at most `hay.len()` bytes and returns null or a pointer inside `hay`.
    let p = unsafe { libc::memchr(hay.as_ptr().cast(), libc::c_int::from(needle), hay.len()) };
    if p.is_null() {
        None
    } else {
        Some(p as usize - hay.as_ptr() as usize)
    }
}

/// The calling thread's `errno`.
#[must_use]
pub fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// `strerror(errnum)` as PHP prints it (without Rust's "(os error N)").
#[must_use]
pub fn strerror(errnum: i32) -> String {
    let mut buf = [0u8; 256];
    // SAFETY: `buf` is a valid writable buffer of the given length;
    // `strerror_r` (XSI) writes a NUL-terminated message into it.
    let r = unsafe { libc::strerror_r(errnum, buf.as_mut_ptr().cast(), buf.len()) };
    if r != 0 {
        return format!("Unknown error {errnum}");
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    php_runtime::message::text(&buf[..end]).into_owned()
}

/// Builds a C string, cutting at the first NUL like C would.
#[must_use]
pub fn cstring(bytes: &[u8]) -> CString {
    let end = bytes.iter().position(|&c| c == 0).unwrap_or(bytes.len());
    // No interior NUL remains after the cut.
    CString::new(&bytes[..end]).unwrap_or_default()
}

/// Copies a possibly-NULL C string.
fn from_cstr(p: *const libc::c_char) -> Option<Vec<u8>> {
    if p.is_null() {
        return None;
    }
    // SAFETY: the caller passes a pointer returned by libc that points to
    // a NUL-terminated string valid until the next call of that function;
    // we copy it immediately.
    Some(unsafe { CStr::from_ptr(p) }.to_bytes().to_vec())
}

// ------------------------------------------------------------- multibyte

#[cfg(not(target_os = "emscripten"))]
extern "C" {
    fn mbrlen(s: *const libc::c_char, n: libc::size_t, ps: *mut libc::mbstate_t) -> libc::size_t;
}

/// `mbrlen()` in the current `LC_CTYPE` with a fresh shift state: the
/// length of the character at the start of `s` (0 for NUL, -1 invalid,
/// -2 incomplete).
#[cfg(not(target_os = "emscripten"))]
#[must_use]
pub fn mblen(s: &[u8]) -> isize {
    if s.is_empty() {
        return 0;
    }
    // SAFETY: an all-zero mbstate_t is the initial conversion state.
    let mut st: libc::mbstate_t = unsafe { std::mem::zeroed() };
    // SAFETY: `s` is valid for `s.len()` bytes and `st` is a valid state.
    let r = unsafe { mbrlen(s.as_ptr().cast(), s.len(), &raw mut st) };
    #[allow(clippy::cast_possible_wrap)]
    let r = r as isize;
    r
}

/// UTF-8 multibyte length fallback for Emscripten (no `libc::mbstate_t`).
#[cfg(target_os = "emscripten")]
#[must_use]
pub fn mblen(s: &[u8]) -> isize {
    let Some(&b0) = s.first() else {
        return 0;
    };
    if b0 == 0 {
        return 0;
    }
    if b0 < 0x80 {
        return 1;
    }
    let need = if b0 & 0xE0 == 0xC0 {
        2
    } else if b0 & 0xF0 == 0xE0 {
        3
    } else if b0 & 0xF8 == 0xF0 {
        4
    } else {
        return -1;
    };
    if s.len() < need {
        return -2;
    }
    if std::str::from_utf8(&s[..need]).is_ok() {
        need.cast_signed()
    } else {
        -1
    }
}

/// `time(NULL)`: the seconds since the epoch, as C PHP's functions without
/// a timestamp read them (the vDSO's coarse clock, cheaper than
/// `clock_gettime`).
#[must_use]
#[allow(clippy::useless_conversion)] // `time_t` is narrower on some targets
pub fn unix_time() -> i64 {
    // SAFETY: `time` accepts a NULL output pointer.
    i64::from(unsafe { libc::time(ptr::null_mut()) })
}

/// `(tm_mon, tm_mday)` of `php_localtime_r(time(NULL))` (months count
/// from 0), or `None` when the conversion fails.
#[must_use]
pub fn local_month_day() -> Option<(i32, i32)> {
    // SAFETY: `time` accepts a NULL output pointer.
    let now = unsafe { libc::time(ptr::null_mut()) };
    // SAFETY: an all-zero `struct tm` is a valid value to overwrite.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers refer to live locals of the right types;
    // `localtime_r` only writes into `tm`.
    let r = unsafe { libc::localtime_r(&raw const now, &raw mut tm) };
    if r.is_null() {
        None
    } else {
        Some((tm.tm_mon, tm.tm_mday))
    }
}

/// `sysconf(_SC_ARG_MAX)`, or -1.
#[must_use]
pub fn arg_max() -> i64 {
    // SAFETY: sysconf has no memory-safety preconditions.
    #[allow(clippy::useless_conversion)]
    i64::from(php_support::process::sysconf(libc::_SC_ARG_MAX))
}

// ------------------------------------------------------------- fds

/// Wraps a freshly created descriptor.
fn owned(fd: RawFd) -> OwnedFd {
    // SAFETY: only called with descriptors this module just created and
    // that nothing else owns.
    unsafe { OwnedFd::from_raw_fd(fd) }
}

/// `pipe()`: `(read end, write end)`, both close-on-exec.
pub fn pipe() -> Result<(OwnedFd, OwnedFd), i32> {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: `fds` has room for the two descriptors.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(errno());
    }
    Ok((owned(fds[0]), owned(fds[1])))
}

/// `socketpair(AF_UNIX, SOCK_STREAM)`, both close-on-exec.
pub fn socketpair() -> Result<(OwnedFd, OwnedFd), i32> {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: `fds` has room for the two descriptors.
    let r = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        )
    };
    if r != 0 {
        return Err(errno());
    }
    Ok((owned(fds[0]), owned(fds[1])))
}

/// `openpty()`: `(master, slave)`, both close-on-exec.
pub fn openpty() -> Result<(OwnedFd, OwnedFd), i32> {
    let (mut master, mut slave) = (0 as RawFd, 0 as RawFd);
    // SAFETY: the out-pointers are valid; name/termios/winsize may be NULL.
    let r = unsafe {
        libc::openpty(
            &raw mut master,
            &raw mut slave,
            ptr::null_mut(),
            ptr::null(),
            ptr::null(),
        )
    };
    if r != 0 {
        return Err(errno());
    }
    let (m, s) = (owned(master), owned(slave));
    set_cloexec(m.as_raw_fd());
    set_cloexec(s.as_raw_fd());
    Ok((m, s))
}

fn set_cloexec(fd: RawFd) {
    // SAFETY: fcntl on a descriptor we own; failure is harmless.
    unsafe {
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
    }
}

/// `open("/dev/null", O_RDWR)` (close-on-exec).
pub fn open_dev_null() -> Result<OwnedFd, i32> {
    // SAFETY: the path is a valid NUL-terminated string.
    let fd = unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(errno());
    }
    Ok(owned(fd))
}

/// `dup(fd)` (close-on-exec); `fd` need not be owned by the caller.
pub fn dup(fd: RawFd) -> Result<OwnedFd, i32> {
    // SAFETY: F_DUPFD_CLOEXEC creates a new descriptor or fails with EBADF.
    let r = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
    if r < 0 {
        return Err(errno());
    }
    Ok(owned(r))
}

// ------------------------------------------------------------- processes

/// A file action of `posix_spawn`.
#[derive(Debug, Clone)]
pub enum FileAction {
    /// `posix_spawn_file_actions_addclose`.
    Close(RawFd),
    /// `posix_spawn_file_actions_adddup2`.
    Dup2(RawFd, RawFd),
    /// `posix_spawn_file_actions_addchdir_np`.
    Chdir(Vec<u8>),
}

/// Which step of a spawn failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnError {
    /// Adding file action `index` failed with errno.
    Action(usize, i32),
    /// `posix_spawn`/`posix_spawnp` failed with errno.
    Spawn(i32),
}

/// `posix_spawn(p)`: runs `program` with `argv` and `envp` (`None` =
/// inherit `environ`), applying `actions` in the child. `use_path` selects
/// `posix_spawnp`. Returns the child's pid. Action failures are reported
/// through `on_action_error` (PHP only warns for `chdir`).
#[cfg(target_os = "emscripten")]
pub fn spawn(
    _program: &[u8],
    _argv: &[Vec<u8>],
    _envp: Option<&[Vec<u8>]>,
    _actions: &[FileAction],
    _use_path: bool,
    _on_action_error: &mut dyn FnMut(usize, i32) -> bool,
) -> Result<libc::pid_t, SpawnError> {
    Err(SpawnError::Spawn(libc::ENOSYS))
}

#[cfg(not(target_os = "emscripten"))]
pub fn spawn(
    program: &[u8],
    argv: &[Vec<u8>],
    envp: Option<&[Vec<u8>]>,
    actions: &[FileAction],
    use_path: bool,
    on_action_error: &mut dyn FnMut(usize, i32) -> bool,
) -> Result<libc::pid_t, SpawnError> {
    let program = cstring(program);
    let argv_c: Vec<CString> = argv.iter().map(|a| cstring(a)).collect();
    let mut argv_p: Vec<*mut libc::c_char> = argv_c.iter().map(|a| a.as_ptr().cast_mut()).collect();
    argv_p.push(ptr::null_mut());
    let envp_c: Option<Vec<CString>> = envp.map(|e| e.iter().map(|a| cstring(a)).collect());
    let mut envp_p: Option<Vec<*mut libc::c_char>> = envp_c.as_ref().map(|e| {
        let mut v: Vec<_> = e.iter().map(|a| a.as_ptr().cast_mut()).collect();
        v.push(ptr::null_mut());
        v
    });
    let chdirs: Vec<Option<CString>> = actions
        .iter()
        .map(|a| match a {
            FileAction::Chdir(p) => Some(cstring(p)),
            _ => None,
        })
        .collect();

    // SAFETY: an all-zero value is a valid argument for _init, which
    // fully initialises the structure.
    let mut fa: libc::posix_spawn_file_actions_t = unsafe { std::mem::zeroed() };
    // SAFETY: `fa` is valid storage for the file actions object.
    unsafe { libc::posix_spawn_file_actions_init(&raw mut fa) };
    let mut result = Ok(0);
    for (i, a) in actions.iter().enumerate() {
        // SAFETY: `fa` was initialised above; paths are NUL-terminated and
        // outlive the spawn call (they live in `chdirs`).
        let r = unsafe {
            match a {
                FileAction::Close(fd) => libc::posix_spawn_file_actions_addclose(&raw mut fa, *fd),
                FileAction::Dup2(from, to) => {
                    libc::posix_spawn_file_actions_adddup2(&raw mut fa, *from, *to)
                }
                FileAction::Chdir(_) => libc::posix_spawn_file_actions_addchdir_np(
                    &raw mut fa,
                    chdirs[i].as_ref().map_or(ptr::null(), |c| c.as_ptr()),
                ),
            }
        };
        if r != 0 && !on_action_error(i, r) {
            result = Err(SpawnError::Action(i, r));
            break;
        }
    }
    if result.is_ok() {
        let mut pid: libc::pid_t = 0;
        let env_ptr = match envp_p.as_mut() {
            Some(v) => v.as_ptr(),
            // SAFETY: reading the `environ` pointer itself; posix_spawn
            // only reads the array.
            None => unsafe { environ_ptr() },
        };
        // SAFETY: all pointers are valid NUL-terminated strings / NULL-
        // terminated arrays that outlive the call; `fa` is initialised.
        let r = unsafe {
            if use_path {
                libc::posix_spawnp(
                    &raw mut pid,
                    program.as_ptr(),
                    &raw const fa,
                    ptr::null(),
                    argv_p.as_ptr(),
                    env_ptr,
                )
            } else {
                libc::posix_spawn(
                    &raw mut pid,
                    program.as_ptr(),
                    &raw const fa,
                    ptr::null(),
                    argv_p.as_ptr(),
                    env_ptr,
                )
            }
        };
        result = if r == 0 {
            Ok(pid)
        } else {
            Err(SpawnError::Spawn(r))
        };
    }
    // SAFETY: `fa` was initialised by _init.
    unsafe { libc::posix_spawn_file_actions_destroy(&raw mut fa) };
    result
}

extern "C" {
    static environ: *const *mut libc::c_char;
}

/// The process environment array.
///
/// # Safety
/// The returned pointer is only valid until the environment is modified.
unsafe fn environ_ptr() -> *const *mut libc::c_char {
    // SAFETY: reading a C global; see the function contract.
    unsafe { environ }
}

/// `waitpid(pid, &status, options)`: `Ok((pid, status))` or `Err(errno)`.
pub fn waitpid(pid: libc::pid_t, options: i32) -> Result<(libc::pid_t, i32), i32> {
    let mut status = 0;
    // SAFETY: `status` is a valid out-pointer.
    let r = unsafe { libc::waitpid(pid, &raw mut status, options) };
    if r < 0 {
        Err(errno())
    } else {
        Ok((r, status))
    }
}

/// `kill(pid, sig) == 0`.
#[must_use]
pub fn kill(pid: libc::pid_t, sig: i32) -> bool {
    php_support::process::kill(pid, sig) == 0
}

/// `nice(inc)`: `Err(errno)` when errno was set.
pub fn nice(inc: i32) -> Result<(), i32> {
    // SAFETY: errno is thread-local; nice has no memory preconditions.
    unsafe {
        *libc::__errno_location() = 0;
        libc::nice(inc);
    }
    match errno() {
        0 => Ok(()),
        e => Err(e),
    }
}

// ------------------------------------------------------------- locale

/// `locale_mutex` (`ext/standard/string.c`): serializes `setlocale()`,
/// `localeconv()` (whose result the C library keeps in one place for all
/// threads) and `nl_langinfo()` across threads.
static LOCALE_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The locale a thread has for itself (`uselocale(3)`), with the C
/// library's `setlocale()` rebuilt on it.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod thread_locale {
    use super::{cstring, from_cstr};
    use std::cell::RefCell;
    use std::ffi::CStr;

    extern "C" {
        fn nl_langinfo_l(item: libc::nl_item, locale: libc::locale_t) -> *mut libc::c_char;
    }

    /// `LC_GLOBAL_LOCALE` of <locale.h>: the process's locale.
    const GLOBAL: libc::locale_t = -1_isize as libc::locale_t;

    thread_local! {
        /// The calling thread's locale, `None` while it uses the process's.
        static OWN: RefCell<Option<Own>> = const { RefCell::new(None) };
    }

    /// The categories in the order `setlocale(LC_ALL, NULL)` names them,
    /// which is that of their numbers.
    const CATEGORIES: [(i32, &str); 12] = [
        (libc::LC_CTYPE, "LC_CTYPE"),
        (libc::LC_NUMERIC, "LC_NUMERIC"),
        (libc::LC_TIME, "LC_TIME"),
        (libc::LC_COLLATE, "LC_COLLATE"),
        (libc::LC_MONETARY, "LC_MONETARY"),
        (libc::LC_MESSAGES, "LC_MESSAGES"),
        (libc::LC_PAPER, "LC_PAPER"),
        (libc::LC_NAME, "LC_NAME"),
        (libc::LC_ADDRESS, "LC_ADDRESS"),
        (libc::LC_TELEPHONE, "LC_TELEPHONE"),
        (libc::LC_MEASUREMENT, "LC_MEASUREMENT"),
        (libc::LC_IDENTIFICATION, "LC_IDENTIFICATION"),
    ];

    /// A locale object in use by the thread that owns this value.
    struct Own(libc::locale_t);

    impl Own {
        /// The thread's locale, starting as a copy of the process's.
        fn new() -> Option<Self> {
            // SAFETY: the process's locale may be copied; the caller holds
            // LOCALE_MUTEX, so no `setlocale()` changes it meanwhile.
            let copy = unsafe { libc::duplocale(GLOBAL) };
            if copy.is_null() {
                return None;
            }
            // SAFETY: `copy` is a valid locale object, freed only once the
            // thread no longer uses it (`drop`).
            unsafe { libc::uselocale(copy) };
            Some(Self(copy))
        }

        /// `setlocale(category, locale)` for the thread; whether the
        /// locale exists. A failure changes nothing.
        fn set(&mut self, mask: i32, locale: &CStr) -> bool {
            // The object in use must not be changed: a copy is.
            // SAFETY: `self.0` is a valid locale object.
            let copy = unsafe { libc::duplocale(self.0) };
            if copy.is_null() {
                return false;
            }
            // SAFETY: a valid mask, C string and locale object, which
            // `newlocale` takes over when it succeeds.
            let new = unsafe { libc::newlocale(mask, locale.as_ptr(), copy) };
            if new.is_null() {
                // SAFETY: a failed `newlocale` leaves `copy` to its owner,
                // and nothing uses it.
                unsafe { libc::freelocale(copy) };
                return false;
            }
            // SAFETY: `new` is valid; the old object is out of use when it
            // is freed.
            unsafe {
                libc::uselocale(new);
                libc::freelocale(self.0);
            }
            self.0 = new;
            true
        }

        /// The name of one category's locale.
        fn name(&self, category: i32) -> Option<Vec<u8>> {
            // `_NL_LOCALE_NAME(category)` of glibc's <langinfo.h>.
            // SAFETY: a valid item and locale object; the result is copied.
            from_cstr(unsafe { nl_langinfo_l((category << 16) | 0xffff, self.0) })
        }

        /// `setlocale(LC_ALL, NULL)`: one name when all categories have
        /// the same, or a list of all.
        fn all_names(&self) -> Option<Vec<u8>> {
            let names = CATEGORIES
                .iter()
                .map(|&(category, _)| self.name(category))
                .collect::<Option<Vec<_>>>()?;
            if names.iter().all(|n| *n == names[0]) {
                return names.into_iter().next();
            }
            let parts: Vec<Vec<u8>> = CATEGORIES
                .iter()
                .zip(names)
                .map(|((_, label), name)| [label.as_bytes(), b"=", &name].concat())
                .collect();
            Some(parts.join(&b';'))
        }
    }

    impl Drop for Own {
        fn drop(&mut self) {
            // SAFETY: the thread goes back to the process's locale before
            // its own is freed.
            unsafe {
                libc::uselocale(GLOBAL);
                libc::freelocale(self.0);
            }
        }
    }

    /// Gives the calling thread its own locale.
    pub(super) fn start() -> bool {
        OWN.with_borrow_mut(|own| {
            if own.is_none() {
                *own = Own::new();
            }
            own.is_some()
        })
    }

    /// `setlocale()` of a thread with its own locale; the outer `None`
    /// when it has none.
    pub(super) fn setlocale(category: i32, locale: Option<&[u8]>) -> Option<Option<Vec<u8>>> {
        OWN.with_borrow_mut(|own| {
            let own = own.as_mut()?;
            let all = category == libc::LC_ALL;
            if !all && !CATEGORIES.iter().any(|&(c, _)| c == category) {
                return Some(None);
            }
            if let Some(name) = locale {
                // `newlocale` takes a list of all categories' names for a
                // single one too; `setlocale` has no locale of such a name.
                if !all && name.contains(&b';') {
                    return Some(None);
                }
                let mask = if all {
                    libc::LC_ALL_MASK
                } else {
                    1 << category
                };
                if !own.set(mask, &cstring(name)) {
                    return Some(None);
                }
            }
            Some(if all {
                own.all_names()
            } else {
                own.name(category)
            })
        })
    }
}

/// Gives the calling thread a C library locale of its own, a copy of the
/// process's now, so that a `setlocale()` of one thread's request does not
/// change how another one's formats, sorts and matches. The C library's
/// functions, and the libraries that call them, follow it. Returns `false`
/// where that is not implemented (not glibc): the locale then stays the
/// process's, as in C's ZTS builds.
pub fn own_locale() -> bool {
    let _g = LOCALE_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    return thread_locale::start();
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    false
}

/// `setlocale(category, locale)` (`None` queries), of the thread's own
/// locale after [`own_locale`]. Returns the resulting locale name, or
/// `None` on failure.
#[must_use]
pub fn setlocale(category: i32, locale: Option<&[u8]>) -> Option<Vec<u8>> {
    let _g = LOCALE_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if let Some(result) = thread_locale::setlocale(category, locale) {
        return result;
    }
    let loc = locale.map(cstring);
    // SAFETY: the locale argument is NULL or a valid C string; the result
    // is copied under LOCALE_MUTEX before any other locale call can invalidate it.
    let r = unsafe { libc::setlocale(category, loc.as_ref().map_or(ptr::null(), |c| c.as_ptr())) };
    from_cstr(r)
}

/// The numeric and monetary fields of `localeconv()`.
#[derive(Debug, Clone, Default)]
pub struct Lconv {
    /// String fields in PHP's array order.
    pub strings: Vec<(&'static str, Vec<u8>)>,
    /// `char` fields in PHP's array order.
    pub chars: Vec<(&'static str, i8)>,
    /// `grouping` bytes.
    pub grouping: Vec<i8>,
    /// `mon_grouping` bytes.
    pub mon_grouping: Vec<i8>,
}

/// `localeconv()->decimal_point[0]` of the current locale (0 when it is
/// empty).
#[must_use]
pub fn decimal_point() -> Option<u8> {
    let _g = LOCALE_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: localeconv returns NULL or a pointer to a static structure,
    // valid (as the strings it points to) until the next
    // localeconv/setlocale call, which LOCALE_MUTEX holds off.
    let point = unsafe { libc::localeconv().as_ref()?.decimal_point };
    // SAFETY: a NUL-terminated string, or NULL.
    Some(unsafe { point.as_ref() }.map_or(0, |&b| b.to_ne_bytes()[0]))
}

/// Calls `f` with the name of the current locale for `category`
/// (`setlocale(category, NULL)`), of the thread's own
/// locale after [`own_locale`]; `None` when there is no such category.
pub fn with_locale_name<R>(category: i32, f: impl FnOnce(Option<&[u8]>) -> R) -> R {
    let _g = LOCALE_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if let Some(name) = thread_locale::setlocale(category, None) {
        return f(name.as_deref());
    }
    // SAFETY: a query; the string stays valid until the next setlocale
    // call, which LOCALE_MUTEX holds off.
    let name = unsafe { libc::setlocale(category, std::ptr::null()) };
    if name.is_null() {
        return f(None);
    }
    // SAFETY: a NUL-terminated string (see above).
    f(Some(unsafe { CStr::from_ptr(name) }.to_bytes()))
}

/// `localeconv()` of the current locale.
#[must_use]
pub fn localeconv() -> Lconv {
    let _g = LOCALE_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: localeconv returns a pointer to a static structure valid
    // until the next localeconv/setlocale call; it is copied under LOCALE_MUTEX.
    let l = unsafe { libc::localeconv() };
    if l.is_null() {
        return Lconv::default();
    }
    // SAFETY: `l` is non-NULL and points to a valid lconv.
    let l = unsafe { &*l };
    let s = |p: *const libc::c_char| from_cstr(p).unwrap_or_default();
    let g = |p: *const libc::c_char| -> Vec<i8> {
        #[allow(clippy::cast_possible_wrap)]
        s(p).into_iter().map(|b| b as i8).collect()
    };
    Lconv {
        strings: vec![
            ("decimal_point", s(l.decimal_point)),
            ("thousands_sep", s(l.thousands_sep)),
            ("int_curr_symbol", s(l.int_curr_symbol)),
            ("currency_symbol", s(l.currency_symbol)),
            ("mon_decimal_point", s(l.mon_decimal_point)),
            ("mon_thousands_sep", s(l.mon_thousands_sep)),
            ("positive_sign", s(l.positive_sign)),
            ("negative_sign", s(l.negative_sign)),
        ],
        #[allow(clippy::cast_possible_wrap)]
        chars: vec![
            ("int_frac_digits", l.int_frac_digits as i8),
            ("frac_digits", l.frac_digits as i8),
            ("p_cs_precedes", l.p_cs_precedes as i8),
            ("p_sep_by_space", l.p_sep_by_space as i8),
            ("n_cs_precedes", l.n_cs_precedes as i8),
            ("n_sep_by_space", l.n_sep_by_space as i8),
            ("p_sign_posn", l.p_sign_posn as i8),
            ("n_sign_posn", l.n_sign_posn as i8),
        ],
        grouping: g(l.grouping),
        mon_grouping: g(l.mon_grouping),
    }
}

/// `nl_langinfo(item)`.
#[must_use]
pub fn nl_langinfo(item: i32) -> Option<Vec<u8>> {
    let _g = LOCALE_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: nl_langinfo accepts any item value and returns a pointer to
    // a string valid until the next locale change; it is copied under LOCALE_MUTEX.
    from_cstr(unsafe { libc::nl_langinfo(item) })
}

// ------------------------------------------------------------- network

extern "C" {
    fn inet_pton(af: libc::c_int, src: *const libc::c_char, dst: *mut libc::c_void) -> libc::c_int;
    fn inet_ntop(
        af: libc::c_int,
        src: *const libc::c_void,
        dst: *mut libc::c_char,
        size: libc::socklen_t,
    ) -> *const libc::c_char;
    fn gethostbyname_r(
        name: *const libc::c_char,
        ret: *mut libc::hostent,
        buf: *mut libc::c_char,
        buflen: libc::size_t,
        result: *mut *mut libc::hostent,
        h_errnop: *mut libc::c_int,
    ) -> libc::c_int;
    fn getnameinfo(
        sa: *const libc::sockaddr,
        salen: libc::socklen_t,
        host: *mut libc::c_char,
        hostlen: libc::socklen_t,
        serv: *mut libc::c_char,
        servlen: libc::socklen_t,
        flags: libc::c_int,
    ) -> libc::c_int;
    fn res_search(
        dname: *const libc::c_char,
        class: libc::c_int,
        typ: libc::c_int,
        answer: *mut u8,
        anslen: libc::c_int,
    ) -> libc::c_int;
    fn __h_errno_location() -> *mut libc::c_int;
}

/// `inet_pton(af, src)`: the packed address (4 or 16 bytes).
#[must_use]
pub fn inet_pton_raw(af: i32, src: &[u8]) -> Option<Vec<u8>> {
    let end = src.iter().position(|&c| c == 0).unwrap_or(src.len());
    let src = &src[..end];
    if af == libc::AF_INET {
        return parse_ipv4(src).map(|a| a.to_vec());
    }
    // A stack copy with its NUL (an address is at most 45 bytes).
    let mut z = [0u8; 64];
    if src.len() >= z.len() {
        return None;
    }
    z[..src.len()].copy_from_slice(src);
    let mut buf = [0u8; 16];
    // SAFETY: `z` is NUL-terminated; `buf` has room for an in6_addr.
    let r = unsafe { inet_pton(af, z.as_ptr().cast(), buf.as_mut_ptr().cast()) };
    if r <= 0 {
        return None;
    }
    Some(buf[..if af == libc::AF_INET { 4 } else { 16 }].to_vec())
}

/// glibc's `inet_pton4`: four decimal octets, no leading zeros, no spaces.
pub(crate) fn parse_ipv4(src: &[u8]) -> Option<[u8; 4]> {
    let mut out = [0u8; 4];
    let mut octet = 0usize;
    let mut val = 0u32;
    let mut digits = 0u32;
    for &c in src {
        if c.is_ascii_digit() {
            if digits > 0 && val == 0 {
                return None;
            }
            val = val * 10 + u32::from(c - b'0');
            if val > 255 {
                return None;
            }
            digits += 1;
        } else if c == b'.' && digits > 0 && octet < 3 {
            out[octet] = u8::try_from(val).ok()?;
            octet += 1;
            val = 0;
            digits = 0;
        } else {
            return None;
        }
    }
    if digits == 0 || octet != 3 {
        return None;
    }
    out[3] = u8::try_from(val).ok()?;
    Some(out)
}

/// `inet_ntop(af, src)`: `src` must be 4 (`AF_INET`) or 16 bytes.
#[must_use]
pub fn inet_ntop_raw(af: i32, src: &[u8]) -> Option<String> {
    let need = if af == libc::AF_INET { 4 } else { 16 };
    if src.len() != need {
        return None;
    }
    let mut buf = [0u8; 64];
    // SAFETY: `src` holds a full address of the family; `buf` is writable
    // for its stated length.
    let r = unsafe { inet_ntop(af, src.as_ptr().cast(), buf.as_mut_ptr().cast(), 64) };
    if r.is_null() {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
    Some(php_runtime::message::text(&buf[..end]).into_owned())
}

/// `gethostname()`.
pub fn gethostname() -> Result<Vec<u8>, i32> {
    let mut buf = [0u8; 256];
    // SAFETY: `buf` is writable for `len` bytes (one spare for the NUL).
    let r = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len() - 1) };
    if r != 0 {
        return Err(errno());
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Ok(buf[..end].to_vec())
}

/// `gethostbyname(name)`: the IPv4 addresses of `h_addr_list`, or `None`.
#[must_use]
#[allow(clippy::many_single_char_names)]
pub fn gethostbyname(name: &[u8]) -> Option<Vec<[u8; 4]>> {
    let c = cstring(name);
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        // SAFETY: zeroed hostent is valid storage for the out-parameter.
        let mut he: libc::hostent = unsafe { std::mem::zeroed() };
        let mut result: *mut libc::hostent = ptr::null_mut();
        let mut herr = 0;
        // SAFETY: all pointers are valid; `buf` is writable for its length.
        let r = unsafe {
            gethostbyname_r(
                c.as_ptr(),
                &raw mut he,
                buf.as_mut_ptr().cast(),
                buf.len(),
                &raw mut result,
                &raw mut herr,
            )
        };
        if r == libc::ERANGE && buf.len() < 1 << 20 {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if r != 0 || result.is_null() || he.h_addrtype != libc::AF_INET || he.h_length != 4 {
            return None;
        }
        let mut out = Vec::new();
        let mut i = 0;
        loop {
            // SAFETY: h_addr_list is a NULL-terminated array of pointers
            // to 4-byte addresses inside `buf`.
            let p = unsafe { *he.h_addr_list.add(i) };
            if p.is_null() {
                break;
            }
            let mut a = [0u8; 4];
            // SAFETY: each entry points to h_length (4) bytes.
            unsafe { ptr::copy_nonoverlapping(p.cast::<u8>(), a.as_mut_ptr(), 4) };
            out.push(a);
            i += 1;
        }
        return Some(out);
    }
}

/// Reverse lookup with `getnameinfo(..., NI_NAMEREQD)` of a packed IPv4
/// (4 bytes) or IPv6 (16 bytes) address.
#[must_use]
pub fn reverse_lookup(addr: &[u8]) -> Option<Vec<u8>> {
    let mut host = [0u8; 1025];
    let r = match addr.len() {
        4 => {
            // SAFETY: zeroed sockaddr_in is a valid value.
            let mut sa: libc::sockaddr_in = unsafe { std::mem::zeroed() };
            sa.sin_family = libc::sa_family_t::try_from(libc::AF_INET).unwrap_or(2);
            sa.sin_addr.s_addr = u32::from_ne_bytes([addr[0], addr[1], addr[2], addr[3]]);
            // SAFETY: `sa` is a properly sized sockaddr_in; `host` is writable.
            unsafe {
                getnameinfo(
                    (&raw const sa).cast(),
                    libc::socklen_t::try_from(std::mem::size_of::<libc::sockaddr_in>())
                        .unwrap_or(16),
                    host.as_mut_ptr().cast(),
                    1025,
                    ptr::null_mut(),
                    0,
                    libc::NI_NAMEREQD,
                )
            }
        }
        16 => {
            // SAFETY: zeroed sockaddr_in6 is a valid value.
            let mut sa: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
            sa.sin6_family = libc::sa_family_t::try_from(libc::AF_INET6).unwrap_or(10);
            sa.sin6_addr.s6_addr.copy_from_slice(addr);
            // SAFETY: as above for sockaddr_in6.
            unsafe {
                getnameinfo(
                    (&raw const sa).cast(),
                    libc::socklen_t::try_from(std::mem::size_of::<libc::sockaddr_in6>())
                        .unwrap_or(28),
                    host.as_mut_ptr().cast(),
                    1025,
                    ptr::null_mut(),
                    0,
                    libc::NI_NAMEREQD,
                )
            }
        }
        _ => return None,
    };
    if r != 0 {
        return None;
    }
    let end = host.iter().position(|&c| c == 0).unwrap_or(0);
    Some(host[..end].to_vec())
}

/// `getservbyname(name, proto)`: the port in host order.
#[must_use]
pub fn getservbyname(name: &[u8], proto: &[u8]) -> Option<u16> {
    let (n, p) = (cstring(name), cstring(proto));
    // SAFETY: valid C strings; the static result is read immediately.
    let s = unsafe { libc::getservbyname(n.as_ptr(), p.as_ptr()) };
    if s.is_null() {
        return None;
    }
    // SAFETY: non-NULL servent from libc.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let port = unsafe { (*s).s_port } as u16;
    Some(u16::from_be(port))
}

/// `getservbyport(htons(port), proto)`: the service name.
#[must_use]
pub fn getservbyport(port: u16, proto: &[u8]) -> Option<Vec<u8>> {
    let p = cstring(proto);
    // SAFETY: valid C string; the static result is copied immediately.
    let s = unsafe { libc::getservbyport(i32::from(port.to_be()), p.as_ptr()) };
    if s.is_null() {
        return None;
    }
    // SAFETY: non-NULL servent from libc.
    from_cstr(unsafe { (*s).s_name })
}

/// `getprotobyname(name)`.
#[must_use]
pub fn getprotobyname(name: &[u8]) -> Option<i64> {
    let n = cstring(name);
    // SAFETY: valid C string; the static result is read immediately.
    let p = unsafe { libc::getprotobyname(n.as_ptr()) };
    if p.is_null() {
        return None;
    }
    // SAFETY: non-NULL protoent from libc.
    Some(i64::from(unsafe { (*p).p_proto }))
}

/// `getprotobynumber(proto)`.
#[must_use]
pub fn getprotobynumber(proto: i32) -> Option<Vec<u8>> {
    // SAFETY: no preconditions; the static result is copied immediately.
    let p = unsafe { libc::getprotobynumber(proto) };
    if p.is_null() {
        return None;
    }
    // SAFETY: non-NULL protoent from libc.
    from_cstr(unsafe { (*p).p_name })
}

/// A socket address from `getifaddrs()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SockAddr {
    /// IPv4 address bytes.
    V4([u8; 4]),
    /// IPv6 address bytes.
    V6([u8; 16]),
    /// Another family (only the family number is known).
    Other(i64),
}

impl SockAddr {
    /// The address family number.
    #[must_use]
    pub fn family(&self) -> i64 {
        match self {
            SockAddr::V4(_) => i64::from(libc::AF_INET),
            SockAddr::V6(_) => i64::from(libc::AF_INET6),
            SockAddr::Other(f) => *f,
        }
    }
}

/// One `struct ifaddrs` entry.
#[derive(Debug, Clone)]
pub struct IfAddr {
    /// Interface name.
    pub name: Vec<u8>,
    /// `ifa_flags`.
    pub flags: u32,
    /// `ifa_addr`.
    pub addr: Option<SockAddr>,
    /// `ifa_netmask`.
    pub netmask: Option<SockAddr>,
    /// `ifa_broadaddr` / `ifa_dstaddr` (the union).
    pub broad_or_dst: Option<SockAddr>,
}

fn sockaddr(p: *const libc::sockaddr) -> Option<SockAddr> {
    if p.is_null() {
        return None;
    }
    // SAFETY: non-NULL sockaddr from getifaddrs; the family tells which
    // larger structure it really is.
    let fam = i32::from(unsafe { (*p).sa_family });
    Some(match fam {
        libc::AF_INET => {
            // SAFETY: AF_INET entries are sockaddr_in; read unaligned to
            // not rely on the allocation's alignment.
            #[allow(clippy::cast_ptr_alignment)]
            let sa = unsafe { ptr::read_unaligned(p.cast::<libc::sockaddr_in>()) };
            SockAddr::V4(sa.sin_addr.s_addr.to_ne_bytes())
        }
        libc::AF_INET6 => {
            // SAFETY: AF_INET6 entries are sockaddr_in6 (read unaligned).
            #[allow(clippy::cast_ptr_alignment)]
            let sa = unsafe { ptr::read_unaligned(p.cast::<libc::sockaddr_in6>()) };
            SockAddr::V6(sa.sin6_addr.s6_addr)
        }
        f => SockAddr::Other(i64::from(f)),
    })
}

/// `getifaddrs()`.
pub fn getifaddrs() -> Result<Vec<IfAddr>, i32> {
    let mut addrs: *mut libc::ifaddrs = ptr::null_mut();
    // SAFETY: out-pointer is valid.
    if unsafe { libc::getifaddrs(&raw mut addrs) } != 0 {
        return Err(errno());
    }
    let mut out = Vec::new();
    let mut p = addrs;
    while !p.is_null() {
        // SAFETY: `p` walks the list returned by getifaddrs.
        let ifa = unsafe { &*p };
        out.push(IfAddr {
            name: from_cstr(ifa.ifa_name).unwrap_or_default(),
            flags: ifa.ifa_flags,
            addr: sockaddr(ifa.ifa_addr),
            netmask: sockaddr(ifa.ifa_netmask),
            broad_or_dst: sockaddr(ifa.ifa_ifu),
        });
        p = ifa.ifa_next;
    }
    // SAFETY: `addrs` came from getifaddrs and is freed once.
    unsafe { libc::freeifaddrs(addrs) };
    Ok(out)
}

/// `res_search(name, C_IN, type)`: the raw answer, or the resolver's
/// `h_errno` on failure.
pub fn res_query(name: &[u8], rtype: i32) -> Result<Vec<u8>, i32> {
    let c = cstring(name);
    let mut buf = vec![0u8; 65536];
    // SAFETY: `buf` is writable for 65536 bytes; `c` is NUL-terminated.
    let n = unsafe { res_search(c.as_ptr(), 1, rtype, buf.as_mut_ptr(), 65536) };
    if n < 0 {
        // SAFETY: h_errno location is thread-local and always valid.
        return Err(unsafe { *__h_errno_location() });
    }
    buf.truncate(usize::try_from(n).unwrap_or(0).min(65536));
    Ok(buf)
}

// ------------------------------------------------------------- syslog

/// `openlog(ident, option, facility)`; the identity string is kept alive.
pub fn openlog(ident: &[u8], option: i32, facility: i32) {
    static IDENT: std::sync::Mutex<Option<CString>> = std::sync::Mutex::new(None);
    let c = cstring(ident);
    let mut guard = IDENT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: the C string is stored in a static before and while syslog
    // uses it; the previous one is replaced only after openlog switched.
    unsafe { libc::openlog(c.as_ptr(), option, facility) };
    *guard = Some(c);
}

/// `syslog(priority, "%s", message)` (cut at the first NUL).
pub fn syslog(priority: i32, message: &[u8]) {
    let m = cstring(message);
    // SAFETY: "%s" with a valid C string argument.
    unsafe { libc::syslog(priority, c"%s".as_ptr(), m.as_ptr()) };
}

/// `closelog()`.
pub fn closelog() {
    // SAFETY: no preconditions.
    unsafe { libc::closelog() };
}

// ------------------------------------------------------------- environment

/// `tsrm_env_lock()`: serializes process environment reads and writes
/// across threads while keeping process-wide semantics as in php-src ZTS.
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The raw `environ` entries, in order.
#[must_use]
pub fn environ_entries() -> Vec<Vec<u8>> {
    let _g = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut out = Vec::new();
    // SAFETY: `environ` is a NULL-terminated array of C strings; each is
    // copied immediately under ENV_LOCK.
    unsafe {
        let mut p = environ_ptr();
        while !p.is_null() && !(*p).is_null() {
            out.push(CStr::from_ptr(*p).to_bytes().to_vec());
            p = p.add(1);
        }
    }
    out
}

/// `getenv(name)`.
#[must_use]
pub fn getenv(name: &[u8]) -> Option<Vec<u8>> {
    let c = cstring(name);
    let _g = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: valid C string; the result is copied immediately under ENV_LOCK.
    from_cstr(unsafe { libc::getenv(c.as_ptr()) })
}

/// Counts the changes `setenv`/`unsetenv` made to the process environment,
/// so a SAPI that derives `$_SERVER`/`$_ENV` from it can keep what it built
/// until the environment changes ([`env_generation`]).
static ENV_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The number of environment changes made through [`setenv`] and
/// [`unsetenv`] so far: equal values on two calls mean the environment is
/// as it was (`putenv()` is the only writer in a running server).
#[must_use]
pub fn env_generation() -> u64 {
    ENV_GENERATION.load(std::sync::atomic::Ordering::Acquire)
}

/// `setenv(name, value, 1) == 0`.
#[must_use]
pub fn setenv(name: &[u8], value: &[u8]) -> bool {
    let (n, v) = (cstring(name), cstring(value));
    let _g = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: valid C strings; setenv copies them under ENV_LOCK.
    let ok = unsafe { libc::setenv(n.as_ptr(), v.as_ptr(), 1) == 0 };
    // After the change: a reader that saw the old count may have built
    // from either environment, and rebuilds at the next one.
    ENV_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
    ok
}

/// `unsetenv(name)`.
pub fn unsetenv(name: &[u8]) {
    let n = cstring(name);
    let _g = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: valid C string under ENV_LOCK.
    unsafe {
        libc::unsetenv(n.as_ptr());
    }
    ENV_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
}

/// `tzset()` (after `putenv("TZ=...")`).
pub fn tzset() {
    extern "C" {
        fn tzset();
    }
    let _g = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: serialized with environment mutations under ENV_LOCK.
    unsafe { tzset() };
}

// ------------------------------------------------------------- process info

/// `uname()` fields: sysname, nodename, release, version, machine.
#[must_use]
pub fn uname() -> Option<[Vec<u8>; 5]> {
    // SAFETY: zeroed utsname is valid storage for the out-parameter.
    let mut u: libc::utsname = unsafe { std::mem::zeroed() };
    // SAFETY: `u` is a valid utsname.
    if unsafe { libc::uname(&raw mut u) } == -1 {
        return None;
    }
    let f = |a: &[libc::c_char]| -> Vec<u8> {
        #[allow(clippy::cast_sign_loss)]
        a.iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect()
    };
    Some([
        f(&u.sysname),
        f(&u.nodename),
        f(&u.release),
        f(&u.version),
        f(&u.machine),
    ])
}

/// `getloadavg()` of 3 samples.
#[must_use]
pub fn getloadavg() -> Option<[f64; 3]> {
    let mut l = [0f64; 3];
    // SAFETY: `l` has room for 3 doubles.
    if unsafe { libc::getloadavg(l.as_mut_ptr(), 3) } == -1 {
        return None;
    }
    Some(l)
}

/// `getrusage(who)` as `(name, value)` pairs in PHP's order.
#[must_use]
pub fn getrusage(children: bool) -> Option<Vec<(&'static str, i64)>> {
    // SAFETY: zeroed rusage is valid storage.
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    let who = if children {
        libc::RUSAGE_CHILDREN
    } else {
        libc::RUSAGE_SELF
    };
    // SAFETY: `u` is valid storage.
    if unsafe { libc::getrusage(who, &raw mut u) } == -1 {
        return None;
    }
    #[allow(clippy::useless_conversion)]
    Some(vec![
        ("ru_oublock", i64::from(u.ru_oublock)),
        ("ru_inblock", i64::from(u.ru_inblock)),
        ("ru_msgsnd", i64::from(u.ru_msgsnd)),
        ("ru_msgrcv", i64::from(u.ru_msgrcv)),
        ("ru_maxrss", i64::from(u.ru_maxrss)),
        ("ru_ixrss", i64::from(u.ru_ixrss)),
        ("ru_idrss", i64::from(u.ru_idrss)),
        ("ru_minflt", i64::from(u.ru_minflt)),
        ("ru_majflt", i64::from(u.ru_majflt)),
        ("ru_nsignals", i64::from(u.ru_nsignals)),
        ("ru_nvcsw", i64::from(u.ru_nvcsw)),
        ("ru_nivcsw", i64::from(u.ru_nivcsw)),
        ("ru_nswap", i64::from(u.ru_nswap)),
        ("ru_utime.tv_usec", i64::from(u.ru_utime.tv_usec)),
        ("ru_utime.tv_sec", i64::from(u.ru_utime.tv_sec)),
        ("ru_stime.tv_usec", i64::from(u.ru_stime.tv_usec)),
        ("ru_stime.tv_sec", i64::from(u.ru_stime.tv_sec)),
    ])
}

/// `getpid()`.
#[must_use]
pub fn getpid() -> i64 {
    i64::from(php_support::process::getpid())
}

/// `getuid()`/`getgid()`.
#[must_use]
pub fn getuid_gid() -> (i64, i64) {
    (
        i64::from(php_support::process::getuid()),
        i64::from(php_support::process::getgid()),
    )
}

/// `gettimeofday()` as `(sec, usec)`.
#[must_use]
pub fn gettimeofday() -> (i64, i64) {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (
        i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        i64::from(d.subsec_micros()),
    )
}

/// `clock_gettime(CLOCK_MONOTONIC)` in nanoseconds (`zend_hrtime()`).
#[must_use]
pub fn hrtime_ns() -> u64 {
    // SAFETY: zeroed timespec is valid storage.
    let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
    // SAFETY: `ts` is valid storage.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut ts) };
    u64::try_from(ts.tv_sec).unwrap_or(0) * 1_000_000_000 + u64::try_from(ts.tv_nsec).unwrap_or(0)
}

/// `sleep(secs)`: the unslept seconds when interrupted.
#[must_use]
pub fn sleep(secs: u32) -> u32 {
    // SAFETY: no preconditions.
    unsafe { libc::sleep(secs) }
}

/// `usleep(usecs)`.
pub fn usleep(usecs: u32) {
    php_support::process::usleep(usecs);
}

/// `nanosleep(req, &rem)`: `Ok(())`, `Err(Some(rem))` on EINTR, or
/// `Err(None)` on other errors.
pub fn nanosleep(sec: i64, nsec: i64) -> Result<(), Option<(i64, i64)>> {
    #[allow(clippy::cast_possible_truncation)]
    let req = libc::timespec {
        tv_sec: sec as libc::time_t,
        tv_nsec: nsec as libc::c_long,
    };
    // SAFETY: zeroed timespec is valid storage.
    let mut rem: libc::timespec = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid.
    if unsafe { libc::nanosleep(&raw const req, &raw mut rem) } == 0 {
        return Ok(());
    }
    if errno() == libc::EINTR {
        #[allow(clippy::useless_conversion)]
        return Err(Some((i64::from(rem.tv_sec), i64::from(rem.tv_nsec))));
    }
    Err(None)
}

/// `stat(path)`: `(st_ino, st_mtime)`.
#[must_use]
pub fn stat_ino_mtime(path: &[u8]) -> Option<(i64, i64)> {
    let c = cstring(path);
    // SAFETY: zeroed stat is valid storage.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: valid path and storage.
    if unsafe { libc::stat(c.as_ptr(), &raw mut st) } != 0 {
        return None;
    }
    #[allow(clippy::cast_possible_wrap)]
    Some((st.st_ino as i64, st.st_mtime))
}

/// `ftok(path, proj)`.
#[cfg(not(target_os = "emscripten"))]
#[must_use]
pub fn ftok(path: &[u8], proj: u8) -> i64 {
    let c = cstring(path);
    // SAFETY: valid C string.
    i64::from(unsafe { libc::ftok(c.as_ptr(), i32::from(proj)) })
}

/// `ftok(path, proj)` stub on Emscripten (no SysV IPC).
#[cfg(target_os = "emscripten")]
#[must_use]
pub fn ftok(_path: &[u8], _proj: u8) -> i64 {
    -1
}

/// `strsignal(sig)`.
#[must_use]
pub fn strsignal(sig: i32) -> String {
    // SAFETY: strsignal returns a pointer to a static or thread-local
    // string, copied immediately.
    from_cstr(unsafe { libc::strsignal(sig) }).map_or_else(
        || format!("Unknown signal {sig}"),
        |b| php_runtime::message::text(&b).into_owned(),
    )
}

/// `time(NULL)`.
#[must_use]
pub fn now() -> i64 {
    gettimeofday().0
}

/// A zero-initialised array of `u64` words allocated directly from the
/// system allocator ([`std::alloc::System`]), bypassing the process's
/// global allocator.
///
/// Argon2's working memory (`memory_cost` KiB, 64 MiB by default) is
/// allocated with plain `malloc()` by libargon2, so Zend's `memory_limit`
/// never sees it; the phprust binary installs a counting global allocator
/// that enforces `memory_limit`, so this buffer must not go through it.
pub struct UntrackedWords {
    ptr: std::ptr::NonNull<u64>,
    len: usize,
}

impl UntrackedWords {
    /// Allocates `len` zeroed words; `None` if the allocation fails.
    #[must_use]
    pub fn zeroed(len: usize) -> Option<Self> {
        use std::alloc::{GlobalAlloc, Layout, System};
        if len == 0 {
            return Some(UntrackedWords {
                ptr: std::ptr::NonNull::dangling(),
                len: 0,
            });
        }
        let layout = Layout::array::<u64>(len).ok()?;
        // SAFETY: `layout` has a non-zero size (len > 0); the returned
        // pointer is checked for null and freed in `Drop` with the same
        // allocator and layout. It is aligned for `u64` because `layout`
        // was built with `u64`'s alignment.
        let raw = unsafe { System.alloc_zeroed(layout) };
        #[allow(clippy::cast_ptr_alignment)] // aligned by `layout`
        std::ptr::NonNull::new(raw.cast::<u64>()).map(|ptr| UntrackedWords { ptr, len })
    }
}

impl std::ops::Deref for UntrackedWords {
    type Target = [u64];
    fn deref(&self) -> &[u64] {
        // SAFETY: `ptr` points to `len` initialised (zeroed) `u64`s owned by
        // `self` (or is dangling with `len == 0`).
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }
}

impl std::ops::DerefMut for UntrackedWords {
    fn deref_mut(&mut self) -> &mut [u64] {
        // SAFETY: as in `deref`, and `&mut self` guarantees exclusivity.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }
}

impl Drop for UntrackedWords {
    fn drop(&mut self) {
        use std::alloc::{GlobalAlloc, Layout, System};
        if self.len == 0 {
            return;
        }
        if let Ok(layout) = Layout::array::<u64>(self.len) {
            // SAFETY: allocated in `zeroed` by `System` with this layout.
            unsafe { System.dealloc(self.ptr.as_ptr().cast::<u8>(), layout) };
        }
    }
}

impl std::fmt::Debug for UntrackedWords {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "UntrackedWords({} words)", self.len)
    }
}

/// `strptime(3)` on a zeroed `struct tm` (`memset` first, as
/// `PHP_FUNCTION(strptime)` does). Both strings end at their first NUL, as
/// the C `char *` arguments do. Returns the filled `tm` and the byte offset
/// of the unparsed rest of `input`, `None` when `strptime` fails.
#[must_use]
pub fn strptime(input: &[u8], format: &[u8]) -> Option<(libc::tm, usize)> {
    let cut = |s: &[u8]| -> Vec<u8> { s.iter().take_while(|&&c| c != 0).copied().collect() };
    let c_input = CString::new(cut(input)).ok()?;
    let c_format = CString::new(cut(format)).ok()?;
    // SAFETY: `libc::tm` is plain old data; all-zero is a valid value.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both strings are NUL-terminated and outlive the call; `tm`
    // is a valid, writable `struct tm`.
    let rest = unsafe { libc::strptime(c_input.as_ptr(), c_format.as_ptr(), &mut tm) };
    if rest.is_null() {
        return None;
    }
    // SAFETY: on success strptime returns a pointer into `c_input`, at or
    // before its NUL terminator, so both pointers belong to one allocation.
    let offset = unsafe { rest.cast_const().offset_from(c_input.as_ptr()) };
    let offset = usize::try_from(offset).ok()?;
    Some((tm, offset.min(c_input.as_bytes().len())))
}

#[cfg(test)]
mod inet_tests {
    use super::*;

    fn libc_pton4(s: &[u8]) -> Option<Vec<u8>> {
        let c = cstring(s);
        let mut buf = [0u8; 4];
        // SAFETY: `c` is NUL-terminated; `buf` holds an in_addr.
        let r = unsafe { inet_pton(libc::AF_INET, c.as_ptr(), buf.as_mut_ptr().cast()) };
        (r > 0).then(|| buf.to_vec())
    }

    #[test]
    fn ipv4_parser_matches_libc() {
        for s in [
            "127.0.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "256.1.1.1",
            "1.2.3",
            "1.2.3.4.5",
            "01.2.3.4",
            "1.2.3.04",
            "0.0.0.0",
            "1..2.3",
            ".1.2.3",
            "1.2.3.",
            " 1.2.3.4",
            "1.2.3.4 ",
            "a.b.c.d",
            "1.2.3.-4",
            "",
            "0",
            "00.0.0.0",
            "1111.1.1.1",
            "300.0.0.0",
        ] {
            assert_eq!(
                inet_pton_raw(libc::AF_INET, s.as_bytes()),
                libc_pton4(s.as_bytes()),
                "{s:?}"
            );
        }
    }
}

#[cfg(test)]
mod env_generation_tests {
    use super::*;

    #[test]
    fn every_change_of_the_environment_advances_the_count() {
        let before = env_generation();
        assert!(setenv(b"PHPRS_ENV_GENERATION_TEST", b"1"));
        let set = env_generation();
        assert!(set > before);
        unsetenv(b"PHPRS_ENV_GENERATION_TEST");
        assert!(env_generation() > set);
    }
}
