<?php // Text that isn't UTF-8 in a file SQLite wrote can be read. (The file is made here: one byte of a valid text is changed.)
require __DIR__ . '/ask.php';
$f = "$argv[1]/a.db";
$d = new PDO("sqlite:$f");
$d->exec("create table t(id integer primary key, a text); insert into t values(1, 'cafQ'), (2, 'ok')");
$d = null;
file_put_contents($f, str_replace('cafQ', "caf\xe9", file_get_contents($f)));
$d = new PDO("sqlite:$f");
ask($d, 'select a from t where id = 2', 'select a from t', 'select hex(a), length(a), typeof(a) from t where id = 1', "update t set a = a || '!' where id = 1", 'select a from t where id = 1', 'pragma integrity_check');
