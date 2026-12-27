<?php // Two processes on a file in WAL mode: a writer doesn't stop readers.
require __DIR__ . '/ask.php';
$f = "$argv[1]/a.db"; $d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]); $d->exec("create table t(a); insert into t values(1)");
ask($d, 'pragma journal_mode = wal', 'begin immediate', 'insert into t values(2)');
process($f, 'select count(*) from t', 'insert into t values(3)');
ask($d, 'commit');
process($f, 'select count(*) from t', 'insert into t values(4)');
ask($d, 'select count(*) from t');
