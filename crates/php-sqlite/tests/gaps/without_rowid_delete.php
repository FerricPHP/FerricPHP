<?php // DELETE from the tables without rowid in without_rowid.db, which SQLite wrote.
require __DIR__ . '/ask.php';
$file = $argv[1] . '/without_rowid_delete.sqlite';
copy(__DIR__ . '/without_rowid.db', $file);
$d = PDO::connect('sqlite:' . $file);
ask($d, 'delete from notes where id = 7', "delete from notes where note is null", "delete from notes where id = 100", 'select * from notes',
    "delete from cells where sheet = 'a' and line = 0 and col = 0", "delete from cells where sheet = 'B' and line > 10", 'delete from cells where length(value) > 190', 'delete from cells where rowid = 1', 'select count(*), sum(length(value)), min(line), max(col) from cells',
    'delete from cells where (sheet, col) in (select sheet, max(col) from cells group by sheet) returning sheet, line, col, length(value)', 'select count(*) from cells',
    'create table gone(sku, cents)', "create trigger t after delete on prices begin insert into gone values(old.sku, old.cents); end", "delete from prices where sku like 'a%'", 'select * from gone', 'select * from prices', 'delete from sums', 'select count(*) from sums', "insert into sums(code, a) values('x', 1)", 'select * from sums', 'pragma integrity_check');
