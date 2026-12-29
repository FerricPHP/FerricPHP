<?php // SAVEPOINT in a database file, as programs nest transactions, alone and beside another process.
require __DIR__ . '/ask.php';
foreach (['delete', 'wal'] as $mode) {
    echo "$mode\n";
    $f = "$argv[1]/$mode.db";
    $d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]);
    $d->query("pragma journal_mode = $mode")->fetchAll();
    ask($d, 'savepoint a', 'release a', 'create table t(a)',
        'savepoint a', 'insert into t values(1)', 'savepoint b', 'insert into t values(2)', 'rollback to b', 'insert into t values(3)', 'release b', 'release a', 'select * from t',
        'begin', 'savepoint trans2', 'insert into t values(4)', 'savepoint trans3', 'delete from t', 'rollback to savepoint trans3', 'release savepoint trans2', 'commit', 'select * from t',
        'begin', 'savepoint trans2', 'rollback to trans2', 'release nowhere', 'rollback', 'release trans2');
    $d->beginTransaction();
    $d->exec('savepoint s');
    $d->exec('insert into t values(5)');
    process($f, 'select count(*) from t', 'insert into t values(6)');
    $d->exec('rollback to s');
    $d->exec('insert into t values(7)');
    $d->commit();
    process($f, 'savepoint s', 'insert into t values(8)', 'release s', 'select * from t');
    ask($d, 'savepoint s', 'create table u(a)', 'insert into u values(1)', 'rollback to s', 'create table w(a)', 'release s', 'select name from sqlite_master', 'select count(*) from t', 'pragma integrity_check');
    // A savepoint alone is in nobody's way in WAL mode.
    if ($mode == 'wal') { ask($d, 'savepoint s'); process($f, 'insert into t values(9)'); ask($d, 'release s', 'select count(*) from t'); }
    process($f, 'pragma integrity_check', 'select count(*) from t');
}
