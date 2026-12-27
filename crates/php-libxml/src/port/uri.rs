// Derived from libxml2 2.9.14 uri.c. Similarity metric to original: 41%
//   Copyright (C) 1998-2012 Daniel Veillard. All Rights Reserved. Author: Daniel Veillard <daniel@veillard.com>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! libxml2's URI module in safe Rust: the RFC 3986 parser
//! (`xmlParseURI`, `xmlParseURIReference`, `xmlParseURIRaw`),
//! `xmlSaveUri`, `xmlNormalizeURIPath`, the escaping helpers
//! (`xmlURIEscapeStr`, `xmlURIUnescapeString`), reference resolution
//! (`xmlBuildURI`) and the path helpers (`xmlCanonicPath`,
//! `xmlPathToURI`, as built for a non-Windows target).
//!
//! libxml2 works on NUL-terminated strings, so every function here reads
//! its input up to the first NUL byte, and a `%00` decoded inside a
//! component ends that component, as it does for every C reader of the
//! result. The C code's quirks are kept, because PHP shows their results:
//! an empty query, fragment or user part is decoded from the whole rest of
//! the string (`xmlURIUnescapeString` with a length of 0 reads to the end),
//! and output past libxml2's
//! `MAX_URI_LENGTH` buffer limit fails as the C reallocation does.

/// `MAX_URI_LENGTH`: the output buffer may not grow past this.
const MAX_URI_LENGTH: usize = 1024 * 1024;

/// `xmlURI`: the parsed components of a URI. `None` is a NULL field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Uri {
    /// The URI scheme.
    pub scheme: Option<Vec<u8>>,
    /// The opaque part.
    pub opaque: Option<Vec<u8>>,
    /// The authority part.
    pub authority: Option<Vec<u8>>,
    /// The server part.
    pub server: Option<Vec<u8>>,
    /// The user part.
    pub user: Option<Vec<u8>>,
    /// The port number; -1 marks an empty authority (`scheme:///path`).
    pub port: i32,
    /// The path.
    pub path: Option<Vec<u8>>,
    /// The query, unescaped unless `cleanup & 2`.
    pub query: Option<Vec<u8>>,
    /// The fragment identifier.
    pub fragment: Option<Vec<u8>>,
    /// Parsing flags: 1 accepts RFC 2396 "unwise" characters in the query
    /// and fragment, 2 keeps components escaped (`xmlParseURIRaw`).
    pub cleanup: i32,
    /// The query exactly as written.
    pub query_raw: Option<Vec<u8>>,
}

impl Uri {
    /// `xmlCleanURI`: drops every string component; `port` and `cleanup`
    /// stay.
    fn clean(&mut self) {
        self.scheme = None;
        self.server = None;
        self.user = None;
        self.path = None;
        self.fragment = None;
        self.opaque = None;
        self.authority = None;
        self.query = None;
        self.query_raw = None;
    }
}

/// The C string `s` points at: its bytes up to the first NUL.
fn cstr(s: &[u8]) -> &[u8] {
    match s.iter().position(|&b| b == 0) {
        Some(n) => &s[..n],
        None => s,
    }
}

/// `s[i]`, with the C string's terminating NUL at and past its end.
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

// RFC 2396 classes, kept for the output side (`xmlSaveUri`, escaping).

/// `IS_MARK`.
fn is_mark(c: u8) -> bool {
    matches!(
        c,
        b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
    )
}

/// `IS_UNWISE`.
fn is_unwise(c: u8) -> bool {
    matches!(c, b'{' | b'}' | b'|' | b'\\' | b'^' | b'[' | b']' | b'`')
}

/// `IS_RESERVED`.
fn is_reserved(c: u8) -> bool {
    matches!(
        c,
        b';' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b',' | b'[' | b']'
    )
}

/// `IS_UNRESERVED`.
fn is_unreserved(c: u8) -> bool {
    c.is_ascii_alphanumeric() || is_mark(c)
}

// RFC 3986 classes, for the parser.

/// `ISA_SUB_DELIM`.
fn isa_sub_delim(c: u8) -> bool {
    matches!(
        c,
        b'!' | b'$' | b'&' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'=' | b'\''
    )
}

/// `ISA_UNRESERVED`.
fn isa_unreserved(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_' | b'~')
}

/// `ISA_PCT_ENCODED`.
fn isa_pct_encoded(s: &[u8], i: usize) -> bool {
    at(s, i) == b'%' && at(s, i + 1).is_ascii_hexdigit() && at(s, i + 2).is_ascii_hexdigit()
}

/// `ISA_PCHAR`.
fn isa_pchar(s: &[u8], i: usize) -> bool {
    let c = at(s, i);
    isa_unreserved(c) || isa_pct_encoded(s, i) || isa_sub_delim(c) || c == b':' || c == b'@'
}

/// `NEXT`: steps over one character or one `%XX` escape.
fn next(s: &[u8], i: usize) -> usize {
    if at(s, i) == b'%' {
        i + 3
    } else {
        i + 1
    }
}

/// The value of a hex digit.
fn hex_value(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => 0,
    }
}

