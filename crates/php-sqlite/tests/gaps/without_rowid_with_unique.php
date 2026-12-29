<?php // without_rowid_with_unique.db, which SQLite wrote, has a table without rowid with UNIQUE constraints: the file opens, and its other tables can be written.
require __DIR__ . '/ask.php';
$file = $argv[1] . '/without_rowid_with_unique.sqlite';
copy(__DIR__ . '/without_rowid_with_unique.db', $file);
$d = PDO::connect('sqlite:' . $file);
ask($d, 'select id, name, mail from users order by id', "select id from users where mail = 'bob@x'", "select id, mail from users where name = 'Ann' order by id", 'select name from users where id = 3',
    "select name, tbl_name from sqlite_schema where type = 'index' order by name", 'insert into plain values(5, 6)', 'select a from plain where b = 6', 'select u.name, p.a from plain p join users u on u.id = p.a order by 2', 'pragma integrity_check');
