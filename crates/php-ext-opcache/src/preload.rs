// Derived from php-src ext/opcache/ZendAccelerator.c. Similarity metric to original: 5%
//   Copyright © The PHP Group and Contributors.
//   Authors: Andi Gutmans <andi@php.net>
//            Zeev Suraski <zeev@php.net>
//            Stanislav Malyshev <stas@zend.com>
//            Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `opcache.preload` at module startup (`accel_finish_startup()`), for every
//! SAPI: whether there is a script to preload, and as whom it runs. A process
//! that is root does not run it itself: a child that became
//! `opcache.preload_user` does, and leaves what the script declared in the
//! shared segment, from where the parent takes it.
//!
//! The SAPI brings the VM (its module startup, which mapped the segment) and
//! the function that runs the script on it ([`Run`]).

use crate::{
    accel_fatal, get_ini_string, is_opcache_enabled, shared_preload_load, shared_preload_publish,
    vm_accel_log, AccelLog,
};
use php_vm::{PersistentDeclarations, Vm};
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};

/// `accel_finish_startup_preload()`: runs the script on the VM and returns
/// what it declared, or the status of a startup that fails.
pub type Run<'a> = &'a dyn Fn(Vm) -> Result<PersistentDeclarations, i32>;

/// What [`subprocess`] made of `opcache.preload`.
pub enum Preload {
    /// Nothing is preloaded.
    Off,
    /// "No subprocess was needed": the script is the caller's to run, on
    /// this VM.
    Here(Box<Vm>),
    /// Another process preloaded: what the segment holds.
    Done(Box<PersistentDeclarations>),
}

impl std::fmt::Debug for Preload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Preload::Off => "Off",
            Preload::Here(_) => "Here",
            Preload::Done(_) => "Done",
        })
    }
}

/// `accel_finish_startup()`: preloads, in this process or in a child that
/// dropped root. What the script declared, if there is one; the status `run`
/// gave when it failed, 1 when the child did. A refused setup ends the
/// process (`ACCEL_LOG_FATAL`, status 254).
pub fn finish_startup(vm: Vm, run: Run<'_>) -> Result<Option<PersistentDeclarations>, i32> {
    match subprocess(vm, run)? {
        Preload::Off => Ok(None),
        Preload::Here(vm) => run(*vm).map(Some),
        Preload::Done(declarations) => Ok(Some(*declarations)),
    }
}

/// [`finish_startup`] short of running the script in this process: for a
/// server whose requests run elsewhere (`php -S`'s workers and request
/// thread), which each call [`finish_startup`] after it and find the segment
/// filled, or that no subprocess is needed.
pub fn subprocess(mut vm: Vm, run: Run<'_>) -> Result<Preload, i32> {
    if !is_opcache_enabled(&vm) || get_ini_string(&vm, "opcache.preload").is_empty() {
        return Ok(Preload::Off);
    }
    if vm.ini_bool("opcache.file_cache_only") {
        vm_accel_log(
            &mut vm,
            AccelLog::Warning,
            "Preloading doesn't work in \"file_cache_only\" mode",
        );
        return Ok(Preload::Off);
    }
    // "Preloading was done in another process".
    if let Some(declarations) = shared_preload_load(&mut vm) {
        return Ok(Preload::Done(Box::new(declarations)));
    }
    let Some(user) = preload_user(&mut vm) else {
        return Ok(Preload::Here(Box::new(vm)));
    };
    // What is buffered is written now, not a second time by the child.
    flush_standard_streams();
    // SAFETY: no other thread of this process is at work during module
    // startup (one that started this thread only waits for it), so none
    // holds a lock the child would find taken for good.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        accel_fatal(&vm, "Preloading failed to fork()");
    }
    if pid == 0 {
        let status = in_child(vm, &user, run);
        flush_standard_streams();
        std::process::exit(status);
    }
    let mut status = 0;
    // SAFETY: `pid` is our child; `status` is ours to write to.
    if unsafe { libc::waitpid(pid, &raw mut status, 0) } < 0 {
        accel_fatal(&vm, &format!("Preloading failed to waitpid({pid})"));
    }
    if !libc::WIFEXITED(status) || libc::WEXITSTATUS(status) != 0 {
        return Err(1);
    }
    match shared_preload_load(&mut vm) {
        Some(declarations) => Ok(Preload::Done(Box::new(declarations))),
        None => accel_fatal(
            &vm,
            "Preloading failed to load the preloaded code from shared memory",
        ),
    }
}

