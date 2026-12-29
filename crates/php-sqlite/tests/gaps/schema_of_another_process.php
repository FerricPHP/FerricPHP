<?php // Statements prepared with the schema from before another process changed it.
require __DIR__ . '/ask.php';
foreach (['delete', 'wal'] as $mode) {
    echo "$mode\n";
    $f = "$argv[1]/$mode.db";
    $d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]);
    $d->query("pragma journal_mode = $mode")->fetchAll();
    ask($d, 'create table t(a, b)', 'insert into t values(1, 2)', 'create view v as select a from t', 'select * from t');
    $kept = $d->prepare('select * from t where a = ?');
    $insert = $d->prepare('insert into t(a) values(?)');
    $kept->execute([1]); echo json_encode($kept->fetchAll(PDO::FETCH_ASSOC)), "\n";
    process($f, 'alter table t add column c default 5', 'create table n(x unique)', 'drop view v', 'create view v as select c, a from t');
    ask($d, 'select * from t', 'select * from v', 'insert into n values(1)', 'insert into n values(1)', 'select * from nowhere');
    $kept->execute([1]); echo json_encode($kept->fetchAll(PDO::FETCH_ASSOC)), "\n";
    process($f, 'drop table n', 'create table n(y, z)', 'create trigger tr after insert on t begin insert into n values(new.a, 0); end');
    $insert->execute([6]);
    ask($d, 'select * from n', 'select x from n', 'update n set z = 7', 'select y, z from n');
    process($f, 'drop trigger tr', 'drop table n', 'create index i on t(a)', "insert into t values(8, 'x', 9)");
    ask($d, 'select * from n', 'delete from n', 'select a from t indexed by i where a > 5', 'create table n(q)', 'with w as (select a from t) select max(a) from w', 'values(1)');
    process($f, 'create table if not exists m(a)', 'insert into m values(3)');
    ask($d, 'create table if not exists m(a, b)', 'select * from m', 'drop table if exists m', 'select * from m', 'begin', 'select count(*) from t', 'commit');
    process($f, 'alter table t rename to r');
    ask($d, 'select * from t', 'select count(*) from r', 'pragma table_info(r)', 'pragma integrity_check');
}
