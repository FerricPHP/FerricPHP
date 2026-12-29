<?php // Connections of one process, and one alone, that read and write while another process commits.
require __DIR__ . '/ask.php';
chdir($argv[1]);
function run(PDO $d, string $q): void
{
    try { echo "  $q: ", $d->exec($q), "\n"; } catch (PDOException $e) { echo "  $q: ", $e->getMessage(), "\n"; }
}
// Whether the reader is in a transaction, whether another connection writes, when the other process commits (never: -1), whether the reader is at its end.
$cases = [
    'nobody else' => [0, 0, -1, 0],
    'another process commits' => [0, 0, 0, 0],
    'it commits after the first write' => [0, 0, 1, 0],
    'in a transaction' => [1, 0, 0, 0],
    'in a transaction, the reader has ended' => [1, 0, 0, 1],
    'the reader has ended' => [0, 0, 0, 1],
    'a second connection writes' => [0, 1, 0, 0],
    'a second connection writes, another process after its first write' => [0, 1, 1, 0],
    'a second connection writes beside a transaction that has read' => [1, 1, 0, 1],
];
foreach (['wal', 'delete'] as $mode) foreach ($cases as $name => [$begin, $second, $when, $ended]) {
    echo "== $mode: $name\n";
    $f = "$argv[1]/" . md5("$mode$name") . '.db';
    $d = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]);
    $d->query("pragma journal_mode = $mode")->fetchAll();
    $d->exec('create table t(a integer primary key, b); create table o(a)');
    $d->exec('with recursive n(i) as (select 1 union all select i + 1 from n where i < 3000) insert into t select i, hex(zeroblob(50)) from n');
    $e = $second ? new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]) : $d;
    $e->query('select 1 from t limit 1')->fetchAll();
    if ($begin) $d->exec('begin');
    $s = $d->query('select a from t order by a');
    $rows = 0;
    if ($ended) { $rows = count($s->fetchAll()); $s = null; }
    for ($i = 0; $i < 3; $i++) {
        if ($s) { $s->fetch(); $rows++; }
        if ($i == $when) process($f, 'insert into o values(1)');
        run($e, "update t set b = 'x' where a = " . (100 + $i));
        echo '  the other sees ', show($e->query('select (select count(*) from o), (select count(*) from t where b = \'x\')')->fetchAll(PDO::FETCH_NUM)), "\n";
    }
    while ($s && $s->fetch()) $rows++;
    $s = null;
    echo "  rows $rows\n";
    if ($begin) run($d, 'commit');
    run($e, "update t set b = 'y' where a = 1");
    ask($d, "select (select count(*) from t where b = 'x'), (select count(*) from t where b = 'y'), (select count(*) from o)", 'pragma integrity_check');
}
foreach (['wal', 'delete'] as $mode) {
    echo "== $mode: schema, attached files and closing\n";
    $f = "$argv[1]/$mode.db";
    $a = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]);
    $a->query("pragma journal_mode = $mode")->fetchAll();
    ask($a, 'create table t(a)', 'insert into t values(1)');
    $b = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]);
    ask($b, 'select * from t', 'alter table t add column b default 5', 'pragma data_version');
    ask($a, 'select * from t', 'insert into t values(2, 2)', 'pragma user_version = 3');
    ask($b, 'select * from t', 'pragma data_version', 'pragma user_version', 'begin immediate');
    ask($a, 'select count(*) from t', 'insert into t values(3, 3)', 'begin', 'savepoint x', 'select count(*) from t');
    ask($b, 'insert into t values(4, 4)', 'commit');
    ask($a, 'insert into t values(5, 5)', 'commit', 'select count(*) from t');
    ask($b, 'rollback');
    // The same file as main and attached, and attached by two that are in memory.
    ask($a, "attach '$mode.db' as again", 'select count(*) from again.t', 'insert into main.t values(6, 6)', 'select count(*) from again.t', 'detach again');
    $m = new PDO('sqlite::memory:');
    $n = new PDO('sqlite::memory:');
    ask($m, "attach '$mode.db' as f", 'insert into f.t values(9, 9)');
    ask($n, "attach '$mode.db' as f", 'select count(*) from f.t', 'insert into f.t values(10, 10)');
    ask($m, 'select count(*) from f.t', 'detach f');
    $n = $m = null;
    $a = null;
    echo implode(' ', array_map('basename', glob("$f*"))), "\n";
    ask($b, 'select count(*) from t', 'vacuum', 'pragma integrity_check');
    $b = null;
    echo implode(' ', array_map('basename', glob("$f*"))), "\n";
}
