<?php // R*Tree tables.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'create virtual table r using rtree(id, x0, x1)', 'insert into r values(1, 0, 5), (2, 6, 9)', 'select id from r where x0 < 3 and x1 > 3', 'select id, x1 from r where id = 2');
