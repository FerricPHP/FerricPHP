// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The CGI view of a request and of its response: the variables a PHP
//! script gets (those of nginx's stock `fastcgi_params`, with
//! `SCRIPT_FILENAME` and `PATH_INFO` as a PHP site sets them), and the
//! head of the CGI response the script writes (`Status:` and the header
//! lines, then a blank line), as nginx reads it from php-fpm.

use crate::route::Target;
use std::net::SocketAddr;
use std::path::Path;

/// What a request's variables are made from.
#[derive(Debug)]
pub struct RequestFacts<'a> {
    /// The method.
    pub method: &'a str,
    /// The request target as sent (`$request_uri`).
    pub request_uri: &'a str,
    /// The decoded path (`$document_uri`).
    pub document_uri: &'a str,
    /// The query string, without `?`.
    pub query: &'a str,
    /// `HTTP/1.0`, `HTTP/1.1`, `HTTP/2.0`.
    pub protocol: &'a str,
    /// The request's headers, names lower-cased.
    pub headers: &'a [(String, Vec<u8>)],
    /// The body's length.
    pub content_length: usize,
    /// The client and the address the connection came in on.
    pub conn: &'a ConnVars,
    /// The document root.
    pub document_root: &'a Path,
    /// `--server-name`: the name `SERVER_NAME` gives.
    pub server_name: Option<&'a str>,
}

/// The variables a connection gives all its requests (`REMOTE_ADDR`,
/// `REMOTE_PORT`, `SERVER_ADDR`, `SERVER_PORT`), formatted once when it is
/// accepted.
#[derive(Debug, Clone)]
pub struct ConnVars {
    peer: SocketAddr,
    remote_addr: Vec<u8>,
    remote_port: Vec<u8>,
    server_addr: Vec<u8>,
    server_port: Vec<u8>,
}

impl ConnVars {
    /// The variables of a connection from `peer` to `local`.
    pub fn new(peer: SocketAddr, local: SocketAddr) -> Self {
        ConnVars {
            peer,
            remote_addr: peer.ip().to_string().into_bytes(),
            remote_port: peer.port().to_string().into_bytes(),
            server_addr: local.ip().to_string().into_bytes(),
            server_port: local.port().to_string().into_bytes(),
        }
    }
}

impl ConnVars {
    /// The client's address.
    pub fn peer(&self) -> SocketAddr {
        self.peer
    }
}

/// Whether header `name` is the only spelling of its `HTTP_*` variable:
/// letters, digits and `-`. `X_Forwarded_For` and `X.Forwarded.For` make the
/// variable of `X-Forwarded-For` too (`$_SERVER` turns `.` into `_`), so a
/// client could set or extend what a proxy in front vouches for under the
/// name with dashes. nginx drops both (`underscores_in_headers off`,
/// `ignore_invalid_headers on`), and php-fpm behind it never sees them.
fn unambiguous(name: &str) -> bool {
    name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The request headers as one value per name, those with an ambiguous name
/// left out ([`unambiguous`]): a repeated header's values
/// are joined by ", " (cookies by "; ", as HTTP/2 clients send each cookie
/// as its own header), and `host` is taken from the URI's `authority` when
/// the request has none (HTTP/2 has `:authority` instead).
pub fn merge_headers<'a>(
    headers: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    authority: Option<&str>,
) -> Vec<(String, Vec<u8>)> {
    let headers = headers.into_iter();
    let mut out: Vec<(String, Vec<u8>)> = Vec::with_capacity(headers.size_hint().0 + 1);
    for (k, v) in headers {
        if !unambiguous(k) {
            continue;
        }
        if let Some((_, existing)) = out.iter_mut().find(|(n, _)| n == k) {
            existing.extend_from_slice(if k == "cookie" { b"; " } else { b", " });
            existing.extend_from_slice(v);
        } else {
            out.push((k.to_string(), v.to_vec()));
        }
    }
    if let Some(a) = authority.filter(|a| !a.is_empty()) {
        if !out.iter().any(|(k, _)| k == "host") {
            out.insert(0, ("host".to_string(), a.as_bytes().to_vec()));
        }
    }
    out
}