/// The account `opcache.preload_user` names.
struct User {
    name: CString,
    uid: libc::uid_t,
    gid: libc::gid_t,
}

/// The decision of `accel_finish_startup_preload_subprocess()`: the account a
/// child has to become to preload; `None` when this process may preload
/// itself, being that account already or not root.
fn preload_user(vm: &mut Vm) -> Option<User> {
    let name = get_ini_string(vm, "opcache.preload_user");
    // SAFETY: geteuid has no preconditions.
    let euid = unsafe { libc::geteuid() };
    if euid != 0 {
        // Module startup is over once per process and its forks.
        static WARNED: AtomicBool = AtomicBool::new(false);
        if !name.is_empty() && !WARNED.swap(true, Ordering::Relaxed) {
            vm_accel_log(
                vm,
                AccelLog::Warning,
                "\"opcache.preload_user\" is ignored because the current user is not \"root\"",
            );
        }
        return None;
    }
    if name.is_empty() {
        if vm.sapi_is_cli() {
            return None;
        }
        accel_fatal(
            vm,
            "\"opcache.preload\" requires \"opcache.preload_user\" when running under uid 0",
        );
    }
    let entry = CString::new(name.as_str()).ok().and_then(|user| {
        // SAFETY: `user` is NUL-terminated. The ids are copied before another
        // lookup can overwrite libc's static entry.
        let ids = unsafe {
            let entry = libc::getpwnam(user.as_ptr());
            (!entry.is_null()).then(|| ((*entry).pw_uid, (*entry).pw_gid))
        };
        ids.map(|(uid, gid)| User {
            name: user,
            uid,
            gid,
        })
    });
    match entry {
        Some(user) => (user.uid != euid).then_some(user),
        None => accel_fatal(vm, &format!("Preloading failed to getpwnam(\"{name}\")")),
    }
}

/// The child: drops root, preloads and stores what the script declared in the
/// segment. Its exit status.
fn in_child(mut vm: Vm, user: &User, run: Run<'_>) -> i32 {
    if let Err(message) = become_user(user) {
        vm_accel_log(&mut vm, AccelLog::Warning, &message);
        return 1;
    }
    php_vm::ext::php_child_init();
    // Taken in the state the VM starts in, as the loading one's is.
    let fingerprint = vm.compile_fingerprint();
    let log = (
        vm.ini_long("opcache.log_verbosity_level"),
        get_ini_string(&vm, "opcache.error_log"),
    );
    match run(vm) {
        Ok(declarations) if shared_preload_publish(fingerprint, &declarations) => 0,
        Ok(_) => {
            crate::accel_log(
                log.0,
                &log.1,
                AccelLog::Fatal,
                "Preloading failed to store the preloaded code in shared memory",
            );
            254
        }
        Err(_) => 1,
    }
}

/// `setgid()`, `initgroups()`, `setuid()`; the message for the one that failed.
fn become_user(user: &User) -> Result<(), String> {
    let User { name, uid, gid } = user;
    // SAFETY: plain credential calls; the name is NUL-terminated.
    unsafe {
        if libc::setgid(*gid) < 0 {
            return Err(format!("Preloading failed to setgid({gid})"));
        }
        if initgroups(name, *gid) < 0 {
            let name = name.to_string_lossy();
            return Err(format!(
                "Preloading failed to initgroups(\"{name}\", {uid})"
            ));
        }
        if libc::setuid(*uid) < 0 {
            return Err(format!("Preloading failed to setuid({uid})"));
        }
    }
    Ok(())
}

/// `initgroups()`, which Emscripten's libc bindings lack (and where there is
/// no `fork()` either).
#[cfg(not(target_os = "emscripten"))]
unsafe fn initgroups(name: &CString, gid: libc::gid_t) -> libc::c_int {
    // SAFETY: the name is NUL-terminated.
    unsafe { libc::initgroups(name.as_ptr(), gid) }
}

#[cfg(target_os = "emscripten")]
unsafe fn initgroups(_name: &CString, _gid: libc::gid_t) -> libc::c_int {
    -1
}

/// `fflush(stdout)`, `fflush(stderr)`.
fn flush_standard_streams() {
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let _ = std::io::Write::flush(&mut std::io::stderr());
}