/// `xmlURIUnescapeString(rest, len, NULL)` read back as a C string.
/// A `len` of 0 means the whole of `rest`.
fn unescape_raw(rest: &[u8], len: usize) -> Vec<u8> {
    let mut len = if len == 0 {
        rest.len()
    } else {
        len.min(rest.len())
    };
    let mut out = Vec::with_capacity(len);
    let mut i = 0;
    while len > 0 {
        if len > 2
            && rest[i] == b'%'
            && rest[i + 1].is_ascii_hexdigit()
            && rest[i + 2].is_ascii_hexdigit()
        {
            out.push(hex_value(rest[i + 1]) * 16 + hex_value(rest[i + 2]));
            i += 3;
            len -= 3;
        } else {
            out.push(rest[i]);
            i += 1;
            len -= 1;
        }
    }
    if let Some(n) = out.iter().position(|&b| b == 0) {
        out.truncate(n);
    }
    out
}

/// `xmlURIUnescapeString(str, len, NULL)`: decodes `%XX` escapes. A `len`
/// of 0 or less reads the whole string.
#[must_use]
pub fn uri_unescape_string(s: &[u8], len: i32) -> Vec<u8> {
    unescape_raw(cstr(s), usize::try_from(len).unwrap_or(0))
}

/// A component `s[start..end]`: kept as written under `cleanup & 2`,
/// unescaped otherwise (an empty one then decodes the rest of `s`).
fn component(uri: &Uri, s: &[u8], start: usize, end: usize) -> Vec<u8> {
    if uri.cleanup & 2 != 0 {
        s[start..end].to_vec()
    } else {
        unescape_raw(&s[start..], end - start)
    }
}

/// `xmlParse3986Scheme`: `ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )`.
fn parse_scheme(uri: &mut Uri, s: &[u8], pos: &mut usize) -> i32 {
    let mut cur = *pos;
    if !at(s, cur).is_ascii_alphabetic() {
        return 2;
    }
    cur += 1;
    while at(s, cur).is_ascii_alphanumeric() || matches!(at(s, cur), b'+' | b'-' | b'.') {
        cur += 1;
    }
    uri.scheme = Some(s[*pos..cur].to_vec());
    *pos = cur;
    0
}

/// `xmlParse3986Fragment`: `*( pchar / "/" / "?" )`, plus `[` and `]`.
fn parse_fragment(uri: &mut Uri, s: &[u8], pos: &mut usize) -> i32 {
    let mut cur = *pos;
    while isa_pchar(s, cur)
        || matches!(at(s, cur), b'/' | b'?' | b'[' | b']')
        || (uri.cleanup & 1 != 0 && is_unwise(at(s, cur)))
    {
        cur = next(s, cur);
    }
    uri.fragment = Some(component(uri, s, *pos, cur));
    *pos = cur;
    0
}

/// `xmlParse3986Query`: `*( pchar / "/" / "?" )`.
fn parse_query(uri: &mut Uri, s: &[u8], pos: &mut usize) -> i32 {
    let mut cur = *pos;
    while isa_pchar(s, cur)
        || matches!(at(s, cur), b'/' | b'?')
        || (uri.cleanup & 1 != 0 && is_unwise(at(s, cur)))
    {
        cur = next(s, cur);
    }
    uri.query = Some(component(uri, s, *pos, cur));
    uri.query_raw = Some(s[*pos..cur].to_vec());
    *pos = cur;
    0
}

/// `xmlParse3986Port`: `*DIGIT`, at most `INT_MAX`.
fn parse_port(uri: &mut Uri, s: &[u8], pos: &mut usize) -> i32 {
    let mut cur = *pos;
    if !at(s, cur).is_ascii_digit() {
        return 1;
    }
    let mut port: i32 = 0;
    while at(s, cur).is_ascii_digit() {
        let digit = i32::from(at(s, cur) - b'0');
        if port > i32::MAX / 10 {
            return 1;
        }
        port *= 10;
        if port > i32::MAX - digit {
            return 1;
        }
        port += digit;
        cur += 1;
    }
    uri.port = port;
    *pos = cur;
    0
}

/// `xmlParse3986Userinfo`: `*( unreserved / pct-encoded / sub-delims /
/// ":" )` followed by `@`.
fn parse_userinfo(uri: &mut Uri, s: &[u8], pos: &mut usize) -> i32 {
    let mut cur = *pos;
    while isa_unreserved(at(s, cur))
        || isa_pct_encoded(s, cur)
        || isa_sub_delim(at(s, cur))
        || at(s, cur) == b':'
    {
        cur = next(s, cur);
    }
    if at(s, cur) != b'@' {
        return 1;
    }
    uri.user = Some(component(uri, s, *pos, cur));
    *pos = cur;
    0
}

/// `xmlParse3986Host`: an IP literal in brackets, or a reg-name, which
/// may be empty.
fn parse_host(uri: &mut Uri, s: &[u8], pos: &mut usize) -> i32 {
    let host = *pos;
    let mut cur = host;
    if at(s, cur) == b'[' {
        cur += 1;
        while at(s, cur) != b']' && at(s, cur) != 0 {
            cur += 1;
        }
        if at(s, cur) != b']' {
            return 1;
        }
        cur += 1;
    } else {
        // C tries an IPv4 address first, but its parser does not step over
        // the second dot, so the attempt always fails and the reg-name
        // below reads the same characters.
        while isa_unreserved(at(s, cur)) || isa_pct_encoded(s, cur) || isa_sub_delim(at(s, cur)) {
            cur = next(s, cur);
        }
    }
    uri.authority = None;
    uri.server = if cur == host {
        None
    } else {
        Some(component(uri, s, host, cur))
    };
    *pos = cur;
    0
}

