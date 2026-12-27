<?php // Writing to a database whose file was removed is an error; the rows would be lost.
require __DIR__ . '/ask.php';
$d = new PDO("sqlite:$argv[1]/a.db");
$d->exec('create table t(a)');
unlink("$argv[1]/a.db");
ask($d, 'insert into t values(1)');
var_dump(file_exists("$argv[1]/a.db"));
