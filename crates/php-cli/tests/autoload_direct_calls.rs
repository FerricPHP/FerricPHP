// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Class loaders of every kind of callable, called straight on their op
//! array or through the general call: what they see (scope, `static`,
//! arguments, backtrace), and loaders that throw, unregister themselves,
//! load another class or take the name by reference; the loader table changed
//! by a running loader (C walks it by slot). Expected output from
//! `php8.5 -n`.

use std::process::Command;

const SCRIPT: &str = r#"<?php
function trace($what) {
    $t = [];
    foreach (debug_backtrace() as $f) {
        $t[] = ($f['class'] ?? '') . ($f['type'] ?? '') . $f['function'] . ':' . ($f['line'] ?? '-')
            . '(' . implode(',', array_map(fn($a) => is_string($a) ? $a : gettype($a), $f['args'] ?? [])) . ')';
    }
    echo $what, ' ', implode(' < ', $t), "\n";
}
function plain($c) { trace("plain $c"); }
class L {
    public $n = 1;
    function pub($c, $more = 'none') { $this->n++; trace("pub $c $more $this->n " . static::class . func_num_args()); }
    private function priv($c) { trace("priv $c"); }
    static function stat($c) { trace("stat $c " . static::class); }
    function __call($m, $a) { echo "call $m ", implode(',', $a), "\n"; }
    static function __callStatic($m, $a) { echo "callStatic $m ", implode(',', $a), "\n"; }
    function add() { spl_autoload_register([$this, 'priv']); }
    function remove() { spl_autoload_unregister([$this, 'priv']); }
    function __invoke($c) { echo "invoke $c\n"; }
}
class M extends L {}
$captured = 'cap';
$loaders = [
    'plain', [new L, 'pub'], [new M, 'pub'], ['L', 'stat'], ['M', 'stat'], 'M::stat', [new L, 'magic'],
    ['L', 'magicStatic'], new L, function ($c) use ($captured) { trace("closure $c $captured"); },
    static fn(string $c) => print("arrow $c\n"), plain(...), (new M)->pub(...),
    function (&$c) { echo "ref $c\n"; $c = 'changed'; },
    function (int $c) { echo "never\n"; },
    function (...$c) { echo "variadic ", implode(',', $c), "\n"; },
    function () { echo "none ", func_get_args()[0], "\n"; },
    function ($c) { static $n = 0; $n++; echo "static $n\n"; },
];
foreach ($loaders as $l) {
    spl_autoload_register($l);
    try { var_dump(class_exists('Nope')); } catch (TypeError $e) { echo preg_replace('/, called.*/', '', $e->getMessage()), "\n"; }
    try { new Missing\Thing(1); } catch (Error $e) { echo get_class($e), ' ', $e->getLine(), "\n"; }
    spl_autoload_unregister($l);
}
$l = new L;
$l->add();
class_exists('Private1');
// (From here `[$l, 'priv']` is `__call`, not the method registered.)
var_dump(spl_autoload_unregister([$l, 'priv']), count(spl_autoload_functions()));
spl_autoload_register([$l, 'magic']);
var_dump(spl_autoload_unregister([$l, 'magic']));
$l->remove();
echo count(spl_autoload_functions()), "\n";

// Nested, self-unregistering, throwing, declaring.
$once = function ($c) use (&$once) { echo "once $c\n"; spl_autoload_unregister($once); };
$second = function ($c) {
    echo "second $c\n";
    if ($c === 'Outer') { eval('class Outer extends Inner {}'); }
    if ($c === 'Inner') { eval('class Inner { const X = Dep::Y; }'); }
    if ($c === 'Dep') { eval('class Dep { const Y = 5; }'); }
    if ($c === 'Thrower') { throw new LogicException("no $c"); }
};
spl_autoload_register($once);
spl_autoload_register($second);
var_dump(class_exists('First'));
echo Outer::X, "\n";
try { Thrower::f(); } catch (LogicException $e) { echo $e->getMessage(), ' ', $e->getLine(), ' ', count($e->getTrace()), "\n"; }
try { array_map(fn($x) => $x instanceof Thrower ? 1 : class_exists($x), ['Thrower']); } catch (LogicException $e) { echo $e->getMessage(), "\n"; }
function typed(?Undeclared $x) { return 1; }
echo typed(null), "\n";
var_dump(is_callable('Gone::f'), is_subclass_of('Gone2', 'L'));

// The table changed by a running loader: C moves on by slot.
spl_autoload_unregister($second);
$log = function ($n, $do = null) use (&$log) {
    return function ($c) use ($n, $do) { echo $n, ' '; if ($do) { $do(); } };
};
$run = function (...$fs) {
    foreach ($fs as $f) { spl_autoload_register($f); }
    class_exists('Walk'); echo "| "; class_exists('Walk2'); echo "\n";
    foreach (spl_autoload_functions() as $f) { spl_autoload_unregister($f); }
};
$b = $log('b'); $c = $log('c'); $d = $log('d'); $new = $log('new');
$a = $log('a', function () use (&$a) { spl_autoload_unregister($a); });
$run($a, $b, $c); $run($b, $a, $c, $d); $run($b, $c, $a);
$a = $log('a', function () use ($b) { spl_autoload_unregister($b); });
$run($b, $a, $c, $d); $run($a, $b, $c, $d); $run($c, $b, $d, $a);
$a = $log('a', function () use ($new) { spl_autoload_register($new, true, true); });
$run($a, $b); $run($b, $a, $c);
$a = $log('a', function () use ($new) { spl_autoload_register($new); });
$run($a, $b); $run($b, $a);
$a = $log('a', function () use (&$a) { spl_autoload_unregister($a); spl_autoload_register($a); });
$run($b, $a);
"#;

fn main_output() -> String {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("autoload-direct-calls");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("t.php");
    std::fs::write(&file, SCRIPT).expect("write");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg("-n")
        .arg(&file)
        .output()
        .expect("run");
    String::from_utf8_lossy(&out.stdout).replace(&*file.to_string_lossy(), "t.php")
}

#[test]
fn class_loaders_of_every_kind() {
    assert_eq!(main_output(), include_str!("autoload_direct_calls.out"));
}
