// Derived from php-src main/streams/streams.c, main/streams/php_stream_context.h. Similarity metric to original: 26%
//   Copyright © The PHP Group and Contributors.
//   Authors: Wez Furlong <wez@thebrainroom.com>
//            Borrowed code from:
//            Rasmus Lerdorf <rasmus@lerdorf.on.ca>
//            Jim Winstead <jimw@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Stream contexts (`php_stream_context`).
//!
//! A context is one block, as C's: its notifier, its options (the
//! `[wrapper => [option => value]]` array `stream_context_get_options()`
//! returns, in PHP's order) and the number of its resource. The resource's
//! payload is the context itself ([`ContextRef`]).

use std::cell::Cell;
use std::rc::Rc;

use php_runtime::{ArrayKey, KeyRef, Kind, KindMut, ZArray, ZStr};

use crate::value::{Key, Value};

/// A stream context (`php_stream_context`).
pub struct StreamContext {
    /// `notifier`: present when a notification callback is set.
    notifier: Cell<Option<Box<Notifier>>>,
    /// `options`: `[wrapper => [option => value]]`.
    options: Cell<ZArray>,
    /// `res`: the number of the context's resource, 0 while it has none.
    res: Cell<i64>,
}

// C's three pointers' worth (notifier, options, res); the resource's `Rc`
// makes it zend_mm's 40 bin.
const _: () = assert!(std::mem::size_of::<StreamContext>() == 24);

impl std::fmt::Debug for StreamContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamContext")
            .field("res", &self.res.get())
            .field("notifier", &self.has_notifier())
            .finish_non_exhaustive()
    }
}

impl Default for StreamContext {
    fn default() -> Self {
        Self::new()
    }
}

/// `PHP_STREAM_NOTIFIER_PROGRESS`.
pub const NOTIFIER_PROGRESS: u32 = 1;

/// `STREAM_NOTIFY_*` codes.
pub mod notify {
    /// `STREAM_NOTIFY_RESOLVE`.
    pub const RESOLVE: i64 = 1;
    /// `STREAM_NOTIFY_CONNECT`.
    pub const CONNECT: i64 = 2;
    /// `STREAM_NOTIFY_AUTH_REQUIRED`.
    pub const AUTH_REQUIRED: i64 = 3;
    /// `STREAM_NOTIFY_MIME_TYPE_IS`.
    pub const MIME_TYPE_IS: i64 = 4;
    /// `STREAM_NOTIFY_FILE_SIZE_IS`.
    pub const FILE_SIZE_IS: i64 = 5;
    /// `STREAM_NOTIFY_REDIRECTED`.
    pub const REDIRECTED: i64 = 6;
    /// `STREAM_NOTIFY_PROGRESS`.
    pub const PROGRESS: i64 = 7;
    /// `STREAM_NOTIFY_COMPLETED`.
    pub const COMPLETED: i64 = 8;
    /// `STREAM_NOTIFY_FAILURE`.
    pub const FAILURE: i64 = 9;
    /// `STREAM_NOTIFY_AUTH_RESULT`.
    pub const AUTH_RESULT: i64 = 10;
    /// `STREAM_NOTIFY_SEVERITY_INFO`.
    pub const SEVERITY_INFO: i64 = 0;
    /// `STREAM_NOTIFY_SEVERITY_ERR`.
    pub const SEVERITY_ERR: i64 = 2;
}

/// `php_stream_notification_func`: runs a notification for `ctx`.
pub type NotifyFn = fn(&ContextRef, &Notification);

/// `php_stream_notifier`.
pub struct Notifier {
    /// `func`.
    pub func: Option<NotifyFn>,
    /// `dtor`: releases `ptr`.
    pub dtor: Option<fn(&mut Notifier)>,
    /// `ptr`: the data `func` reads (the user-space callback).
    pub ptr: Option<Box<php_runtime::Value>>,
    /// `mask` (`NOTIFIER_PROGRESS`).
    pub mask: u32,
    /// `progress`.
    pub progress: u64,
    /// `progress_max`.
    pub progress_max: u64,
}

const _: () = assert!(std::mem::size_of::<Notifier>() == 48);

impl std::fmt::Debug for Notifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Notifier")
            .field("mask", &self.mask)
            .field("progress", &self.progress)
            .field("progress_max", &self.progress_max)
            .finish_non_exhaustive()
    }
}

