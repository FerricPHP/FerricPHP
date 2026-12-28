// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! User-space filters (`php_user_filter` subclasses, `user_filters.c`).

use std::fmt;
use std::rc::Rc;

use super::{
    Brigade, ChainKind, FilterEnv, FilterFactory, FilterFlags, FilterStatus, Seekable, StreamFilter,
};
use crate::diag;
use crate::value::{UserCall, Value};

thread_local! {
    /// The streams whose user filters are running: `(stream id, eof)`.
    static FILTERING: std::cell::RefCell<Vec<(u64, bool)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The EOF flag of stream `id` while one of its user filters runs (the
/// stream itself is busy then): what `feof($this->stream)` reports.
pub fn filtering_eof(id: u64) -> Option<bool> {
    FILTERING.with(|f| {
        f.borrow()
            .iter()
            .rev()
            .find(|(s, _)| *s == id)
            .map(|(_, e)| *e)
    })
}

/// A user filter of stream `id` returned: the last one of that stream (a
/// filter may suspend its fiber, and another stream's end meanwhile).
fn stop_filtering(id: u64) {
    FILTERING.with(|f| {
        let mut f = f.borrow_mut();
        if let Some(i) = f.iter().rposition(|(s, _)| *s == id) {
            f.remove(i);
        }
    });
}

/// A `php_user_filter` instance, implemented by the VM.
///
/// The VM exposes `input`/`output` to PHP code as the bucket brigade
/// resources passed to `filter()` (for instance by moving them into
/// resources for the duration of the call and back afterwards) and
/// implements `stream_bucket_make_writeable()` etc. with the helpers in this
/// module ([`make_writeable`], [`append`], [`prepend`]).
pub trait UserFilterObject: fmt::Debug {
    /// Calls `filter($in, $out, &$consumed, $closing)`.
    ///
    /// `stream_id` is the stream to expose as `$this->stream` (the VM sets
    /// the property, if it exists, before the call and resets it to null
    /// afterwards). `consumed` holds the by-reference `$consumed` (`None` is
    /// passed as PHP `null`); the VM writes back the final value.
    fn filter(
        &mut self,
        stream_id: u64,
        input: &mut Brigade,
        output: &mut Brigade,
        consumed: &mut Option<i64>,
        closing: bool,
    ) -> UserCall;

    /// Whether the class declares a `seek()` method.
    fn has_seek(&self) -> bool {
        false
    }

    /// Calls `seek($offset, $whence, $chain)`.
    fn seek(&mut self, _stream_id: u64, _offset: i64, _whence: i32, _chain: ChainKind) -> UserCall {
        UserCall::NotImplemented
    }

    /// Calls `onClose()`.
    fn on_close(&mut self) {}
}

/// A registered user filter class, implemented by the VM.
pub trait UserFilterClass: fmt::Debug {
    /// Instantiates the class, sets `filtername` and `params` and calls
    /// `onCreate()`. Returns the object and the `onCreate()` result.
    fn instantiate(
        &self,
        filtername: &str,
        params: Option<&Value>,
    ) -> Option<(Box<dyn UserFilterObject>, UserCall)>;
}

/// The factory registered by `stream_filter_register()`.
#[derive(Debug)]
pub struct UserFilterFactory {
    class: Rc<dyn UserFilterClass>,
}

impl UserFilterFactory {
    /// Wraps a user filter class.
    pub fn new(class: Rc<dyn UserFilterClass>) -> Self {
        UserFilterFactory { class }
    }
}

impl FilterFactory for UserFilterFactory {
    fn create(
        &self,
        name: &str,
        params: Option<&Value>,
        persistent: bool,
    ) -> Option<Box<dyn StreamFilter>> {
        if persistent {
            diag::warning("Cannot use a user-space filter with a persistent stream");
            return None;
        }
        let (obj, created) = self.class.instantiate(name, params)?;
        if matches!(created, UserCall::Returned(Value::Bool(false))) {
            return None;
        }
        Some(Box::new(UserFilter::new(obj)))
    }
}

/// A user filter attached to a stream (`userfilter_ops`).
#[derive(Debug)]
pub struct UserFilter {
    obj: Option<Box<dyn UserFilterObject>>,
    /// `thisfilter->buffer`: input a `PSFS_FEED_ME` return left on the
    /// input brigade, put back in front of the next call's input (GH-24146).
    kept: Brigade,
}

impl UserFilter {
    /// Wraps an already-created object.
    pub fn new(obj: Box<dyn UserFilterObject>) -> Self {
        UserFilter {
            obj: Some(obj),
            kept: Brigade::new(),
        }
    }
}

impl StreamFilter for UserFilter {
    fn label(&self) -> &'static str {
        "user-filter"
    }

    fn filter(
        &mut self,
        env: &mut FilterEnv,
        input: &mut Brigade,
        output: &mut Brigade,
        consumed: Option<&mut usize>,
        flags: FilterFlags,
    ) -> FilterStatus {
        let Some(obj) = self.obj.as_mut() else {
            return FilterStatus::ErrFatal;
        };
        let has_consumed = consumed.is_some();
        let mut c = consumed
            .as_deref()
            .map(|c| i64::try_from(*c).unwrap_or(i64::MAX));
        // "Re-present input kept back by a previous PSFS_FEED_ME".
        while let Some(b) = self.kept.pop_back() {
            input.push_front(b);
        }
        FILTERING.with(|f| f.borrow_mut().push((env.stream_id, env.eof)));
        let call = obj.filter(env.stream_id, input, output, &mut c, flags.is_closing());
        stop_filtering(env.stream_id);
        let status = match &call {
            UserCall::Returned(v) => FilterStatus::from_long(v.to_long()),
            UserCall::NotImplemented => {
                diag::warning("Failed to call filter function");
                FilterStatus::ErrFatal
            }
            UserCall::Threw => FilterStatus::ErrFatal,
        };
        if has_consumed {
            if let Some(out) = consumed {
                *out = usize::try_from(c.unwrap_or(0)).unwrap_or(0);
            }
        }
        if !input.is_empty() {
            if status == FilterStatus::FeedMe && !flags.is_closing() {
                // Kept for the next call (the callers expect the input
                // brigade empty when the filter returns).
                self.kept.append(input);
            } else {
                diag::warning("Unprocessed filter buckets remaining on input brigade");
                input.clear();
            }
        }
        // "Filter could've broken contract and added buckets anyway."
        if status != FilterStatus::PassOn {
            output.clear();
        }
        status
    }

    fn seek(&mut self, env: &mut FilterEnv, offset: i64, whence: i32) -> bool {
        let Some(obj) = self.obj.as_mut() else {
            return false;
        };
        if !obj.has_seek() {
            return true;
        }
        // The chain is being applied during `seek()` too: the filter is
        // not removed from there (GH-22063).
        FILTERING.with(|f| f.borrow_mut().push((env.stream_id, env.eof)));
        let r = obj.seek(env.stream_id, offset, whence, env.chain).is_true();
        stop_filtering(env.stream_id);
        r
    }

    fn read_seekable(&self) -> Seekable {
        Seekable::Check
    }

    fn write_seekable(&self) -> Seekable {
        Seekable::Check
    }

    fn close(&mut self) {
        if let Some(mut obj) = self.obj.take() {
            obj.on_close();
        }
    }
}

/// `stream_bucket_make_writeable()`: detaches the head bucket.
pub fn make_writeable(brigade: &mut Brigade) -> Option<super::Bucket> {
    brigade.pop_front()
}

/// `stream_bucket_append()`.
pub fn append(brigade: &mut Brigade, bucket: super::Bucket) {
    brigade.push_back(bucket);
}

/// `stream_bucket_prepend()`.
pub fn prepend(brigade: &mut Brigade, bucket: super::Bucket) {
    brigade.push_front(bucket);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::{Bucket, FilterRegistry};

    #[derive(Debug)]
    struct Obj;
    impl UserFilterObject for Obj {
        fn filter(
            &mut self,
            _stream_id: u64,
            input: &mut Brigade,
            output: &mut Brigade,
            consumed: &mut Option<i64>,
            _closing: bool,
        ) -> UserCall {
            while let Some(mut b) = make_writeable(input) {
                b.data.reverse();
                *consumed = Some(consumed.unwrap_or(0) + i64::try_from(b.data.len()).unwrap());
                append(output, b);
            }
            UserCall::Returned(Value::Int(2))
        }
    }

    #[derive(Debug)]
    struct Class(bool);
    impl UserFilterClass for Class {
        fn instantiate(
            &self,
            _filtername: &str,
            _params: Option<&Value>,
        ) -> Option<(Box<dyn UserFilterObject>, UserCall)> {
            Some((Box::new(Obj), UserCall::Returned(Value::Bool(self.0))))
        }
    }

    #[test]
    fn user_filter_roundtrip() {
        let _ = diag::take();
        let mut reg = FilterRegistry::new();
        reg.register("rev", Rc::new(UserFilterFactory::new(Rc::new(Class(true)))));
        reg.register(
            "bad",
            Rc::new(UserFilterFactory::new(Rc::new(Class(false)))),
        );
        let mut f = reg.create("rev", None, false).unwrap();
        let mut env = FilterEnv::detached(ChainKind::Read);
        let mut input = Brigade::from(vec![Bucket::new("abc")]);
        let mut out = Brigade::new();
        let mut consumed = 0;
        let st = f.filter(
            &mut env,
            &mut input,
            &mut out,
            Some(&mut consumed),
            FilterFlags::Normal,
        );
        assert_eq!(st, FilterStatus::PassOn);
        assert_eq!(out[0].data, b"cba");
        assert_eq!(consumed, 3);
        assert!(reg.create("bad", None, false).is_none());
        assert!(reg.create("rev", None, true).is_none());
        let d = diag::take();
        assert_eq!(d[0].text(), "Unable to create or locate filter \"bad\"");
        assert_eq!(
            d[1].text(),
            "Cannot use a user-space filter with a persistent stream"
        );
    }
}
