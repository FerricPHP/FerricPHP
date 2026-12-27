<?php // The columns of a view in PRAGMA table_info.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create table t(a, b int, c text)', 'create view v as select a, b, c, b + 1 as d, count(*) as e from t', 'pragma table_info(v)');
