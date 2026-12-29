<?php // R*Tree tables: every form of a statement that reads or writes one.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$left = ['select id, x0, x1, y0, y1, name from r order by id', 'select changes(), last_insert_rowid()'];
ask($d, 'create virtual table r using rtree(id, x0, x1, y0, y1, +name, +n INTEGER)', 'create table p(k integer primary key, a, b)', 'insert into p values(1, 0, 4), (2, 3, 9), (3, 20, 21)',
    "insert into r values(1, 0, 5, 0, 5, 'one', 11), (2, 6, 9, 6, 9, 'two', 22)", ...$left);
ask($d, "insert into r(x0, x1, y0, y1, name) values(0.1, 0.1, -0.1, -0.1, 'inexact')", 'insert into r(id, x1, x0) values(10, 8, 7)', "insert into r(name, id, x0, x1) select 'p' || k, k + 100, a, b from p where k > 1", 'insert into r default values', ...$left);
ask($d, "insert into r(rowid, id, x0, x1) values(500, 40, 1, 2)", "insert into r values('41', '1.5', 'abc', x'31', null, 5, 6)", ...$left);
ask($d, 'select id from r where x0 < 3 and x1 > 3', 'select id from r where x0 >= 6 and y1 <= 9.0', 'select id from r where id = 2', "select id from r where id in (1, 2, 3, 77) and x0 >= 0", 'select id from r where x0 between 6 and 8', 'select id from r where x0 = 6',
    "select id from r where x0 > 'text'", "select count(*) from r where x0 < 'text'", 'select id from r where x0 < null', "select id from r where x0 > '5'", 'select id from r where rowid = 10', 'select rowid, * from r where id = 1', "select id from r where name = 'two'", 'select id from r where n > 11', 'select id, x0 from r order by x0 desc, id limit 3', 'select count(*), max(x1), min(y0) from r');
ask($d, 'select p.k, r.id from p, r where r.x0 >= p.a and r.x1 <= p.b order by 1, 2', 'select p.k, r.id from p left join r on r.id = p.k order by 1', 'select a.id, b.id from r a join r b on a.x0 < b.x1 and b.x0 < a.x1 and a.id < b.id order by 1, 2', 'select id from r where id in (select k from p) order by id', 'select k from p where exists (select 1 from r where r.id = p.k)',
    'with near as (select id, x0 from r where x0 < 7) select count(*), max(x0) from near', 'select id from r where x0 > 15 union select k from p order by 1');
ask($d, "update r set name = 'ONE' where id = 1", 'update r set x0 = x0 + 1, x1 = x1 + 1 where x0 < 7', ...$left);
ask($d, 'update r set id = id + 1000 where id > 100', 'update r set (y0, y1) = (1, 2) where id = 1', 'update r set (y0, y1) = (select a, b from p where k = 3) where id = 2', 'update r as t set x1 = t.x1 + p.b from p where p.k = t.id', 'update r set y1 = (select max(b) from p) where id in (select k from p)', 'with w(i) as (values(10)) update r set y1 = 50 where id in (select i from w)', ...$left);
ask($d, 'delete from r where x0 > 20', 'delete from r where id = 40', "delete from r where name is null and id in (select id from r where x1 = 0)", ...$left);
ask($d, 'delete from r', ...$left);
$s = $d->prepare('insert into r values(?, ?, ?, ?, ?, ?, ?)');
for ($i = 1; $i <= 3; $i++) echo json_encode([$s->execute([$i, $i, $i + 1.25, -$i, $i, "row $i", $i]), $s->rowCount(), $d->lastInsertId()]), "\n";
$s = $d->prepare('select id, name from r where x0 >= :low and x1 <= :high');
foreach ([[0, 9], [2, 4], [2.5, 4.25], [5, 1]] as [$low, $high]) { $s->execute(['low' => $low, 'high' => $high]); echo json_encode($s->fetchAll(PDO::FETCH_NUM)), "\n"; }
$s = $d->prepare('update r set y1 = y1 + :by, name = :name where id = :id');
echo json_encode([$s->execute(['id' => 2, 'name' => 'new', 'by' => 0.5]), $s->rowCount()]), "\n";
$s = $d->prepare('delete from r where id = ?');
foreach ([1, 1] as $id) { $s->execute([$id]); echo $s->rowCount(), "\n"; }
ask($d, 'select * from r', "insert into r values(null, 1, 2, 3, 4, 'a', 'b') returning id, rowid, x0, name || '!', *", 'select typeof(id), typeof(x0), typeof(name), typeof(n) from r', 'pragma table_info(r)', 'pragma table_xinfo(r)');
ask($d, 'create virtual table i using rtree_i32(id, x0, x1)', 'insert into i values(1, 1, 2), (2, -2147483648, 2147483647), (3, 1.9, 2.9), (4, 2147483648, 2147483649)', 'select * from i', 'select id, typeof(x0) from i where x0 >= 1', 'select id from i where x0 > 0.5 and x1 < 2.5', 'create view v as select id, x1 - x0 as w from r', 'select * from v', 'create table c as select * from i', 'select * from c');
