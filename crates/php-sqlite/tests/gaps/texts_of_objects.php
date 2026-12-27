<?php
// sqlite_schema has the text of a statement as it was written, and ALTER TABLE edits it.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, "create  table  Main_T ( a int , -- one\n  B text default 'x' /* two */, c , unique ( B ) )", 'create  unique  index  I1 on main_t ( a , B desc ) where a > 1', "create view  V as\n select a , B from main_t", "create trigger  R after insert on main_t begin update main_t set c = 1 ; select 2 ; end", 'create temp table  tt( x )', 'select type, name, tbl_name, sql from sqlite_master', 'select name, sql from sqlite_temp_master');
ask($d, 'drop trigger R', 'drop view V', 'alter table main_t add column  d  int  not null default 3', 'alter table main_t drop column c', 'select sql from sqlite_master', 'alter table main_t rename column b to "e f"', 'select sql from sqlite_master', 'alter table main_t rename to T2', 'select name, sql from sqlite_master', "insert into t2(a) values(1)", 'select * from t2');
ask($d, 'create table p(id integer primary key)', 'create table k(p references p(id))', 'alter table p rename to q', "select sql from sqlite_master where name in ('q', 'k')");
