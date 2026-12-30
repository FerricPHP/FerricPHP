<?php // C's site cache and the get_method checks: the first call at a site runs the check, the next one of the same class doesn't
class R extends RecursiveIteratorIterator { public $on = true; function __construct($ok) { if ($ok) parent::__construct(new RecursiveArrayIterator([1, [2]])); } function mine() { return 'mine'; } }
class F extends SplFileObject { function __construct($ok) { if ($ok) parent::__construct(__FILE__); } function mine() { return 'mine'; } }
class G extends GlobIterator { function __construct($ok) { if ($ok) parent::__construct(__DIR__ . '/site.p*'); } function mine() { return 'mine'; } }
function t($f) { try { $r = $f(); if (is_string($r)) $r = str_replace(__DIR__, 'D', $r); return is_scalar($r) || $r === null ? var_export($r, true) : get_debug_type($r); } catch (Throwable $e) { return get_class($e) . ' ' . $e->getMessage(); } }
$n = function () { static $i = 0; return $i++; }; // (each a site of its own)
foreach (['R' => ['getDepth', 'valid', 'getMaxDepth', 'mine', 'key'], 'F' => ['getFlags', 'getPath', 'mine', 'eof', 'getFilename'], 'G' => ['getFlags', 'getPath', 'mine', 'valid', 'count']] as $c => $ms) foreach ($ms as $m) foreach ([[1, 0, 0], [0, 0, 1, 0]] as $seq) {
  $calls = ['literal' => eval("/* {$n()} */ return fn(\$o) => \$o->$m();"), 'dynamic' => fn($o) => $o->$m(), 'cuf' => fn($o) => call_user_func([$o, $m]), 'fcc' => fn($o) => $o->$m(...)()];
  foreach ($calls as $how => $f) { $l = []; foreach ($seq as $ok) { $o = new $c($ok); $l[] = $ok . ':' . t(fn() => $f($o)); } echo "$c::$m $how ", implode(' | ', $l), "\n"; } }
