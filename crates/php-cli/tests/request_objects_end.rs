// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! No object outlives the request that made it in a server process. One
//! that did gave its handle back while an object of a later request had it,
//! and the next `new` got the same handle: two live objects with one
//! `spl_object_id()`. (Debug builds also check it at each request's end.)

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Server {
    child: Child,
    port: u16,
    root: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// `php -S` on `files`, which opcache keeps from their first use on.
fn start(name: &str, files: &[(&str, &str)]) -> Server {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("request-objects-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("document root");
    for (name, source) in files {
        std::fs::write(root.join(name), source).expect("write a script");
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "opcache.enable=1"])
        .args(["-d", "opcache.file_update_protection=0"])
        .args(["-d", "error_reporting=8191", "-t"])
        .arg(&root)
        .args(["-S", "127.0.0.1:0"])
        .current_dir(&root)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn php -S");
    let mut lines = BufReader::new(child.stderr.take().expect("stderr")).lines();
    let banner = lines.next().expect("a banner").expect("UTF-8");
    let port: u16 = banner
        .rsplit(':')
        .next()
        .and_then(|s| s.strip_suffix(") started"))
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("bad banner {banner}"));
    std::thread::spawn(move || for _ in lines {});
    Server { child, port, root }
}

/// The body of the response to a GET for `path`.
fn body(port: u16, path: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(30)))
        .expect("timeout");
    write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").expect("send");
    let mut out = String::new();
    s.read_to_string(&mut out).expect("response");
    out.split_once("\r\n\r\n")
        .map_or(String::new(), |(_, b)| b.to_string())
}

const FUNCTIONS: &str = "<?php
function f() { return static fn() => 1; }
class K { static function m() { return static fn() => 2; } }
";

const FIRST: &str = "<?php
require 'f.php';
f();
K::m();
echo 'made';
";

const SECOND: &str = "<?php
$keep = [];
for ($i = 0; $i < 12; $i++) { $keep[] = new stdClass; }
require 'f.php';
echo f() === f() && K::m() === K::m() ? 'same ' : 'other ';
for ($i = 0; $i < 6; $i++) { $keep[] = new stdClass; }
echo implode(',', array_map('spl_object_id', $keep));
";

/// The closure kept for a `static fn` that binds nothing is the request's
/// (php-src master's `EG(lambda_cache)`), though opcache keeps its script.
/// The first script uses each closure once: used more often they became
/// possible roots, and the request's end freed them as such.
#[test]
fn a_cached_static_closure_goes_with_its_request() {
    let srv = start(
        "closure",
        &[
            ("f.php", FUNCTIONS),
            ("first.php", FIRST),
            ("second.php", SECOND),
        ],
    );
    for _ in 0..3 {
        assert_eq!(body(srv.port, "/first.php"), "made");
        assert_eq!(
            body(srv.port, "/second.php"),
            "same 1,2,3,4,5,6,7,8,9,10,11,12,15,16,17,18,19,20"
        );
    }
}

/// The callables a request registered go with it: an autoloader, and a
/// header callback that came too late to run.
#[test]
fn registered_callables_go_with_their_request() {
    let srv = start(
        "callables",
        &[
            (
                "a.php",
                "<?php class L { function load($c) { echo $c; } }
                 echo count(spl_autoload_functions()), ' ';
                 $l = new L; spl_autoload_register([$l, 'load']);
                 class_exists('Nope'); echo ' ', spl_object_id($l);",
            ),
            (
                "h.php",
                "<?php echo 'x'; flush();
                 $f = function () { echo 'never'; };
                 header_register_callback($f); echo spl_object_id($f);",
            ),
        ],
    );
    for _ in 0..3 {
        assert_eq!(body(srv.port, "/a.php"), "0 Nope 1");
        assert_eq!(body(srv.port, "/h.php"), "x1");
    }
}
