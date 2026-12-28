// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Queries that run while others of their connection are open.
//!
//! In `SQLite` the read transaction of a connection lasts until the last of its
//! queries ends. The engine ends it with every query that ends. The next one
//! then reads the newest state of the database, and where that is another
//! one, or the engine compiles the statement again, it drops the pages of the
//! queries that are open: they end there, without an error. What the engine
//! takes for a part of another statement ([`tc::Connection::start_nested`])
//! joins the transaction there is, and leaves it open.

use std::cell::RefCell;
use std::sync::Arc;

use turso_core as tc;

thread_local! {
    /// The connection whose innermost running statement is a [`Joined`] one.
    static JOINED: RefCell<Option<Arc<tc::Connection>>> = const { RefCell::new(None) };
}

/// While it lives, what runs on the connection belongs to the transaction
/// that is open, and doesn't end it.
pub(crate) struct Joined(Arc<tc::Connection>);

impl Joined {
    pub(crate) fn to(conn: Arc<tc::Connection>) -> Self {
        conn.start_nested();
        JOINED.with(|j| j.replace(Some(conn.clone())));
        Self(conn)
    }
}

impl Drop for Joined {
    fn drop(&mut self) {
        JOINED.with(RefCell::take);
        self.0.end_nested();
    }
}

/// Runs a function of the application. The statements it runs are its own,
/// also when the statement that calls it has [`Joined`] a transaction.
pub(crate) fn apart<T>(call: impl FnOnce() -> T) -> T {
    struct Back(Arc<tc::Connection>);
    impl Drop for Back {
        fn drop(&mut self) {
            self.0.start_nested();
            JOINED.with(|j| j.replace(Some(self.0.clone())));
        }
    }
    let _back = JOINED.with(RefCell::take).map(|conn| {
        conn.end_nested();
        Back(conn)
    });
    call()
}
