<?php // The same text prepared again after another process changed the schema, the journal mode or the file: what was compiled before is not run any more.
require __DIR__ . '/ask.php';
$file = "$argv[1]/a.db";
function names(PDOStatement $s): string { $all = []; for ($i = 0; $i < $s->columnCount(); $i++) $all[] = $s->getColumnMeta($i)['name'] ?? '?'; return implode(',', $all); }
// Prepares each text twice and runs it: the names of the columns, the rows, and how many were changed.
function again(PDO $d): void
{
    foreach (['select * from t where a < 3', 'select count(*), max(b) from t', "insert into t(b) values('new')", "update t set b = b || '.' where a = 1", 'delete from t where a > 2'] as $q) {
        $said = [];
        for ($i = 0; $i < 2; $i++) {
            try {
                $s = $d->prepare($q); $s->execute();
                $said[] = names($s) . ' ' . show($s->fetchAll(PDO::FETCH_NUM)) . ' ' . $s->rowCount();
            } catch (PDOException $e) {
                $said[] = $e->errorInfo[1] . ' ' . $e->errorInfo[2];
            }
        }
        echo "  $q: ", implode(' | ', $said), "\n";
    }
}
$d = new PDO("sqlite:$file"); $d->exec('pragma synchronous = off');
ask($d, 'create table t(a integer primary key, b)', "insert into t(b) values('one'), ('two')"); again($d);
foreach (['delete', 'wal'] as $mode) {
    process($file, "pragma journal_mode = $mode"); again($d);
    foreach ([['alter table t add column c default 7'], ['alter table t rename column c to d'], ['alter table t drop column d'], ['create index i on t(b)'], ['drop index i'], ['analyze'],
        ["create trigger g after insert on t begin update t set b = 'by g' where a = new.a; end"], ['drop trigger g'], ['begin', 'alter table t rename to old', 'create table t(b, a integer primary key)', 'insert into t select b, a from old', 'drop table old', 'commit'],
        ['alter table t rename to u'], ['create view t as select 1 as a, 2 as b'], ['drop view t', 'alter table u rename to t'], ['begin', 'create table n(x)', 'rollback'], ['vacuum']] as $steps) {
        try { $s = $d->prepare('select * from t where a < 2'); } catch (PDOException $e) { $s = null; }
        process($file, ...$steps);
        if ($s) try { $s->execute(); echo '  prepared before: ', names($s), ' ', show($s->fetchAll(PDO::FETCH_NUM)), "\n"; } catch (PDOException $e) { echo '  prepared before: ', $e->errorInfo[2], "\n"; }
        $s = null; again($d);
    }
}
echo "-- while a query is read\n";
$s = $d->query('select * from t'); echo show($s->fetch(PDO::FETCH_NUM)), "\n";
process($file, 'alter table t add column e default 5'); again($d); echo show($s->fetchAll(PDO::FETCH_NUM)), "\n"; $s = null; again($d);
echo "-- in a transaction\n";
ask($d, 'begin', 'select * from t'); process($file, 'alter table t drop column e'); again($d); ask($d, 'rollback'); again($d);
$d = null;
echo "-- pages of another size\n";
$file = "$argv[1]/c.db"; $d = new PDO("sqlite:$file"); $d->exec('pragma synchronous = off');
ask($d, 'create table t(a integer primary key, b)', "insert into t(b) values('one'), ('two')"); again($d);
process($file, 'pragma page_size = 8192', 'vacuum'); again($d); process($file, 'alter table t add column f default 8'); again($d);
echo "-- another database in the file\n";
$o = new PDO("sqlite:$argv[1]/b.db"); foreach (['create table t(b, a integer primary key, other default 9)', "insert into t(b) values('of another')", ...array_fill(0, 9, 'create table if not exists more(x); drop table more')] as $q) $o->exec($q); $o = null;
file_put_contents($file, file_get_contents("$argv[1]/b.db")); again($d); process($file, 'pragma integrity_check', 'select * from t');
