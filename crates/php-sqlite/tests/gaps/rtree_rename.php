<?php // ALTER TABLE .. RENAME of an R*Tree table.
require __DIR__ . '/ask.php';
$file = $argv[1] . '/t.db';
$d = new PDO("sqlite:$file");
$d->exec('create virtual table r using rtree(id, x0, x1, +a)');
$d->exec("insert into r values(1, 1, 2, 'a')");
$d = null;
$d = new PDO("sqlite:$file");
ask($d, 'alter table r rename to s', 'select * from s', 'select * from r', "insert into s values(2, 2, 3, 'b')", 'select name, tbl_name, sql from sqlite_schema', "select rtreecheck('s')", 'create table t(a)', 'alter table s rename to t', 'alter table s rename to [a b]', 'select * from [a b]', 'select name, sql from sqlite_schema', 'alter table t rename to u', 'alter table [a b] add column c', 'alter table [a b] rename column a to c', 'alter table [a b] drop column a', 'select * from [a b]');
