<?php // A file with an AUTOINCREMENT table holds no table another program doesn't know.
require __DIR__ . '/ask.php';
$d = new PDO("sqlite:$argv[1]/a.db");
$d->exec('create table t(id integer primary key autoincrement, a); insert into t(a) values(1)');
ask($d, 'select name from sqlite_master', 'select * from sqlite_sequence');
$d = null;
var_dump(str_contains(file_get_contents("$argv[1]/a.db"), 'internal'));
