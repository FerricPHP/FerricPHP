<?php // While a transaction writes, another process reads the old rows and can't write.
require __DIR__ . '/ask.php';
$f = "$argv[1]/a.db"; $d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]); $d->exec("create table t(a); insert into t values(1)");
$d->exec('begin'); $d->exec('insert into t values(2)');
process($f, 'select count(*) from t', 'insert into t values(3)');
$d->exec('commit');
process($f, 'select count(*) from t');
$d->exec('begin exclusive');
process($f, 'select count(*) from t');
$d->exec('commit');
