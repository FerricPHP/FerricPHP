// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Static files, served by the network threads and never queued for PHP.
//!
//! A file is sent from memory when it fits: files up to a per-file limit
//! are kept, keyed by path, within a total budget that drops the least
//! recently used file first. A response from memory is one write of
//! memory to the socket (one copy into the kernel), with no read per
//! request. A file over the limits streams from disk in large chunks.
//!
//! **Freshness.** With the file watcher (`crate::inotify`, on by default) a
//! cached file is trusted without a `stat`: the directory it was read from
//! is watched, and a change drops the file from the cache. The routing
//! asks the cache first ([`StaticCache::is_fresh_file`]), so a hit makes no
//! system call at all besides the write. A watch cannot see through a
//! symlink, an ancestor directory that is renamed, or a network file system,
//! so a trusted entry is still checked with a `stat` every
//! `revalidate_secs` (nginx's `open_file_cache_valid`; 60 by default), and
//! a file reached through a symlink, or a cache with no watcher, is checked
//! on every request (size and modification time). The watcher's events
//! arrive a moment after the change: a request made in that moment is
//! answered with the old file.
//!
//! **Large files.** On HTTP/1.x, a file of `SENDFILE_MIN` bytes or more is
//! not copied at all: it goes to the socket with `sendfile`
//! (`crate::sendfile`), from the kernel's page cache. The file is mapped
//! once and the mapping is kept with the cache entry ([`Served::Mapped`]),
//! so a response neither maps nor unmaps it. Smaller files stay one write
//! from memory, which costs less than a second system call.
//!
//! **Variants.** A file's precompressed siblings (`app.js.br`, `.zst`,
//! `.gz`; `--static-precompressed`), or a gzip made on first request from a
//! text file (`--static-gzip`), are chosen by `Accept-Encoding`
//! ([`Accepts`]): the best `q`, ties to brotli, then zstd, then gzip. Each
//! variant is a representation of its own: its own length, `ETag` and
//! `Last-Modified`, with the original's `Content-Type`; `Range` applies to
//! the encoded bytes; every response for the file carries `Vary:
//! Accept-Encoding`.
//!
//! **Headers.** `Cache-Control` and `Expires` rules by extension
//! (`--static-cache-control`, `--static-expires`) are applied by
//! [`StaticCache::finish`].

use crate::inotify::{Change, Watcher};
use crate::sendfile::{Registry, SharedMap};
use bytes::Bytes;
use http::{header, HeaderMap, HeaderValue, StatusCode};
use std::collections::HashMap;
use std::fs::{File, Metadata};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock, Weak};
use std::time::{Instant, SystemTime};

/// The smallest file sent with `sendfile` where the protocol allows it.
pub const SENDFILE_MIN: u64 = 64 << 10;

/// The largest file whose mapping the cache keeps (larger ones are mapped
/// per response).
const MAP_FILE_MAX: u64 = 256 << 20;

/// The most bytes of mappings the cache keeps in all.
const MAP_BUDGET: u64 = 2 << 30;

/// The most mapped files the cache keeps (each holds a descriptor).
const MAP_FILES: usize = 512;

/// The smallest file gzipped on the fly.
const GZIP_MIN: u64 = 256;

/// A content coding the server sends a file in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coding {
    /// `br`.
    Br,
    /// `zstd`.
    Zstd,
    /// `gzip`.
    Gzip,
}

impl Coding {
    /// The codings in the server's order of preference.
    pub const ALL: [Coding; 3] = [Coding::Br, Coding::Zstd, Coding::Gzip];

    /// The `Content-Encoding` token.
    pub fn token(self) -> &'static str {
        match self {
            Coding::Br => "br",
            Coding::Zstd => "zstd",
            Coding::Gzip => "gzip",
        }
    }

    /// The extension of a precompressed sibling.
    fn suffix(self) -> &'static str {
        match self {
            Coding::Br => ".br",
            Coding::Zstd => ".zst",
            Coding::Gzip => ".gz",
        }
    }

    /// The position in [`Coding::ALL`].
    fn order(self) -> usize {
        match self {
            Coding::Br => 0,
            Coding::Zstd => 1,
            Coding::Gzip => 2,
        }
    }

    /// The slot of a family (the identity file is slot 0).
    fn slot(self) -> usize {
        self.order() + 1
    }
}

/// What a request's `Accept-Encoding` allows, as quality values in
/// thousandths, in the order of [`Coding::ALL`]. The identity coding is
/// always allowed (a file is never refused for lack of one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accepts {
    q: [u16; 3],
}

/// The `q` of `s` (`0`, `0.5`, `1.000`) in thousandths; `None` if it is not
/// one, or above 1.
fn parse_q(s: &str) -> Option<u16> {
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    let int: u16 = match int {
        "0" => 0,
        "1" => 1,
        _ => return None,
    };
    if frac.len() > 3 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let frac: u16 = format!("{frac:0<3}").parse().ok()?;
    let q = int * 1000 + frac;
    (q <= 1000).then_some(q)
}

impl Accepts {
    /// Nothing but the identity coding.
    pub const NONE: Accepts = Accepts { q: [0; 3] };

    /// Reads an `Accept-Encoding` value (RFC 9110 §12.5.3): `br`, `zstd`,
    /// `gzip` (and `x-gzip`) with their `q`, `*` for those not named. An
    /// item with an unreadable `q` is ignored.
    pub fn parse(header: Option<&str>) -> Accepts {
        let Some(header) = header else {
            return Accepts::NONE;
        };
        let mut named: [Option<u16>; 3] = [None; 3];
        let mut star = None;
        for item in header.split(',') {
            let mut parts = item.split(';');
            let token = parts.next().unwrap_or_default().trim();
            let mut q = Some(1000);
            for param in parts {
                let param = param.trim();
                if let Some(v) = param
                    .strip_prefix("q=")
                    .or_else(|| param.strip_prefix("Q="))
                {
                    q = parse_q(v.trim());
                }
            }
            let Some(q) = q else { continue };
            match token.to_ascii_lowercase().as_str() {
                "br" => named[0] = Some(q),
                "zstd" => named[1] = Some(q),
                "gzip" | "x-gzip" => named[2] = Some(q),
                "*" => star = Some(q),
                _ => {}
            }
        }
        Accepts {
            q: [
                named[0].or(star).unwrap_or(0),
                named[1].or(star).unwrap_or(0),
                named[2].or(star).unwrap_or(0),
            ],
        }
    }

    /// The accepted codings, best first: the highest `q`, ties in the
    /// server's order. Codings with `q=0` are left out.
    pub fn ranked(self) -> [Option<Coding>; 3] {
        let mut order = [0usize, 1, 2];
        order.sort_by(|&a, &b| self.q[b].cmp(&self.q[a]).then(a.cmp(&b)));
        order.map(|i| (self.q[i] > 0).then(|| Coding::ALL[i]))
    }
}

/// A rule for the files with some extensions.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtRule<T> {
    /// Lower-case extensions, without the dot; `*` is every file.
    exts: Vec<String>,
    /// What the rule gives.
    value: T,
}

