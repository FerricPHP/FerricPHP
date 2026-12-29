<?php // A COMMIT that a reader keeps out leaves the transaction open; ROLLBACK ends it, whoever reads.
require __DIR__ . '/ask.php';
$open = fn(string $f) => new PDO("sqlite:$argv[1]/$f", null, null, [PDO::ATTR_TIMEOUT => 0]);
$a = $open('a.db'); $b = $open('a.db');
$open('b.db')->exec('create table u(a)');
ask($a, 'create table t(a)', 'insert into t values(1)', 'begin', 'select a from t');
ask($b, 'begin immediate', 'insert into t values(2)', 'commit', 'commit', 'rollback', 'rollback', 'select a from t', 'begin exclusive', 'begin immediate', 'rollback');
echo "beginTransaction()\n";
$b->beginTransaction();
$b->exec('insert into t values(3)');
try { $b->commit(); } catch (PDOException $e) { echo $e->getMessage(), "\n"; }
var_dump($b->inTransaction(), $b->rollBack(), $b->inTransaction());
echo "SQLite3\n";
$c = new SQLite3("$argv[1]/a.db");
var_dump($c->exec('begin; insert into t values(4)'), @$c->exec('commit'), $c->lastErrorMsg(), $c->exec('rollback'));
echo "two files\n";
$b->exec("attach '$argv[1]/b.db' as y");
ask($b, 'begin', 'insert into y.u values(5)', 'insert into t values(5)', 'commit', 'rollback', 'select * from y.u');
process("$argv[1]/a.db", 'begin immediate', 'insert into t values(6)', 'commit', 'rollback', 'select a from t');
var_dump(file_exists("$argv[1]/a.db-journal"));
ask($a, 'commit', 'insert into t values(7)');
ask($b, 'insert into t values(8)', 'select a from t', 'pragma integrity_check');
