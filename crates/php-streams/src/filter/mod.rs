// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Stream filters (`main/streams/filter.c`, `ext/standard/user_filters.c`).
//!
//! A filter transforms bucket brigades. The read chain is wound when the
//! stream's read buffer is filled; the write chain when data is written or
//! flushed. Bundled filters live in submodules; extensions (zlib, bz2, iconv)
//! and user-space filters (`php_user_filter` subclasses) register factories
//! through [`FilterRegistry`].

use std::collections::{linked_list, LinkedList};
use std::fmt;
use std::ops::{Deref, DerefMut, Index, IndexMut};
use std::rc::Rc;

use crate::diag;
use crate::value::Value;

pub mod consumed;
pub mod convert;
pub mod dechunk;
pub mod standard;
pub mod string;
pub mod user;

pub use user::{UserFilter, UserFilterFactory, UserFilterObject};

/// One bucket of data.
#[derive(Debug, Clone, Default)]
pub struct Bucket {
    /// The bucket contents.
    pub data: Vec<u8>,
    /// Identity of a bucket exposed to PHP as a `StreamBucket` (0: none),
    /// so attaching it again moves it instead of duplicating it.
    pub tag: u64,
}

impl PartialEq for Bucket {
    fn eq(&self, other: &Self) -> bool {
        self.data == other.data
    }
}

impl Eq for Bucket {}

impl Bucket {
    /// Creates a bucket.
    pub fn new(data: impl Into<Vec<u8>>) -> Self {
        Bucket {
            data: data.into(),
            tag: 0,
        }
    }
}

/// A bucket brigade (`php_stream_bucket_brigade`): a doubly linked list
/// with one allocation per bucket, as `php_stream_bucket_new()` allocates a
/// `php_stream_bucket` for each. A node (two links, then the [`Bucket`]) is
/// 48 bytes, C's `sizeof(php_stream_bucket)`, so `memory_get_usage()` sees
/// a brigade cost what C's does: nothing while empty, one 48-byte block a
/// bucket (a ring buffer took 128 bytes for its first four).
// A list, not a `VecDeque`: the per-bucket allocation is the point.
#[allow(clippy::linkedlist)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Brigade(LinkedList<Bucket>);

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Bucket>() + 2 * size_of::<usize>() == 48);

impl Brigade {
    /// An empty brigade (`{ NULL, NULL }`).
    #[must_use]
    pub const fn new() -> Self {
        Brigade(LinkedList::new())
    }

    /// Unlinks and returns the bucket at `i` (`php_stream_bucket_unlink`).
    pub fn remove(&mut self, i: usize) -> Option<Bucket> {
        if i >= self.0.len() {
            return None;
        }
        let mut rest = self.0.split_off(i);
        let bucket = rest.pop_front();
        self.0.append(&mut rest);
        bucket
    }

    /// Keeps the first `len` buckets, dropping the others.
    pub fn truncate(&mut self, len: usize) {
        if len < self.0.len() {
            drop(self.0.split_off(len));
        }
    }

    /// The bucket at `i`.
    #[must_use]
    pub fn get(&self, i: usize) -> Option<&Bucket> {
        self.0.iter().nth(i)
    }
}

impl Deref for Brigade {
    type Target = LinkedList<Bucket>;

    fn deref(&self) -> &LinkedList<Bucket> {
        &self.0
    }
}

impl DerefMut for Brigade {
    fn deref_mut(&mut self) -> &mut LinkedList<Bucket> {
        &mut self.0
    }
}

impl Index<usize> for Brigade {
    type Output = Bucket;

    fn index(&self, i: usize) -> &Bucket {
        match self.0.iter().nth(i) {
            Some(b) => b,
            None => panic!("bucket {i} of a brigade of {}", self.0.len()),
        }
    }
}

impl IndexMut<usize> for Brigade {
    fn index_mut(&mut self, i: usize) -> &mut Bucket {
        let len = self.0.len();
        match self.0.iter_mut().nth(i) {
            Some(b) => b,
            None => panic!("bucket {i} of a brigade of {len}"),
        }
    }
}

