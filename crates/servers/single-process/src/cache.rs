// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A response cache in the network threads for what PHP marks cacheable
//! (`SERVER_PLAN.md`, step 4): a hit is answered on the network thread with
//! no hop to a PHP thread.
//!
//! What is stored (RFC 9111, for a shared cache):
//! - GET responses of a script, status 200, 203, 204, 300, 301, 308, 404 or
//!   410, with a freshness lifetime from `Cache-Control: s-maxage`, else
//!   `max-age`, else `Expires` (minus `Date`, or now), else
//!   `--cache-default-ttl`; at most `--cache-max-ttl`;
//! - not with `Set-Cookie`, `Vary: *`, or `private`, `no-store` or
//!   `no-cache` in `Cache-Control`; with `--cache-public-only` only with
//!   `public` or `s-maxage`;
//! - not above `--cache-max-entry` bytes of body.
//!
//! What is looked up: GET and HEAD requests with no `Authorization`, no
//! `Range`, no body and no session cookie (`PHPSESSID`, and any
//! `--cache-skip-cookie`). Responses are keyed by scheme, host and request
//! target, and by the request headers their `Vary` names. A request that
//! sends any other cookie is answered, and its response stored, only when
//! the response is meant for everyone: `public`, `s-maxage` or `Vary:
//! Cookie` (a session cookie may have any name, and a page made for one
//! client must not reach another). Request
//! `Cache-Control` is ignored (a client must not be able to force PHP to
//! run). A hit answers `If-None-Match` and `If-Modified-Since` with 304 the
//! way a static file does ([`crate::range`]), and carries `Age` and
//! `X-Cache: HIT`.
//!
//! The cache is a set of shards, each a byte-budgeted LRU behind its own
//! lock. `PURGE <target>` from an address `--cache-purge-from` allows drops
//! the entries of that target (all of them under it with an
//! `X-Purge-Prefix` header); with none given, `PURGE` is refused. Being on
//! the same host is no permission: behind a reverse proxy or a tunnel every
//! client is.
//!
//! Not done: request coalescing (concurrent misses all run PHP), revalidation
//! of stale entries (a stale entry is a miss), a purge call from PHP.

use crate::range;
use crate::tuning::parse_size;
use bytes::Bytes;
use http::{header, HeaderMap, HeaderName, HeaderValue, Method, Response, StatusCode};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::hash::{Hash, Hasher};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A response body.
type Body = BoxBody<Bytes, Infallible>;

/// What `--help` says about these options.
pub const USAGE: &str =
    "      --response-cache BYTES  memory for cached PHP responses (default 64 MiB; 0
                            turns the cache off). PHP marks a response cacheable
                            with Cache-Control public, s-maxage or max-age
      --cache-max-entry BYTES  largest cached response body (default 1 MiB)
      --cache-max-ttl SEC   longest a response stays fresh (default 86400)
      --cache-default-ttl SEC  lifetime of a cacheable response with no max-age,
                            s-maxage or Expires (default 0: not cached)
      --cache-public-only   cache only responses marked public or s-maxage
      --cache-skip-cookie NAME  a cookie whose presence in a request bypasses
                            the cache (repeatable; PHPSESSID always does)
      --cache-purge-from ADDR[/BITS]  an address or network PURGE is taken from
                            (repeatable; default none: PURGE is refused)
";

/// The statuses cached (RFC 9110 §15.1: cacheable by default, less 405, 414
/// and 501, which PHP does not use as a page).
const CACHEABLE: [u16; 8] = [200, 203, 204, 300, 301, 308, 404, 410];

/// The variants of one target kept at most (different `Vary` values).
const MAX_VARIANTS: usize = 8;

/// The cache's options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheConfig {
    /// The bytes held in all; 0 turns the cache off.
    pub budget: u64,
    /// The largest body stored.
    pub max_entry: u64,
    /// The longest freshness lifetime, in seconds.
    pub max_ttl: u64,
    /// The lifetime of a cacheable response that names none, in seconds.
    pub default_ttl: u64,
    /// Only responses marked `public` or `s-maxage`.
    pub public_only: bool,
    /// Cookies whose presence in a request bypasses the cache.
    pub skip_cookies: Vec<String>,
    /// The networks a `PURGE` is taken from.
    pub purge_from: Vec<Cidr>,
}

/// An address and the leading bits of it that a client's must match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cidr {
    net: IpAddr,
    bits: u8,
}

impl Cidr {
    /// `ADDR` or `ADDR/BITS`, IPv4 or IPv6.
    ///
    /// # Errors
    /// A message when `v` is neither.
    pub fn parse(v: &str) -> Result<Cidr, String> {
        let bad = || format!("--cache-purge-from needs ADDR or ADDR/BITS, got {v}");
        let (addr, bits) = match v.split_once('/') {
            Some((a, b)) => (a, Some(b.parse::<u8>().map_err(|_| bad())?)),
            None => (v, None),
        };
        let net = addr.parse::<IpAddr>().map_err(|_| bad())?.to_canonical();
        let max = if net.is_ipv4() { 32 } else { 128 };
        let bits = bits.unwrap_or(max);
        if bits > max {
            return Err(bad());
        }
        Ok(Cidr { net, bits })
    }

    /// Whether `ip` is in the network (an IPv4 client on an IPv6 socket
    /// counts as IPv4).
    pub fn contains(&self, ip: IpAddr) -> bool {
        let lead =
            |a: u128, b: u128, width: u8| self.bits == 0 || (a ^ b) >> (width - self.bits) == 0;
        match (self.net, ip.to_canonical()) {
            (IpAddr::V4(n), IpAddr::V4(a)) => lead(u32::from(n).into(), u32::from(a).into(), 32),
            (IpAddr::V6(n), IpAddr::V6(a)) => lead(u128::from(n), u128::from(a), 128),
            _ => false,
        }
    }
}

impl Default for CacheConfig {
    fn default() -> Self {
        CacheConfig {
            budget: 64 << 20,
            max_entry: 1 << 20,
            max_ttl: 86_400,
            default_ttl: 0,
            public_only: false,
            skip_cookies: vec!["PHPSESSID".to_string()],
            purge_from: Vec::new(),
        }
    }
}

