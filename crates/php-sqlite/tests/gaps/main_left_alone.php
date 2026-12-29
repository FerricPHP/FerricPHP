<?php // What writes to another database has nothing to do with the lock on main, even if it is the same file.
require __DIR__ . '/ask.php';
chdir($argv[1]);
foreach (['wal', 'delete'] as $mode) {
    $f = "$argv[1]/$mode.db";
    $d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]);
    $d->query("pragma journal_mode = $mode")->fetchAll();
    ask($d, 'create table t(a)', "attach '$mode.db' as again", 'insert into again.t values(1)', 'create table again.u(a)', 'select count(*) from main.t', 'select * from main.u', 'begin', 'insert into main.t values(2)', 'insert into again.t values(3)', 'rollback', 'detach again');
    ask($d, 'create temp table x(a)', "attach '$mode.2.db' as b", 'create table b.t(a)', 'begin', 'insert into x values(1)', 'insert into b.t values(1)');
    process($f, 'insert into t values(4)');
    ask($d, 'select count(*) from main.t', 'insert into main.t values(5)', 'rollback', 'select count(*) from x', 'select count(*) from b.t', 'select count(*) from main.t');
}
