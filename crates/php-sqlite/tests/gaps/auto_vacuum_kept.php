<?php // A file with auto_vacuum keeps it when it is written to.
require __DIR__ . '/ask.php';
$f = "$argv[1]/a.db";
foreach (['full', 'incremental'] as $mode) {
    $d = new PDO("sqlite:$argv[1]/$mode.db");
    $d->exec("pragma auto_vacuum = $mode");
    $d->exec('create table t(id integer primary key, a)');
    $d->exec('with recursive c(n) as (select 1 union all select n + 1 from c where n < 100) insert into t select n, zeroblob(1000) from c');
    $d->exec('delete from t where id > 10');
    ask($d, 'pragma auto_vacuum', 'pragma freelist_count', 'pragma incremental_vacuum', 'pragma freelist_count', 'pragma integrity_check');
}
