// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a call site or property access learned about a class stays from one
//! request to the next only while the class does: the same names for other
//! classes (another parent, `eval`, an edited file), functions run on objects
//! of several classes, files and closures run in several scopes.
//! Expected: `/usr/bin/php8.5 -S` with the same options, the same requests.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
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

/// The page, without what differs from run to run.
fn page(port: u16, dir: &Path, v: u32) -> String {
    let out = get(port, &format!("/main.php?v={v}"));
    let out = out.replace(&format!("{}/", dir.display()), "");
    format!("== {v}\n{out}")
}

#[test]
fn caches_kept_between_requests_follow_the_classes() {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/kept_caches");
    let dir = std::env::temp_dir().join(format!("kept-caches-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("make a folder");
    for f in ["main.php", "lib.php", "leaf.php", "tpl.php"] {
        std::fs::copy(from.join(f), dir.join(f)).expect("copy");
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "opcache.enable_cli=1", "-d", "opcache.enable=1"])
        .args(["-d", "opcache.file_update_protection=0"])
        .args(["-d", "opcache.revalidate_freq=0"])
        .args(["-d", "html_errors=0", "-d", "display_errors=1"])
        .args(["-S", "127.0.0.1:0", "-t"])
        .arg(&dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run the server");
    // The server picks the port and names it: one picked here could be
    // another test's by the time the server binds it.
    let mut lines = BufReader::new(child.stderr.take().expect("stderr")).lines();
    let _server = Server(child, dir.clone());
    let banner = lines.next().expect("a banner").expect("UTF-8");
    let port: u16 = banner
        .rsplit(':')
        .next()
        .and_then(|s| s.strip_suffix(") started"))
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("bad banner {banner}"));
    // What the server says goes to the test's output, for a failure's sake.
    std::thread::spawn(move || lines.map_while(Result::ok).for_each(|l| eprintln!("{l}")));
    let mut out = String::new();
    for v in [1, 1, 3, 2, 2, 4, 1, 5, 5, 2, 1] {
        out.push_str(&page(port, &dir, v));
    }
    // The classes change: other slots, other rights, another method first.
    std::thread::sleep(Duration::from_millis(1100));
    let lib = std::fs::read_to_string(dir.join("lib.php")).expect("read");
    let lib = lib
        .replace(
            "class P2 {",
            "class P2 { public $new1 = 1; public $new2 = 2;",
        )
        .replace("protected $prot = 'other'", "public $prot = \"opened\"")
        .replace(
            "function name() { return 'P1'",
            "function other() {} function name() { return \"P1b\"",
        );
    std::fs::write(dir.join("lib.php"), lib).expect("write");
    for v in [1, 1, 2, 1, 6] {
        out.push_str(&page(port, &dir, v));
    }
    let expected = std::fs::read_to_string(from.join("expected.out")).expect("read");
    assert_eq!(out, expected);
}
