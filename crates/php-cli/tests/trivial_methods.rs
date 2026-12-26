// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Methods that do nothing but return a property or a literal. A call site
//! that answers them without a frame is tempting (it was tried: no gain in
//! time); these are the cases where the missing frame, or the value read,
//! would show, and where any shortcut of a call would. Properties that are unset, uninitialised,
//! readonly, hooked, magic, references, of another type than the method
//! returns, private in a parent and a child; one site with objects of
//! several classes; temporaries whose release runs a destructor (and its
//! backtrace); possible garbage roots; lazy objects; deprecated,
//! `#[NoDiscard]`, static, by-reference and generator methods; arguments
//! too many, named, unpacked; signals between the calls.
//! Expected: `/usr/bin/php8.5 -n` (with ext/posix for the signals).
//! `observed.php`: what `zend_test`'s observer and its user opcode handlers
//! see of such calls. The C binary at hand has no `zend_test`: its output
//! is that of our own binary, which pushes every frame.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/trivial_methods")
}

fn php(templates: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_php"));
    cmd.args(["-n", "-d", "display_errors=1", "-d", "html_errors=0"])
        .args(["-d", "opcache.file_update_protection=0"])
        .env("BUZZS_JIT_TEMPLATES", templates)
        .current_dir(dir());
    cmd
}

/// Compares line by line first: the first difference is what one wants to see.
fn same(shown: &str, expected: &str, what: &str) {
    let shown = shown.replace(&format!("{}/", dir().display()), "");
    for (n, (a, b)) in shown.lines().zip(expected.lines()).enumerate() {
        assert_eq!(a.trim_end(), b.trim_end(), "{what}, line {}", n + 1);
    }
    assert_eq!(shown.lines().count(), expected.lines().count(), "{what}");
}

fn script(file: &str, expected: &str) {
    for templates in ["0", "1", "always"] {
        for opcache in ["0", "1"] {
            let out = php(templates)
                .args(["-d", &format!("opcache.enable_cli={opcache}"), file])
                .output()
                .expect("run php");
            let what = format!("{file}, templates {templates}, opcache {opcache}");
            same(&String::from_utf8_lossy(&out.stdout), expected, &what);
        }
    }
}

#[test]
fn calls_without_a_frame_answer_as_in_php() {
    script("reads.php", include_str!("trivial_methods/reads.out"));
}

#[test]
fn signals_between_the_calls_are_handled_as_in_php() {
    script("signals.php", include_str!("trivial_methods/signals.out"));
}

#[test]
fn observers_and_user_opcode_handlers_see_every_call() {
    let mut shown = String::new();
    for setting in [
        "observe_all=1",
        "show_opcode_in_user_handler=ZEND_FETCH_OBJ_R",
        "show_opcode_in_user_handler=ZEND_INIT_METHOD_CALL",
        "show_opcode_in_user_handler=ZEND_DO_FCALL",
        "show_opcode_in_user_handler=ZEND_RETURN",
    ] {
        let out = php("1")
            .args(["-d", "opcache.enable_cli=1"])
            .args(["-d", "zend_test.observer.enabled=1", "-d"])
            .arg(format!("zend_test.observer.{setting}"))
            .arg("observed.php")
            .output()
            .expect("run php");
        shown.push_str(&String::from_utf8_lossy(&out.stdout));
    }
    let expected = include_str!("trivial_methods/observed.out");
    same(&shown, expected, "observed.php");
}

/// Later requests of one server, whose call sites keep what they found.
#[test]
fn later_requests_answer_as_the_first() {
    let mut child = php("1")
        .args(["-d", "opcache.enable_cli=1", "-S", "127.0.0.1:0"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run the server");
    // (The server picks the port and names it.)
    let mut lines = BufReader::new(child.stderr.take().expect("stderr")).lines();
    let banner = lines.next().expect("a banner").expect("UTF-8");
    std::thread::spawn(move || lines.map_while(Result::ok).for_each(drop));
    let answers = std::panic::catch_unwind(|| {
        let port = banner.rsplit(':').next().expect("a port");
        let port: u16 = port.trim_end_matches(") started").parse().expect("a port");
        [(); 3].map(|()| {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).expect("connect");
            write!(
                s,
                "GET /reads.php HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n"
            )
            .expect("send");
            let mut out = Vec::new();
            s.read_to_end(&mut out).expect("read");
            let text = String::from_utf8_lossy(&out).into_owned();
            text.split_once("\r\n\r\n")
                .map_or_else(String::new, |(_, b)| b.to_owned())
        })
    });
    let _ = child.kill();
    let _ = child.wait();
    for (n, body) in answers.expect("the requests").iter().enumerate() {
        let expected = include_str!("trivial_methods/reads.out");
        same(body, expected, &format!("request {}", n + 1));
    }
}
