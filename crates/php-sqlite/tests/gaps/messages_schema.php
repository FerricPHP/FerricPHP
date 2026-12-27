<?php // Error messages of statements that change the schema.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$d->exec('create table t(a, b); create view v as select a from t; create index i on t(b)');
ask($d, 'create table sqlite_x(a)', 'create table u(a, primary key(z))', 'create table missing.u(a)', 'create table u(a, foreign key(a) references t(a, b))', 'create table w(a) without rowid', 'create table g(a, b as (b + 1))',
    'drop index missing', 'drop view t', 'drop table v', 'drop table sqlite_master', 'alter table t drop column b', 'alter table t add column c unique', 'alter table t add column c primary key', 'alter table t rename column a to b', 'analyze missing', 'vacuum missing', 'detach main');
