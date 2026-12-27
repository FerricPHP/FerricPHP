// buzzs-rust-php-project - Copyright (c) 2026 Aleks <al-git001@none.at>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The watch of a `FastCGI` connection while its request runs.
//!
//! php-src reads nothing from the web server until the script ends, so a
//! client that went away shows only when a write fails; a script that
//! sleeps, waits on a database or computes runs on. Here a thread waits
//! (without reading) for the connection to become readable or closed: an
//! `FCGI_ABORT_REQUEST`, a closed connection, or another record. It then
//! asks the VM for an interrupt; at its next safe point the VM reads what
//! came ([`crate::fastcgi::Connection::check_peer`]) and either treats the
//! request as aborted (`php_handle_aborted_connection()`) or has the
//! connection watched again ([`rearm`]).
//!
//! On Linux ([`epoll`]) one thread serves every request of the process: it
//! is made at the first request, so a pre-forking parent, which serves
//! none, still forks a single-threaded process. Elsewhere ([`poll`]) each
//! request has a thread of its own.
//!
//! No signal is used: `SIGIO` would also fire when the socket's send buffer
//! drains, and cut a script's `sleep()` short.

use super::fastcgi::Connection;
use std::cell::RefCell;
use std::rc::Rc;

#[cfg(target_os = "linux")]
#[path = "peer_watch/epoll.rs"]
mod imp;
#[cfg(not(target_os = "linux"))]
#[path = "peer_watch/poll.rs"]
mod imp;

pub use imp::{rearm, take_ready};

thread_local! {
    /// The connection of the request about to run ([`arm_for_request`]).
    static PENDING: RefCell<Option<Rc<Connection>>> = const { RefCell::new(None) };
}

/// The request about to run has the connection `conn`: the watch starts
/// once the request started ([`start_for_request`]).
pub fn arm_for_request(conn: &Rc<Connection>) {
    PENDING.with(|p| *p.borrow_mut() = Some(conn.clone()));
}

/// The VM's startup hook: starts watching the request's connection. It runs
/// after `Vm::activate()`, which resets the connection status, so an abort
/// the watch sees is not reset away.
pub fn start_for_request(_vm: &mut php_vm::Vm) {
    let Some(conn) = PENDING.with(|p| p.borrow_mut().take()) else {
        return;
    };
    if let Some(socket) = conn.raw_fd() {
        // The record that ends the body mostly came with the request: taken
        // here, it does not interrupt the script.
        conn.skip_end_of_body();
        imp::start(socket, conn.has_input());
    }
}

/// The request ended: its watch stops. To be called before the last output
/// is sent: the web server closes the connection once it has that.
pub fn end_request() {
    PENDING.with(|p| p.borrow_mut().take());
    imp::stop();
}