impl CacheConfig {
    /// Takes `name` (with its value from `value`) when it is one of these
    /// options; `Ok(false)` when it is not.
    ///
    /// # Errors
    /// A message for a missing or invalid value.
    pub fn option(
        &mut self,
        name: &str,
        value: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<bool, String> {
        let seconds = |v: String| {
            v.parse::<u64>()
                .map_err(|_| format!("{name} needs a number of seconds, got {v}"))
        };
        match name {
            "--response-cache" => self.budget = parse_size(name, &value()?)?,
            "--cache-max-entry" => self.max_entry = parse_size(name, &value()?)?,
            "--cache-max-ttl" => self.max_ttl = seconds(value()?)?,
            "--cache-default-ttl" => self.default_ttl = seconds(value()?)?,
            "--cache-public-only" => self.public_only = true,
            "--cache-skip-cookie" => {
                let v = value()?;
                if !self.skip_cookies.contains(&v) {
                    self.skip_cookies.push(v);
                }
            }
            "--cache-purge-from" => self.purge_from.push(Cidr::parse(&value()?)?),
            _ => return Ok(false),
        }
        Ok(true)
    }
}

/// The directives of `Cache-Control` the cache acts on.
#[derive(Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct Directives {
    /// `public`.
    pub public: bool,
    /// `private` (with or without field names).
    pub private: bool,
    /// `no-store`.
    pub no_store: bool,
    /// `no-cache` (with or without field names).
    pub no_cache: bool,
    /// `max-age`, seconds.
    pub max_age: Option<u64>,
    /// `s-maxage`, seconds.
    pub s_maxage: Option<u64>,
}

/// A delta-seconds argument: an invalid one counts as 0 (stale), one too
/// large for 64 bits as the largest.
fn delta_seconds(arg: &str) -> u64 {
    let arg = arg.trim().trim_matches('"');
    arg.parse().unwrap_or_else(|_| {
        if !arg.is_empty() && arg.bytes().all(|b| b.is_ascii_digit()) {
            u64::MAX
        } else {
            0
        }
    })
}

/// Parses the value of a `Cache-Control` header (several headers' values
/// joined by commas parse as one).
pub fn parse_cache_control(value: &str) -> Directives {
    let mut d = Directives::default();
    for token in value.split(',') {
        let token = token.trim();
        let (name, arg) = token.split_once('=').unwrap_or((token, ""));
        match name.trim().to_ascii_lowercase().as_str() {
            "public" => d.public = true,
            "private" => d.private = true,
            "no-store" => d.no_store = true,
            "no-cache" => d.no_cache = true,
            "max-age" => {
                d.max_age.get_or_insert_with(|| delta_seconds(arg));
            }
            "s-maxage" => {
                d.s_maxage.get_or_insert_with(|| delta_seconds(arg));
            }
            _ => {}
        }
    }
    d
}

/// How a response may be kept.
#[derive(Debug, PartialEq, Eq)]
pub struct Policy {
    /// How long it stays fresh.
    pub ttl: Duration,
    /// The request headers it varies on, lower-cased, sorted.
    pub vary: Vec<String>,
    /// It may answer, and be stored for, a request that sends cookies:
    /// `public`, `s-maxage`, or `Vary: Cookie`.
    pub shared: bool,
}

/// The seconds since the epoch.
fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Whether a response with `status` and `headers` (the script's, names in
/// any case) may be stored, and for how long. `now` is the Unix time, for
/// an `Expires` without a `Date`.
pub fn policy(
    cfg: &CacheConfig,
    status: u16,
    headers: &[(String, Vec<u8>)],
    now: i64,
) -> Option<Policy> {
    if !CACHEABLE.contains(&status) {
        return None;
    }
    let mut cache_control = String::new();
    let mut vary: Vec<String> = Vec::new();
    let (mut expires, mut date) = (None, None);
    for (name, value) in headers {
        let value = String::from_utf8_lossy(value);
        match name.to_ascii_lowercase().as_str() {
            "set-cookie" | "set-cookie2" => return None,
            "cache-control" => {
                cache_control.push_str(&value);
                cache_control.push(',');
            }
            "vary" => {
                for field in value.split(',') {
                    let field = field.trim().to_ascii_lowercase();
                    if field == "*" {
                        return None;
                    }
                    if !field.is_empty() {
                        vary.push(field);
                    }
                }
            }
            "expires" if expires.is_none() => expires = Some(value.into_owned()),
            "date" if date.is_none() => date = range::parse_http_date(value.trim()),
            _ => {}
        }
    }
    let d = parse_cache_control(&cache_control);
    if d.private || d.no_store || d.no_cache {
        return None;
    }
    if cfg.public_only && !(d.public || d.s_maxage.is_some()) {
        return None;
    }
    let secs = match (d.s_maxage.or(d.max_age), expires) {
        (Some(secs), _) => secs,
        // An invalid `Expires` is in the past (RFC 9111 §5.3).
        (None, Some(e)) => range::parse_http_date(e.trim()).map_or(0, |at| {
            u64::try_from(at.saturating_sub(date.unwrap_or(now))).unwrap_or(0)
        }),
        (None, None) => cfg.default_ttl,
    }
    .min(cfg.max_ttl);
    if secs == 0 {
        return None;
    }
    vary.sort();
    vary.dedup();
    let shared = d.public || d.s_maxage.is_some() || vary.iter().any(|v| v == "cookie");
    Some(Policy {
        ttl: Duration::from_secs(secs),
        vary,
        shared,
    })
}

/// One stored response.
#[derive(Debug)]
struct Entry {
    status: StatusCode,
    /// The script's headers, less `Content-Length`.
    headers: HeaderMap,
    body: Bytes,
    stored: Instant,
    ttl: Duration,
    /// The request headers it varies on, with the values it was made for.
    vary: Vec<(HeaderName, Vec<u8>)>,
    /// It may answer a request that sends cookies ([`Policy::shared`]).
    shared: bool,
    etag: Option<String>,
    modified: Option<i64>,
    /// What it counts against the budget.
    bytes: usize,
}

/// Whether a request sends a cookie: it may be the session of an
/// application whose cookie name the cache does not know.
fn sends_cookies(req: &HeaderMap) -> bool {
    req.get_all(header::COOKIE)
        .iter()
        .any(|v| !v.as_bytes().trim_ascii().is_empty())
}

/// The values of `name` in `h` as one, joined by ", ".
fn joined(h: &HeaderMap, name: &HeaderName) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, v) in h.get_all(name).iter().enumerate() {
        if i > 0 {
            out.extend_from_slice(b", ");
        }
        out.extend_from_slice(v.as_bytes());
    }
    out
}

impl Entry {
    fn is_fresh(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.stored) < self.ttl
    }

    fn matches(&self, req: &HeaderMap) -> bool {
        (self.shared || !sends_cookies(req))
            && self.vary.iter().all(|(name, v)| joined(req, name) == *v)
    }
}

/// The entries of one request target.
#[derive(Debug)]
struct Slot {
    key: Arc<str>,
    variants: Vec<Arc<Entry>>,
    /// Its place in the shard's recency order (0: not in it yet).
    tick: u64,
}

