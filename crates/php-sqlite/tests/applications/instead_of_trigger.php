<?php // A view made writable by an INSTEAD OF trigger.
$d = new PDO('sqlite::memory:'); $d->exec('create table t(a); create view v as select a from t; create trigger r instead of insert on v begin insert into t values(new.a * 2); end');
$d->exec('insert into v values(21)'); echo $d->query('select a from v')->fetchColumn(), "\n";
