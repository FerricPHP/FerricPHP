// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Files that do nothing but to declare a class, loaded again by later
//! requests, when the class is handed out without running the file: what
//! the class loaders see (their backtraces, the class that is missing), the
//! order of the declared classes and of the included files, the include's
//! value, a parent that is another class this time (an alias, one of an
//! `eval()`), a loader that throws, a class declared twice, hit counts.
//! Expected: `/usr/bin/php8.5 -S` with the same options and requests.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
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

/// What the requests answer, from a server of the PHP `php`.
fn answers(php: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/class_files");
    let dir = dir.canonicalize().expect("the folder");
    let mut child = Command::new(php)
        .args(["-n", "-d", "opcache.enable_cli=1", "-d", "opcache.enable=1"])
        .args(["-d", "opcache.file_update_protection=0"])
        .args(["-d", "memory_limit=1G"])
        .args(["-d", "html_errors=0", "-d", "display_errors=1"])
        .args(["-S", "127.0.0.1:0", "-t"])
        .arg(&dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run the server");
    let mut lines = BufReader::new(child.stderr.take().expect("stderr")).lines();
    let _server = Server(child);
    let banner = lines.next().expect("a banner").expect("UTF-8");
    let port: u16 = banner
        .rsplit(':')
        .next()
        .and_then(|s| s.strip_suffix(") started"))
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("bad banner {banner}"));
    std::thread::spawn(move || lines.map_while(Result::ok).for_each(|l| eprintln!("{l}")));
    let mut out = String::new();
    for q in [
        "", "", "", "parent", "alias", "", "throw", "throw", "missing", "missing", "steps", "",
        "twice", "hits", "alias", "parent", "",
    ] {
        out.push_str(&format!(
            "== {q}\n{}",
            get(port, &format!("/index.php?do={q}"))
        ));
    }
    out.replace(&format!("{}/", dir.display()), "")
}

#[test]
fn class_files_of_later_requests() {
    let expected = include_str!("class_files/expected.out");
    assert_eq!(answers(env!("CARGO_BIN_EXE_php")), expected);
}

/// Writes the expected output anew: `cargo test ... -- --ignored`.
#[test]
#[ignore = "runs /usr/bin/php8.5"]
fn write_class_files_expected() {
    let to = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/class_files/expected.out");
    std::fs::write(to, answers("/usr/bin/php8.5")).expect("write");
}
