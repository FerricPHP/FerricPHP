<?php // The pages of the file get another size by another connection, or by this one: what was set for the connection stays.
require __DIR__ . '/ask.php';
$f = "$argv[1]/a.db"; $g = "$argv[1]/b'c.db";
$d = new Pdo\Sqlite("sqlite:$f"); $e = new PDO("sqlite:$f"); $o = new PDO("sqlite:$g");
$d->exec("create table t(a integer primary key, b text); insert into t values(1, 'one'), (2, 'Two')");
$o->exec("create table u(c); insert into u values('u1')");
$d->createFunction('twice', fn($x) => $x . $x);
$d->createAggregate('joined', fn($c, $n, $v) => $c . $v, fn($c, $n) => $c);
$d->createCollation('backwards', fn($a, $b) => $b <=> $a);
$d->exec("attach '" . str_replace("'", "''", $g) . "' as Other; pragma foreign_keys = on; pragma cache_size = 77; pragma query_only = 1");
$d->setAttribute(PDO::ATTR_TIMEOUT, 7);
$settings = ['pragma foreign_keys', 'pragma cache_size', 'pragma query_only', 'pragma busy_timeout', "select seq, name, replace(file, rtrim(file, replace(file, '/', '')), '') from pragma_database_list"];
$rows = $d->prepare('select twice(b), ? from t order by b collate backwards');
$look = function () use ($d, $rows) {
    $rows->execute(['given']);
    echo '  ', show($rows->fetchAll(PDO::FETCH_NUM)), "\n";
    ask($d, "select joined(b), (select c from other.u limit 1) from t", 'select last_insert_rowid(), changes()');
};
$look();
$sized = 8192;
foreach (['prepared', 'in a transaction', 'exec', 'new statement', 'attached'] as $k => $how) {
    echo "== $how\n";
    $e->exec("insert into t values(100 + 100 * $k, '$how'); pragma page_size = $sized; vacuum");
    $o->exec("pragma page_size = $sized; vacuum");
    $sized = $sized === 8192 ? 2048 : 8192;
    if ($how === 'in a transaction') $d->beginTransaction();
    if ($how === 'exec') { $d->exec('pragma query_only = 0'); $d->exec("insert into other.u values('u$k'); insert into t(b) values('by d')"); }
    if ($how === 'new statement') ask($d, 'select count(*) from t');
    $look();
    if ($how === 'in a transaction') $d->commit();
    ask($d, 'pragma page_size', 'pragma other.page_size');
}
echo "== by this one\n";
$rows = null;
$d->exec('detach other');
$pending = $d->query('select a from t'); $pending->fetch();
ask($d, 'pragma page_size = 512', 'vacuum');
$pending = null;
ask($d, 'vacuum', 'pragma page_size', 'pragma freelist_count', ...$settings);
ask($d, 'pragma query_only = 0', 'vacuum', 'pragma page_size', "insert into t values(50, 'fifty')", ...$settings);
ask($d, 'select joined(twice(b)) from t', 'select last_insert_rowid(), changes()');
ask($e, 'select count(*) from t', 'pragma page_size', 'pragma integrity_check');
echo "== with a temporary table\n";
ask($d, 'create temp table x(a)', 'insert into x values(7)', 'vacuum', 'select a from x', 'drop table x', 'select count(*) from t');
echo "== data_version\n";
$v = $e->query('pragma data_version')->fetchColumn();
ask($e, 'pragma page_size = 1024', 'vacuum'); echo $e->query('pragma data_version')->fetchColumn() === $v ? "same\n" : "another\n";
$h = new PDO("sqlite:$f"); $h->exec('pragma page_size = 16384; vacuum');
echo $e->query('pragma data_version')->fetchColumn() === $v ? "same\n" : "another\n";
$rows = $look = null;
