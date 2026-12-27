<?php // A file attached with mode=ro can't be written, also when another connection has it open.
require __DIR__ . '/ask.php';
$other = new PDO("sqlite:$argv[1]/b.db");
$other->exec('create table t(a)');
$d = new PDO('sqlite::memory:');
$d->exec("attach 'file:$argv[1]/b.db?mode=ro' as b");
ask($d, 'insert into b.t values(1)', 'select count(*) from b.t');
