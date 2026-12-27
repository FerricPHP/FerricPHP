<?php // A database copied over one that is open is read from the next statement on, also with an older schema.
$dir = $argv[1]; $f = "$dir/a.db"; $g = "$dir/b.db"; foreach ([$f, $g] as $x) @unlink($x);
$d = new PDO("sqlite:$g"); $d->exec("create table other(a); insert into other values('from the backup')"); $d = null;
$d = new PDO("sqlite:$f"); $d->exec('create table t(a); create table u(a); create table w(a)'); $d->exec("insert into t values(1)"); echo $d->query('select count(*) from t')->fetchColumn(), "\n";
copy($g, $f);
try { echo json_encode($d->query('select name from sqlite_master')->fetchAll(PDO::FETCH_COLUMN)), "\n"; echo $d->query('select a from other')->fetchColumn(), "\n"; $d->exec("insert into other values('new')"); echo $d->query('pragma integrity_check')->fetchColumn(), "\n"; } catch (Throwable $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; }
$d = null; $d = new PDO("sqlite:$f"); echo json_encode($d->query('select a from other')->fetchAll(PDO::FETCH_COLUMN)), ' ', $d->query('pragma integrity_check')->fetchColumn(), "\n";