impl FromIterator<Bucket> for Brigade {
    fn from_iter<I: IntoIterator<Item = Bucket>>(iter: I) -> Self {
        Brigade(iter.into_iter().collect())
    }
}

impl Extend<Bucket> for Brigade {
    fn extend<I: IntoIterator<Item = Bucket>>(&mut self, iter: I) {
        self.0.extend(iter);
    }
}

impl IntoIterator for Brigade {
    type Item = Bucket;
    type IntoIter = linked_list::IntoIter<Bucket>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a> IntoIterator for &'a Brigade {
    type Item = &'a Bucket;
    type IntoIter = linked_list::Iter<'a, Bucket>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a> IntoIterator for &'a mut Brigade {
    type Item = &'a mut Bucket;
    type IntoIter = linked_list::IterMut<'a, Bucket>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter_mut()
    }
}

impl From<Vec<Bucket>> for Brigade {
    fn from(buckets: Vec<Bucket>) -> Self {
        buckets.into_iter().collect()
    }
}

impl<const N: usize> From<[Bucket; N]> for Brigade {
    fn from(buckets: [Bucket; N]) -> Self {
        buckets.into_iter().collect()
    }
}

/// `php_stream_filter_status_t`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterStatus {
    /// `PSFS_ERR_FATAL`: error in the data stream.
    ErrFatal,
    /// `PSFS_FEED_ME`: the filter needs more data.
    FeedMe,
    /// `PSFS_PASS_ON`: the filter produced output buckets.
    PassOn,
}

impl FilterStatus {
    /// Maps the integer a user filter returns (`PSFS_*` constants).
    pub fn from_long(v: i64) -> Self {
        match v {
            2 => FilterStatus::PassOn,
            1 => FilterStatus::FeedMe,
            _ => FilterStatus::ErrFatal,
        }
    }

    /// The `PSFS_*` integer value.
    pub fn as_long(self) -> i64 {
        match self {
            FilterStatus::ErrFatal => 0,
            FilterStatus::FeedMe => 1,
            FilterStatus::PassOn => 2,
        }
    }
}

/// `PSFS_FLAG_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterFlags {
    /// `PSFS_FLAG_NORMAL`.
    Normal,
    /// `PSFS_FLAG_FLUSH_INC`.
    FlushInc,
    /// `PSFS_FLAG_FLUSH_CLOSE`.
    FlushClose,
}

impl FilterFlags {
    /// Whether this is the closing flush (`$closing` for user filters).
    pub fn is_closing(self) -> bool {
        self == FilterFlags::FlushClose
    }

    /// Whether any flush was requested.
    pub fn is_flush(self) -> bool {
        self != FilterFlags::Normal
    }
}

/// `php_stream_filter_seekable_t`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seekable {
    /// `PSFS_SEEKABLE_NEVER`.
    Never,
    /// `PSFS_SEEKABLE_START`.
    Start,
    /// `PSFS_SEEKABLE_CHECK`.
    Check,
    /// `PSFS_SEEKABLE_ALWAYS`.
    Always,
}

/// Which chain a filter is attached to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainKind {
    /// The read chain (`PHP_STREAM_FILTER_READ` = 1).
    Read,
    /// The write chain (`PHP_STREAM_FILTER_WRITE` = 2).
    Write,
}

impl ChainKind {
    /// The `PHP_STREAM_FILTER_*` constant.
    pub fn as_long(self) -> i64 {
        match self {
            ChainKind::Read => 1,
            ChainKind::Write => 2,
        }
    }
}

