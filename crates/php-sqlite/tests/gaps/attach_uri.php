<?php // ATTACH takes a URI in ext/sqlite3 too, whose connections are not opened with one.
$d = new SQLite3(':memory:');
$d->exec("attach 'file:$argv[1]/a%20b.db?mode=rwc' as x; create table x.t(a); insert into x.t values(1)");
print_r(array_map('basename', glob("$argv[1]/*")));
$d->exec("attach 'file:$argv[1]/a%20b.db?mode=ro' as y");
var_dump($d->querySingle('select a from y.t'), @$d->exec('insert into y.t values(2)'), $d->lastErrorCode(), $d->lastErrorMsg());
