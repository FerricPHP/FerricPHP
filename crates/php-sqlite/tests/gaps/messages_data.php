<?php // Error messages of statements that read and change rows.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec('create table t(a); create view v as select a from t; create view w as select * from missing; create table s(a int, b blob) strict');
ask($d, 'insert into v values(1)', 'update v set a = 1', 'delete from v', 'update t set missing = 1', 'select * from w', "insert into s(a) values('x')", "insert into s(b) values('x')", "select a from t where a match 'x'", 'with q(x, y) as (select 1) select * from q', "select json_object('a')", "select group_concat(distinct a, '-') from t", 'select a, 5 from t group by a, 5', 'select 0x1ffffffffffffffff', "select load_extension('x')");