/// Information about the owning stream passed to filters.
///
/// Filters cannot borrow the stream (it is being read or written), so stream
/// operations a C filter would perform directly are expressed as requests
/// applied by the stream once the chain has run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterEnv {
    /// The owning stream's id (`$this->stream` for user filters).
    pub stream_id: u64,
    /// The stream position (`php_stream_tell()`).
    pub position: i64,
    /// The chain being run.
    pub chain: ChainKind,
    /// A seek the filter asks for (`php_stream_seek(stream, pos, SEEK_SET)`).
    pub seek_request: Option<i64>,
    /// The stream's EOF flag when the chain runs (what `feof()` on the
    /// stream reports from inside a user filter).
    pub eof: bool,
}

impl FilterEnv {
    /// Creates an environment for a detached run (tests, `stream_filter_*`
    /// helpers).
    pub fn detached(chain: ChainKind) -> Self {
        FilterEnv {
            stream_id: 0,
            position: 0,
            chain,
            seek_request: None,
            eof: false,
        }
    }
}

/// Direct output target for native stream filters ([`StreamFilter::filter_direct`]),
/// allowing a filter to write straight into a stream's read buffer, an output
/// buffer, or a reusable write scratch buffer without allocating [`Bucket`]s.
pub trait FilterSink {
    /// Ensures at least `min` writable bytes are available after the current
    /// output position and returns the available spare slice (at least `min`
    /// bytes). Returns `None` when reserving would exceed `memory_limit` or
    /// overflow.
    fn reserve_spare(&mut self, min: usize) -> Option<&mut [u8]>;

    /// Commits the first `n` bytes written into the slice last returned by
    /// [`reserve_spare`](Self::reserve_spare).
    fn commit(&mut self, n: usize);

    /// Number of bytes currently committed to this sink (for rollback
    /// checkpoints).
    fn len(&self) -> usize;

    /// Whether no bytes are committed to this sink.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Rolls back any bytes committed since `saved` (used when a filter
    /// returns [`FilterStatus::ErrFatal`] or [`FilterStatus::FeedMe`]).
    fn rollback(&mut self, saved: usize);
}

/// A stream filter instance (`php_stream_filter` + its ops).
pub trait StreamFilter: fmt::Debug {
    /// The filter ops label (`"string.rot13"`, `"user-filter"`, …).
    fn label(&self) -> &str;

    /// Processes `input` into `output`. `consumed`, when present, receives
    /// the number of input bytes consumed.
    fn filter(
        &mut self,
        env: &mut FilterEnv,
        input: &mut Brigade,
        output: &mut Brigade,
        consumed: Option<&mut usize>,
        flags: FilterFlags,
    ) -> FilterStatus;

    /// Direct (brigade-free) filter fast path. Returns `None` when the filter
    /// only implements the [`Brigade`] interface (the default).
    fn filter_direct(
        &mut self,
        _env: &mut FilterEnv,
        _input: &[u8],
        _out: &mut dyn FilterSink,
        _consumed: Option<&mut usize>,
        _flags: FilterFlags,
    ) -> Option<FilterStatus> {
        None
    }

    /// Seek notification (`fops->seek`); returns false on failure.
    fn seek(&mut self, _env: &mut FilterEnv, _offset: i64, _whence: i32) -> bool {
        true
    }

    /// Seekability on a read chain.
    fn read_seekable(&self) -> Seekable {
        Seekable::Always
    }

    /// Seekability on a write chain.
    fn write_seekable(&self) -> Seekable {
        Seekable::Always
    }

    /// Destructor (`fops->dtor`; calls `onClose()` for user filters).
    fn close(&mut self) {}
}

/// Creates filter instances (`php_stream_filter_factory`).
pub trait FilterFactory: fmt::Debug {
    /// Creates a filter for `name` (the full requested name, even when the
    /// factory was found through a wildcard), or `None` when it cannot.
    fn create(
        &self,
        name: &str,
        params: Option<&Value>,
        persistent: bool,
    ) -> Option<Box<dyn StreamFilter>>;
}

/// An identifier for a filter attached to a stream (the filter resource
/// returned by `stream_filter_append()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FilterId(pub u64);