impl Notifier {
    /// `php_stream_notification_alloc()`: a notifier with nothing set.
    #[must_use]
    pub fn new() -> Box<Self> {
        Box::new(Notifier {
            func: None,
            dtor: None,
            ptr: None,
            mask: 0,
            progress: 0,
            progress_max: 0,
        })
    }
}

impl Drop for Notifier {
    /// `php_stream_notification_free()`.
    fn drop(&mut self) {
        if let Some(dtor) = self.dtor.take() {
            dtor(self);
        }
    }
}

/// One `php_stream_notification_notify()` call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    /// `$notification_code`.
    pub code: i64,
    /// `$severity`.
    pub severity: i64,
    /// `$message` (`null` when absent).
    pub message: Option<Vec<u8>>,
    /// `$message_code`.
    pub message_code: i64,
    /// `$bytes_transferred`.
    pub bytes_sofar: u64,
    /// `$bytes_max`.
    pub bytes_max: u64,
}

/// `php_stream_notification_notify()`: runs the notifier's `func` when the
/// context has one.
pub fn notify_raw(ctx: Option<&ContextRef>, n: &Notification) {
    let Some(ctx) = ctx else {
        return;
    };
    if let Some(Some(func)) = ctx.with_notifier(|nf| nf.func) {
        func(ctx, n);
    }
}

fn notify(
    ctx: Option<&ContextRef>,
    code: i64,
    severity: i64,
    message: Option<&[u8]>,
    message_code: i64,
    sofar: u64,
    max: u64,
) {
    notify_raw(
        ctx,
        &Notification {
            code,
            severity,
            message: message.map(<[u8]>::to_vec),
            message_code,
            bytes_sofar: sofar,
            bytes_max: max,
        },
    );
}

/// `php_stream_notify_info()`.
pub fn notify_info(ctx: Option<&ContextRef>, code: i64, message: Option<&[u8]>, xcode: i64) {
    notify(ctx, code, notify::SEVERITY_INFO, message, xcode, 0, 0);
}

/// `php_stream_notify_error()`.
pub fn notify_error(ctx: Option<&ContextRef>, code: i64, message: Option<&[u8]>, xcode: i64) {
    notify(ctx, code, notify::SEVERITY_ERR, message, xcode, 0, 0);
}

/// `php_stream_notify_file_size()`.
pub fn notify_file_size(ctx: Option<&ContextRef>, size: u64, message: &[u8], xcode: i64) {
    notify(
        ctx,
        notify::FILE_SIZE_IS,
        notify::SEVERITY_INFO,
        Some(message),
        xcode,
        0,
        size,
    );
}

fn update_notifier(ctx: &ContextRef, f: impl FnOnce(&mut Notifier) -> bool) -> Option<(u64, u64)> {
    ctx.with_notifier(|n| f(n).then_some((n.progress, n.progress_max)))
        .flatten()
}

/// `php_stream_notify_progress_init()`.
pub fn notify_progress_init(ctx: Option<&ContextRef>, sofar: u64, max: u64) {
    let Some(c) = ctx else { return };
    let Some(n) = update_notifier(c, |n| {
        n.progress = sofar;
        n.progress_max = max;
        n.mask |= NOTIFIER_PROGRESS;
        true
    }) else {
        return;
    };
    notify(
        ctx,
        notify::PROGRESS,
        notify::SEVERITY_INFO,
        None,
        0,
        n.0,
        n.1,
    );
}

/// `php_stream_notify_progress_increment()`.
pub fn notify_progress_increment(ctx: Option<&ContextRef>, dsofar: u64, dmax: u64) {
    let Some(c) = ctx else { return };
    let Some(n) = update_notifier(c, |n| {
        if n.mask & NOTIFIER_PROGRESS == 0 {
            return false;
        }
        n.progress = n.progress.wrapping_add(dsofar);
        n.progress_max = n.progress_max.wrapping_add(dmax);
        true
    }) else {
        return;
    };
    notify(
        ctx,
        notify::PROGRESS,
        notify::SEVERITY_INFO,
        None,
        0,
        n.0,
        n.1,
    );
}

/// `php_stream_notify_completed()`.
pub fn notify_completed(ctx: Option<&ContextRef>) {
    let Some(c) = ctx else { return };
    let Some(n) = update_notifier(c, |_| true) else {
        return;
    };
    notify(
        ctx,
        notify::COMPLETED,
        notify::SEVERITY_INFO,
        None,
        0,
        n.0,
        n.1,
    );
}