/// `xmlParse3986Authority`: `[ userinfo "@" ] host [ ":" port ]`.
fn parse_authority(uri: &mut Uri, s: &[u8], pos: &mut usize) -> i32 {
    let mut cur = *pos;
    if parse_userinfo(uri, s, &mut cur) != 0 || at(s, cur) != b'@' {
        cur = *pos;
    } else {
        cur += 1;
    }
    let ret = parse_host(uri, s, &mut cur);
    if ret != 0 {
        return ret;
    }
    if at(s, cur) == b':' {
        cur += 1;
        let ret = parse_port(uri, s, &mut cur);
        if ret != 0 {
            return ret;
        }
    }
    *pos = cur;
    0
}

/// `xmlParse3986Segment`: `*pchar` up to `forbid`; an empty segment is an
/// error unless `empty`.
fn parse_segment(s: &[u8], pos: &mut usize, forbid: u8, empty: bool) -> i32 {
    let mut cur = *pos;
    if !isa_pchar(s, cur) {
        return i32::from(!empty);
    }
    while isa_pchar(s, cur) && at(s, cur) != forbid {
        cur = next(s, cur);
    }
    *pos = cur;
    0
}

/// Stores `s[start..end]` as the path, or no path when it is empty.
fn set_path(uri: &mut Uri, s: &[u8], start: usize, end: usize) {
    uri.path = if end == start {
        None
    } else {
        Some(component(uri, s, start, end))
    };
}

/// The `*( "/" segment )` tail shared by the path productions.
fn parse_slash_segments(s: &[u8], cur: &mut usize) -> i32 {
    while at(s, *cur) == b'/' {
        *cur += 1;
        let ret = parse_segment(s, cur, 0, true);
        if ret != 0 {
            return ret;
        }
    }
    0
}

/// `xmlParse3986PathAbEmpty`: `*( "/" segment )`.
fn parse_path_ab_empty(uri: &mut Uri, s: &[u8], pos: &mut usize) -> i32 {
    let mut cur = *pos;
    let ret = parse_slash_segments(s, &mut cur);
    if ret != 0 {
        return ret;
    }
    set_path(uri, s, *pos, cur);
    *pos = cur;
    0
}

/// `xmlParse3986PathAbsolute`: `"/" [ segment-nz *( "/" segment ) ]`.
fn parse_path_absolute(uri: &mut Uri, s: &[u8], pos: &mut usize) -> i32 {
    let mut cur = *pos;
    if at(s, cur) != b'/' {
        return 1;
    }
    cur += 1;
    if parse_segment(s, &mut cur, 0, false) == 0 {
        let ret = parse_slash_segments(s, &mut cur);
        if ret != 0 {
            return ret;
        }
    }
    set_path(uri, s, *pos, cur);
    *pos = cur;
    0
}

/// `xmlParse3986PathRootless` (`forbid` 0) and `xmlParse3986PathNoScheme`
/// (`forbid` `:`): `segment-nz *( "/" segment )`.
fn parse_path_rootless(uri: &mut Uri, s: &[u8], pos: &mut usize, forbid: u8) -> i32 {
    let mut cur = *pos;
    let ret = parse_segment(s, &mut cur, forbid, false);
    if ret != 0 {
        return ret;
    }
    let ret = parse_slash_segments(s, &mut cur);
    if ret != 0 {
        return ret;
    }
    set_path(uri, s, *pos, cur);
    *pos = cur;
    0
}

/// `xmlParse3986HierPart`.
fn parse_hier_part(uri: &mut Uri, s: &[u8], pos: &mut usize) -> i32 {
    let mut cur = *pos;
    if at(s, cur) == b'/' && at(s, cur + 1) == b'/' {
        cur += 2;
        let ret = parse_authority(uri, s, &mut cur);
        if ret != 0 {
            return ret;
        }
        if uri.server.is_none() {
            uri.port = -1;
        }
        let ret = parse_path_ab_empty(uri, s, &mut cur);
        if ret != 0 {
            return ret;
        }
        *pos = cur;
        return 0;
    }
    let ret = if at(s, cur) == b'/' {
        parse_path_absolute(uri, s, &mut cur)
    } else if isa_pchar(s, cur) {
        parse_path_rootless(uri, s, &mut cur, 0)
    } else {
        uri.path = None;
        0
    };
    if ret != 0 {
        return ret;
    }
    *pos = cur;
    0
}

/// The `[ "?" query ] [ "#" fragment ]` end shared by both forms, and the
/// check that nothing follows.
fn parse_query_fragment_end(uri: &mut Uri, s: &[u8], mut cur: usize) -> i32 {
    if at(s, cur) == b'?' {
        cur += 1;
        let ret = parse_query(uri, s, &mut cur);
        if ret != 0 {
            return ret;
        }
    }
    if at(s, cur) == b'#' {
        cur += 1;
        let ret = parse_fragment(uri, s, &mut cur);
        if ret != 0 {
            return ret;
        }
    }
    if at(s, cur) != 0 {
        uri.clean();
        return 1;
    }
    0
}