/// A byte-budgeted LRU of request targets.
#[derive(Debug, Default)]
struct Shard {
    map: HashMap<Arc<str>, Slot>,
    /// Recency: the least recently used target first.
    order: BTreeMap<u64, Arc<str>>,
    used: usize,
    tick: u64,
    budget: usize,
}

impl Shard {
    fn touch(&mut self, key: &str) {
        self.tick += 1;
        if let Some(slot) = self.map.get_mut(key) {
            self.order.remove(&slot.tick);
            slot.tick = self.tick;
            self.order.insert(self.tick, slot.key.clone());
        }
    }

    /// The fresh variant of `key` for the request `req`; stale variants
    /// are dropped on the way.
    fn lookup(&mut self, key: &str, req: &HeaderMap, now: Instant) -> Option<Arc<Entry>> {
        let slot = self.map.get_mut(key)?;
        let mut freed = 0;
        slot.variants.retain(|e| {
            let fresh = e.is_fresh(now);
            if !fresh {
                freed += e.bytes;
            }
            fresh
        });
        let hit = slot.variants.iter().find(|e| e.matches(req)).cloned();
        let (empty, tick) = (slot.variants.is_empty(), slot.tick);
        self.used -= freed;
        if empty {
            self.map.remove(key);
            self.order.remove(&tick);
            return None;
        }
        if hit.is_some() {
            self.touch(key);
        }
        hit
    }

    fn insert(&mut self, key: &str, entry: Arc<Entry>) {
        if entry.bytes > self.budget {
            return;
        }
        if !self.map.contains_key(key) {
            let k: Arc<str> = Arc::from(key);
            self.map.insert(
                k.clone(),
                Slot {
                    key: k,
                    variants: Vec::new(),
                    tick: 0,
                },
            );
        }
        let Some(slot) = self.map.get_mut(key) else {
            return;
        };
        let mut freed = 0;
        slot.variants.retain(|e| {
            let same = e.vary == entry.vary;
            if same {
                freed += e.bytes;
            }
            !same
        });
        while slot.variants.len() >= MAX_VARIANTS {
            freed += slot.variants.remove(0).bytes;
        }
        self.used -= freed;
        self.used += entry.bytes;
        slot.variants.push(entry);
        self.touch(key);
        // The least recently used targets go until the budget holds.
        while self.used > self.budget {
            let Some((_, k)) = self.order.pop_first() else {
                break;
            };
            if let Some(slot) = self.map.remove(&*k) {
                self.used -= slot.variants.iter().map(|e| e.bytes).sum::<usize>();
            }
        }
    }

    /// Drops `key`; how many variants went.
    fn remove(&mut self, key: &str) -> usize {
        let Some(slot) = self.map.remove(key) else {
            return 0;
        };
        self.order.remove(&slot.tick);
        self.used -= slot.variants.iter().map(|e| e.bytes).sum::<usize>();
        slot.variants.len()
    }

    /// Drops every target that starts with `prefix`.
    fn remove_prefix(&mut self, prefix: &str) -> usize {
        let keys: Vec<Arc<str>> = self
            .map
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned()
            .collect();
        keys.iter().map(|k| self.remove(k)).sum()
    }
}

/// The cache.
#[derive(Debug)]
pub struct ResponseCache {
    shards: Vec<Mutex<Shard>>,
    cfg: CacheConfig,
    /// The largest body stored: `--cache-max-entry`, within a shard.
    max_entry: usize,
}

/// What a request finds in the cache.
#[derive(Debug)]
pub enum Begin<'a> {
    /// The response: a hit, a 304, or the answer to a `PURGE`.
    Answer(Response<Body>),
    /// A miss for a request that may be cached: run PHP, then offer the
    /// response to the ticket.
    Miss(Ticket<'a>),
    /// A request the cache does not touch.
    Bypass,
}

/// The right to store one response, from a miss.
#[derive(Debug)]
pub struct Ticket<'a> {
    cache: &'a ResponseCache,
    key: String,
    req: &'a HeaderMap,
    begun: Instant,
}

fn lock(shard: &Mutex<Shard>) -> MutexGuard<'_, Shard> {
    // A lock poisoned by a panic still guards a consistent map: every
    // update completes its accounting before it can panic.
    shard.lock().unwrap_or_else(PoisonError::into_inner)
}

fn simple(status: StatusCode, text: &str) -> Response<Body> {
    let mut r = Response::new(Full::new(Bytes::from(text.to_string())).boxed());
    *r.status_mut() = status;
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=UTF-8"),
    );
    r
}

/// Whether `host` has only the characters of a host name or address with an
/// optional port. Applications build URLs, redirects and tenant paths from
/// `HTTP_HOST`: a `/`, `@`, `?` or quote in it is an attack, not a host.
fn host_characters(host: &str) -> bool {
    host.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._~:[]".contains(&b))
}

/// Whether the request's `Host` header (if present) is valid ASCII, unique,
/// and consistent with any absolute-form request-target authority (RFC 9110
/// §7.2 / RFC 9112 §3.2). Rejecting non-ASCII or mismatched `Host` values
/// prevents cache-key / `HTTP_HOST` desynchronisation.
pub fn valid_host(parts: &http::request::Parts) -> bool {
    if parts
        .uri
        .authority()
        .is_some_and(|a| !host_characters(a.as_str()))
    {
        return false;
    }
    let mut hosts = parts.headers.get_all(header::HOST).iter();
    let Some(first) = hosts.next() else {
        return true;
    };
    if hosts.next().is_some() {
        return false;
    }
    let Ok(host) = first.to_str() else {
        return false;
    };
    if !host_characters(host) {
        return false;
    }
    if let Some(auth) = parts.uri.authority() {
        if !host.eq_ignore_ascii_case(auth.as_str()) {
            return false;
        }
    }
    true
}

/// Whether a request may be answered from the cache or stored for.
fn cacheable_request(cfg: &CacheConfig, parts: &http::request::Parts) -> bool {
    if !valid_host(parts) {
        return false;
    }
    let h = &parts.headers;
    if h.contains_key(header::AUTHORIZATION)
        || h.contains_key(header::RANGE)
        || h.contains_key(header::TRANSFER_ENCODING)
        || h.get(header::CONTENT_LENGTH)
            .is_some_and(|v| v.as_bytes() != b"0")
    {
        return false;
    }
    !h.get_all(header::COOKIE).iter().any(|v| {
        String::from_utf8_lossy(v.as_bytes())
            .split(';')
            .map(|c| c.split_once('=').map_or(c, |(n, _)| n).trim())
            .any(|name| cfg.skip_cookies.iter().any(|s| s == name))
    })
}

