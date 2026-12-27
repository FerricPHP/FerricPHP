// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! An include of a file opcache holds is answered in one step
//! (`opcache_quick_include`). What makes an include unusual must still be
//! seen: an `_once` included before, a changed file, a replaced `file`
//! wrapper, a `phar`-named file, another include path or name, an anonymous
//! class, static variables and hit counts.
//! Expected: `/usr/bin/php8.5` with the same options.

use std::process::Command;

fn run(options: &[&str], code: &str) -> String {
    let dir = std::env::temp_dir().join(format!("quick-inc-{}-{}", std::process::id(), {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        N.fetch_add(1, Ordering::Relaxed)
    }));
    std::fs::create_dir_all(&dir).expect("make a folder");
    let dir = dir.canonicalize().expect("the folder");
    let main = dir.join("main.php");
    std::fs::write(&main, code).expect("write the script");
    let mut c = Command::new(env!("CARGO_BIN_EXE_php"));
    c.args(["-n", "-d", "opcache.enable_cli=1", "-d", "display_errors=1"]);
    c.args(["-d", "opcache.file_update_protection=0"]);
    c.args(options).arg(&main).current_dir(&dir);
    let out = c.output().expect("run the CLI");
    let _ = std::fs::remove_dir_all(&dir);
    String::from_utf8_lossy(&out.stdout).replace(&format!("{}/", dir.display()), "")
}

const REPEATS: &str = r#"<?php
$d = __DIR__;
file_put_contents("$d/f.php", '<?php return function () { static $n = 0; return ++$n; };');
file_put_contents("$d/c.php", '<?php class C { static $k = 0; function m() { static $n = 0; return ++$n; } } return 7;');
file_put_contents("$d/a.php", '<?php return new class { public $p = 1; };');
file_put_contents("$d/v.php", '<?php $x = ($x ?? 0) + 1; return $x;');
file_put_contents("$d/x.phar.php", '<?php return "phar name";');
function inc($f) { return include $f; }
function once($f) { return include_once $f; }
for ($i = 0; $i < 3; $i++) { $f = inc("$d/f.php"); echo $f(), $f(), ' '; }
echo "\n";
var_dump(once("$d/c.php"), once("$d/c.php"), once("$d/./c.php"), (new C)->m(), (new C)->m());
for ($i = 0; $i < 3; $i++) echo inc("$d/a.php")->p;
echo "\n";
for ($i = 0; $i < 3; $i++) { include "$d/v.php"; echo inc("$d/v.php"), ' '; }
echo $x, "\n";
for ($i = 0; $i < 3; $i++) echo inc("$d/x.phar.php"), "\n";
mkdir("$d/sub");
for ($i = 0; $i < 3; $i++) echo inc("$d/sub/../v.php"), ' ', once("$d/sub/../v.php"), "\n";
rmdir("$d/sub");
set_include_path($d);
for ($i = 0; $i < 2; $i++) echo inc('v.php'), "\n";
foreach (get_included_files() as $f) echo basename($f), ' ';
echo "\n";
foreach (opcache_get_status()['scripts'] as $p => $s) $h[basename($p)] = $s['hits'];
unset($h['a.php']);
ksort($h);
echo json_encode($h), "\n";
"#;

#[test]
fn repeated_includes() {
    assert_eq!(run(&[], REPEATS), include_str!("quick_includes.out"));
}

const WRAPPER: &str = r#"<?php
$d = __DIR__;
file_put_contents("$d/v.php", '<?php return "file";');
class W {
    public $context; private $at = 0; private $s = '<?php return "wrapper";';
    function stream_open($p, $m, $o, &$op) { return true; }
    function stream_read($n) { $r = substr($this->s, $this->at, $n); $this->at += strlen($r); return $r; }
    function stream_eof() { return $this->at >= strlen($this->s); }
    function stream_stat() { return []; }
    function stream_set_option($o, $a, $b) { return false; }
    function stream_close() {}
}
function inc($f) { return include $f; }
echo inc("$d/v.php"), "\n", inc("$d/v.php"), "\n";
stream_wrapper_unregister('file');
stream_wrapper_register('file', 'W');
echo inc("$d/v.php"), "\n";
stream_wrapper_restore('file');
echo inc("$d/v.php"), "\n";
file_put_contents("$d/v.php", '<?php return "changed";');
touch("$d/v.php", time() - 1000);
clearstatcache();
echo inc("$d/v.php"), "\n";
unlink("$d/v.php");
ini_set('opcache.enable', '0');
echo @inc("$d/v.php") === false ? "gone\n" : "kept\n";
"#;

#[test]
fn a_replaced_wrapper_and_a_changed_file() {
    // (The replaced wrapper is not asked for a file opcache holds.)
    assert_eq!(
        run(&["-d", "opcache.revalidate_freq=0"], WRAPPER),
        "file\nfile\nfile\nfile\nchanged\ngone\n"
    );
    // The timestamp is not looked at again within the request.
    assert_eq!(
        run(&["-d", "opcache.revalidate_freq=60"], WRAPPER),
        "file\nfile\nfile\nfile\nfile\ngone\n"
    );
}

/// What an include found is kept under the name it was asked for by
/// (`QuickSlot`): a file changed, or discarded, after several includes is
/// seen by the next one, under each of its names.
#[test]
fn a_file_changed_after_several_includes() {
    let code = r#"<?php
$f = __DIR__ . '/x.php';
$g = __DIR__ . '/./x.php';
for ($i = 1; $i < 4; $i++) {
    file_put_contents($f, '<?php return ' . str_repeat($i, $i) . ';');
    touch($f, 1000000 + $i);
    clearstatcache();
    for ($j = 0; $j < 3; $j++) {
        echo include $f, ',', include $g, ' ';
    }
    if ($i == 2) {
        opcache_invalidate($f, true);
        echo include $f, ',', include $g, ' ';
    }
    echo count(get_included_files()), "\n";
}
"#;
    let out = run(&["-d", "opcache.revalidate_freq=0"], code);
    assert_eq!(
        out,
        "1,1 1,1 1,1 2\n22,22 22,22 22,22 22,22 2\n333,333 333,333 333,333 2\n"
    );
}
