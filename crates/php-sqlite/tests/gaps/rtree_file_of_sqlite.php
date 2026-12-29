<?php // rtree_file_of_sqlite.db was made by SQLite 3.46.1: two R*Tree tables, one with three levels of nodes, and a trigger that writes to one.
require __DIR__ . '/ask.php';
$file = $argv[1] . '/t.db';
copy(__DIR__ . '/rtree_file_of_sqlite.db', $file);
$before = md5_file($file);
$state = ["select count(*), sum(id), sum(x0), sum(x1) from r", "select rtreecheck('r'), rtreecheck('main', 'i')", 'pragma integrity_check', 'select count(*), sum(length(data)) from r_node', 'select rtreedepth(data) from r_node where nodeno = 1'];
$d = new PDO("sqlite:$file");
ask($d, 'select name, sql from sqlite_schema order by rowid', ...$state);
ask($d, 'select id, x0, x1, name from r where x0 > 100 and x1 < 104', 'select id, name from r where id in (17, 1200, 5000)', 'select * from i where x0 < 0', 'select count(*) from r where y0 < 50 and y1 > 40');
echo md5_file($file) === $before ? 'not written' : 'WRITTEN', "\n";
ask($d, "insert into log values('by a trigger', 3)", 'delete from r where id % 3 = 0', "update r set x0 = x0 - 5, name = 'moved' where id % 7 = 0", 'insert into r(x0, x1, y0, y1) select x0, x1, y0, y1 from r where id < 200', ...$state);
$d = null;
$d = new PDO("sqlite:$file");
ask($d, ...$state);
foreach (['r_node', 'r_rowid', 'r_parent', 'i_node'] as $t) echo $t, ' ', md5(serialize($d->query("select * from $t")->fetchAll(PDO::FETCH_NUM))), "\n";
