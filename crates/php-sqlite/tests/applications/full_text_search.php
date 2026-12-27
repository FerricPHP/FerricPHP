<?php // FTS5, and the other tables of a file with an FTS5 table.
$f = $argv[1] . '/f.db'; $d = new PDO("sqlite:$f"); $d->exec('create table t(a); insert into t values(42); create virtual table s using fts5(a)'); $d->exec("insert into s values('hello world'), ('other')");
$d = null; $d = new PDO("sqlite:$f"); echo $d->query('select a from t')->fetchColumn(), ' ', $d->query("select a from s where s match 'world'")->fetchColumn(), "\n";