/// A shared context handle: the context resource's payload, shared by the
/// streams that use it.
pub type ContextRef = Rc<StreamContext>;

thread_local! {
    /// The address of `FG(default_context)` while it exists (0 when it
    /// does not): compared, never dereferenced. The VM side records it
    /// whenever it creates or releases the default context.
    static DEFAULT_CONTEXT: Cell<usize> = const { Cell::new(0) };
}

/// Records `FG(default_context)` (`None` once it is released).
pub fn set_default_context(ctx: Option<&ContextRef>) {
    DEFAULT_CONTEXT.with(|d| d.set(ctx.map_or(0, |c| Rc::as_ptr(c) as usize)));
}

/// Whether `ctx` is `FG(default_context)`.
#[inline]
pub fn is_default_context(ctx: &ContextRef) -> bool {
    DEFAULT_CONTEXT.with(|d| d.get() == Rc::as_ptr(ctx) as usize)
}

impl StreamContext {
    /// `php_stream_context_alloc()`'s context: no notifier, a new empty
    /// options array (`array_init`), no resource yet.
    #[must_use]
    pub fn new() -> Self {
        StreamContext {
            notifier: Cell::new(None),
            options: Cell::new(ZArray::init()),
            res: Cell::new(0),
        }
    }

    /// Wraps a context in a shared handle.
    #[must_use]
    pub fn shared(self) -> ContextRef {
        Rc::new(self)
    }

    /// `context->res`: the number of the context's resource (0 for none).
    #[inline]
    pub fn res(&self) -> i64 {
        self.res.get()
    }

    /// Records the number of the context's resource.
    pub fn set_res(&self, handle: i64) {
        self.res.set(handle);
    }

    /// Runs `f` on the options. `f` must not reach this context again: the
    /// array is out of it while `f` runs.
    pub fn with_options<R>(&self, f: impl FnOnce(&ZArray) -> R) -> R {
        let o = self.options.take();
        let r = f(&o);
        self.options.set(o);
        r
    }

    /// Runs `f` on the options, to change them (see [`Self::with_options`]).
    pub fn with_options_mut<R>(&self, f: impl FnOnce(&mut ZArray) -> R) -> R {
        let mut o = self.options.take();
        let r = f(&mut o);
        self.options.set(o);
        r
    }

    /// The options array (`ZVAL_COPY(return_value, &context->options)`).
    #[must_use]
    pub fn options(&self) -> ZArray {
        self.with_options(Clone::clone)
    }

    /// `php_stream_context_get_option()`.
    #[must_use]
    pub fn get_value(&self, wrapper: &[u8], option: &[u8]) -> Option<php_runtime::Value> {
        self.with_options(|o| {
            o.get_str(wrapper)
                .map(php_runtime::Value::deref)
                .and_then(|w| w.as_array().and_then(|w| w.get_str(option)).cloned())
        })
    }

    /// `php_stream_context_get_option()`, as a library value.
    #[must_use]
    pub fn get(&self, wrapper: &str, option: &str) -> Option<Value> {
        self.get_value(wrapper.as_bytes(), option.as_bytes())
            .map(|v| Value::from_runtime(&v))
    }

    /// `php_stream_context_set_option()`.
    pub fn set_value(&self, wrapper: &[u8], option: &[u8], value: php_runtime::Value) {
        let value = if matches!(value.kind(), Kind::Reference(_)) {
            value.deref()
        } else {
            value
        };
        // What the update replaces is released once the options are back:
        // a destructor it runs sees them.
        let _old = self.with_options_mut(|o| {
            let slot = o.make_mut().lookup(ArrayKey::Str(ZStr::from(wrapper)));
            if !matches!(slot.kind(), Kind::Array(_)) {
                slot.set(php_runtime::Value::Array(ZArray::init()));
            }
            match slot.kind_mut() {
                KindMut::Array(mut inner) => inner
                    .make_mut()
                    .insert(ArrayKey::Str(ZStr::from(option)), value),
                _ => None,
            }
        });
    }

    /// `php_stream_context_set_option()` with a library value.
    pub fn set(&self, wrapper: &str, option: &str, value: &Value) {
        self.set_value(wrapper.as_bytes(), option.as_bytes(), value.to_runtime());
    }

