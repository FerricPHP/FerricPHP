<?php // Texts of the schema with IF NOT EXISTS and after ALTER, messages, WITHOUT ROWID keys and locking_mode.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create table if not exists user(id integer primary key, name varchar(255), price NUMERIC(10, 2))', 'create index if not exists i1 on user(name)', 'CREATE INDEX IF NOT EXISTS i1 ON user ( name )', 'create view if not exists v as select 1', 'CREATE VIEW IF NOT EXISTS v AS SELECT 1', 'create trigger if not exists tr after insert on user begin select 1; end', 'select name, sql from sqlite_master order by name');
$d->exec("alter table user add column role varchar check (\"role\" in ('a', 'b')) not null default 'a'; alter table user add age integer not null default '18'; alter table user rename column name to nick; alter table user drop column age");
ask($d, "select sql from sqlite_master where name in ('user', 'i1') order by name", 'pragma table_info(user)',
    'create table w(a, b, c, primary key(b, a)) without rowid', 'pragma index_info(sqlite_autoindex_w_1)', 'pragma index_info(w)', 'pragma index_info(user)', "select name from pragma_index_info('sqlite_autoindex_w_1')",
    'create table without(a) without rowid', 'create table "w x"(a) without rowid', 'detach nosuch', "attach ':memory:' as main", "attach ':memory:' as x", 'create table x.t(a)', 'create view "a v" as select * from x.t',
    'pragma locking_mode', 'pragma main.locking_mode', 'pragma locking_mode = normal', 'pragma locking_mode = exclusive', 'pragma locking_mode', 'pragma main.locking_mode = normal', 'pragma locking_mode', 'pragma locking_mode = normal', 'pragma locking_mode', 'pragma locking_mode = nosuch');
