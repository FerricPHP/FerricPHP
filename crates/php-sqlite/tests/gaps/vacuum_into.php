<?php // The files VACUUM INTO makes, and those it does not make.
require __DIR__ . '/ask.php';
$dir = $argv[1];
chdir($dir);
$d = new PDO("sqlite:a.db");
touch('empty'); file_put_contents('it is no database', 'text'); mkdir('directory');
ask($d, 'create table t(a)', 'insert into t values(1), (2)', 'pragma user_version = 5', "attach 'other.db' as other", 'create table other.u(a)', "insert into other.u values('other')",
    "vacuum into 'b.db'", "vacuum into 'b.db'", "vacuum into 'empty'", "vacuum into 'it is no database'", "vacuum into 'directory'", "vacuum main into 'c' || '.db'", "vacuum other into 'it''s.db'", "vacuum into 'file:d.db?mode=rwc'", 'vacuum into "e.db"',
    "vacuum into 5 + 'x'", 'vacuum into null', "vacuum into 'missing/x.db'", "vacuum into 'a.db'", "vacuum into ''", "vacuum into ':memory:'");
$s = $d->prepare('vacuum into ?');
var_dump($s->execute(['g.db']));
ask($d, 'begin', "vacuum into 'h.db'", 'rollback', 'select count(*) from t');
foreach (['b.db', 'empty', 'c.db', "it's.db", 'd.db', 'e.db', 'g.db'] as $f) ask(new PDO("sqlite:$f"), 'select name from sqlite_master', 'pragma user_version', 'pragma integrity_check');
echo implode(' ', array_diff(scandir('.'), ['.', '..'])), "\n";
$s = null;
echo "open_basedir\n";
mkdir('allowed'); mkdir('allowed/in');
ini_set('open_basedir', "$dir/allowed");
chdir('allowed/in');
set_error_handler(fn(int $code, string $why) => print('Warning: ' . str_replace($dir, 'DIR', $why) . "\n"));
foreach ([new PDO('sqlite:i.db'), new SQLite3('j.db')] as $i => $d) {
    foreach (['create table t(a)', "vacuum into 'k$i.db'", "vacuum into '../l$i.db'", "vacuum into '../../m$i.db'", "vacuum into '$dir/m$i.db'", "attach '../../m$i.db' as m", "attach 'n$i.db' as n", 'create table n.t(a)'] as $q) {
        try {
            echo str_replace($dir, 'DIR', $q), ': ', json_encode($d->exec($q)), "\n";
        } catch (PDOException $e) {
            echo $e->getMessage(), "\n";
        }
    }
}
$d = null;
echo implode(' ', array_diff(scandir('.'), ['.', '..'])), ', ', implode(' ', array_diff(scandir('..'), ['.', '..'])), "\n";
var_dump(@file_exists("$dir/m0.db"));
