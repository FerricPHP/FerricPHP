<?php // The connection that had the file open when it was emptied sees an empty database and can fill it again.
$f = $argv[1] . '/u.db';
$d = PDO::connect("sqlite:$f"); $d->exec('pragma foreign_keys = on'); $d->createFunction('f', fn($a) => $a + 1, 1);
$d->exec('create table a(id integer primary key, t text); create table b(id integer primary key, t text)');
$d->beginTransaction(); for ($i = 0; $i < 300; $i++) $d->exec("insert into a(t) values('row $i " . str_repeat('x', 50) . "')"); $d->commit();
file_put_contents($f, ''); clearstatcache();
echo json_encode($d->query('select name from sqlite_master')->fetchAll(PDO::FETCH_COLUMN)), "\n";
$d->exec('create table a(id integer primary key, t text)'); $d->exec("insert into a(t) values('new')");
echo $d->query('select count(*) from a')->fetchColumn(), ' ', $d->query('pragma foreign_keys')->fetchColumn(), ' ', $d->query('select f(1)')->fetchColumn(), "\n";
$d = null; $d = new PDO("sqlite:$f");
echo json_encode($d->query('select name from sqlite_master')->fetchAll(PDO::FETCH_COLUMN)), ' ', $d->query('pragma integrity_check')->fetchColumn(), "\n";
