<?php // R*Tree tables in triggers: the usual ones that keep an index of another table, and those of SQLite's documentation.
require __DIR__ . '/ask.php';
$file = $argv[1] . '/t.db';
$d = new PDO("sqlite:$file");
ask($d, 'create virtual table r using rtree(id, x0, x1, +a)', 'create table t(id integer primary key, x, w, a)',
    'create trigger ti after insert on t begin insert into r values(new.id, new.x, new.x + new.w, new.a); end',
    'create trigger tu after update on t begin update r set id = new.id, x0 = new.x, x1 = new.x + new.w, a = new.a where id = old.id; end',
    'create trigger td after delete on t begin delete from r where id = old.id; end',
    "insert into t values(1, 1, 2, 'a'), (2, 5, 1, 'b'), (3, 7, 7, 'c')", 'select * from r', 'select changes(), last_insert_rowid()', "update t set x = x + 10, a = a || '!' where id > 1", 'select * from r', 'update t set id = 20 where id = 2', 'delete from t where id = 1', 'select * from r', 'update t set w = -1', 'select * from t', 'select * from r', "select rtreecheck('r')");
$d = null;
$d = new PDO("sqlite:$file");
ask($d, 'insert into t select id + 100, x, w, a from t', 'select * from r', 'select sql from sqlite_schema where type = \'trigger\'',
    'create table log(what, n)', 'create trigger lg before insert on log when new.n > 0 begin insert or replace into r(id, x0, x1) values(new.n, 0, 1), (new.n + 1, 0, 2); insert or ignore into r select id, 0, 0, \'ignored\' from t; update or ignore r set id = 3 where id = new.n; select count(*) from r; insert into t(id, x, w, a) select max(id) + 1, 1, 1, \'max\' from r; end',
    "insert into log values('a', 500), ('b', 0), ('c', 501)", 'select * from r order by id', 'select * from t', 'select * from log', "select rtreecheck('r')", 'drop trigger lg', 'drop trigger ti', "insert into t values(900, 1, 1, 'z')", 'select count(*) from r where id = 900',
    'create temp trigger tt after insert on t begin insert into r values(new.id, 5, 6, \'temp\'); end', "insert into t values(901, 1, 1, 'z')", 'select * from r where id = 901');