/// `xmlParse3986RelativeRef`.
fn parse_relative_ref(uri: &mut Uri, s: &[u8]) -> i32 {
    let mut cur = 0;
    let ret = if at(s, 0) == b'/' && at(s, 1) == b'/' {
        cur = 2;
        let ret = parse_authority(uri, s, &mut cur);
        if ret == 0 {
            parse_path_ab_empty(uri, s, &mut cur)
        } else {
            ret
        }
    } else if at(s, 0) == b'/' {
        parse_path_absolute(uri, s, &mut cur)
    } else if isa_pchar(s, 0) {
        parse_path_rootless(uri, s, &mut cur, b':')
    } else {
        uri.path = None;
        0
    };
    if ret != 0 {
        return ret;
    }
    parse_query_fragment_end(uri, s, cur)
}

/// `xmlParse3986URI`: `scheme ":" hier-part [ "?" query ] [ "#" fragment ]`.
fn parse_3986_uri(uri: &mut Uri, s: &[u8]) -> i32 {
    let mut cur = 0;
    let ret = parse_scheme(uri, s, &mut cur);
    if ret != 0 {
        return ret;
    }
    if at(s, cur) != b':' {
        return 1;
    }
    cur += 1;
    let ret = parse_hier_part(uri, s, &mut cur);
    if ret != 0 {
        return ret;
    }
    parse_query_fragment_end(uri, s, cur)
}

/// `xmlParseURIReference`: fills `uri` from `s`, an absolute URI or a
/// relative reference. Returns 0, or the error code with `uri`'s string
/// components cleared.
pub fn parse_uri_reference(uri: &mut Uri, s: &[u8]) -> i32 {
    let s = cstr(s);
    uri.clean();
    if parse_3986_uri(uri, s) != 0 {
        uri.clean();
        let ret = parse_relative_ref(uri, s);
        if ret != 0 {
            uri.clean();
            return ret;
        }
    }
    0
}

/// `xmlParseURI`: `None` when `s` is not a URI reference.
#[must_use]
pub fn parse_uri(s: &[u8]) -> Option<Uri> {
    parse_uri_raw(s, false)
}

/// `xmlParseURIRaw`: with `raw`, components are kept escaped.
#[must_use]
pub fn parse_uri_raw(s: &[u8], raw: bool) -> Option<Uri> {
    let mut uri = Uri {
        cleanup: if raw { 2 } else { 0 },
        ..Uri::default()
    };
    (parse_uri_reference(&mut uri, s) == 0).then_some(uri)
}

/// The output buffer of `xmlSaveUri` and `xmlURIEscapeStr`, tracking the
/// C allocation size so that growth past `MAX_URI_LENGTH` fails as there.
#[derive(Debug)]
struct SaveBuf {
    buf: Vec<u8>,
    max: usize,
}

impl SaveBuf {
    /// `if (len + extra >= max) xmlSaveUriRealloc(ret, &max)`.
    fn room(&mut self, extra: usize) -> Option<()> {
        if self.buf.len() + extra >= self.max {
            if self.max > MAX_URI_LENGTH {
                return None;
            }
            self.max *= 2;
        }
        Some(())
    }

    /// `%XX`, in capitals.
    fn escape(&mut self, c: u8) {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        self.buf
            .extend_from_slice(&[b'%', HEX[usize::from(c >> 4)], HEX[usize::from(c & 15)]]);
    }

    /// Writes `part`, escaping the bytes `keep` rejects, with room for an
    /// escape checked before each byte.
    fn escaped(&mut self, part: &[u8], keep: impl Fn(u8) -> bool) -> Option<()> {
        for &c in cstr(part) {
            self.room(3)?;
            if keep(c) {
                self.buf.push(c);
            } else {
                self.escape(c);
            }
        }
        Some(())
    }

    /// The result read back as a C string.
    fn finish(mut self) -> Option<Vec<u8>> {
        self.room(0)?;
        if let Some(n) = self.buf.iter().position(|&b| b == 0) {
            self.buf.truncate(n);
        }
        Some(self.buf)
    }
}

