<?php // R*Tree tables of the same name in main, temp and an attached database.
require __DIR__ . '/ask.php';
$d = new PDO("sqlite:{$argv[1]}/a.db");
$file = "{$argv[1]}/b.db";
$d->exec('attach ' . $d->quote($file) . ' as other');
ask($d, 'create virtual table r using rtree(id, x0, x1)', 'create virtual table other.r using rtree(id, x0, x1, y0, y1, +a)', 'create virtual table temp.r using rtree_i32(id, x0, x1)',
    "insert into r values(1, 1, 1)", "insert into main.r values(2, 2, 2), (3, 2, 3)", "insert into other.r values(4, 1, 2, 3, 4, 'other')", 'insert into temp.r values(5, 5.5, 6.5)', 'select * from r', 'select * from main.r', 'select * from other.r', 'select * from temp.r',
    'update other.r set a = a || id', 'update main.r set x1 = x1 + 1 where id = 2', 'delete from main.r where id = 3', 'delete from r', 'select * from main.r', 'select * from other.r', 'select * from temp.r', 'select m.id, o.id from main.r m, other.r o where m.x0 <= o.x1',
    'insert into other.r(id, x0, x1) select id, x0, x1 from main.r', 'select id from other.r', "select rtreecheck('r'), rtreecheck('other', 'r'), rtreecheck('temp', 'r')", 'pragma other.integrity_check', 'select name, sql from other.sqlite_schema', 'select name from temp.sqlite_schema',
    'drop table r', 'select * from r', 'create trigger other.t after delete on r begin select 1; end', 'create table other.t(a)', 'create trigger other.t after insert on t begin insert into r(id, x0, x1) values(new.a, 1, 2); delete from r where id = 4; end', 'insert into t values(77)', 'select id from other.r', 'select id from main.r', 'drop table other.r', 'select name from other.sqlite_schema', 'select id from r');
$d = new PDO("sqlite:$file");
$d->exec("attach '{$argv[1]}/a.db' as [the first]");
ask($d, 'select * from [the first].r', 'insert into [the first].r values(9, 9, 9)', 'update [the first].r set x1 = 10', 'select * from r', 'create virtual table [the first].[a b] using rtree("an id", "x ""0", x1)', 'insert into [a b] values(1, 2, 3)', 'select "an id", "x ""0" from [a b]', 'select name, sql from [the first].sqlite_schema');
