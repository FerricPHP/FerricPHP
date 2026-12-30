<?php // The same text prepared again: whatever changed in between, the statement is as new.
$file = "$argv[1]/a.db";
function open(string $file): Pdo\Sqlite { $d = new Pdo\Sqlite("sqlite:$file"); $d->exec('pragma synchronous = off'); return $d; }
function row(PDOStatement $s): string { return implode(',', array_keys($s->fetch(PDO::FETCH_ASSOC) ?: [])) . ' ' . json_encode($s->fetchAll(PDO::FETCH_NUM)); }
// Prepares the text three times and runs what it got: names of the columns, rows, or the error.
function thrice($d, string $sql, array $values = []): void
{
    $said = [];
    for ($i = 0; $i < 3; $i++) {
        $at = 'prepare';
        try {
            $s = $d->prepare($sql);
            $names = []; for ($c = 0; $c < $s->columnCount(); $c++) $names[] = $s->getColumnMeta($c)['name'] ?? '?';
            $at = 'execute';
            $s->execute($values);
            $said[] = json_encode([$names, $s->fetchAll(PDO::FETCH_NUM), $s->rowCount(), $d->errorInfo()[1]]);
        } catch (PDOException $e) {
            $said[] = "$at: " . $e->errorInfo[1] . ' ' . $e->errorInfo[2];
        }
    }
    echo "$sql: ", implode(' | ', count(array_unique($said)) === 1 ? [$said[0]] : $said), "\n";
}
function run($d, string ...$all): void { foreach ($all as $sql) { try { $d->exec($sql); echo "> $sql\n"; } catch (PDOException $e) { echo "> $sql: ", $e->errorInfo[2], "\n"; } } }

echo "-- its own rows and values\n";
$d = open($file);
$d->exec('create table t(id integer primary key, a, b text collate nocase); insert into t values(1, 10, \'x\'), (2, 20, \'Y\'), (3, 30, \'z\')');
$sql = 'select id, a from t where a > ? order by id';
$one = $d->prepare($sql); $two = $d->prepare($sql);
$one->execute([5]); $two->execute([15]);
echo json_encode([$one->fetch(PDO::FETCH_NUM), $two->fetch(PDO::FETCH_NUM), $one->fetch(PDO::FETCH_NUM)]), "\n";
$three = $d->prepare($sql); $three->execute(); echo 'without a value: ', json_encode($three->fetchAll()), "\n";
$three = $d->prepare($sql); $three->bindValue(1, 25); unset($three); $three = $d->prepare($sql); $three->execute(); echo 'nor that of another: ', json_encode($three->fetchAll()), "\n";
echo json_encode([$one->fetchAll(PDO::FETCH_NUM), $two->fetchAll(PDO::FETCH_NUM)]), "\n";
$one = $two = $three = null;
$s = $d->prepare('select id from t'); $s->execute(); $s->fetch(); $s = $d->prepare('select id from t'); $s->execute(); echo 'from the first row: ', json_encode($s->fetchAll(PDO::FETCH_COLUMN)), "\n"; $s = null;
thrice($d, 'insert into t(a) values(?)', [40]);
thrice($d, 'insert into t(id) values(7)');
thrice($d, 'update t set a = a + 1 where id = 1');
thrice($d, 'select a, a from t where id = 1');
thrice($d, 'delete from t where id > 3');
$r = []; for ($i = 0; $i < 3; $i++) $r[] = $d->prepare('select random()')->execute() ? $d->query('select random()')->fetchColumn() : 0; echo 'random: ', count(array_unique($r)), "\n";

echo "-- the schema\n";
foreach (['alter table t add column c default 5', 'alter table t rename column a to aa', 'alter table t drop column c', 'create index i on t(aa)', 'drop index i', 'analyze', 'reindex', 'vacuum', 'alter table t rename to u', 'create table t(z)', 'drop table t', 'alter table u rename to t', 'create view v as select id from t', 'drop view v', 'create view v as select aa from t limit 1'] as $change) {
    run($d, $change); thrice($d, 'select * from t limit 1'); thrice($d, 'select * from v');
}
echo "-- a change that is taken back\n";
run($d, 'begin', 'create table n(a)', 'insert into n values(1)'); thrice($d, 'select * from n');
run($d, 'rollback', 'create table n(b, c)', 'insert into n values(2, 3)'); thrice($d, 'select * from n');
run($d, 'begin', 'savepoint s', 'drop table n'); thrice($d, 'select * from n'); run($d, 'rollback to s'); thrice($d, 'select * from n');
run($d, 'alter table n add column d'); thrice($d, 'select * from n'); run($d, 'rollback'); thrice($d, 'select * from n');
$drop = $d->prepare('drop table n'); thrice($d, 'select * from n'); $drop->execute(); $drop = null; thrice($d, 'select * from n');

