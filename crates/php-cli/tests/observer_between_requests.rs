// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What an extension installs at module startup, the observer's hooks and
//! the user opcode handlers, serves every request of the process
//! (`zend_observer_fcall_register`, `zend_set_user_opcode_handler`), not
//! only the first. Seen through ext/zend_test under `php -S`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::Duration;

/// What three requests of one server answer to a script that calls `A::f()`.
fn three_requests(name: &str, options: &[&str]) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("observer-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("make a folder");
    std::fs::write(
        dir.join("x.php"),
        "<?php class A { function f() { return 1; } } (new A)->f(); echo \"end\\n\";",
    )
    .expect("write the script");
    let mut server = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .args(options.iter().flat_map(|o| ["-d", *o]))
        .args(["-S", "127.0.0.1:0", "-t"])
        .arg(&dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the server");
    let log = BufReader::new(server.stderr.take().expect("the log"));
    let port: u16 = log
        .lines()
        .map_while(Result::ok)
        .find_map(|l| {
            let at = l.split_once("http://127.0.0.1:")?.1;
            at.split(')').next()?.parse().ok()
        })
        .expect("the server's port");
    let answers = (0..3)
        .map(|_| {
            let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
            s.set_read_timeout(Some(Duration::from_secs(60)))
                .expect("timeout");
            write!(s, "GET /x.php HTTP/1.0\r\n\r\n").expect("send");
            let mut out = String::new();
            s.read_to_string(&mut out).expect("read");
            out.split_once("\r\n\r\n").expect("a body").1.to_owned()
        })
        .collect();
    let _ = server.kill();
    let _ = server.wait();
    let _ = std::fs::remove_dir_all(&dir);
    answers
}

#[test]
fn the_observer_sees_every_request() {
    for opcache in ["opcache.enable=0", "opcache.enable=1"] {
        let answers = three_requests(
            opcache,
            &[
                opcache,
                "zend_test.observer.enabled=1",
                "zend_test.observer.observe_all=1",
            ],
        );
        assert!(
            answers[0].contains("<!-- init A::f() -->") && answers[0].contains("</A::f>"),
            "{answers:?}"
        );
        assert_eq!(answers[0], answers[1], "{opcache}");
        assert_eq!(answers[0], answers[2], "{opcache}");
    }
}

#[test]
fn user_opcode_handlers_serve_every_request() {
    let answers = three_requests(
        "opcodes",
        &[
            "zend_test.observer.enabled=1",
            "zend_test.observer.show_opcode_in_user_handler=ZEND_ECHO",
        ],
    );
    assert!(answers[0].contains("ZEND_ECHO"), "{answers:?}");
    assert_eq!(answers[0], answers[1]);
    assert_eq!(answers[0], answers[2]);
}
