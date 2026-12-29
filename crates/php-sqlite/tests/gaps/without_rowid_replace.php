<?php // REPLACE and ON CONFLICT on the tables without rowid in without_rowid.db, which SQLite wrote.
require __DIR__ . '/ask.php';
$file = $argv[1] . '/without_rowid_replace.sqlite';
copy(__DIR__ . '/without_rowid.db', $file);
$d = PDO::connect('sqlite:' . $file);
ask($d, "replace into notes values('new', 7, 1), ('other', 8, 2)", "insert or replace into notes(id, note) values(1, 'first')", 'select * from notes', "insert into notes values('again', 7, 9)", "insert or ignore into notes values('again', 7, 9)",
    "insert into notes(id, note, stars) values(7, 'seven', 10), (9, 'nine', 1) on conflict(id) do update set stars = stars + excluded.stars, note = excluded.note", "insert into notes(id, note) values(7, 'no') on conflict do nothing", "insert into notes(id) values(8) on conflict(id) do update set id = id + 10 returning id, note", "insert into notes(id) values(9) on conflict(id) do update set id = 7", 'select * from notes',
    "insert into cells values('mine', 'a', 0, 0) on conflict(col, line, sheet) do update set value = 'yours' where col = 0", "insert into cells values('mine', 'a', 0, 0) on conflict(sheet, line) do nothing", "replace into cells select 'r', sheet, col, line from cells where line = 3", "select sheet, line, col, value from cells where line = 0 and col = 0 or line = 3 and sheet = 'B'", 'select count(*), sum(length(value)) from cells',
    "insert into last values(3, 'a'), (4, 'c')", 'select * from last', "replace into prices values('tea', 'a-1', -1)", "replace into prices values('tee', 'a-1', 260)", 'select * from prices', 'pragma integrity_check');
