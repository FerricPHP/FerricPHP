// Derived from php-src ext/gd/gd.c (php_gd_error_method).
//   Copyright © The PHP Group and Contributors. Authors: Rasmus Lerdorf <rasmus@php.net>,
//   Stig Bakken <ssb@php.net>, Jim Winstead <jimw@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! libgd's messages, as PHP reports them. libgd queues each message it
//! raises (`gd_error_ex`); [`take`] drains the queue with the priority
//! mapped to PHP's error levels and the PNG texts rewritten as
//! `php_gd_error_method` rewrites their formats.

use crate::libgd::gd::gd_take_errors;
use crate::libgd::gd_h::{GD_DEBUG, GD_INFO, GD_NOTICE, GD_WARNING};
use std::cell::RefCell;

/// PHP error level of a libgd message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// `E_NOTICE` (`GD_DEBUG`, `GD_INFO`, `GD_NOTICE`).
    Notice,
    /// `E_WARNING` (`GD_WARNING`).
    Warning,
    /// `E_ERROR` (every other priority).
    Error,
}

/// One message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// The PHP error level.
    pub level: Level,
    /// The formatted text.
    pub text: Vec<u8>,
}

thread_local! {
    /// Messages raised outside libgd (`imageloadfont()`'s, say), in order.
    static QUEUE: RefCell<Vec<Message>> = const { RefCell::new(Vec::new()) };
}

/// The messages raised since the last call, oldest first.
pub fn take() -> Vec<Message> {
    let mut out = QUEUE.with(|q| std::mem::take(&mut *q.borrow_mut()));
    out.extend(
        gd_take_errors()
            .into_iter()
            .map(|(priority, text)| Message {
                level: level_of(priority),
                text: php_text(text.into_bytes()),
            }),
    );
    out
}

/// Queues a message raised by php-gd itself.
pub fn push(level: Level, text: Vec<u8>) {
    QUEUE.with(|q| q.borrow_mut().push(Message { level, text }));
}

/// `php_gd_error_method`'s mapping of libgd priorities.
fn level_of(priority: i32) -> Level {
    match priority {
        GD_DEBUG | GD_INFO | GD_NOTICE => Level::Notice,
        GD_WARNING => Level::Warning,
        _ => Level::Error,
    }
}

/// `php_gd_error_method` keeps PHP's historical PNG texts: the format
/// `"gd-png: fatal libpng error: %s\n"` becomes
/// `"gd-png:  fatal libpng error: %s"`, and any format starting with
/// `"gd-png error: setjmp returns error condition"` is cut to that.
fn php_text(text: Vec<u8>) -> Vec<u8> {
    const FATAL: &[u8] = b"gd-png: fatal libpng error: ";
    const SETJMP: &[u8] = b"gd-png error: setjmp returns error condition";
    if let Some(rest) = text.strip_prefix(FATAL).and_then(|r| r.strip_suffix(b"\n")) {
        let mut out = b"gd-png:  fatal libpng error: ".to_vec();
        out.extend_from_slice(rest);
        return out;
    }
    if text.starts_with(SETJMP) {
        return SETJMP.to_vec();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_round_trip() {
        let _ = take();
        push(Level::Warning, b"x".to_vec());
        let m = take();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].level, Level::Warning);
        assert_eq!(take(), Vec::<Message>::new());
    }

    #[test]
    fn priorities() {
        assert_eq!(level_of(GD_DEBUG), Level::Notice);
        assert_eq!(level_of(GD_INFO), Level::Notice);
        assert_eq!(level_of(GD_NOTICE), Level::Notice);
        assert_eq!(level_of(GD_WARNING), Level::Warning);
        assert_eq!(level_of(3), Level::Error);
    }

    #[test]
    fn png_texts() {
        assert_eq!(
            php_text(b"gd-png: fatal libpng error: IDAT: CRC error\n".to_vec()),
            b"gd-png:  fatal libpng error: IDAT: CRC error"
        );
        assert_eq!(
            php_text(b"gd-png error: setjmp returns error condition 2\n".to_vec()),
            b"gd-png error: setjmp returns error condition"
        );
        assert_eq!(php_text(b"other\n".to_vec()), b"other\n");
    }
}
