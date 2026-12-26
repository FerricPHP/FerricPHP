// buzzs-rust-php-project - Copyright (c) 2026 Aleks <al-git001@none.at>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! [`super`] on Linux: one thread per process in `epoll_wait()`. The VM's
//! thread adds the connection to the epoll instance when a request starts
//! and takes it out when it ends, a system call each and no wake-up; the
//! thread wakes only when something comes while a script runs.
//!
//! A connection is added for one event (`EPOLLONESHOT`) with the number of
//! its request, which tells a late event of an earlier request apart.
//!
//! A child of `pcntl_fork()` has no such thread and shares its parent's
//! epoll instance: it lets go of it (`sys::on_fork_child`), so what it does
//! with its copy of the connection leaves the parent's watch alone. The
//! request it is in goes on unwatched, as in php-src; its next one has a
//! watch of its own.

use super::super::{fastcgi, sys};
use std::cell::Cell;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};

/// The process's epoll instance (-1: none).
static EPOLL: AtomicI32 = AtomicI32::new(-1);
/// The request being watched (0: none).
static CURRENT: AtomicU64 = AtomicU64::new(0);
/// The request whose connection was seen readable or closed; it then waits
/// for [`rearm`].
static READY: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// The running request's number and connection; 0 when none is watched.
    static RUNNING: Cell<(u64, RawFd)> = const { Cell::new((0, -1)) };
    /// The number of the last watched request.
    static LAST: Cell<u64> = const { Cell::new(0) };
}

/// Starts watching `socket` for the request that runs now. `pending`: input
/// was read ahead already, so the VM is to look at once. When there can be
/// no watch (logged), a gone client shows only when a write fails, as in
/// php-src.
pub fn start(socket: RawFd, pending: bool) {
    if EPOLL.load(Ordering::Acquire) < 0 && !start_thread() {
        return;
    }
    let request = LAST.with(|l| {
        l.set(l.get() + 1);
        l.get()
    });
    RUNNING.with(|r| r.set((request, socket)));
    CURRENT.store(request, Ordering::Release);
    if pending {
        READY.store(request, Ordering::Release);
        php_vm::interrupt::interrupt_handle().request_interrupt();
    } else {
        rearm();
    }
}

/// The request ended, or is about to send its last output: nothing it does
/// from here on wakes the thread.
pub fn stop() {
    let (request, socket) = RUNNING.with(|r| r.replace((0, -1)));
    if request == 0 {
        return;
    }
    CURRENT.store(0, Ordering::Release);
    let epoll = EPOLL.load(Ordering::Acquire);
    if epoll >= 0 {
        // Not in it when it was never added (input read ahead) or was closed
        // meanwhile (`fastcgi_finish_request()`): nothing to take out.
        let _ = sys::epoll_remove(epoll, socket);
    }
}

/// Whether the running request's connection was seen readable or closed
/// since the last call; it then waits for [`rearm`].
pub fn take_ready() -> bool {
    let request = RUNNING.with(Cell::get).0;
    request != 0
        && READY
            .compare_exchange(request, 0, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
}

/// Watches the connection again: what was seen was read and the request
/// goes on.
pub fn rearm() {
    let (request, socket) = RUNNING.with(Cell::get);
    let epoll = EPOLL.load(Ordering::Acquire);
    if request == 0 || epoll < 0 {
        return;
    }
    if let Err(err) = sys::epoll_once(epoll, socket, request) {
        fastcgi::log(&format!(
            "Cannot watch the FastCGI connection for aborts: epoll_ctl: {err}\n"
        ));
    }
}

/// Makes the epoll instance and the thread waiting on it.
fn start_thread() -> bool {
    let failed = |what: &str, err: &std::io::Error| {
        fastcgi::log(&format!(
            "Cannot watch the FastCGI connection for aborts: {what}: {err}\n"
        ));
        false
    };
    let epoll = match sys::epoll_create() {
        Ok(fd) => fd,
        Err(err) => return failed("epoll_create1", &err),
    };
    // The VM thread's interrupt flags (per thread under `zts`), raised from
    // the watch thread.
    let wake = php_vm::interrupt::interrupt_handle();
    // No signal is handled on that thread: one meant to end the VM thread's
    // wait for a connection would leave it waiting.
    let spawned = sys::with_signals_blocked(|| {
        std::thread::Builder::new()
            .name("fcgi-peer".into())
            .spawn(move || watch(epoll, &wake))
    });
    match spawned {
        Ok(_) => {
            EPOLL.store(epoll, Ordering::Release);
            sys::on_fork_child(forget_in_child);
            true
        }
        Err(err) => {
            sys::close(epoll);
            failed("thread", &err)
        }
    }
}

/// After `fork()`, in the child (only what is async-signal-safe there): the
/// thread is not in it, and the epoll instance is the parent's.
extern "C" fn forget_in_child() {
    let epoll = EPOLL.swap(-1, Ordering::AcqRel);
    if epoll >= 0 {
        sys::close(epoll);
    }
    CURRENT.store(0, Ordering::Release);
    READY.store(0, Ordering::Release);
}

/// The thread: tells the VM of each event of the request that runs.
fn watch(epoll: RawFd, wake: &php_vm::interrupt::InterruptHandle) {
    loop {
        match sys::epoll_next(epoll) {
            Ok(request) => {
                if request == CURRENT.load(Ordering::Acquire) {
                    READY.store(request, Ordering::Release);
                    wake.request_interrupt();
                }
            }
            Err(err) => {
                fastcgi::log(&format!(
                    "The FastCGI connection watch stopped: epoll_wait: {err}\n"
                ));
                return;
            }
        }
    }
}
