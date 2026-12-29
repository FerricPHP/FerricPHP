<?php // What creates, renames and drops R*Tree tables: in transactions, half way, in other databases, and beside triggers.
require __DIR__ . '/ask.php';
$file = $argv[1] . '/s.db';
$d = new PDO("sqlite:$file");
$tables = "select group_concat(name) from (select name from sqlite_schema order by name)";

echo "-- one that fails half way leaves nothing\n";
ask($d, 'create table s_node(a)', 'create virtual table s using rtree(id, x0, x1)', $tables, 'begin', 'create table z(a)', 'create virtual table s using rtree(id, x0, x1)', $tables, 'insert into z values(1)', 'commit', $tables, 'select * from z');
ask($d, 'create virtual table w using rtree(id, x0, x1)', 'create table k_parent(a)', 'alter table w rename to k', 'begin', 'insert into w values(5, 1, 2)', 'alter table w rename to k', 'insert into w values(6, 1, 2)', 'commit', 'select id from w', $tables, "select rtreecheck('w')");

echo "-- all in one transaction\n";
ask($d, 'begin', 'create virtual table m using rtree(id, x0, x1)', 'select changes()', 'insert into m values(1, 2, 3)', 'alter table m rename to n', 'insert into n values(2, 2, 3)', 'savepoint a', 'drop table n', 'select * from n', 'create virtual table n using rtree_i32(id, x0, x1)', 'insert into n values(3, 4.5, 5.5)', 'select * from n', 'rollback to a', 'select * from n', 'insert into n values(4, 4.5, 5.5)', 'commit', 'select * from n', "select rtreecheck('n')", 'begin', 'drop table n', 'rollback', 'select id from n');

echo "-- beside triggers\n";
ask($d, 'create table t(a)', 'create table u(a, b)', 'create trigger t1 after insert on t begin insert into w values(new.a, 1, 2); delete from w where id = new.a - 1; update w set x1 = 9 where id = new.a; end',
    'insert into t values(7)', 'alter table u rename to u2', 'alter table u2 add column c', 'alter table u2 rename column b to bb', 'alter table t rename column a to aa', 'insert into t values(8)', 'alter table t rename to tt', 'insert into tt values(20)', 'select * from w', "select sql from sqlite_schema where name = 't1'",
    'begin', 'alter table tt rename to t', 'alter table t rename column aa to a', 'insert into t values(21)', 'commit', 'select * from w');
ask($d, 'drop table w', 'insert into t values(9)', 'create virtual table w using rtree(id, x0, x1, +a)', 'insert into t values(10)', 'select * from w', 'drop table w', 'create virtual table w using rtree(id, x0, x1)', 'insert into t values(11)');
$other = new PDO("sqlite:$file");
ask($other, 'insert into t values(12)', 'select * from w');
ask($d, 'drop table w', 'create table w(id, x0, x1)', 'insert into t values(13)', 'select * from w');
ask($other, 'insert into t values(14)', 'select * from w', 'drop table w', 'create virtual table w using rtree(id, x0, x1)', 'drop trigger t1');
ask($d, 'create trigger t2 before insert on t begin insert into w values(new.a, 5, 6); end', 'create temp trigger t3 after insert on t begin update w set x0 = 0 where id = new.a; end', 'insert into t values(15)', 'select * from w', 'drop trigger t2', 'insert into t values(16)', 'drop trigger t3', 'create view v as select id, x0 from w', 'create trigger t4 instead of insert on v begin insert into w values(new.id, new.x0, new.x0 + 1); end', 'insert into v values(30, 1)', 'insert into v select id + 1, x0 + 1 from v where id = 30', 'select * from w');

echo "-- the conflict clause of the statement goes before the trigger's\n";
ask($d, 'create table c(a integer primary key, b)', 'create trigger t5 after insert on c begin insert into w values(new.a, new.b, new.b); end', 'delete from w', 'insert into w values(1, 1, 1)', 'insert into c values(1, 2)', 'insert or replace into c values(1, 3)', 'select * from w', 'insert or ignore into c values(4, 4)', 'delete from c', 'insert or ignore into c values(1, 5), (2, 5)', 'select * from w', 'delete from c', 'replace into c values(1, 6)', 'select * from w', 'drop trigger t5',
    'create trigger t6 after insert on c begin insert or ignore into w values(new.a, new.b, new.b); end', 'delete from c', 'insert into c values(1, 7)', 'select * from w', 'insert or abort into c values(2, 7)', 'insert or replace into c values(2, 8)', 'select * from w');
$s = $d->prepare('insert or replace into c values(?, ?)');
foreach ([[2, 9], [3, 9]] as $row) $s->execute($row);
ask($d, 'select * from w');

echo "-- names\n";
ask($d, 'create table q(x)', 'insert into q values(40), (41)', 'create virtual table o using RTREE(q, c0, c1)', 'insert into o select x, x, x from q', 'update o set c1 = (select max(x) from q), c0 = (select min(x) from q)', 'update o set (c0, c1) = (select 1, q.x from q where q.x = o.q)', 'delete from o where q in (select min(x) from q)', 'select * from o', 'with q as (select 50 as n) insert into o select n, n, n from q', 'insert into o select q + 1, c0, c1 from o', 'select * from o', "select rtreecheck('o')");

echo "-- in an attached database and in temp\n";
$d->exec("attach '{$argv[1]}/other.db' as other");
ask($d, 'begin', 'create virtual table other.r using rtree(id, x0, x1)', 'insert into r values(1, 1, 2)', 'create virtual table temp.p using rtree(id, x0, x1)', 'insert into p values(2, 1, 2)', 'commit', 'select * from r', 'select * from p', 'create table r(id, x0, x1)', 'create table other.t(a)', 'create trigger other.t7 after insert on t begin insert into r values(new.a, 1, 2); end', 'insert into other.t values(5)', 'select * from r', 'select * from other.r', 'begin', 'alter table other.r rename to r9', 'insert into r9 values(6, 1, 2)', 'drop table temp.p', 'rollback', 'select * from other.r', 'select * from p', 'pragma integrity_check');
