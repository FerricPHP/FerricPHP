<?php // A savepoint reads nothing and locks nothing: the first statement after it does, and waits for others as without a savepoint.
require __DIR__ . '/ask.php';
function writer(string $f, string $ready): void
{
    global $p;
    $p = start_process($f, 0, 'begin immediate', 'insert into t values(100)', "ready $ready", 'wait 300', 'commit');
    for ($i = 0; $i < 1000 && !file_exists($ready); $i++) { usleep(10000); clearstatcache(); }
}
foreach (['delete', 'wal'] as $mode) {
    echo "== $mode\n";
    $f = "$argv[1]/$mode.db";
    $d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 20]);
    $d->query("pragma journal_mode = $mode")->fetchAll();
    ask($d, 'create table t(a)', 'insert into t values(1)');

    echo "-- waits for a writer\n";
    foreach ([['begin', 'savepoint trans2'], ['savepoint a'], ['begin', 'savepoint a', 'savepoint b', 'rollback to a', 'savepoint c']] as $n => $steps) {
        ask($d, ...$steps);
        writer($f, "$f.ready$n");
        $start = hrtime(true);
        ask($d, 'insert into t values(2)');
        echo hrtime(true) - $start > 1e8 ? "waited\n" : "did not wait\n";
        pclose($p);
        ask($d, $steps[0] == 'begin' ? 'commit' : 'release a', 'select count(*) from t');
    }
    echo "-- so does what is several statements to us\n";
    ask($d, 'create virtual table r using rtree(id, x0, x1)', 'create table c(a integer primary key)', 'create trigger more after insert on c when new.a < 3 begin insert into c values(new.a + 1); end');
    foreach (['create virtual table n using rtree(id, x0, x1)', 'alter table r rename to s', 'drop table r', 'insert into c values(1)'] as $n => $sql) {
        foreach ([['begin'], ['begin', 'savepoint a']] as $k => $steps) {
            // (Before the table is used SQLite has to read it, and who reads doesn't wait.)
            ask($d, 'select * from r', ...$steps);
            writer($f, "$f.several$n$k");
            ask($d, $sql);
            pclose($p);
            ask($d, 'select count(*) from c', "select name from sqlite_schema where sql like 'create virtual%'", $k ? 'rollback to a' : 'rollback');
            if ($k) ask($d, 'commit');
            ask($d, 'select count(*) from c', "select name from sqlite_schema where sql like 'create virtual%'");
        }
    }
    ask($d, 'drop table r', 'drop table c');

    echo "-- somebody commits after the savepoint\n";
    ask($d, 'begin', 'savepoint trans2');
    process($f, 'insert into t values(3)');
    ask($d, 'insert into t values(4)', 'release trans2', 'commit', 'select count(*) from t', 'savepoint s');
    process($f, 'insert into t values(5)');
    ask($d, 'select count(*) from t', 'release s', 'begin', 'savepoint s');
    process($f, 'create table u(a)', 'alter table t add column b default 7');
    ask($d, 'insert into u values(1)', 'select max(b) from t', 'rollback to s', 'select count(*) from u', 'commit');

    echo "-- nobody has to wait for a savepoint\n";
    ask($d, 'begin', 'savepoint a', 'select 1');
    process($f, 'begin exclusive', 'insert into u values(2)', 'commit');
    ask($d, 'release a', 'commit');

    echo "-- it stays when it is locked for too long\n";
    $d->setAttribute(PDO::ATTR_TIMEOUT, 0);
    ask($d, 'begin', 'savepoint a', 'savepoint b');
    writer($f, "$f.ready");
    ask($d, 'insert into u values(3)');
    echo json_encode($d->inTransaction()), "\n";
    pclose($p);
    ask($d, 'insert into u values(4)', 'rollback to b', 'insert into u values(5)', 'rollback to a', 'insert into u values(6)', 'release a', 'commit', 'select * from u', 'release a');
    process($f, 'pragma integrity_check', 'select count(*) from t');
}
