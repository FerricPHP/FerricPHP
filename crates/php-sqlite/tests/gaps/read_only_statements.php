<?php // SQLite3Stmt::readOnly() of VACUUM in a database in memory.
require __DIR__ . '/ask.php';
$d = new SQLite3(':memory:');
$d->exec('create table t(a)');
foreach (['select 1', 'vacuum', 'pragma user_version = 1', 'begin'] as $q) echo $q, ' ', show($d->prepare($q)->readOnly()), "\n";
