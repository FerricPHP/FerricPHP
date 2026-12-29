<?php // Statements that fail halfway, ROLLBACK and SAVEPOINT on the tables without rowid in without_rowid.db, which SQLite wrote.
require __DIR__ . '/ask.php';
$file = $argv[1] . '/without_rowid_transactions.sqlite';
copy(__DIR__ . '/without_rowid.db', $file);
$d = PDO::connect('sqlite:' . $file);
$look = 'select count(*), sum(line), sum(col), sum(length(value)) from cells';
ask($d, 'update cells set line = line + 1, value = case when line = 20 and col = 3 then abs(-9223372036854775807 - 1) else value end', $look,
    "update cells set line = case line when 25 then null else line + 100 end", $look, "update cells set line = case line when 25 then 7 else line + 100 end, sheet = 'A', col = col % 3", $look,
    "update or fail prices set cents = cents - 100", 'select * from prices', "update or fail prices set sku = 'b-2' where sku > 'a-1'", 'select * from prices',
    'begin', 'update cells set line = line + 1000', $look, "delete from cells where sheet = 'B'", 'savepoint s', 'update cells set col = col * 2, line = -line', $look, 'rollback to s', $look, 'release s', "insert into cells select * from cells", 'rollback', $look,
    'begin', 'delete from cells where line % 2', "update or rollback cells set line = 1, col = 1", 'commit', $look, 'begin', 'update cells set line = line + 1 where col < 5', "delete from cells where sheet = 'c'", 'commit', $look, 'pragma integrity_check');
