<?php // PRAGMA recursive_triggers keeps its value, and triggers that never reach their own table again work as without it.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec('create table t(id integer primary key, a unique, seen); create table log(x); create table child(p references t(id) on delete cascade)');
$d->exec('create trigger logs after insert on t begin insert into log values(new.a); update t set seen = 1 where id = new.id; end');
$d->exec("create trigger names after update of a on t begin update t set seen = 'renamed' where id = new.id; end");
$d->exec("create trigger gone after delete on child begin insert into log values('child of ' || old.p); end");
foreach (['1', 'on', "'yes'", 'TRUE', '0', 'off', 'maybe', '-1', '2'] as $v) ask($d, "pragma recursive_triggers = $v", 'pragma recursive_triggers');
ask($d, 'pragma foreign_keys = 1', "insert into t(a) values('one'), ('two')", 'insert into child values(1), (2)', "update t set a = 'three' where id = 2", 'select * from t', 'delete from t where id = 1', 'select * from log', "insert or replace into log values('x')", "replace into t values(5, 'three', null)", 'select * from t', 'select * from child', "insert into t(a) values('three') on conflict(a) do update set a = 'four'", 'select * from t');
