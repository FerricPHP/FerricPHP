<?php // UPDATE of the tables without rowid in without_rowid.db, which SQLite wrote, also of their keys.
require __DIR__ . '/ask.php';
$file = $argv[1] . '/without_rowid_update.sqlite';
copy(__DIR__ . '/without_rowid.db', $file);
$d = PDO::connect('sqlite:' . $file);
ask($d, "update notes set note = '010', stars = 4 where id = 3", 'update notes set note = note || id', 'select id, note, typeof(note), stars, typeof(stars) from notes',
    'update notes set id = id + 1', 'select id, note from notes', 'update notes set id = id + 1000 returning id', "update notes set id = '5' where id = 1002", 'update notes set id = 5 where id = 1004', 'update notes set id = null where id = 5', "update notes set id = 'x' where id = 5", 'select id, note from notes',
    'update or ignore notes set id = 5 where id > 1000', 'select id, note from notes', 'update or replace notes set id = 5 where id = 1004', 'select id, note from notes',
    "update cells set line = line + 1, value = substr(value, -9) where sheet = 'c'", "update cells set col = -col where sheet = 'A' and line between 3 and 9", "update cells set sheet = lower(sheet) where line = 0", 'select count(*), sum(length(value)), sum(line), sum(col) from cells', "select sheet, line, col, value from cells where line in (0, 30) and col < 3",
    "update prices set cents = cents - 100 where sku > 'a'", 'select * from prices', "update prices set sku = 'b-1' where sku = 'a-1'", "update prices set cents = 'x'", 'update prices set label = null', 'select * from prices',
    'update sums set a = a + 1', 'select * from sums', "update last set k = 'b' where k = 'a'", 'select * from last',
    'create table log(was, now)', 'create trigger t after update of sku on prices begin insert into log values(old.sku, new.sku); end', "update prices set sku = sku || '!' where cents > 100", 'select * from log', 'select sku from prices', 'pragma integrity_check');
