// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! libzip is bound lazily (php-zip's build.rs). ext/zip's registration
//! used to ask the loaded library for `ZipArchive::LIBZIP_VERSION`
//! (`zip_libzip_version()`, which C's `MINIT` stores), and so loaded
//! libzip, and with it libcrypto, libz and libbz2, at every start-up. The
//! constant's value is now computed when it is first read
//! (`ClassBuilder::lazy_constant`), and every reader of it sees what
//! php8.5 shows. Expected: `/usr/bin/php8.5 -n -d memory_limit=1G -d
//! extension=zip` (built against libzip 1.7.3; `{V}` is the version, `{L}`
//! its length).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// The libzip version our `php` reports.
fn version() -> String {
    let out = php(&["-r", "echo ZipArchive::LIBZIP_VERSION;"]);
    assert!(!out.is_empty(), "no LIBZIP_VERSION");
    out
}

fn php(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .args(args)
        .output()
        .expect("spawn php");
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

/// `template` with the version `v` and its length filled in.
fn fill(template: &str, v: &str) -> String {
    template
        .replace("{L1}", &(v.len() + 1).to_string())
        .replace("{L}", &v.len().to_string())
        .replace("{V}", v)
}

#[test]
#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
fn startup_leaves_libzip_unloaded_until_its_version_is_read() {
    let code = r#"
        $loaded = function (array $libs) {
            $maps = file_get_contents('/proc/self/maps');
            return implode('', array_map(fn($l) => (int) str_contains($maps, $l), $libs));
        };
        $all = ['libzip', 'libcrypto', 'libz.so', 'libbz2'];
        echo $loaded($all), ' ';
        $r = new ReflectionClass('ZipArchive');
        echo ZipArchive::CREATE, (int) $r->hasConstant('LIBZIP_VERSION'), ' ', $loaded($all), ' ';
        $c = 'ZipArchive';
        $v = $c::LIBZIP_VERSION;
        echo $loaded(['libzip']);
    "#;
    assert_eq!(php(&["-r", code]), "0000 11 0000 1");
}

const READERS: &str = r#"<?php
class Sub extends ZipArchive {
    const MINE = parent::LIBZIP_VERSION . '!';
    function viaStatic() { return static::LIBZIP_VERSION; }
    function viaSelf() { return self::LIBZIP_VERSION; }
}
class Holder { const V = ZipArchive::LIBZIP_VERSION; public $p = ZipArchive::LIBZIP_VERSION; static $s = [ZipArchive::LIBZIP_VERSION]; }
function withDefault($v = ZipArchive::LIBZIP_VERSION) { return $v; }
enum E: string { case A = ZipArchive::LIBZIP_VERSION; }
var_dump(ZipArchive::LIBZIP_VERSION, constant('ZipArchive::LIBZIP_VERSION'), defined('ZipArchive::LIBZIP_VERSION'));
$c = 'ZipArchive'; $n = 'LIBZIP_VERSION'; $z = new ZipArchive; $s = new Sub;
var_dump($c::LIBZIP_VERSION, ZipArchive::{$n}, $z::LIBZIP_VERSION);
var_dump($s->viaStatic(), $s->viaSelf(), Sub::MINE, Sub::LIBZIP_VERSION);
var_dump(Holder::V, (new Holder)->p, Holder::$s[0], withDefault(), E::A->value);
debug_zval_dump(ZipArchive::LIBZIP_VERSION);
$rc = new ReflectionClass('ZipArchive');
var_dump($rc->getConstant('LIBZIP_VERSION'), $rc->hasConstant('LIBZIP_VERSION'));
$all = $rc->getConstants(); var_dump($all['LIBZIP_VERSION'], array_search('LIBZIP_VERSION', array_keys($all)) === array_search('EM_UNKNOWN', array_keys($all)) + 1);
$k = new ReflectionClassConstant('ZipArchive', 'LIBZIP_VERSION');
var_dump($k->getValue(), $k->getModifiers(), $k->isFinal(), $k->getDeclaringClass()->name, $k->isEnumCase(), $k->getAttributes(), $k->getDocComment());
echo $k, new ReflectionClassConstant('Sub', 'LIBZIP_VERSION'), new ReflectionClassConstant('Sub', 'MINE'), new ReflectionClassConstant('Holder', 'V');
echo new ReflectionParameter('withDefault', 'v'), "\n";
var_dump((new ReflectionParameter('withDefault', 'v'))->getDefaultValue());
var_dump((new ReflectionClass('Sub'))->getConstants()['MINE']);
foreach (explode("\n", (string)$rc) as $l) if (str_contains($l, 'LIBZIP')) echo $l, "\n";
echo json_encode([ZipArchive::LIBZIP_VERSION]), "\n";
var_export(ZipArchive::LIBZIP_VERSION); echo "\n";
"#;

#[test]
fn every_reader_sees_the_libzip_version() {
    let dir = std::env::temp_dir().join(format!("zip-lazy-load-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("make a folder");
    let file = dir.join("readers.php");
    std::fs::write(&file, READERS).expect("write");
    let out = php(&[file.to_str().expect("UTF-8 path")]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out, fill(include_str!("zip_lazy_load.out"), &version()));
}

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
    text.split_once("\r\n\r\n")
        .map_or("", |(_, b)| b)
        .to_owned()
}

/// The value a request computed is gone at its end, and the next request
/// computes it again (`php -S`, one process).
#[test]
fn each_request_reads_the_libzip_version() {
    let dir = std::env::temp_dir().join(format!("zip-lazy-server-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("make a folder");
    std::fs::write(
        dir.join("v.php"),
        "<?php $c = 'ZipArchive'; echo $c::LIBZIP_VERSION, ' ', constant('ZipArchive::LIBZIP_VERSION'), ' ',\n\
         (new ReflectionClassConstant('ZipArchive', 'LIBZIP_VERSION'))->getValue(), \"\\n\";\n\
         debug_zval_dump(ZipArchive::LIBZIP_VERSION);\n",
    )
    .expect("write");
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-S", "127.0.0.1:0", "-t"])
        .arg(&dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run the server");
    let mut lines = BufReader::new(child.stderr.take().expect("stderr")).lines();
    let _server = Server(child, dir);
    let banner = lines.next().expect("a banner").expect("UTF-8");
    let port: u16 = banner
        .rsplit(':')
        .next()
        .and_then(|s| s.strip_suffix(") started"))
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("bad banner {banner}"));
    std::thread::spawn(move || lines.map_while(Result::ok).for_each(|l| eprintln!("{l}")));
    let expected = fill("{V} {V} {V}\nstring({L}) \"{V}\" interned\n", &version());
    for n in 0..3 {
        assert_eq!(get(port, "/v.php"), expected, "request {n}");
    }
}
