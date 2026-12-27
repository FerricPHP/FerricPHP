<?php // SQLite3Exception has the primary error code.
require __DIR__ . '/ask.php';
$d = new SQLite3(':memory:');
@$d->enableExceptions(true);
$d->exec('create table t(id integer primary key, a not null unique check(a > 0)); insert into t values(1, 1)');
foreach (['insert into t values(1, 2)', 'insert into t values(2, 1)', 'insert into t values(2, null)', 'insert into t values(2, -1)', 'select * from missing'] as $q) try { $d->exec($q); } catch (SQLite3Exception $e) { echo $e->getCode(), ' ', $d->lastErrorCode(), ' ', $d->lastExtendedErrorCode(), ' ', $e->getMessage(), "\n"; }
