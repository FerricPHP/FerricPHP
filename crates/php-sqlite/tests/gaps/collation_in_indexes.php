<?php // collation_in_indexes.db, which SQLite wrote, has indexes sorted by a collation of the application: its tables can be read, and written once the indexes are gone.
require __DIR__ . '/ask.php';
$file = $argv[1] . '/collation_in_indexes.sqlite';
copy(__DIR__ . '/collation_in_indexes.db', $file);
$d = PDO::connect('sqlite:' . $file);
$d->createCollation('ci', fn($a, $b) => strcasecmp($a, $b));
ask($d, 'select * from t order by id', "select id from t where a = 'b' order by id", "select id from t where a = 'b' collate ci order by id", 'select id, a from t order by a collate ci, id', "select id from t where n > 1 and a > 'a' collate ci order by n", 'select count(*) from t', 'select t.id, u.y from t join u on t.a = u.x', 'select t.id, u.y from t join u on t.a = u.x collate ci order by t.id',
    'pragma index_list(t)', 'pragma index_info(i)', 'pragma index_xinfo(i)', 'pragma index_xinfo(k)', 'select name, sql from sqlite_schema order by name', "insert into u values('b', 3)", 'update u set y = y + 1', 'select * from u',
    'drop index i', 'drop index k', "insert into t(a, b, n) values('D', 'x', 6)", "insert into t(a, b, n) values('d', 'x', 7)", "update t set a = 'E' where id = 1", 'delete from t where id = 2', 'select * from t order by id', 'drop table w', 'pragma integrity_check', 'alter table u add column z', 'select * from u');
$d = null;
$d = PDO::connect('sqlite:' . $file);
ask($d, "select id from t where a = 'E'", 'select id from t order by id');
