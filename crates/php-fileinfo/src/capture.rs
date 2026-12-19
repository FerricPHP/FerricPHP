// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Capturing what libmagic writes to `stderr`.
//!
//! PHP's bundled libmagic routes `file_magwarn()` (magic-file parse
//! warnings such as ``offset `a' invalid``) through `php_error_docref()`.
//! The system library prints them with `fprintf(stderr, …)` instead, as
//! `"<file>, <line>: Warning: <message>\n"`.  To surface them as PHP
//! warnings, the C library's `stderr` stream pointer points at a cookie
//! stream while the library runs; the stream keeps what the capturing
//! thread writes and passes every other thread's writes on to descriptor 2
//! unchanged, so another request's output in a threaded server is never
//! swallowed.  A lock keeps captures from overlapping.  Only C stdio
//! writes to `stderr` are redirected; output written to descriptor 2
//! directly (PHP's `STDERR`, Rust's `std::io::stderr`) never is.
//!
//! Without glibc (musl's `stderr` is a `const` pointer that cannot be
//! repointed), descriptor 2 itself points at a temporary file for the
//! window, which also captures whatever another thread writes to it then.

#![allow(unsafe_code)]

pub(crate) use imp::with_captured_stderr;

#[cfg(target_env = "gnu")]
mod imp {
    use std::cell::RefCell;
    use std::ffi::{c_char, c_void};
    use std::io::Write;
    use std::sync::atomic::{AtomicPtr, Ordering};
    use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

    use crate::ffi;

    static LOCK: Mutex<()> = Mutex::new(());

    thread_local! {
        /// What this thread has written to the cookie stream during its
        /// capture; `None` outside one.
        static CAPTURED: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
    }

    /// The cookie stream, made once and never closed: another thread may
    /// still be writing through it after `stderr` is restored.
    struct Stream(*mut ffi::FILE);

    // SAFETY: the stream is only ever written through stdio, which locks
    // it for each call.
    unsafe impl Send for Stream {}
    // SAFETY: as above.
    unsafe impl Sync for Stream {}

    fn stream() -> Option<*mut ffi::FILE> {
        static STREAM: OnceLock<Stream> = OnceLock::new();
        let f = STREAM
            .get_or_init(|| {
                let funcs = ffi::cookie_io_functions_t {
                    read: None,
                    write: Some(write),
                    seek: None,
                    close: None,
                };
                // SAFETY: a write-only stream whose cookie is never read.
                let f = unsafe { ffi::fopencookie(std::ptr::null_mut(), c"w".as_ptr(), funcs) };
                if !f.is_null() {
                    // SAFETY: `f` is a fresh, unused stream; unbuffered like
                    // `stderr`.
                    unsafe { ffi::setvbuf(f, std::ptr::null_mut(), ffi::IONBF, 0) };
                }
                Stream(f)
            })
            .0;
        (!f.is_null()).then_some(f)
    }

    /// glibc's `stderr` variable, accessed atomically from this side.
    fn stderr_ptr() -> &'static AtomicPtr<ffi::FILE> {
        // SAFETY: `stderr` is a pointer-sized, pointer-aligned variable
        // that lives for the whole process.
        unsafe { AtomicPtr::from_ptr(&raw mut ffi::stderr) }
    }

    /// The cookie's write function, called on the writing thread.
    unsafe extern "C" fn write(_cookie: *mut c_void, buf: *const c_char, size: usize) -> isize {
        if size == 0 || buf.is_null() {
            return 0;
        }
        // SAFETY: stdio passes `size` readable bytes at `buf`.
        let bytes = unsafe { std::slice::from_raw_parts(buf.cast::<u8>(), size) };
        let kept = CAPTURED
            .try_with(|c| {
                c.try_borrow_mut()
                    .is_ok_and(|mut c| c.as_mut().map(|v| v.extend_from_slice(bytes)).is_some())
            })
            .unwrap_or(false);
        if !kept && std::io::stderr().write_all(bytes).is_err() {
            return -1;
        }
        isize::try_from(size).unwrap_or(isize::MAX)
    }

    /// A capture in progress: `stderr` is restored, and this thread's
    /// buffer cleared, when it is dropped.
    struct Active {
        saved: *mut ffi::FILE,
        _lock: MutexGuard<'static, ()>,
    }

    impl Active {
        fn start(stream: *mut ffi::FILE) -> Self {
            let lock = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
            CAPTURED.with(|c| *c.borrow_mut() = Some(Vec::new()));
            let saved = stderr_ptr().swap(stream, Ordering::SeqCst);
            Active { saved, _lock: lock }
        }

        fn finish(self) -> Vec<u8> {
            let out = CAPTURED.with(|c| c.borrow_mut().take()).unwrap_or_default();
            drop(self);
            out
        }
    }

    impl Drop for Active {
        fn drop(&mut self) {
            stderr_ptr().store(self.saved, Ordering::SeqCst);
            let _ = CAPTURED.try_with(|c| c.borrow_mut().take());
        }
    }

    /// Runs `f` with the C library's `stderr` captured for this thread and
    /// returns its result together with everything this thread wrote to it
    /// meanwhile.  When the cookie stream cannot be made, `f` still runs and
    /// the captured output is empty.
    pub(crate) fn with_captured_stderr<T>(f: impl FnOnce() -> T) -> (T, Vec<u8>) {
        let Some(stream) = stream() else {
            return (f(), Vec::new());
        };
        let active = Active::start(stream);
        let result = f();
        (result, active.finish())
    }

    #[cfg(test)]
    mod tests {
        use super::{stderr_ptr, stream, with_captured_stderr, LOCK};
        use crate::ffi;
        use std::sync::atomic::Ordering;
        use std::sync::PoisonError;

        /// Whether `stderr` is the cookie stream while no capture runs (the
        /// lock is free only between captures, which other tests make too).
        fn left_installed() -> bool {
            let _lock = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
            stream() == Some(stderr_ptr().load(Ordering::SeqCst))
        }

        fn c_write(s: &std::ffi::CStr) {
            // SAFETY: a NUL-terminated string to the current `stderr`.
            unsafe { ffi::fputs(s.as_ptr(), stderr_ptr().load(Ordering::SeqCst)) };
        }

        #[test]
        fn captures_c_stdio_writes() {
            let ((), out) = with_captured_stderr(|| {
                c_write(c"captured, ");
                c_write(c"twice\n");
            });
            assert_eq!(out, b"captured, twice\n");
            assert!(!left_installed());
        }

        /// Another thread's writes in the window go on to descriptor 2.
        #[test]
        fn other_threads_are_not_captured() {
            let ((), out) = with_captured_stderr(|| {
                c_write(c"mine\n");
                std::thread::spawn(|| c_write(c"\n"))
                    .join()
                    .expect("writer thread");
            });
            assert_eq!(out, b"mine\n");
        }

        /// A panic inside the capture still restores `stderr`.
        #[test]
        fn restored_after_a_panic() {
            let r = std::panic::catch_unwind(|| with_captured_stderr(|| panic!("in capture")));
            assert!(r.is_err());
            assert!(!left_installed());
            let ((), out) = with_captured_stderr(|| c_write(c"after\n"));
            assert_eq!(out, b"after\n");
        }
    }
}

