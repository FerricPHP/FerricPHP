// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The static properties of classes opcache keeps start every request as
//! declared, whatever the request before did to them and however it ended:
//! without a default, typed, computed, inherited and shared, a trait's (one
//! set for each class using it), bound by reference, holding an object
//! whose destructor writes others or exits, after an uncaught exception,
//! an undefined function or exhausted memory. So do computed constants and
//! property defaults, whose values are another request's here each time.
//! Expected: `/usr/bin/php8.5 -S` with the same options and requests.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Server(Child, std::path::PathBuf);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

fn get(port: u16, path: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(60)))
        .expect("timeout");
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n"
    )
    .expect("send");
    let mut out = Vec::new();
    s.read_to_end(&mut out).expect("read");
    let text = String::from_utf8_lossy(&out).into_owned();
    let body = text.split_once("\r\n\r\n").map_or("", |(_, b)| b);
    body.to_owned()
}

const CLASSES: &str = include_str!("statics_between_requests/classes.php");
const MAIN: &str = include_str!("statics_between_requests/main.php");
const EXPECTED: &str = include_str!("statics_between_requests/expected.txt");

#[test]
fn static_properties_start_every_request_as_declared() {
    let dir = std::env::temp_dir().join(format!("statics-requests-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("make a folder");
    let dir = dir.canonicalize().expect("a folder");
    std::fs::write(dir.join("classes.php"), CLASSES).expect("write");
    std::fs::write(dir.join("main.php"), MAIN).expect("write");
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "opcache.enable_cli=1", "-d", "opcache.enable=1"])
        .args(["-d", "opcache.file_update_protection=0"])
        .args(["-d", "html_errors=0", "-d", "display_errors=1"])
        // (`E_ALL & ~E_DEPRECATED`: a trait's own properties are used too.)
        .args(["-d", "error_reporting=22527"])
        .args(["-S", "127.0.0.1:0", "-t"])
        .arg(&dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run the server");
    let mut lines = BufReader::new(child.stderr.take().expect("stderr")).lines();
    let shown = dir.to_string_lossy().into_owned();
    let _server = Server(child, dir);
    let banner = lines.next().expect("a banner").expect("UTF-8");
    let port: u16 = banner
        .rsplit(':')
        .next()
        .and_then(|s| s.strip_suffix(") started"))
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("bad banner {banner}"));
    std::thread::spawn(move || lines.map_while(Result::ok).for_each(|l| eprintln!("{l}")));
    // Each answer follows a line with its request.
    for part in EXPECTED.split("== ").skip(1) {
        let (query, expected) = part.split_once('\n').expect("a request");
        let out = get(port, &format!("/main.php?{query}")).replace(&shown, "DIR");
        assert_eq!(out, expected, "request {query}");
    }
}
