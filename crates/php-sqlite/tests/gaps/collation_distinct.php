<?php // DISTINCT over a column with a collation of the application.
require __DIR__ . '/ask.php';
$d = PDO::connect('sqlite::memory:');
$d->createCollation('ci', fn($a, $b) => strcasecmp($a, $b));
ask($d, 'create table t(a)', "insert into t values('b'), ('a'), ('B')", 'select count(*) from (select distinct a collate ci from t)', 'select count(distinct a collate ci) from t');