/// `SERVER_NAME`: the configured name, else the address the connection
/// came in on, as `php -S` gives its listen host. Never the `Host` header:
/// nginx's `$server_name` is the `server_name` its configuration gives,
/// and applications trust `SERVER_NAME` where they would not trust `Host`
/// (WordPress builds its password-reset mail from it, CVE-2017-8295).
fn server_name(f: &RequestFacts<'_>) -> Vec<u8> {
    f.server_name
        .map_or_else(|| f.conn.server_addr.clone(), |n| n.as_bytes().to_vec())
}

/// `PHP_SELF`: the script's name and the path info after it, as `php -S`
/// builds it (`php_self` = `vpath` + `path_info`).
pub fn php_self(name: &str, path_info: Option<&str>) -> String {
    format!("{name}{}", path_info.unwrap_or_default())
}

/// The variables of a request for `target` (a script), in the order
/// `fastcgi_params` sets them, then the request headers as `HTTP_*`.
pub fn variables(f: &RequestFacts<'_>, target: &Target) -> Vec<(Vec<u8>, Vec<u8>)> {
    let Target::Script {
        filename,
        name,
        path_info,
    } = target
    else {
        return Vec::new();
    };
    // The fixed variables, `PATH_INFO`, and one per request header.
    let mut vars: Vec<(Vec<u8>, Vec<u8>)> =
        Vec::with_capacity(FIXED_VARIABLES + 1 + f.headers.len());
    let mut put = |key: &[u8], value: Vec<u8>| vars.push((key.to_vec(), value));
    let text = |v: &str| v.as_bytes().to_vec();
    put(b"SCRIPT_FILENAME", lossy(filename));
    put(b"QUERY_STRING", text(f.query));
    put(b"REQUEST_METHOD", text(f.method));
    put(
        b"CONTENT_TYPE",
        f.headers
            .iter()
            .find(|(k, _)| k == "content-type")
            .map(|(_, v)| v.clone())
            .unwrap_or_default(),
    );
    put(
        b"CONTENT_LENGTH",
        if f.content_length > 0 {
            f.content_length.to_string().into_bytes()
        } else {
            Vec::new()
        },
    );
    put(b"SCRIPT_NAME", text(name));
    put(b"REQUEST_URI", text(f.request_uri));
    put(b"DOCUMENT_URI", text(f.document_uri));
    put(b"DOCUMENT_ROOT", lossy(f.document_root));
    put(b"SERVER_PROTOCOL", text(f.protocol));
    put(b"REQUEST_SCHEME", text("http"));
    put(b"GATEWAY_INTERFACE", text("CGI/1.1"));
    put(
        b"SERVER_SOFTWARE",
        text(concat!("php-server/", env!("CARGO_PKG_VERSION"))),
    );
    put(b"REMOTE_ADDR", f.conn.remote_addr.clone());
    put(b"REMOTE_PORT", f.conn.remote_port.clone());
    put(b"SERVER_ADDR", f.conn.server_addr.clone());
    put(b"SERVER_PORT", f.conn.server_port.clone());
    put(b"SERVER_NAME", server_name(f));
    // `fastcgi_params`: "PHP only, required if PHP was built with
    // --enable-force-cgi-redirect".
    put(b"REDIRECT_STATUS", text("200"));
    if let Some(pi) = path_info {
        put(b"PATH_INFO", text(pi));
    }
    // nginx passes every request header as `HTTP_<NAME>`, `-` as `_`; a
    // repeated header is one variable, its values joined by ", ". The
    // names above never start with `HTTP_`, so only these are compared.
    let first_header = vars.len();
    for (k, v) in f.headers {
        let name = http_name(k);
        if let Some((_, existing)) = vars[first_header..].iter_mut().find(|(n, _)| *n == name) {
            existing.extend_from_slice(b", ");
            existing.extend_from_slice(v);
        } else {
            vars.push((name, v.clone()));
        }
    }
    vars
}

/// How many variables [`variables`] sets before `PATH_INFO`.
const FIXED_VARIABLES: usize = 19;