/// `xmlSaveUri`: the URI as a string, escaped. `None` past libxml2's
/// output length limit.
#[must_use]
pub fn save_uri(uri: &Uri) -> Option<Vec<u8>> {
    let mut o = SaveBuf {
        buf: Vec::new(),
        max: 80,
    };
    if let Some(scheme) = &uri.scheme {
        for &c in cstr(scheme) {
            o.room(0)?;
            o.buf.push(c);
        }
        o.room(0)?;
        o.buf.push(b':');
    }
    if let Some(opaque) = &uri.opaque {
        o.escaped(opaque, |c| is_reserved(c) || is_unreserved(c))?;
    } else {
        if uri.server.is_some() || uri.port == -1 {
            o.room(3)?;
            o.buf.extend_from_slice(b"//");
            if let Some(user) = &uri.user {
                o.escaped(user, |c| {
                    is_unreserved(c) || matches!(c, b';' | b':' | b'&' | b'=' | b'+' | b'$' | b',')
                })?;
                o.room(3)?;
                o.buf.push(b'@');
            }
            if let Some(server) = &uri.server {
                for &c in cstr(server) {
                    o.room(0)?;
                    o.buf.push(c);
                }
                if uri.port > 0 {
                    o.room(10)?;
                    // snprintf(&ret[len], max - len, ":%d", port): what
                    // does not fit is cut, but len still advances by the
                    // full length, past the NUL that ends the string.
                    let text = format!(":{}", uri.port);
                    let fits = o.max - o.buf.len() - 1;
                    if text.len() <= fits {
                        o.buf.extend_from_slice(text.as_bytes());
                    } else {
                        o.buf.extend_from_slice(&text.as_bytes()[..fits]);
                        o.buf.resize(o.buf.len() + text.len() - fits, 0);
                    }
                }
            }
        } else if let Some(authority) = &uri.authority {
            o.room(3)?;
            o.buf.extend_from_slice(b"//");
            o.escaped(authority, |c| {
                is_unreserved(c)
                    || matches!(c, b'$' | b',' | b';' | b':' | b'@' | b'&' | b'=' | b'+')
            })?;
        } else if uri.scheme.is_some() {
            o.room(3)?;
        }
        if let Some(path) = &uri.path {
            let mut p = cstr(path);
            // The colon in file:///d: is kept, or Windows accesses fail.
            if uri.scheme.as_deref().map(cstr) == Some(b"file".as_slice())
                && at(p, 0) == b'/'
                && at(p, 1).is_ascii_alphabetic()
                && at(p, 2) == b':'
            {
                o.room(3)?;
                o.buf.extend_from_slice(&p[..3]);
                p = &p[3..];
            }
            o.escaped(p, |c| {
                is_unreserved(c)
                    || matches!(c, b'/' | b';' | b'@' | b'&' | b'=' | b'+' | b'$' | b',')
            })?;
        }
        if let Some(raw) = &uri.query_raw {
            o.room(1)?;
            o.buf.push(b'?');
            for &c in cstr(raw) {
                o.room(1)?;
                o.buf.push(c);
            }
        } else if let Some(query) = &uri.query {
            o.room(3)?;
            o.buf.push(b'?');
            o.escaped(query, |c| is_unreserved(c) || is_reserved(c))?;
        }
    }
    if let Some(fragment) = &uri.fragment {
        o.room(3)?;
        o.buf.push(b'#');
        o.escaped(fragment, |c| is_unreserved(c) || is_reserved(c))?;
    }
    o.finish()
}

/// `xmlNormalizeURIPath`: removes `.` and `seg/..` segments and collapses
/// `//`, in place.
pub fn normalize_uri_path(path: &mut Vec<u8>) {
    let mut p = cstr(path).to_vec();
    p.push(0);
    normalize_nul_terminated(&mut p);
    let end = p.iter().position(|&b| b == 0).unwrap_or(p.len());
    p.truncate(end);
    *path = p;
}

/// The body of `xmlNormalizeURIPath` on a NUL-terminated buffer.
fn normalize_nul_terminated(p: &mut [u8]) {
    // Skip the leading slashes, to the first non-empty segment.
    let mut start = 0;
    while p[start] == b'/' {
        start += 1;
    }
    if p[start] == 0 {
        return;
    }
    let out = remove_dot_segments(p, start);
    remove_dot_dot_segments(p);
    p[out] = 0;
    drop_leading_dot_dots(p);
}

/// Steps c) and d): "./" segments go, and so does a final "."; `//`
/// collapses. Returns where the shortened string ends.
fn remove_dot_segments(p: &mut [u8], start: usize) -> usize {
    let mut cur = start;
    let mut out = start;
    'cd: while p[cur] != 0 {
        if p[cur] == b'.' && p[cur + 1] == b'/' {
            cur += 2;
            while p[cur] == b'/' {
                cur += 1;
            }
            continue;
        }
        if p[cur] == b'.' && p[cur + 1] == 0 {
            break;
        }
        while p[cur] != b'/' {
            if p[cur] == 0 {
                break 'cd;
            }
            p[out] = p[cur];
            out += 1;
            cur += 1;
        }
        while p[cur] == b'/' && p[cur + 1] == b'/' {
            cur += 1;
        }
        p[out] = p[cur];
        out += 1;
        cur += 1;
    }
    p[out] = 0;
    out
}

/// Steps e) and f): "<segment>/../" goes, leftmost first, repeatedly, and
/// so does a final "<segment>/..".
fn remove_dot_dot_segments(p: &mut [u8]) {
    let mut cur = 0;
    while p[cur] == b'/' {
        cur += 1;
    }
    if p[cur] == 0 {
        return;
    }
    loop {
        let mut segp = cur;
        while p[segp] != b'/' && p[segp] != 0 {
            segp += 1;
        }
        if p[segp] == 0 {
            break;
        }
        segp += 1;
        let first_is_dotdot = p[cur] == b'.' && p[cur + 1] == b'.' && segp == cur + 3;
        let next_is_dotdot =
            p[segp] == b'.' && p[segp + 1] == b'.' && (p[segp + 2] == b'/' || p[segp + 2] == 0);
        if first_is_dotdot || !next_is_dotdot {
            cur = segp;
            continue;
        }
        if p[segp + 2] == 0 {
            p[cur] = 0;
            break;
        }
        // The overlapping strcpy(cur, segp + 3).
        let mut src = segp + 3;
        let mut dst = cur;
        loop {
            let c = p[src];
            p[dst] = c;
            dst += 1;
            src += 1;
            if c == 0 {
                break;
            }
        }
        // Back up to the previous segment, to catch "foo/bar/../..".
        segp = cur;
        loop {
            if segp == 0 {
                break;
            }
            segp -= 1;
            if p[segp] != b'/' {
                break;
            }
        }
        if segp == 0 {
            continue;
        }
        cur = segp;
        while cur > 0 && p[cur - 1] != b'/' {
            cur -= 1;
        }
    }
}

