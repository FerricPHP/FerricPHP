<?php // RENAME edits the text of the indexes, views and triggers that use the table, and leaves the others as they are.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec("create table t(a int, b varchar(9) default 'x', c  int check (c > 1)); create table o(a, ref int references t(a));
create  index i on t(a  desc); create  index ib on t(b  , c) where c  > 5; create  index other on o(a  );
create  view v as select a  , t.b, 't' as s, t.c+1 from t where t.a  > 1; create  view w as select x.a  from t as x; create  view z as select a  from o;
create  view j as select t.a  , o.a from t join  o on t.a = o.ref; create  view n as select (select max(c  ) from t) from o where a in (select a  from t);
create trigger tr after insert on t begin select  1; insert into o(a) values (new.b  ); end;
create trigger t2 after update of c on t when new.c  > 1 begin update t set b = 'c'  where a = new.a; delete  from o where a = old.c; end;
create trigger t3 after insert on o begin insert into t(a, c)  values (1, new.a); end");
$d->exec('insert into t(a, c) values (2, 4)');
$show = 'select name, sql from sqlite_master order by name';
ask($d, 'alter table t rename column c to  d', $show, 'alter table t rename to u', $show, 'alter table u rename column b to "b b"', $show, 'alter table u rename column a to  A2', $show,
    'alter table o rename to  "o o"', $show, 'select * from v', 'select * from w', 'select * from j', 'select * from n', 'update u set d = 7', 'insert into "o o"(a) values (9)', 'select * from u', 'pragma integrity_check');