/// The key of a request: scheme, host and request target.
///
/// When a `Host` header is present, its raw bytes are ALWAYS used (never
/// falling back to `parts.uri.authority()` on non-ASCII bytes) so the cache
/// key can never diverge from the `HTTP_HOST` forwarded to PHP.
fn cache_key(parts: &http::request::Parts, secure: bool) -> String {
    let host_bytes: &[u8] = if let Some(h) = parts.headers.get(header::HOST) {
        h.as_bytes()
    } else if let Some(auth) = parts.uri.authority() {
        auth.as_str().as_bytes()
    } else {
        b""
    };
    let target = parts
        .uri
        .path_and_query()
        .map_or("/", http::uri::PathAndQuery::as_str);
    let mut key = String::with_capacity(1 + host_bytes.len() + target.len());
    key.push(if secure { 's' } else { 'h' });
    for &b in host_bytes {
        if b.is_ascii() && b != b'%' {
            key.push(char::from(b.to_ascii_lowercase()));
        } else {
            use std::fmt::Write as _;
            let _ = write!(key, "%{b:02x}");
        }
    }
    key.push_str(target);
    key
}

impl ResponseCache {
    /// A cache with `cfg`'s budget (none when it is 0).
    pub fn new(cfg: &CacheConfig) -> Self {
        // Small budgets get one shard, so the budget is not cut into pieces
        // too small for an entry.
        let shards = if cfg.budget >= (16 << 20) { 16 } else { 1 };
        Self::with_shards(cfg, shards)
    }

    fn with_shards(cfg: &CacheConfig, shards: usize) -> Self {
        let budget = usize::try_from(cfg.budget).unwrap_or(usize::MAX);
        let each = budget / shards.max(1);
        ResponseCache {
            shards: if budget == 0 {
                Vec::new()
            } else {
                (0..shards)
                    .map(|_| {
                        Mutex::new(Shard {
                            budget: each,
                            ..Shard::default()
                        })
                    })
                    .collect()
            },
            max_entry: usize::try_from(cfg.max_entry)
                .unwrap_or(usize::MAX)
                .min(each),
            cfg: cfg.clone(),
        }
    }

    /// Whether the cache is on.
    pub fn enabled(&self) -> bool {
        !self.shards.is_empty()
    }

    /// The bytes held.
    pub fn used(&self) -> usize {
        self.shards.iter().map(|s| lock(s).used).sum()
    }

    fn shard(&self, key: &str) -> &Mutex<Shard> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut h);
        let n = u64::try_from(self.shards.len()).unwrap_or(1).max(1);
        &self.shards[usize::try_from(h.finish() % n).unwrap_or(0)]
    }

    /// Looks the request up: answers a hit, a conditional request, or a
    /// `PURGE` from `peer`; else says whether PHP's response may be stored.
    pub fn begin<'a>(
        &'a self,
        parts: &'a http::request::Parts,
        peer: SocketAddr,
        secure: bool,
    ) -> Begin<'a> {
        self.begin_at(parts, peer, secure, Instant::now())
    }

    fn begin_at<'a>(
        &'a self,
        parts: &'a http::request::Parts,
        peer: SocketAddr,
        secure: bool,
        now: Instant,
    ) -> Begin<'a> {
        if !self.enabled() {
            return Begin::Bypass;
        }
        if parts.method.as_str() == "PURGE" {
            return Begin::Answer(self.purge(parts, peer, secure));
        }
        let head_only = parts.method == Method::HEAD;
        if !(head_only || parts.method == Method::GET) || !cacheable_request(&self.cfg, parts) {
            return Begin::Bypass;
        }
        let key = cache_key(parts, secure);
        let hit = lock(self.shard(&key)).lookup(&key, &parts.headers, now);
        match hit {
            Some(entry) => Begin::Answer(respond(&entry, &parts.headers, head_only, now)),
            // A HEAD runs PHP and is not stored (its body is not kept).
            None if head_only => Begin::Bypass,
            None => Begin::Miss(Ticket {
                cache: self,
                key,
                req: &parts.headers,
                begun: now,
            }),
        }
    }

    fn purge(
        &self,
        parts: &http::request::Parts,
        peer: SocketAddr,
        secure: bool,
    ) -> Response<Body> {
        if !self.cfg.purge_from.iter().any(|c| c.contains(peer.ip())) {
            return simple(
                StatusCode::FORBIDDEN,
                "PURGE is not allowed from this address (--cache-purge-from)\n",
            );
        }
        let key = cache_key(parts, secure);
        let prefix = parts.headers.contains_key("x-purge-prefix");
        let dropped = if prefix {
            self.shards
                .iter()
                .map(|s| lock(s).remove_prefix(&key))
                .sum()
        } else {
            lock(self.shard(&key)).remove(&key)
        };
        if dropped == 0 {
            simple(StatusCode::NOT_FOUND, "nothing cached\n")
        } else {
            simple(StatusCode::OK, &format!("purged {dropped}\n"))
        }
    }

    /// Drops everything.
    pub fn clear(&self) {
        for s in &self.shards {
            let mut s = lock(s);
            s.map.clear();
            s.order.clear();
            s.used = 0;
        }
    }
}

impl Ticket<'_> {
    /// Whether the response `status` + `headers` may be stored: a response
    /// to a request with cookies only when it is for everyone
    /// ([`Policy::shared`]).
    pub fn policy(&self, status: u16, headers: &[(String, Vec<u8>)]) -> Option<Policy> {
        policy(&self.cache.cfg, status, headers, unix_now())
            .filter(|p| p.shared || !sends_cookies(self.req))
    }

    /// The largest body worth collecting for the cache.
    pub fn max_entry(&self) -> usize {
        self.cache.max_entry
    }

    /// Stores the response: `headers` as sent (`Content-Length` is set on
    /// each hit from the body).
    pub fn store(self, policy: &Policy, status: StatusCode, headers: &HeaderMap, body: Bytes) {
        if body.len() > self.cache.max_entry {
            return;
        }
        let mut vary = Vec::with_capacity(policy.vary.len());
        for name in &policy.vary {
            let Ok(name) = HeaderName::from_bytes(name.as_bytes()) else {
                return;
            };
            let value = joined(self.req, &name);
            vary.push((name, value));
        }
        let mut headers = headers.clone();
        headers.remove(header::CONTENT_LENGTH);
        let etag = headers
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let modified = headers
            .get(header::LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .and_then(|d| range::parse_http_date(d.trim()));
        let bytes = body.len()
            + self.key.len()
            + headers
                .iter()
                .map(|(k, v)| k.as_str().len() + v.len() + 32)
                .sum::<usize>()
            + vary
                .iter()
                .map(|(k, v)| k.as_str().len() + v.len())
                .sum::<usize>()
            + 256;
        let entry = Arc::new(Entry {
            status,
            headers,
            body,
            stored: self.begun,
            ttl: policy.ttl,
            vary,
            shared: policy.shared,
            etag,
            modified,
            bytes,
        });
        lock(self.cache.shard(&self.key)).insert(&self.key, entry);
    }
}

