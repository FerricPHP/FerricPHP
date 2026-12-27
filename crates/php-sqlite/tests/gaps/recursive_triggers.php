<?php // With recursive_triggers on, a trigger fires itself until its condition is false.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec('create table t(a); create trigger tr after insert on t when new.a < 5 begin insert into t values(new.a + 1); end');
ask($d, 'insert into t values(1)', 'select group_concat(a) from t', 'pragma recursive_triggers = on', 'delete from t', 'insert into t values(1)', 'select group_concat(a) from t');
$d->exec('create table tree(id integer primary key, parent int); insert into tree values(1, null), (2, 1), (3, 2), (4, 3)');
$d->exec('create trigger below after delete on tree begin delete from tree where parent = old.id; end');
ask($d, 'delete from tree where id = 1', 'select count(*) from tree');
$d->exec('create table e(a); create trigger endless after insert on e begin insert into e values(new.a + 1); end');
ask($d, 'insert into e values(1)', 'select count(*) from e');
