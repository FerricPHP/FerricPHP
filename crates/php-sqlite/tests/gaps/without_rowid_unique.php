<?php // UNIQUE columns in a WITHOUT ROWID table.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create table t(k text primary key, u int unique) without rowid', "insert into t values('a', 1), ('b', 2)", "insert into t values('c', 1)", 'select k from t where u = 2');