impl<T> ExtRule<T> {
    fn matches(&self, ext: Option<&str>) -> bool {
        self.exts
            .iter()
            .any(|e| e == "*" || ext.is_some_and(|x| x.eq_ignore_ascii_case(e)))
    }
}

/// The value of the first of `rules` that matches `ext`.
fn first_match<'a, T>(rules: &'a [ExtRule<T>], ext: Option<&str>) -> Option<&'a T> {
    rules.iter().find(|r| r.matches(ext)).map(|r| &r.value)
}

fn is_ext_list(s: &str) -> bool {
    !s.is_empty()
        && s.split(',').all(|e| {
            let e = e.trim();
            e == "*"
                || (!e.is_empty()
                    && e.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'+')))
        })
}

/// Reads `[EXT[,EXT...]:]VALUE`: the extensions (without a prefix, every
/// file) the rule is for, and the value, which `value` reads.
///
/// # Errors
/// What `value` refuses.
pub fn parse_rule<T>(
    spec: &str,
    value: impl FnOnce(&str) -> Result<T, String>,
) -> Result<ExtRule<T>, String> {
    let (exts, v) = match spec.split_once(':') {
        Some((e, v)) if is_ext_list(e) => (
            e.split(',')
                .map(|x| x.trim().to_ascii_lowercase())
                .collect(),
            v,
        ),
        _ => (vec!["*".to_string()], spec),
    };
    Ok(ExtRule {
        exts,
        value: value(v.trim())?,
    })
}

/// A `Cache-Control` value.
///
/// # Errors
/// When it is empty or no header value.
pub fn parse_cache_control(v: &str) -> Result<HeaderValue, String> {
    if v.is_empty() {
        return Err("a Cache-Control value is empty".to_string());
    }
    HeaderValue::from_str(v).map_err(|_| format!("invalid Cache-Control value: {v}"))
}

/// What an `expires` rule sets: `Expires` at the time of the response plus
/// `secs`, and, unless a rule sets `Cache-Control`, `max-age=secs`.
#[derive(Debug, Clone, PartialEq)]
pub struct Expiry {
    secs: u64,
    max_age: HeaderValue,
}

impl Expiry {
    /// An expiry `secs` seconds ahead.
    pub fn new(secs: u64) -> Expiry {
        Expiry {
            secs,
            max_age: HeaderValue::from_str(&format!("max-age={secs}"))
                .unwrap_or_else(|_| HeaderValue::from_static("max-age=0")),
        }
    }
}

/// A duration as nginx writes it: seconds, or a number with `s`, `m`, `h`,
/// `d`, `w` or `y` (365 days).
fn parse_duration(v: &str) -> Option<u64> {
    let v = v.trim();
    let split = v.find(|c: char| !c.is_ascii_digit()).unwrap_or(v.len());
    let (num, unit) = v.split_at(split);
    let n: u64 = num.parse().ok()?;
    let unit = match unit.trim() {
        "" | "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        "w" => 604_800,
        "y" => 31_536_000,
        _ => return None,
    };
    n.checked_mul(unit)
}

/// An `expires` value: a duration, or `off` (no `Expires`).
///
/// # Errors
/// A message for something that is neither.
pub fn parse_expires(v: &str) -> Result<Option<Expiry>, String> {
    if v.eq_ignore_ascii_case("off") {
        return Ok(None);
    }
    parse_duration(v)
        .map(|secs| Some(Expiry::new(secs)))
        .ok_or_else(|| format!("invalid duration: {v} (use 30s, 10m, 2h, 7d, 1w, 1y or off)"))
}

/// What the static cache is built with.
#[derive(Debug, Clone)]
pub struct Options {
    /// The largest file kept in memory.
    pub max_file: u64,
    /// The bytes kept in memory in all.
    pub budget: u64,
    /// Watch the directories of cached files (`inotify`) and trust the
    /// cache between checks.
    pub watch: bool,
    /// Seconds a trusted entry goes without a `stat` (0: never checked).
    pub revalidate_secs: u64,
    /// Serve `.br`, `.zst` and `.gz` siblings by `Accept-Encoding`.
    pub precompressed: bool,
    /// Gzip a text file on its first request when it has no `.gz` sibling.
    pub gzip: bool,
    /// `Cache-Control` by extension; the first matching rule wins.
    pub cache_control: Vec<ExtRule<HeaderValue>>,
    /// `Expires` by extension; the first matching rule wins.
    pub expires: Vec<ExtRule<Option<Expiry>>>,
}

impl Options {
    /// Options keeping files of up to `max_file` bytes, `budget` bytes in
    /// all: no watcher (every request checks the file), no variants, no
    /// header rules.
    pub fn new(max_file: u64, budget: u64) -> Options {
        Options {
            max_file,
            budget,
            watch: false,
            revalidate_secs: 60,
            precompressed: false,
            gzip: false,
            cache_control: Vec::new(),
            expires: Vec::new(),
        }
    }

    fn variants(&self) -> bool {
        self.precompressed || self.gzip
    }
}

/// A file as the cache holds it.
#[derive(Debug)]
pub struct Entry {
    /// The content, when it is held in memory (empty for a mapped file).
    pub bytes: Bytes,
    /// The file, mapped once for `sendfile`, when it is large.
    pub map: Option<Arc<SharedMap>>,
    /// `Content-Type`: the original file's, whatever the coding.
    pub mime: &'static str,
    /// `ETag`: the size and modification time, as nginx makes it (and the
    /// coding, for a variant).
    pub etag: String,
    /// The length of the representation: `Content-Length`.
    pub size: u64,
    /// Its modification time: `Last-Modified`.
    pub modified: SystemTime,
    /// The content coding, `None` for the file as it is.
    pub coding: Option<Coding>,
    /// The size and modification time of the file the entry stands for
    /// (for a gzip made on the fly, the original's): what is compared with
    /// a `stat` to see whether the entry is stale.
    src_size: u64,
    src_modified: SystemTime,
    /// Made on the fly, not read from a sibling.
    generated: bool,
}

impl Entry {
    /// The mapping as a body for `registry`'s connection.
    pub fn mapped_body(&self, registry: &Arc<Registry>) -> Option<Bytes> {
        self.map.as_ref().map(|m| m.body(registry))
    }
}

/// A file too large to keep, opened for streaming.
#[derive(Debug)]
pub struct DiskFile {
    /// The open file.
    pub file: File,
    /// Its size at the `stat`: the response's `Content-Length`.
    pub size: u64,
    /// `Content-Type`.
    pub mime: &'static str,
    /// `ETag`.
    pub etag: String,
    /// Its modification time at the `stat`.
    pub modified: SystemTime,
}

/// How a file is served.
#[derive(Debug)]
pub enum Served {
    /// From memory.
    Memory(Arc<Entry>),
    /// From its mapping (`sendfile`, HTTP/1.x): the mapping lives with the
    /// cache entry.
    Mapped(Arc<Entry>),
    /// From disk.
    Disk(DiskFile),
}