#[cfg(not(target_env = "gnu"))]
mod imp {
    use std::fs::File;
    use std::io::{Read, Seek, SeekFrom};
    use std::os::fd::AsRawFd;
    use std::sync::Mutex;

    use crate::ffi;

    static LOCK: Mutex<()> = Mutex::new(());

    /// Runs `f` with `stderr` redirected and returns its result together
    /// with everything written to fd 2 meanwhile.  When the redirection
    /// cannot be set up, `f` still runs and the captured output is empty.
    pub(crate) fn with_captured_stderr<T>(f: impl FnOnce() -> T) -> (T, Vec<u8>) {
        let guard = LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(mut sink) = temp_file() else {
            return (f(), Vec::new());
        };
        // SAFETY: `dup` only duplicates descriptor 2; a negative result is
        // handled below.
        let saved = unsafe { ffi::dup(2) };
        if saved < 0 {
            return (f(), Vec::new());
        }
        // SAFETY: `sink` is an open file we own for the whole capture; fd 2
        // is restored from `saved` before `sink` is dropped.
        let redirected = unsafe { ffi::dup2(sink.as_raw_fd(), 2) } >= 0;
        let result = f();
        if redirected {
            // SAFETY: `saved` is the duplicate of the original fd 2 made above.
            unsafe { ffi::dup2(saved, 2) };
        }
        // SAFETY: `saved` was returned by `dup` and is closed exactly once.
        unsafe { ffi::close(saved) };
        drop(guard);
        let mut out = Vec::new();
        if redirected && sink.seek(SeekFrom::Start(0)).is_ok() {
            let _ = sink.read_to_end(&mut out);
        }
        (result, out)
    }

    /// An already-unlinked read/write temporary file.
    fn temp_file() -> Option<File> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir();
        for _ in 0..16 {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!(".php-fileinfo-{}-{n}", std::process::id()));
            if let Ok(file) = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&path)
            {
                let _ = std::fs::remove_file(&path);
                return Some(file);
            }
        }
        None
    }
}

/// Turns captured libmagic diagnostics into PHP warning texts: each line's
/// `"<file>, <line>: "` prefix and `"Warning: "` tag are dropped, as PHP's
/// `file_magwarn()` reports only the message.
///
/// php-src's copy never reports a duplicate entry ("For PHP BC: don't
/// warn" in `apprentice_sort()`): that warning goes, with the dump of the
/// two entries (`file_mdump()`, untagged lines) the system library prints
/// after it.
pub(crate) fn magwarn_messages(captured: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(captured);
    let mut out = Vec::new();
    let mut in_duplicate = false;
    for line in text.lines().filter(|l| !l.is_empty()) {
        let msg = line
            .find("Warning: ")
            .map(|i| &line[i + "Warning: ".len()..]);
        match msg {
            Some(m) if m.starts_with("Duplicate magic entry `") => in_duplicate = true,
            Some(m) => {
                in_duplicate = false;
                out.push(m.to_owned());
            }
            None if in_duplicate => {}
            None => out.push(line.to_owned()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_file_and_line_prefix() {
        let msgs = magwarn_messages(
            b"/x/bad.magic, 1: Warning: offset `string' invalid\nWarning: plain\n\nother\n",
        );
        assert_eq!(msgs, ["offset `string' invalid", "plain", "other"]);
    }

    #[test]
    fn drops_duplicate_entry_warnings_and_their_dumps() {
        let msgs = magwarn_messages(
            b"Warning: Duplicate magic entry `x'\n/m, 298: > 0 regex/1024,=a,\"\"]\n\
              *unknown*, 5329: > 0 belong&,=1,\"x\"]\n/m, 3: Warning: kept\nplain\n",
        );
        assert_eq!(msgs, ["kept", "plain"]);
    }
}
