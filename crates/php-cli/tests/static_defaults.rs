// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The first static access of a class evaluates all its constants, property
//! defaults and static properties, its parent's first, and checks each value
//! against the declared type under strict rules
//! (`zend_update_class_constants`). Expected output: PHP 8.5
//! (`/usr/bin/php8.5`).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SETTINGS: [&str; 9] = [
    "-n",
    "-d",
    "memory_limit=1G",
    "-d",
    "log_errors=0",
    "-d",
    "display_errors=1",
    "-d",
    "error_reporting=-1",
];

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/static_defaults")
}

fn expected(name: &str) -> String {
    std::fs::read_to_string(dir().join(name)).expect("the expected output")
}

fn check(name: &str) {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(SETTINGS)
        .arg(dir().join(format!("{name}.php")))
        .output()
        .expect("run the script");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        expected(&format!("{name}.out")),
        "{name}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn first_access_evaluates_the_class() {
    check("first_access");
}

#[test]
fn evaluated_again_after_a_failure() {
    check("again");
}

#[test]
fn defaults_are_checked_strictly() {
    check("strict");
}

#[test]
fn a_bare_constant_is_resolved_where_it_is_needed() {
    check("bare_constant");
}

#[test]
fn an_attribute_is_instantiated_from_its_own_line() {
    check("attributes");
}

/// The body of `GET path` from the server at `at`.
fn get(at: &str, path: &str) -> String {
    let mut s = TcpStream::connect(at).expect("connect");
    write!(s, "GET {path} HTTP/1.0\r\nHost: {at}\r\n\r\n").expect("send");
    let mut answer = String::new();
    s.read_to_string(&mut answer).expect("the answer");
    let (_, body) = answer.split_once("\r\n\r\n").expect("a header");
    body.to_owned()
}

#[test]
fn a_kept_class_is_evaluated_by_every_request() {
    let mut server = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(SETTINGS)
        .args(["-d", "opcache.enable=1", "-d", "opcache.enable_cli=1"])
        .args(["-S", "127.0.0.1:0", "-t"])
        .arg(dir())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the server");
    let mut lines = BufReader::new(server.stderr.take().expect("its messages")).lines();
    let at = lines
        .by_ref()
        .map_while(Result::ok)
        .find_map(|l| Some(l.split_once("(http://")?.1.split_once(')')?.0.to_owned()));
    let answers = at.as_ref().map(|at| {
        // (The rest of its log is read away, so that it never waits.)
        std::thread::spawn(move || lines.map_while(Result::ok).for_each(drop));
        [1, 2, 3, 3].map(|n| get(at, &format!("/requests.php?n={n}")))
    });
    server.kill().expect("stop the server");
    server.wait().expect("the server's end");
    let answers = answers.expect("the server's address");
    assert_eq!(answers.concat(), expected("requests.out"));
}
