<?php // The authorizer is asked about every table, column and function a statement uses.
require __DIR__ . '/ask.php';
$d = new SQLite3(':memory:');
$d->exec('create table t(a, b); insert into t values(1, 2)');
$names = array_flip(array_filter((new ReflectionClass('SQLite3'))->getConstants(), fn($v, $k) => !in_array($k, ['OK', 'DENY', 'IGNORE'], true), ARRAY_FILTER_USE_BOTH));
$seen = [];
$d->setAuthorizer(function ($action, ...$a) use (&$seen, $names) { if ($a[0] !== 'sqlite_master') $seen[] = "$names[$action] " . show($a); return SQLite3::OK; });
foreach (['select upper(a) from t', 'insert into t values(3, 4)', 'update t set a = 1 where b = 2', 'delete from t where a = 3', 'create table u(a)', 'drop table u', 'pragma user_version', 'begin', 'savepoint s', 'commit', "attach ':memory:' as x"] as $q) {
    $seen = [];
    $d->exec($q);
    echo $q, "\n  ", implode("\n  ", array_unique($seen)), "\n";
}
$d->setAuthorizer(fn($action, $table, $column) => $action === SQLite3::READ && $column === 'b' ? SQLite3::DENY : SQLite3::OK);
var_dump(@$d->querySingle('select b from t'));
echo $d->lastErrorMsg(), "\n";
