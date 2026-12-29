<?php // R*Tree tables: conflict clauses, the texts of errors, and what a statement that fails leaves behind.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$left = ['select * from r order by id', "select rtreecheck('r'), changes(), last_insert_rowid()"];
ask($d, 'create virtual table r using rtree(id, x0, x1, +a)', "insert into r values(1, 1, 2, 'a'), (2, 2, 3, 'b'), (3, 3, 4, 'c')");
ask($d, "insert into r values(4, 4, 5, 'd'), (2, 0, 0, 'again')", "insert into r values(5, 4, 5, 'd'), (6, 9, 8, 'wrong')", "insert or abort into r values(4, 4, 5, 'd'), (2, 0, 0, 'again')", ...$left);
ask($d, "insert or ignore into r values(4, 4, 5, 'd'), (2, 0, 0, 'again'), (6, 9, 8, 'wrong'), (7, 7, 8, 'g')", ...$left);
ask($d, "insert or replace into r values(2, 20, 30, 'B'), (8, 8, 9, 'h')", "replace into r values(2, 21, 31, 'B2')", "insert or replace into r values(9, 9, 8, 'wrong')", ...$left);
ask($d, 'update r set id = 1 where id = 2', 'update r set id = id + 1', 'update r set x0 = 100 where id = 3', 'update r set id = 50 - id', ...$left);
ask($d, 'update or ignore r set id = 49 where id in (48, 47)', 'update or replace r set id = 49 where id = 47', 'update or ignore r set x0 = 1000', ...$left);
ask($d, "insert into r values(1, 2, 3)", "insert into r(id, x0) values(1, 2, 3)", "insert into r(id, missing) values(1, 2)", 'update r set missing = 1', 'delete from r where missing = 1', 'select missing from r', "insert into r values(1, 2, 3, 4) on conflict do nothing", 'update r set x0 = 1 returning id', 'delete from r returning id', 'insert into r select 1, 2');
ask($d, 'create virtual table r using rtree(id, x0, x1)', 'create virtual table if not exists r using rtree(id, x0, x1)', 'create virtual table e using rtree(id, x0)', 'create virtual table e using rtree(id, x0, x1, y0)', 'create virtual table e using rtree(id, x0, x1, y0, y1, z0, z1, a, b, c, d, e, f)', 'create virtual table e using rtree(id, x0, x1, +a, y0, y1)', 'create virtual table e using rtree', 'create virtual table e using rtree()', 'select count(*) from sqlite_schema');
foreach (["insert into r values(49, 1, 2, 'x')", 'insert into r(id, x0, x1) values(100, 3, 2)', 'insert into r values(1)'] as $q) {
    try { $d->exec($q); } catch (PDOException $e) { echo json_encode([$e->getCode(), $e->errorInfo]), "\n"; }
}
$s = $d->query('select id from r');
$s->fetch();
ask($d, 'delete from r', "insert into r values(60, 1, 2, 'x')", 'select count(*) from r');
$s = null;
ask($d, 'delete from r', "insert into r values(9223372036854775807, 1, 2, 'last')", "insert into r(x0, x1) values(1, 2)", 'select count(*), count(distinct id), max(id) from r');
$d->exec('drop table if exists moved; create virtual table moved using rtree(id, x0, x1); insert into moved values(1, 0, 0), (2, 0, 0), (3, 0, 0), (4, 0, 0)');
ask($d, 'update or replace moved set id = id + 1', 'select changes()', 'select id from moved', 'update or ignore moved set id = 5 where id > 2', 'select changes()', 'update moved set id = 5', 'select changes()', 'create table m(a)', 'create trigger m1 after insert on m begin update or replace moved set id = id + 1; end', 'insert into m values(1), (2)', 'select changes()', 'select id from moved');
echo $d->exec('update or replace moved set id = 9'), ' ', $d->query('select count(*) from moved')->fetchColumn(), "\n";
