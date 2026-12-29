<?php // ALTER TABLE .. RENAME of an R*Tree table that a trigger names.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create virtual table r using rtree(id, x0, x1)', 'create table t(a)', 'create trigger t1 after insert on t begin insert into r values(new.a, 1, 2); delete from r where id = new.a - 1; end', 'insert into t values(1)', 'alter table r rename to s', "select sql from sqlite_schema where type = 'trigger'", 'insert into t values(2)', 'select * from s');
ask($d, 'create table u(a, b)', 'create trigger t2 after insert on u begin delete from s where id = new.a; end', 'alter table u drop column b', 'insert into u values(2)', 'select * from s');
