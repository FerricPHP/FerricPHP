// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What property and method sites found is kept from request to request
//! (`php_vm`'s `kept_cache`) where it holds in all of them, and never
//! answers for another class or scope: the same compiled functions meet,
//! request by request, a class of the same name declared under a condition
//! or by `eval` with another layout, with `__get`/`__call` coming and
//! going, a class of a file compiled again (`opcache_invalidate`), a
//! trait's method in two classes, a parent's code run for two subclasses,
//! one file's code and one closure in the scopes of several classes,
//! readonly and `private(set)` properties, dynamic properties at other
//! positions, builtin methods and user ones at one site, and more classes
//! that are gone after the request than are held on to.
//! Expected: `/usr/bin/php8.5 -n -d memory_limit=1G -S` with the same
//! options, the same requests in the same order.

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

fn requests_answer_as_in_php(jit: &str) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/kept_sites");
    let dir = std::env::temp_dir().join(format!("kept-sites-{}-{jit}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("make a folder");
    for entry in std::fs::read_dir(&src).expect("the fixture").flatten() {
        std::fs::copy(entry.path(), dir.join(entry.file_name())).expect("copy");
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .args(["-d", "opcache.enable_cli=1", "-d", "opcache.enable=1"])
        .args(["-d", "opcache.file_update_protection=0"])
        .args(["-d", "html_errors=0", "-d", "display_errors=1"])
        .args(["-S", "127.0.0.1:0", "-t"])
        .arg(&dir)
        .env("BUZZS_JIT", jit)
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
    let folder = dir.to_str().expect("UTF-8");
    let expected = include_str!("kept_sites/expected.out");
    let mut expected = expected.split_inclusive('\n').peekable();
    for (i, v) in [1, 1, 2, 3, 3, 1, 2, 2, 3, 1, 1].iter().enumerate() {
        let n = i + 1;
        let title = format!("== request {n}: v={v}\n");
        assert_eq!(expected.next(), Some(title.as_str()));
        let mut want = String::new();
        while let Some(line) = expected.next_if(|l| !l.starts_with("== request ")) {
            want.push_str(line);
        }
        assert_eq!(
            get(port, &format!("/main.php?v={v}&n={n}")).replace(folder, "%DIR%"),
            want,
            "{title}BUZZS_JIT={jit}"
        );
    }
    assert_eq!(expected.next(), None);
}

#[test]
fn kept_sites_answer_for_the_request_s_classes_and_scopes() {
    for jit in ["1", "0"] {
        requests_answer_as_in_php(jit);
    }
}
