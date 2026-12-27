<?php // Tables another process creates, alters and drops are seen here.
require __DIR__ . '/ask.php';
$f = "$argv[1]/a.db"; $d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]); $d->exec("create table t(a); insert into t values(1)");
process($f, 'create table u(b)', 'insert into u values(1)');
ask($d, 'select * from u');
process($f, 'alter table u add column c default 5');
ask($d, 'select * from u');
process($f, 'drop table u');
ask($d, 'select * from u');