/// Step g): leading "/.." segments of an absolute path are dropped.
fn drop_leading_dot_dots(p: &mut [u8]) {
    if p[0] != b'/' {
        return;
    }
    let mut cur = 0;
    while p[cur] == b'/'
        && p[cur + 1] == b'.'
        && p[cur + 2] == b'.'
        && (p[cur + 3] == b'/' || p[cur + 3] == 0)
    {
        cur += 3;
    }
    if cur != 0 {
        let mut o = 0;
        while p[cur] != 0 {
            p[o] = p[cur];
            o += 1;
            cur += 1;
        }
        p[o] = 0;
    }
}

/// `xmlURIEscapeStr`: escapes every byte other than `@`, the RFC 2396
/// unreserved characters and those in `list`. `None` past libxml2's
/// output length limit.
#[must_use]
pub fn uri_escape_str(s: &[u8], list: &[u8]) -> Option<Vec<u8>> {
    let s = cstr(s);
    let list = cstr(list);
    if s.is_empty() {
        return Some(Vec::new());
    }
    let mut o = SaveBuf {
        buf: Vec::with_capacity(s.len() + 20),
        max: s.len() + 20,
    };
    for &c in s {
        if o.max - o.buf.len() <= 3 {
            if o.max > MAX_URI_LENGTH {
                return None;
            }
            o.max *= 2;
        }
        if c != b'@' && !is_unreserved(c) && !list.contains(&c) {
            o.escape(c);
        } else {
            o.buf.push(c);
        }
    }
    Some(o.buf)
}

/// `xmlBuildURI`: resolves `uri` against `base` (RFC 3986 section 5.2).
/// `None` when `uri` does not parse, or, with `base` missing or not
/// parsing, when `uri` is empty.
#[must_use]
pub fn build_uri(uri: &[u8], base: Option<&[u8]>) -> Option<Vec<u8>> {
    let uri = cstr(uri);
    let reference = if uri.is_empty() {
        None
    } else {
        let mut r = Uri::default();
        if parse_uri_reference(&mut r, uri) != 0 {
            return None;
        }
        Some(r)
    };
    if reference.as_ref().is_some_and(|r| r.scheme.is_some()) {
        return Some(uri.to_vec());
    }
    let mut bas = Uri::default();
    if base.is_none_or(|b| parse_uri_reference(&mut bas, b) != 0) {
        return reference.as_ref().and_then(save_uri);
    }
    let Some(r) = reference else {
        // The base's fragment is ignored.
        bas.fragment = None;
        return save_uri(&bas);
    };
    let mut res = Uri::default();
    let inherit_authority = |res: &mut Uri, from: &Uri| {
        if from.authority.is_some() {
            res.authority.clone_from(&from.authority);
        } else if from.server.is_some() || from.port == -1 {
            res.server.clone_from(&from.server);
            res.user.clone_from(&from.user);
            res.port = from.port;
        }
    };
    // 2) A reference to the current document.
    if r.scheme.is_none() && r.path.is_none() && r.authority.is_none() && r.server.is_none() {
        res.scheme.clone_from(&bas.scheme);
        inherit_authority(&mut res, &bas);
        res.path.clone_from(&bas.path);
        if r.query_raw.is_some() {
            res.query_raw.clone_from(&r.query_raw);
        } else if r.query.is_some() {
            res.query.clone_from(&r.query);
        } else if bas.query_raw.is_some() {
            res.query_raw.clone_from(&bas.query_raw);
        } else if bas.query.is_some() {
            res.query.clone_from(&bas.query);
        }
        res.fragment.clone_from(&r.fragment);
        return save_uri(&res);
    }
    // 3) The scheme is the base's.
    res.scheme.clone_from(&bas.scheme);
    if r.query_raw.is_some() {
        res.query_raw.clone_from(&r.query_raw);
    } else if r.query.is_some() {
        res.query.clone_from(&r.query);
    }
    res.fragment.clone_from(&r.fragment);
    // 4) A network-path reference.
    if r.authority.is_some() || r.server.is_some() {
        if r.authority.is_some() {
            res.authority.clone_from(&r.authority);
        } else {
            res.server.clone_from(&r.server);
            res.user.clone_from(&r.user);
            res.port = r.port;
        }
        res.path.clone_from(&r.path);
        return save_uri(&res);
    }
    inherit_authority(&mut res, &bas);
    // 5) An absolute-path reference.
    if let Some(path) = r.path.as_deref().filter(|p| p.first() == Some(&b'/')) {
        res.path = Some(path.to_vec());
        return save_uri(&res);
    }
    // 6) A relative-path reference: a) the base's path up to its last
    // slash, b) then the reference's path, c-h) normalized.
    let mut path = Vec::new();
    if let Some(bp) = bas.path.as_deref().map(cstr) {
        let mut cur = 0;
        while at(bp, cur) != 0 {
            while at(bp, cur) != 0 && at(bp, cur) != b'/' {
                cur += 1;
            }
            if at(bp, cur) == 0 {
                break;
            }
            cur += 1;
            path.extend_from_slice(&bp[path.len()..cur]);
        }
    }
    if let Some(rp) = r.path.as_deref().map(cstr).filter(|p| !p.is_empty()) {
        if path.is_empty() && bas.server.is_some() {
            path.push(b'/');
        }
        path.extend_from_slice(rp);
    }
    normalize_uri_path(&mut path);
    res.path = Some(path);
    save_uri(&res)
}

