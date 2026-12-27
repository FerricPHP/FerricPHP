<?php // Deleted content is overwritten with zeros, and the pragma says so (as Debian builds SQLite).
require __DIR__ . '/ask.php';
$d = new PDO("sqlite:$argv[1]/a.db");
ask($d, 'pragma secure_delete');
$d->exec("create table t(a); insert into t values('find me here'), ('stay'); delete from t where a like 'find%'");
$d = null;
var_dump(str_contains(file_get_contents("$argv[1]/a.db"), 'find me'));