thread_local! {
    static NEXT_FILTER_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

impl FilterId {
    fn fresh() -> Self {
        NEXT_FILTER_ID.with(|n| {
            let id = n.get();
            n.set(id + 1);
            FilterId(id)
        })
    }
}

/// A filter attached to a chain.
#[derive(Debug)]
pub struct AttachedFilter {
    /// Its id.
    pub id: FilterId,
    /// The filter.
    pub filter: Box<dyn StreamFilter>,
}

/// A filter chain (`php_stream_filter_chain`): a linked list, one node a
/// filter, as C links its `php_stream_filter`s (`filter->next`/`prev`), so
/// an empty chain holds no memory and a filter's node goes with it. The
/// stream keeps one pointer for it, to the list once a filter is attached.
#[derive(Debug, Default)]
pub struct FilterChain {
    /// The filters, head first: one pointer, as the stream holds the
    /// chain in its own block.
    #[allow(clippy::box_collection)]
    list: Option<Box<LinkedList<AttachedFilter>>>,
}

impl FilterChain {
    /// Whether the chain is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.list.as_ref().is_none_or(|l| l.is_empty())
    }

    /// Number of filters (`num_filters`).
    pub fn len(&self) -> usize {
        self.list.as_ref().map_or(0, |l| l.len())
    }

    /// The filters, head first.
    pub fn iter(&self) -> impl Iterator<Item = &AttachedFilter> {
        self.list.iter().flat_map(|l| l.iter())
    }

    /// The filters, head first, writable.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut AttachedFilter> {
        self.list.iter_mut().flat_map(|l| l.iter_mut())
    }

    #[allow(clippy::linkedlist)] // `php_stream_filter`'s `next`/`prev`
    fn list_mut(&mut self) -> &mut LinkedList<AttachedFilter> {
        self.list.get_or_insert_with(Box::default)
    }

    /// Appends a filter, returning its id.
    pub fn push_back(&mut self, filter: Box<dyn StreamFilter>) -> FilterId {
        let id = FilterId::fresh();
        self.list_mut().push_back(AttachedFilter { id, filter });
        id
    }

    /// Prepends a filter, returning its id.
    pub fn push_front(&mut self, filter: Box<dyn StreamFilter>) -> FilterId {
        let id = FilterId::fresh();
        self.list_mut().push_front(AttachedFilter { id, filter });
        id
    }

    /// Removes a filter by id.
    pub fn remove(&mut self, id: FilterId) -> Option<Box<dyn StreamFilter>> {
        let list = self.list.as_mut()?;
        let pos = list.iter().position(|f| f.id == id)?;
        let mut rest = list.split_off(pos);
        let f = rest.pop_front();
        list.append(&mut rest);
        if list.is_empty() {
            self.list = None;
        }
        f.map(|f| f.filter)
    }

    /// The last filter.
    pub fn last_mut(&mut self) -> Option<&mut Box<dyn StreamFilter>> {
        self.list.as_mut()?.back_mut().map(|f| &mut f.filter)
    }

    /// The sole filter in the chain, when `self.len() == 1`.
    pub fn single_mut(&mut self) -> Option<&mut Box<dyn StreamFilter>> {
        let list = self.list.as_mut()?;
        if list.len() == 1 {
            list.front_mut().map(|f| &mut f.filter)
        } else {
            None
        }
    }

    /// Detaches every filter, head first (the chain is left empty).
    pub fn take_all(&mut self) -> LinkedList<AttachedFilter> {
        self.list.take().map(|l| *l).unwrap_or_default()
    }

    /// Position of a filter.
    pub fn position(&self, id: FilterId) -> Option<usize> {
        self.iter().position(|f| f.id == id)
    }

    /// Runs the chain from `start` on `input` with `flags`. Returns the
    /// final status and the output brigade (for `PassOn`). `consumed` gets
    /// the byte count consumed by the first filter run.
    pub fn run(
        &mut self,
        start: usize,
        env: &mut FilterEnv,
        input: Brigade,
        mut consumed: Option<&mut usize>,
        flags: FilterFlags,
    ) -> (FilterStatus, Brigade) {
        let mut inp = input;
        let mut status = FilterStatus::ErrFatal;
        for (i, f) in self.iter_mut().enumerate().skip(start) {
            let mut out = Brigade::new();
            let c = if i == start {
                consumed.as_deref_mut()
            } else {
                None
            };
            let sid = env.stream_id;
            status = crate::diag::applying_chain(sid, || {
                f.filter.filter(env, &mut inp, &mut out, c, flags)
            });
            if status != FilterStatus::PassOn {
                return (status, Brigade::new());
            }
            inp = out;
        }
        (status, inp)
    }
}

