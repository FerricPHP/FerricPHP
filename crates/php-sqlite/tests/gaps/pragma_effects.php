<?php // What some pragmas do.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec('create table t(a check(a > 0)); insert into t values(1), (2)');
ask($d, 'pragma reverse_unordered_selects = 1', 'select a from t', 'pragma ignore_check_constraints = 1', 'insert into t values(-1)', 'pragma integrity_check', 'pragma ignore_check_constraints = 0', 'pragma integrity_check', 'pragma database_list', 'create temp table x(a)', 'pragma database_list');
$d = new PDO("sqlite:$argv[1]/a.db");
$d->exec('pragma page_size = 1024');
$d->exec('create table t(a)');
ask($d, 'pragma page_size', 'pragma page_size = 8192', 'vacuum', 'pragma page_size');