/// `xmlCanonicPath`, as built for a non-Windows target: a path that is
/// already a URI, or becomes one once escaped, is returned as such; any
/// other path unchanged. A leading `//` (but not `///`) loses one slash.
#[must_use]
pub fn canonic_path(path: &[u8]) -> Vec<u8> {
    let mut path = cstr(path);
    if at(path, 0) == b'/' && at(path, 1) == b'/' && at(path, 2) != b'/' {
        path = &path[1..];
    }
    if parse_uri(path).is_some() {
        return path.to_vec();
    }
    if let Some(l) = path.windows(3).position(|w| w == b"://") {
        // A scheme of 1 to 20 letters, then an escaped path that parses.
        if (1..=20).contains(&l) && path[..l].iter().all(u8::is_ascii_alphabetic) {
            if let Some(esc) = uri_escape_str(path, b":/?_.#&;=") {
                if parse_uri(&esc).is_some() {
                    return esc;
                }
            }
        }
    }
    path.to_vec()
}

/// `xmlPathToURI`: a path as a URI. `None` past libxml2's output length
/// limit.
#[must_use]
pub fn path_to_uri(path: &[u8]) -> Option<Vec<u8>> {
    let path = cstr(path);
    if parse_uri(path).is_some() {
        return Some(path.to_vec());
    }
    save_uri(&Uri {
        path: Some(canonic_path(path)),
        ..Uri::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::uri_oracle as c;

    /// Strings that reach the parser's corners.
    const CASES: &[&str] = &[
        "",
        "a",
        "a:",
        "a:b",
        "//",
        "///",
        "//@host",
        "//@",
        "a?",
        "a?#b",
        "a#",
        "?",
        "#",
        "?#",
        "x?y#",
        "http://u@h:80/p?q#f",
        "http://[::1]:8080/x",
        "http://[::1",
        "http://1.2.3.4/",
        "http://255.255.255.255:1/",
        "http://25:/",
        "file:///c:/x y",
        "file:///d:",
        "FILE:///d:",
        "file:/d:/x",
        "%41%42",
        "%4",
        "%zz",
        "a%2",
        "a b",
        "http://h:99999999999/",
        "http://h:2147483647/",
        "http://h:2147483648/",
        "http://h:1000000000/x",
        "mailto:x@y",
        "urn:a:b",
        "../a/./b/../c",
        "/../a",
        "a/..",
        "./",
        ".",
        "..",
        "a//b///c",
        "http://h/a/b/c/./../../g",
        "?x",
        "#y",
        "\u{80}\u{ff}",
        "\\",
        "{}",
        "http://h:/",
        "http://:80/",
        "http://u:p@h/",
        "x:////y",
        "a:b:c",
        ":a",
        "1a:b",
        "a+b-c.d:e",
        "http://h/%00x",
        "p%00q",
        "#[x]",
        "http://h/?a=1&b=[2]",
        "x:/a?b?c#d#e",
        "//u@",
        "//u@h:",
        "//h:x",
        "/a/%2e%2e/b",
        "a\u{0}b",
        "http://example.com/a b?c d#e f",
        "data:text/plain,hello%20world",
        "jar:file:/x!/y",
        "http://user%40x:pa%3Ass@host/",
        "x://%zz",
        "x://h/%zz",
        "C:\\dir\\file",
        "c:/dir/file",
        "//server/share",
        "///abs",
        "////four",
        "http://h/a/./b/../../../../c",
    ];

    /// A deterministic stream of URI-ish strings.
    fn generated(count: usize) -> Vec<Vec<u8>> {
        const ALPHABET: &[u8] = b"aZ09:/?#[]@!$&'()*+,;=%-._~ \"<>\\^`{|}\x80\xffAf";
        const PIECES: &[&[u8]] = &[
            b"//",
            b"%41",
            b"%4",
            b"%zz",
            b"http:",
            b"file:///",
            b"..",
            b"./",
            b"/../",
            b":80",
            b"%00",
        ];
        let mut state: u64 = 0x2545_f491_4f6c_dd1d;
        let mut rnd = move |n: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(state >> 33).unwrap_or(0) % n
        };
        (0..count)
            .map(|_| {
                let len = rnd(14);
                let mut s = Vec::new();
                for _ in 0..len {
                    if rnd(5) == 0 {
                        s.extend_from_slice(PIECES[rnd(PIECES.len())]);
                    } else {
                        s.push(ALPHABET[rnd(ALPHABET.len())]);
                    }
                }
                s
            })
            .collect()
    }

    fn corpus() -> Vec<Vec<u8>> {
        let mut all: Vec<Vec<u8>> = CASES.iter().map(|s| s.as_bytes().to_vec()).collect();
        all.extend(generated(40_000));
        all
    }

    fn show(s: &[u8]) -> String {
        String::from_utf8_lossy(s).into_owned()
    }

    #[test]
    fn parsing_and_saving_match_libxml2() {
        if crate::raw::oracle_lib::absent() {
            return;
        }
        for s in corpus() {
            for raw in [false, true] {
                let ours = parse_uri_raw(&s, raw).map(|u| {
                    let saved = save_uri(&u);
                    (u, saved)
                });
                assert_eq!(
                    ours,
                    c::parse(&s, raw),
                    "xmlParseURIRaw({:?}, {raw})",
                    show(&s)
                );
            }
            let mut uri = Uri::default();
            let ret = parse_uri_reference(&mut uri, &s);
            assert_eq!(
                (ret, uri),
                c::parse_reference(&s),
                "xmlParseURIReference({:?})",
                show(&s)
            );
        }
    }

    #[test]
    fn escaping_matches_libxml2() {
        if crate::raw::oracle_lib::absent() {
            return;
        }
        for s in corpus() {
            for list in [b"".as_slice(), b":", b":/?_.#&;="] {
                assert_eq!(
                    uri_escape_str(&s, list),
                    c::escape(&s, list),
                    "xmlURIEscapeStr({:?})",
                    show(&s)
                );
            }
            let n = i32::try_from(s.iter().position(|&b| b == 0).unwrap_or(s.len())).unwrap_or(0);
            for len in [0, n / 2, n] {
                assert_eq!(
                    Some(uri_unescape_string(&s, len)),
                    c::unescape(&s, len),
                    "xmlURIUnescapeString({:?}, {len})",
                    show(&s)
                );
            }
        }
    }

    #[test]
    fn paths_match_libxml2() {
        if crate::raw::oracle_lib::absent() {
            return;
        }
        let mut paths = corpus();
        for p in [
            "a/b/../c",
            "/a/b/../../../c",
            "a/./b/.",
            "../../x",
            "/..",
            "/../..",
            "a/b/c/../..",
            "foo/bar/../..",
            "x//y//",
            "/./a",
            "a/../b/../c/..",
        ] {
            paths.push(p.as_bytes().to_vec());
        }
        for p in paths {
            let mut ours = p.clone();
            normalize_uri_path(&mut ours);
            assert_eq!(
                ours,
                c::normalize(&p),
                "xmlNormalizeURIPath({:?})",
                show(&p)
            );
            assert_eq!(
                Some(canonic_path(&p)),
                c::canonic(&p),
                "xmlCanonicPath({:?})",
                show(&p)
            );
            assert_eq!(
                path_to_uri(&p),
                c::path_to_uri(&p),
                "xmlPathToURI({:?})",
                show(&p)
            );
        }
    }

    #[test]
    fn resolution_matches_libxml2() {
        // RFC 3986 section 5.4's references, against several bases.
        const REFS: &[&str] = &[
            "g:h",
            "g",
            "./g",
            "g/",
            "/g",
            "//g",
            "?y",
            "g?y",
            "#s",
            "g#s",
            "g?y#s",
            ";x",
            "g;x",
            "g;x?y#s",
            "",
            ".",
            "./",
            "..",
            "../",
            "../g",
            "../..",
            "../../",
            "../../g",
            "../../../g",
            "../../../../g",
            "/./g",
            "/../g",
            "g.",
            ".g",
            "g..",
            "..g",
            "./../g",
            "./g/.",
            "g/./h",
            "g/../h",
            "g;x=1/./y",
            "g;x=1/../y",
            "g?y/./x",
            "g?y/../x",
            "g#s/./x",
            "g#s/../x",
            "http:g",
            "%zz",
            "a b",
            "//u@h:8/p",
        ];
        const BASES: &[&str] = &[
            "http://a/b/c/d;p?q",
            "http://a",
            "file:///tmp/x.xml",
            "/abs/dir/file",
            "rel/dir/file",
            "",
            "http://h:8080/x/",
            "urn:x:y",
            "//net/path/f",
            "http://a/b?q#frag",
            "a b",
            "x:///p",
        ];
        if crate::raw::oracle_lib::absent() {
            return;
        }
        let generated = generated(3_000);
        for (i, r) in REFS
            .iter()
            .map(|r| r.as_bytes())
            .chain(generated.iter().map(Vec::as_slice))
            .enumerate()
        {
            for base in BASES
                .iter()
                .map(|b| Some(b.as_bytes()))
                .chain([None, Some(generated[(i * 7) % generated.len()].as_slice())])
            {
                assert_eq!(
                    build_uri(r, base),
                    c::build(r, base),
                    "xmlBuildURI({:?}, {:?})",
                    show(r),
                    base.map(show)
                );
            }
        }
    }

    #[test]
    fn long_output_fails_as_in_c() {
        if crate::raw::oracle_lib::absent() {
            return;
        }
        // Past the 1 MiB buffer limit, both give up.
        let long = vec![b' '; 600_000];
        assert_eq!(uri_escape_str(&long, b""), c::escape(&long, b""));
        let uri = Uri {
            path: Some(long.clone()),
            ..Uri::default()
        };
        assert_eq!(save_uri(&uri), None);
        let fits = vec![b'a'; 600_000];
        assert_eq!(path_to_uri(&fits), c::path_to_uri(&fits));
    }
}