/// `path` as bytes, its invalid UTF-8 replaced.
fn lossy(path: &Path) -> Vec<u8> {
    path.to_string_lossy().into_owned().into_bytes()
}

/// The variable of request header `header` (lower-case): `HTTP_` and its
/// name in capitals with `-` as `_`.
fn http_name(header: &str) -> Vec<u8> {
    let mut name = Vec::with_capacity(5 + header.len());
    name.extend_from_slice(b"HTTP_");
    name.extend(header.bytes().map(|b| match b {
        b'-' => b'_',
        b => b.to_ascii_uppercase(),
    }));
    name
}

/// The head of a CGI response.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Head {
    /// From `Status:`, else 302 with a `Location:`, else 200.
    pub status: u16,
    /// The other header lines, in order.
    pub headers: Vec<(String, Vec<u8>)>,
}

/// Where the head of a CGI response `buf` ends: the offset of its body,
/// once the blank line (`\r\n\r\n` or `\n\n`) has arrived.
pub fn head_end(buf: &[u8]) -> Option<usize> {
    let crlf = buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
    let lf = buf.windows(2).position(|w| w == b"\n\n").map(|i| i + 2);
    match (crlf, lf) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Parses a CGI response head (the bytes before [`head_end`], or all of a
/// response that ended without a body). Lines without a colon are
/// skipped, as nginx skips them.
pub fn parse_head(head: &[u8]) -> Head {
    let mut out = Head {
        headers: Vec::with_capacity(head.iter().filter(|&&b| b == b'\n').count() + 1),
        ..Head::default()
    };
    let mut status = None;
    for line in head.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        let name = String::from_utf8_lossy(&line[..colon]);
        let name = name.trim();
        let value = line[colon + 1..].trim_ascii();
        if name.eq_ignore_ascii_case("status") {
            status = status_code(value);
        } else if !name.is_empty() {
            out.headers.push((name.to_string(), value.to_vec()));
        }
    }
    let location = out
        .headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("location"));
    out.status = status.unwrap_or(if location { 302 } else { 200 });
    out
}

/// The status in a `Status:` value: its leading digits, when they make a
/// code from 100 to 999.
fn status_code(value: &[u8]) -> Option<u16> {
    let mut code: Option<u16> = Some(0);
    let mut digits = 0;
    for &b in value.iter().take_while(|b| b.is_ascii_digit()) {
        digits += 1;
        code = code
            .and_then(|c| c.checked_mul(10))
            .and_then(|c| c.checked_add(u16::from(b - b'0')));
    }
    code.filter(|c| digits > 0 && (100..1000).contains(c))
}

/// The headers that belong to one connection, not to the response
/// (RFC 9110 §7.6.1): the server frames and keeps the connection itself.
const HOP_BY_HOP: [&str; 8] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

