<?php // What some pragmas do that the engine has to do.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec('create table t(a); insert into t values(1), (2)');
ask($d, 'pragma reverse_unordered_selects = 1', 'select a from t');
$d = new PDO("sqlite:$argv[1]/a.db");
$d->exec('pragma page_size = 1024');
$d->exec('create table t(a)');
ask($d, 'pragma page_size', 'pragma page_size = 8192', 'vacuum', 'pragma page_size');
