<?php // A database in UTF-16.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, "pragma encoding = 'UTF-16le'", 'create table t(a)', "insert into t values('é')", 'pragma encoding', 'select a, length(a), hex(a) from t');
