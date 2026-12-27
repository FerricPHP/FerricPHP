// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Static variables at the top level of an `eval()`'d or included file: they
//! are there while the file runs, and go with it; a file that includes itself
//! has its own in each run (ref: `zend_include_or_eval`'s
//! `zend_destroy_static_vars`). Those of its functions and methods stay when
//! it is included again.

use std::io::Write;
use std::process::{Command, Stdio};

/// Expected output: PHP 8.5. Debug builds fill freed memory, so that a
/// variable kept there does not go unnoticed.
#[test]
fn a_files_static_variables_live_as_long_as_it_runs() {
    let included = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("file_statics.php");
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .env("BUZZS_POISON_FREED", "1")
        .env("INCLUDED", &included)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the CLI");
    child
        .stdin
        .take()
        .expect("CLI stdin")
        .write_all(SCRIPT.as_bytes())
        .expect("write the script");
    let out = child.wait_with_output().expect("run the script");
    assert_eq!(String::from_utf8_lossy(&out.stdout), EXPECTED);
    assert!(out.status.success(), "{out:?}");
}

const SCRIPT: &str = r#"<?php
class D { public $n = 0; function __construct(public $name) {} function __destruct() { echo "end of $this->name\n"; } }
function counted($file) { return include $file; }
function evaluated() { return eval('static $n = 1; static $o = new D("evaluated"); $o->n += $n++; return [$n, $o->n];'); }
function late() { eval('static $o = new D("late"); echo $o->name, " made\n";'); echo "still there\n"; }
$file = getenv('INCLUDED');
file_put_contents($file, '<?php static $n = 1; static $o = new D("included"); $o->n += $n++; $f = function () { static $c = 0; return ++$c; }; $f(); return [$n, $o->n, $f()];');
echo json_encode(eval('static $n = 1; static $o = new D("top"); $o->n += $n++; return [$n, $o->n];')), "\n";
echo $n, ' ', $o->n, "\n";
$o = null;
echo json_encode(include $file), "\n";
$o = null;
echo json_encode([counted($file), counted($file)]), "\n";
echo json_encode([evaluated(), evaluated()]), "\n";
late();
try { eval('static $o = new Missing;'); } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { eval('static $o = 5; $o++; throw new Exception("thrown after $o");'); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
$g = eval('static $kept = 5; return function () use (&$kept) { return $kept++; };');
echo $g(), $g(), $kept, "\n";
file_put_contents($file, '<?php static $o = new D("level " . ++$GLOBALS["level"]); for ($i = 0; $i < 3; $i++) { static $n = 0; $n++; if ($i === 1 && $GLOBALS["level"] < 3) { $kept = $i; include __FILE__; $i = $kept; } } echo $GLOBALS["level"], " $n ", $o->name, "\n";');
touch($file, time() + 100);
clearstatcache();
$level = 0;
counted($file);
echo "--\n";
$level = 0;
include $file;
echo "--\n";
$o = null;
file_put_contents($file, '<?php $kept_file = function () {}; static $o = new D("kept level " . ++$GLOBALS["level"]); for ($i = 0; $i < 3; $i++) { static $n = 0; $n++; if ($i === 1 && $GLOBALS["level"] < 3) { $kept = $i; include __FILE__; $i = $kept; } } echo $GLOBALS["level"], " $n ", $o->name, "\n";');
touch($file, time() + 200);
clearstatcache();
$level = 0;
counted($file);
echo "--\n";
$level = 0;
include $file;
echo "--\n";
$o = null;
file_put_contents($file, '<?php if (!function_exists("f")) { function f() { static $n = 0, $o = new D("f()"); return ++$n; } class A { public $h { get { static $n = 0; return ++$n; } } function m() { static $n = 0; return ++$n; } static function s() { static $n = 0; return ++$n; } } trait T { function t() { static $n = 0; return ++$n; } } class B extends A { use T; } function g() { static $n = 0; while (true) { static $m = 10; yield [++$n, ++$m]; } } } return function () { static $n = 0; return ++$n; };');
touch($file, time() + 300);
clearstatcache();
$all = fn() => json_encode([f(), (new A)->m(), (new B)->m(), A::s(), B::s(), (new B)->t(), (new A)->h]);
$one = include $file;
$running = g();
echo $all(), $one(), json_encode($running->current()), "\n";
$two = include $file;
$running->next();
echo $all(), $one(), $two(), json_encode($running->current()), "\n";
$three = counted($file);
echo $all(), $one(), $two(), $three(), json_encode(g()->current()), "\n";
unlink($file);
// The main script's own go before the shutdown functions run.
static $own = new D("main script");
unset($own);
register_shutdown_function(function () { echo "shutdown\n"; });
echo "last line\n";
"#;

const EXPECTED: &str = r#"[2,1]
2 1
end of top
[2,1,2]
end of included
end of included
end of included
[[2,1,2],[2,1,2]]
end of evaluated
end of evaluated
[[2,1],[2,1]]
late made
still there
end of late
Class "Missing" not found
thrown after 6
567
3 3 level 3
3 3 level 3
end of level 2
3 3 level 3
end of level 1
end of level 3
--
3 3 level 3
3 3 level 3
end of level 2
3 3 level 3
end of level 1
--
end of level 3
3 3 kept level 3
3 3 kept level 3
end of kept level 2
3 3 kept level 3
end of kept level 1
end of kept level 3
--
3 3 kept level 3
3 3 kept level 3
end of kept level 2
3 3 kept level 3
end of kept level 1
--
end of kept level 3
[1,1,2,1,2,1,1]1[1,11]
[2,3,4,3,4,2,2]21[2,12]
[3,5,6,5,6,3,3]321[3,13]
last line
end of main script
shutdown
end of f()
"#;