echo "-- triggers and defaults\n";
run($d, 'create table log(n)', 'create table w(a default 1)'); $add = 'insert into w default values';
thrice($d, $add); run($d, 'create trigger g after insert on w begin insert into log values(new.a); end'); thrice($d, $add); thrice($d, 'select count(*) from log');
run($d, 'drop trigger g'); thrice($d, $add); thrice($d, 'select count(*) from log');
run($d, 'create trigger g instead of insert on v begin insert into log values(new.aa); end'); thrice($d, 'insert into v values(9)'); run($d, 'drop trigger g'); thrice($d, 'insert into v values(9)'); thrice($d, 'select count(*) from log');

echo "-- another connection\n";
$e = open($file); thrice($d, 'select * from t limit 1');
$e->exec('alter table t add column e default 6'); thrice($d, 'select * from t limit 1'); $e->exec('drop view v; create view v as select 1 as one'); thrice($d, 'select * from v');
$e->exec('insert into log values(77)'); thrice($d, 'select count(*) from log'); $e->exec('begin exclusive'); $d->setAttribute(PDO::ATTR_TIMEOUT, 0); thrice($d, 'select * from t limit 1'); thrice($d, 'insert into log values(1)'); $e->exec('rollback'); thrice($d, 'select * from t limit 1');

echo "-- other databases\n";
foreach (['p', 'q'] as $n) { $x = open("$argv[1]/$n.db"); $x->exec("create table $n(a); insert into $n values('$n'); create table only(a$n)"); $x = null; }
thrice($d, 'select * from only'); $d->exec("attach '$argv[1]/p.db' as o"); thrice($d, 'select * from only'); thrice($d, 'select * from o.only');
$d->exec('detach o'); thrice($d, 'select * from o.only'); $d->exec("attach '$argv[1]/q.db' as o"); thrice($d, 'select * from o.only'); $d->exec('detach o'); thrice($d, 'select * from only');
run($d, 'create temp table t(temporary)'); thrice($d, 'select * from t limit 1'); run($d, 'drop table temp.t'); thrice($d, 'select * from t limit 1');
$d = $e = null; $d = open($file);

echo "-- functions and collations\n";
class Said { function __construct(public string $what) {} function __invoke($x = '') { return "$this->what $x"; } }
thrice($d, "select f(1)"); $d->createFunction('f', new Said('one')); thrice($d, 'select f(1)'); $d->createFunction('f', new Said('two')); thrice($d, 'select f(1)');
$d->createFunction('f', new Said('none'), 0); thrice($d, 'select f(1)'); thrice($d, 'select f()');
thrice($d, "select upper('a')"); $d->createFunction('upper', new Said('upper')); thrice($d, "select upper('a')");
$d->createFunction('again', function ($n) use (&$d) { return $n > 2 ? 0 : 1 + $d->query("select again($n + 1)")->fetchColumn(); }); thrice($d, 'select again(0)');
$inner = function ($n) use (&$d) { if (!$n) return 'end'; $s = $d->prepare('select inner(?)'); $s->execute([$n - 1]); return $n . $s->fetchColumn(); }; $d->createFunction('inner', $inner); thrice($d, 'select inner(?)', [3]);
$d->createFunction('swap', function () use (&$d) { $d->createFunction('f', fn($x) => "three $x", 1); return 'swapped'; }); thrice($d, 'select f(1)'); thrice($d, 'select swap()'); thrice($d, 'select f(1)');
$d->createAggregate('g', fn($c, $n, $x) => $c + $x, fn($c, $n) => "sum $c", 1); thrice($d, 'select g(id) from t'); $d->createAggregate('g', fn($c, $n, $x) => $c - $x, fn($c, $n) => "less $c", 1); thrice($d, 'select g(id) from t');
thrice($d, 'select id from t order by b collate c'); $d->createCollation('c', 'strcmp'); thrice($d, 'select id from t order by b collate c'); $d->createCollation('c', fn($a, $b) => strcmp($b, $a)); thrice($d, 'select id from t order by b collate c');

