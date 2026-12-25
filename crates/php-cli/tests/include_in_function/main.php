<?php
// Includes from inside functions: the included code runs with the
// function's variables, and what it leaves there belongs to that call
// only. (The engine keeps a function's symbol table for its next call
// when the call left nothing in it.)
function show(string $label, ...$v): void { echo $label, ': ', implode(' ', array_map('json_encode', $v)), "\n"; }
$d = __DIR__;

// A class loader's shape: one small function includes every file.
$load = static function ($file) { return include $file; };
show('loader', $load("$d/nothing.php"), $load("$d/nothing.php"), $load("$d/vars.php"), $load("$d/nothing.php"));

function vars_of(string $file, int $n = 0) { $r = include $file; return [$r, array_keys(get_defined_vars()), get_defined_vars()['fromFile'] ?? null, $other ?? null]; }
show('nothing', vars_of("$d/nothing.php"), vars_of("$d/nothing.php", 2));
show('vars', vars_of("$d/vars.php", 3), vars_of("$d/vars.php", 4));
show('nothing again', vars_of("$d/nothing.php", 5));
function twice(string $file) { include $file; include $file; return [$fromFile, $other]; }
show('twice', twice("$d/vars.php"), twice("$d/vars.php"));

function same_name($file) { $r = include $file; return [$r, $file]; }
show('same name', same_name("$d/same.php"), same_name("$d/same.php"), same_name("$d/nothing.php") === [1, "$d/nothing.php"]);
show('through another file', same_name("$d/outer.php"), same_name("$d/outer.php"));
function reached($file) { $r = include $file; return [$r, $file, array_keys(get_defined_vars())]; }
show('extract in the file', reached("$d/extracts.php"), reached("$d/nothing.php")[2]);
show('eval in the file', reached("$d/evals.php"), reached("$d/evals.php"));
function once_again($file) { $a = include_once $file; $file = 'mine'; $b = include_once __DIR__ . '/same.php'; return [$a, $b, $file]; }
show('include_once', once_again("$d/same.php"), once_again("$d/nothing.php"));
function unsetting($file) { $r = include $file; return [$r, isset($file), array_keys(get_defined_vars())]; }
show('unset', unsetting("$d/unsets.php"), unsetting("$d/unsets.php"), unsetting("$d/nothing.php")[1]);

function no_variables() { return include __DIR__ . '/nothing.php'; }
show('no variables', no_variables(), no_variables(), no_variables());
function nest(int $depth) { return include __DIR__ . '/again.php'; }
show('nested', nest(1), nest(3), nest(2));

// Other users of a function's table: none of it stays for the next call.
function dynamic(string $name, $value) { $$name = $value; $names = array_keys(get_defined_vars()); sort($names); return [$names, compact('name')]; }
show('dynamic', dynamic('a', 1), dynamic('b', 2), dynamic('name', 3));
function extracted(array $from) { extract($from); return [isset($x) ? $x : null, isset($y) ? $y : null, count(get_defined_vars())]; }
show('extract', extracted(['x' => 1]), extracted(['y' => 2]), extracted([]));
function evaluated(int $i) { eval('$made' . $i . ' = $i * 2;'); return get_defined_vars(); }
show('eval', evaluated(1), evaluated(2));
function only_reads(int $i, $later = null) { $before = get_defined_vars(); $later = $i; return [$before, get_defined_vars(), compact('i', 'later')]; }
show('reads', only_reads(1), only_reads(2));
function unset_through_name(int $i, $gone = 'here') { $n = 'gone'; if ($i % 2) { unset($$n); } return [isset($gone), array_key_exists('gone', get_defined_vars())]; }
show('unset by name', unset_through_name(1), unset_through_name(2), unset_through_name(3));

// Methods, generators and a throw on the way out.
class Loader {
    public $prefix = 'p';
    function load($file) { $r = include $file; return [$r, isset($this), array_keys(get_defined_vars())]; }
    static function sload($file) { return [include $file, array_keys(get_defined_vars())]; }
}
show('methods', (new Loader)->load("$d/vars.php"), (new Loader)->load("$d/nothing.php"), Loader::sload("$d/vars.php"), Loader::sload("$d/nothing.php"));
function gen($file) { $r = include $file; yield $r; yield array_keys(get_defined_vars()); }
foreach ([gen("$d/vars.php"), gen("$d/nothing.php")] as $g) { show('generator', iterator_to_array($g)); }
function failing($file) { try { include $file; } catch (RuntimeException $e) { return [$e->getMessage(), $partial ?? null]; } }
show('throw caught', failing("$d/throws.php"), failing("$d/nothing.php"));
function passing($file) { include $file; }
try { passing("$d/throws.php"); } catch (RuntimeException $e) { show('throw passed', $e->getMessage()); }
show('after the throw', vars_of("$d/nothing.php", 6), $load("$d/nothing.php"));

// What a file leaves is destroyed when the call ends.
function holder($file) { $r = include $file; echo '[before return]'; return $r; }
show('destructor', holder("$d/keeps.php"), holder("$d/nothing.php"));

// Long enough for the JIT, the loader and another function in turn.
$sum = 0; $names = [];
for ($i = 0; $i < 400; $i++) {
    $sum += $load("$d/nothing.php");
    if ($i % 50 === 0) { $names[] = implode(',', vars_of($i % 100 ? "$d/vars.php" : "$d/nothing.php", $i)[1]); }
}
show('loop', $sum, array_values(array_unique($names)));
