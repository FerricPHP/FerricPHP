<?php // Foreign keys to a WITHOUT ROWID table.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, 'pragma foreign_keys = on', 'create table p(id text primary key) without rowid', 'create table c(a references p(id) on delete cascade)', "insert into p values('x'), ('y')", "insert into c values('x')", "insert into c values('z')", "delete from p where id = 'x'", 'select count(*) from c');
