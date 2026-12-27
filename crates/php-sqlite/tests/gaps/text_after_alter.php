<?php // The text of a schema after ALTER TABLE.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create table `t 1`(`id` int, `v` text)', 'create index "ix" on "t 1"("v")', 'alter table `t 1` rename to `t_current`', 'alter table t_current rename column v to w', 'alter table t_current add column x int default 5', 'select sql from sqlite_master', 'create table n as select id, w as "a b" from t_current', "select sql from sqlite_master where name = 'n'");
