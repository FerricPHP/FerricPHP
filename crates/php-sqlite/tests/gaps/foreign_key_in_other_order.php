<?php // A foreign key that names a composite key's columns in another order.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'pragma foreign_keys = on', 'create table p(a, b, primary key(a, b))', 'insert into p values(1, 2)', 'create table c(x, y, foreign key(y, x) references p(b, a))', 'insert into c values(1, 2)', 'insert into c values(2, 1)', 'pragma foreign_key_check');
