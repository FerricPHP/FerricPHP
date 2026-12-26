<?php
class T { public $n = 0; public $log = []; function inc() { $this->n++; return $this; } function add($x) { $this->log[] = $x; return count($this->log); } function self() { return $this; }
  function str() { $s = "v{$this->n}"; return $s; } function nothing($a, $b) { $c = [$a, $b]; } function tmp($a) { return $a . 'x'; } function lit() { return 7; }
  function __destruct() { echo "d{$this->n} "; } static function mk() { return new T; } }
function u1($a) { return $a; } function u2($a) { return $a . 'y'; } function u3() { return 5; } function u4($o) { $p = $o; return $p; } function u5() { $x = new T; $x->n = 77; return 1; }
$t = new T; $t->inc(); $t->inc()->inc(); $t->add(1); $t->add([2]); $t->self(); $t->str(); $t->nothing(1, 'b'); $t->tmp('q'); $t->lit();
u1(1); u1('s'); u1([1]); u1($t); u1(new T); u2('a'); u3(); u4($t); u4(new T); u5(); @u1($undef);
T::mk(); T::mk()->inc(); (new T)->inc()->inc()->str(); (new T)->nothing(new T, [new T]);
$c = function ($x) use ($t) { $t->n += $x; return $t; }; $c(1); $c(2)->inc(); (fn() => $t->n)(); (function () { return $this->n; })->call($t);
var_dump($t->n, $t->log, T::mk()->inc()->n, u4(new T)->n, (new T)->self()->n);
for ($i = 0; $i < 20000; $i++) { $t->inc(); $t->tmp('a'); $t->lit(); u1($i); u2('b'); u3(); u4($t); $c(0); $o = (new T)->inc(); $o->n = -3; unset($o); }
echo "\n", $t->n, ' ', memory_get_usage() < 4000000 ? 'mem ok' : 'mem high', "\n";