impl Served {
    /// `Content-Type`.
    pub fn mime(&self) -> &'static str {
        match self {
            Served::Memory(e) | Served::Mapped(e) => e.mime,
            Served::Disk(d) => d.mime,
        }
    }

    /// `ETag`.
    pub fn etag(&self) -> &str {
        match self {
            Served::Memory(e) | Served::Mapped(e) => &e.etag,
            Served::Disk(d) => &d.etag,
        }
    }

    /// The file's size.
    pub fn size(&self) -> u64 {
        match self {
            Served::Memory(e) | Served::Mapped(e) => e.size,
            Served::Disk(d) => d.size,
        }
    }

    /// The modification time, in Unix seconds (`Last-Modified`'s).
    pub fn modified_secs(&self) -> i64 {
        let t = match self {
            Served::Memory(e) | Served::Mapped(e) => e.modified,
            Served::Disk(d) => d.modified,
        };
        t.duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }
}

/// What [`StaticCache::get`] found: the representation to send and what its
/// response needs to say about it.
#[derive(Debug)]
pub struct Found {
    /// The body.
    pub served: Served,
    /// The `Content-Encoding`, if the representation is a variant.
    pub coding: Option<Coding>,
    /// The file has other representations: the response says `Vary:
    /// Accept-Encoding`.
    pub vary: bool,
}

/// A file and its variants: slot 0 is the file, then `.br`, `.zst`, `.gz`.
#[derive(Debug)]
struct Family {
    slots: [Option<Arc<Entry>>; 4],
    vary: bool,
    /// A watch covers the directory, so the entry is fresh until the
    /// revalidation interval passes.
    trusted: bool,
    /// When the family was last compared with the disk (milliseconds on
    /// the cache's clock).
    checked: AtomicU64,
    /// The cache's clock when the file was last served.
    last_used: AtomicU64,
}

impl Family {
    /// The bytes it holds in memory, and the files and bytes it maps.
    fn cost(&self) -> (u64, usize, u64) {
        let (mut memory, mut files, mut mapped) = (0, 0, 0);
        for e in self.slots.iter().flatten() {
            if e.map.is_some() {
                files += 1;
                mapped += e.size;
            } else {
                memory += e.size;
            }
        }
        (memory, files, mapped)
    }
}

#[derive(Debug, Default)]
struct Files {
    map: HashMap<PathBuf, Family>,
    /// The bytes the map holds in memory.
    used: u64,
    mapped_files: usize,
    mapped_bytes: u64,
}

impl Files {
    fn remove(&mut self, path: &Path) {
        if let Some(fam) = self.map.remove(path) {
            let (memory, files, mapped) = fam.cost();
            self.used -= memory;
            self.mapped_files -= files;
            self.mapped_bytes -= mapped;
        }
    }
}

/// The part of the cache the watcher's thread reaches.
#[derive(Debug, Default)]
struct Shared {
    files: RwLock<Files>,
    /// Counts the changes the watcher reported: a file read while it
    /// moved is not kept as fresh (see `fill`).
    epoch: AtomicU64,
}

/// The cached path a precompressed sibling belongs to: `a.css` for
/// `a.css.gz`.
fn variant_base(path: &Path) -> Option<PathBuf> {
    let ext = path.extension()?.to_str()?;
    Coding::ALL
        .iter()
        .any(|c| &c.suffix()[1..] == ext)
        .then(|| path.with_extension(""))
}

impl Shared {
    /// Drops what `change` made stale.
    fn apply(&self, change: &Change) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        let Ok(mut files) = self.files.write() else {
            return;
        };
        match change {
            Change::All => *files = Files::default(),
            Change::File(path) => {
                files.remove(path);
                if let Some(base) = variant_base(path) {
                    files.remove(&base);
                }
            }
            Change::Dir(dir) => {
                let stale: Vec<PathBuf> = files
                    .map
                    .keys()
                    .filter(|p| p.parent() == Some(dir.as_path()))
                    .cloned()
                    .collect();
                for path in stale {
                    files.remove(&path);
                }
            }
        }
    }
}

/// Reads the watcher's events until the cache is gone. `false` when the
/// thread did not start (nothing would drop changed files).
fn spawn_watch_thread(watcher: Arc<Watcher>, shared: Weak<Shared>) -> bool {
    std::thread::Builder::new()
        .name("php-server-watch".to_string())
        .spawn(move || {
            let mut buf = vec![0u8; 64 << 10];
            loop {
                let events = watcher.wait_events(&mut buf, 500);
                let Some(shared) = shared.upgrade() else {
                    return;
                };
                for event in &events {
                    for change in watcher.translate(event) {
                        shared.apply(&change);
                    }
                }
            }
        })
        .is_ok()
}

/// The cache.
#[derive(Debug)]
pub struct StaticCache {
    shared: Arc<Shared>,
    opts: Options,
    watcher: Option<Arc<Watcher>>,
    clock: AtomicU64,
    started: Instant,
}

/// The `Content-Type` of `path`, from `php -S`'s table of extensions.
pub fn mime_of(path: &Path) -> &'static str {
    path.extension()
        .and_then(|e| php_cli_server::mime::lookup(e.as_encoded_bytes()))
        .unwrap_or("application/octet-stream")
}

/// nginx's `ETag`: `"<mtime in hex>-<size in hex>"`; a variant adds its
/// coding (a different representation has a different tag).
fn etag(size: u64, modified: SystemTime, coding: Option<Coding>) -> String {
    let secs = modified
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    match coding {
        Some(c) => format!("\"{secs:x}-{size:x}-{}\"", c.token()),
        None => format!("\"{secs:x}-{size:x}\""),
    }
}

/// The metadata of `path` (what a symlink points to), and whether `path`
/// is a symlink, which a watch of its directory does not see through.
fn stat(path: &Path, check_link: bool) -> Option<(Metadata, bool)> {
    if !check_link {
        return std::fs::metadata(path).ok().map(|m| (m, false));
    }
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() {
        Some((std::fs::metadata(path).ok()?, true))
    } else {
        Some((meta, false))
    }
}

/// Whether a type is worth gzipping.
fn compressible(mime: &str) -> bool {
    let essence = mime.split(';').next().unwrap_or(mime).trim();
    essence.starts_with("text/")
        || essence.ends_with("+xml")
        || essence.ends_with("+json")
        || matches!(
            essence,
            "application/javascript"
                | "application/x-javascript"
                | "application/json"
                | "application/xml"
                | "application/wasm"
        )
}

/// Whether a file of `size` bytes and type `mime` is gzipped on the fly.
fn gzip_worthwhile(mime: &str, size: u64, max_file: u64) -> bool {
    (GZIP_MIN..=max_file).contains(&size) && compressible(mime)
}

/// A representation too large to keep.
#[derive(Debug)]
struct Large {
    path: PathBuf,
    modified: SystemTime,
    coding: Option<Coding>,
}

/// One representation as `StaticCache::load` finds it.
#[derive(Debug)]
enum Loaded {
    Absent,
    Cached(Arc<Entry>),
    Large(Large),
}

fn served_entry(entry: &Arc<Entry>) -> Served {
    if entry.map.is_some() {
        Served::Mapped(entry.clone())
    } else {
        Served::Memory(entry.clone())
    }
}

type Slots = [Option<Arc<Entry>>; 4];

