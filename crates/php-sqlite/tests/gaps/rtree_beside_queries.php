<?php // R*Tree tables: what is written to them while queries are open, and what is left when it fails.
require __DIR__ . '/ask.php';
$file = $argv[1] . '/t.db';
$d = new PDO("sqlite:$file");
$rows = fn(int $from, int $to): string => "with recursive n(i) as (values($from) union all select i + 1 from n where i < $to) insert into r select i, i % 37, i % 37 + 2, 'row ' || i from n";
ask($d, 'create virtual table r using rtree(id, x0, x1, +a)', 'create table t(a integer primary key, b)', "insert into t values(1, 'a'), (2, 'b'), (3, 'c'), (4, 'd')", $rows(1, 200));
$left = ["select count(*), sum(id), sum(x0), rtreecheck('r') from r"];
$open = fn(string $sql): PDOStatement => $d->query($sql, PDO::FETCH_NUM);
$rest = function (PDOStatement $s, string $what): void {
    $all = $s->fetchAll();
    echo $what, ': ', count($all), ' ', json_encode(array_slice($all, -2)), "\n";
};
$s = $open('select a, b from t');
$s->fetch();
ask($d, $rows(201, 400), ...$left);
ask($d, $rows(401, 500) . " union all select 7, 0, 0, 'again'", ...$left);
ask($d, 'delete from r where id > 390', 'update r set x0 = x0 - 1 where id % 2', "update r set id = 1 where id = 9", ...$left);
$s->fetch();
ask($d, 'begin', 'delete from r where id > 100', $rows(500, 520) . " union all select 7, 0, 0, 'again'", 'savepoint a', $rows(600, 700), ...$left);
ask($d, 'rollback to a', ...$left);
ask($d, 'rollback', ...$left);
$rest($s, 'the open query');
$s = $open('select id, a from r where id < 6');
$s->fetch();
ask($d, "insert into t values(5, 'e'), (6, 'f')", "insert into t values(7, 'g'), (1, 'again')", 'select count(*) from t', ...$left);
$rest($s, 'the open query of the R*Tree');
foreach ($open('select a from t') as [$a]) {
    ask($d, "insert into r values(1000 + $a, $a, $a, 'for $a')");
}
ask($d, ...$left);
$u = $d->prepare('update r set x1 = x1 + ? where id between ? and ?');
$q = $d->prepare('select x1 from r where id = ?');
foreach ([[1, 1, 5], [2, 3, 9], [-500, 1, 4], [3, 1, 2]] as $values) {
    try { echo json_encode([$u->execute($values), $u->rowCount()]); } catch (PDOException $e) { echo $e->getMessage(); }
    $q->execute([3]);
    echo ' ', json_encode($q->fetchColumn()), "\n";
}
ask($d, ...$left);
$q = null;
$s = $open('select a from t');
$s->fetch();
ask($d, 'drop table r', 'create virtual table r2 using rtree(id, x0, x1)', 'alter table r rename to r3', 'insert into r3 values(9999, 1, 2, 3)', 'select name from sqlite_schema');
$rest($s, 'a query beside DROP, CREATE and RENAME');
$s = null;
ask($d, 'select id, x0, a from r3 where id > 1005', 'drop table r3', 'drop table r2', 'select name from sqlite_schema');
ask($d, 'attach \':memory:\' as o', 'create virtual table o.r using rtree(id, x0, x1)', 'begin', 'insert into o.r values(1, 1, 2)', 'insert into t values(9, 9)', 'insert into o.r values(2, 1, 2), (1, 5, 6)', 'select * from o.r', 'rollback', 'select * from o.r', 'select count(*) from t');
