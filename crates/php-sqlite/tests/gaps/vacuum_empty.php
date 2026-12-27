<?php
// VACUUM of databases without a table: the file gets its first page.
$dir = $argv[1] ?? sys_get_temp_dir();
function db(string $name, array $options = []): PDO { global $dir; touch("$dir/$name"); return new PDO("sqlite:$dir/$name", null, null, $options); }
function size(string ...$names): void { global $dir; clearstatcache(); foreach ($names as $n) echo "  $n ", file_exists("$dir/$n") ? filesize("$dir/$n") : 'is not there', "\n"; }
function ask(PDO $d, string ...$all): void {
    foreach ($all as $q) {
        try { echo "$q: ", json_encode($d->query($q)->fetchAll(PDO::FETCH_NUM)), "\n"; }
        catch (PDOException $e) { echo "$q: ", $e->errorInfo[1], ' ', $e->errorInfo[2], "\n"; }
    }
}

echo "== main\n";
$d = db('a'); ask($d, 'vacuum'); size('a');
ask($d, 'vacuum', 'VACUUM main;', 'pragma page_count', 'create table t(a)', 'insert into t values(1)', 'vacuum', 'pragma integrity_check', 'select * from t');
$d = null; size('a');
foreach (['page_size=8192', 'journal_mode=wal', 'user_version=5'] as $i => $p) {
    $d = db("p$i"); ask($d, "pragma $p", 'vacuum "main"', 'pragma page_size', 'pragma journal_mode', 'pragma page_count', 'pragma user_version'); $d = null; size("p$i");
}
echo "== refused\n";
$d = db('b'); ask($d, 'begin', 'vacuum', 'commit', 'vacuum nosuch', 'pragma query_only=1', 'vacuum'); size('b');
$d = db('b', [Pdo\Sqlite::ATTR_OPEN_FLAGS => Pdo\Sqlite::OPEN_READONLY]); ask($d, 'vacuum'); size('b');
$d = db('b'); $e = db('b', [PDO::ATTR_TIMEOUT => 0]); $d->exec('begin immediate; create table t(a)'); ask($e, 'vacuum'); $d->exec('commit'); ask($e, 'vacuum', 'select count(*) from t');
$d = new PDO('sqlite::memory:'); ask($d, 'vacuum', 'begin', 'vacuum', 'vacuum temp', 'commit');
echo "== attached\n";
$d = db('c'); $d->exec("attach '$dir/o' as o; attach '$dir/q' as \"p q\"; attach ':memory:' as m");
ask($d, 'vacuum o'); $d->exec('vacuum "p q"'); size('o', 'q');
ask($d, 'vacuum m', 'create table m.t(a)', 'vacuum m', 'vacuum temp', 'begin', 'vacuum o', 'vacuum m', 'vacuum temp', 'commit', 'vacuum', 'create table o.t(a)', 'pragma o.integrity_check'); $d = null;
echo "== into\n";
$d = db('d'); $d->exec("vacuum into '$dir/i'"); size('d', 'i');
$e = db('i'); ask($e, 'pragma integrity_check', 'select count(*) from sqlite_master', 'create table t(a)', 'select * from t');
$d = new PDO('sqlite::memory:'); $d->exec("vacuum into '$dir/j'"); $d->exec("vacuum temp into '$dir/k'"); size('j');
echo "== prepared\n";
$d = db('s'); $s = $d->prepare('vacuum'); var_dump($s->columnCount(), $s->execute(), $s->execute());
$e = db('s'); $e->exec('create table t(a); insert into t values(1), (2)'); var_dump($s->execute()); ask($d, 'select * from t', 'pragma integrity_check');
$d = new SQLite3("$dir/s3"); $s = $d->prepare('vacuum'); var_dump($s->readOnly(), (bool) $s->execute(), $d->changes(), $d->exec('vacuum'), $d->lastErrorMsg()); size('s3');
