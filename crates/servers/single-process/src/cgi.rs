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
    /// The client.
    pub peer: SocketAddr,
    /// The address the connection came in on.
    pub local: SocketAddr,
    /// The document root.
    pub document_root: &'a Path,
}

/// The request headers as one value per name: a repeated header's values
/// are joined by ", " (cookies by "; ", as HTTP/2 clients send each cookie
/// as its own header), and `host` is taken from the URI's `authority` when
/// the request has none (HTTP/2 has `:authority` instead).
pub fn merge_headers<'a>(
    headers: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    authority: Option<&str>,
) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    for (k, v) in headers {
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

/// The value `nginx` gives `$server_name` when none is configured: the
/// `Host` header without its port, else the local address.
fn server_name(f: &RequestFacts<'_>) -> Vec<u8> {
    f.headers.iter().find(|(k, _)| k == "host").map_or_else(
        || f.local.ip().to_string().into_bytes(),
        |(_, v)| {
            let v = v.as_slice();
            // `[::1]:8080` keeps its brackets; `host:8080` loses the port.
            match v.iter().rposition(|&b| b == b':') {
                Some(i) if !v[i..].contains(&b']') => v[..i].to_vec(),
                _ => v.to_vec(),
            }
        },
    )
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
    let header = |n: &str| {
        f.headers
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let s = |v: &str| v.as_bytes().to_vec();
    let mut vars: Vec<(Vec<u8>, Vec<u8>)> = vec![
        (
            s("SCRIPT_FILENAME"),
            filename.to_string_lossy().as_bytes().to_vec(),
        ),
        (s("QUERY_STRING"), s(f.query)),
        (s("REQUEST_METHOD"), s(f.method)),
        (s("CONTENT_TYPE"), header("content-type")),
        (
            s("CONTENT_LENGTH"),
            if f.content_length > 0 {
                f.content_length.to_string().into_bytes()
            } else {
                Vec::new()
            },
        ),
        (s("SCRIPT_NAME"), s(name)),
        (s("REQUEST_URI"), s(f.request_uri)),
        (s("DOCUMENT_URI"), s(f.document_uri)),
        (
            s("DOCUMENT_ROOT"),
            f.document_root.to_string_lossy().as_bytes().to_vec(),
        ),
        (s("SERVER_PROTOCOL"), s(f.protocol)),
        (s("REQUEST_SCHEME"), s("http")),
        (s("GATEWAY_INTERFACE"), s("CGI/1.1")),
        (
            s("SERVER_SOFTWARE"),
            s(concat!("php-server/", env!("CARGO_PKG_VERSION"))),
        ),
        (s("REMOTE_ADDR"), f.peer.ip().to_string().into_bytes()),
        (s("REMOTE_PORT"), f.peer.port().to_string().into_bytes()),
        (s("SERVER_ADDR"), f.local.ip().to_string().into_bytes()),
        (s("SERVER_PORT"), f.local.port().to_string().into_bytes()),
        (s("SERVER_NAME"), server_name(f)),
        // `fastcgi_params`: "PHP only, required if PHP was built with
        // --enable-force-cgi-redirect".
        (s("REDIRECT_STATUS"), s("200")),
    ];
    if let Some(pi) = path_info {
        vars.push((s("PATH_INFO"), s(pi)));
    }
    // nginx passes every request header as `HTTP_<NAME>`, `-` as `_`; a
    // repeated header is one variable, its values joined by ", ".
    for (k, v) in f.headers {
        let name = format!("HTTP_{}", k.to_ascii_uppercase().replace('-', "_")).into_bytes();
        if let Some((_, existing)) = vars.iter_mut().find(|(n, _)| *n == name) {
            existing.extend_from_slice(b", ");
            existing.extend_from_slice(v);
        } else {
            vars.push((name, v.clone()));
        }
    }
    vars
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
    let mut out = Head::default();
    let mut status = None;
    for line in head.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        let name = String::from_utf8_lossy(&line[..colon]).trim().to_string();
        let value = line[colon + 1..].trim_ascii().to_vec();
        if name.eq_ignore_ascii_case("status") {
            let digits: String = value
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .map(|&b| char::from(b))
                .collect();
            status = digits
                .parse::<u16>()
                .ok()
                .filter(|s| (100..1000).contains(s));
        } else if !name.is_empty() {
            out.headers.push((name, value));
        }
    }
    let location = out
        .headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("location"));
    out.status = status.unwrap_or(if location { 302 } else { 200 });
    out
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
pub fn without_hop_by_hop(headers: Vec<(String, Vec<u8>)>) -> Vec<(String, Vec<u8>)> {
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
    headers
        .into_iter()
        .filter(|(k, _)| {
            let k = k.to_ascii_lowercase();
            !HOP_BY_HOP.contains(&k.as_str()) && !named.contains(&k)
        })
        .collect()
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

    #[test]
    fn variables_are_fastcgi_params() {
        let headers = vec![
            ("host".to_string(), b"example.test:8080".to_vec()),
            ("accept".to_string(), b"text/html".to_vec()),
            ("x-forwarded-for".to_string(), b"1.2.3.4".to_vec()),
            ("x-forwarded-for".to_string(), b"5.6.7.8".to_vec()),
        ];
        let facts = RequestFacts {
            method: "GET",
            request_uri: "/index.php/a?b=1",
            document_uri: "/index.php/a",
            query: "b=1",
            protocol: "HTTP/1.1",
            headers: &headers,
            content_length: 0,
            peer: "10.0.0.2:5555".parse().unwrap(),
            local: "10.0.0.1:8080".parse().unwrap(),
            document_root: Path::new("/srv/www"),
        };
        let target = Target::Script {
            filename: PathBuf::from("/srv/www/index.php"),
            name: "/index.php".to_string(),
            path_info: Some("/a".to_string()),
        };
        let vars = variables(&facts, &target);
        let get = |n: &str| {
            vars.iter()
                .find(|(k, _)| k == n.as_bytes())
                .map(|(_, v)| String::from_utf8_lossy(v).into_owned())
        };
        assert_eq!(
            get("SCRIPT_FILENAME").as_deref(),
            Some("/srv/www/index.php")
        );
        assert_eq!(get("SCRIPT_NAME").as_deref(), Some("/index.php"));
        assert_eq!(get("PATH_INFO").as_deref(), Some("/a"));
        assert_eq!(get("SERVER_NAME").as_deref(), Some("example.test"));
        assert_eq!(get("SERVER_PORT").as_deref(), Some("8080"));
        assert_eq!(get("REMOTE_ADDR").as_deref(), Some("10.0.0.2"));
        assert_eq!(get("CONTENT_LENGTH").as_deref(), Some(""));
        assert_eq!(get("HTTP_ACCEPT").as_deref(), Some("text/html"));
        assert_eq!(
            get("HTTP_X_FORWARDED_FOR").as_deref(),
            Some("1.2.3.4, 5.6.7.8")
        );
    }
}
