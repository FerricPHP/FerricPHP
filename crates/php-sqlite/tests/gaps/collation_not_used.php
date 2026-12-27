<?php // An unknown collation is only an error where something is compared.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create table t(a)', "insert into t values('b')", 'select a collate utf8mb4_bin from t', 'select a from t order by a collate utf8mb4_bin');
