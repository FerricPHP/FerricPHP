// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! WebSockets (RFC 6455), served by the server itself: PHP is linked in,
//! so a WebSocket's events go to PHP threads as requests do, with no
//! daemon and no proxy between them.
//!
//! ```text
//!  network threads (tokio)                         WebSocket PHP threads
//!  GET /chat, Upgrade: websocket
//!   └─ handler ws/chat.php → open event ─────────→ open($id): accept, or
//!      ← 101 (or its answer: 403, …) ←─────────────  reject (return false)
//!  frames (tungstenite) → message event ─────────→ message($id, $data, $binary)
//!      ← php_server_ws_send(), _publish() ←──────── any PHP thread, pages too
//!  close, lost, 1001 on shutdown → close event ──→ close($id, $code, $reason)
//! ```
//!
//! A request asking for a WebSocket runs the handler file its path maps to
//! under the handler root ([`route`]; `--ws-root`, by default the document
//! root's `ws` directory). The file returns its handlers:
//!
//! ```php
//! <?php
//! return [
//!     'persistent' => false,   // the default: each event is a request
//!     'open' => function (int $id): bool { return true; },
//!     'message' => function (int $id, string $data, bool $binary): void {
//!         php_server_ws_send($id, "echo: $data");
//!     },
//!     'close' => function (int $id, int $code, string $reason): void {},
//! ];
//! ```
//!
//! The opening handshake is the `open` event, run as the request it is:
//! `$_SERVER`, `$_GET` and `$_COOKIE` are the handshake's, `header()`
//! adds to the `101` (a subprotocol: `Sec-WebSocket-Protocol`), and
//! `return false` refuses the connection with what the script answered
//! (403 if it left the status at 200). Every later event of the connection
//! runs with the handshake's request again.
//!
//! A handler file has one of two lifetimes ([`hub::Lifetime`]):
//! - per event (the default): each event runs the file afresh on a clean
//!   VM, as a page request runs its script (opcache keeps it compiled);
//!   what lasts between events is kept with `php_server_ws_set()` or
//!   elsewhere (a database, the session).
//! - persistent (`'persistent' => true`): the file runs once, on the one
//!   PHP thread of the persistent pool its path picks, and its handlers,
//!   with what their closures hold, stay for every later event of every
//!   connection to it, as a worker script's state does; each event is a
//!   request of that long-running script. An uncaught exception ends only
//!   its event; a fatal error restarts the thread's script (and with it
//!   the state of the other persistent files that thread runs).
//!
//! The lifetime is learned when a file first runs: the first connection of
//! a persistent file runs it once on a per-event thread, then moves to the
//! persistent pool, where it runs again; connections opened meanwhile are
//! passed on without running it, and later ones go straight there.
//! Top-level code with side effects sees both runs.
//!
//! A connection's events run one at a time, in the order they came, on the
//! one PHP thread its connection is pinned to ([`hub`]). The connection
//! is not read while 64 of its events wait ([`conn`]): the client is held
//! back, not the server's memory.
//!
//! The PHP functions ([`php`]), from any PHP code of the server:
//! `php_server_ws_send()`, `_close()`, `_join()`, `_leave()`,
//! `_publish()`, `_members()`, `_set()`, `_get()`.

pub mod conn;
pub mod hub;
pub mod php;
pub mod route;

/// Whether a path segment names a PHP file (`.php`, as nginx's
/// `location ~ \.php$` takes it).
pub(crate) fn is_php_name(seg: &str) -> bool {
    std::path::Path::new(seg)
        .extension()
        .is_some_and(|e| e == "php")
}

/// The name the dispatcher runs as: in the handler's directory, so that a
/// request's working directory is the handler's, as a page's is.
pub(crate) const DISPATCHER_NAME: &str = ".php-server-websocket.php";

/// The script every WebSocket request runs: it takes the event (for a
/// persistent handler, the thread's next one), loads its handler file (once
/// per thread when persistent) and calls the handler. An uncaught
/// exception is logged as PHP logs one and ends only its event.
pub(crate) const DISPATCHER: &str = r#"<?php
$__php_server_ws = [];
while (null !== ($__php_server_ws_file = \php_server_ws_wait())) {
    try {
        \php_server_ws_dispatch($__php_server_ws[$__php_server_ws_file]
            ??= (static fn (string $__file): mixed => require $__file)($__php_server_ws_file));
    } catch (\Throwable $__php_server_ws_e) {
        \php_server_ws_failed();
        \error_log(($__php_server_ws_e instanceof \ParseError ? 'PHP Parse error:  ' : 'PHP Fatal error:  ')
            . ($__php_server_ws_e instanceof \CompileError
                ? $__php_server_ws_e->getMessage()
                : 'Uncaught ' . $__php_server_ws_e . "\n  thrown")
            . ' in ' . $__php_server_ws_e->getFile() . ' on line ' . $__php_server_ws_e->getLine());
    }
}
"#;

/// The dispatcher's source, shared by every request that runs it.
pub(crate) fn dispatcher() -> std::sync::Arc<[u8]> {
    static SOURCE: std::sync::OnceLock<std::sync::Arc<[u8]>> = std::sync::OnceLock::new();
    SOURCE
        .get_or_init(|| std::sync::Arc::from(DISPATCHER.as_bytes()))
        .clone()
}

#[cfg(test)]
mod tests {
    #[test]
    fn php_names() {
        assert!(super::is_php_name("chat.php"));
        assert!(!super::is_php_name(".php") && !super::is_php_name("chat.PHP"));
        assert!(!super::is_php_name("chat") && !super::is_php_name("é.ph"));
    }
}
