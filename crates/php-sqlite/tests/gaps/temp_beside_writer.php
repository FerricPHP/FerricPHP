<?php // Temporary tables are no writing to the database: they can be made when it is only read, and while somebody else writes to it.
require __DIR__ . '/ask.php';
$f = "$argv[1]/a.db";
$open = fn(int $flags = 6) => new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0, Pdo\Sqlite::ATTR_OPEN_FLAGS => $flags]);
$open()->exec('create table t(a); insert into t values(1)');
$temp = ['create temp table u(a)', 'insert into u values(2)', 'select * from u, t', 'create index temp.i on u(a)', 'begin', 'insert into u values(3)', 'select * from u', 'commit',
    'create temp view w as select a + 1 from t', 'select * from w', 'alter table u add column b default 7', 'select * from u', 'drop view w', 'drop table u'];
echo "read only\n";
ask($open(1), ...$temp, ...['insert into t values(1)', 'create table v(a)', 'drop table t']);
echo "beside a writer\n";
$d = $open();
ask($d, 'select * from t');
$other = start_process($f, 0, 'begin immediate', 'insert into t values(5)', "ready $f.ready", "until $f.go", 'commit');
for ($i = 0; $i < 1000 && !file_exists("$f.ready"); $i++) usleep(10000);
ask($d, ...$temp);
touch("$f.go");
echo stream_get_contents($other);
pclose($other);
ask($d, 'create temp table u(a)', 'begin', 'insert into u select a from t', 'insert into t values(6)', 'rollback', 'select count(*) from u, t');
echo implode(' ', array_map('basename', glob("$argv[1]/*.db"))), "\n";
