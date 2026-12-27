<?php
// Column names are bytes: a property gets the name the database gave.
#[AllowDynamicProperties] class R {}
#[AllowDynamicProperties] class D { public $b; private $p = 1; }
#[AllowDynamicProperties] class S { public function __set($n, $v) { echo "__set ", bin2hex($n), "\n"; $this->$n = $v; } }
function show($o) { foreach ((array)$o as $k => $v) echo gettype($k), ' ', bin2hex((string)$k), ' = ', var_export($v, true), "\n"; echo "--\n"; }
$d = new PDO('sqlite::memory:');
$q = "SELECT 1 AS \"a\xff\", 2 AS \"\xc3\xa9\", 3 AS b, 4 AS \"5\", 6 AS b, 7 AS p, 8 AS \"\"";
show($d->query($q)->fetch(PDO::FETCH_OBJ));
foreach (['stdClass', 'R', 'D', 'S'] as $c) { echo "$c\n"; show($d->query($q)->fetchObject($c)); }
foreach ([new R, new stdClass] as $o) {
    $o->b = 'old'; $r = &$o->b;
    $s = $d->query($q); $s->setFetchMode(PDO::FETCH_INTO, $o); show($s->fetch());
    var_dump($r); unset($r);
}
// Rows share their names, not their values.
$rows = $d->query("SELECT 1 AS n UNION SELECT 2")->fetchAll(PDO::FETCH_OBJ);
$rows[0]->n = 'changed'; $rows[1]->m = 1; unset($rows[0]->n); var_dump($rows);
