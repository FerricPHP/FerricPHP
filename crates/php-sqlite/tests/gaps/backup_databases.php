<?php // SQLite3::backup() between databases other than main.
require __DIR__ . '/ask.php';
$a = new SQLite3(':memory:');
$a->exec("create table t(a); insert into t values(1); attach ':memory:' as x; create table x.u(a); insert into x.u values(2)");
$b = new SQLite3(':memory:');
$b->exec("attach ':memory:' as y");
var_dump($a->backup($b, 'main', 'y'), $b->querySingle('select a from y.t'), $a->backup($b, 'x', 'main'), $b->querySingle('select a from u'));
