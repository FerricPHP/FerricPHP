// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A class opcache keeps has its default property values from one request
//! to the next when they are the declaration's literals; what a request
//! computes (a constant's or a static property's value, a default naming a
//! constant) or writes to an object is the request's.
//! Expected: `/usr/bin/php8.5 -S` with the same options, each request.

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

const CLASSES: &str = r#"<?php
class Plain {
    const LIMIT = 3;
    public $a = [1, 'second']; public ?string $s = 'text of some length'; public float $f = 2; public $n; public int $u;
}
class Child_ extends Plain { protected $b = ['k' => ['deep' => 1]]; function b() { $this->b['k']['deep']++; return $this->b['k']['deep']; } }
class Named { public $v = N; public $l = self::L; const L = N . '!'; }
class Stat { public $p = 'p'; static $s = 1; static $arr = [1]; }
"#;

const MAIN: &str = r#"<?php
define('N', $_GET['n']);
spl_autoload_register(function ($c) { echo "<$c>"; include_once __DIR__ . '/classes.php'; });
$p = new \Plain; $p->a[] = 3; $p->s .= '.'; $p->f += .5;
var_dump($p);
echo json_encode([new Plain, new Named, Plain::LIMIT, get_class_vars('Plain')]), "\n";
$c = new Child_; echo $c->b(), $c->b(), (new Child_)->b(), "\n";
new Stat; Stat::$s++; Stat::$arr[] = 2; echo Stat::$s, count(Stat::$arr), "\n";
var_dump(class_exists('No\Such'), class_exists('bad-name, longer than sixteen'), class_exists("Bad\0name"));
var_dump(class_exists("\\Utf8\xc3\xa9Name_with_letters9"));
"#;

const EXPECTED: &str = include_str!("class_defaults_between_requests.out");

#[test]
fn literal_defaults_stay_and_computed_ones_do_not() {
    let dir = std::env::temp_dir().join(format!("class-defaults-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("make a folder");
    std::fs::write(dir.join("classes.php"), CLASSES).expect("write");
    std::fs::write(dir.join("main.php"), MAIN).expect("write");
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "opcache.enable_cli=1", "-d", "opcache.enable=1"])
        .args(["-d", "opcache.file_update_protection=0"])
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
    let _server = Server(child, dir);
    let banner = lines.next().expect("a banner").expect("UTF-8");
    let port: u16 = banner
        .rsplit(':')
        .next()
        .and_then(|s| s.strip_suffix(") started"))
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("bad banner {banner}"));
    // What the server says goes to the test's output, for a failure's sake.
    std::thread::spawn(move || lines.map_while(Result::ok).for_each(|l| eprintln!("{l}")));
    for n in ["one", "two", "tre", "one"] {
        let out = get(port, &format!("/main.php?n={n}"));
        assert_eq!(out, EXPECTED.replace("one", n), "request {n}");
    }
}
