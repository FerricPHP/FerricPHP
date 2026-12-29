<?php // An attached file is locked, read again and written like that of main, also when somebody else has it open.
require __DIR__ . '/ask.php';
$f = "$argv[1]/b.db";
$a = new PDO("sqlite:$argv[1]/a.db", null, null, [PDO::ATTR_TIMEOUT => 0]);
$b = new PDO("sqlite:$f", null, null, [PDO::ATTR_TIMEOUT => 0]);
$attach = function ($file, $name) use ($a, $argv) {
    try { $a->exec("attach $file as $name"); echo "attached $name\n"; } catch (PDOException $e) { echo str_replace($argv[1], 'DIR', $e->getMessage()), "\n"; }
};
$b->exec('create table t(a); insert into t values(1)');
$q = $a->prepare('attach ? as b');
var_dump($q->execute([$f]));
ask($a, 'select * from b.t', 'create table u(a)');
ask($b, 'insert into t values(2)');
ask($a, 'select * from b.t', 'begin', 'insert into b.t values(3)', 'insert into u values(3)');
ask($b, 'select * from t', 'insert into t values(4)');
ask($a, 'rollback', 'select count(*) from b.t', 'begin', 'insert into b.t values(5)', 'insert into u values(5)', 'commit');
ask($b, 'select * from t', 'create table v(a)', 'insert into v values(6)', 'begin', 'select * from t');
echo "the other one reads: nothing is written to main either\n";
ask($a, 'select * from b.v', 'begin', 'insert into b.t values(7)', 'insert into u values(7)', 'commit');
ask($b, 'commit');
ask($a, 'commit', 'select * from u', 'pragma b.journal_mode', 'pragma b.journal_mode = truncate', 'pragma main.journal_mode');
$attach("'$f'", 'b'); $attach("'$f'", 'main');
$attach("'$argv[1]/' || 'b.db'", 'c');
ask($a, 'select * from c.v', 'detach b', 'select * from b.t', 'select count(*) from c.t');
$attach("'$argv[1]/new.db'", 'n');
ask($a, 'create table n.x(a integer primary key, b)', 'insert into n.x(b) values(1), (2)', 'select * from n.x');
var_dump((new PDO("sqlite:$argv[1]/new.db"))->query('select count(*) from x')->fetchColumn());
file_put_contents("$argv[1]/text.db", str_repeat('not a database ', 100));
$attach("'$argv[1]/text.db'", 'x');
$attach("'file:$argv[1]/none.db?mode=rw'", 'x'); $attach("'file:$argv[1]/none.db?mode=odd'", 'x');
$m = new PDO('sqlite::memory:');
$m->exec("attach '$f' as b");
ask($m, 'insert into b.t values(8)');
ask($b, 'select count(*) from t');
