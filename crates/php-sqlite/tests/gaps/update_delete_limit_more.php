<?php
// UPDATE and DELETE with ORDER BY and LIMIT: aliases, parameters, RETURNING, triggers, other forms.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create table t(rowid text, n int)', "insert into t values('a', 1), ('b', 2), ('c', 3), ('d', 4)", 'create table log(x)', 'create trigger r after delete on t begin insert into log values(old.rowid); end');
$s = $d->prepare('update t as u set n = n + ? where u.n > ? order by n desc limit ?');
$s->bindValue(1, 10, PDO::PARAM_INT); $s->bindValue(2, 1, PDO::PARAM_INT); $s->bindValue(3, 2, PDO::PARAM_INT);
$s->execute();
echo $s->rowCount(), "\n";
ask($d, 'select * from t', 'delete from t order by n limit 1', 'select * from log', 'delete from t where n > 2 limit 1 offset 1', 'select count(*) from t', 'delete from t order by n', 'update t set n = 0 order by n', 'delete from missing limit 1', 'with w as (select 13 as m) delete from t where n in (select m from w) limit 5', 'select * from t');