/// Whether the entry's response is not modified for the request's
/// conditions (RFC 9110 §13.2.2: `If-None-Match` decides, else
/// `If-Modified-Since`), as for a static file.
fn not_modified(entry: &Entry, req: &HeaderMap) -> bool {
    if !entry.status.is_success() {
        return false;
    }
    let sent = |name: HeaderName| req.get(name).and_then(|v| v.to_str().ok());
    match sent(header::IF_NONE_MATCH) {
        Some(tags) => {
            tags.trim() == "*"
                || entry
                    .etag
                    .as_deref()
                    .is_some_and(|e| range::none_match(tags, e))
        }
        None => match (sent(header::IF_MODIFIED_SINCE), entry.modified) {
            (Some(date), Some(modified)) => range::not_modified_since(date, modified),
            _ => false,
        },
    }
}

/// The response for a hit.
fn respond(entry: &Entry, req: &HeaderMap, head_only: bool, now: Instant) -> Response<Body> {
    let age = now.saturating_duration_since(entry.stored).as_secs();
    let mut r;
    if not_modified(entry, req) {
        r = Response::new(Full::new(Bytes::new()).boxed());
        *r.status_mut() = StatusCode::NOT_MODIFIED;
        for name in [
            header::ETAG,
            header::LAST_MODIFIED,
            header::CACHE_CONTROL,
            header::EXPIRES,
            header::VARY,
            header::CONTENT_LOCATION,
        ] {
            for v in entry.headers.get_all(&name) {
                r.headers_mut().append(name.clone(), v.clone());
            }
        }
    } else {
        let has_body = crate::collect::allows_length(entry.status.as_u16());
        let body = if head_only || !has_body {
            Bytes::new()
        } else {
            entry.body.clone()
        };
        r = Response::new(Full::new(body).boxed());
        *r.status_mut() = entry.status;
        *r.headers_mut() = entry.headers.clone();
        if has_body {
            r.headers_mut()
                .insert(header::CONTENT_LENGTH, HeaderValue::from(entry.body.len()));
        }
    }
    r.headers_mut().insert(header::AGE, HeaderValue::from(age));
    r.headers_mut()
        .insert("x-cache", HeaderValue::from_static("HIT"));
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(k: &str, v: &str) -> (String, Vec<u8>) {
        (k.to_string(), v.as_bytes().to_vec())
    }

    fn cfg() -> CacheConfig {
        CacheConfig {
            budget: 1 << 20,
            ..CacheConfig::default()
        }
    }

    fn peer() -> SocketAddr {
        SocketAddr::from(([203, 0, 113, 9], 5000))
    }

    fn parts(method: &str, uri: &str, headers: &[(&str, &str)]) -> http::request::Parts {
        let mut b = http::Request::builder().method(method).uri(uri);
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        b.body(()).unwrap().into_parts().0
    }

    fn map(headers: &[(String, Vec<u8>)]) -> HeaderMap {
        let mut m = HeaderMap::new();
        for (k, v) in headers {
            m.append(
                HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_bytes(v).unwrap(),
            );
        }
        m
    }

    /// Runs a miss through PHP's answer: stores `body` under `headers`.
    fn fill(
        cache: &ResponseCache,
        p: &http::request::Parts,
        headers: &[(String, Vec<u8>)],
        body: &'static str,
        now: Instant,
    ) -> bool {
        let Begin::Miss(ticket) = cache.begin_at(p, peer(), false, now) else {
            panic!("expected a miss");
        };
        let Some(policy) = ticket.policy(200, headers) else {
            return false;
        };
        ticket.store(&policy, StatusCode::OK, &map(headers), Bytes::from(body));
        true
    }

    fn body_of(r: Response<Body>) -> Bytes {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async { r.into_body().collect().await.unwrap().to_bytes() })
    }

    #[test]
    fn cache_control_is_parsed() {
        let d =
            parse_cache_control("Public, max-age=60, S-MaxAge=\"120\", no-cache=\"set-cookie\"");
        assert!(d.public && d.no_cache && !d.private && !d.no_store);
        assert_eq!((d.max_age, d.s_maxage), (Some(60), Some(120)));
        assert_eq!(parse_cache_control("max-age=abc").max_age, Some(0));
        assert_eq!(
            parse_cache_control("max-age=99999999999999999999999").max_age,
            Some(u64::MAX)
        );
        assert_eq!(parse_cache_control("max-age=5, max-age=9").max_age, Some(5));
        assert_eq!(parse_cache_control(""), Directives::default());
    }

    #[test]
    fn freshness_comes_from_s_maxage_then_max_age_then_expires() {
        let c = cfg();
        let p = |status, headers: &[(String, Vec<u8>)]| policy(&c, status, headers, 1_000_000_000);
        let ttl =
            |status, headers: &[(String, Vec<u8>)]| p(status, headers).map(|p| p.ttl.as_secs());
        assert_eq!(
            ttl(200, &[h("Cache-Control", "public, max-age=60")]),
            Some(60)
        );
        assert_eq!(
            ttl(200, &[h("Cache-Control", "max-age=60, s-maxage=5")]),
            Some(5)
        );
        assert_eq!(ttl(200, &[]), None);
        assert_eq!(ttl(200, &[h("Cache-Control", "public")]), None);
        // `Expires` less `Date`.
        assert_eq!(
            ttl(
                200,
                &[
                    h("Date", "Sun, 06 Nov 1994 08:49:37 GMT"),
                    h("Expires", "Sun, 06 Nov 1994 08:50:37 GMT"),
                ]
            ),
            Some(60)
        );
        assert_eq!(ttl(200, &[h("Expires", "garbage")]), None);
        assert_eq!(
            ttl(200, &[h("Expires", "Sun, 06 Nov 1994 08:50:37 GMT")]),
            None
        );
        // Lifetimes are capped.
        assert_eq!(
            ttl(200, &[h("Cache-Control", "max-age=99999999")]),
            Some(c.max_ttl)
        );
        let default_ttl = CacheConfig {
            default_ttl: 10,
            ..cfg()
        };
        assert_eq!(
            policy(&default_ttl, 200, &[], 0).map(|p| p.ttl.as_secs()),
            Some(10)
        );
    }

    #[test]
    fn what_must_not_be_shared_is_not_stored() {
        let c = cfg();
        let max60 = h("Cache-Control", "max-age=60");
        let with = |extra: (String, Vec<u8>)| policy(&c, 200, &[max60.clone(), extra], 0);
        assert!(with(h("X-Other", "1")).is_some());
        assert!(with(h("Set-Cookie", "a=b")).is_none());
        assert!(with(h("Vary", "*")).is_none());
        assert!(with(h("Cache-Control", "private")).is_none());
        assert!(with(h("Cache-Control", "no-store")).is_none());
        assert!(with(h("Cache-Control", "no-cache")).is_none());
        assert!(policy(&c, 206, std::slice::from_ref(&max60), 0).is_none());
        assert!(policy(&c, 500, std::slice::from_ref(&max60), 0).is_none());
        assert!(policy(&c, 404, std::slice::from_ref(&max60), 0).is_some());
        let strict = CacheConfig {
            public_only: true,
            ..cfg()
        };
        assert!(policy(&strict, 200, std::slice::from_ref(&max60), 0).is_none());
        assert!(policy(&strict, 200, &[h("Cache-Control", "public, max-age=60")], 0).is_some());
        assert!(policy(&strict, 200, &[h("Cache-Control", "s-maxage=60")], 0).is_some());
    }

    #[test]
    fn vary_names_are_collected() {
        let p = policy(
            &cfg(),
            200,
            &[
                h("Cache-Control", "max-age=60"),
                h("Vary", "Accept-Encoding, Accept-Language"),
                h("Vary", "accept-encoding"),
            ],
            0,
        )
        .unwrap();
        assert_eq!(p.vary, vec!["accept-encoding", "accept-language"]);
    }

    #[test]
    fn a_stored_response_is_served_until_it_goes_stale() {
        let cache = ResponseCache::new(&cfg());
        let t0 = Instant::now();
        let headers = [
            h("Content-Type", "text/html"),
            h("Cache-Control", "public, max-age=60"),
            h("Content-Length", "5"),
        ];
        let get = parts("GET", "/page?x=1", &[("host", "Example.com")]);
        assert!(fill(&cache, &get, &headers, "hello", t0));
        let Begin::Answer(r) = cache.begin_at(&get, peer(), false, t0 + Duration::from_secs(10))
        else {
            panic!("expected a hit");
        };
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["content-length"], "5");
        assert_eq!(r.headers()["age"], "10");
        assert_eq!(r.headers()["x-cache"], "HIT");
        assert_eq!(r.headers()["content-type"], "text/html");
        assert_eq!(body_of(r), Bytes::from_static(b"hello"));
        // Another query, another scheme, and another host miss.
        let other = parts("GET", "/page?x=2", &[("host", "example.com")]);
        assert!(matches!(
            cache.begin_at(&other, peer(), false, t0),
            Begin::Miss(_)
        ));
        assert!(matches!(
            cache.begin_at(&get, peer(), true, t0),
            Begin::Miss(_)
        ));
        // The host is case-insensitive.
        let lower = parts("GET", "/page?x=1", &[("host", "example.com")]);
        assert!(matches!(
            cache.begin_at(&lower, peer(), false, t0),
            Begin::Answer(_)
        ));
        // Stale after its lifetime: a miss, and its bytes are released.
        assert!(matches!(
            cache.begin_at(&get, peer(), false, t0 + Duration::from_secs(61)),
            Begin::Miss(_)
        ));
        assert_eq!(cache.used(), 0);
    }

    #[test]
    fn a_head_is_answered_without_a_body_and_never_stored() {
        let cache = ResponseCache::new(&cfg());
        let t0 = Instant::now();
        let headers = [h("Cache-Control", "max-age=60")];
        let head = parts("HEAD", "/p", &[]);
        assert!(matches!(
            cache.begin_at(&head, peer(), false, t0),
            Begin::Bypass
        ));
        assert!(fill(&cache, &parts("GET", "/p", &[]), &headers, "body", t0));
        let Begin::Answer(r) = cache.begin_at(&head, peer(), false, t0) else {
            panic!("expected a hit");
        };
        assert_eq!(r.headers()["content-length"], "4");
        assert!(body_of(r).is_empty());
    }

    #[test]
    fn some_requests_never_touch_the_cache() {
        let cache = ResponseCache::new(&cfg());
        let t0 = Instant::now();
        let headers = [h("Cache-Control", "max-age=60")];
        assert!(fill(&cache, &parts("GET", "/p", &[]), &headers, "x", t0));
        let bypassed = |p: http::request::Parts| {
            matches!(cache.begin_at(&p, peer(), false, t0), Begin::Bypass)
        };
        assert!(bypassed(parts("POST", "/p", &[])));
        assert!(bypassed(parts(
            "GET",
            "/p",
            &[("authorization", "Basic eDp5")]
        )));
        assert!(bypassed(parts("GET", "/p", &[("range", "bytes=0-1")])));
        assert!(bypassed(parts("GET", "/p", &[("content-length", "3")])));
        assert!(bypassed(parts(
            "GET",
            "/p",
            &[("cookie", "theme=dark; PHPSESSID=abc")]
        )));
        // Other cookies do not matter (Vary says when they do).
        assert!(!bypassed(parts("GET", "/p", &[("cookie", "theme=dark")])));
        let off = ResponseCache::new(&CacheConfig { budget: 0, ..cfg() });
        assert!(!off.enabled());
        assert!(matches!(
            off.begin_at(&parts("GET", "/p", &[]), peer(), false, t0),
            Begin::Bypass
        ));
    }

    #[test]
    fn variants_are_kept_by_the_request_headers_vary_names() {
        let cache = ResponseCache::new(&cfg());
        let t0 = Instant::now();
        let headers = [
            h("Cache-Control", "max-age=60"),
            h("Vary", "Accept-Language"),
        ];
        let en = parts("GET", "/p", &[("accept-language", "en")]);
        let de = parts("GET", "/p", &[("accept-language", "de")]);
        assert!(fill(&cache, &en, &headers, "english", t0));
        assert!(matches!(
            cache.begin_at(&de, peer(), false, t0),
            Begin::Miss(_)
        ));
        assert!(fill(&cache, &de, &headers, "deutsch", t0));
        for (p, want) in [(&en, "english"), (&de, "deutsch")] {
            let Begin::Answer(r) = cache.begin_at(p, peer(), false, t0) else {
                panic!("expected a hit");
            };
            assert_eq!(body_of(r), Bytes::from(want));
        }
        // No such header is a third variant.
        assert!(matches!(
            cache.begin_at(&parts("GET", "/p", &[]), peer(), false, t0),
            Begin::Miss(_)
        ));
    }

    #[test]
    fn a_page_made_for_a_cookie_reaches_no_one_else() {
        let cache = ResponseCache::new(&cfg());
        let t0 = Instant::now();
        let max_age = [h("Cache-Control", "max-age=60")];
        let alice = parts("GET", "/account", &[("cookie", "app_session=alice")]);
        let bob = parts("GET", "/account", &[("cookie", "app_session=bob")]);
        let nobody = parts("GET", "/account", &[]);
        // `max-age` alone, for a request with a cookie: not stored.
        assert!(!fill(&cache, &alice, &max_age, "alice's page", t0));
        assert!(matches!(
            cache.begin_at(&bob, peer(), false, t0),
            Begin::Miss(_)
        ));
        // Stored for a request without cookies, it answers only those.
        assert!(fill(&cache, &nobody, &max_age, "anonymous page", t0));
        assert!(matches!(
            cache.begin_at(&bob, peer(), false, t0),
            Begin::Miss(_)
        ));
        let Begin::Answer(r) = cache.begin_at(&nobody, peer(), false, t0) else {
            panic!("expected a hit");
        };
        assert_eq!(body_of(r), Bytes::from("anonymous page"));
        // An empty `Cookie` header is no cookie.
        let empty = parts("GET", "/account", &[("cookie", " ")]);
        assert!(matches!(
            cache.begin_at(&empty, peer(), false, t0),
            Begin::Answer(_)
        ));
    }

    #[test]
    fn a_page_for_everyone_answers_requests_with_cookies() {
        let t0 = Instant::now();
        let theme = parts("GET", "/news", &[("cookie", "theme=dark")]);
        let other = parts("GET", "/news", &[("cookie", "app_session=bob")]);
        for marked in ["public, max-age=60", "s-maxage=60"] {
            let cache = ResponseCache::new(&cfg());
            assert!(fill(
                &cache,
                &theme,
                &[h("Cache-Control", marked)],
                "news",
                t0
            ));
            let Begin::Answer(r) = cache.begin_at(&other, peer(), false, t0) else {
                panic!("expected a hit for {marked}");
            };
            assert_eq!(body_of(r), Bytes::from("news"));
        }
        // `Vary: Cookie` keys the page by the cookie itself.
        let cache = ResponseCache::new(&cfg());
        let by_cookie = [h("Cache-Control", "max-age=60"), h("Vary", "Cookie")];
        assert!(fill(&cache, &theme, &by_cookie, "dark news", t0));
        assert!(matches!(
            cache.begin_at(&other, peer(), false, t0),
            Begin::Miss(_)
        ));
        assert!(matches!(
            cache.begin_at(&theme, peer(), false, t0),
            Begin::Answer(_)
        ));
    }

    #[test]
    fn conditional_requests_get_304() {
        let cache = ResponseCache::new(&cfg());
        let t0 = Instant::now();
        let headers = [
            h("Cache-Control", "max-age=60"),
            h("ETag", "\"v1\""),
            h("Last-Modified", "Sun, 06 Nov 1994 08:49:37 GMT"),
            h("Content-Type", "text/plain"),
        ];
        assert!(fill(&cache, &parts("GET", "/p", &[]), &headers, "x", t0));
        let status = |extra: &[(&str, &str)]| {
            let p = parts("GET", "/p", extra);
            let Begin::Answer(r) = cache.begin_at(&p, peer(), false, t0) else {
                panic!("expected a hit");
            };
            r
        };
        let r = status(&[("if-none-match", "\"v1\"")]);
        assert_eq!(r.status(), 304);
        assert_eq!(r.headers()["etag"], "\"v1\"");
        assert!(!r.headers().contains_key("content-type"));
        assert!(body_of(r).is_empty());
        assert_eq!(status(&[("if-none-match", "\"v2\"")]).status(), 200);
        assert_eq!(status(&[("if-none-match", "*")]).status(), 304);
        assert_eq!(
            status(&[("if-modified-since", "Sun, 06 Nov 1994 08:49:37 GMT")]).status(),
            304
        );
        assert_eq!(
            status(&[("if-modified-since", "Sat, 05 Nov 1994 08:49:37 GMT")]).status(),
            200
        );
        // `If-None-Match` decides when both are sent.
        assert_eq!(
            status(&[
                ("if-none-match", "\"v2\""),
                ("if-modified-since", "Sun, 06 Nov 1994 08:49:37 GMT"),
            ])
            .status(),
            200
        );
    }

    #[test]
    fn the_budget_drops_the_least_recently_used_target() {
        let entry_bytes = 1000;
        let cache = ResponseCache::with_shards(
            &CacheConfig {
                budget: 3000,
                ..cfg()
            },
            1,
        );
        let t0 = Instant::now();
        let headers = [h("Cache-Control", "max-age=60")];
        let body: &'static str = Box::leak("x".repeat(entry_bytes - 400).into_boxed_str());
        for path in ["/a", "/b"] {
            assert!(fill(&cache, &parts("GET", path, &[]), &headers, body, t0));
        }
        // `/a` is used again, so `/b` is the oldest.
        assert!(matches!(
            cache.begin_at(&parts("GET", "/a", &[]), peer(), false, t0),
            Begin::Answer(_)
        ));
        for path in ["/c", "/d"] {
            assert!(fill(&cache, &parts("GET", path, &[]), &headers, body, t0));
        }
        let hit = |path: &str| {
            matches!(
                cache.begin_at(&parts("GET", path, &[]), peer(), false, t0),
                Begin::Answer(_)
            )
        };
        assert!(cache.used() <= 3000);
        assert!(hit("/a") && hit("/d"));
        assert!(!hit("/b"));
        // A body over the entry limit is not stored at all.
        let big = parts("GET", "/big", &[]);
        let Begin::Miss(ticket) = cache.begin_at(&big, peer(), false, t0) else {
            panic!("expected a miss");
        };
        let policy = ticket.policy(200, &headers).unwrap();
        ticket.store(
            &policy,
            StatusCode::OK,
            &HeaderMap::new(),
            Bytes::from(vec![0; 5000]),
        );
        assert!(!hit("/big"));
    }

    #[test]
    fn purge_is_refused_unless_an_address_is_given() {
        let cache = ResponseCache::new(&cfg());
        let local = SocketAddr::from(([127, 0, 0, 1], 1));
        let p = parts("PURGE", "/docs/a", &[]);
        let Begin::Answer(r) = cache.begin_at(&p, local, false, Instant::now()) else {
            panic!("a PURGE is answered");
        };
        assert_eq!(
            r.status(),
            StatusCode::FORBIDDEN,
            "loopback is no permission"
        );
    }

    #[test]
    fn networks_are_matched_by_their_leading_bits() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let c = Cidr::parse("10.1.0.0/16").unwrap();
        assert!(c.contains(ip("10.1.200.3")));
        assert!(c.contains(ip("::ffff:10.1.0.9")), "IPv4 on an IPv6 socket");
        assert!(!c.contains(ip("10.2.0.1")));
        assert!(!c.contains(ip("::1")));
        assert!(Cidr::parse("192.0.2.7").unwrap().contains(ip("192.0.2.7")));
        assert!(!Cidr::parse("192.0.2.7").unwrap().contains(ip("192.0.2.8")));
        assert!(Cidr::parse("0.0.0.0/0")
            .unwrap()
            .contains(ip("203.0.113.1")));
        let v6 = Cidr::parse("fd00::/8").unwrap();
        assert!(v6.contains(ip("fd12::1")) && !v6.contains(ip("fe80::1")));
        assert!(Cidr::parse("::1").unwrap().contains(ip("::1")));
        for bad in ["", "10.0.0.0/33", "::/129", "x", "10.0.0.0/", "10.0.0.0/-1"] {
            assert!(Cidr::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn purge_is_for_the_networks_given() {
        let cache = ResponseCache::new(&CacheConfig {
            purge_from: vec![Cidr::parse("127.0.0.0/8").unwrap()],
            ..cfg()
        });
        let t0 = Instant::now();
        let headers = [h("Cache-Control", "max-age=60")];
        for path in ["/docs/a", "/docs/b", "/other"] {
            assert!(fill(&cache, &parts("GET", path, &[]), &headers, "x", t0));
        }
        let local = SocketAddr::from(([127, 0, 0, 1], 1));
        let purge = |path: &str, extra: &[(&str, &str)], from: SocketAddr| {
            let p = parts("PURGE", path, extra);
            let Begin::Answer(r) = cache.begin_at(&p, from, false, t0) else {
                panic!("a PURGE is answered");
            };
            r.status().as_u16()
        };
        assert_eq!(purge("/docs/a", &[], peer()), 403);
        assert_eq!(purge("/docs/a", &[], local), 200);
        assert_eq!(purge("/docs/a", &[], local), 404);
        assert_eq!(purge("/docs", &[("x-purge-prefix", "1")], local), 200);
        let hit = |path: &str| {
            matches!(
                cache.begin_at(&parts("GET", path, &[]), peer(), false, t0),
                Begin::Answer(_)
            )
        };
        assert!(!hit("/docs/b"));
        assert!(hit("/other"));
        cache.clear();
        assert!(!hit("/other"));
        assert_eq!(cache.used(), 0);
    }

    #[test]
    fn options_are_read() {
        let mut c = CacheConfig::default();
        let mut vals = vec!["2M", "512K", "30", "5", "SESS", "SESS", "::1"].into_iter();
        let mut value = || vals.next().map(str::to_string).ok_or_else(String::new);
        for name in [
            "--response-cache",
            "--cache-max-entry",
            "--cache-max-ttl",
            "--cache-default-ttl",
            "--cache-skip-cookie",
            "--cache-skip-cookie",
            "--cache-purge-from",
        ] {
            assert_eq!(c.option(name, &mut value), Ok(true));
        }
        assert_eq!(c.option("--cache-public-only", &mut value), Ok(true));
        assert_eq!(c.option("--nope", &mut value), Ok(false));
        assert_eq!(c.budget, 2 << 20);
        assert_eq!(c.max_entry, 512 << 10);
        assert_eq!((c.max_ttl, c.default_ttl), (30, 5));
        assert!(c.public_only);
        assert_eq!(c.skip_cookies, vec!["PHPSESSID", "SESS"]);
        assert_eq!(c.purge_from, vec![Cidr::parse("::1").unwrap()]);
        assert!(c
            .option("--cache-purge-from", &mut || Ok("10.0.0.0/40".into()))
            .is_err());
        assert!(c.option("--cache-max-ttl", &mut || Ok("x".into())).is_err());
    }

    #[test]
    fn a_host_with_url_syntax_is_refused() {
        let host = |h: &str| {
            let (parts, ()) = http::Request::builder()
                .uri("/")
                .header("host", h)
                .body(())
                .unwrap()
                .into_parts();
            valid_host(&parts)
        };
        for good in ["a", "a.example:8080", "[::1]:80", "127.0.0.1", "a_b"] {
            assert!(host(good), "{good}");
        }
        for bad in [
            "a/../b", "a@b", "a?x", "a#x", "a\\b", "a b", "a'", "a\"b", "a<b",
        ] {
            assert!(!host(bad), "{bad}");
        }
    }

    #[test]
    fn non_ascii_or_mismatched_host_cannot_poison_cache() {
        // LOSSYSTR-001: absolute-form URI with non-ASCII obs-text Host must
        // neither fall back to URI authority in cache_key nor be cacheable.
        let cache = ResponseCache::new(&cfg());
        let t0 = Instant::now();
        let headers = [h("Cache-Control", "public, max-age=60")];
        let victim = parts("GET", "/page", &[("host", "victim.example")]);
        assert!(fill(&cache, &victim, &headers, "clean", t0));

        let mut req = http::Request::builder()
            .method("GET")
            .uri("http://victim.example/page")
            .body(())
            .unwrap();
        req.headers_mut().insert(
            header::HOST,
            HeaderValue::from_bytes(b"attacker\x80.example").unwrap(),
        );
        let (poison, ()) = req.into_parts();
        assert!(!valid_host(&poison));
        assert_ne!(cache_key(&poison, false), cache_key(&victim, false));
        assert!(matches!(
            cache.begin_at(&poison, peer(), false, t0),
            Begin::Bypass
        ));

        // Mismatched ASCII Host vs absolute-form URI authority also bypasses.
        let mismatch = parts(
            "GET",
            "http://victim.example/page",
            &[("host", "attacker.example")],
        );
        assert!(!valid_host(&mismatch));
        assert!(matches!(
            cache.begin_at(&mismatch, peer(), false, t0),
            Begin::Bypass
        ));

        // Matching absolute-form Host is valid and hits the same key.
        let matching = parts(
            "GET",
            "http://victim.example/page",
            &[("host", "VICTIM.EXAMPLE")],
        );
        assert!(valid_host(&matching));
        assert_eq!(cache_key(&matching, false), cache_key(&victim, false));
        assert!(matches!(
            cache.begin_at(&matching, peer(), false, t0),
            Begin::Answer(_)
        ));

        // Duplicate Host headers are invalid and bypass cache.
        let mut dup_req = http::Request::builder()
            .method("GET")
            .uri("/page")
            .body(())
            .unwrap();
        dup_req
            .headers_mut()
            .append(header::HOST, HeaderValue::from_static("victim.example"));
        dup_req
            .headers_mut()
            .append(header::HOST, HeaderValue::from_static("attacker.example"));
        let (dup, ()) = dup_req.into_parts();
        assert!(!valid_host(&dup));
        assert!(matches!(
            cache.begin_at(&dup, peer(), false, t0),
            Begin::Bypass
        ));
    }
}