/// Whether two families hold the same entries.
fn same_entries(a: &Slots, b: &Slots) -> bool {
    a.iter().zip(b).all(|(x, y)| match (x, y) {
        (Some(x), Some(y)) => Arc::ptr_eq(x, y),
        (None, None) => true,
        _ => false,
    })
}

impl StaticCache {
    /// A cache keeping files of up to `max_file` bytes, `budget` bytes in
    /// all, with no watcher, no variants and no header rules: every request
    /// checks the file's size and modification time.
    pub fn new(max_file: u64, budget: u64) -> Self {
        Self::with_options(Options::new(max_file, budget))
    }

    /// A cache built from `opts`. When `opts.watch` is set and inotify (or
    /// its thread) is not available, the cache checks every request, and
    /// says so on stderr.
    pub fn with_options(opts: Options) -> Self {
        let shared = Arc::new(Shared::default());
        let watcher = if opts.watch {
            let watcher = Watcher::new()
                .map(Arc::new)
                .filter(|w| spawn_watch_thread(w.clone(), Arc::downgrade(&shared)));
            if watcher.is_none() {
                eprintln!("php-server: inotify is not available: static files are checked on every request");
            }
            watcher
        } else {
            None
        };
        StaticCache {
            shared,
            opts,
            watcher,
            clock: AtomicU64::new(0),
            started: Instant::now(),
        }
    }

