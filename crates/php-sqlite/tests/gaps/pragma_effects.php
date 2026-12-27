<?php // What some pragmas do: temp is listed as soon as it is in use, and constraints that are ignored aren't checked.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec('create table t(a check(a > 0)); insert into t values(1), (2)');
ask($d, 'pragma database_list', 'create temp table x(a)', 'pragma database_list', 'pragma ignore_check_constraints = 1', 'insert into t values(-1)', 'pragma integrity_check', 'pragma quick_check', 'pragma ignore_check_constraints = 0', 'pragma integrity_check');
