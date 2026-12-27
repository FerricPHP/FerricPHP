<?php // A collation of the application in columns, unique constraints and indexes.
require __DIR__ . '/ask.php';
$d = PDO::connect('sqlite::memory:');
$d->createCollation('ci', fn($a, $b) => strcasecmp($a, $b));
ask($d, 'create table t(a text collate ci unique)', "insert into t values('b'), ('A')", "insert into t values('B')", "select a from t where a = 'a'", 'select a from t order by a',
    'create table u(a)', "insert into u values('x'), ('X'), ('y')", 'create index i on u(a collate ci)', "select a from u where a = 'x' collate ci");
