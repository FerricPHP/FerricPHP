<?php // Which savepoint a name means and when a transaction ends, whether something was read before or not.
require __DIR__ . '/ask.php';
$pool = ['begin', 'commit', 'rollback', 'savepoint a', 'savepoint a', 'savepoint A', 'savepoint "b c"', 'savepoint b', 'release a', 'release savepoint "B C"', 'release B',
    'rollback to a', 'rollback to savepoint "b c"', 'rollback transaction to b', 'insert into t values(1)', 'insert into t values(2)', 'select count(*) from t', 'select 1', 'begin immediate', 'create table if not exists u(a)', 'pragma foreign_keys = 1', 'insert or rollback into k values(1)', 'insert into temp.x values(1)'];
$run = function (PDO $d, string $q): string {
    try {
        $s = $d->query($q);
        $r = show($s->fetchAll(PDO::FETCH_NUM));
        $s = null;
        return $r;
    } catch (PDOException $e) {
        return $e->getMessage();
    }
};
foreach (['delete', 'wal', 'memory'] as $mode) {
    mt_srand(5);
    echo "== $mode\n";
    $f = $mode == 'memory' ? ':memory:' : "$argv[1]/$mode.db";
    $d = new PDO("sqlite:$f");
    $d->query("pragma journal_mode = $mode")->fetchAll();
    $d->exec('create table t(a); create table k(a primary key); insert into k values(1); create temp table x(a)');
    for ($n = 0; $n < 60; $n++) {
        echo "- $n\n";
        for ($i = 0; $i < 9; $i++) {
            $q = $pool[mt_rand(0, count($pool) - 1)];
            echo "$q: ", $run($d, $q), ' ', json_encode($d->inTransaction()), "\n";
        }
        if ($d->inTransaction()) echo 'commit: ', $run($d, 'commit'), "\n";
        echo $run($d, 'select (select count(*) from t), (select count(*) from x), (select count(*) from sqlite_master)'), ' ', $run($d, 'pragma foreign_keys'), "\n";
        $d->exec('delete from t; delete from x; drop table if exists u; pragma foreign_keys = 0');
    }
    ask($d, 'savepoint /* x */ [a b] ; ', 'RELEASE SAVEPOINT Nowhere', 'rollback to `A b`', "release 'A B' -- x", 'release Nowhere', 'rollback to Nowhere', 'savepoint a', 'release a');
    var_dump($d->inTransaction());

    echo "-- prepared\n";
    $save = $d->prepare('savepoint s');
    $release = $d->prepare('release s');
    $back = $d->prepare('rollback to s');
    $insert = $d->prepare('insert into t values(?)');
    foreach ([$save, $save, $back, $release, $insert, $save, $back, $insert, $release, $release, $save, $insert, $release] as $s) {
        try { $s->execute($s === $insert ? [1] : null); } catch (PDOException $e) { echo $e->getMessage(), "\n"; }
        echo json_encode($d->inTransaction()), "\n";
    }
    ask($d, 'select count(*) from t');

    echo "-- beside statements that have not ended\n";
    $d->exec('insert into t values(2), (3)');
    $s = $d->query('select a from t');
    $s->fetch();
    ask($d, 'savepoint a', 'insert into t values(4)', 'release a', 'begin', 'savepoint a', 'release a', 'commit');
    $s = null;
    $s = $d->query('select 1 union all select 2');
    $s->fetch();
    ask($d, 'begin', 'savepoint a', 'insert into t values(4)', 'release a', 'commit');
    $s = null;

    echo "-- foreign keys at the end\n";
    $d->exec('pragma foreign_keys = 1; create table p(a primary key); create table c(a references p deferrable initially deferred)');
    ask($d, 'savepoint a', 'savepoint b', 'insert into c values(1)', 'release b', 'release a', 'insert into p values(1)', 'release a', 'select * from c');
    var_dump($d->inTransaction());
}
echo "== authorizer\n";
$d = new SQLite3("$argv[1]/auth.db");
$d->exec('create table t(a)');
$d->setAuthorizer(function (int $action, ...$args): int {
    echo "  $action ", show($args), "\n";
    return $args[1] === 'no' ? SQLite3::DENY : ($args[1] === 'ignored' ? SQLite3::IGNORE : SQLite3::OK);
});
foreach (['begin', 'savepoint a', 'savepoint no', 'savepoint ignored', 'savepoint B', 'insert into t values(1)', 'rollback to b', 'release ignored', 'release a', 'commit'] as $q) {
    echo "$q\n";
    echo json_encode(@$d->exec($q)), ' ', $d->lastErrorMsg(), "\n";
}