/// `headers` without the hop-by-hop ones a script set: the fixed list and
/// any header a `Connection` header names. `Content-Length` stays (it
/// frames the response, and hyper checks it against the body).
pub fn without_hop_by_hop(mut headers: Vec<(String, Vec<u8>)>) -> Vec<(String, Vec<u8>)> {
    let named: Vec<String> = headers
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case("connection"))
        .flat_map(|(_, v)| {
            String::from_utf8_lossy(v)
                .split(',')
                .map(|t| t.trim().to_ascii_lowercase())
                .collect::<Vec<_>>()
        })
        .filter(|t| !t.is_empty() && t != "content-length")
        .collect();
    headers.retain(|(k, _)| {
        !HOP_BY_HOP.iter().any(|h| k.eq_ignore_ascii_case(h))
            && !named.iter().any(|n| k.eq_ignore_ascii_case(n))
    });
    headers
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn php_self_is_the_name_and_the_path_info() {
        assert_eq!(php_self("/info.php", None), "/info.php");
        assert_eq!(php_self("/info.php", Some("/x/y")), "/info.php/x/y");
        // `php -S` keeps the remainder of `/info.php//x` as it is.
        assert_eq!(php_self("/info.php", Some("//x")), "/info.php//x");
    }

    #[test]
    fn hop_by_hop_headers_are_dropped_from_a_response() {
        let h = |k: &str, v: &str| (k.to_string(), v.as_bytes().to_vec());
        let kept = without_hop_by_hop(vec![
            h("Content-Type", "text/plain"),
            h("Connection", "close, X-Private"),
            h("Keep-Alive", "timeout=5"),
            h("Transfer-Encoding", "chunked"),
            h("Upgrade", "websocket"),
            h("TE", "trailers"),
            h("X-Private", "1"),
            h("X-Public", "2"),
            h("Content-Length", "3"),
        ]);
        assert_eq!(
            kept,
            vec![
                h("Content-Type", "text/plain"),
                h("X-Public", "2"),
                h("Content-Length", "3"),
            ]
        );
        // A `Connection` header cannot take the length away.
        let kept = without_hop_by_hop(vec![
            h("connection", "Content-Length"),
            h("Content-Length", "1"),
        ]);
        assert_eq!(kept, vec![h("Content-Length", "1")]);
    }

    #[test]
    fn heads_parse_as_nginx_reads_php_fpm() {
        let h = parse_head(b"Status: 404 Not Found\r\nX-Powered-By: PHP/8.5\r\nContent-type: text/html; charset=UTF-8\r\n");
        assert_eq!(h.status, 404);
        assert_eq!(
            h.headers,
            vec![
                ("X-Powered-By".to_string(), b"PHP/8.5".to_vec()),
                (
                    "Content-type".to_string(),
                    b"text/html; charset=UTF-8".to_vec()
                ),
            ]
        );
        assert_eq!(parse_head(b"Location: /x\r\n").status, 302);
        assert_eq!(parse_head(b"Content-type: text/plain\n").status, 200);
        assert_eq!(head_end(b"A: b\r\n\r\nbody"), Some(8));
        assert_eq!(head_end(b"A: b\n\nbody"), Some(6));
        assert_eq!(head_end(b"A: b\r\n"), None);
    }

    #[test]
    fn status_values_are_their_leading_digits() {
        assert_eq!(status_code(b"404 Not Found"), Some(404));
        assert_eq!(status_code(b"200"), Some(200));
        assert_eq!(status_code(b"0200 x"), Some(200));
        assert_eq!(status_code(b"99"), None);
        assert_eq!(status_code(b"1000"), None);
        assert_eq!(status_code(b"70000"), None, "more than a u16 holds");
        assert_eq!(status_code(b"Not Found"), None);
        assert_eq!(status_code(b""), None);
        assert_eq!(parse_head(b"Status: 99999\r\nX: y\r\n").status, 200);
    }

    #[test]
    fn header_names_become_http_variables() {
        assert_eq!(http_name("x-forwarded-for"), b"HTTP_X_FORWARDED_FOR");
        assert_eq!(http_name("accept"), b"HTTP_ACCEPT");
    }

    #[test]
    fn headers_merge_by_name() {
        let merged = merge_headers(
            [
                ("accept", &b"a"[..]),
                ("cookie", &b"x=1"[..]),
                ("accept", &b"b"[..]),
                ("cookie", &b"y=2"[..]),
            ],
            Some("example.test:8080"),
        );
        assert_eq!(
            merged,
            vec![
                ("host".to_string(), b"example.test:8080".to_vec()),
                ("accept".to_string(), b"a, b".to_vec()),
                ("cookie".to_string(), b"x=1; y=2".to_vec()),
            ]
        );
        let with_host = merge_headers([("host", &b"h"[..])], Some("other"));
        assert_eq!(with_host, vec![("host".to_string(), b"h".to_vec())]);
    }

    /// A client must not reach the variable of a header its proxy sets by
    /// spelling the name another way.
    #[test]
    fn ambiguous_header_names_are_dropped() {
        let merged = merge_headers(
            [
                ("x_forwarded_for", &b"evil"[..]),
                ("x-forwarded-for", &b"real"[..]),
                ("x.forwarded.for", &b"evil"[..]),
                ("x-forwarded_for", &b"evil"[..]),
                ("content_length", &b"9"[..]),
            ],
            None,
        );
        assert_eq!(
            merged,
            vec![("x-forwarded-for".to_string(), b"real".to_vec())]
        );
    }

    #[test]
    fn variables_are_fastcgi_params() {
        let headers = vec![
            ("host".to_string(), b"example.test:8080".to_vec()),
            ("accept".to_string(), b"text/html".to_vec()),
            ("x-forwarded-for".to_string(), b"1.2.3.4".to_vec()),
            ("x-forwarded-for".to_string(), b"5.6.7.8".to_vec()),
        ];
        let conn = ConnVars::new(
            "10.0.0.2:5555".parse().unwrap(),
            "10.0.0.1:8080".parse().unwrap(),
        );
        let facts = RequestFacts {
            method: "GET",
            request_uri: "/index.php/a?b=1",
            document_uri: "/index.php/a",
            query: "b=1",
            protocol: "HTTP/1.1",
            headers: &headers,
            content_length: 0,
            conn: &conn,
            document_root: Path::new("/srv/www"),
            server_name: None,
        };
        let target = Target::Script {
            filename: PathBuf::from("/srv/www/index.php"),
            name: "/index.php".to_string(),
            path_info: Some("/a".to_string()),
        };
        let vars = variables(&facts, &target);
        // The fixed variables in `fastcgi_params` order, `PATH_INFO`, then
        // one variable per header name.
        assert_eq!(vars.len(), FIXED_VARIABLES + 1 + 3);
        assert_eq!(vars[0].0, b"SCRIPT_FILENAME");
        assert_eq!(vars[FIXED_VARIABLES - 1].0, b"REDIRECT_STATUS");
        assert_eq!(vars[FIXED_VARIABLES].0, b"PATH_INFO");
        let get = |n: &str| {
            vars.iter()
                .find(|(k, _)| k == n.as_bytes())
                .map(|(_, v)| String::from_utf8_lossy(v).into_owned())
        };
        assert_eq!(get("REMOTE_PORT").as_deref(), Some("5555"));
        assert_eq!(get("SERVER_ADDR").as_deref(), Some("10.0.0.1"));
        assert_eq!(
            get("SCRIPT_FILENAME").as_deref(),
            Some("/srv/www/index.php")
        );
        assert_eq!(get("SCRIPT_NAME").as_deref(), Some("/index.php"));
        assert_eq!(get("PATH_INFO").as_deref(), Some("/a"));
        // The address the connection came in on, not the `Host` header.
        assert_eq!(get("SERVER_NAME").as_deref(), Some("10.0.0.1"));
        assert_eq!(get("SERVER_PORT").as_deref(), Some("8080"));
        assert_eq!(get("REMOTE_ADDR").as_deref(), Some("10.0.0.2"));
        assert_eq!(get("CONTENT_LENGTH").as_deref(), Some(""));
        assert_eq!(get("HTTP_ACCEPT").as_deref(), Some("text/html"));
        assert_eq!(
            get("HTTP_X_FORWARDED_FOR").as_deref(),
            Some("1.2.3.4, 5.6.7.8")
        );
    }

    #[test]
    fn server_name_is_configured_never_the_host_header() {
        let headers = vec![("host".to_string(), b"evil.example".to_vec())];
        let conn = ConnVars::new(
            "10.0.0.2:5555".parse().unwrap(),
            "10.0.0.1:8080".parse().unwrap(),
        );
        let target = Target::Script {
            filename: PathBuf::from("/srv/www/index.php"),
            name: "/index.php".to_string(),
            path_info: None,
        };
        let name = |server_name| {
            let facts = RequestFacts {
                method: "GET",
                request_uri: "/",
                document_uri: "/index.php",
                query: "",
                protocol: "HTTP/1.1",
                headers: &headers,
                content_length: 0,
                conn: &conn,
                document_root: Path::new("/srv/www"),
                server_name,
            };
            variables(&facts, &target)
                .into_iter()
                .find(|(k, _)| k == b"SERVER_NAME")
                .map(|(_, v)| v)
        };
        assert_eq!(name(None).as_deref(), Some(&b"10.0.0.1"[..]));
        assert_eq!(
            name(Some("www.example.com")).as_deref(),
            Some(&b"www.example.com"[..])
        );
    }
}
