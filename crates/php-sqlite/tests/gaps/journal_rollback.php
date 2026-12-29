<?php // The journal of a transaction that is rolled back, or that writes nothing.
require __DIR__ . '/ask.php';
foreach (['delete', 'truncate', 'persist'] as $mode) {
    $f = "$argv[1]/$mode.db";
    $files = function () use ($f) { foreach (glob("$f*") as $g) echo '  ', basename($g); echo "\n"; };
    $d = new PDO("sqlite:$f");
    $d->exec('create table t(a); insert into t values(1)');
    $d->query("pragma journal_mode = $mode")->fetchAll();
    foreach (['begin immediate', 'commit', 'begin', 'select * from t', 'insert into t values(2)', 'savepoint s', 'delete from t', 'rollback to s', 'rollback', 'begin', 'insert into t values(3)', 'commit'] as $sql) {
        ask($d, $sql); $files();
    }
}
