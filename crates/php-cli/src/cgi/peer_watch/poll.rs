// buzzs-rust-php-project - Copyright (c) 2026 Aleks <al-git001@none.at>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! [`super`] where there is no epoll: a thread for each request, in
//! `poll()`. A worker between requests has one thread, so a pre-forking
//! parent still forks a single-threaded process.

use super::super::{fastcgi, sys};
use std::cell::RefCell;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::sync::atomic::{AtomicBool, Ordering};

/// The byte that tells the thread to watch the socket again.
const REARM: u8 = b'r';

/// The thread saw the connection readable or closed, and waits for the VM.
static READY: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The write end of the running watch's control pipe. Closing it ends
    /// the thread.
    static CONTROL: RefCell<Option<File>> = const { RefCell::new(None) };
    /// The watch of the running request.
    static RUNNING: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// Starts watching `socket` for the request that runs now (`pending` input
/// was read ahead: the VM is to look at once).
pub fn start(socket: RawFd, pending: bool) {
    let watch = start_thread(socket, pending);
    RUNNING.with(|r| *r.borrow_mut() = watch);
}

/// The request ended: its watch stops.
pub fn stop() {
    let watch = RUNNING.with(|r| r.borrow_mut().take());
    drop(watch);
}

/// A running watch; dropping it ends and joins the thread.
#[derive(Debug)]
struct Watch {
    thread: Option<std::thread::JoinHandle<()>>,
}

/// Starts watching `socket` for the request that runs now; `None` when the
/// thread could not be started (logged), then a gone client shows only
/// when a write fails, as in php-src.
fn start_thread(socket: RawFd, pending: bool) -> Option<Watch> {
    READY.store(pending, Ordering::Release);
    let (read, write) = match sys::pipe() {
        Ok(ends) => ends,
        Err(err) => {
            fastcgi::log(&format!(
                "Cannot watch the FastCGI connection for aborts: pipe: {err}\n"
            ));
            return None;
        }
    };
    let control = File::from(read);
    // The VM thread's interrupt flags (per thread under `zts`), raised
    // from the watch thread.
    let wake = php_vm::interrupt::interrupt_handle();
    if pending {
        wake.request_interrupt();
    }
    let spawned = std::thread::Builder::new()
        .name("fcgi-peer".into())
        .spawn(move || watch(&control, socket, &wake, !pending));
    match spawned {
        Ok(thread) => {
            CONTROL.with(|c| *c.borrow_mut() = Some(File::from(write)));
            Some(Watch {
                thread: Some(thread),
            })
        }
        Err(err) => {
            fastcgi::log(&format!(
                "Cannot watch the FastCGI connection for aborts: thread: {err}\n"
            ));
            None
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // Closing the write end wakes the thread with end of file.
        CONTROL.with(|c| c.borrow_mut().take());
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                fastcgi::log("The FastCGI connection watch thread panicked\n");
            }
        }
    }
}

/// Whether the thread saw the connection readable or closed since the last
/// call; it then waits for [`rearm`].
pub fn take_ready() -> bool {
    READY.swap(false, Ordering::AcqRel)
}

/// Lets the thread watch the socket again: what it saw was read and the
/// request goes on.
pub fn rearm() {
    let written = CONTROL.with(|c| {
        c.borrow_mut()
            .as_mut()
            .map(|control| control.write_all(&[REARM]))
    });
    if let Some(Err(err)) = written {
        fastcgi::log(&format!(
            "Cannot watch the FastCGI connection for aborts any more: {err}\n"
        ));
    }
}

/// The thread: waits for the socket while armed, and for control bytes.
fn watch(
    control: &File,
    socket: RawFd,
    wake: &php_vm::interrupt::InterruptHandle,
    mut armed: bool,
) {
    let mut reader = control;
    loop {
        match sys::wait_either(control.as_raw_fd(), armed.then_some(socket)) {
            sys::Woke::Socket => {
                armed = false;
                READY.store(true, Ordering::Release);
                wake.request_interrupt();
            }
            sys::Woke::Control => {
                let mut byte = [0u8; 1];
                match reader.read(&mut byte) {
                    // End of file: the request ended.
                    Ok(0) => return,
                    Ok(1) if byte[0] == REARM => armed = true,
                    Ok(count) => {
                        fastcgi::log(&format!(
                            "The FastCGI connection watch stopped: {count} unexpected control byte(s), {:#04x}\n",
                            byte[0]
                        ));
                        return;
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(err) => {
                        fastcgi::log(&format!(
                            "The FastCGI connection watch stopped: read: {err}\n"
                        ));
                        return;
                    }
                }
            }
            sys::Woke::Failed(errno) => {
                fastcgi::log(&format!(
                    "The FastCGI connection watch stopped: poll: {}\n",
                    std::io::Error::from_raw_os_error(errno)
                ));
                return;
            }
        }
    }
}
