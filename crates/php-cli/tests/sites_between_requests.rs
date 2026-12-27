// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What a request's property and method sites found for a class is that
//! request's, whatever the server keeps between requests (compiled
//! functions, linked classes, their caches): the same compiled functions
//! and methods meet, request by request, classes of the same names
//! declared differently (properties in another order, private instead of
//! public, `__get`/`__call` instead of the member), a class whose file is
//! rewritten between two requests, a method whose class is linked to a
//! parent that is a subclass of the protected member's class in one
//! request and is not in the next, a readonly and a typed property read
//! and written, two classes at one site in turn, a private property
//! beside a subclass's public one of the same name, and a closure bound
//! to one scope or another.
//! Expected: `/usr/bin/php8.5 -S` with the same options, the same
//! requests in the same order.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime};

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

/// `changing.php` made version `version`'s, its modification time later
/// than the last version's by more than opcache's one-second granularity.
fn put_changing(dir: &Path, version: u32, step: u64) {
    let text = std::fs::read(dir.join(format!("changing_{version}.txt"))).expect("read");
    let path = dir.join("changing.php");
    std::fs::write(&path, text).expect("write");
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000 + 10 * step);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|f| f.set_modified(at))
        .expect("set the time");
}

fn requests_answer_as_in_php(jit: &str) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/sites_between_requests");
    let dir = std::env::temp_dir().join(format!("sites-{}-{jit}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("make a folder");
    for entry in std::fs::read_dir(&src).expect("the fixture").flatten() {
        std::fs::copy(entry.path(), dir.join(entry.file_name())).expect("copy");
    }
    let (mut version, mut step) = (1, 0);
    put_changing(&dir, version, step);
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "opcache.enable_cli=1", "-d", "opcache.enable=1"])
        .args(["-d", "opcache.file_update_protection=0"])
        .args(["-d", "opcache.revalidate_freq=0"])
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
    let expected = include_str!("sites_between_requests/expected.out");
    let mut expected = expected.split_inclusive('\n').peekable();
    let mut n = 0;
    for s in "1 1 2 2 1 swap 1 1 2 swap 2 1 1 2".split(' ') {
        if s == "swap" {
            version = 3 - version;
            step += 1;
            put_changing(&dir, version, step);
            continue;
        }
        n += 1;
        let title = format!("== request {n}: v={s}, changing {version}\n");
        assert_eq!(expected.next(), Some(title.as_str()));
        let mut want = String::new();
        while let Some(line) = expected.next_if(|l| !l.starts_with("== request ")) {
            want.push_str(line);
        }
        assert_eq!(
            get(port, &format!("/main.php?v={s}")),
            want,
            "{title}BUZZS_JIT={jit}"
        );
    }
    assert_eq!(expected.next(), None);
}

#[test]
fn a_request_s_sites_answer_for_its_own_classes_and_scopes() {
    for jit in ["1", "0"] {
        requests_answer_as_in_php(jit);
    }
}
