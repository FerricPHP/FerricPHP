<?php // Another process opens, reads and writes a file that is open here.
require __DIR__ . '/ask.php';
$f = "$argv[1]/a.db"; $d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]); $d->exec("create table t(a); insert into t values(1)");
process($f, 'select count(*) from t', 'insert into t values(2)');
ask($d, 'select count(*) from t', 'insert into t values(3)');
process($f, 'select count(*) from t', 'pragma integrity_check');