/// `php_stream_filter_parse_write_seek_mode()`: the `write_seek_mode`
/// filter parameter. Emits PHP's warning and returns `None` for an invalid
/// value.
pub fn parse_write_seek_mode(params: Option<&Value>) -> Option<Seekable> {
    let Some(v) = params.and_then(|p| p.get("write_seek_mode")) else {
        return Some(Seekable::Always);
    };
    match v.to_bytes().unwrap_or_default().as_slice() {
        b"preserve" => Some(Seekable::Always),
        b"reset" => Some(Seekable::Start),
        b"strict" => Some(Seekable::Never),
        _ => {
            diag::warning(
                "\"write_seek_mode\" filter parameter must be one of \"preserve\", \"reset\", or \"strict\"",
            );
            None
        }
    }
}

/// The filter factory registry (`stream_filters_hash` plus the per-request
/// volatile copy).
#[derive(Debug, Default, Clone)]
pub struct FilterRegistry {
    factories: Vec<(String, Rc<dyn FilterFactory>)>,
}

impl FilterRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a factory; fails when the pattern already exists.
    pub fn register(&mut self, pattern: &str, factory: Rc<dyn FilterFactory>) -> bool {
        if self.factories.iter().any(|(n, _)| n == pattern) {
            return false;
        }
        self.factories.push((pattern.to_string(), factory));
        true
    }

    /// Unregisters a factory.
    pub fn unregister(&mut self, pattern: &str) -> bool {
        let before = self.factories.len();
        self.factories.retain(|(n, _)| n != pattern);
        before != self.factories.len()
    }

    /// Whether a pattern is registered.
    pub fn contains(&self, pattern: &str) -> bool {
        self.factories.iter().any(|(n, _)| n == pattern)
    }

    /// Registered patterns in registration order (`stream_get_filters()`).
    pub fn names(&self) -> Vec<String> {
        self.factories.iter().map(|(n, _)| n.clone()).collect()
    }

    pub(crate) fn find(&self, name: &str) -> Option<Rc<dyn FilterFactory>> {
        self.factories
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, f)| Rc::clone(f))
    }

    /// `php_stream_filter_create()`: exact lookup, then wildcard patterns
    /// (`a.b.c` tries `a.b.*` then `a.*`). Emits PHP's warnings on failure.
    pub fn create(
        &self,
        name: &str,
        params: Option<&Value>,
        persistent: bool,
    ) -> Option<Box<dyn StreamFilter>> {
        create_with(name, params, persistent, |pattern| self.find(pattern))
    }
}

