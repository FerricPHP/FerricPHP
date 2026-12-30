// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Typed properties that nothing has been assigned to: static ones
//! (`statics.php`), those of an object used as an object or an array
//! (`objects.php`; `lazy.php`: of lazy ones), and static ones from one
//! request to the next (`requests.php`). `uninitialized/NAME.out` is the output of PHP master.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/uninitialized")
}

fn as_php(name: &str, expected: &str) {
    for opcache in ["0", "1"] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d", "memory_limit=1G", "-d"])
            .arg(format!("opcache.enable_cli={opcache}"))
            .args(["-d", "opcache.file_update_protection=0"])
            .arg(folder().join(name))
            .output()
            .expect("run the script");
        let stdout = String::from_utf8_lossy(&out.stdout);
        for (n, (ours, theirs)) in stdout.lines().zip(expected.lines()).enumerate() {
            assert_eq!(ours, theirs, "{name}, line {}, opcache {opcache}", n + 1);
        }
        assert_eq!(stdout, expected, "{name}, opcache {opcache}");
    }
}

#[test]
fn static_properties() {
    as_php("statics.php", include_str!("uninitialized/statics.out"));
}

#[test]
fn properties_of_objects() {
    as_php("objects.php", include_str!("uninitialized/objects.out"));
}

#[test]
fn properties_of_lazy_objects() {
    as_php("lazy.php", include_str!("uninitialized/lazy.out"));
}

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
    text.split_once("\r\n\r\n")
        .map_or_else(String::new, |(_, body)| body.to_owned())
}

/// Seven requests to one server, the class linked by the first and kept.
#[test]
fn static_properties_of_the_next_request() {
    for opcache in ["0", "1"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d"])
            .arg(format!("opcache.enable_cli={opcache}"))
            .args(["-d", "opcache.file_update_protection=0"])
            .args(["-S", "127.0.0.1:0", "-t"])
            .arg(folder())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the server");
        let mut log = BufReader::new(child.stderr.take().expect("its log"));
        let server = Server(child);
        let mut line = String::new();
        let port = loop {
            line.clear();
            assert_ne!(log.read_line(&mut line).expect("read"), 0, "no server");
            if let Some((_, rest)) = line.split_once("http://127.0.0.1:") {
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                break digits.parse().expect("a port");
            }
        };
        std::thread::spawn(move || std::io::copy(&mut log, &mut std::io::sink()));
        let out: String = (1..=7)
            .map(|n| get(port, &format!("/requests.php?n={n}")))
            .collect();
        drop(server);
        assert_eq!(
            out,
            include_str!("uninitialized/requests.out"),
            "opcache {opcache}"
        );
    }
}
