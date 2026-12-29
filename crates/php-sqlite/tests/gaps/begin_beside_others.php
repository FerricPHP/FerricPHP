<?php // BEGIN looks at nothing: what others did before and after it is there for the first statement that reads.
require __DIR__ . '/ask.php';
foreach (['delete', 'wal'] as $mode) {
    echo "== $mode\n";
    $f = "$argv[1]/$mode.db";
    // The file is empty when it is opened, and at the BEGIN.
    $d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]);
    ask($d, 'begin');
    process($f, 'pragma page_size = 8192', "pragma journal_mode = $mode", 'create table t(a)', 'insert into t values(1)');
    ask($d, 'insert into t values(2)', 'select * from t', 'commit', 'savepoint a');
    process($f, 'alter table t add column b default 3');
    ask($d, 'insert into t values(4, 4)', 'rollback to a', 'insert into t values(5, 5)', 'release a', 'select * from t');
    ask($d, 'begin');
    process($f, 'insert into t values(6, 6)', 'create table w(a)');
    ask($d, 'select count(*) from t', 'insert into w values(1)', 'rollback', 'select count(*) from w', 'begin');
    process($f, 'alter table w add column b default 8');
    ask($d, 'insert into w values(1, 2)', 'select * from w', 'rollback', 'select count(*) from w', 'pragma integrity_check');
}