    /// The bytes held in memory.
    pub fn used(&self) -> u64 {
        self.shared.files.read().map_or(0, |f| f.used)
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Whether a family can be used without a `stat`.
    fn fresh(&self, fam: &Family) -> bool {
        fam.trusted
            && (self.opts.revalidate_secs == 0
                || self
                    .now_ms()
                    .saturating_sub(fam.checked.load(Ordering::Relaxed))
                    < self.opts.revalidate_secs.saturating_mul(1000))
    }

    /// Whether `path` is a regular file the cache holds and trusts: the
    /// routing then needs no `stat` of its own.
    pub fn is_fresh_file(&self, path: &Path) -> bool {
        self.shared.files.read().is_ok_and(|files| {
            files
                .map
                .get(path)
                .is_some_and(|fam| fam.slots[0].is_some() && self.fresh(fam))
        })
    }

    /// The file at `path`, in the coding `accept_encoding` (the request's
    /// header) prefers among those it has: from memory while it is
    /// unchanged, read into memory when it fits, mapped (kept) when it can
    /// go with `sendfile` (`zero_copy`) and is large enough, otherwise
    /// opened for streaming. `None` when it is no regular file or cannot be
    /// read.
    pub async fn get(
        &self,
        path: &Path,
        zero_copy: bool,
        accept_encoding: Option<&str>,
    ) -> Option<Found> {
        let accepts = if self.opts.variants() {
            Accepts::parse(accept_encoding)
        } else {
            Accepts::NONE
        };
        if let Some(found) = self.lookup(path, zero_copy, accepts) {
            return Some(found);
        }
        self.fill(path, zero_copy, accepts).await
    }

    /// A fresh cached answer, with no system call. Never returns
    /// `Served::Mapped` when `zero_copy` is `false` (HTTP/2 or TLS).
    fn lookup(&self, path: &Path, zero_copy: bool, accepts: Accepts) -> Option<Found> {
        let files = self.shared.files.read().ok()?;
        let fam = files.map.get(path)?;
        if !self.fresh(fam) {
            return None;
        }
        let entry = accepts
            .ranked()
            .into_iter()
            .flatten()
            .find_map(|c| fam.slots[c.slot()].as_ref())
            .or(fam.slots[0].as_ref())?;
        if entry.map.is_some() && !zero_copy {
            return None;
        }
        fam.last_used.store(
            self.clock.fetch_add(1, Ordering::Relaxed),
            Ordering::Relaxed,
        );
        Some(Found {
            served: served_entry(entry),
            coding: entry.coding,
            vary: fam.vary,
        })
    }

    fn old(&self, path: &Path) -> Option<(Slots, bool)> {
        let files = self.shared.files.read().ok()?;
        files
            .map
            .get(path)
            .map(|fam| (fam.slots.clone(), fam.trusted))
    }

    fn forget(&self, path: &Path) {
        if let Ok(mut files) = self.shared.files.write() {
            files.remove(path);
        }
    }

    /// Notes that the family at `path` was compared with the disk, and
    /// served.
    fn refresh(&self, path: &Path) {
        if let Ok(files) = self.shared.files.read() {
            if let Some(fam) = files.map.get(path) {
                fam.checked.store(self.now_ms(), Ordering::Relaxed);
                fam.last_used.store(
                    self.clock.fetch_add(1, Ordering::Relaxed),
                    Ordering::Relaxed,
                );
            }
        }
    }

    /// The slow path: compares the file (and its variants) with the disk,
    /// reads what changed and keeps the result. Synchronous filesystem calls
    /// (`inotify_add_watch`, `stat`, `lstat`, `File::open`) run off the Tokio
    /// network thread via `spawn_blocking` / `tokio::fs`.
    #[allow(clippy::too_many_lines)]
    async fn fill(&self, path: &Path, zero_copy: bool, accepts: Accepts) -> Option<Found> {
        // The watch comes first, and the change counter is read after it:
        // a change from here on is either seen by the file's `stat` or
        // counted, and a counted change keeps the result from being
        // trusted.
        let watch_enabled = self.opts.watch;
        let watcher = self.watcher.clone();
        let shared = self.shared.clone();
        let precompressed = self.opts.precompressed && self.opts.variants();
        let path_owned = path.to_path_buf();
        let (is_watched, epoch, main_stat, sibling_stats) =
            tokio::task::spawn_blocking(move || {
                let is_watched = watch_enabled
                    && watcher
                        .as_ref()
                        .is_some_and(|w| path_owned.parent().is_some_and(|dir| w.watch(dir)));
                let epoch = shared.epoch.load(Ordering::SeqCst);
                let main_stat = stat(&path_owned, is_watched);
                let mut sibling_stats: [Option<(PathBuf, Metadata, bool)>; 3] = [None, None, None];
                if precompressed && main_stat.as_ref().is_some_and(|(m, _)| m.is_file()) {
                    for (idx, coding) in Coding::ALL.into_iter().enumerate() {
                        let mut name = path_owned.as_os_str().to_owned();
                        name.push(coding.suffix());
                        let sibling = PathBuf::from(name);
                        if let Some((m, link)) =
                            stat(&sibling, is_watched).filter(|(m, _)| m.is_file())
                        {
                            sibling_stats[idx] = Some((sibling, m, link));
                        }
                    }
                }
                (is_watched, epoch, main_stat, sibling_stats)
            })
            .await
            .ok()?;
        let Some((meta, link)) = main_stat else {
            self.forget(path);
            return None;
        };
        if !meta.is_file() {
            return None;
        }
        let mut trusted = is_watched && !link;
        let old = self.old(path);
        let old_slots = old.as_ref().map(|(slots, _)| slots);
        let mime = mime_of(path);
        let identity = self
            .load(
                path,
                &meta,
                old_slots.and_then(|s| s[0].as_ref()),
                zero_copy,
                None,
                mime,
            )
            .await?;
        let mut loaded = [identity, Loaded::Absent, Loaded::Absent, Loaded::Absent];
        let mut vary = false;
        if self.opts.variants() {
            let generate = self.opts.gzip && gzip_worthwhile(mime, meta.len(), self.opts.max_file);
            vary = generate;
            for (idx, coding) in Coding::ALL.into_iter().enumerate() {
                let old_entry = old_slots.and_then(|s| s[coding.slot()].as_ref());
                let rep = match &sibling_stats[idx] {
                    Some((sibling, m, link)) => {
                        trusted &= !*link;
                        self.load(sibling, m, old_entry, zero_copy, Some(coding), mime)
                            .await
                            .unwrap_or(Loaded::Absent)
                    }
                    None if coding == Coding::Gzip && generate => self
                        .generate_gzip(path, &meta, old_entry, mime)
                        .await
                        .map_or(Loaded::Absent, Loaded::Cached),
                    None => Loaded::Absent,
                };
                vary |= !matches!(rep, Loaded::Absent);
                loaded[coding.slot()] = rep;
            }
        }
        let pick = accepts
            .ranked()
            .into_iter()
            .flatten()
            .map(Coding::slot)
            .find(|&slot| !matches!(loaded[slot], Loaded::Absent))
            .unwrap_or(0);
        let (served, coding) = match &loaded[pick] {
            Loaded::Cached(entry) => (served_entry(entry), entry.coding),
            Loaded::Large(large) => {
                let file = tokio::fs::File::open(&large.path).await.ok()?;
                let fmeta = file.metadata().await.ok()?;
                if !fmeta.is_file() {
                    return None;
                }
                let size = fmeta.len();
                let modified = fmeta.modified().ok().unwrap_or(large.modified);
                let tag = etag(size, modified, large.coding);
                (
                    Served::Disk(DiskFile {
                        file: file.into_std().await,
                        size,
                        mime,
                        etag: tag,
                        modified,
                    }),
                    large.coding,
                )
            }
            Loaded::Absent => return None,
        };
        let found = Found {
            served,
            coding,
            vary,
        };
        if loaded.iter().any(|l| matches!(l, Loaded::Large(_))) {
            return Some(found);
        }
        let mut slots: Slots = Default::default();
        for (slot, l) in slots.iter_mut().zip(loaded) {
            if let Loaded::Cached(entry) = l {
                *slot = Some(entry);
            }
        }
        match &old {
            // Nothing changed: only the check's time moves.
            Some((old_slots, old_trusted))
                if *old_trusted == trusted && same_entries(old_slots, &slots) =>
            {
                self.refresh(path);
            }
            _ => self.insert(
                epoch,
                path,
                Family {
                    slots,
                    vary,
                    trusted,
                    checked: AtomicU64::new(self.now_ms()),
                    last_used: AtomicU64::new(self.clock.fetch_add(1, Ordering::Relaxed)),
                },
            ),
        }
        Some(found)
    }

    /// One representation read from the file at `path` (whose metadata is
    /// `meta`): the entry `old` while it is unchanged (and compatible with
    /// `zero_copy`), a mapping kept for `sendfile`, the file read into memory
    /// (bounded by `max_file` and `budget` via `fstat` + `.take`), or its
    /// description when it is too large to keep. `None` when it cannot be read.
    #[allow(clippy::too_many_lines)]
    async fn load(
        &self,
        path: &Path,
        meta: &Metadata,
        old: Option<&Arc<Entry>>,
        zero_copy: bool,
        coding: Option<Coding>,
        mime: &'static str,
    ) -> Option<Loaded> {
        let (size, modified) = (meta.len(), meta.modified().ok()?);
        if let Some(e) = old {
            if !e.generated
                && (zero_copy || e.map.is_none())
                && e.coding == coding
                && e.src_size == size
                && e.src_modified == modified
            {
                return Some(Loaded::Cached(e.clone()));
            }
        }
        if zero_copy && size >= SENDFILE_MIN {
            if size <= MAP_FILE_MAX {
                let path_owned = path.to_path_buf();
                let mapped = tokio::task::spawn_blocking(move || {
                    let file = File::open(&path_owned).ok()?;
                    let fmeta = file.metadata().ok()?;
                    if !fmeta.is_file() {
                        return None;
                    }
                    let actual_size = fmeta.len();
                    if !(SENDFILE_MIN..=MAP_FILE_MAX).contains(&actual_size) {
                        return None;
                    }
                    let actual_modified = fmeta.modified().ok()?;
                    let map = SharedMap::new(file, actual_size)?;
                    Some((map, actual_size, actual_modified))
                })
                .await
                .ok()
                .flatten();
                if let Some((map, actual_size, actual_modified)) = mapped {
                    return Some(Loaded::Cached(Arc::new(Entry {
                        bytes: Bytes::new(),
                        map: Some(map),
                        mime,
                        etag: etag(actual_size, actual_modified, coding),
                        size: actual_size,
                        modified: actual_modified,
                        coding,
                        src_size: actual_size,
                        src_modified: actual_modified,
                        generated: false,
                    })));
                }
            }
            return Some(Loaded::Large(Large {
                path: path.to_path_buf(),
                modified,
                coding,
            }));
        }
        let cap = self.opts.max_file.min(self.opts.budget);
        if size > cap {
            return Some(Loaded::Large(Large {
                path: path.to_path_buf(),
                modified,
                coding,
            }));
        }
        // Open once, fstat the open FD, and bound the read to `cap` so a file
        // that grew between `stat` and `open` cannot bypass memory caps.
        let file = tokio::fs::File::open(path).await.ok()?;
        let fmeta = file.metadata().await.ok()?;
        if !fmeta.is_file() {
            return None;
        }
        let actual_size = fmeta.len();
        let actual_modified = fmeta.modified().ok().unwrap_or(modified);
        if actual_size > cap {
            return Some(Loaded::Large(Large {
                path: path.to_path_buf(),
                modified: actual_modified,
                coding,
            }));
        }
        let mut buf = Vec::with_capacity(usize::try_from(actual_size).unwrap_or(0));
        tokio::io::AsyncReadExt::read_to_end(
            &mut tokio::io::AsyncReadExt::take(file, cap.saturating_add(1)),
            &mut buf,
        )
        .await
        .ok()?;
        if (buf.len() as u64) > cap {
            return Some(Loaded::Large(Large {
                path: path.to_path_buf(),
                modified: actual_modified,
                coding,
            }));
        }
        let read_size = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        let bytes = Bytes::from(buf);
        Some(Loaded::Cached(Arc::new(Entry {
            size: read_size,
            bytes,
            map: None,
            mime,
            etag: etag(read_size, actual_modified, coding),
            modified: actual_modified,
            coding,
            src_size: actual_size,
            src_modified: actual_modified,
            generated: false,
        })))
    }

    /// The gzip of the file at `path` (metadata `meta`), made once and
    /// kept: `old` while the file is unchanged. `None` when it cannot be
    /// read or the gzip is no smaller.
    async fn generate_gzip(
        &self,
        path: &Path,
        meta: &Metadata,
        old: Option<&Arc<Entry>>,
        mime: &'static str,
    ) -> Option<Arc<Entry>> {
        let (size, modified) = (meta.len(), meta.modified().ok()?);
        if let Some(e) = old {
            if e.generated && e.src_size == size && e.src_modified == modified {
                return Some(e.clone());
            }
        }
        let cap = self.opts.max_file.min(self.opts.budget);
        let file = tokio::fs::File::open(path).await.ok()?;
        let fmeta = file.metadata().await.ok()?;
        if !fmeta.is_file() || fmeta.len() > cap {
            return None;
        }
        let mut data = Vec::with_capacity(usize::try_from(fmeta.len()).unwrap_or(0));
        tokio::io::AsyncReadExt::read_to_end(
            &mut tokio::io::AsyncReadExt::take(file, cap.saturating_add(1)),
            &mut data,
        )
        .await
        .ok()?;
        if (data.len() as u64) > cap {
            return None;
        }
        let actual_len = data.len() as u64;
        let packed = tokio::task::spawn_blocking(move || {
            php_zlib::codec::gzencode(&data, 6, php_zlib::constants::ZLIB_ENCODING_GZIP)
                .ok()
                .filter(|packed| (packed.len() as u64) < actual_len)
        })
        .await
        .ok()??;
        Some(Arc::new(Entry {
            size: u64::try_from(packed.len()).unwrap_or(u64::MAX),
            bytes: Bytes::from(packed),
            map: None,
            mime,
            etag: etag(size, modified, Some(Coding::Gzip)),
            modified,
            coding: Some(Coding::Gzip),
            src_size: size,
            src_modified: modified,
            generated: true,
        }))
    }

    /// Keeps `fam`, dropping the least recently served files until it fits
    /// the budgets. Not kept when a change was reported since `epoch` (the
    /// file may have moved while it was read; the next request reads it
    /// again) or when it is larger than the budget.
    fn insert(&self, epoch: u64, path: &Path, fam: Family) {
        let Ok(mut files) = self.shared.files.write() else {
            return;
        };
        if self.shared.epoch.load(Ordering::SeqCst) != epoch {
            return;
        }
        files.remove(path);
        let (memory, mapped_files, mapped_bytes) = fam.cost();
        if memory > self.opts.budget || mapped_bytes > MAP_BUDGET || mapped_files > MAP_FILES {
            return;
        }
        while files.used + memory > self.opts.budget
            || files.mapped_files + mapped_files > MAP_FILES
            || files.mapped_bytes + mapped_bytes > MAP_BUDGET
        {
            let Some(oldest) = files
                .map
                .iter()
                .min_by_key(|(_, f)| f.last_used.load(Ordering::Relaxed))
                .map(|(p, _)| p.clone())
            else {
                break;
            };
            files.remove(&oldest);
        }
        files.used += memory;
        files.mapped_files += mapped_files;
        files.mapped_bytes += mapped_bytes;
        files.map.insert(path.to_path_buf(), fam);
    }

    /// Adds the headers a static response gets besides the file's own:
    /// `Vary` and `Content-Encoding` for a variant, and, for a 200, 206 or
    /// 304, the `Cache-Control` and `Expires` of the rules for the file's
    /// extension (an `expires` rule also sets `Cache-Control: max-age=`
    /// unless a `Cache-Control` rule matches).
    pub fn finish(
        &self,
        headers: &mut HeaderMap,
        status: StatusCode,
        path: &Path,
        coding: Option<Coding>,
        vary: bool,
    ) {
        if vary {
            headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
        }
        if let Some(c) = coding {
            if status != StatusCode::NOT_MODIFIED && status != StatusCode::RANGE_NOT_SATISFIABLE {
                headers.insert(
                    header::CONTENT_ENCODING,
                    HeaderValue::from_static(c.token()),
                );
            }
        }
        if !matches!(status.as_u16(), 200 | 206 | 304) {
            return;
        }
        let ext = path.extension().and_then(|e| e.to_str());
        let cache_control = first_match(&self.opts.cache_control, ext);
        let expiry = first_match(&self.opts.expires, ext).and_then(Option::as_ref);
        if let Some(v) = cache_control {
            headers.insert(header::CACHE_CONTROL, v.clone());
        } else if let Some(e) = expiry {
            headers.insert(header::CACHE_CONTROL, e.max_age.clone());
        }
        if let Some(e) = expiry {
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
            let at = now.saturating_add(i64::try_from(e.secs).unwrap_or(i64::MAX));
            if let Ok(v) = HeaderValue::from_str(&php_cli_server::status::http_date(at)) {
                headers.insert(header::EXPIRES, v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("php-server-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn memory(s: Served) -> Arc<Entry> {
        match s {
            Served::Memory(e) => e,
            other => panic!("not served from memory: {other:?}"),
        }
    }

    async fn serve(cache: &StaticCache, path: &Path, zero_copy: bool) -> Option<Served> {
        cache.get(path, zero_copy, None).await.map(|f| f.served)
    }

    #[test]
    fn a_changed_file_is_read_again() {
        let d = dir("static");
        let path = d.join("a.css");
        rt().block_on(async {
            let cache = StaticCache::new(1 << 20, 1 << 20);
            std::fs::write(&path, "a{}").unwrap();
            let first = memory(serve(&cache, &path, false).await.unwrap());
            assert_eq!(&first.bytes[..], b"a{}");
            assert_eq!(first.mime, "text/css");
            let again = memory(serve(&cache, &path, false).await.unwrap());
            assert!(Arc::ptr_eq(&first, &again));
            std::fs::write(&path, "a{color:red}").unwrap();
            let changed = memory(serve(&cache, &path, false).await.unwrap());
            assert_eq!(&changed.bytes[..], b"a{color:red}");
            assert_ne!(changed.etag, first.etag);
            assert_eq!(cache.used(), 12);
            assert!(serve(&cache, Path::new("/no/such/file"), false)
                .await
                .is_none());
            assert!(serve(&cache, &d, false).await.is_none());
        });
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_budget_drops_the_least_recently_served() {
        let d = dir("budget");
        let (a, b, c) = (d.join("a.txt"), d.join("b.txt"), d.join("c.txt"));
        for p in [&a, &b, &c] {
            std::fs::write(p, [b'x'; 40]).unwrap();
        }
        rt().block_on(async {
            let cache = StaticCache::new(64, 100);
            let first_a = memory(serve(&cache, &a, false).await.unwrap());
            serve(&cache, &b, false).await.unwrap();
            // `a` is served again, so `b` is the least recently served.
            serve(&cache, &a, false).await.unwrap();
            serve(&cache, &c, false).await.unwrap();
            assert_eq!(cache.used(), 80);
            assert!(Arc::ptr_eq(
                &first_a,
                &memory(serve(&cache, &a, false).await.unwrap())
            ));
            let files = cache.shared.files.read().unwrap();
            assert!(files.map.contains_key(&c));
            assert!(!files.map.contains_key(&b));
        });
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_over_the_limit_streams() {
        let d = dir("large");
        let path = d.join("big.bin");
        std::fs::write(&path, [0u8; 100]).unwrap();
        rt().block_on(async {
            let cache = StaticCache::new(64, 1000);
            let Some(Served::Disk(f)) = serve(&cache, &path, false).await else {
                panic!("not streamed");
            };
            assert_eq!(f.size, 100);
            assert_eq!(f.mime, "application/octet-stream");
            assert_eq!(cache.used(), 0);
            // Under the limits, but for `sendfile`: mapped, and the mapping
            // is kept with the entry.
            let cache = StaticCache::new(1 << 20, 1 << 20);
            std::fs::write(&path, vec![0u8; 70_000]).unwrap();
            let Some(Served::Mapped(first)) = serve(&cache, &path, true).await else {
                panic!("not mapped");
            };
            let Some(Served::Mapped(again)) = serve(&cache, &path, true).await else {
                panic!("not mapped");
            };
            assert!(Arc::ptr_eq(&first, &again));
            assert_eq!(first.size, 70_000);
            assert_eq!(cache.used(), 0, "a mapping is no memory in the budget");
            let registry = Arc::new(Registry::default());
            let body = first.mapped_body(&registry).unwrap();
            assert_eq!(body.len(), 70_000);
            // URAPI-002: a non-zero-copy caller (HTTP/2 or TLS) MUST NEVER
            // receive Served::Mapped, even after HTTP/1.1 primed the cache.
            assert!(matches!(
                serve(&cache, &path, false).await,
                Some(Served::Memory(_))
            ));
            // Same check when the file exceeds max_file (must fall back to
            // Served::Disk rather than Served::Mapped).
            let small_mem_cache = StaticCache::new(64, 1 << 20);
            assert!(matches!(
                serve(&small_mem_cache, &path, true).await,
                Some(Served::Mapped(_))
            ));
            assert!(matches!(
                serve(&small_mem_cache, &path, false).await,
                Some(Served::Disk(_))
            ));
            // A changed file is mapped again.
            std::fs::write(&path, vec![1u8; 80_000]).unwrap();
            let Some(Served::Mapped(changed)) = serve(&cache, &path, true).await else {
                panic!("not mapped");
            };
            assert_eq!(changed.size, 80_000);
            // The first response still has its mapping.
            assert_eq!(body.len(), 70_000);
            // Not for `sendfile` (HTTP/2): from memory.
            let cache = StaticCache::new(1 << 20, 1 << 20);
            assert!(matches!(
                serve(&cache, &path, false).await,
                Some(Served::Memory(_))
            ));
        });
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn accept_encoding_is_ranked_by_q_then_by_the_servers_order() {
        let ranked = |h: &str| Accepts::parse(Some(h)).ranked();
        assert_eq!(Accepts::parse(None), Accepts::NONE);
        assert_eq!(
            ranked("gzip, deflate, br"),
            [Some(Coding::Br), Some(Coding::Gzip), None]
        );
        assert_eq!(
            ranked("gzip;q=1.0, br;q=0.5, zstd;q=0.9"),
            [Some(Coding::Gzip), Some(Coding::Zstd), Some(Coding::Br)]
        );
        assert_eq!(ranked("gzip;q=0, br"), [Some(Coding::Br), None, None]);
        assert_eq!(
            ranked("*"),
            [Some(Coding::Br), Some(Coding::Zstd), Some(Coding::Gzip)]
        );
        // `*` covers what is not named.
        assert_eq!(
            ranked("br;q=0, *;q=0.1"),
            [Some(Coding::Zstd), Some(Coding::Gzip), None]
        );
        assert_eq!(ranked("x-gzip"), [Some(Coding::Gzip), None, None]);
        assert_eq!(ranked("GZIP;Q=0.5"), [Some(Coding::Gzip), None, None]);
        assert_eq!(ranked("identity"), [None, None, None]);
        // A `q` that is no number drops its item.
        assert_eq!(ranked("gzip;q=x, br"), [Some(Coding::Br), None, None]);
        assert_eq!(parse_q("0.123"), Some(123));
        assert_eq!(parse_q("1.000"), Some(1000));
        assert_eq!(parse_q("1.5"), None);
        assert_eq!(parse_q("0.1234"), None);
        assert_eq!(parse_q("2"), None);
    }

    #[test]
    fn rules_are_read_from_the_command_line() {
        let r = parse_rule("css,JS: public, max-age=60", parse_cache_control).unwrap();
        assert_eq!(r.exts, ["css", "js"]);
        assert_eq!(r.value, "public, max-age=60");
        // No extension list: every file; the value may hold `=` and `,`.
        let r = parse_rule("public, max-age=60", parse_cache_control).unwrap();
        assert_eq!(r.exts, ["*"]);
        let r = parse_rule("png:30d", parse_expires).unwrap();
        assert_eq!(r.value, Some(Expiry::new(30 * 86_400)));
        assert_eq!(parse_rule("html:off", parse_expires).unwrap().value, None);
        assert_eq!(parse_duration("90"), Some(90));
        assert_eq!(parse_duration("2h"), Some(7200));
        assert_eq!(parse_duration("1w"), Some(604_800));
        assert_eq!(parse_duration("1y"), Some(31_536_000));
        assert_eq!(parse_duration("1x"), None);
        assert_eq!(parse_duration("h"), None);
        assert!(parse_expires("tomorrow").is_err());
        assert!(parse_cache_control("").is_err());
        assert!(parse_cache_control("a\nb").is_err());
    }

    #[test]
    fn header_rules_set_cache_control_and_expires() {
        let mut opts = Options::new(1 << 20, 1 << 20);
        opts.cache_control =
            vec![parse_rule("css:public, max-age=600, immutable", parse_cache_control).unwrap()];
        opts.expires = vec![
            parse_rule("html:off", parse_expires).unwrap(),
            parse_rule("css,png:1d", parse_expires).unwrap(),
            parse_rule("*:5m", parse_expires).unwrap(),
        ];
        let cache = StaticCache::with_options(opts);
        let headers = |status: StatusCode, name: &str, coding, vary| {
            let mut h = HeaderMap::new();
            cache.finish(&mut h, status, Path::new(name), coding, vary);
            h
        };
        // An explicit Cache-Control wins; Expires still follows the rule.
        let h = headers(StatusCode::OK, "/x/app.css", None, false);
        assert_eq!(h[header::CACHE_CONTROL], "public, max-age=600, immutable");
        assert!(h.contains_key(header::EXPIRES));
        let h = headers(StatusCode::OK, "/x/logo.PNG", None, false);
        assert_eq!(h[header::CACHE_CONTROL], "max-age=86400");
        assert!(h.contains_key(header::EXPIRES));
        // `off` ends the search: no Expires, no max-age.
        let h = headers(StatusCode::OK, "/x/index.html", None, false);
        assert!(!h.contains_key(header::CACHE_CONTROL) && !h.contains_key(header::EXPIRES));
        let h = headers(StatusCode::NOT_MODIFIED, "/x/a.js", None, false);
        assert_eq!(h[header::CACHE_CONTROL], "max-age=300");
        // Errors get neither; a 416 says nothing of the coding.
        let h = headers(
            StatusCode::RANGE_NOT_SATISFIABLE,
            "/x/a.js",
            Some(Coding::Br),
            true,
        );
        assert!(!h.contains_key(header::CACHE_CONTROL));
        assert!(!h.contains_key(header::CONTENT_ENCODING));
        assert_eq!(h[header::VARY], "Accept-Encoding");
        let h = headers(
            StatusCode::PARTIAL_CONTENT,
            "/x/a.js",
            Some(Coding::Gzip),
            true,
        );
        assert_eq!(h[header::CONTENT_ENCODING], "gzip");
        let h = headers(
            StatusCode::NOT_MODIFIED,
            "/x/a.js",
            Some(Coding::Gzip),
            true,
        );
        assert!(!h.contains_key(header::CONTENT_ENCODING));
    }

    #[test]
    fn precompressed_siblings_are_chosen_by_accept_encoding() {
        let d = dir("precompressed");
        std::fs::write(d.join("app.js"), "var a = 1;".repeat(50)).unwrap();
        std::fs::write(d.join("app.js.gz"), b"gzipped").unwrap();
        std::fs::write(d.join("app.js.br"), b"brotli!!").unwrap();
        std::fs::write(d.join("plain.png"), b"png").unwrap();
        let path = d.join("app.js");
        rt().block_on(async {
            let mut opts = Options::new(1 << 20, 1 << 20);
            opts.precompressed = true;
            let cache = StaticCache::with_options(opts);
            let get = |accept: Option<&'static str>| cache.get(&path, false, accept);
            let none = get(None).await.unwrap();
            assert_eq!(none.coding, None);
            assert!(none.vary);
            assert_eq!(none.served.size(), 500);
            assert_eq!(none.served.mime(), "application/javascript");
            let gz = get(Some("gzip")).await.unwrap();
            assert_eq!(gz.coding, Some(Coding::Gzip));
            assert_eq!(gz.served.size(), 7);
            assert_eq!(gz.served.mime(), "application/javascript");
            assert_ne!(gz.served.etag(), none.served.etag());
            let br = get(Some("gzip, br")).await.unwrap();
            assert_eq!(br.coding, Some(Coding::Br));
            assert_eq!(br.served.size(), 8);
            assert_ne!(br.served.etag(), gz.served.etag());
            // No zstd sibling: what the client accepts next is used.
            let next = get(Some("zstd, gzip;q=0.5")).await.unwrap();
            assert_eq!(next.coding, Some(Coding::Gzip));
            assert_eq!(get(Some("identity")).await.unwrap().coding, None);
            assert_eq!(get(Some("br;q=0")).await.unwrap().coding, None);
            // A file with no sibling is the same for everyone: no `Vary`.
            let png = cache
                .get(&d.join("plain.png"), false, Some("br, gzip"))
                .await
                .unwrap();
            assert_eq!((png.coding, png.vary), (None, false));
            // A sibling that changes is read again.
            std::fs::write(d.join("app.js.br"), b"brotli, longer").unwrap();
            let br = get(Some("br")).await.unwrap();
            assert_eq!(br.served.size(), 14);
        });
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_text_file_is_gzipped_once_on_request() {
        let d = dir("gzip");
        let text = "body { color: red }\n".repeat(100);
        std::fs::write(d.join("a.css"), &text).unwrap();
        std::fs::write(d.join("b.png"), "x".repeat(1000)).unwrap();
        std::fs::write(d.join("tiny.css"), "a{}").unwrap();
        let path = d.join("a.css");
        rt().block_on(async {
            let mut opts = Options::new(1 << 20, 1 << 20);
            opts.gzip = true;
            let cache = StaticCache::with_options(opts);
            let plain = cache.get(&path, false, None).await.unwrap();
            assert_eq!((plain.coding, plain.vary), (None, true));
            let gz = cache.get(&path, false, Some("gzip")).await.unwrap();
            assert_eq!(gz.coding, Some(Coding::Gzip));
            let entry = memory(gz.served);
            assert_eq!(&entry.bytes[..2], &[0x1f, 0x8b], "a gzip stream");
            assert!(entry.size < text.len() as u64);
            assert_eq!(entry.mime, "text/css");
            assert_eq!(
                entry.modified,
                std::fs::metadata(&path).unwrap().modified().unwrap()
            );
            let again = cache.get(&path, false, Some("gzip, br")).await.unwrap();
            assert!(Arc::ptr_eq(&entry, &memory(again.served)), "made once");
            // Not worth it: not text, or tiny.
            for name in ["b.png", "tiny.css"] {
                let f = cache.get(&d.join(name), false, Some("gzip")).await.unwrap();
                assert_eq!(f.coding, None, "{name}");
                assert!(!f.vary, "{name}");
            }
        });
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_watcher_drops_a_changed_file_so_hits_make_no_stat() {
        let d = dir("watched");
        let path = d.join("a.txt");
        std::fs::write(&path, "one").unwrap();
        rt().block_on(async {
            let mut opts = Options::new(1 << 20, 1 << 20);
            opts.watch = true;
            opts.revalidate_secs = 0;
            let cache = StaticCache::with_options(opts);
            if cache.watcher.is_none() {
                return;
            }
            assert!(!cache.is_fresh_file(&path));
            let first = memory(serve(&cache, &path, false).await.unwrap());
            assert!(cache.is_fresh_file(&path));
            // Same size and modification time: only the watcher can know.
            let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
            let f = File::options().write(true).open(&path).unwrap();
            std::io::Write::write_all(&mut &f, b"two").unwrap();
            f.set_modified(modified).unwrap();
            drop(f);
            let mut seen = None;
            for _ in 0..100 {
                let now = memory(serve(&cache, &path, false).await.unwrap());
                if &now.bytes[..] == b"two" {
                    seen = Some(now);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let seen = seen.expect("the change was not noticed");
            assert!(!Arc::ptr_eq(&first, &seen));
            // A deleted file is gone from the cache, and a new one is found.
            std::fs::remove_file(&path).unwrap();
            let mut gone = false;
            for _ in 0..100 {
                if serve(&cache, &path, false).await.is_none() {
                    gone = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert!(gone);
            assert!(!cache.is_fresh_file(&path));
        });
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_symlinked_file_is_checked_on_every_request() {
        let d = dir("symlink");
        let target = d.join("real.txt");
        let link = d.join("link.txt");
        std::fs::write(&target, "one").unwrap();
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&target, &link).unwrap();
        rt().block_on(async {
            let mut opts = Options::new(1 << 20, 1 << 20);
            opts.watch = true;
            let cache = StaticCache::with_options(opts);
            memory(serve(&cache, &link, false).await.unwrap());
            assert!(!cache.is_fresh_file(&link));
        });
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_variant_names_the_file_it_belongs_to() {
        assert_eq!(
            variant_base(Path::new("/r/app.js.gz")),
            Some(PathBuf::from("/r/app.js"))
        );
        assert_eq!(variant_base(Path::new("/r/app.js")), None);
        assert_eq!(
            variant_base(Path::new("/r/archive.zst")),
            Some(PathBuf::from("/r/archive"))
        );
    }
}