    /// `php_stream_context_unset_option()`.
    pub fn unset(&self, wrapper: &str, option: &str) {
        let _old = self.with_options_mut(|o| {
            let w = ArrayKey::Str(ZStr::from(wrapper));
            o.get(&w)?;
            match o.make_mut().get_mut(&w).map(|v| v.kind_mut()) {
                Some(KindMut::Array(mut inner)) => {
                    inner.make_mut().remove(&ArrayKey::Str(ZStr::from(option)))
                }
                _ => None,
            }
        });
    }

    /// Sets every option of a `[wrapper => [option => value]]` array, as
    /// `stream_context_create()` / `stream_context_set_option($ctx, array)`
    /// do. Returns false (PHP: `ValueError`/warning in the VM) when an entry
    /// is not an array.
    pub fn set_from_array(&self, options: &Value) -> bool {
        let Some(wrappers) = options.as_array() else {
            return false;
        };
        for (wkey, wval) in wrappers {
            let Some(opts) = wval.as_array() else {
                return false;
            };
            let wname = wkey.to_string();
            for (okey, oval) in opts {
                if let Key::Str(_) = okey {
                    self.set(&wname, &okey.to_string(), oval);
                }
            }
        }
        true
    }

    /// All options as a library value.
    #[must_use]
    pub fn options_value(&self) -> Value {
        Value::from_runtime(&php_runtime::Value::Array(self.options()))
    }

    /// Whether a notification callback is set (`context->notifier`).
    #[must_use]
    pub fn has_notifier(&self) -> bool {
        self.with_notifier(|_| ()).is_some()
    }

    /// Runs `f` on the notifier, if there is one. `f` must not reach this
    /// context again: the notifier is out of it while `f` runs.
    pub fn with_notifier<R>(&self, f: impl FnOnce(&mut Notifier) -> R) -> Option<R> {
        let mut n = self.notifier.take()?;
        let r = f(&mut n);
        self.notifier.set(Some(n));
        Some(r)
    }

    /// Sets the notifier: the one it replaces is freed
    /// (`php_stream_notification_free()`) once the new one is in place.
    pub fn set_notifier(&self, notifier: Option<Box<Notifier>>) {
        drop(self.notifier.replace(notifier));
    }

    /// The array keys of the options' wrapper entries, in order.
    #[must_use]
    pub fn wrappers(&self) -> Vec<Vec<u8>> {
        self.with_options(|o| {
            o.iter()
                .filter_map(|(k, _)| match k.kind() {
                    KeyRef::Str(s) => Some(s.as_bytes().to_vec()),
                    KeyRef::Int(_) => None,
                })
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_order() {
        let c = StreamContext::new();
        c.set("http", "method", &Value::str("POST"));
        c.set("file", "x", &Value::Int(1));
        c.set("http", "header", &Value::str("A: b"));
        c.set("http", "method", &Value::str("GET"));
        assert_eq!(c.get("http", "method"), Some(Value::str("GET")));
        assert_eq!(c.wrappers(), [b"http".to_vec(), b"file".to_vec()]);
        let http = c.options_value();
        assert_eq!(
            http.get("http").and_then(Value::as_array).map(<[_]>::len),
            Some(2)
        );
        c.unset("http", "method");
        assert!(c.get("http", "method").is_none());
    }

    #[test]
    fn from_array() {
        let c = StreamContext::new();
        let v = Value::Array(vec![(
            Key::str("filter"),
            Value::Array(vec![(Key::str("max_filter_count"), Value::Int(3))]),
        )]);
        assert!(c.set_from_array(&v));
        assert_eq!(c.get("filter", "max_filter_count"), Some(Value::Int(3)));
        assert!(!c.set_from_array(&Value::Array(vec![(Key::str("x"), Value::Int(1))])));
        assert_eq!(c.options_value().as_array().unwrap().len(), 1);
    }

    /// `FG(default_context)` is told apart by identity, and only while it
    /// is recorded: a released default context is an ordinary one.
    #[test]
    fn default_context_identity() {
        let d = StreamContext::new().shared();
        let other = StreamContext::new().shared();
        assert!(!is_default_context(&d));
        set_default_context(Some(&d));
        assert!(is_default_context(&d));
        assert!(!is_default_context(&other));
        set_default_context(None);
        assert!(!is_default_context(&d));
    }
}