echo "-- settings\n";
$d = null; $d = open($file); thrice($d, 'select t.id from t limit 1');
foreach (['pragma short_column_names = off', 'pragma full_column_names = on', 'pragma full_column_names = off', 'pragma short_column_names = on'] as $p) { run($d, $p); thrice($d, 'select t.id from t limit 1'); }
$p = $d->prepare('pragma full_column_names = on'); $q = $d->prepare('pragma short_column_names = off'); thrice($d, 'select t.id from t limit 1'); $p->execute(); $q->execute(); $p = $q = null; thrice($d, 'select t.id from t limit 1'); $d = null; $d = open($file);
thrice($d, "select 'A' like 'a'"); run($d, 'pragma case_sensitive_like = on'); thrice($d, "select 'A' like 'a'"); run($d, 'pragma case_sensitive_like = off'); thrice($d, "select 'A' like 'a'");
run($d, 'create table p(id integer primary key)', 'create table k(p references p(id))'); thrice($d, 'insert into k values(5)'); run($d, 'pragma foreign_keys = on'); thrice($d, 'insert into k values(5)'); run($d, 'pragma foreign_keys = off'); thrice($d, 'insert into k values(5)');
run($d, 'pragma reverse_unordered_selects = on'); thrice($d, 'select id from t'); run($d, 'pragma reverse_unordered_selects = off'); thrice($d, 'select id from t');
run($d, 'create table r(a)', 'create trigger rr after insert on r when new.a < 3 begin insert into r values(new.a + 1); end'); thrice($d, 'insert into r values(1)'); thrice($d, 'select count(*) from r'); run($d, 'pragma recursive_triggers = on'); thrice($d, 'insert into r values(1)'); thrice($d, 'select count(*) from r');
run($d, 'pragma ignore_check_constraints = off', 'create table ch(a check(a > 0))'); thrice($d, 'insert into ch values(0)'); run($d, 'pragma ignore_check_constraints = on'); thrice($d, 'insert into ch values(0)');

echo "-- an authorizer\n";
$d = null; $d = open($file); thrice($d, 'select id from t limit 1'); $asked = 0;
$d->setAuthorizer(function () use (&$asked) { $asked++; return Pdo\Sqlite::OK; }); thrice($d, 'select id from t limit 1'); echo 'asked: ', $asked > 0 && $asked % 3 === 0 ? 'each time' : "$asked times", "\n";
$d->setAuthorizer(fn($a) => $a === 20 ? Pdo\Sqlite::IGNORE : Pdo\Sqlite::OK); thrice($d, 'select id from t limit 1');
$d->setAuthorizer(fn($a) => Pdo\Sqlite::DENY); thrice($d, 'select id from t limit 1'); $d->setAuthorizer(null); thrice($d, 'select id from t limit 1');

echo "-- what is locked and what is left\n";
$s = $d->prepare('select id from t'); $s->execute(); $s->fetch(); run($d, 'drop table log'); $s = null; run($d, 'drop table log'); thrice($d, 'select count(*) from log');
for ($i = 0; $i < 40; $i++) { $s = $d->prepare("select $i + id from t limit 1"); $s->execute(); $n = $s->fetchColumn(); } echo "forty texts: $n\n"; $s = null;
for ($i = 0; $i < 2; $i++) echo strlen($d->query('select ' . "'" . str_repeat('x', 3000) . "'")->fetchColumn()), "\n"; foreach (["select 1;", " select 1", "select 1 ", "SELECT 1", "select 1; select 2", "/* a */ select 1", "select 'é'", "", "select", "selec 1"] as $sql) { try { $a = $d->prepare($sql); $b = $d->prepare($sql); $b->execute(); echo json_encode([$b->queryString, $b->fetchAll(PDO::FETCH_NUM)], JSON_UNESCAPED_UNICODE), "\n"; } catch (PDOException | ValueError $e) { echo $e->getMessage(), "\n"; } } $a = $b = null;
$e = open($file); $e->setAttribute(PDO::ATTR_TIMEOUT, 0); run($e, 'begin exclusive', 'rollback'); $d = $e = null; echo implode(' ', array_map('basename', glob("$argv[1]/a.db*"))), "\n";

echo "-- SQLite3\n";
$d = new SQLite3($file); $d->enableExceptions(true); $sql = 'select id, ?1 as x from t where id < ?2';
$a = $d->prepare($sql); $b = $d->prepare($sql); $a->bindValue(1, 'a'); $a->bindValue(2, 3); $b->bindValue(1, 'b'); $b->bindValue(2, 9);
$x = $a->execute(); $y = $b->execute(); echo json_encode([$x->fetchArray(SQLITE3_NUM), $y->fetchArray(SQLITE3_NUM), $x->fetchArray(SQLITE3_NUM), $x->fetchArray(SQLITE3_NUM), $y->fetchArray(SQLITE3_NUM), $a->paramCount(), $b->readOnly(), $d->prepare($sql)->getSQL()]), "\n";
$a->close(); $b->close(); $d->exec('update t set aa = aa'); echo 'changes: ', $d->changes(); $c = $d->prepare($sql); echo ' ', $d->changes(), ' ', $d->lastErrorCode(), ' ', $d->lastErrorMsg(), "\n";
try { $d->prepare('select nothing'); } catch (Exception $e) { echo $e->getMessage(), "\n"; } echo $d->lastErrorCode(), ' '; $c = $d->prepare($sql); echo $d->lastErrorCode(), ' ', $d->lastErrorMsg(), "\n"; $c->close();
$d->close();