/// `php_stream_filter_create()` with the factory lookup `find`: the exact
/// name, then wildcard patterns (`a.b.c` tries `a.b.*` then `a.*`), built
/// in one buffer of the name's length plus 3 (`safe_emalloc(1, n, 3)`).
/// Emits PHP's warnings on failure.
pub fn create_with(
    name: &str,
    params: Option<&Value>,
    persistent: bool,
    find: impl Fn(&str) -> Option<Rc<dyn FilterFactory>>,
) -> Option<Box<dyn StreamFilter>> {
    let mut factory = find(name);
    let mut filter = None;
    if let Some(f) = &factory {
        filter = f.create(name, params, persistent);
    } else if let Some(mut period) = name.rfind('.') {
        let mut wild = String::with_capacity(name.len() + 3);
        loop {
            wild.clear();
            wild.push_str(&name[..period]);
            wild.push_str(".*");
            if let Some(f) = find(&wild) {
                filter = f.create(name, params, persistent);
                factory = Some(f);
            }
            if filter.is_some() {
                break;
            }
            match name[..period].rfind('.') {
                Some(p) => period = p,
                None => break,
            }
        }
    }
    if filter.is_none() {
        if factory.is_none() {
            diag::warning(format!("Unable to locate filter \"{name}\""));
        } else {
            diag::warning(format!("Unable to create or locate filter \"{name}\""));
        }
    }
    filter
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Upper;
    impl StreamFilter for Upper {
        fn label(&self) -> &'static str {
            "t.upper"
        }
        fn filter(
            &mut self,
            _env: &mut FilterEnv,
            input: &mut Brigade,
            output: &mut Brigade,
            consumed: Option<&mut usize>,
            _flags: FilterFlags,
        ) -> FilterStatus {
            let mut n = 0;
            while let Some(mut b) = input.pop_front() {
                n += b.data.len();
                b.data.make_ascii_uppercase();
                output.push_back(b);
            }
            if let Some(c) = consumed {
                *c = n;
            }
            FilterStatus::PassOn
        }
    }

    #[derive(Debug)]
    struct UpperFactory;
    impl FilterFactory for UpperFactory {
        fn create(&self, name: &str, _: Option<&Value>, _: bool) -> Option<Box<dyn StreamFilter>> {
            (name.starts_with("t.")).then(|| Box::new(Upper) as Box<dyn StreamFilter>)
        }
    }

    #[test]
    fn wildcard_lookup_and_errors() {
        let _ = diag::take();
        let mut reg = FilterRegistry::new();
        assert!(reg.register("t.*", Rc::new(UpperFactory)));
        assert!(!reg.register("t.*", Rc::new(UpperFactory)));
        assert!(reg.create("t.upper.x", None, false).is_some());
        assert!(reg.create("nope", None, false).is_none());
        assert_eq!(diag::take()[0].text(), "Unable to locate filter \"nope\"");
        reg.register("u.*", Rc::new(UpperFactory));
        assert!(reg.create("u.x", None, false).is_none());
        assert_eq!(
            diag::take()[0].text(),
            "Unable to create or locate filter \"u.x\""
        );
        assert_eq!(reg.names(), vec!["t.*".to_string(), "u.*".to_string()]);
    }

    #[test]
    fn chain_run() {
        let mut chain = FilterChain::default();
        chain.push_back(Box::new(Upper));
        let id = chain.push_front(Box::new(Upper));
        assert_eq!(chain.len(), 2);
        let mut env = FilterEnv::detached(ChainKind::Read);
        let mut consumed = 0;
        let (st, out) = chain.run(
            0,
            &mut env,
            Brigade::from(vec![Bucket::new("ab")]),
            Some(&mut consumed),
            FilterFlags::Normal,
        );
        assert_eq!(st, FilterStatus::PassOn);
        assert_eq!(out[0].data, b"AB");
        assert_eq!(consumed, 2);
        assert!(chain.remove(id).is_some());
        assert_eq!(chain.len(), 1);
    }

    #[test]
    fn bucket_identity_is_not_content() {
        let mut a = Bucket::new("x");
        a.tag = 7;
        assert_eq!(a, Bucket::new("x"));
        assert_ne!(a, Bucket::new("y"));
    }

    #[test]
    fn write_seek_mode() {
        let _ = diag::take();
        assert_eq!(parse_write_seek_mode(None), Some(Seekable::Always));
        let p = Value::Array(vec![(
            crate::value::Key::str("write_seek_mode"),
            Value::str("reset"),
        )]);
        assert_eq!(parse_write_seek_mode(Some(&p)), Some(Seekable::Start));
        let p = Value::Array(vec![(
            crate::value::Key::str("write_seek_mode"),
            Value::str("x"),
        )]);
        assert_eq!(parse_write_seek_mode(Some(&p)), None);
        assert_eq!(diag::take().len(), 1);
    }
}
